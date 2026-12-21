//! The walking logic shared by the Vita scanner and host tests. A
//! [`DirSource`] reads one directory; the [`Walker`] decides what to read
//! next and feeds the tree. The walk is iterative, so deep trees can't
//! overflow the stack.

use std::collections::HashMap;

use crate::rules::Rules;
use crate::tree::{NodeId, Tree, flags, join};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    /// Logical size in bytes; ignored for directories.
    pub size: u64,
    pub is_dir: bool,
    /// Packed class from [`Walker::classify`]; 0 until then.
    pub class: u8,
    /// Last modified, in seconds since the Unix epoch (UTC), or 0 if unknown.
    pub mtime: u32,
}

impl Entry {
    pub fn new(name: &str, size: u64, is_dir: bool) -> Entry {
        Entry { name: name.into(), size, is_dir, class: 0, mtime: 0 }
    }

    pub fn with_mtime(mut self, mtime: u32) -> Entry {
        self.mtime = mtime;
        self
    }

    pub fn file(name: &str, size: u64) -> Entry {
        Entry::new(name, size, false)
    }

    pub fn dir(name: &str) -> Entry {
        Entry::new(name, 0, true)
    }
}

pub trait DirSource {
    type Error;

    /// Appends every entry of `path` to `out`, closing the directory before
    /// it returns. On an error, entries already appended still count.
    fn read_dir(&mut self, path: &str, out: &mut Vec<Entry>) -> Result<(), Self::Error>;
}

/// Walks a tree one directory at a time. The Vita app calls
/// [`Walker::next_dir`] and [`Walker::apply`] separately, so it can read a
/// directory without holding the lock on the shared tree.
#[derive(Debug, Default)]
pub struct Walker {
    pending: Vec<(NodeId, String)>,
    dirs_read: u64,
    errors: u64,
}

impl Walker {
    /// A walk of `tree` from its root.
    pub fn new(tree: &Tree) -> Walker {
        Walker { pending: vec![(tree.root(), tree.name(tree.root()).to_string())], dirs_read: 0, errors: 0 }
    }

    /// The next directory to read: its node and full path.
    pub fn next_dir(&mut self) -> Option<(NodeId, String)> {
        self.pending.pop()
    }

    /// Moves every queued directory into `out`, for a parallel scanner.
    pub fn drain_pending(&mut self, out: &mut Vec<(NodeId, String)>) {
        out.append(&mut self.pending);
    }

    pub fn is_done(&self) -> bool {
        self.pending.is_empty()
    }

    pub fn dirs_read(&self) -> u64 {
        self.dirs_read
    }

    pub fn errors(&self) -> u64 {
        self.errors
    }

    /// Fills in each entry's class. The Vita scanner calls this before
    /// taking the tree's lock, so matching rules doesn't block the frontend.
    pub fn classify(path: &str, entries: &mut [Entry], rules: &Rules) {
        if entries.is_empty() {
            return;
        }
        let mut classify = rules.in_folder(path, entries.len());
        for e in entries {
            e.class = classify(&e.name, e.is_dir);
        }
    }

    /// Adds the entries read from `dir` to the tree and queues its
    /// subdirectories. With `rules`, every new node gets its class;
    /// without, it keeps the class already in the entry.
    pub fn apply(&mut self, tree: &mut Tree, dir: NodeId, path: &str, entries: &[Entry], rules: Option<&Rules>) {
        let mut classify = rules.map(|r| r.in_folder(path, entries.len()));
        for e in entries {
            if e.name.is_empty() || e.name == "." || e.name == ".." {
                continue;
            }
            let id = if e.is_dir { tree.add_dir(dir, &e.name) } else { tree.add_file(dir, &e.name, e.size) };
            tree.node_mut(id).mtime = e.mtime;
            tree.node_mut(id).class = classify.as_mut().map_or(e.class, |f| f(&e.name, e.is_dir));
            if e.is_dir {
                let mut child = String::with_capacity(path.len() + e.name.len() + 1);
                child.push_str(path);
                join(&mut child, &e.name);
                self.pending.push((id, child));
            }
        }
        tree.node_mut(dir).flags |= flags::SCANNED;
        self.dirs_read += 1;
    }

