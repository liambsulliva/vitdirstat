//! An arena of nodes for one scanned device. Names live in one shared
//! string buffer and children are singly linked, so a node is 48 bytes and a
//! card with 300k entries fits in about 17 MB.

pub type NodeId = u32;

pub const NO_NODE: NodeId = u32::MAX;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum NodeKind {
    Dir,
    File,
    /// The grey block that stands for the part of the device the scan has
    /// not reached yet.
    Unscanned,
}

/// Which size the layout and totals use.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Metric {
    /// Each file rounded up to the device's cluster size.
    #[default]
    Allocated,
    Logical,
}

pub mod flags {
    /// The directory could not be opened or read to the end.
    pub const UNREADABLE: u8 = 1 << 0;
    /// The walker has read this directory's entries.
    pub const SCANNED: u8 = 1 << 1;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Node {
    /// Logical bytes of this file, or of everything below this directory.
    pub size: u64,
    /// Bytes on disk, rounded up per file to the cluster size.
    pub allocated: u64,
    pub parent: NodeId,
    pub first_child: NodeId,
    pub next_sibling: NodeId,
    /// Files below a directory, or 1 for a file.
    pub files: u32,
    pub(crate) name_offset: u32,
    pub(crate) name_len: u16,
    pub kind: NodeKind,
    pub flags: u8,
    /// Category and subtype packed by [`crate::rules::Classification::pack`].
    pub class: u8,
    /// When the entry was last modified, in seconds since the Unix epoch
    /// (UTC), or 0 if unknown. It fits in the padding, so a node stays 48
    /// bytes.
    pub mtime: u32,
}

impl Node {
    pub fn is_dir(&self) -> bool {
        self.kind == NodeKind::Dir
    }

    pub fn measure(&self, metric: Metric) -> u64 {
        match metric {
            Metric::Allocated => self.allocated,
            Metric::Logical => self.size,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tree {
    pub(crate) nodes: Vec<Node>,
    pub(crate) names: String,
    pub(crate) cluster: u64,
    pub(crate) unscanned: NodeId,
}

impl Tree {
    /// A tree holding only its root directory, for example `ux0:`.
    /// `cluster` is the device's cluster size in bytes; 0 means unknown and
    /// counts logical bytes.
    pub fn new(root_name: &str, cluster: u64) -> Tree {
        let mut tree = Tree { nodes: Vec::new(), names: String::new(), cluster, unscanned: NO_NODE };
        tree.restart(root_name);
        tree
    }

    pub fn restart(&mut self, root_name: &str) {
        self.nodes.clear();
        self.names.clear();
        self.unscanned = NO_NODE;
        self.push(NO_NODE, root_name, NodeKind::Dir, 0);
    }

    pub fn root(&self) -> NodeId {
        0
    }

    pub fn cluster(&self) -> u64 {
        self.cluster
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.len() <= 1
    }

    pub fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id as usize]
    }

    pub fn node_mut(&mut self, id: NodeId) -> &mut Node {
        &mut self.nodes[id as usize]
    }

    pub fn name(&self, id: NodeId) -> &str {
        let n = &self.nodes[id as usize];
        let start = n.name_offset as usize;
        &self.names[start..start + n.name_len as usize]
    }

    /// Rounds a file size up to whole clusters. exFAT gives an empty file
    /// no cluster at all.
    pub fn allocated_size(&self, size: u64) -> u64 {
        if self.cluster == 0 || size == 0 {
            return size;
        }
        size.div_ceil(self.cluster).saturating_mul(self.cluster)
    }

    pub fn add_dir(&mut self, parent: NodeId, name: &str) -> NodeId {
        let id = self.push(parent, name, NodeKind::Dir, 0);
        // A directory's own entries take at least one cluster.
        self.add_to_ancestors(id, 0, self.cluster, 0);
        id
    }

    pub fn add_file(&mut self, parent: NodeId, name: &str, size: u64) -> NodeId {
        let allocated = self.allocated_size(size);
        let id = self.push(parent, name, NodeKind::File, 0);
        self.add_to_ancestors(id, size, allocated, 1);
        id
    }

    /// Sets the root's "not scanned yet" block to `bytes`, creating it on
    /// first use. 0 hides it from the layout.
    pub fn set_unscanned(&mut self, bytes: u64) {
        if self.unscanned == NO_NODE {
            if bytes == 0 {
                return;
            }
            self.unscanned = self.push(self.root(), "", NodeKind::Unscanned, 0);
        }
        let id = self.unscanned;
        let old = self.nodes[id as usize].size;
        let root = &mut self.nodes[0];
        root.size = root.size.saturating_sub(old).saturating_add(bytes);
        root.allocated = root.allocated.saturating_sub(old).saturating_add(bytes);
        let n = &mut self.nodes[id as usize];
        n.size = bytes;
        n.allocated = bytes;
    }

    /// Bytes counted by the scan, without the unscanned block.
    pub fn scanned(&self, metric: Metric) -> u64 {
        let total = self.nodes[0].measure(metric);
        match self.unscanned {
            NO_NODE => total,
            id => total.saturating_sub(self.nodes[id as usize].size),
        }
    }

    pub fn children(&self, id: NodeId) -> Children<'_> {
        Children { tree: self, next: self.nodes[id as usize].first_child }
    }

    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        match self.nodes[id as usize].parent {
            NO_NODE => None,
            p => Some(p),
        }
    }

