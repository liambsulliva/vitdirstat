//! The platform-free half of VitDirStat: the tree arena, the squarified
//! treemap layout, classification rules, `param.sfo` parsing, title
//! ownership, size formatting, text layout, the scan cache format, archive
//! reading and the file operation engine. It reads only from readers and
//! file systems the caller hands in and spawns no threads, so the same code
//! runs in host tests, on the Vita and in WebAssembly.

pub mod archive;
pub mod fileop;
pub mod format;
pub mod headbin;
pub mod install;
pub mod journal;
pub mod layout;
pub mod owner;
pub mod ownership;
pub mod palette;
pub mod pattern;
pub mod report;
pub mod rules;
pub mod sfo;
pub mod snapshot;
pub mod source;
pub mod text;
pub mod tree;
pub mod uninstall;
pub mod viewer;

#[cfg(test)]
mod edge_tests;

pub use layout::{Layout, Rect, Tile};
pub use rules::{Category, Classification, Protection, Rules};
pub use source::{DirSource, Entry, Walker};
pub use tree::{Metric, Node, NodeId, NodeKind, Tree};
