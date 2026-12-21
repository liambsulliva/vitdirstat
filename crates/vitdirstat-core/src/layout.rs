//! Squarified treemap layout (Bruls, Huizing and van Wijk) into whole
//! pixels, and the pass that draws a layout into the P8 and hit-test
//! buffers. Tiles have no gutters or borders by default; each file's
//! shading sets it apart from its neighbours.
//!
//! Every rectangle edge is rounded from one shared float, so neighbours
//! meet exactly: no gaps, no overlaps. Items whose share would be under
//! the minimum tile merge into one "N small files" tile per folder.

use std::collections::VecDeque;

use crate::palette;
use crate::tree::{Metric, NodeId, NodeKind, Tree};

/// Screen size the Vita frontend draws into.
pub const SCREEN_W: usize = 960;
pub const SCREEN_H: usize = 544;

/// A 4×4 ordered dither: the P8 ramp has 6 levels, and this spreads the
/// shades between them over neighbouring pixels.
const BAYER_M: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];

/// Hit-test value for pixels outside every tile.
pub const NO_TILE: u32 = u32::MAX;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect { x, y, w, h }
    }

    pub fn right(&self) -> i32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> i32 {
        self.y + self.h
    }

    pub fn area(&self) -> i64 {
        self.w.max(0) as i64 * self.h.max(0) as i64
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }

    pub fn intersects(&self, o: &Rect) -> bool {
        self.x < o.right() && o.x < self.right() && self.y < o.bottom() && o.y < self.bottom()
    }

    pub fn contains_rect(&self, o: &Rect) -> bool {
        o.x >= self.x && o.y >= self.y && o.right() <= self.right() && o.bottom() <= self.bottom()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TileKind {
    Node(NodeId),
    /// Everything in `parent` too small for its own tile.
    SmallFiles { parent: NodeId, count: u32, bytes: u64 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tile {
    /// The visible tile, with its gutter already taken off.
    pub rect: Rect,
    pub kind: TileKind,
    /// 1 for a child of the view, 2 for a grandchild and so on.
    pub depth: u8,
    /// Index of the tile it sits in, or [`NO_TILE`] at depth 1.
    pub parent: u32,
    /// Index of the depth-1 tile this one sits in; its own index at depth 1.
    pub top: u32,
    /// At least one child tile is laid out inside it, so it fills with the
    /// background and they draw over it.
    pub has_children: bool,
    /// Palette index for a tile drawn solid.
    pub colour: u8,
}

#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub metric: Metric,
    /// The smallest tile side, in pixels.
    pub min_tile: i32,
    /// Gutter width between tiles at depth 1, 2, 3 and below. All 0 by
    /// default.
    pub gutters: [i32; 4],
    /// Folders smaller than this on either side draw solid.
    pub frame_min: i32,
    pub max_depth: u8,
}

impl Default for Options {
    fn default() -> Options {
        Options { metric: Metric::Allocated, min_tile: 3, gutters: [0; 4], frame_min: 5, max_depth: u8::MAX }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Layout {
    pub bounds: Rect,
    pub view: NodeId,
    pub tiles: Vec<Tile>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

impl Layout {
    /// Lays out `view`'s children inside `bounds`, and their children inside
    /// them, until tiles get too small.
    pub fn new(tree: &Tree, view: NodeId, bounds: Rect, opts: &Options) -> Layout {
        Layout::with_classes(tree, view, bounds, opts, None)
    }

    /// [`Layout::new`] with each folder's colour looked up in `classes`,
    /// worked out once per tree, instead of walked for every solid folder.
    pub fn with_classes(tree: &Tree, view: NodeId, bounds: Rect, opts: &Options, classes: Option<&Classes>) -> Layout {
        let mut tiles: Vec<Tile> = Vec::new();
        let mut queue = VecDeque::new();
        // (node, its rect, its depth, its tile, its depth-1 tile)
        queue.push_back((view, bounds, 0u8, NO_TILE, NO_TILE));
        let mut items: Vec<(u64, TileKind)> = Vec::new();
        let mut weights: Vec<f64> = Vec::new();
        let mut areas: Vec<f64> = Vec::new();
        let mut cells: Vec<Rect> = Vec::new();
        while let Some((node, rect, depth, parent, top)) = queue.pop_front() {
            let g = opts.gutters[(depth as usize).min(3)];
            let content = Rect::new(rect.x + g, rect.y + g, rect.w - g, rect.h - g);
            if content.w < opts.min_tile || content.h < opts.min_tile {
                continue;
            }
            collect_items(tree, node, content, opts, &mut items);
            weights.clear();
            weights.extend(items.iter().map(|&(w, _)| w as f64));
            cells.clear();
            squarify_into(&weights, content, &mut areas, &mut cells);
            for (&(_, kind), cell) in items.iter().zip(&cells) {
                let visible = Rect::new(cell.x, cell.y, cell.w - g, cell.h - g);
                if visible.w <= 0 || visible.h <= 0 {
                    continue;
                }
                let index = tiles.len() as u32;
                let tile_top = if depth == 0 { index } else { top };
                if parent != NO_TILE {
                    tiles[parent as usize].has_children = true;
                }
                let mut tile = Tile {
                    rect: visible,
                    kind,
                    depth: depth + 1,
                    parent,
                    top: tile_top,
                    has_children: false,
                    colour: palette::BG,
                };
                match kind {
                    TileKind::Node(id) => {
                        let n = tree.node(id);
                        tile.colour = match n.kind {
                            NodeKind::Unscanned => palette::UNSCANNED,
                            NodeKind::Dir => palette::index_for(match classes {
                                Some(c) => c.class(id),
                                None => dominant_class(tree, id, opts.metric),
                            }),
                            NodeKind::File => palette::index_for(n.class),
                        };
                        let opens = n.is_dir()
                            && n.first_child != crate::tree::NO_NODE
                            && depth + 1 < opts.max_depth
                            && visible.w >= opts.frame_min
                            && visible.h >= opts.frame_min;
                        if opens {
                            queue.push_back((id, visible, depth + 1, index, tile_top));
                        }
                    }
                    TileKind::SmallFiles { parent, .. } => {
                        tile.colour = palette::index_for(tree.node(parent).class);
                    }
                }
                tiles.push(tile);
            }
        }
        Layout { bounds, view, tiles }
    }

    /// The deepest tile under a pixel.
    pub fn hit_test(&self, x: i32, y: i32) -> Option<usize> {
        if !self.bounds.contains(x, y) {
            return None;
        }
        self.tiles.iter().rposition(|t| t.rect.contains(x, y))
    }

    /// The selectable (depth-1) tile under a pixel.
    pub fn selectable_at(&self, x: i32, y: i32) -> Option<usize> {
        self.hit_test(x, y).map(|i| self.tiles[i].top as usize)
    }

    /// The selectable tiles, largest first.
    pub fn selectable(&self) -> impl Iterator<Item = usize> + '_ {
        self.tiles.iter().enumerate().filter(|(_, t)| t.depth == 1).map(|(i, _)| i)
    }

    /// Draws the layout into a P8 buffer and a hit-test buffer of the same
    /// size, both `stride` pixels wide. Pixels inside `bounds` that no tile
    /// covers get the background and [`NO_TILE`]. Tile colours are shaded
    /// like GrandPerspective: two linear ramps meet on the top-left to
    /// bottom-right diagonal, so top and left edges are light and bottom
    /// and right edges dark. Interface colours, such as the unscanned
    /// block, fill flat.
    pub fn rasterize(&self, pixels: &mut [u8], hit: &mut [u32], stride: usize) {
        assert_eq!(pixels.len(), hit.len());
        let rows = pixels.len() / stride;
        let clip = |r: Rect| {
            let x0 = r.x.clamp(0, stride as i32) as usize;
            let x1 = r.right().clamp(0, stride as i32) as usize;
            let y0 = r.y.clamp(0, rows as i32) as usize;
            let y1 = r.bottom().clamp(0, rows as i32) as usize;
            (x0, x1, y0, y1)
        };
        let (mut col_shade, mut row_shade): (Vec<u8>, Vec<u8>) = (Vec::new(), Vec::new());
        let mut fill = |pixels: &mut [u8], hit: &mut [u32], r: Rect, colour: u8, id: u32| {
            let (x0, x1, y0, y1) = clip(r);
            if x0 >= x1 || y0 >= y1 {
                return;
            }
            if palette::category_of(colour).is_none() {
                for y in y0..y1 {
                    let row = y * stride;
                    pixels[row + x0..row + x1].fill(colour);
                    hit[row + x0..row + x1].fill(id);
                }
                return;
            }
            // The shade at a pixel is 1 - max(fx, fy): the lower of the
            // column's and the row's, quantized to integer Bayer steps once per edge.
            let base = palette::shaded(colour, 0);
            let along = |p: usize, start: i32, len: i32| palette::quantized_shade(1.0 - (p as f64 - start as f64 + 0.5) / len as f64);
            col_shade.clear();
            col_shade.extend((x0..x1).map(|x| along(x, r.x, r.w)));
            row_shade.clear();
            row_shade.extend((y0..y1).map(|y| along(y, r.y, r.h)));
            for (y, &ry) in (y0..y1).zip(&row_shade) {
                let row = y * stride;
                let bayer = &BAYER_M[y & 3];
                for (i, (px, &cx)) in pixels[row + x0..row + x1].iter_mut().zip(&col_shade).enumerate() {
                    let v = cx.min(ry);
                    *px = base + (v >> 4) + u8::from((v & 15) > bayer[(x0 + i) & 3]);
                }
                hit[row + x0..row + x1].fill(id);
            }
        };
        fill(pixels, hit, self.bounds, palette::BG, NO_TILE);
        for (i, t) in self.tiles.iter().enumerate() {
            let colour = if t.has_children { palette::BG } else { t.colour };
            fill(pixels, hit, t.rect, colour, i as u32);
        }
    }

    /// Moves the selection like GrandPerspective's virtual cursor: from
    /// `cursor` inside tile `from`, step past the tile's edge in `dir`,
    /// keep the other coordinate, skip gutters, and select whatever
    /// depth-1 tile the hit-test buffer has there. Returns the new tile and
    /// cursor, or `None` at the edge of the map.
    pub fn step(&self, hit: &[u32], stride: usize, from: usize, cursor: (i32, i32), dir: Direction) -> Option<(usize, (i32, i32))> {
        let r = self.tiles.get(from)?.rect;
        let (cx, cy) = (cursor.0.clamp(r.x, r.right() - 1), cursor.1.clamp(r.y, r.bottom() - 1));
        let (mut x, mut y, dx, dy) = match dir {
            Direction::Left => (r.x - 1, cy, -1, 0),
            Direction::Right => (r.right(), cy, 1, 0),
            Direction::Up => (cx, r.y - 1, 0, -1),
            Direction::Down => (cx, r.bottom(), 0, 1),
        };
        while self.bounds.contains(x, y) {
            let t = hit[y as usize * stride + x as usize];
            if t != NO_TILE {
                let top = self.tiles[t as usize].top as usize;
                if top != from {
                    return Some((top, (x, y)));
                }
            }
            x += dx;
            y += dy;
        }
        None
    }
}

/// Every folder's colour class, as [`dominant_class`] gives it, and the
/// bytes per category over the whole tree, from one pass over the nodes.
/// The arena stores every parent before its children, so a backward pass
/// finishes each folder's totals before adding them to its parent's.
#[derive(Clone, Default)]
pub struct Classes {
    by_node: Vec<u8>,
    scan: Option<ScanTotals>,
    /// Bytes per category over every file in the tree.
    pub totals: [u64; 7],
}

#[derive(Clone, Default)]
struct ScanTotals {
    metric: Metric,
    slot: Vec<u32>,
    dirs: Vec<usize>,
    direct: Vec<[u64; 7]>,
}

impl Classes {
    pub fn new(tree: &Tree, metric: Metric) -> Classes {
        let mut classes = Classes::default();
        classes.update_scan(tree, metric, false);
        classes
    }

    //* only a single device scan appends without renumbering nodes
    pub fn update_scan(&mut self, tree: &Tree, metric: Metric, live: bool) {
        let mut scan = self.scan.take().unwrap_or_default();
        if scan.slot.is_empty() || scan.metric != metric || scan.slot.len() > tree.len() {
            self.by_node.clear();
            scan.metric = metric;
            scan.slot.clear();
            scan.dirs.clear();
            scan.direct.clear();
        }
        let added = tree.len() - scan.slot.len();
        self.by_node.reserve(added);
        scan.slot.reserve(added);
        for (id, node) in tree.nodes.iter().enumerate().skip(scan.slot.len()) {
            self.by_node.push(node.class);
            if node.is_dir() {
                scan.slot.push(scan.direct.len() as u32);
                scan.dirs.push(id);
                scan.direct.push([0; 7]);
            } else {
                scan.slot.push(u32::MAX);
                if node.kind == NodeKind::File {
                    let cat = ((node.class >> 4) as usize).min(6);
                    let Some(parent) = tree.parent(id as NodeId) else { continue };
                    let Some(sum) = scan.direct.get_mut(scan.slot[parent as usize] as usize) else { continue };
                    sum[cat] = sum[cat].saturating_add(node.measure(metric));
                }
            }
        }
        let mut sums = if live { scan.direct.clone() } else { std::mem::take(&mut scan.direct) };
        for (index, &id) in scan.dirs.iter().enumerate().rev() {
            let own = sums[index];
            let best = (0..7).rev().max_by_key(|&c| own[c]).unwrap_or(0);
            self.by_node[id] = if own[best] == 0 { tree.nodes[id].class & 0xf0 } else { (best as u8) << 4 };
            if let Some(parent) = tree.parent(id as NodeId) {
                let Some(sum) = sums.get_mut(scan.slot[parent as usize] as usize) else { continue };
                for (dst, bytes) in sum.iter_mut().zip(own) {
                    *dst = dst.saturating_add(bytes);
                }
            }
        }
        self.totals = sums.first().copied().unwrap_or_default();
        if live {
            self.scan = Some(scan);
        }
    }

    /// The colour class of `id`: its own for a file, the largest
    /// category below it for a folder.
    pub fn class(&self, id: NodeId) -> u8 {
        self.by_node.get(id as usize).copied().unwrap_or(0)
    }
}

/// The colour class for a folder drawn as one block: the category with the
/// most bytes among the files below it, with no subtype, as the mockup's
/// `dominantCategory` does. Ties go to the earlier category; a folder with
/// no files keeps its own class.
pub fn dominant_class(tree: &Tree, id: NodeId, metric: Metric) -> u8 {
    let mut totals = [0u64; 7];
    let mut stack = vec![id];
    while let Some(n) = stack.pop() {
        let node = tree.node(n);
        match node.kind {
            NodeKind::File => {
                let t = &mut totals[((node.class >> 4) as usize).min(6)];
                *t = t.saturating_add(node.measure(metric));
            }
            NodeKind::Dir => stack.extend(tree.children(n)),
            NodeKind::Unscanned => {}
        }
    }
    let best = (0..7).rev().max_by_key(|&c| totals[c]).unwrap_or(0);
    if totals[best] == 0 { tree.node(id).class & 0xf0 } else { (best as u8) << 4 }
}

/// The node's children by weight, largest first, with the ones that would
/// come out under `min_tile`² merged into one small-files item at the end.
fn collect_items(tree: &Tree, node: NodeId, content: Rect, opts: &Options, items: &mut Vec<(u64, TileKind)>) {
    items.clear();
    items.extend(
        tree.children(node)
            .map(|c| (tree.node(c).measure(opts.metric), TileKind::Node(c)))
            .filter(|&(w, _)| w > 0),
    );
    let (total, largest) = items.iter().fold((0u64, 0u64), |(sum, max), i| (sum.saturating_add(i.0), max.max(i.0)));
    if total == 0 {
        return;
    }
    let px_per_byte = content.area() as f64 / total as f64;
    let min_area = (opts.min_tile * opts.min_tile) as f64;
    let (count, bytes) = if largest as f64 * px_per_byte < min_area {
        let count = items.len() as u32;
        items.clear();
        (count, total)
    } else {
        items.sort_unstable_by(|a, b| b.0.cmp(&a.0));
        let cut = items.partition_point(|&(w, _)| w as f64 * px_per_byte >= min_area);
        if cut == items.len() {
            return;
        }
        let count = (items.len() - cut) as u32;
        let bytes = items[cut..].iter().fold(0u64, |sum, i| sum.saturating_add(i.0));
        items.truncate(cut);
        (count, bytes)
    };
    // Squarify can turn a tiny last item into a strip under a pixel wide,
    // which rounds away. One minimum tile's thickness along the longer side
    // keeps the block visible, at the cost of overstating it slightly.
    let floor = (opts.min_tile as f64 * content.w.max(content.h) as f64 / px_per_byte).ceil() as u64;
    items.push((bytes.max(floor), TileKind::SmallFiles { parent: node, count, bytes }));
}

/// Squarifies `weights` (largest first) into `rect`, pushing one pixel
/// rectangle per weight in order. Rectangles can come out empty when a
/// weight rounds to nothing.
pub fn squarify(weights: &[f64], rect: Rect, out: &mut Vec<Rect>) {
    let mut areas = Vec::with_capacity(weights.len());
    squarify_into(weights, rect, &mut areas, out);
}

fn squarify_into(weights: &[f64], rect: Rect, areas: &mut Vec<f64>, out: &mut Vec<Rect>) {
    let total: f64 = weights.iter().sum();
    if total <= 0.0 || rect.w <= 0 || rect.h <= 0 {
        out.extend(weights.iter().map(|_| Rect::new(rect.x, rect.y, 0, 0)));
        return;
    }
    let scale = rect.w as f64 * rect.h as f64 / total;
    areas.clear();
    areas.extend(weights.iter().map(|w| w * scale));
    let (mut x, mut y) = (rect.x as f64, rect.y as f64);
    let (x_end, y_end) = (rect.right() as f64, rect.bottom() as f64);
    let mut i = 0;
    while i < areas.len() {
        let (w, h) = (x_end - x, y_end - y);
        let side = w.min(h);
        let mut j = i + 1;
        let mut sum = areas[i];
        let (mut lo, mut hi) = (sum, sum);
        let mut worst = worst_ratio(lo, hi, sum, side);
        while j < areas.len() {
            let next_sum = sum + areas[j];
            lo = lo.min(areas[j]);
            hi = hi.max(areas[j]);
            let next = worst_ratio(lo, hi, next_sum, side);
            if next > worst {
                break;
            }
            worst = next;
            sum = next_sum;
            j += 1;
        }
        let last_row = j == areas.len();
        if w >= h {
            // A column on the left; the last row takes all that's left.
            let thick = if last_row { w } else { sum / h };
            let mut pos = y;
            for k in i..j {
                let end = if k + 1 == j { y_end } else { pos + areas[k] / thick };
                out.push(snap(x, pos, x + thick, end));
                pos = end;
            }
            x += thick;
        } else {
            let thick = if last_row { h } else { sum / w };
            let mut pos = x;
            for k in i..j {
                let end = if k + 1 == j { x_end } else { pos + areas[k] / thick };
                out.push(snap(pos, y, end, y + thick));
                pos = end;
            }
            y += thick;
        }
        i = j;
    }
}

fn worst_ratio(lo: f64, hi: f64, sum: f64, side: f64) -> f64 {
    if lo <= 0.0 || sum <= 0.0 {
        return f64::MAX;
    }
    let s2 = side * side;
    let sum2 = sum * sum;
    (s2 * hi / sum2).max(sum2 / (s2 * lo))
}

fn snap(x0: f64, y0: f64, x1: f64, y1: f64) -> Rect {
    let (x0, y0, x1, y1) = (x0.round() as i32, y0.round() as i32, x1.round() as i32, y1.round() as i32);
    Rect::new(x0, y0, x1 - x0, y1 - y0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::Tree;

    const MAP: Rect = Rect::new(0, 52, 704, 440);

    fn no_gutters() -> Options {
        Options { metric: Metric::Logical, ..Options::default() }
    }

    fn with_gutters() -> Options {
        Options { gutters: [3, 2, 1, 1], metric: Metric::Logical, ..Options::default() }
    }

    fn flat_tree(sizes: &[u64]) -> Tree {
        let mut t = Tree::new("ux0:", 0);
        for (i, &s) in sizes.iter().enumerate() {
            t.add_file(t.root(), &format!("f{i}"), s);
        }
        t
    }

    fn assert_no_overlaps(tiles: &[&Tile]) {
        for (i, a) in tiles.iter().enumerate() {
            for b in &tiles[i + 1..] {
                assert!(!a.rect.intersects(&b.rect), "{:?} overlaps {:?}", a.rect, b.rect);
            }
        }
    }

    #[test]
    fn squarify_fills_the_rect_exactly() {
        let weights = [6.0, 6.0, 4.0, 3.0, 2.0, 2.0, 1.0];
        let mut out = Vec::new();
        squarify(&weights, Rect::new(0, 0, 600, 400), &mut out);
        assert_eq!(out.len(), weights.len());
        let area: i64 = out.iter().map(Rect::area).sum();
        assert_eq!(area, 600 * 400);
        for (i, a) in out.iter().enumerate() {
            assert!(Rect::new(0, 0, 600, 400).contains_rect(a));
            for b in &out[i + 1..] {
                assert!(!a.intersects(b));
            }
        }
    }

    #[test]
    fn squarify_gives_squarish_tiles() {
        let weights = vec![1.0; 16];
        let mut out = Vec::new();
        squarify(&weights, Rect::new(0, 0, 400, 400), &mut out);
        for r in &out {
            let ratio = r.w.max(r.h) as f64 / r.w.min(r.h) as f64;
            assert!(ratio < 1.5, "{r:?}");
        }
    }

    #[test]
    fn tiles_stay_inside_bounds_without_overlap() {
        let t = flat_tree(&[500, 300, 200, 120, 80, 40, 30, 20, 10, 5, 2, 1]);
        let l = Layout::new(&t, t.root(), MAP, &Options::default());
        assert!(!l.tiles.is_empty());
        for tile in &l.tiles {
            assert!(MAP.contains_rect(&tile.rect), "{:?}", tile.rect);
        }
        let top: Vec<&Tile> = l.tiles.iter().filter(|t| t.depth == 1).collect();
        assert_no_overlaps(&top);
    }

    #[test]
    fn areas_are_proportional_within_rounding() {
        let sizes = [5000u64, 3000, 2000, 1200, 800, 400, 300, 200];
        let t = flat_tree(&sizes);
        let l = Layout::new(&t, t.root(), MAP, &no_gutters());
        let total: u64 = sizes.iter().sum();
        assert_eq!(l.tiles.len(), sizes.len());
        assert_eq!(l.tiles.iter().map(|t| t.rect.area()).sum::<i64>(), MAP.area());
        for tile in &l.tiles {
            let TileKind::Node(id) = tile.kind else { panic!() };
            let want = t.node(id).size as f64 / total as f64 * MAP.area() as f64;
            // Rounding moves each edge by at most half a pixel.
            let slack = (tile.rect.w + tile.rect.h) as f64 + 1.0;
            assert!((tile.rect.area() as f64 - want).abs() <= slack, "{tile:?} wants {want}");
        }
    }

    #[test]
    fn small_files_merge_into_one_tile() {
        let mut sizes = vec![1_000_000u64];
        sizes.extend(std::iter::repeat_n(1, 50));
        let t = flat_tree(&sizes);
        let l = Layout::new(&t, t.root(), MAP, &no_gutters());
        assert_eq!(l.tiles.len(), 2);
        assert_eq!(l.tiles[1].kind, TileKind::SmallFiles { parent: t.root(), count: 50, bytes: 50 });
        for tile in &l.tiles {
            assert!(tile.rect.w >= 1 && tile.rect.h >= 1);
        }
    }

    #[test]
    fn nested_folders_get_narrower_gutters_and_stay_inside_their_parent() {
        let mut t = Tree::new("ux0:", 0);
        let a = t.add_dir(t.root(), "a");
        let b = t.add_dir(a, "b");
        for i in 0..6 {
            t.add_file(b, &format!("x{i}"), 1000 + i);
            t.add_file(a, &format!("y{i}"), 500 + i);
        }
        t.add_file(t.root(), "z", 4000);
        let l = Layout::new(&t, t.root(), MAP, &with_gutters());
        let find = |id| l.tiles.iter().position(|t| t.kind == TileKind::Node(id)).unwrap();
        let (ta, tb) = (&l.tiles[find(a)], &l.tiles[find(b)]);
        assert!(ta.has_children && tb.has_children);
        assert_eq!((ta.depth, tb.depth), (1, 2));
        // Depth 2 sits 2 px inside its depth-1 parent.
        assert!(tb.rect.x >= ta.rect.x + 2 && tb.rect.y >= ta.rect.y + 2);
        for tile in &l.tiles {
            assert!(MAP.contains_rect(&tile.rect));
            assert_eq!(l.tiles[tile.top as usize].depth, 1);
            assert!(l.tiles[tile.top as usize].rect.contains_rect(&tile.rect));
        }
        for depth in 1..=3 {
            let level: Vec<&Tile> = l.tiles.iter().filter(|t| t.depth == depth).collect();
            assert_no_overlaps(&level);
        }
    }

    #[test]
    fn huge_sizes_lay_out() {
        let t = flat_tree(&[40 << 30, 3 << 30, (2 << 30) + 7, 1 << 20]);
        let l = Layout::new(&t, t.root(), MAP, &no_gutters());
        assert_eq!(l.tiles.iter().map(|t| t.rect.area()).sum::<i64>(), MAP.area());
    }

    #[test]
    fn rasterize_and_hit_test_agree() {
        let mut t = Tree::new("ux0:", 0);
        let d = t.add_dir(t.root(), "d");
        t.add_file(d, "a", 300);
        t.add_file(d, "b", 100);
        t.add_file(t.root(), "c", 200);
        let l = Layout::new(&t, t.root(), MAP, &with_gutters());
        let mut px = vec![0xaa; SCREEN_W * SCREEN_H];
        let mut hit = vec![0; SCREEN_W * SCREEN_H];
        l.rasterize(&mut px, &mut hit, SCREEN_W);
        // Outside the map is untouched.
        assert_eq!(px[0], 0xaa);
        // The outer gutter is background with no tile.
        let at = |x: i32, y: i32| (y as usize) * SCREEN_W + x as usize;
        assert_eq!((px[at(1, 53)], hit[at(1, 53)]), (palette::BG, NO_TILE));
        for y in (MAP.y..MAP.bottom()).step_by(7) {
            for x in (MAP.x..MAP.right()).step_by(7) {
                let from_buffer = hit[at(x, y)];
                let from_tiles = l.hit_test(x, y).map_or(NO_TILE, |i| i as u32);
                assert_eq!(from_buffer, from_tiles, "at {x},{y}");
            }
        }
    }

    #[test]
    fn dpad_steps_to_the_neighbour_skipping_gutters() {
        let t = flat_tree(&[100, 100]);
        let l = Layout::new(&t, t.root(), MAP, &with_gutters());
        let mut px = vec![0; SCREEN_W * SCREEN_H];
        let mut hit = vec![0; SCREEN_W * SCREEN_H];
        l.rasterize(&mut px, &mut hit, SCREEN_W);
        let left = l.selectable_at(MAP.x + 10, MAP.y + 200).unwrap();
        let r = l.tiles[left].rect;
        let (right, cursor) = l.step(&hit, SCREEN_W, left, (r.x + 5, r.y + 100), Direction::Right).unwrap();
        assert_ne!(right, left);
        assert_eq!(cursor.1, r.y + 100);
        assert_eq!(l.step(&hit, SCREEN_W, right, cursor, Direction::Right), None);
        let (back, _) = l.step(&hit, SCREEN_W, right, cursor, Direction::Left).unwrap();
        assert_eq!(back, left);
        assert_eq!(l.step(&hit, SCREEN_W, left, cursor, Direction::Up), None);
    }

    #[test]
    fn unscanned_block_has_its_own_colour() {
        let mut t = flat_tree(&[100]);
        t.set_unscanned(300);
        let l = Layout::new(&t, t.root(), MAP, &no_gutters());
        assert_eq!(l.tiles[0].colour, palette::UNSCANNED);
    }

    #[test]
    fn default_has_no_gutters_at_any_depth() {
        assert_eq!(Options::default().gutters, [0; 4]);
        let mut t = Tree::new("ux0:", 0);
        let a = t.add_dir(t.root(), "a");
        let b = t.add_dir(a, "b");
        for i in 0..6 {
            t.add_file(b, &format!("x{i}"), 1000 + i);
            t.add_file(a, &format!("y{i}"), 500 + i);
        }
        t.add_file(t.root(), "z", 4000);
        let l = Layout::new(&t, t.root(), MAP, &no_gutters());
        // The leaves cover the map exactly once.
        let leaves: Vec<&Tile> = l.tiles.iter().filter(|t| !t.has_children).collect();
        assert_eq!(leaves.iter().map(|t| t.rect.area()).sum::<i64>(), MAP.area());
        assert_no_overlaps(&leaves);
        let find = |id| l.tiles.iter().find(|t| t.kind == TileKind::Node(id)).unwrap();
        let (ta, tb) = (find(a), find(b));
        assert!(ta.rect.contains_rect(&tb.rect));
        let children: i64 = l.tiles.iter().filter(|t| t.depth == 2).map(|t| t.rect.area()).sum();
        assert_eq!(children, ta.rect.area());
    }

    #[test]
    fn files_shade_light_at_the_top_left_and_dark_at_the_bottom_right() {
        let t = flat_tree(&[100]);
        let l = Layout::new(&t, t.root(), MAP, &no_gutters());
        let mut px = vec![0; SCREEN_W * SCREEN_H];
        let mut hit = vec![0; SCREEN_W * SCREEN_H];
        l.rasterize(&mut px, &mut hit, SCREEN_W);
        let r = l.tiles[0].rect;
        let at = |x: i32, y: i32| px[y as usize * SCREEN_W + x as usize];
        let base = l.tiles[0].colour;
        assert_eq!(at(r.x, r.y), palette::shaded(base, palette::LEVELS - 1));
        assert_eq!(at(r.right() - 1, r.bottom() - 1), palette::shaded(base, 0));
        let mid = at(r.x + r.w / 2, r.y + r.h / 2);
        assert!(mid == base || mid == palette::shaded(base, palette::MID_LEVEL - 1), "{mid}");
        // Above the diagonal the shade follows the column, below it the row.
        assert_eq!(at(r.right() - 1, r.y), palette::shaded(base, 0));
        assert_eq!(at(r.x, r.bottom() - 1), palette::shaded(base, 0));
        for y in (r.y..r.bottom()).step_by(5) {
            for x in (r.x..r.right()).step_by(5) {
                assert_eq!(palette::category_of(at(x, y)), palette::category_of(base));
            }
        }
    }

    #[test]
    fn solid_folders_take_their_largest_category() {
        use crate::rules::{Category, Classification};
        let mut t = Tree::new("ux0:", 0);
        let d = t.add_dir(t.root(), "d");
        let big = t.add_file(d, "big", 900);
        let small = t.add_file(d, "small", 100);
        t.node_mut(big).class = (Category::Media as u8) << 4 | 2;
        t.node_mut(small).class = (Category::Games as u8) << 4;
        t.node_mut(d).class = (Category::Apps as u8) << 4;
        let media = (Category::Media as u8) << 4;
        assert_eq!(dominant_class(&t, d, Metric::Logical), media);
        assert_eq!(Classification::unpack(dominant_class(&t, d, Metric::Logical)).1, None);
        let empty = t.add_dir(t.root(), "empty");
        t.node_mut(empty).class = (Category::Saves as u8) << 4 | 1;
        assert_eq!(dominant_class(&t, empty, Metric::Logical), (Category::Saves as u8) << 4);
        // Too small to open, so it draws as one block in Media.
        let l = Layout::new(&t, t.root(), MAP, &Options { frame_min: 10_000, ..no_gutters() });
        let tile = l.tiles.iter().find(|x| x.kind == TileKind::Node(d)).unwrap();
        assert_eq!(tile.colour, palette::index_for(media));
    }

    #[test]
    fn classes_match_the_walk_for_every_folder() {
        let mut t = Tree::new("ux0:", 4096);
        let cats = [0u8, 1, 2, 3, 4, 5, 6];
        let mut dirs = vec![t.root()];
        for i in 0..60u64 {
            let parent = dirs[(i as usize * 7) % dirs.len()];
            if i % 4 == 0 {
                let d = t.add_dir(parent, &format!("d{i}"));
                dirs.push(d);
            } else {
                let f = t.add_file(parent, &format!("f{i}"), 1000 * (i % 9 + 1) * (i % 5 + 1));
                t.node_mut(f).class = cats[(i % 7) as usize] << 4;
            }
        }
        let empty = t.add_dir(t.root(), "empty");
        t.node_mut(empty).class = 3 << 4 | 1;
        for metric in [Metric::Allocated, Metric::Logical] {
            let c = Classes::new(&t, metric);
            for id in 0..t.len() as NodeId {
                if t.node(id).is_dir() {
                    assert_eq!(c.class(id), dominant_class(&t, id, metric), "folder {}", t.path(id));
                }
            }
            let mut want = [0u64; 7];
            for id in 0..t.len() as NodeId {
                if t.node(id).kind == NodeKind::File {
                    want[(t.node(id).class >> 4) as usize] += t.node(id).measure(metric);
                }
            }
            assert_eq!(c.totals, want);
            let a = Layout::new(&t, t.root(), MAP, &Options { metric, ..Options::default() });
            let b = Layout::with_classes(&t, t.root(), MAP, &Options { metric, ..Options::default() }, Some(&c));
            assert_eq!(a.tiles, b.tiles);
        }
    }

    #[test]
    fn live_classes_follow_interleaved_folders_and_metric_changes() {
        let mut tree = Tree::new("ux0:", 4096);
        let first = tree.add_dir(0, "first");
        let second = tree.add_dir(0, "second");
        let nested = tree.add_dir(first, "nested");
        let mut live = Classes::default();
        for i in 0..60 {
            let parent = [first, second, nested, 0][i % 4];
            let file = tree.add_file(parent, "file", 100 + i as u64 * 931);
            tree.node_mut(file).class = ((i % 7) as u8) << 4 | 2;
            tree.set_unscanned(500_000 - i as u64);
            let metric = if i < 30 { Metric::Allocated } else { Metric::Logical };
            live.update_scan(&tree, metric, true);
            let all = Classes::new(&tree, metric);
            assert_eq!(live.totals, all.totals);
            assert_eq!(live.by_node, all.by_node);
        }
        let mut finished = live.clone();
        let file = tree.add_file(first, "last", 1234);
        tree.node_mut(file).class = 0x42;
        tree.set_unscanned(0);
        tree.sort_children(Metric::Allocated);
        finished.update_scan(&tree, Metric::Logical, false);
        let all = Classes::new(&tree, Metric::Logical);
        assert_eq!(finished.totals, all.totals);
        assert_eq!(finished.by_node, all.by_node);
        assert!(finished.scan.is_none());

        let empty = Tree::new("uma0:", 4096);
        live.update_scan(&empty, Metric::Logical, true);
        assert_eq!(live.totals, [0; 7]);
        assert_eq!(live.by_node, [0]);
    }

    #[test]
    fn unscanned_block_fills_flat() {
        let mut t = flat_tree(&[100]);
        t.set_unscanned(300);
        let l = Layout::new(&t, t.root(), MAP, &no_gutters());
        let mut px = vec![0; SCREEN_W * SCREEN_H];
        let mut hit = vec![0; SCREEN_W * SCREEN_H];
        l.rasterize(&mut px, &mut hit, SCREEN_W);
        let r = l.tiles[0].rect;
        for y in r.y..r.bottom() {
            for x in r.x..r.right() {
                assert_eq!(px[y as usize * SCREEN_W + x as usize], palette::UNSCANNED);
            }
        }
    }
}
