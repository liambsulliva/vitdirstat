//! The exported report: a readable Markdown summary and a CSV of every
//! file, built from finished scans. Writing the files is the frontend's
//! job (spec, "Export").

use std::fmt::Write;

use crate::format;
use crate::rules::{Category, Classification};
use crate::tree::{Metric, NodeId, NodeKind, Tree};

/// One scanned device as the report sees it.
pub struct DeviceScan<'a> {
    pub tree: &'a Tree,
    pub total: u64,
    pub free: u64,
}

/// How many of the largest files the summary lists per device.
const LARGEST: usize = 20;

/// The summary: per device, its space, its categories and its largest files.
pub fn markdown(devices: &[DeviceScan], date: &str, metric: Metric) -> String {
    let mut out = format!("# VitDirStat report, {date}\n");
    for d in devices {
        let tree = d.tree;
        let name = tree.name(tree.root()).trim_end_matches(':');
        let used = d.total.saturating_sub(d.free);
        let _ = write!(
            out,
            "\n## {name}\n\n{} of {} is used and {} is free, and the scan counted {} in {} files.\n\n",
            format::size(used),
            format::size(d.total),
            format::size(d.free),
            format::size(tree.scanned(metric)),
            tree.node(tree.root()).files,
        );
        out.push_str("| Category | Size | Share |\n|---|---:|---:|\n");
        let totals = category_totals(tree, metric);
        let scanned = tree.scanned(metric);
        for c in Category::ALL {
            let bytes = totals[c as usize];
            if bytes > 0 {
                let _ = writeln!(out, "| {} | {} | {} |", c.name(), format::size(bytes), format::percent(bytes, scanned));
            }
        }
        out.push_str("\n### Largest files\n\n| File | Size | Category |\n|---|---:|---|\n");
        for id in largest_files(tree, metric) {
            let _ = writeln!(
                out,
                "| `{}` | {} | {} |",
                cell(&tree.path(id)),
                format::size(tree.node(id).measure(metric)),
                label(tree.node(id).class)
            );
        }
    }
    out
}

/// Every file on every device: path, size in bytes, category, subtype and
/// owner, which `owner` names for a path (empty when nobody owns it).
pub fn csv(devices: &[DeviceScan], metric: Metric, owner: &dyn Fn(&str) -> String) -> String {
    csv_paced(devices, metric, &mut |p| owner(p), &mut || {})
}

/// How many rows [`csv_paced`] writes between calls to its `pace`.
pub const PACE_ROWS: usize = 1024;

/// [`csv`] with an owner lookup that may keep state, such as a cache, and
/// `pace` called every [`PACE_ROWS`] rows, so a frontend can give the CPU
/// back while a large card's report is built.
pub fn csv_paced(devices: &[DeviceScan], metric: Metric, owner: &mut dyn FnMut(&str) -> String, pace: &mut dyn FnMut()) -> String {
    let files: usize = devices.iter().map(|d| d.tree.node(d.tree.root()).files as usize).sum();
    let mut out = String::with_capacity(32 + files * 96);
    out.push_str("path,size,category,subtype,owner\n");
    let mut rows = 0usize;
    for d in devices {
        let tree = d.tree;
        for id in 0..tree.len() as NodeId {
            let n = tree.node(id);
            if n.kind != NodeKind::File {
                continue;
            }
            rows += 1;
            if rows % PACE_ROWS == 0 {
                pace();
            }
            let (cat, sub) = Classification::unpack(n.class);
            let subtype = sub.map_or("", |s| cat.subtype_name(s));
            let path = tree.path(id);
            let _ = writeln!(out, "{},{},{},{},{}", field(&path), n.measure(metric), cat.name(), field(subtype), field(&owner(&path)));
        }
    }
    out
}

fn label(class: u8) -> String {
    let (cat, sub) = Classification::unpack(class);
    match sub {
        Some(s) => format!("{} › {}", cat.name(), cat.subtype_name(s)),
        None => cat.name().to_string(),
    }
}

/// A Markdown table cell: pipes escaped and line breaks turned into
/// spaces, so an odd file name can't break the table.
fn cell(s: &str) -> String {
    s.replace('|', "\\|").replace(['\n', '\r'], " ").replace('`', "'")
}

