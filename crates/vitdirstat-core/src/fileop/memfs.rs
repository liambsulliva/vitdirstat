//! An in-memory card for the engine's tests. Names compare without case,
//! as on exFAT. A shared budget cuts the power: the operation that finds
//! it empty fails, and so does every operation after it, journal writes
//! included.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use super::fs::{DirEntry, Fs, FsError, Meta};
use super::job::{Hooks, Progress};
use super::paths::parent;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Node {
    Dir,
    File(Vec<u8>),
}

/// Operations left before the power goes; `None` for no limit.
#[derive(Clone, Default)]
pub struct Power(Rc<Cell<Option<usize>>>, Rc<Cell<bool>>);

impl Power {
    pub fn limit(&self, n: Option<usize>) {
        self.0.set(n);
        self.1.set(false);
    }

    pub fn spend(&self) -> Result<(), FsError> {
        if self.1.get() {
            return Err(FsError::IO);
        }
        match self.0.get() {
            Some(0) => {
                self.1.set(true);
                Err(FsError::IO)
            }
            Some(n) => {
                self.0.set(Some(n - 1));
                Ok(())
            }
            None => Ok(()),
        }
    }

    pub fn is_out(&self) -> bool {
        self.1.get()
    }
}

#[derive(Clone)]
pub struct MemFs {
    /// Lowercased path to the path as written and the node.
    pub nodes: BTreeMap<String, (String, Node)>,
    pub power: Power,
    /// A cut during a copy leaves half the bytes.
    pub tear: bool,
    /// Bytes the card holds, for ENOSPC.
    pub capacity: Option<u64>,
    /// Files whose reads fail with EIO.
    pub broken: BTreeSet<String>,
    /// Paths that refuse removal, as a file another app holds open.
    pub held: BTreeSet<String>,
    /// Folders listed so far, for tests that bound how much a check reads.
    pub lists: usize,
}

fn key(path: &str) -> String {
    path.to_lowercase()
}

impl MemFs {
    pub fn new(devices: &[&str]) -> MemFs {
        let mut fs = MemFs {
            nodes: BTreeMap::new(),
            power: Power::default(),
            tear: false,
            capacity: None,
            broken: BTreeSet::new(),
            held: BTreeSet::new(),
            lists: 0,
        };
        for d in devices {
            fs.nodes.insert(key(d), (d.to_string(), Node::Dir));
        }
        fs
    }

    /// Adds folders on the way and the file with `size` bytes made from
    /// its path, so every file's content is different.
    pub fn file(&mut self, path: &str, size: usize) {
        self.dirs_to(path);
        self.nodes.insert(key(path), (path.to_string(), Node::File(content(path, size))));
    }

    pub fn dir(&mut self, path: &str) {
        self.dirs_to(path);
        self.nodes.insert(key(path), (path.to_string(), Node::Dir));
    }

    fn dirs_to(&mut self, path: &str) {
        let mut at = parent(path);
        let mut missing = Vec::new();
        while let Some(p) = at {
            if self.nodes.contains_key(&key(p)) {
                break;
            }
            missing.push(p.to_string());
            at = parent(p);
        }
        for p in missing {
            self.nodes.insert(key(&p), (p, Node::Dir));
        }
    }

    pub fn get(&self, path: &str) -> Option<&Node> {
        self.nodes.get(&key(path)).map(|(_, n)| n)
    }

    pub fn exists(&self, path: &str) -> bool {
        self.nodes.contains_key(&key(path))
    }

    /// Every path as written, sorted.
    pub fn paths(&self) -> Vec<String> {
        self.nodes.values().map(|(p, _)| p.clone()).collect()
    }

    /// Paths below `root` with their nodes, keyed by the part after it.
    pub fn below(&self, root: &str) -> BTreeMap<String, Node> {
        let k = key(root);
        self.nodes
            .iter()
            .filter_map(|(lk, (_, n))| {
                let rest = lk.strip_prefix(&k)?;
                let rest = if k.ends_with(':') { rest } else { rest.strip_prefix('/')? };
                (!rest.is_empty()).then(|| (rest.to_string(), n.clone()))
            })
            .collect()
    }

    fn used(&self) -> u64 {
        self.nodes.values().map(|(_, n)| if let Node::File(b) = n { b.len() as u64 } else { 0 }).sum()
    }

    fn is_dir(&self, path: &str) -> bool {
        matches!(self.get(path), Some(Node::Dir))
    }

    fn parent_ok(&self, path: &str) -> Result<(), FsError> {
        match parent(path) {
            Some(p) if self.is_dir(p) => Ok(()),
            _ => Err(FsError::NOT_FOUND),
        }
    }
}

pub fn content(path: &str, size: usize) -> Vec<u8> {
    path.bytes().chain(b"|".iter().copied()).cycle().take(size).collect()
}

impl Fs for MemFs {
    fn stat(&mut self, path: &str) -> Result<Meta, FsError> {
        if self.power.is_out() {
            return Err(FsError::IO);
        }
        match self.get(path) {
            Some(Node::Dir) => Ok(Meta { is_dir: true, size: 0 }),
            Some(Node::File(b)) => Ok(Meta { is_dir: false, size: b.len() as u64 }),
            None => Err(FsError::NOT_FOUND),
        }
    }

