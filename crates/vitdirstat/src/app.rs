//! Screen state shared by the Vita frontend and the host runner: the
//! current view, the layout, the P8 screen buffer, the hit-test buffer and
//! the selection.

use vitdirstat_core::layout::{Direction, NO_TILE, Options, SCREEN_H, SCREEN_W, TileKind};
use vitdirstat_core::rules::{Category, Classification, Protection, Subject};
use vitdirstat_core::text::{self, BODY, HEADING, META, SMALL, Span, Style};
use vitdirstat_core::tree::NodeKind;
use vitdirstat_core::{Layout, NodeId, Rect, Rules, Tree, format, palette};

use crate::font::{self, Font};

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
/// The sidebar's details panel, with its bottom border; the legend sits
/// below it.
const DETAILS: Rect = Rect::new(SIDEBAR.x + 1, SIDEBAR.y, SIDEBAR_W - 1, 192);

struct Details {
    name: String,
    size: String,
    category: String,
    note: Option<(&'static str, String)>,
}

/// A node's name as the header and title show it: the device without its
/// colon, so `ux0:` reads `ux0`.
fn display_name(tree: &Tree, id: NodeId) -> String {
    let name = tree.name(id);
    if tree.parent(id).is_none() { name.trim_end_matches(':').to_string() } else { name.to_string() }
}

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
#[cfg_attr(not(target_os = "vita"), allow(dead_code))]
#[derive(Clone, Copy, Debug, Default)]
pub struct Usage {
    pub total: u64,
    pub free: u64,
}

#[cfg_attr(not(target_os = "vita"), allow(dead_code))]
impl Usage {
    pub fn used(&self) -> u64 {
        self.total.saturating_sub(self.free)
    }
}

/// What the footer reports besides free space.
#[derive(Clone, Copy, Debug, Default)]
pub struct Status {
    pub usage: Usage,
    /// Share of the used space scanned so far, while a scan runs.
    pub progress: Option<f64>,
    /// When the scan on screen finished, in seconds since the Unix epoch.
    pub scanned_at: u64,
    /// Seconds to add to UTC for the console's local time.
    pub utc_offset: i64,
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
    font: Box<dyn Font>,
    rules: Rules,
}

impl App {
    pub fn new(tree: &Tree, font: Box<dyn Font>) -> App {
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
            font,
            rules: Rules::builtin(),
        }
    }

    #[cfg_attr(not(target_os = "vita"), allow(dead_code))]
    /// Back to the device root with nothing selected, for a new scan.
    pub fn reset(&mut self, tree: &Tree) {
        self.view = tree.root();
        self.selected = None;
        self.selected_node = None;
        self.layout = Layout::default();
    }