    /// Marks a directory that failed to open or read to the end.
    pub fn fail(&mut self, tree: &mut Tree, dir: NodeId) {
        tree.node_mut(dir).flags |= flags::UNREADABLE;
        self.errors += 1;
    }

    /// Walks everything left, for sources that don't need to share the tree.
    pub fn run<S: DirSource>(&mut self, src: &mut S, tree: &mut Tree, rules: Option<&Rules>) {
        let mut entries = Vec::new();
        while let Some((dir, path)) = self.next_dir() {
            entries.clear();
            let result = src.read_dir(&path, &mut entries);
            self.apply(tree, dir, &path, &entries, rules);
            if result.is_err() {
                self.fail(tree, dir);
            }
        }
    }
}

/// A directory tree held in memory, for tests and the web mockup.
#[derive(Clone, Debug, Default)]
pub struct MemSource {
    dirs: HashMap<String, Vec<Entry>>,
}

impl MemSource {
    /// Adds a file at a full path such as `ux0:data/gtasa/main.obb`,
    /// creating its parent directories.
    pub fn file(&mut self, path: &str, size: u64) -> &mut Self {
        self.insert(path, Some(size));
        self
    }

    pub fn dir(&mut self, path: &str) -> &mut Self {
        self.insert(path, None);
        self
    }

    fn insert(&mut self, path: &str, size: Option<u64>) {
        let (device, rest) = path.split_once(':').expect("MemSource paths start with a device");
        let mut parent = format!("{device}:");
        let parts: Vec<&str> = rest.split('/').filter(|p| !p.is_empty()).collect();
        for (i, part) in parts.iter().enumerate() {
            let last = i == parts.len() - 1;
            let entries = self.dirs.entry(parent.clone()).or_default();
            if !entries.iter().any(|e| e.name == *part) {
                entries.push(match (last, size) {
                    (true, Some(s)) => Entry::file(part, s),
                    _ => Entry::dir(part),
                });
            }
            join(&mut parent, part);
        }
        if size.is_none() {
            self.dirs.entry(parent).or_default();
        }
    }
}

impl DirSource for MemSource {
    type Error = ();

