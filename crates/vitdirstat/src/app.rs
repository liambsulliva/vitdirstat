//! Screen state shared by the Vita frontend and the host runner: the
//! current view, the layout, the P8 screen buffer, the hit-test buffer and
//! the selection.

use vitdirstat_core::layout::{self, Direction, NO_TILE, Options, SCREEN_H, SCREEN_W, TileKind};
use vitdirstat_core::rules::{Category, Classification};
use vitdirstat_core::tree::NodeKind;
use vitdirstat_core::{Layout, NodeId, Rect, Tree, palette};

pub const HEADER_H: i32 = 48;
pub const FOOTER_H: i32 = 40;
pub const SIDEBAR_W: i32 = 260;
const MARGIN: i32 = 24;
/// From the top of the main area to the map: room for the title line,
/// which lines up with the sidebar's first line.
const MAP_TOP: i32 = 44;
/// The map column between the header and the footer.
pub const MAIN: Rect = Rect::new(0, HEADER_H, SCREEN_W as i32 - SIDEBAR_W, SCREEN_H as i32 - HEADER_H - FOOTER_H);
/// The map, inside its margins.
pub const MAP: Rect = Rect::new(MARGIN, MAIN.y + MAP_TOP, MAIN.w - 2 * MARGIN, MAIN.h - MAP_TOP - MARGIN);
pub const SIDEBAR: Rect = Rect::new(MAIN.w, HEADER_H, SIDEBAR_W, MAIN.h);

// The host runner draws one frame and takes no input.
#[cfg_attr(not(target_os = "vita"), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Up,
    Down,
    Left,
    Right,
    /// × with the default enter button: go into the selected folder.
    Open,
    /// ○: up one level.
    Back,
}

/// Free and total space of the device on screen.
#[derive(Clone, Copy, Debug, Default)]
pub struct Usage {
    pub total: u64,
    pub free: u64,
}

impl Usage {
    pub fn used(&self) -> u64 {
        self.total.saturating_sub(self.free)
    }
}

pub struct App {
    pub layout: Layout,
    /// The whole screen as palette indices; the GPU expands it.
    pub pixels: Vec<u8>,
    pub hit: Vec<u32>,
    pub palette: [u32; 256],
    pub view: NodeId,
    /// Index of the selected depth-1 tile.
    pub selected: Option<usize>,
    selected_node: Option<NodeId>,
    cursor: (i32, i32),
    /// The screen buffer changed since the frontend last uploaded it.
    pub dirty: bool,
    totals: [u64; 7],
    options: Options,
}

impl App {
    pub fn new(tree: &Tree) -> App {
        App {
            layout: Layout::default(),
            pixels: vec![palette::BG; SCREEN_W * SCREEN_H],
            hit: vec![NO_TILE; SCREEN_W * SCREEN_H],
            palette: palette::dark(),
            view: tree.root(),
            selected: None,
            selected_node: None,
            cursor: (MAP.x, MAP.y),
            dirty: true,
            totals: [0; 7],
            options: Options::default(),
        }
    }

    /// Lays out the current view again and redraws the screen buffer. The
    /// scanner calls for this a few times a second while it runs.
    pub fn relayout(&mut self, tree: &Tree, usage: Usage) {
        self.layout = Layout::new(tree, self.view, MAP, &self.options);
        self.selected = self
            .selected_node
            .and_then(|n| self.layout.selectable().find(|&i| self.layout.tiles[i].kind == TileKind::Node(n)))
            .or_else(|| self.layout.selectable().next());
        self.remember_selection();
        self.totals = category_totals(tree, self.options.metric);
        self.compose(tree, usage);
    }

    #[cfg_attr(not(target_os = "vita"), allow(dead_code))]
    /// Handles a button. Returns true when the view changed and needs a
    /// new layout.
    pub fn press(&mut self, button: Button, tree: &Tree) -> bool {
        let dir = match button {
            Button::Up => Direction::Up,
            Button::Down => Direction::Down,
            Button::Left => Direction::Left,
            Button::Right => Direction::Right,
            Button::Open => return self.open(tree),
            Button::Back => return self.back(tree),
        };
        let Some(from) = self.selected else { return false };
        if let Some((tile, cursor)) = self.layout.step(&self.hit, SCREEN_W, from, self.cursor, dir) {
            self.selected = Some(tile);
            self.cursor = cursor;
            self.remember_selection();
            self.draw_swatch(tree);
        }
        false
    }

    #[cfg_attr(not(target_os = "vita"), allow(dead_code))]
    /// Tap a tile to select it; tap the selected tile again to go in.
    pub fn tap(&mut self, x: i32, y: i32, tree: &Tree) -> bool {
        let Some(tile) = self.layout.selectable_at(x, y) else { return false };
        if self.selected == Some(tile) {
            return self.open(tree);
        }
        self.selected = Some(tile);
        self.cursor = (x, y);
        self.remember_selection();
        self.draw_swatch(tree);
        false
    }

    #[cfg_attr(not(target_os = "vita"), allow(dead_code))]
    /// The selection outline: 2 px, inset by 2 px.
    pub fn selection_rect(&self) -> Option<Rect> {
        let r = self.layout.tiles.get(self.selected?)?.rect;
        Some(Rect::new(r.x + 2, r.y + 2, r.w - 4, r.h - 4)).filter(|r| r.w > 4 && r.h > 4)
    }