    /// Lays out the current view again and redraws the screen buffer. The
    /// scanner calls for this a few times a second while it runs.
    pub fn relayout(&mut self, tree: &Tree, status: Status) {
        self.layout = Layout::new(tree, self.view, MAP, &self.options);
        self.selected = self
            .selected_node
            .and_then(|n| self.layout.selectable().find(|&i| self.layout.tiles[i].kind == TileKind::Node(n)))
            .or_else(|| self.layout.selectable().next());
        self.remember_selection();
        self.totals = category_totals(tree, self.options.metric);
        self.compose(tree, status);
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
            self.draw_details(tree);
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
        self.draw_details(tree);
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

    /// Draws the frame, the map, the header, the sidebar and the footer
    /// into the P8 buffer, laid out as the mockup's `Screen.svelte`.
    fn compose(&mut self, tree: &Tree, status: Status) {
        self.pixels.fill(palette::BG);
        self.hit.fill(NO_TILE);
        self.layout.rasterize(&mut self.pixels, &mut self.hit, SCREEN_W);

        self.fill(Rect::new(0, HEADER_H - 1, SCREEN_W as i32, 1), palette::BORDER);
        self.fill(Rect::new(0, MAIN.bottom(), SCREEN_W as i32, 1), palette::BORDER);
        self.fill(Rect::new(SIDEBAR.x, SIDEBAR.y, 1, SIDEBAR.h), palette::BORDER);
        self.fill(Rect::new(SIDEBAR.x + 1, DETAILS.bottom() - 1, SIDEBAR.w - 1, 1), palette::BORDER);

        self.draw_header(tree);
        self.draw_title(tree);
        self.draw_details(tree);
        self.draw_legend();
        self.draw_footer(status);
        self.dirty = true;
    }

    fn text(&mut self, x: i32, y: i32, s: &str, style: Style, colour: u8) -> i32 {
        font::draw(&mut self.pixels, SCREEN_W, self.font.as_mut(), x, y, s, style, colour)
    }

    fn width(&mut self, s: &str, style: Style) -> i32 {
        text::width(self.font.as_mut(), s, style)
    }

    fn truncate(&mut self, s: &str, style: Style, max: i32) -> String {
        text::truncate(self.font.as_mut(), s, style, max)
    }

    fn baseline(&mut self, top: i32, line_height: f32, style: Style) -> i32 {
        text::baseline(self.font.as_mut(), top, line_height, style)
    }

    /// The wordmark, then the path from the device root to the open folder,
    /// with the device tab over the sidebar.
    fn draw_header(&mut self, tree: &Tree) {
        let wordmark = HEADING.bold();
        let y = self.baseline((HEADER_H - 22) / 2, 22.0, wordmark);
        let mut x = self.text(MARGIN, y, "VitDirStat", wordmark, palette::FG) + 16;
        let mut chain = vec![self.view];
        while let Some(p) = tree.parent(*chain.last().unwrap()) {
            chain.push(p);
        }
        chain.reverse();
        let right = MAIN.w - MARGIN;
        for (i, &id) in chain.iter().enumerate() {
            let last = i + 1 == chain.len();
            if i > 0 {
                x = self.text(x + 6, y, "/", META, palette::FG_MUTED) + 6;
            }
            let name = self.truncate(&display_name(tree, id), META, right - x);
            x = self.text(x, y, &name, META, if last { palette::FG } else { palette::FG_MUTED });
            if x >= right {
                break;
            }
        }

        let device = META.bold();
        let label = display_name(tree, tree.root());
        let w = (self.width(&label, device) + 16).max(44);
        let tab = Rect::new(SIDEBAR.x + 1 + 8, 0, w, HEADER_H - 1);
        let tx = tab.x + (w - self.width(&label, device)) / 2;
        let ty = self.baseline((HEADER_H - 1 - 22) / 2, 22.5, device);
        self.text(tx, ty, &label, device, palette::FG);
        self.fill(Rect::new(tab.x, tab.bottom() - 2, w, 2), palette::FG);
    }

    /// Above the map: the device label or the open folder's name, then its
    /// size in muted text.
    fn draw_title(&mut self, tree: &Tree) {
        let top = MAIN.y + 12;
        let y = self.baseline(top, 22.5, META);
        let size = format::size(tree.node(self.view).measure(self.options.metric));
        let size_w = self.width(&size, META);
        let name = display_name(tree, self.view);
        let name = self.truncate(&name, META.bold(), MAP.w - size_w - 6);
        let x = self.text(MARGIN, y, &name, META.bold(), palette::FG);
        self.text(x + 6, y, &size, META, palette::FG_MUTED);
    }

    /// The selection's name, size and share of the view, category and
    /// protection note, redrawn on its own when only the selection moves.
    fn draw_details(&mut self, tree: &Tree) {
        self.fill(Rect::new(DETAILS.x, DETAILS.y, DETAILS.w, DETAILS.h - 1), palette::BG);
        let (x, w) = (DETAILS.x + 16, DETAILS.w - 32);
        let mut top = DETAILS.y + 12;
        let Some(d) = self.details(tree) else {
            let y = self.baseline(top, 22.5, META);
            self.text(x, y, "Nothing selected", META, palette::FG_MUTED);
            self.dirty = true;
            return;
        };
        let name = self.truncate(&d.name, HEADING.bold(), w);
        let y = self.baseline(top, 27.5, HEADING.bold());
        self.text(x, y, &name, HEADING.bold(), palette::FG);
        top += 28 + 4;
        let y = self.baseline(top, 24.75, BODY);
        let size = self.truncate(&d.size, BODY, w);
        self.text(x, y, &size, BODY, palette::FG);
        top += 25 + 4;
        let y = self.baseline(top, 22.5, META);
        let category = self.truncate(&d.category, META, w);
        self.text(x, y, &category, META, palette::FG_MUTED);
        top += 23 + 4;
        if let Some((lead, rest)) = d.note {
            let spans = [Span { text: lead.to_string(), style: SMALL.bold() }, Span { text: rest, style: SMALL }];
            let lines = text::wrap(self.font.as_mut(), &spans, w);
            for (i, line) in lines.iter().enumerate() {
                let y = self.baseline(top + (i as f32 * 17.875) as i32, 17.875, SMALL);
                let coloured: Vec<(Span, u8)> = line
                    .iter()
                    .map(|s| (s.clone(), if s.style.bold { palette::FG } else { palette::FG_MUTED }))
                    .collect();
                font::draw_spans(&mut self.pixels, SCREEN_W, self.font.as_mut(), x, y, &coloured);
            }
        }
        self.dirty = true;
    }

    fn details(&self, tree: &Tree) -> Option<Details> {
        let t = self.layout.tiles.get(self.selected?)?;
        let whole = tree.node(self.view).measure(self.options.metric);
        let share = |bytes: u64| format!("{} · {}", format::size(bytes), format::percent(bytes, whole));
        Some(match t.kind {
            TileKind::SmallFiles { count, bytes, .. } => Details {
                name: format!("{count} small {}", if count == 1 { "file" } else { "files" }),
                size: share(bytes),
                category: "Too small to draw one by one".into(),
                note: None,
            },
            TileKind::Node(id) if tree.node(id).kind == NodeKind::Unscanned => Details {
                name: "Not scanned yet".into(),
                size: share(tree.node(id).size),
                category: "Shrinks as the scan reaches more files".into(),
                note: None,
            },
            TileKind::Node(id) => {
                let n = tree.node(id);
                let path = tree.path(id);
                let c = self.rules.classify(&Subject::new(&path, n.is_dir()));
                let (cat, sub) = Classification::unpack(n.class);
                let category = match sub {
                    Some(s) => format!("{} › {}", cat.name(), cat.subtype_name(s)),
                    None => cat.name().to_string(),
                };
                Details { name: tree.name(id).to_string(), size: share(n.measure(self.options.metric)), category, note: self.note(&c) }
            }
        })
    }

    /// The protection note: a bold lead naming the level, then what goes
    /// wrong, as the mockup's `protectionNote` writes it.
    fn note(&self, c: &Classification) -> Option<(&'static str, String)> {
        let explain = c.protection_rule.and_then(|r| self.rules.rules()[r].explain.clone());
        match c.protection {
            Protection::Safe => None,
            Protection::Caution => Some(("Caution.", explain.unwrap_or_else(|| "Deleting it is permanent.".into()))),
            Protection::Managed => {
                Some(("Uninstall only.", explain.unwrap_or_else(|| "Use Uninstall so LiveArea stays in sync.".into())))
            }
            Protection::Never => Some(("Locked.", explain.unwrap_or_default())),
        }
    }

    /// One 36 px row per category: swatch, name and size on the device.
    fn draw_legend(&mut self) {
        let mut top = DETAILS.bottom() + 4;
        let size_right = SCREEN_W as i32 - 16;
        for cat in Category::ALL {
            let colour = palette::index_for((cat as u8) << 4);
            self.fill(Rect::new(SIDEBAR.x + 1 + 32, top + 12, 12, 12), colour);
            let y = self.baseline(top + 7, 22.5, META);
            let size = format::size(self.totals[cat as usize]);
            let size_w = self.width(&size, META);
            self.text(size_right - size_w, y, &size, META, palette::FG_MUTED);
            let name_x = SIDEBAR.x + 1 + 32 + 12 + 10;
            let name = self.truncate(cat.name(), META, size_right - size_w - 8 - name_x);
            self.text(name_x, y, &name, META, palette::FG);
            top += 36;
        }
    }

    /// Button hints on the left; the scan state and free space on the right.
    fn draw_footer(&mut self, status: Status) {
        let y = self.baseline(MAIN.bottom() + 1 + (FOOTER_H - 1 - 22) / 2, 22.5, META);
        let mut x = MARGIN;
        for (glyph, label) in [("×", "Open"), ("○", "Up"), ("START", "Rescan")] {
            x = if glyph == "○" {
                // The system's Latin face has no ring; draw one the size of a
                // capital.
                let r = 5;
                self.ring(x + r, y - 6, r);
                x + 2 * r + 1
            } else {
                self.text(x, y, glyph, META.bold(), palette::FG)
            };
            x = self.text(x + 6, y, label, META, palette::FG_MUTED) + 12 + 4;
        }

        let free = format!("{} free", format::size(status.usage.free));
        let state = match status.progress {
            Some(p) => format!("Scanning {}%", (p * 100.0).round() as u32),
            None if status.scanned_at > 0 => {
                let local = status.scanned_at.saturating_add_signed(status.utc_offset);
                format!("Scanned {}", format::date(local))
            }
            None => String::new(),
        };
        let right = SCREEN_W as i32 - MARGIN;
        let free_x = right - self.width(&free, META);
        self.text(free_x, y, &free, META, palette::FG);
        if !state.is_empty() {
            let state_x = free_x - 16 - self.width(&state, META);
            self.text(state_x, y, &state, META, palette::FG_MUTED);
        }
    }

    /// A 1 px circle outline of radius `r` around (`cx`, `cy`).
    fn ring(&mut self, cx: i32, cy: i32, r: i32) {
        for dy in -r..=r {
            for dx in -r..=r {
                let d = ((dx * dx + dy * dy) as f32).sqrt();
                let a = (1.0 - (d - r as f32 + 0.5).abs()).clamp(0.0, 1.0);
                if a > 0.0 {
                    let (px, py) = ((cx + dx) as usize, (cy + dy) as usize);
                    self.pixels[py * SCREEN_W + px] = palette::text(palette::FG, (a * 255.0) as u8);
                }
            }
        }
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