/// A CSV field, quoted when it holds a comma, a quote or a line break.
fn field(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s.to_string() }
}

fn category_totals(tree: &Tree, metric: Metric) -> [u64; 7] {
    let mut totals = [0u64; 7];
    for id in 0..tree.len() as NodeId {
        let n = tree.node(id);
        if n.kind == NodeKind::File {
            let t = &mut totals[Classification::unpack(n.class).0 as usize];
            *t = t.saturating_add(n.measure(metric));
        }
    }
    totals
}

fn largest_files(tree: &Tree, metric: Metric) -> Vec<NodeId> {
    let mut files: Vec<(u64, NodeId)> = (0..tree.len() as NodeId)
        .filter(|&id| tree.node(id).kind == NodeKind::File)
        .map(|id| (tree.node(id).measure(metric), id))
        .collect();
    files.sort_unstable_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    files.into_iter().take(LARGEST).map(|(_, id)| id).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::{MemSource, Walker};

    fn scanned() -> Tree {
        let mut src = MemSource::default();
        src.file("ux0:app/PCSE00001/eboot.bin", 5_000_000)
            .file("ux0:data/odd, \"name\".bin", 1000)
            .file("ux0:music/a.mp3", 3_000_000)
            .file("ux0:picture/b.png", 20_000);
        let mut tree = Tree::new("ux0:", 0);
        Walker::new(&tree).run(&mut src, &mut tree, Some(&crate::Rules::builtin()));
        tree.sort_children(Metric::Logical);
        tree
    }

    #[test]
    fn markdown_lists_space_categories_and_files() {
        let tree = scanned();
        let md = markdown(&[DeviceScan { tree: &tree, total: 64 << 30, free: 40 << 30 }], "2026-11-28", Metric::Logical);
        assert!(md.starts_with("# VitDirStat report, 2026-11-28\n\n## ux0\n\n24.0 GB of 64.0 GB is used and 40.0 GB is free, and the scan counted"));
        assert!(md.contains("4 files"));
        assert!(md.contains("| Media | "));
        let eboot = md.find("ux0:app/PCSE00001/eboot.bin").unwrap();
        let mp3 = md.find("ux0:music/a.mp3").unwrap();
        assert!(eboot < mp3, "largest first");
    }

    #[test]
    fn csv_has_one_quoted_row_per_file() {
        let tree = scanned();
        let csv = csv(&[DeviceScan { tree: &tree, total: 0, free: 0 }], Metric::Logical, &|p| {
            if p.starts_with("ux0:app/") { "Some Game".into() } else { String::new() }
        });
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(lines[0], "path,size,category,subtype,owner");
        assert_eq!(lines.len(), 5);
        assert!(csv.contains("\"ux0:data/odd, \"\"name\"\".bin\",1000,"), "{csv}");
        assert!(csv.contains("ux0:music/a.mp3,3000000,Media,Music,\n"));
        assert!(csv.contains("ux0:app/PCSE00001/eboot.bin,5000000,") && csv.contains(",Some Game\n"));
    }

    /// The CSV asks for owners through the cache, so a card of 126,000
    /// files in 300 folders asks a few hundred times, and `pace` runs every
    /// PACE_ROWS rows.
    #[test]
    fn a_large_csv_paces_itself_and_asks_each_folder_once() {
        let (tree, titles) = crate::ownership::tests::big_card();
        let rules = crate::rules::Rules::builtin();
        let asked = std::cell::Cell::new(0usize);
        let mut owner = crate::ownership::cached_owner(|p: &str| {
            asked.set(asked.get() + 1);
            crate::ownership::owner_name(p, &titles, &rules)
        });
        let mut paced = 0usize;
        let list = [DeviceScan { tree: &tree, total: 1 << 36, free: 1 << 35 }];
        let csv = csv_paced(&list, Metric::Allocated, &mut owner, &mut || paced += 1);
        let rows = csv.lines().count() - 1;
        assert_eq!(rows, 126_000);
        assert_eq!(paced, rows / PACE_ROWS);
        assert!(asked.get() < 1000, "asked {} times", asked.get());
        assert!(csv.lines().any(|l| l.starts_with("ux0:data/") && !l.ends_with(',')), "data folders still get owners");
    }
}