    #[cfg_attr(not(target_os = "vita"), allow(dead_code))]
    fn open(&mut self, tree: &Tree) -> bool {
        let Some(TileKind::Node(id)) = self.selected.map(|i| self.layout.tiles[i].kind) else { return false };
        let n = tree.node(id);
        if n.kind != NodeKind::Dir || n.first_child == vitdirstat_core::tree::NO_NODE {
            return false;
        }
        self.view = id;
        self.selected_node = None;
        true
    }

    #[cfg_attr(not(target_os = "vita"), allow(dead_code))]
    fn back(&mut self, tree: &Tree) -> bool {
        let Some(parent) = tree.parent(self.view) else { return false };
        self.selected_node = Some(self.view);
        self.view = parent;
        true
    }

    fn remember_selection(&mut self) {
        let Some(i) = self.selected else { return };
        let t = &self.layout.tiles[i];
        if let TileKind::Node(n) = t.kind {
            self.selected_node = Some(n);
        }
        if !t.rect.contains(self.cursor.0, self.cursor.1) {
            self.cursor = (t.rect.x + t.rect.w / 2, t.rect.y + t.rect.h / 2);
        }
    }

    /// Draws the frame, the map and the sidebar into the P8 buffer. Text
    /// waits for the system font, so the sidebar shows bars for now, and
    /// the header's wordmark and path and the map's title line are empty
    /// space.
    fn compose(&mut self, tree: &Tree, usage: Usage) {
        self.pixels.fill(palette::BG);
        self.hit.fill(NO_TILE);
        self.layout.rasterize(&mut self.pixels, &mut self.hit, SCREEN_W);

        self.fill(Rect::new(0, HEADER_H - 1, SCREEN_W as i32, 1), palette::BORDER);
        self.fill(Rect::new(0, MAIN.bottom(), SCREEN_W as i32, 1), palette::BORDER);
        self.fill(Rect::new(SIDEBAR.x, SIDEBAR.y, 1, SIDEBAR.h), palette::BORDER);

        self.draw_swatch(tree);
        let x = SIDEBAR.x + MARGIN;
        let width = SIDEBAR.w - 2 * MARGIN;
        let largest = self.totals.iter().copied().max().unwrap_or(0).max(1);
        for (row, cat) in Category::ALL.into_iter().enumerate() {
            let y = SIDEBAR.y + 96 + row as i32 * 36;
            let colour = palette::index_for((cat as u8) << 4);
            self.fill(Rect::new(x, y, 16, 16), colour);
            let bar = ((self.totals[cat as usize] as f64 / largest as f64) * (width - 28) as f64).round() as i32;
            self.fill(Rect::new(x + 28, y + 6, bar.max(1), 4), colour);
        }

        if usage.total > 0 {
            let bar = Rect::new(MARGIN, MAIN.bottom() + (FOOTER_H - 8) / 2, SCREEN_W as i32 - 2 * MARGIN, 8);
            let used = (usage.used() as f64 / usage.total as f64 * bar.w as f64).round() as i32;
            self.fill(bar, palette::BORDER);
            self.fill(Rect::new(bar.x, bar.y, used, bar.h), palette::FG_MUTED);
        }
        self.dirty = true;
    }

    /// The selection's colour at the top of the sidebar, redrawn on its own
    /// when only the selection moves.
    fn draw_swatch(&mut self, tree: &Tree) {
        let swatch = Rect::new(SIDEBAR.x + MARGIN, SIDEBAR.y + MARGIN, SIDEBAR.w - 2 * MARGIN, 32);
        let colour = self.selected.map_or(palette::BG, |i| {
            let t = self.layout.tiles[i];
            match t.kind {
                TileKind::Node(id) if t.has_children => {
                    palette::index_for(layout::dominant_class(tree, id, self.options.metric))
                }
                _ => t.colour,
            }
        });
        self.fill(swatch, colour);
        self.dirty = true;
    }

    fn fill(&mut self, r: Rect, colour: u8) {
        for y in r.y.max(0)..r.bottom().min(SCREEN_H as i32) {
            let row = y as usize * SCREEN_W;
            let (x0, x1) = (r.x.max(0) as usize, r.right().min(SCREEN_W as i32) as usize);
            if x0 < x1 {
                self.pixels[row + x0..row + x1].fill(colour);
            }
        }
    }

    /// Expands the P8 buffer to 32-bit ARGB for an SDL streaming texture.
    pub fn expand(&self, out: &mut [u8], pitch: usize) {
        for (y, row) in self.pixels.chunks_exact(SCREEN_W).enumerate() {
            let line = &mut out[y * pitch..y * pitch + SCREEN_W * 4];
            for (px, &p) in line.chunks_exact_mut(4).zip(row) {
                px.copy_from_slice(&(0xff00_0000 | self.palette[p as usize]).to_le_bytes());
            }
        }
    }
}

/// Bytes per category over every file in the tree.
fn category_totals(tree: &Tree, metric: vitdirstat_core::Metric) -> [u64; 7] {
    let mut totals = [0u64; 7];
    for id in 0..tree.len() as NodeId {
        let n = tree.node(id);
        if n.kind == NodeKind::File {
            let (cat, _) = Classification::unpack(n.class);
            totals[cat as usize] += n.measure(metric);
        }
    }
    totals
}
