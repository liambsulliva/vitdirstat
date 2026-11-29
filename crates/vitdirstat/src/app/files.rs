//! Start menu rows for viewers, archives and installs: Open and Show
//! param.sfo, and the archive and install rows. T1's menu calls in here
//! for the selected item and runs what comes back.

use vitdirstat_core::viewer::Kind;
use vitdirstat_core::{NodeId, Tree};

use super::menu::{MenuItem, Row};
use super::{App, find_path, viewer};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    Open,
    ShowSfo,
}

/// Why nothing may read `path` right now, as the row's note.
fn read_block(path: &str) -> Option<String> {
    crate::usb::lock::check(path).err().map(|e| e.to_string())
}

/// `<folder>/sce_sys/param.sfo` and its size, when the scan saw one.
fn sfo_below(tree: &Tree, id: NodeId) -> Option<(String, u64)> {
    let path = format!("{}/sce_sys/param.sfo", tree.path(id));
    find_path(tree, &path).map(|s| (path, tree.node(s).size))
}

fn row(item: Item, label: impl Into<String>, why: Option<String>) -> Row {
    Row { item: MenuItem::Files(item), label: label.into(), disabled: why.is_some(), note: why }
}

impl App {
    pub(super) fn file_rows(&self, tree: &Tree, id: NodeId) -> Vec<Row> {
        let n = tree.node(id);
        let path = tree.path(id);
        let mut rows = Vec::new();
        if !n.is_dir() {
            rows.push(row(Item::Open, "Open", read_block(&path)));
        } else if sfo_below(tree, id).is_some() {
            rows.push(row(Item::ShowSfo, "Show param.sfo", read_block(&path)));
        }
        rows
    }

    pub(super) fn run_file_item(&mut self, item: Item, tree: &Tree) {
        let Some(id) = self.target() else { return };
        match item {
            Item::Open => {
                let path = tree.path(id);
                let kind = viewer::guess(tree.name(id));
                viewer::open(self, path, tree.node(id).size, kind);
            }
            Item::ShowSfo => {
                if let Some((path, size)) = sfo_below(tree, id) {
                    viewer::open(self, path, size, Kind::Sfo);
                }
            }
        }
    }
}