    /// The full path, for example `ux0:data/gtasa/main.obb`.
    pub fn path(&self, id: NodeId) -> String {
        let mut chain = Vec::new();
        let mut at = id;
        while at != NO_NODE {
            chain.push(at);
            at = self.nodes[at as usize].parent;
        }
        let mut path = String::new();
        for &n in chain.iter().rev() {
            join(&mut path, self.name(n));
        }
        path
    }

    /// Relinks every sibling list largest first, by `metric`. Ties keep
    /// name order so two scans of one card lay out the same.
    pub fn sort_children(&mut self, metric: Metric) {
        self.sort_children_batch(metric, 0, usize::MAX);
    }

    //* finish each sibling list before handing the tree back to the UI
    pub fn sort_children_batch(&mut self, metric: Metric, start: usize, mut budget: usize) -> usize {
        let mut kids = Vec::new();
        for id in start..self.nodes.len() {
            if self.nodes[id].first_child == NO_NODE {
                continue;
            }
            kids.clear();
            kids.extend(self.children(id as NodeId));
            kids.sort_by(|&a, &b| {
                let (na, nb) = (&self.nodes[a as usize], &self.nodes[b as usize]);
                nb.measure(metric).cmp(&na.measure(metric)).then_with(|| self.name(a).cmp(self.name(b)))
            });
            self.nodes[id].first_child = kids[0];
            for pair in kids.windows(2) {
                self.nodes[pair[0] as usize].next_sibling = pair[1];
            }
            self.nodes[*kids.last().unwrap() as usize].next_sibling = NO_NODE;
            if kids.len() >= budget {
                return id + 1;
            }
            budget -= kids.len();
        }
        self.nodes.len()
    }

    /// The node at `path`, such as `ux0:data/gamex`, when the tree has
    /// it. Names match as the card does, ignoring ASCII case.
    pub fn find(&self, path: &str) -> Option<NodeId> {
        let root = self.name(self.root());
        let rest = path.strip_prefix(root).or_else(|| {
            (path.len() >= root.len() && path[..root.len()].eq_ignore_ascii_case(root)).then(|| &path[root.len()..])
        })?;
        let mut at = self.root();
        for part in rest.split('/').filter(|p| !p.is_empty()) {
            at = self.children(at).find(|&c| self.name(c).eq_ignore_ascii_case(part))?;
        }
        Some(at)
    }

