//! The delete journal. Removing a folder tree on the Vita takes one call
//! per file and folder, so a delete can't be atomic. The journal records
//! every path a delete will remove and how far it got, so a crash, a power
//! loss or a full card never leaves the user unaware of a delete that
//! stopped halfway. This module plans the removals, tracks each item's
//! state and encodes the journal as bytes. The frontend reads and writes
//! the file through the crash-safe store, so this module does no I/O.
//!
//! The frontend keeps to this order:
//!
//! 1. It writes the journal, with every item Pending, before the first
//!    removal.
//! 2. For each item that [`Journal::next`] returns, it marks the item
//!    Removing and writes the journal, then removes the path, then marks
//!    the item Done or Failed and writes the journal again. If a write
//!    fails, it stops before the next removal, so the file on the card
//!    names every path that may already be gone.
//! 3. It deletes the journal file only once the delete has finished, which
//!    [`Journal::is_finished`] reports, or once the user chooses to stop.
//!
//! A journal found at launch means a delete was interrupted. The app
//! decodes it and calls [`Journal::resolve_interrupted`], which settles
//! the item that may have been mid-removal by checking whether its path
//! still exists. It then tells the user what was and wasn't removed, from
//! [`Journal::summary`], and offers to finish the delete or stop.
//!
//! Layout, little-endian: the magic `VDSJ`, a u16 version, the u64 id and
//! a u32 item count. Each item follows as a state byte, a u32 errno (0
//! unless the item failed), a u32 path length and the path's UTF-8 bytes.
//! A 64-bit FNV-1a checksum of everything before it ends the file.

use std::collections::{HashMap, HashSet};

const MAGIC: &[u8; 4] = b"VDSJ";
/// Bump when the layout or the meaning of a field changes.
pub const VERSION: u16 = 1;
const CHECKSUM_BYTES: usize = 8;
const ITEM_HEADER_BYTES: usize = 1 + 4 + 4;
/// The errno for a path that doesn't exist. A removal that fails with it
/// found nothing left to remove, which is what the delete wanted.
pub const ENOENT: u32 = 2;

pub(crate) fn checksum(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h = (h ^ b as u64).wrapping_mul(0x0100_0000_01b3);
    }
    h
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemState {
    Pending,
    /// The removal may have started. Only a check of the card after a
    /// crash can say whether it happened.
    Removing,
    Done,
    /// The removal failed with this errno.
    Failed(u32),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub path: String,
    pub state: ItemState,
}

/// One delete, as the list of every file and folder it removes, in
/// removal order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Journal {
    /// Chosen by the caller, so the app can tell one delete from the next.
    pub id: u64,
    pub items: Vec<Item>,
}

