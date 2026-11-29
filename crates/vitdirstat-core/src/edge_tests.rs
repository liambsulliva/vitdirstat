//! File management at the edges: duplicate names, empty folders, names
//! with any characters, absurd sizes, folders that fail part-way and a
//! device that disappears mid-scan. Each case goes through the scan, the
//! layout, the cache and both reports.

use std::collections::HashMap;

use crate::layout::{Layout, Options, Rect};
use crate::report::{self, DeviceScan};
use crate::snapshot::{self, Meta};
use crate::source::{DirSource, Entry, Walker};
use crate::tree::{Metric, NodeKind, Tree};
use crate::{Rules, format};

const MAP: Rect = Rect::new(24, 92, 652, 388);

/// Returns exactly the entries it's given, duplicates included. A folder
/// can fail after its entries, and the whole source can go dead after a
/// number of reads, as a pulled card does.
#[derive(Default)]
struct Scripted {
    dirs: HashMap<String, Vec<Entry>>,
    failing: Vec<String>,
    dead_after: Option<usize>,
    reads: usize,
}

impl Scripted {
    fn put(&mut self, dir: &str, entry: Entry) -> &mut Self {
        self.dirs.entry(dir.to_string()).or_default().push(entry);
        self
    }
}

impl DirSource for Scripted {
    type Error = &'static str;

    fn read_dir(&mut self, path: &str, out: &mut Vec<Entry>) -> Result<(), &'static str> {
        self.reads += 1;
        if self.dead_after.is_some_and(|n| self.reads > n) {
            return Err("device removed");
        }
        out.extend(self.dirs.get(path).cloned().unwrap_or_default());
        if self.failing.iter().any(|f| f == path) {
            return Err("bad sector");
        }
        Ok(())
    }
}

fn scan(src: &mut Scripted) -> (Tree, Walker) {
    let mut tree = Tree::new("ux0:", 32 * 1024);
    let mut walker = Walker::new(&tree);
    walker.run(src, &mut tree, Some(&Rules::builtin()));
    tree.sort_children(Metric::Allocated);
    (tree, walker)
}

/// Lays out every folder in turn, as a person opening each one would,
/// and checks the tiles stay inside the map without overlapping.
fn lay_out_everywhere(tree: &Tree) {
    for metric in [Metric::Allocated, Metric::Logical] {
        let opts = Options { metric, ..Options::default() };
        for id in 0..tree.len() as u32 {
            if !tree.node(id).is_dir() {
                continue;
            }
            let l = Layout::new(tree, id, MAP, &opts);
            let top: Vec<_> = l.tiles.iter().filter(|t| t.depth == 1).collect();
            for (i, a) in top.iter().enumerate() {
                assert!(MAP.contains_rect(&a.rect), "{:?} leaves the map", a.rect);
                for b in &top[i + 1..] {
                    assert!(!a.rect.intersects(&b.rect), "{:?} overlaps {:?}", a.rect, b.rect);
                }
            }
        }
    }
}

/// The cache keeps every name and size exactly.
fn round_trip(tree: &Tree) {
    let meta = Meta { total: 1 << 40, free: 1 << 30, scanned_at: 1 };
    let (back, _) = snapshot::decode(&snapshot::encode(tree, &meta)).expect("cache didn't decode");
    assert_eq!(back.len(), tree.len());
    for id in 0..tree.len() as u32 {
        assert_eq!(back.path(id), tree.path(id));
        assert_eq!(back.node(id).size, tree.node(id).size);
        assert_eq!(back.node(id).allocated, tree.node(id).allocated);
    }
}

/// A minimal CSV reader: quoted fields, doubled quotes, line breaks inside
/// quotes.
fn parse_csv(text: &str) -> Vec<Vec<String>> {
    let (mut rows, mut row, mut field, mut quoted) = (Vec::new(), Vec::new(), String::new(), false);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match (c, quoted) {
            ('"', true) if chars.peek() == Some(&'"') => {
                field.push('"');
                chars.next();
            }
            ('"', _) => quoted = !quoted,
            (',', false) => row.push(std::mem::take(&mut field)),
            ('\n', false) => {
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
            }
            (c, _) => field.push(c),
        }
    }
    rows
}

fn reports(tree: &Tree) -> (String, Vec<Vec<String>>) {
    let d = [DeviceScan { tree, total: 1 << 40, free: 1 << 30 }];
    let md = report::markdown(&d, "2026-11-28", Metric::Allocated);
    let csv = parse_csv(&report::csv(&d, Metric::Allocated, &|_| String::new()));
    (md, csv)
}

#[test]
fn duplicate_names_stay_separate_items() {
    let mut src = Scripted::default();
    src.put("ux0:", Entry::file("save.dat", 10_000))
        .put("ux0:", Entry::file("save.dat", 20_000))
        .put("ux0:", Entry::dir("data"))
        .put("ux0:", Entry::dir("data"))
        .put("ux0:data", Entry::file("a.bin", 5_000_000));
    let (tree, walker) = scan(&mut src);
    assert_eq!(walker.errors(), 0);
    let root = tree.node(tree.root());
    let names: Vec<_> = tree.children(tree.root()).map(|c| tree.name(c)).collect();
    assert_eq!(names.iter().filter(|n| **n == "save.dat").count(), 2);
    assert_eq!(names.iter().filter(|n| **n == "data").count(), 2);
    // Both copies of data/ were read, so a.bin counts twice, as on disk.
    assert_eq!(root.size, 10_000 + 20_000 + 2 * 5_000_000);
    assert_eq!(root.files, 4);
    lay_out_everywhere(&tree);
    round_trip(&tree);
    let (_, csv) = reports(&tree);
    assert_eq!(csv.len(), 1 + 4);
}