    /// A copy of this tree with folder `dir`'s contents replaced by the
    /// children of `sub`'s root, a fresh scan of that folder, and the sizes
    /// above it adjusted. Returns the new tree and, for every old node, its
    /// id in the new one: inside `dir`, an entry still there keeps its
    /// mapping by name, and one that's gone maps to [`NO_NODE`].
    pub fn graft(&self, dir: NodeId, sub: &Tree) -> (Tree, Vec<NodeId>) {
        let mut out = Tree::new(self.name(self.root()), self.cluster);
        let mut map = vec![NO_NODE; self.nodes.len()];
        // A folder counts a cluster for its own entries (see `add_dir`); a
        // fresh scan's root doesn't.
        let own = if dir == self.root() { 0 } else { self.cluster };
        let fresh_allocated = sub.nodes[sub.root() as usize].allocated.saturating_add(own);
        let mut new_of_sub = vec![NO_NODE; sub.nodes.len()];
        {
            let (src, dst) = (&self.nodes[0], &mut out.nodes[0]);
            (dst.size, dst.allocated, dst.files, dst.flags, dst.class, dst.kind, dst.mtime) =
                (src.size, src.allocated, src.files, src.flags, src.class, src.kind, src.mtime);
        }
        map[0] = 0;
        // (from `sub`, source id, new parent). Children go on the stack in
        // order and come off reversed; `push` puts each first among its
        // siblings, so they end up in their original order.
        let mut stack: Vec<(bool, NodeId, NodeId)> = Vec::new();
        let kids = |tree: &Tree, id: NodeId| tree.children(id).collect::<Vec<_>>();
        let push_kids = |stack: &mut Vec<(bool, NodeId, NodeId)>, from_sub: bool, ids: Vec<NodeId>, parent: NodeId| {
            stack.extend(ids.into_iter().map(|c| (from_sub, c, parent)));
        };
        if dir == self.root() {
            push_kids(&mut stack, true, kids(sub, sub.root()), 0);
        } else {
            push_kids(&mut stack, false, kids(self, 0), 0);
        }
        while let Some((from_sub, id, parent)) = stack.pop() {
            let tree = if from_sub { sub } else { self };
            let n = &tree.nodes[id as usize];
            let new = out.push(parent, tree.name(id), n.kind, n.flags);
            {
                let o = &mut out.nodes[new as usize];
                (o.size, o.allocated, o.files, o.class, o.mtime) = (n.size, n.allocated, n.files, n.class, n.mtime);
            }
            if from_sub {
                new_of_sub[id as usize] = new;
                push_kids(&mut stack, true, kids(sub, id), new);
            } else {
                map[id as usize] = new;
                if id == dir {
                    let r = &sub.nodes[sub.root() as usize];
                    let o = &mut out.nodes[new as usize];
                    (o.size, o.allocated, o.files, o.flags) = (r.size, fresh_allocated, r.files, r.flags);
                    push_kids(&mut stack, true, kids(sub, sub.root()), new);
                } else {
                    push_kids(&mut stack, false, kids(self, id), new);
                }
            }
        }
        // The folder's new totals reach every folder above it.
        let (old, fresh) = (&self.nodes[dir as usize], &sub.nodes[sub.root() as usize]);
        let delta = |a: u64, b: u64| b as i128 - a as i128;
        let (ds, da, df) = (delta(old.size, fresh.size), delta(old.allocated, fresh_allocated), delta(old.files as u64, fresh.files as u64));
        if dir == self.root() {
            let o = &mut out.nodes[0];
            (o.size, o.allocated, o.files, o.flags) = (fresh.size, fresh.allocated, fresh.files, fresh.flags);
        } else {
            let mut at = out.nodes[map[dir as usize] as usize].parent;
            while at != NO_NODE {
                let n = &mut out.nodes[at as usize];
                n.size = (n.size as i128 + ds).max(0) as u64;
                n.allocated = (n.allocated as i128 + da).max(0) as u64;
                n.files = (n.files as i128 + df).clamp(0, u32::MAX as i128) as u32;
                at = n.parent;
            }
        }
        if self.unscanned != NO_NODE {
            out.unscanned = map[self.unscanned as usize];
        }
        // Inside the folder, old entries map to the fresh ones by name.
        let mut pairs = vec![(dir, sub.root())];
        while let Some((old_id, sub_id)) = pairs.pop() {
            map[old_id as usize] = if old_id == dir { map[dir as usize] } else { new_of_sub[sub_id as usize] };
            let fresh: std::collections::HashMap<String, NodeId> =
                sub.children(sub_id).map(|c| (sub.name(c).to_ascii_lowercase(), c)).collect();
            for c in self.children(old_id) {
                match fresh.get(&self.name(c).to_ascii_lowercase()) {
                    Some(&f) => pairs.push((c, f)),
                    None => {
                        let mut gone = vec![c];
                        while let Some(g) = gone.pop() {
                            map[g as usize] = NO_NODE;
                            gone.extend(self.children(g));
                        }
                    }
                }
            }
        }
        (out, map)
    }