/// Why a plan was refused. Each variant except `Empty` names the path at
/// fault.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlanError {
    Empty,
    /// Not a path below a device root, such as `ux0:data/x`. A device root
    /// itself can't be removed.
    Malformed(String),
    Duplicate(String),
    /// Not one of the confirmed paths or inside one.
    Outside(String),
    /// A folder listed before something inside it.
    OutOfOrder(String),
    /// A confirmed path the expansion leaves out.
    Missing(String),
    /// A path whose parent folder the expansion leaves out, so the
    /// confirmed folder above it could never be emptied.
    Orphan(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepError {
    OutOfRange(usize),
    /// The item's current state doesn't allow this step.
    Invalid { index: usize, from: ItemState },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodeError {
    /// Not a journal file, or one from another version.
    Format,
    /// Cut short or damaged.
    Corrupt,
}

/// Where a delete stands, for the screen that reports it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub done: usize,
    pub failed: usize,
    /// Items not yet removed, including one left Removing.
    pub pending: usize,
    /// The paths still pending or failed, in removal order, with their
    /// states.
    pub left: Vec<(String, ItemState)>,
}

/// A path below a device root: `dev:` followed by one or more non-empty
/// names joined with `/`.
fn well_formed(path: &str) -> bool {
    let Some(colon) = path.find(':') else { return false };
    let (device, rest) = (&path[..colon], &path[colon + 1..]);
    !device.is_empty() && !device.contains('/') && !rest.is_empty() && rest.split('/').all(|name| !name.is_empty())
}

/// The folder holding `path`. A device root's child has the root as its
/// parent, and the root has none.
fn parent(path: &str) -> Option<&str> {
    let colon = path.find(':')?;
    if colon + 1 >= path.len() {
        return None;
    }
    match path.rfind('/') {
        Some(slash) if slash > colon => Some(&path[..slash]),
        _ => Some(&path[..=colon]),
    }
}

fn ancestors(path: &str) -> impl Iterator<Item = &str> {
    std::iter::successors(parent(path), |p| parent(p))
}

/// Whether `inner` lies inside the folder `outer`.
#[cfg(test)]
fn is_under(inner: &str, outer: &str) -> bool {
    ancestors(inner).any(|a| a == outer)
}

impl Journal {
    /// Checks the caller's expansion of the `confirmed` paths and turns it
    /// into a journal with every item Pending. `removals` lists every file
    /// and folder to remove, deepest first, with each folder after
    /// everything inside it.
    pub fn plan<S: AsRef<str>>(id: u64, confirmed: &[S], removals: Vec<String>) -> Result<Journal, PlanError> {
        if removals.is_empty() {
            return Err(PlanError::Empty);
        }
        let confirmed: Vec<&str> = confirmed.iter().map(AsRef::as_ref).collect();
        if let Some(bad) = confirmed.iter().find(|p| !well_formed(p)) {
            return Err(PlanError::Malformed(bad.to_string()));
        }
        let roots: HashSet<&str> = confirmed.iter().copied().collect();
        let mut index = HashMap::with_capacity(removals.len());
        for (i, path) in removals.iter().enumerate() {
            if !well_formed(path) {
                return Err(PlanError::Malformed(path.clone()));
            }
            if index.insert(path.as_str(), i).is_some() {
                return Err(PlanError::Duplicate(path.clone()));
            }
            if !roots.contains(path.as_str()) && !ancestors(path).any(|a| roots.contains(a)) {
                return Err(PlanError::Outside(path.clone()));
            }
        }
        if let Some(missing) = confirmed.iter().find(|c| !index.contains_key(*c)) {
            return Err(PlanError::Missing(missing.to_string()));
        }
        for (i, path) in removals.iter().enumerate() {
            if let Some(folder) = ancestors(path).find(|a| index.get(a).is_some_and(|&j| j < i)) {
                return Err(PlanError::OutOfOrder(folder.to_string()));
            }
            let parent_planned = parent(path).is_some_and(|p| index.contains_key(p));
            if !roots.contains(path.as_str()) && !parent_planned {
                return Err(PlanError::Orphan(path.clone()));
            }
        }
        let items = removals.into_iter().map(|path| Item { path, state: ItemState::Pending }).collect();
        Ok(Journal { id, items })
    }

    fn step(&mut self, index: usize, to: impl Fn(ItemState) -> Option<ItemState>) -> Result<(), StepError> {
        let item = self.items.get_mut(index).ok_or(StepError::OutOfRange(index))?;
        item.state = to(item.state).ok_or(StepError::Invalid { index, from: item.state })?;
        Ok(())
    }

    /// Pending to Removing, just before the removal starts.
    pub fn mark_removing(&mut self, index: usize) -> Result<(), StepError> {
        self.step(index, |s| (s == ItemState::Pending).then_some(ItemState::Removing))
    }

    /// Removing to Done, once the removal succeeded.
    pub fn mark_done(&mut self, index: usize) -> Result<(), StepError> {
        self.step(index, |s| (s == ItemState::Removing).then_some(ItemState::Done))
    }

    /// Removing to Failed, once the removal failed with `errno`. A path
    /// that was already gone ([`ENOENT`]) counts as Done.
    pub fn mark_failed(&mut self, index: usize, errno: u32) -> Result<(), StepError> {
        let to = if errno == ENOENT { ItemState::Done } else { ItemState::Failed(errno) };
        self.step(index, |s| (s == ItemState::Removing).then_some(to))
    }

    /// Puts every failed item back to Pending, for when the user chooses
    /// to try the rest again. Returns how many.
    pub fn retry_failed(&mut self) -> usize {
        let mut count = 0;
        for item in &mut self.items {
            if matches!(item.state, ItemState::Failed(_)) {
                item.state = ItemState::Pending;
                count += 1;
            }
        }
        count
    }

    /// The first Pending item, by index and path.
    pub fn next(&self) -> Option<(usize, &str)> {
        self.items.iter().enumerate().find(|(_, item)| item.state == ItemState::Pending).map(|(i, item)| (i, item.path.as_str()))
    }

    /// True when every item is Done or Failed.
    pub fn is_finished(&self) -> bool {
        self.items.iter().all(|item| matches!(item.state, ItemState::Done | ItemState::Failed(_)))
    }

    pub fn summary(&self) -> Summary {
        let mut s = Summary::default();
        for item in &self.items {
            match item.state {
                ItemState::Done => {
                    s.done += 1;
                    continue;
                }
                ItemState::Failed(_) => s.failed += 1,
                ItemState::Pending | ItemState::Removing => s.pending += 1,
            }
            s.left.push((item.path.clone(), item.state));
        }
        s
    }

    /// Settles the items a crash left Removing: Done if `exists` says the
    /// path is gone, Pending if it's still there. Returns how many items it
    /// settled.
    pub fn resolve_interrupted(&mut self, exists: impl Fn(&str) -> bool) -> usize {
        let mut count = 0;
        for item in &mut self.items {
            if item.state == ItemState::Removing {
                item.state = if exists(&item.path) { ItemState::Pending } else { ItemState::Done };
                count += 1;
            }
        }
        count
    }

    pub fn encode(&self) -> Vec<u8> {
        let paths: usize = self.items.iter().map(|item| item.path.len()).sum();
        let mut out = Vec::with_capacity(4 + 2 + 8 + 4 + self.items.len() * ITEM_HEADER_BYTES + paths + CHECKSUM_BYTES);
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&VERSION.to_le_bytes());
        out.extend_from_slice(&self.id.to_le_bytes());
        out.extend_from_slice(&(self.items.len() as u32).to_le_bytes());
        for item in &self.items {
            let (tag, errno) = match item.state {
                ItemState::Pending => (0u8, 0),
                ItemState::Removing => (1, 0),
                ItemState::Done => (2, 0),
                ItemState::Failed(errno) => (3, errno),
            };
            out.push(tag);
            out.extend_from_slice(&errno.to_le_bytes());
            out.extend_from_slice(&(item.path.len() as u32).to_le_bytes());
            out.extend_from_slice(item.path.as_bytes());
        }
        let sum = checksum(&out);
        out.extend_from_slice(&sum.to_le_bytes());
        out
    }

    /// Reads [`Journal::encode`]'s bytes back. The checksum covers the
    /// whole file, so a cut or a flipped bit gives an error, never a wrong
    /// journal.
    pub fn decode(bytes: &[u8]) -> Result<Journal, DecodeError> {
        let mut r = Reader { bytes, at: 0 };
        if r.take(4).ok_or(DecodeError::Format)? != MAGIC || r.u16().ok_or(DecodeError::Format)? != VERSION {
            return Err(DecodeError::Format);
        }
        let Some(body_len) = bytes.len().checked_sub(CHECKSUM_BYTES).filter(|&n| n >= r.at) else {
            return Err(DecodeError::Corrupt);
        };
        let (body, stored) = bytes.split_at(body_len);
        let stored: [u8; CHECKSUM_BYTES] = stored.try_into().map_err(|_| DecodeError::Corrupt)?;
        if checksum(body) != u64::from_le_bytes(stored) {
            return Err(DecodeError::Corrupt);
        }
        let mut r = Reader { bytes: body, at: r.at };
        let (id, count) = (|| Some((r.u64()?, r.u32()? as usize)))().ok_or(DecodeError::Corrupt)?;
        // A damaged count must not reserve more than the file could hold.
        let mut items = Vec::with_capacity(count.min((body.len() - r.at) / ITEM_HEADER_BYTES));
        for _ in 0..count {
            let item = (|| {
                let (tag, errno, len) = (r.take(1)?[0], r.u32()?, r.u32()?);
                let path = std::str::from_utf8(r.take(len as usize)?).ok()?.to_string();
                let state = match (tag, errno) {
                    (0, 0) => ItemState::Pending,
                    (1, 0) => ItemState::Removing,
                    (2, 0) => ItemState::Done,
                    (3, errno) if errno != ENOENT => ItemState::Failed(errno),
                    _ => return None,
                };
                Some(Item { path, state })
            })()
            .ok_or(DecodeError::Corrupt)?;
            items.push(item);
        }
        if items.is_empty() || r.at != body.len() {
            return Err(DecodeError::Corrupt);
        }
        Ok(Journal { id, items })
    }
}