    fn list(&mut self, path: &str, out: &mut Vec<DirEntry>) -> Result<(), FsError> {
        if self.power.is_out() {
            return Err(FsError::IO);
        }
        if !self.is_dir(path) {
            return Err(FsError::NOT_FOUND);
        }
        self.lists += 1;
        let k = key(path);
        // Only the keys under the folder, which sort together after it.
        let prefix = if k.ends_with(':') { k.clone() } else { format!("{k}/") };
        for (lk, (p, n)) in self.nodes.range(prefix.clone()..).take_while(|(lk, _)| lk.starts_with(&prefix)) {
            if parent(lk).is_some_and(|q| q == k) {
                let name = super::file_name(p).to_string();
                let (is_dir, size) = match n {
                    Node::Dir => (true, 0),
                    Node::File(b) => (false, b.len() as u64),
                };
                out.push(DirEntry { name, is_dir, size });
            }
        }
        Ok(())
    }

    fn make_dir(&mut self, path: &str) -> Result<(), FsError> {
        self.power.spend()?;
        self.parent_ok(path)?;
        if self.exists(path) {
            return Err(FsError::EXISTS);
        }
        self.nodes.insert(key(path), (path.to_string(), Node::Dir));
        Ok(())
    }

    fn remove_file(&mut self, path: &str) -> Result<(), FsError> {
        self.power.spend()?;
        if self.held.contains(&key(path)) {
            return Err(FsError(16));
        }
        match self.get(path) {
            Some(Node::File(_)) => {
                self.nodes.remove(&key(path));
                Ok(())
            }
            Some(Node::Dir) => Err(FsError(21)),
            None => Err(FsError::NOT_FOUND),
        }
    }

    fn remove_dir(&mut self, path: &str) -> Result<(), FsError> {
        self.power.spend()?;
        match self.get(path) {
            Some(Node::Dir) => {
                let k = key(path);
                if self.nodes.keys().any(|c| parent(c).is_some_and(|p| p == k)) {
                    return Err(FsError::NOT_EMPTY);
                }
                self.nodes.remove(&k);
                Ok(())
            }
            Some(Node::File(_)) => Err(FsError(20)),
            None => Err(FsError::NOT_FOUND),
        }
    }

    fn rename(&mut self, from: &str, to: &str) -> Result<(), FsError> {
        self.power.spend()?;
        if !self.exists(from) {
            return Err(FsError::NOT_FOUND);
        }
        self.parent_ok(to)?;
        // Stricter than the Vita, which deletes a file in the way.
        if self.exists(to) && key(from) != key(to) {
            return Err(FsError::EXISTS);
        }
        if super::device(from) != super::device(to) {
            return Err(FsError(18));
        }
        let (kf, kt) = (key(from), key(to));
        let moved: Vec<String> =
            self.nodes.keys().filter(|k| **k == kf || k.starts_with(&format!("{kf}/"))).cloned().collect();
        for k in moved {
            let (p, n) = self.nodes.remove(&k).unwrap();
            let rest = &p[from.len()..];
            let np = format!("{to}{rest}");
            self.nodes.insert(format!("{kt}{}", &k[kf.len()..]), (np, n));
        }
        Ok(())
    }

    fn copy_file(&mut self, from: &str, to: &str, progress: &mut dyn FnMut(u64)) -> Result<u64, FsError> {
        let bytes = match self.get(from) {
            Some(Node::File(b)) => b.clone(),
            Some(Node::Dir) => return Err(FsError(21)),
            None => return Err(FsError::NOT_FOUND),
        };
        if self.broken.contains(&key(from)) {
            return Err(FsError::IO);
        }
        self.parent_ok(to)?;
        if self.exists(to) {
            return Err(FsError::EXISTS);
        }
        if let Err(e) = self.power.spend() {
            if self.tear {
                self.nodes.insert(key(to), (to.to_string(), Node::File(bytes[..bytes.len() / 2].to_vec())));
            }
            return Err(e);
        }
        if let Some(cap) = self.capacity {
            let room = cap.saturating_sub(self.used()) as usize;
            if bytes.len() > room {
                self.nodes.insert(key(to), (to.to_string(), Node::File(bytes[..room].to_vec())));
                return Err(FsError::NO_SPACE);
            }
        }
        let half = bytes.len() as u64 / 2;
        if half > 0 {
            progress(half);
        }
        progress(bytes.len() as u64);
        let n = bytes.len() as u64;
        self.nodes.insert(key(to), (to.to_string(), Node::File(bytes)));
        Ok(n)
    }
}

/// Hooks that keep the journal in memory, spend the same power as the
/// card, and stop when asked.
#[derive(Default)]
pub struct TestHooks {
    pub power: Power,
    pub journal: Option<Vec<u8>>,
    pub saves: usize,
    /// `keep_going` turns false after this many calls.
    pub stop_after: Option<usize>,
    pub asked: usize,
    pub last: Progress,
    /// Every progress report's share, to check it never goes back.
    pub shares: Vec<(u64, u64)>,
}

impl Hooks for TestHooks {
    fn save(&mut self, journal: Option<&[u8]>) -> Result<(), FsError> {
        self.power.spend()?;
        self.journal = journal.map(<[u8]>::to_vec);
        self.saves += 1;
        Ok(())
    }

    fn progress(&mut self, p: &Progress) {
        self.last = p.clone();
        self.shares.push((p.done_bytes, p.total_bytes));
    }

    fn keep_going(&mut self) -> bool {
        self.asked += 1;
        self.stop_after.is_none_or(|n| self.asked <= n)
    }
}