    /// Copies `devices` under one new root with an empty name, for the "All"
    /// view. Paths below it still start at the device, such as `ux0:app`.
    /// Node `id` of device `d` becomes `offsets[d] + id`.
    pub fn combine(devices: &[&Tree]) -> (Tree, Vec<NodeId>) {
        let mut all = Tree::new("", 0);
        let mut offsets = Vec::with_capacity(devices.len());
        for d in devices {
            let offset = all.nodes.len() as NodeId;
            let names = all.names.len() as u32;
            offsets.push(offset);
            all.names.push_str(&d.names);
            let shift = |id: NodeId| if id == NO_NODE { NO_NODE } else { id + offset };
            for n in &d.nodes {
                all.nodes.push(Node {
                    parent: shift(n.parent),
                    first_child: shift(n.first_child),
                    next_sibling: shift(n.next_sibling),
                    name_offset: n.name_offset + names,
                    ..*n
                });
            }
            let root = &mut all.nodes[offset as usize];
            root.parent = 0;
            let top = &mut all.nodes[0];
            top.size += d.nodes[0].size;
            top.allocated += d.nodes[0].allocated;
            top.files += d.nodes[0].files;
        }
        // Link the device roots in order, so the view lists them as given.
        for pair in offsets.windows(2) {
            all.nodes[pair[0] as usize].next_sibling = pair[1];
        }
        if let Some(&last) = offsets.last() {
            all.nodes[last as usize].next_sibling = NO_NODE;
        }
        all.nodes[0].first_child = offsets.first().copied().unwrap_or(NO_NODE);
        all.nodes[0].flags = flags::SCANNED;
        (all, offsets)
    }

    /// A copy of `id` and everything below it, its root named by `id`'s
    /// full path, so every path in the copy is the path on the card. Sizes,
    /// counts, flags and classes are copied as they are; children keep
    /// their order.
    pub fn subtree(&self, id: NodeId) -> Tree {
        let mut out = Tree { nodes: Vec::new(), names: String::new(), cluster: self.cluster, unscanned: NO_NODE };
        // (old id, new parent), children pushed in reverse so the copy
        // links them in the same order.
        let mut stack = vec![(id, NO_NODE)];
        while let Some((old, parent)) = stack.pop() {
            let n = &self.nodes[old as usize];
            let name = if parent == NO_NODE { self.path(old) } else { self.name(old).to_string() };
            let new = out.push(parent, &name, n.kind, n.flags);
            let copy = &mut out.nodes[new as usize];
            (copy.size, copy.allocated, copy.files, copy.class, copy.mtime) = (n.size, n.allocated, n.files, n.class, n.mtime);
            let start = stack.len();
            stack.extend(self.children(old).map(|c| (c, new)));
            stack[start..].reverse();
        }
        // `push` links each new child first; put them back in order.
        for i in 0..out.nodes.len() {
            let mut kids = Vec::new();
            let mut c = out.nodes[i].first_child;
            while c != NO_NODE {
                kids.push(c);
                c = out.nodes[c as usize].next_sibling;
            }
            kids.reverse();
            let mut next = NO_NODE;
            for &k in kids.iter().rev() {
                out.nodes[k as usize].next_sibling = next;
                next = k;
            }
            out.nodes[i].first_child = next;
        }
        out
    }

    fn push(&mut self, parent: NodeId, name: &str, kind: NodeKind, flags: u8) -> NodeId {
        let id = self.nodes.len() as NodeId;
        let name_len = name.len().min(u16::MAX as usize);
        let name = &name[..floor_char_boundary(name, name_len)];
        let name_offset = self.names.len() as u32;
        self.names.push_str(name);
        let next_sibling = if parent == NO_NODE {
            NO_NODE
        } else {
            let p = &mut self.nodes[parent as usize];
            std::mem::replace(&mut p.first_child, id)
        };
        self.nodes.push(Node {
            size: 0,
            allocated: 0,
            parent,
            first_child: NO_NODE,
            next_sibling,
            files: 0,
            name_offset,
            name_len: name.len() as u16,
            kind,
            flags,
            class: 0,
            mtime: 0,
        });
        id
    }

