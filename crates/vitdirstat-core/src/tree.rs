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

#[derive(Clone, Debug)]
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

#[derive(Clone, Debug)]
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
        tree.push(NO_NODE, root_name, NodeKind::Dir, 0);
        tree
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
        let mut kids = Vec::new();
        for id in 0..self.nodes.len() {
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
        }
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
                    ..n.clone()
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
}