#[test]
fn empty_folders_and_an_empty_device() {
    let mut src = Scripted::default();
    src.put("ux0:", Entry::dir("empty"))
        .put("ux0:", Entry::dir("nested"))
        .put("ux0:nested", Entry::dir("deeper"))
        .put("ux0:nested/deeper", Entry::dir("deepest"));
    let (tree, _) = scan(&mut src);
    let root = tree.node(tree.root());
    assert_eq!((root.size, root.files), (0, 0));
    // Each folder takes a cluster on disk, so they show by space on disk
    // and vanish by logical size.
    assert_eq!(root.allocated, 4 * 32 * 1024);
    assert!(Layout::new(&tree, tree.root(), MAP, &Options { metric: Metric::Logical, ..Options::default() }).tiles.is_empty());
    lay_out_everywhere(&tree);
    round_trip(&tree);
    let (md, csv) = reports(&tree);
    assert!(md.contains("in 0 files"));
    assert_eq!(csv.len(), 1);

    let (bare, _) = scan(&mut Scripted::default());
    assert_eq!(bare.len(), 1);
    lay_out_everywhere(&bare);
    round_trip(&bare);
    let (md, _) = reports(&bare);
    assert!(md.contains("## ux0"));
}

#[test]
fn names_with_any_characters_survive_everything() {
    let odd = [
        "日本語のセーブ.dat",
        "emoji 🎮 game.vpk",
        "comma, in name.txt",
        "quote \"in\" name.txt",
        "pipe | name.md",
        "back`tick.txt",
        "new\nline.txt",
        "percent %s %d.txt",
        ".hidden",
        "trailing space ",
        "Ünïcödé Ñame.bin",
    ];
    let long = "x".repeat(300);
    let mut src = Scripted::default();
    for (i, name) in odd.iter().enumerate() {
        src.put("ux0:", Entry::file(name, 1000 * (i as u64 + 1)));
    }
    src.put("ux0:", Entry::dir("dir, with \"odd\" name"))
        .put("ux0:dir, with \"odd\" name", Entry::file(&long, 777));
    let (tree, walker) = scan(&mut src);
    assert_eq!(walker.errors(), 0);
    for name in odd {
        assert!(tree.children(tree.root()).any(|c| tree.name(c) == name), "{name:?} went missing");
    }
    lay_out_everywhere(&tree);
    round_trip(&tree);
    let (md, csv) = reports(&tree);
    // Every file is one CSV row whose path reads back exactly.
    assert_eq!(csv.len(), 1 + odd.len() + 1);
    for name in odd {
        let path = format!("ux0:{name}");
        assert!(csv.iter().any(|r| r[0] == path), "{name:?} is missing from the CSV");
    }
    assert!(csv.iter().all(|r| r.len() == 5), "a row split into the wrong number of fields");
    // The Markdown table keeps one row per line: no name broke it.
    let table_rows = md.lines().filter(|l| l.starts_with("| `")).count();
    assert_eq!(table_rows, odd.len() + 1);
}

#[test]
fn absurd_sizes_saturate_instead_of_crashing() {
    let mut src = Scripted::default();
    src.put("ux0:", Entry::file("huge-a", u64::MAX))
        .put("ux0:", Entry::file("huge-b", u64::MAX))
        .put("ux0:", Entry::file("normal", 4096));
    let (tree, _) = scan(&mut src);
    assert_eq!(tree.node(tree.root()).size, u64::MAX);
    assert_eq!(tree.node(tree.root()).allocated, u64::MAX);
    lay_out_everywhere(&tree);
    round_trip(&tree);
    assert!(!format::size(u64::MAX).is_empty());
    let _ = reports(&tree);
}

#[test]
fn a_folder_that_fails_part_way_keeps_what_was_read() {
    let mut src = Scripted::default();
    src.put("ux0:", Entry::dir("bad"))
        .put("ux0:", Entry::dir("good"))
        .put("ux0:bad", Entry::file("first.bin", 1000))
        .put("ux0:good", Entry::file("fine.bin", 2000));
    src.failing.push("ux0:bad".into());
    let (tree, walker) = scan(&mut src);
    assert_eq!(walker.errors(), 1);
    let bad = tree.children(tree.root()).find(|&c| tree.name(c) == "bad").unwrap();
    assert!(tree.node(bad).flags & crate::tree::flags::UNREADABLE != 0);
    assert_eq!(tree.node(bad).size, 1000, "the entries before the error count");
    assert_eq!(tree.node(tree.root()).size, 3000, "the rest of the scan carried on");
    lay_out_everywhere(&tree);
    round_trip(&tree);
}

#[test]
fn a_device_removed_mid_scan_ends_the_scan_cleanly() {
    let mut src = Scripted::default();
    for d in 0..20 {
        src.put("ux0:", Entry::dir(&format!("d{d}")));
        src.put(&format!("ux0:d{d}"), Entry::file("f.bin", 100));
    }
    src.dead_after = Some(5);
    let (tree, walker) = scan(&mut src);
    // The root and four folders were read; the other sixteen are marked
    // unreadable, and the walk still ends.
    assert!(walker.is_done());
    assert_eq!(walker.errors(), 16);
    assert_eq!(tree.node(tree.root()).files, 4);
    let unreadable = tree
        .children(tree.root())
        .filter(|&c| tree.node(c).kind == NodeKind::Dir && tree.node(c).flags & crate::tree::flags::UNREADABLE != 0)
        .count();
    assert_eq!(unreadable, 16);
    lay_out_everywhere(&tree);
    round_trip(&tree);
}