    fn add_to_ancestors(&mut self, id: NodeId, size: u64, allocated: u64, files: u32) {
        let mut at = id;
        while at != NO_NODE {
            // A damaged sector can report any size; saturate rather than
            // wrap or panic.
            let n = &mut self.nodes[at as usize];
            n.size = n.size.saturating_add(size);
            n.allocated = n.allocated.saturating_add(allocated);
            n.files = n.files.saturating_add(files);
            at = n.parent;
        }
    }
}

/// Appends one path component. A device root such as `ux0:` takes the next
/// name with no slash, the spelling tailscale-vita found reliable for writes.
pub fn join(path: &mut String, name: &str) {
    if !path.is_empty() && !path.ends_with(':') && !path.ends_with('/') {
        path.push('/');
    }
    path.push_str(name);
}

fn floor_char_boundary(s: &str, mut i: usize) -> usize {
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

pub struct Children<'a> {
    tree: &'a Tree,
    next: NodeId,
}

impl Iterator for Children<'_> {
    type Item = NodeId;

    fn next(&mut self) -> Option<NodeId> {
        if self.next == NO_NODE {
            return None;
        }
        let id = self.next;
        self.next = self.tree.nodes[id as usize].next_sibling;
        Some(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1 << 30;

    #[test]
    fn a_node_stays_48_bytes() {
        assert_eq!(std::mem::size_of::<Node>(), 48);
    }

    #[test]
    fn copies_keep_modified_times() {
        let mut t = Tree::new("ux0:", 0);
        let data = t.add_dir(t.root(), "data");
        let kept = t.add_file(t.root(), "kept.txt", 1);
        let old = t.add_file(data, "old.txt", 1);
        t.node_mut(data).mtime = 10;
        t.node_mut(kept).mtime = 20;
        t.node_mut(old).mtime = 30;
        let mut sub = Tree::new("ux0:data", 0);
        let new = sub.add_file(sub.root(), "new.txt", 2);
        sub.node_mut(new).mtime = 40;
        let (g, _) = t.graft(data, &sub);
        let time = |tree: &Tree, path: &str| tree.node(tree.find(path).unwrap()).mtime;
        assert_eq!((time(&g, "ux0:data"), time(&g, "ux0:kept.txt"), time(&g, "ux0:data/new.txt")), (10, 20, 40));
        let s = t.subtree(data);
        assert_eq!((s.node(s.root()).mtime, time(&s, "ux0:data/old.txt")), (10, 30));
        let (all, offsets) = Tree::combine(&[&t]);
        assert_eq!(all.node(offsets[0] + old).mtime, 30);
    }

    #[test]
    fn totals_roll_up_to_every_ancestor() {
        let mut t = Tree::new("ux0:", 0);
        let data = t.add_dir(t.root(), "data");
        let port = t.add_dir(data, "gtasa");
        t.add_file(port, "main.obb", 100);
        t.add_file(data, "notes.txt", 5);
        assert_eq!(t.node(port).size, 100);
        assert_eq!(t.node(data).size, 105);
        assert_eq!(t.node(t.root()).size, 105);
        assert_eq!(t.node(t.root()).files, 2);
    }

    #[test]
    fn sizes_of_2_gib_and_more_survive() {
        let mut t = Tree::new("ux0:", 32 * 1024);
        let f = t.add_file(t.root(), "big.iso", 2 * GIB + 1);
        t.add_file(t.root(), "bigger.iso", 5 * GIB);
        assert_eq!(t.node(f).size, 2 * GIB + 1);
        assert_eq!(t.node(f).allocated, 2 * GIB + 32 * 1024);
        assert_eq!(t.node(t.root()).size, 7 * GIB + 1);
    }

    #[test]
    fn allocated_rounds_up_to_the_cluster() {
        let mut t = Tree::new("ux0:", 32 * 1024);
        assert_eq!(t.allocated_size(0), 0);
        assert_eq!(t.allocated_size(1), 32 * 1024);
        assert_eq!(t.allocated_size(32 * 1024), 32 * 1024);
        assert_eq!(t.allocated_size(32 * 1024 + 1), 64 * 1024);
        let d = t.add_dir(t.root(), "temp");
        t.add_file(d, "a", 10);
        assert_eq!(t.node(d).allocated, 64 * 1024);
        assert_eq!(t.node(d).size, 10);
    }

    #[test]
    fn sort_children_puts_the_largest_first() {
        let mut t = Tree::new("ux0:", 0);
        t.add_file(t.root(), "b", 10);
        t.add_file(t.root(), "a", 30);
        t.add_file(t.root(), "c", 20);
        t.add_file(t.root(), "d", 20);
        t.sort_children(Metric::Logical);
        let names: Vec<_> = t.children(t.root()).map(|c| t.name(c)).collect();
        assert_eq!(names, ["a", "c", "d", "b"]);
    }

    #[test]
    fn a_rescan_reuses_memory_and_starts_with_an_empty_root() {
        let mut tree = Tree::new("ux0:", 32768);
        let dir = tree.add_dir(0, "folder");
        tree.add_file(dir, "large", 3 << 30);
        tree.set_unscanned(100);
        tree.node_mut(0).flags = flags::UNREADABLE;
        let space = (tree.nodes.capacity(), tree.names.capacity());
        tree.restart("ux0:");
        assert_eq!(tree, Tree::new("ux0:", 32768));
        assert_eq!((tree.nodes.capacity(), tree.names.capacity()), space);
        tree.set_unscanned(10);
        tree.add_file(0, "next", 1);
        assert_eq!(tree.scanned(Metric::Allocated), 32768);
    }

    #[test]
    fn sorting_in_batches_keeps_whole_sibling_lists() {
        let mut tree = Tree::new("ux0:", 4096);
        for i in 0..16 {
            let dir = tree.add_dir(0, &format!("d{i}"));
            for j in 0..i * 3 {
                tree.add_file(dir, &format!("file{j}"), (j * 1234) % 7301);
            }
        }
        for metric in [Metric::Allocated, Metric::Logical] {
            let mut sorted = tree.clone();
            sorted.sort_children(metric);
            for budget in [0, 1, 11, 32, 240, 2048] {
                let mut partial = tree.clone();
                let mut next = 0;
                while next < tree.len() {
                    let end = partial.sort_children_batch(metric, next, budget);
                    assert!(end > next);
                    for id in next..end {
                        assert!(partial.children(id as NodeId).eq(sorted.children(id as NodeId)));
                    }
                    next = end;
                }
                assert_eq!(partial, sorted);
            }
        }
    }

    #[test]
    fn paths_join_after_the_device_without_a_slash() {
        let mut t = Tree::new("ux0:", 0);
        let app = t.add_dir(t.root(), "app");
        let tid = t.add_dir(app, "PCSE00001");
        let f = t.add_file(tid, "eboot.bin", 1);
        assert_eq!(t.path(f), "ux0:app/PCSE00001/eboot.bin");
        assert_eq!(t.path(t.root()), "ux0:");
    }

    #[test]
    fn unscanned_block_keeps_the_total_fixed() {
        let mut t = Tree::new("ux0:", 0);
        t.add_file(t.root(), "a", 40);
        t.set_unscanned(60);
        assert_eq!(t.node(t.root()).size, 100);
        assert_eq!(t.scanned(Metric::Logical), 40);
        t.add_file(t.root(), "b", 30);
        t.set_unscanned(30);
        assert_eq!(t.node(t.root()).size, 100);
        t.set_unscanned(0);
        assert_eq!(t.node(t.root()).size, 70);
    }

    #[test]
    fn long_names_are_cut_on_a_char_boundary() {
        let mut t = Tree::new("ux0:", 0);
        let name = "é".repeat(40_000);
        let f = t.add_file(t.root(), &name, 1);
        assert!(t.name(f).len() <= u16::MAX as usize);
        assert!(t.name(f).chars().all(|c| c == 'é'));
    }

    #[test]
    fn combine_puts_devices_under_one_root() {
        let mut ux0 = Tree::new("ux0:", 4096);
        let app = ux0.add_dir(ux0.root(), "app");
        let eboot = ux0.add_file(app, "eboot.bin", 5000);
        let mut uma0 = Tree::new("uma0:", 32768);
        let film = uma0.add_file(uma0.root(), "film.mp4", 70_000);
        let (all, offsets) = Tree::combine(&[&ux0, &uma0]);
        assert_eq!(all.len(), 1 + ux0.len() + uma0.len());
        assert_eq!(all.children(all.root()).collect::<Vec<_>>(), offsets);
        assert_eq!(all.path(offsets[0] + eboot), "ux0:app/eboot.bin");
        assert_eq!(all.path(offsets[1] + film), "uma0:film.mp4");
        assert_eq!(all.parent(offsets[1]), Some(all.root()));
        let root = all.node(all.root());
        assert_eq!(root.size, ux0.node(0).size + uma0.node(0).size);
        assert_eq!(root.allocated, ux0.node(0).allocated + uma0.node(0).allocated);
        assert_eq!(root.files, 2);
        assert_eq!(all.node(offsets[1] + film).allocated, 98_304);
        let (empty, none) = Tree::combine(&[]);
        assert!(empty.is_empty() && none.is_empty());
    }

    fn card() -> Tree {
        let mut t = Tree::new("ux0:", 4096);
        let data = t.add_dir(t.root(), "data");
        let game = t.add_dir(data, "gamex");
        t.add_file(game, "a.bin", 10_000);
        t.add_file(game, "b.bin", 20_000);
        let video = t.add_dir(t.root(), "video");
        t.add_file(video, "clip.mp4", 50_000);
        t.set_unscanned(1 << 20);
        t
    }

    #[test]
    fn find_follows_names_ignoring_case() {
        let t = card();
        let game = t.find("ux0:data/gamex").unwrap();
        assert_eq!(t.path(game), "ux0:data/gamex");
        assert_eq!(t.find("UX0:Data/GAMEX"), Some(game));
        assert_eq!(t.find("ux0:"), Some(t.root()));
        assert_eq!(t.find("ux0:data/nothing"), None);
        assert_eq!(t.find("uma0:data"), None);
    }

    #[test]
    fn graft_swaps_one_folder_and_fixes_the_totals_above_it() {
        let t = card();
        let game = t.find("ux0:data/gamex").unwrap();
        let kept = t.find("ux0:data/gamex/b.bin").unwrap();
        let gone = t.find("ux0:data/gamex/a.bin").unwrap();
        let clip = t.find("ux0:video/clip.mp4").unwrap();
        // A fresh scan of the folder: a.bin deleted, c.bin copied in.
        let mut sub = Tree::new("ux0:data/gamex", 4096);
        sub.add_file(sub.root(), "b.bin", 20_000);
        sub.add_file(sub.root(), "c.bin", 5_000);
        let (g, map) = t.graft(game, &sub);
        assert_eq!(g.len(), t.len(), "one file out, one in");
        let new_game = g.find("ux0:data/gamex").unwrap();
        assert_eq!(map[game as usize], new_game);
        assert_eq!(map[gone as usize], NO_NODE);
        assert_eq!(g.path(map[kept as usize]), "ux0:data/gamex/b.bin");
        assert_eq!(g.path(map[clip as usize]), "ux0:video/clip.mp4");
        assert!(g.find("ux0:data/gamex/c.bin").is_some());
        assert_eq!(g.node(new_game).size, 25_000);
        assert_eq!(g.node(new_game).files, 2);
        let data = g.find("ux0:data").unwrap();
        assert_eq!(g.node(data).size, 25_000);
        assert_eq!(g.node(new_game).allocated, sub.node(0).allocated + 4096);
        assert_eq!(g.node(data).allocated, sub.node(0).allocated + 2 * 4096);
        let before = t.node(0).allocated - t.node(game).allocated;
        assert_eq!(g.node(0).allocated, before + g.node(new_game).allocated);
        // The root keeps the unscanned block and the rest of the card.
        assert_eq!(g.node(0).size, t.node(0).size - 30_000 + 25_000);
        assert_eq!(g.scanned(Metric::Logical), t.scanned(Metric::Logical) - 5_000);
        // Everything else keeps its place and order.
        let names = |tree: &Tree, id: NodeId| tree.children(id).map(|c| tree.name(c).to_string()).collect::<Vec<_>>();
        assert_eq!(names(&g, 0), names(&t, 0));
    }

    #[test]
    fn graft_of_the_root_replaces_the_device() {
        let t = card();
        let mut sub = Tree::new("ux0:", 4096);
        sub.add_file(sub.root(), "only.bin", 1);
        let (g, map) = t.graft(t.root(), &sub);
        assert_eq!(g.node(0).files, 1);
        assert_eq!(map[t.find("ux0:video").unwrap() as usize], NO_NODE);
        assert!(g.find("ux0:only.bin").is_some());
    }
}
