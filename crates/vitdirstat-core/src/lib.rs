//! The platform-free half of VitDirStat: the tree arena, the squarified
//! treemap layout, classification rules, `param.sfo` parsing, title
//! ownership, size formatting, text layout, the scan cache format and
//! archive reading. It reads only from readers the caller opens, never
//! the file system, and spawns no threads, so the same code runs in host
//! tests, on the Vita and in WebAssembly.

pub mod archive;
pub mod format;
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
pub mod viewer;

#[cfg(test)]
mod edge_tests;

pub use layout::{Layout, Rect, Tile};
pub use rules::{Category, Classification, Protection, Rules};
pub use source::{DirSource, Entry, Walker};
pub use tree::{Metric, Node, NodeId, NodeKind, Tree};
