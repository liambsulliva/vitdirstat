//! The scan cache: a whole tree and the device state it was scanned
//! against, as bytes. The app shows a cached scan at launch instead of
//! reading the card again. Reading and writing the file is the frontend's
//! job; this module only encodes and decodes.
//!
//! Layout, little-endian: the magic `VDSC`, a u16 version, the header
//! fields of [`Meta`], the tree's cluster size, its unscanned node, the
//! node count and the name buffer, then one fixed-size record per node.

use crate::tree::{NO_NODE, Node, NodeId, NodeKind, Tree};

const MAGIC: &[u8; 4] = b"VDSC";
/// Bump when the layout or the meaning of a field changes; an older cache
/// is then dropped and the card scanned again.
pub const VERSION: u16 = 1;
const NODE_BYTES: usize = 8 + 8 + 4 * 5 + 2 + 3;
/// Where [`Meta::free`] sits in the file. Writing the cache itself takes
/// free space, so the frontend reads the free space again after the write
/// and patches this field in place, which allocates nothing.
pub const FREE_OFFSET: u64 = 4 + 2 + 8;
/// Free space may drift by this much with no change worth a rescan: the
/// app's own log grows by up to 512 KiB.
const FREE_SLACK: u64 = 1 << 20;

/// The device state a scan was taken against.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Meta {
    /// The device's total and free bytes when the scan finished.
    pub total: u64,
    pub free: u64,
    /// When the scan finished, in seconds since the Unix epoch, or 0 if
    /// the clock was unavailable.
    pub scanned_at: u64,
}

impl Meta {
    /// The card's size or free space changed since the scan, so the cache
    /// may be out of date.
    pub fn is_stale(&self, total: u64, free: u64) -> bool {
        self.total != total || self.free.abs_diff(free) > FREE_SLACK
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Not a cache file, or one from another version.
    Format,
    /// Cut short, or the records point outside the file.
    Corrupt,
}

pub fn encode(tree: &Tree, meta: &Meta) -> Vec<u8> {
    let mut out = Vec::with_capacity(64 + tree.names.len() + tree.nodes.len() * NODE_BYTES);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&VERSION.to_le_bytes());
    for v in [meta.total, meta.free, meta.scanned_at, tree.cluster] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    for v in [tree.unscanned, tree.nodes.len() as u32, tree.names.len() as u32] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(tree.names.as_bytes());
    for n in &tree.nodes {
        out.extend_from_slice(&n.size.to_le_bytes());
        out.extend_from_slice(&n.allocated.to_le_bytes());
        for v in [n.parent, n.first_child, n.next_sibling, n.files, n.name_offset] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(&n.name_len.to_le_bytes());
        out.extend_from_slice(&[n.kind as u8, n.flags, n.class]);
    }
    out
}