    fn read_dir(&mut self, path: &str, out: &mut Vec<Entry>) -> Result<(), ()> {
        out.extend(self.dirs.get(path).ok_or(())?.iter().cloned());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::{Category, Classification, Subject};
    use crate::tree::Metric;

    #[test]
    fn walks_everything_and_totals_match() {
        let mut src = MemSource::default();
        src.file("ux0:app/PCSE00001/eboot.bin", 10)
            .file("ux0:app/PCSE00001/sce_sys/param.sfo", 2)
            .file("ux0:data/gtasa/main.obb", 3 << 30)
            .file("ux0:id.dat", 1)
            .dir("ux0:empty");
        let mut tree = Tree::new("ux0:", 0);
        let mut w = Walker::new(&tree);
        w.run(&mut src, &mut tree, None);
        assert!(w.is_done());
        assert_eq!(w.errors(), 0);
        assert_eq!(tree.node(tree.root()).size, 13 + (3 << 30));
        assert_eq!(tree.node(tree.root()).files, 4);
        assert_eq!(w.dirs_read(), 7);
    }

    #[test]
    fn entries_bring_their_modified_time() {
        struct Dated;
        impl DirSource for Dated {
            type Error = ();
            fn read_dir(&mut self, path: &str, out: &mut Vec<Entry>) -> Result<(), ()> {
                if path == "ux0:" {
                    out.push(Entry::dir("data").with_mtime(1_700_000_000));
                    out.push(Entry::file("a", 7).with_mtime(1_800_000_000));
                }
                Ok(())
            }
        }
        let mut tree = Tree::new("ux0:", 0);
        Walker::new(&tree).run(&mut Dated, &mut tree, None);
        let time = |name: &str| tree.node(tree.find(&format!("ux0:{name}")).unwrap()).mtime;
        assert_eq!((time("data"), time("a")), (1_700_000_000, 1_800_000_000));
        assert_eq!(tree.node(tree.root()).mtime, 0);
    }

    #[test]
    fn classifies_while_walking() {
        let mut src = MemSource::default();
        src.file("ux0:data/gtasa/main.obb", 5).file("ux0:temp/x", 1);
        let mut tree = Tree::new("ux0:", 0);
        let rules = Rules::builtin();
        Walker::new(&tree).run(&mut src, &mut tree, Some(&rules));
        tree.sort_children(Metric::Logical);
        let data = tree.children(tree.root()).find(|&c| tree.name(c) == "data").unwrap();
        let gtasa = tree.children(data).next().unwrap();
        let obb = tree.children(gtasa).next().unwrap();
        assert_eq!(Classification::unpack(tree.node(obb).class), (Category::Games, Some(5)));
    }

    #[test]
    fn classify_before_apply_gives_the_same_classes() {
        let rules = Rules::builtin();
        let mut entries = vec![Entry::file("x.vpk", 3), Entry::dir("tai")];
        Walker::classify("ux0:", &mut entries, &rules);
        let mut tree = Tree::new("ux0:", 0);
        let mut w = Walker::new(&tree);
        let (root, path) = w.next_dir().unwrap();
        w.apply(&mut tree, root, &path, &entries, None);
        let classes: Vec<_> = tree.children(root).map(|c| Classification::unpack(tree.node(c).class).0).collect();
        assert_eq!(classes, [Category::System, Category::Cruft]);
    }

    #[test]
    fn folder_rules_agree_with_full_paths_and_user_overrides() {
        let mut rules = Rules::with_user(
            r#"
            [[rule]]
            id = "family"
            path = ["ux0:custom/**", "{dev}:data/games/**"]
            category = "media"
            [[rule]]
            id = "table"
            data_table = true
            category = "apps"
            [[rule]]
            id = "wild"
            path = "*:foo*/**/ba?.exe"
            category = "saves"
            [[rule]]
            id = "owner"
            owner = "bubble"
            category = "media"
            [[rule]]
            id = "dir"
            path = "**/unlisted"
            dir = true
            category = "cruft"
            "#,
        ).unwrap();
        let deep = format!("ux0:{}", "deep/".repeat(34));
        for disabled in [false, true] {
            rules.set_category_enabled(Category::Apps, !disabled);
            rules.set_enabled("family", !disabled).unwrap();
            for path in ["ux0:", "uma0:/", "ur0:tai", "ux0:data/gtasa", "UX0:APP", "ux0:app/PCSA12345",
                "ux0:custom", "uma0:data/games", "test:fooBar/b", "ux0:roms/", &deep] {
                let mut entries = vec![
                    Entry::dir("PCSE00001"), Entry::dir("unlisted"), Entry::file("unlisted", 1), Entry::file("bar.exe", 2),
                    Entry::file("x.zip", 3), Entry::file("game.vpk", 4), Entry::file("試.bin", 5), Entry::dir("tai"),
                    Entry::file("a/b", 6), Entry::file("a:b", 7), Entry::file("", 0),
                ];
                Walker::classify(path, &mut entries, &rules);
                for entry in entries {
                    let mut full = path.to_string();
                    join(&mut full, &entry.name);
                    let want = rules.classify(&Subject::new(&full, entry.is_dir)).pack();
                    assert_eq!(entry.class, want, "{full}, disabled {disabled}");
                }
            }
        }
    }

    #[test]
    fn unreadable_directories_are_flagged_and_skipped() {
        struct Broken;
        impl DirSource for Broken {
            type Error = ();
            fn read_dir(&mut self, path: &str, out: &mut Vec<Entry>) -> Result<(), ()> {
                match path {
                    "ux0:" => {
                        out.push(Entry::dir("locked"));
                        out.push(Entry::file("a", 7));
                        Ok(())
                    }
                    _ => Err(()),
                }
            }
        }
        let mut tree = Tree::new("ux0:", 0);
        let mut w = Walker::new(&tree);
        w.run(&mut Broken, &mut tree, None);
        assert_eq!(w.errors(), 1);
        let locked = tree.children(tree.root()).find(|&c| tree.name(c) == "locked").unwrap();
        assert_ne!(tree.node(locked).flags & flags::UNREADABLE, 0);
        assert_eq!(tree.node(tree.root()).size, 7);
    }
}
