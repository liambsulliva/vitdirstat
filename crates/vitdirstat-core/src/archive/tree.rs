//! Turns a [`Listing`] into the scan [`Tree`], so an archive browses in the
//! same map and Largest views as a folder on the card.

use std::collections::HashMap;

use super::Listing;
use crate::tree::{Metric, NodeId, Tree};

pub struct ArchiveTree;

impl ArchiveTree {
    /// A tree rooted at `name` (the archive's file name) with every entry
    /// of `listing`, folders made for paths that only imply them. Sizes are
    /// unpacked bytes.
    pub fn build(listing: &Listing, name: &str) -> Tree {
        let mut tree = Tree::new(name, 0);
        let mut dirs: HashMap<String, NodeId> = HashMap::new();
        for entry in &listing.entries {
            let (parent_path, leaf) = match entry.path.rsplit_once('/') {
                Some((parent, leaf)) => (parent, leaf),
                None => ("", entry.path.as_str()),
            };
            let parent = dir_for(&mut tree, &mut dirs, parent_path);
            if entry.is_dir {
                dir_for(&mut tree, &mut dirs, &entry.path);
            } else {
                tree.add_file(parent, leaf, entry.size);
            }
        }
        tree.sort_children(Metric::Logical);
        tree
    }
}

fn dir_for(tree: &mut Tree, dirs: &mut HashMap<String, NodeId>, path: &str) -> NodeId {
    if path.is_empty() {
        return tree.root();
    }
    if let Some(&id) = dirs.get(path) {
        return id;
    }
    let (parent_path, leaf) = path.rsplit_once('/').unwrap_or(("", path));
    let parent = dir_for(tree, dirs, parent_path);
    let id = tree.add_dir(parent, leaf);
    dirs.insert(path.to_string(), id);
    id
}