pub(crate) struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    /// Reads `bytes` from offset `at`.
    pub(crate) fn new(bytes: &'a [u8], at: usize) -> Reader<'a> {
        Reader { bytes, at }
    }

    pub(crate) fn at_end(&self) -> bool {
        self.at == self.bytes.len()
    }

    pub(crate) fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }

    /// A u32 length, then that many bytes of UTF-8.
    pub(crate) fn str(&mut self) -> Option<String> {
        let len = self.u32()? as usize;
        Some(std::str::from_utf8(self.take(len)?).ok()?.to_string())
    }

    /// A 0 byte for none, or a 1 byte and a string.
    pub(crate) fn opt_str(&mut self) -> Option<Option<String>> {
        match self.u8()? {
            0 => Some(None),
            1 => Some(Some(self.str()?)),
            _ => None,
        }
    }

    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let out = self.bytes.get(self.at..self.at.checked_add(n)?)?;
        self.at += n;
        Some(out)
    }

    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?))
    }

    pub(crate) fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    pub(crate) fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    const EIO: u32 = 5;
    const ENOSPC: u32 = 28;
    const ENOTEMPTY: u32 = 39;

    fn strings(paths: &[&str]) -> Vec<String> {
        paths.iter().map(|p| p.to_string()).collect()
    }

    /// A card as a set of paths. Removing a folder that still holds
    /// something fails, as the real call does.
    #[derive(Clone)]
    struct Card {
        paths: BTreeSet<String>,
        /// Paths whose removal fails with EIO.
        broken: BTreeSet<String>,
        /// Every successful removal, in order.
        removed: Vec<String>,
    }

    impl Card {
        fn new(paths: &[&str]) -> Card {
            Card { paths: paths.iter().map(|p| p.to_string()).collect(), broken: BTreeSet::new(), removed: Vec::new() }
        }

        fn remove(&mut self, path: &str) -> Result<(), u32> {
            if !self.paths.contains(path) {
                return Err(ENOENT);
            }
            if self.broken.contains(path) {
                return Err(EIO);
            }
            if self.paths.iter().any(|p| is_under(p, path)) {
                return Err(ENOTEMPTY);
            }
            self.paths.remove(path);
            self.removed.push(path.to_string());
            Ok(())
        }

        /// What the frontend's expansion does: every path inside each
        /// confirmed path, deepest first, then the confirmed path itself.
        fn expand(&self, confirmed: &[&str]) -> Vec<String> {
            let mut out: Vec<String> =
                self.paths.iter().filter(|p| confirmed.iter().any(|c| p.as_str() == *c || is_under(p, c))).cloned().collect();
            out.sort_by_key(|p| std::cmp::Reverse(ancestors(p).count()));
            out
        }
    }

    #[test]
    fn plans_folders_and_files_and_rejects_bad_plans() {
        let card = Card::new(&[
            "ux0:data",
            "ux0:data/game",
            "ux0:data/game/save",
            "ux0:data/game/save/slot0.bin",
            "ux0:data/game/save/slot1.bin",
            "ux0:data/game/eboot.bin",
            "ux0:data/gamesave",
            "ux0:big.iso",
        ]);
        let confirmed = ["ux0:data/game", "ux0:big.iso"];
        let journal = Journal::plan(7, &confirmed, card.expand(&confirmed)).unwrap();
        assert_eq!(journal.id, 7);
        assert_eq!(journal.items.len(), 6);
        assert!(journal.items.iter().all(|item| item.state == ItemState::Pending));
        assert!(!journal.items.iter().any(|item| item.path == "ux0:data/gamesave"));
        let at = |path: &str| journal.items.iter().position(|item| item.path == path).unwrap();
        assert!(at("ux0:data/game/save/slot0.bin") < at("ux0:data/game/save"));
        assert!(at("ux0:data/game/save") < at("ux0:data/game"));
        assert!(at("ux0:data/game/eboot.bin") < at("ux0:data/game"));

        let folder = ["ux0:data/x"];
        let plan = |removals: &[&str]| Journal::plan(1, &folder, strings(removals));
        assert_eq!(plan(&["ux0:data/x/a", "ux0:data/x"]).map(|j| j.items.len()), Ok(2));
        assert_eq!(plan(&[]), Err(PlanError::Empty));
        assert_eq!(plan(&["ux0:data/x/a", "ux0:data/x/a", "ux0:data/x"]), Err(PlanError::Duplicate("ux0:data/x/a".into())));
        assert_eq!(plan(&["ux0:data/y", "ux0:data/x"]), Err(PlanError::Outside("ux0:data/y".into())));
        // A shared prefix isn't containment.
        assert_eq!(plan(&["ux0:data/xy", "ux0:data/x"]), Err(PlanError::Outside("ux0:data/xy".into())));
        assert_eq!(plan(&["ux0:data/x", "ux0:data/x/a"]), Err(PlanError::OutOfOrder("ux0:data/x".into())));
        assert_eq!(
            plan(&["ux0:data/x/a/b", "ux0:data/x", "ux0:data/x/a"]),
            Err(PlanError::OutOfOrder("ux0:data/x".into()))
        );
        assert_eq!(plan(&["ux0:data/x/a"]), Err(PlanError::Missing("ux0:data/x".into())));
        assert_eq!(plan(&["ux0:data/x/a/b", "ux0:data/x"]), Err(PlanError::Orphan("ux0:data/x/a/b".into())));
        for bad in ["ux0:", "ux0:data/x/", "ux0:data//x", "data/x", ":x"] {
            assert_eq!(plan(&[bad, "ux0:data/x"]), Err(PlanError::Malformed(bad.into())));
        }
        assert_eq!(Journal::plan(1, &["ux0:"], strings(&["ux0:a"])), Err(PlanError::Malformed("ux0:".into())));
        // A device root takes its child with no slash.
        assert_eq!(Journal::plan(1, &["ux0:a"], strings(&["ux0:a/b", "ux0:a"])).map(|j| j.items.len()), Ok(2));
    }

    #[test]
    fn rejects_invalid_transitions() {
        let mut j = Journal::plan(1, &["ux0:a"], strings(&["ux0:a/b", "ux0:a"])).unwrap();
        assert_eq!(j.mark_done(0), Err(StepError::Invalid { index: 0, from: ItemState::Pending }));
        assert_eq!(j.mark_failed(0, EIO), Err(StepError::Invalid { index: 0, from: ItemState::Pending }));
        assert_eq!(j.mark_removing(2), Err(StepError::OutOfRange(2)));
        j.mark_removing(0).unwrap();
        assert_eq!(j.mark_removing(0), Err(StepError::Invalid { index: 0, from: ItemState::Removing }));
        j.mark_done(0).unwrap();
        for result in [j.mark_removing(0), j.mark_done(0), j.mark_failed(0, EIO)] {
            assert_eq!(result, Err(StepError::Invalid { index: 0, from: ItemState::Done }));
        }
        assert_eq!(j.next(), Some((1, "ux0:a")));
        j.mark_removing(1).unwrap();
        j.mark_failed(1, ENOTEMPTY).unwrap();
        assert_eq!(j.mark_done(1), Err(StepError::Invalid { index: 1, from: ItemState::Failed(ENOTEMPTY) }));
        assert!(j.is_finished());
        assert_eq!(j.retry_failed(), 1);
        assert_eq!(j.next(), Some((1, "ux0:a")));
        assert!(!j.is_finished());
    }

    /// Spends one unit of the crash budget. False means the crash came
    /// first.
    fn spend(budget: &mut usize) -> bool {
        let ok = *budget > 0;
        *budget = budget.saturating_sub(1);
        ok
    }

    /// Runs a delete the way the frontend does. Every journal write and
    /// every removal costs one unit of `budget`, and running out stands for
    /// a crash: the function returns false and `file` keeps the last
    /// journal written.
    fn run(journal: &mut Journal, card: &mut Card, file: &mut Option<Vec<u8>>, budget: &mut usize) -> bool {
        while let Some((i, path)) = journal.next() {
            let path = path.to_string();
            journal.mark_removing(i).unwrap();
            if !spend(budget) {
                return false;
            }
            *file = Some(journal.encode());
            if !spend(budget) {
                return false;
            }
            match card.remove(&path) {
                Ok(()) => journal.mark_done(i).unwrap(),
                Err(errno) => journal.mark_failed(i, errno).unwrap(),
            }
            if !spend(budget) {
                return false;
            }
            *file = Some(journal.encode());
        }
        if !spend(budget) {
            return false;
        }
        *file = None;
        true
    }

    /// Plans a delete, writes the first journal and runs it.
    fn start(card: &mut Card, confirmed: &[&str], file: &mut Option<Vec<u8>>, budget: &mut usize) -> (Journal, bool) {
        let mut journal = Journal::plan(42, confirmed, card.expand(confirmed)).unwrap();
        if !spend(budget) {
            return (journal, false);
        }
        *file = Some(journal.encode());
        let finished = run(&mut journal, card, file, budget);
        (journal, finished)
    }

    /// What the app does at launch with the journal it finds.
    fn relaunch(card: &mut Card, file: &mut Option<Vec<u8>>, budget: &mut usize) -> Option<(Journal, bool)> {
        let mut journal = Journal::decode(file.as_ref()?).unwrap();
        journal.resolve_interrupted(|p| card.paths.contains(p));
        assert!(journal.items.iter().all(|item| item.state != ItemState::Removing));
        let finished = run(&mut journal, card, file, budget);
        Some((journal, finished))
    }

    /// A card for a 50-item delete: a game folder with 40 files and
    /// folders below it, a folder with an awkward name and 7 files, and one
    /// big file. Paths outside the delete sit next to them.
    fn crash_card() -> (Card, Vec<&'static str>, Vec<String>) {
        let mut paths = strings(&[
            "ux0:data",
            "ux0:data/game",
            "ux0:data/gamesave",
            "ux0:data/keep.txt",
            "ux0:data/big.bin",
            "ux0:pictures",
            "ux0:pictures/odd, \"name\"\n🎮",
        ]);
        for d in 0..4 {
            paths.push(format!("ux0:data/game/d{d}"));
            for f in 0..9 {
                paths.push(format!("ux0:data/game/d{d}/f{f}"));
            }
        }
        for f in 0..7 {
            paths.push(format!("ux0:pictures/odd, \"name\"\n🎮/p{f}.jpg"));
        }
        let mut card = Card::new(&[]);
        card.paths = paths.into_iter().collect();
        card.broken.insert("ux0:data/game/d2/f4".into());
        let confirmed = vec!["ux0:data/game", "ux0:pictures/odd, \"name\"\n🎮", "ux0:data/big.bin"];
        let outside = strings(&["ux0:data", "ux0:data/gamesave", "ux0:data/keep.txt", "ux0:pictures"]);
        (card, confirmed, outside)
    }

    fn check_outcome(journal: &Journal, card: &Card, outside: &[String]) {
        assert_eq!(journal.items.len(), 50);
        assert!(journal.is_finished());
        for item in &journal.items {
            match item.state {
                ItemState::Done => assert!(!card.paths.contains(&item.path), "{:?} marked done but still there", item.path),
                ItemState::Failed(_) => assert!(card.paths.contains(&item.path)),
                state => panic!("{:?} left {state:?}", item.path),
            }
        }
        let planned: HashSet<&str> = journal.items.iter().map(|item| item.path.as_str()).collect();
        let mut seen = HashSet::new();
        for path in &card.removed {
            assert!(planned.contains(path.as_str()), "removed {path:?}, which wasn't planned");
            assert!(seen.insert(path), "removed {path:?} twice");
        }
        for path in outside {
            assert!(card.paths.contains(path), "{path:?} is gone");
        }
        // The broken file and the two folders above it stay.
        let failed: Vec<_> = journal.items.iter().filter(|item| matches!(item.state, ItemState::Failed(_))).map(|item| item.path.as_str()).collect();
        assert_eq!(failed, ["ux0:data/game/d2/f4", "ux0:data/game/d2", "ux0:data/game"]);
    }

    #[test]
    fn survives_a_crash_at_every_step() {
        let (card, confirmed, outside) = crash_card();
        let (mut clean, mut budget) = (card.clone(), usize::MAX);
        let (journal, finished) = start(&mut clean, &confirmed, &mut None, &mut budget);
        assert!(finished);
        let steps = usize::MAX - budget;
        assert_eq!(steps, 1 + 50 * 3 + 1);
        check_outcome(&journal, &clean, &outside);

        for crash_at in 0..=steps {
            let (mut card, mut file) = (card.clone(), None);
            let mut budget = crash_at;
            let (journal, finished) = start(&mut card, &confirmed, &mut file, &mut budget);
            assert_eq!(finished, crash_at == steps);
            let journal = if finished {
                journal
            } else if file.is_none() {
                // The crash came before the first journal write.
                assert!(card.removed.is_empty());
                continue;
            } else {
                let (journal, finished) = relaunch(&mut card, &mut file, &mut { usize::MAX }).unwrap();
                assert!(finished);
                journal
            };
            assert!(file.is_none());
            check_outcome(&journal, &card, &outside);
        }
    }

    #[test]
    fn survives_repeated_crashes() {
        let (card, confirmed, outside) = crash_card();
        // Three steps per launch is the least that always makes progress.
        // With two, a launch removes one item and crashes before writing
        // the result. That still works for a removal that succeeds, but a
        // failed one looks untried after the crash and fails again forever.
        for every in 3..=7 {
            let (mut card, mut file) = (card.clone(), None);
            let (mut journal, mut finished) = start(&mut card, &confirmed, &mut file, &mut every.clone());
            for _ in 0..200 {
                if finished {
                    break;
                }
                (journal, finished) = relaunch(&mut card, &mut file, &mut every.clone()).unwrap();
            }
            assert!(finished, "no finish crashing every {every} steps");
            check_outcome(&journal, &card, &outside);
        }
    }

    fn odd_journal() -> Journal {
        let odd = [
            "ux0:data/a,b,c",
            "ux0:data/\"quoted\"",
            "ux0:data/line\nbreak\r\n",
            "ux0:data/🎮 emoji 日本語",
            "ux0:data/tab\there\0nul",
        ];
        let mut journal = Journal::plan(u64::MAX - 3, &odd, strings(&odd)).unwrap();
        journal.items[0].state = ItemState::Done;
        journal.items[1].state = ItemState::Removing;
        journal.items[2].state = ItemState::Failed(ENOSPC);
        journal.items[3].state = ItemState::Failed(u32::MAX);
        journal
    }

    #[test]
    fn round_trips_odd_paths_and_rejects_damage() {
        let journal = odd_journal();
        let bytes = journal.encode();
        assert_eq!(Journal::decode(&bytes), Ok(journal));
        for len in 0..bytes.len() {
            assert!(Journal::decode(&bytes[..len]).is_err(), "accepted {len} of {} bytes", bytes.len());
        }
        for i in 0..bytes.len() {
            for bit in 0..8 {
                let mut b = bytes.clone();
                b[i] ^= 1 << bit;
                assert!(Journal::decode(&b).is_err(), "flipping bit {bit} of byte {i} went unnoticed");
            }
        }
        assert_eq!(Journal::decode(b"PNG\x0d\x0a\x1a\x0a....").err(), Some(DecodeError::Format));
        let mut other = bytes.clone();
        other[4] = other[4].wrapping_add(1);
        assert_eq!(Journal::decode(&other).err(), Some(DecodeError::Format));
    }

    #[test]
    fn rejects_well_sealed_nonsense() {
        let reseal = |mut b: Vec<u8>| {
            let body = b.len() - CHECKSUM_BYTES;
            let sum = checksum(&b[..body]);
            b[body..].copy_from_slice(&sum.to_le_bytes());
            b
        };
        let bytes = odd_journal().encode();
        // A huge count, an errno on a Pending item, a Failed item with
        // ENOENT, an unknown state and a path length past the end, each with
        // a valid checksum, so the structure checks are what catch them.
        let first_item = 4 + 2 + 8 + 4;
        let mut cases = Vec::new();
        let mut b = bytes.clone();
        b[14..18].copy_from_slice(&u32::MAX.to_le_bytes());
        cases.push(b);
        let mut b = bytes.clone();
        b[first_item] = 0;
        b[first_item + 1] = 1;
        cases.push(b);
        let mut b = bytes.clone();
        b[first_item] = 3;
        b[first_item + 1..first_item + 5].copy_from_slice(&ENOENT.to_le_bytes());
        cases.push(b);
        let mut b = bytes.clone();
        b[first_item] = 9;
        cases.push(b);
        let mut b = bytes.clone();
        b[first_item + 5..first_item + 9].copy_from_slice(&u32::MAX.to_le_bytes());
        cases.push(b);
        let mut b = bytes.clone();
        b[14..18].copy_from_slice(&0u32.to_le_bytes());
        cases.push(b);
        for case in cases {
            assert_eq!(Journal::decode(&reseal(case)), Err(DecodeError::Corrupt));
        }
    }

    #[test]
    fn summary_reports_failures() {
        let paths = ["ux0:data/a", "ux0:data/b", "ux0:data/c", "ux0:data/d", "ux0:data/e"];
        let mut j = Journal::plan(3, &paths, strings(&paths)).unwrap();
        for (i, errno) in [(0, None), (1, Some(ENOSPC)), (2, Some(EIO)), (3, Some(ENOENT))] {
            j.mark_removing(i).unwrap();
            match errno {
                Some(errno) => j.mark_failed(i, errno).unwrap(),
                None => j.mark_done(i).unwrap(),
            }
        }
        assert_eq!(j.items[3].state, ItemState::Done);
        assert!(!j.is_finished());
        assert_eq!(
            j.summary(),
            Summary {
                done: 2,
                failed: 2,
                pending: 1,
                left: vec![
                    ("ux0:data/b".into(), ItemState::Failed(ENOSPC)),
                    ("ux0:data/c".into(), ItemState::Failed(EIO)),
                    ("ux0:data/e".into(), ItemState::Pending),
                ],
            }
        );
        j.mark_removing(4).unwrap();
        assert_eq!(j.summary().pending, 1);
        j.mark_done(4).unwrap();
        assert!(j.is_finished());
        assert_eq!(j.next(), None);
        let s = j.summary();
        assert_eq!((s.done, s.failed, s.pending, s.left.len()), (3, 2, 0, 2));
    }
}
