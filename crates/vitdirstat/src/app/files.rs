//! Start menu rows for viewers, archives and installs. T3 fills this in.
use vitdirstat_core::{NodeId, Tree};
use super::App;
use super::menu::Row;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {}
impl App {
    pub(super) fn file_rows(&self, _tree: &Tree, _id: NodeId) -> Vec<Row> { Vec::new() }
    pub(super) fn run_file_item(&mut self, item: Item, _tree: &Tree) { match item {} }
}