/// Rebuilds a tree from [`encode`]'s bytes. Every link and name range is
/// checked, so a damaged file gives an error instead of a panic later.
pub fn decode(bytes: &[u8]) -> Result<(Tree, Meta), Error> {
    let mut r = Reader { bytes, at: 0 };
    if r.take(4).ok_or(Error::Format)? != MAGIC || r.u16().ok_or(Error::Format)? != VERSION {
        return Err(Error::Format);
    }
    let header = (|| Some((r.u64()?, r.u64()?, r.u64()?, r.u64()?, r.u32()?, r.u32()?, r.u32()?)))();
    let (total, free, scanned_at, cluster, unscanned, count, names_len) = header.ok_or(Error::Corrupt)?;
    let names = r.take(names_len as usize).ok_or(Error::Corrupt)?;
    let names = std::str::from_utf8(names).map_err(|_| Error::Corrupt)?.to_string();
    let count = count as usize;
    if count == 0 || Some(r.bytes.len() - r.at) != count.checked_mul(NODE_BYTES) {
        return Err(Error::Corrupt);
    }
    let link = |id: NodeId| id == NO_NODE || (id as usize) < count;
    let mut nodes = Vec::with_capacity(count);
    for _ in 0..count {
        let n = (|| {
            let (size, allocated) = (r.u64()?, r.u64()?);
            let (parent, first_child, next_sibling, files, name_offset) = (r.u32()?, r.u32()?, r.u32()?, r.u32()?, r.u32()?);
            let name_len = r.u16()?;
            let [kind, flags, class] = r.take(3)?.try_into().ok()?;
            let kind = match kind {
                0 => NodeKind::Dir,
                1 => NodeKind::File,
                2 => NodeKind::Unscanned,
                _ => return None,
            };
            Some(Node { size, allocated, parent, first_child, next_sibling, files, name_offset, name_len, kind, flags, class })
        })()
        .ok_or(Error::Corrupt)?;
        let end = n.name_offset as usize + n.name_len as usize;
        let name_ok = end <= names.len() && names.is_char_boundary(n.name_offset as usize) && names.is_char_boundary(end);
        if !name_ok || !link(n.parent) || !link(n.first_child) || !link(n.next_sibling) {
            return Err(Error::Corrupt);
        }
        nodes.push(n);
    }
    let root_ok = nodes[0].parent == NO_NODE && nodes[0].kind == NodeKind::Dir;
    let unscanned_ok = unscanned == NO_NODE || nodes.get(unscanned as usize).is_some_and(|n| n.kind == NodeKind::Unscanned);
    // Every node but the root needs a parent, and walking up must reach
    // the root; parents always come before their children in the arena.
    let parents_ok = nodes.iter().enumerate().skip(1).all(|(i, n)| (n.parent as usize) < i);
    if !root_ok || !unscanned_ok || !parents_ok {
        return Err(Error::Corrupt);
    }
    let tree = Tree { nodes, names, cluster, unscanned };
    // A cycle in the sibling links would hang every walk of the tree.
    let mut seen = 0usize;
    for id in 0..count as NodeId {
        for _ in tree.children(id) {
            seen += 1;
            if seen >= count {
                return Err(Error::Corrupt);
            }
        }
    }
    Ok((tree, Meta { total, free, scanned_at }))
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let out = self.bytes.get(self.at..self.at.checked_add(n)?)?;
        self.at += n;
        Some(out)
    }

    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?))
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::{MemSource, Walker};
    use crate::tree::Metric;

    fn sample() -> Tree {
        let mut src = MemSource::default();
        src.file("ux0:app/PCSE00001/eboot.bin", 5_000_000)
            .file("ux0:app/PCSE00001/sce_sys/icon0.png", 30_000)
            .file("ux0:data/gtasa/main.obb", 1_500_000_000)
            .file("ux0:data/ünïcödé.txt", 12)
            .dir("ux0:empty");
        let mut tree = Tree::new("ux0:", 32 * 1024);
        Walker::new(&tree).run(&mut src, &mut tree, Some(&crate::Rules::builtin()));
        // A finished scan keeps its emptied unscanned node.
        tree.set_unscanned(1000);
        tree.set_unscanned(0);
        tree.sort_children(Metric::Allocated);
        tree
    }

    fn same(a: &Tree, b: &Tree) {
        assert_eq!(a.len(), b.len());
        assert_eq!(a.cluster(), b.cluster());
        for id in 0..a.len() as NodeId {
            assert_eq!(a.path(id), b.path(id));
            let (x, y) = (a.node(id), b.node(id));
            assert_eq!((x.size, x.allocated, x.files, x.kind, x.flags, x.class), (y.size, y.allocated, y.files, y.kind, y.flags, y.class));
            assert_eq!(a.children(id).collect::<Vec<_>>(), b.children(id).collect::<Vec<_>>());
        }
        assert_eq!(a.scanned(Metric::Allocated), b.scanned(Metric::Allocated));
    }

    #[test]
    fn round_trips_a_tree_and_its_meta() {
        let tree = sample();
        let meta = Meta { total: 64 << 30, free: 20 << 30, scanned_at: 1_795_000_000 };
        let (back, m) = decode(&encode(&tree, &meta)).unwrap();
        assert_eq!(m, meta);
        same(&tree, &back);
    }

    #[test]
    fn rejects_other_files_and_versions() {
        assert_eq!(decode(b"").err(), Some(Error::Format));
        assert_eq!(decode(b"PNG\x0d\x0a\x1a\x0a....").err(), Some(Error::Format));
        let mut bytes = encode(&sample(), &Meta::default());
        bytes[4] = bytes[4].wrapping_add(1);
        assert_eq!(decode(&bytes).err(), Some(Error::Format));
    }

    #[test]
    fn rejects_every_truncation() {
        let bytes = encode(&sample(), &Meta::default());
        for len in 6..bytes.len() {
            assert!(decode(&bytes[..len]).is_err(), "accepted {len} of {} bytes", bytes.len());
        }
    }

    #[test]
    fn rejects_damaged_links_without_panicking() {
        let tree = sample();
        let bytes = encode(&tree, &Meta::default());
        let records = bytes.len() - tree.len() * NODE_BYTES;
        // Point the last node's next sibling (offset 24 in its record) out
        // of range, then at itself.
        let at = records + (tree.len() - 1) * NODE_BYTES + 24;
        let mut bad = bytes.clone();
        bad[at..at + 4].copy_from_slice(&(tree.len() as u32 + 5).to_le_bytes());
        assert_eq!(decode(&bad).err(), Some(Error::Corrupt));
        bad[at..at + 4].copy_from_slice(&(tree.len() as u32 - 1).to_le_bytes());
        assert_eq!(decode(&bad).err(), Some(Error::Corrupt));
        // Flip every byte in turn: decode may accept odd values, but must
        // never panic.
        for i in 0..bytes.len() {
            let mut b = bytes.clone();
            b[i] ^= 0xff;
            let _ = decode(&b);
        }
    }

    #[test]
    fn stale_when_the_card_changed() {
        let meta = Meta { total: 100 << 30, free: 40 << 30, scanned_at: 0 };
        assert!(!meta.is_stale(100 << 30, 40 << 30));
        assert!(!meta.is_stale(100 << 30, (40 << 30) - 32 * 1024));
        assert!(meta.is_stale(100 << 30, (40 << 30) - (2 << 20)));
        assert!(meta.is_stale(200 << 30, 40 << 30));
    }

    #[test]
    fn free_can_be_patched_in_place() {
        let mut bytes = encode(&sample(), &Meta { total: 1, free: 2, scanned_at: 3 });
        let at = FREE_OFFSET as usize;
        bytes[at..at + 8].copy_from_slice(&99u64.to_le_bytes());
        assert_eq!(decode(&bytes).unwrap().1, Meta { total: 1, free: 99, scanned_at: 3 });
    }
}
