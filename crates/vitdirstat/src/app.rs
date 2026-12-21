//! Screen state shared by the Vita frontend and the host runner: the
//! current view, the layout, the P8 screen buffer, the hit-test buffer and
//! the selection.

use vitdirstat_core::layout::{Classes, Direction, NO_TILE, Options, SCREEN_H, SCREEN_W, TileKind};
use vitdirstat_core::rules::{self, Category, Classification, Subject};
use vitdirstat_core::text::{self, BODY, HEADING, META, SMALL, Span, Style};
use vitdirstat_core::tree::NodeKind;
use vitdirstat_core::{Layout, Metric, NodeId, Rect, Rules, Tree, format, palette};

use crate::font::{self, Font};

pub mod viewer;
mod files;
mod menu;
mod modal;
use menu::{MenuItem, ROW_H as MENU_ROW_H};
mod ops;
mod ops_draw;
pub mod sort;
pub mod ops_settings;
#[cfg(test)]
mod ops_tests;

#[cfg_attr(not(target_os = "vita"), allow(unused_imports))]
pub use ops::{ConflictView, JobView, Request, Side};
pub mod usb_ui;
pub mod connect;
pub mod tailnet;
#[cfg(test)]
mod copy_tests;
#[cfg(test)]
mod relayout_tests;
#[cfg(test)]
mod tree_swap_tests;
#[cfg(test)]
mod list_paging_tests;
pub mod settings;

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
}

/// Whether `id` is a device's own folder: the root of a device's tree, or
/// a direct child of the combined tree's root. Decided by position, not
/// by name, so a file name with a colon can't pass for a device.
fn is_device(tree: &Tree, id: NodeId) -> bool {
    match tree.parent(id) {
        None => !tree.name(id).is_empty(),
        Some(p) => tree.parent(p).is_none() && tree.name(p).is_empty(),
    }
}

/// A node's name as the header and title show it: a device without its
/// colon, so `ux0:` reads `ux0`, and the root of the combined tree as All.
fn display_name(tree: &Tree, id: NodeId) -> String {
    match tree.name(id) {
        "" if tree.parent(id).is_none() => "All".to_string(),
        name if is_device(tree, id) => name.trim_end_matches(':').to_string(),
        name => name.to_string(),
    }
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
    /// △: switch between the map and the Largest list.
    View,
    /// START: the Start menu.
    Start,
    /// SELECT: move focus between the main area and the sidebar.
    Select,
    /// □: mark or unmark for deletion.
    Mark,
}

/// What the frontend does for the app, chosen in the Start menu.
#[cfg_attr(not(target_os = "vita"), allow(dead_code))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// Open device tab `n`.
    Device(usize),
    Rescan,
    Export,
    /// A toast went up; start its timer.
    Toast,
    UsbStart,
    UsbStop,
    /// The popup of a failed start closed.
    UsbDismiss,
    View(viewer::Request),
    /// File operation requests wait in [`App::take_requests`].
    Ops,
    Connect(connect::Request),
    Tailnet(tailnet::Request),
    Settings(crate::settings::Event),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Focus {
    Main,
    Sidebar,
}

const DETAILS_W: i32 = 600;
const DETAILS_LABEL_W: i32 = 136;

/// What the main area shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Map,
    /// The biggest files and folders below the open folder.
    Largest,
    /// Everything marked for deletion.
    Marked,
}

/// The Largest list keeps this many rows, as the mockup does.
const LARGEST_ROWS: usize = 300;
const ROW_H: i32 = 48;
/// The list's own header bar under the app header.
const LIST_BAR_H: i32 = 40;
const LIST_TOP: i32 = MAIN.y + LIST_BAR_H;
/// The Marked view's closing Delete row.
const DELETE_ROW_H: i32 = 56;
/// Whole rows that fit between the list's bar and the footer.
const VISIBLE_ROWS: usize = ((MAIN.h - LIST_BAR_H) / ROW_H) as usize;

/// See [`App::recomputed`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Recomputed {
    pub classes: u32,
    pub layouts: u32,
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
    pub mode: Mode,
    /// The Largest or Marked list in its sort order, its selected row and its first
    /// visible row.
    rows: Vec<NodeId>,
    row: usize,
    scroll: usize,
    /// Device tab labels over the sidebar, the open one, and where each
    /// was drawn, for touch.
    tabs: Vec<String>,
    tab: usize,
    tab_rects: Vec<Rect>,
    /// Where the list's header drew its sort, for a tap to reverse it.
    sort_rect: Option<Rect>,
    /// A short message over the bottom of the map, such as where a report
    /// was saved.
    pub toast: Option<String>,
    /// The category the legend solos; every other type draws grey.
    highlight: Option<Category>,
    focus: Focus,
    /// The legend row the D-pad is on while the sidebar has focus.
    legend_row: usize,
    menu: Option<menu::Menu>,
    menu_hits: menu::MenuHits,
    /// The file operation screens, settings and the running job.
    pub ops: ops::Ops,
    /// The node the Details overlay shows.
    details_of: Option<NodeId>,
    /// Where the open overlay was drawn; everything else dims.
    pub(super) panel: Option<Rect>,
    /// Where the toast card was drawn, which stays bright over a modal's
    /// dimmed backdrop.
    toast_card: Option<Rect>,
    /// Paths marked for deletion. Paths, not node ids, so marks hold
    /// across device tabs, All and rescans.
    marks: std::collections::BTreeSet<String>,
    /// Requests for the frontend, taken with [`App::take_actions`].
    actions: Vec<Action>,
    /// The last status the footer showed, kept for redraws.
    status: Status,
    timings: Vec<(&'static str, f64)>,
    /// How many times the colour classes and layouts were worked out
    /// rather than taken from a cache, for the tests and the log.
    pub recomputed: Recomputed,
    /// The tree's node count at the last full relayout, so a held one
    /// can tell the tree only grew.
    held_len: u64,
    /// Each folder's colour class and the category totals for the tree the
    /// key names, and the keys the layout and list rows were made for.
    classes: Classes,
    tree_key: Option<u64>,
    layout_key: Option<(u64, NodeId)>,
    /// The last few trees' colour classes and views' layouts, newest last,
    /// so switching device tabs or going back up is quick.
    class_cache: Vec<(u64, Classes)>,
    layout_cache: Vec<((u64, NodeId), Layout)>,
    rows_key: Option<(u64, NodeId, Mode, usize, sort::Sort)>,
    /// Time spent in text drawing and in rule lookups since the last
    /// compose began, for the stage timings.
    text_ms: f64,
    classify_ms: f64,
    usb: usb_ui::UsbUi,
    /// The open viewer, and what the Start menu offers to open.
    pub viewers: viewer::Viewers,
    /// FTP.
    pub connect: connect::Connect,
    /// Tailvita MCP: its state and its screens.
    pub tailnet: tailnet::Tailnet,
    /// The settings and their screen; derefs to [`crate::settings::Settings`].
    pub settings: settings::Screen,
}

impl App {
    pub fn new(tree: &Tree, font: Box<dyn Font>) -> App {
        let mut settings = settings::Screen::default();
        connect::register(&mut settings);
        sort::register(&mut settings);
        tailnet::register(&mut settings);
        usb_ui::register(&mut settings);
        ops::register(&mut settings);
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
            mode: Mode::Map,
            rows: Vec::new(),
            row: 0,
            scroll: 0,
            tabs: vec![display_name(tree, tree.root())],
            tab: 0,
            tab_rects: Vec::new(),
            sort_rect: None,
            toast: None,
            highlight: None,
            focus: Focus::Main,
            legend_row: 0,
            menu: None,
            menu_hits: Default::default(),
            ops: ops::Ops::new(),
            details_of: None,
            panel: None,
            toast_card: None,
            marks: Default::default(),
            actions: Vec::new(),
            status: Status::default(),
            timings: Vec::new(),
            recomputed: Recomputed::default(),
            held_len: 0,
            classes: Classes::default(),
            tree_key: None,
            layout_key: None,
            class_cache: Vec::new(),
            layout_cache: Vec::new(),
            rows_key: None,
            text_ms: 0.0,
            classify_ms: 0.0,
            usb: Default::default(),
            viewers: Default::default(),
            connect: Default::default(),
            tailnet: Default::default(),
            settings,
        }
    }

    #[cfg_attr(not(target_os = "vita"), allow(dead_code))]
    /// Back to the device root with nothing selected, for a new scan.
    pub fn reset(&mut self, tree: &Tree) {
        self.forget_tree();
        self.view = tree.root();
    }

    #[cfg_attr(not(target_os = "vita"), allow(dead_code))]
    /// Drops every node id the screen holds, and the Start menu or Details
    /// that act on them. The frontend calls it the moment it puts another
    /// tree under the app (a tab change, a full rescan), since inputs later
    /// in the same frame would otherwise read the old tree's ids in the new
    /// one.
    pub fn forget_tree(&mut self) {
        if self.menu.is_some() || self.details_of.is_some() {
            self.menu = None;
            self.details_of = None;
            self.panel = None;
        }
        self.view = 0;
        self.selected = None;
        self.selected_node = None;
        self.layout = Layout::default();
        self.rows.clear();
        (self.row, self.scroll) = (0, 0);
        (self.tree_key, self.layout_key, self.rows_key) = (None, None, None);
    }

    #[cfg_attr(not(target_os = "vita"), allow(dead_code))]
    /// Moves every held id through a targeted rescan's map, old id to new
    /// id or `NO_NODE` for what's gone. The menu and Details stay open
    /// while the node they act on is still there; when it's gone they
    /// close, back at the device root. A gone open folder falls back to the
    /// root too.
    pub fn remap_scan(&mut self, map: &[NodeId]) {
        let get = |id: NodeId| map.get(id as usize).copied().filter(|&n| n != vitdirstat_core::tree::NO_NODE);
        let acted_on = if self.details_of.is_some() { self.details_of } else if self.menu.is_some() { self.target() } else { None };
        if acted_on.is_some_and(|id| get(id).is_none()) {
            self.forget_tree();
            return;
        }
        let target = self.target();
        self.view = get(self.view).unwrap_or(0);
        self.selected_node = self.selected_node.and_then(get);
        self.details_of = self.details_of.and_then(get);
        self.rows = self.rows.iter().filter_map(|&r| get(r)).collect();
        if let Some(i) = target.and_then(get).and_then(|t| self.rows.iter().position(|&r| r == t)) {
            self.row = i;
        }
        self.row = self.row.min(self.rows.len());
        self.scroll = self.scroll.min(self.row);
        let mut whole = true;
        for t in &mut self.layout.tiles {
            if let TileKind::Node(id) = &mut t.kind {
                match get(*id) {
                    Some(n) => *id = n,
                    None => whole = false,
                }
            }
        }
        if !whole {
            // The next relayout finds the selection again by its node.
            if let Some(n) = target.and_then(get) {
                self.selected_node = Some(n);
            }
            self.layout = Layout::default();
            self.selected = None;
        }
        (self.tree_key, self.layout_key, self.rows_key) = (None, None, None);
    }

    /// Whether every node id the screen holds is inside `tree`. A missed
    /// [`App::forget_tree`] then costs the selection instead of a panic.
    fn ids_fit(&self, tree: &Tree) -> bool {
        let fits = |id: NodeId| (id as usize) < tree.len();
        fits(self.view)
            && self.selected_node.is_none_or(fits)
            && self.details_of.is_none_or(fits)
            && self.rows.iter().all(|&r| fits(r))
            && self.layout.tiles.iter().all(|t| !matches!(t.kind, TileKind::Node(id) if !fits(id)))
    }

    /// Forgets the held ids when they don't fit `tree`, and says so.
    fn fit_to(&mut self, tree: &Tree) {
        if !self.ids_fit(tree) {
            crate::log::write("node ids from another tree; back to the root");
            self.forget_tree();
        }
    }

    #[cfg_attr(not(target_os = "vita"), allow(dead_code))]
    /// Drops everything worked out from the tree's classes: colours,
    /// totals, layouts and list rows. Changing classes leaves the tree's
    /// size the same, so the caches can't tell on their own.
    pub fn forget_classes(&mut self) {
        (self.tree_key, self.layout_key, self.rows_key) = (None, None, None);
        self.class_cache.clear();
        self.layout_cache.clear();
    }

    #[cfg_attr(not(target_os = "vita"), allow(dead_code))]
    /// Colour classes worked out off the frame for `tree`, such as the
    /// All tab's, so laying it out doesn't work them out again.
    pub fn prime_classes(&mut self, tree: &Tree, classes: Classes) {
        if self.options.metric == Metric::Allocated {
            remember(&mut self.class_cache, tree_key(tree), classes);
        }
    }

    #[cfg_attr(not(target_os = "vita"), allow(dead_code))]
    /// The device tabs, such as `ux0`, `uma0` and `All`, and the open one.
    pub fn set_tabs(&mut self, labels: Vec<String>, open: usize) {
        self.tabs = labels;
        self.tab = open;
    }

    #[cfg_attr(not(target_os = "vita"), allow(dead_code))]
    /// The device tab under a touch, if any.
    pub fn tab_at(&self, x: i32, y: i32) -> Option<usize> {
        self.tab_rects.iter().position(|r| r.contains(x, y))
    }

    #[cfg_attr(not(target_os = "vita"), allow(dead_code))]
    /// Moves every remembered node to its id in a rebuilt tree, as the All
    /// view's combined tree is rebuilt while a scan runs.
    pub fn remap(&mut self, f: impl Fn(NodeId) -> NodeId) {
        self.view = f(self.view);
        self.selected_node = self.selected_node.map(&f);
        self.details_of = self.details_of.map(&f);
        for r in &mut self.rows {
            *r = f(*r);
        }
    }

    /// Lays out the current view again and redraws the screen buffer. The
    /// scanner calls for this a few times a second while it runs.
    pub fn relayout(&mut self, tree: &Tree, status: Status) {
        self.relayout_with(tree, status, false);
    }

    #[cfg_attr(not(target_os = "vita"), allow(dead_code))]
    /// A relayout for an input while a scan grows `tree`: the colour
    /// classes and the layout from the last live update stay, so the press
    /// only pays for a redraw. A scan only appends nodes, so the ids they
    /// hold stay valid. A new folder or device still lays out in full.
    pub fn relayout_held(&mut self, tree: &Tree, status: Status) {
        self.relayout_with(tree, status, true);
    }

    fn relayout_with(&mut self, tree: &Tree, status: Status, hold: bool) {
        self.fit_to(tree);
        // The tree changes only during a scan or after a device switch;
        // the colour classes, the totals and the layout are kept until it
        // or the open folder changes, so most inputs only redraw.
        let live = status.progress.is_some();
        let finishing = !live && self.status.progress.is_some() && self.tree_key.is_some();
        if finishing {
            self.forget_classes();
        }
        let mut key = tree_key(tree);
        if hold {
            if let (Some(old), Some((_, view))) = (self.tree_key, self.layout_key) {
                if view == self.view && tree.len() as u64 >= self.held_len {
                    key = old;
                }
            }
        }
        if !hold || self.tree_key != Some(key) {
            self.held_len = tree.len() as u64;
        }
        if self.tree_key != Some(key) {
            let t = std::time::Instant::now();
            if live || finishing {
                self.recomputed.classes += 1;
                if tree.name(tree.root()).is_empty() {
                    self.classes = Classes::new(tree, self.options.metric);
                } else {
                    if !finishing && self.tree_key.is_none() {
                        self.classes = Classes::default();
                    }
                    self.classes.update_scan(tree, self.options.metric, live);
                }
            } else {
                self.classes = match self.class_cache.iter().position(|(k, _)| *k == key) {
                    Some(i) => self.class_cache.remove(i).1,
                    None => {
                        self.recomputed.classes += 1;
                        Classes::new(tree, self.options.metric)
                    }
                };
            }
            if !live {
                remember(&mut self.class_cache, key, self.classes.clone());
            }
            self.totals = self.classes.totals;
            self.tree_key = Some(key);
            self.timing("colour classes", t);
        }
        if self.layout_key != Some((key, self.view)) {
            let t = std::time::Instant::now();
            let lkey = (key, self.view);
            self.layout = match self.layout_cache.iter().position(|(k, _)| *k == lkey).filter(|_| !live) {
                Some(i) => self.layout_cache.remove(i).1,
                None => {
                    self.recomputed.layouts += 1;
                    Layout::with_classes(tree, self.view, MAP, &self.options, Some(&self.classes))
                }
            };
            if !live {
                remember(&mut self.layout_cache, lkey, self.layout.clone());
            }
            self.layout_key = Some(lkey);
            self.timing("layout", t);
        }
        self.selected = self
            .selected_node
            .and_then(|n| self.layout.selectable().find(|&i| self.layout.tiles[i].kind == TileKind::Node(n)))
            .or_else(|| self.layout.selectable().next());
        self.remember_selection();
        let rows_key = (key, self.view, self.mode, self.marks.len(), self.sort());
        if self.mode != Mode::Map && (self.rows.is_empty() || self.rows_key != Some(rows_key)) {
            self.rows_key = Some(rows_key);
            // Keep the selected row across a rescan's relayouts; after a
            // view change, select what the map had selected or the folder
            // just left.
            let keep = self.rows.get(self.row).copied().or(self.selected_node);
            let on_delete_row = self.mode == Mode::Marked && self.row == self.rows.len() && !self.rows.is_empty();
            let t = std::time::Instant::now();
            let mut rows = match self.mode {
                Mode::Largest => largest(tree, self.view, self.options.metric),
                _ => self.marked_rows(tree),
            };
            rows_key.4.apply(tree, self.options.metric, &mut rows);
            self.rows = rows;
            self.timing("list rows", t);
            self.row = match keep.and_then(|n| self.rows.iter().position(|&r| r == n)) {
                Some(i) if !on_delete_row => i,
                _ if on_delete_row => self.rows.len(),
                _ => 0,
            };
            self.row = self.row.min(self.last_row());
            self.scroll_to_row();
        }
        let t = std::time::Instant::now();
        self.compose(tree, status);
        self.timing("compose", t);
    }

    /// Adds the time since `start` to the running total for `name`.
    fn timing(&mut self, name: &'static str, start: std::time::Instant) {
        self.record(name, start.elapsed().as_secs_f64() * 1000.0);
    }

    fn record(&mut self, name: &'static str, ms: f64) {
        match self.timings.iter_mut().find(|(n, _)| *n == name) {
            Some(entry) => entry.1 = ms,
            None => self.timings.push((name, ms)),
        }
    }

    /// What each stage cost the last time it ran, for the slow-frame log
    /// and the host bench.
    pub fn timings(&self) -> Vec<(&'static str, f64)> {
        self.timings.clone()
    }

    #[cfg_attr(not(target_os = "vita"), allow(dead_code))]
    /// Handles a button. Returns true when the view changed and needs a
    /// new layout.
    pub fn press(&mut self, button: Button, tree: &Tree) -> bool {
        // A file operation modal that this press opened needs a full
        // compose to appear; the press's own redraw covers only the list.
        let was_open = self.ops_open();
        let changed = self.press_on(button, tree);
        changed || (!was_open && self.ops_open())
    }

    fn press_on(&mut self, button: Button, tree: &Tree) -> bool {
        self.fit_to(tree);
        if self.viewers.is_open() {
            return viewer::press(self, button);
        }
        if self.ops_open() {
            return self.press_ops(button, tree);
        }
        if self.tailnet.is_open() {
            return tailnet::press(self, button);
        }
        if self.settings.is_open {
            let changed = settings::press(self, button);
            self.take_expert_confirm();
            return changed;
        }
        if self.connect.is_open() {
            return connect::press(self, button);
        }
        if self.usb.panel.is_some() {
            return self.press_usb(button);
        }
        if self.details_of.is_some() {
            if matches!(button, Button::Back | Button::Start) {
                self.close_overlay();
                return true;
            }
            return false;
        }
        if self.menu.is_some() {
            return self.press_menu(button, tree);
        }
        match button {
            Button::Start => {
                self.open_menu(tree);
                return false;
            }
            Button::Select => {
                self.focus = if self.focus == Focus::Main { Focus::Sidebar } else { Focus::Main };
                return true;
            }
            _ if self.focus == Focus::Sidebar => return self.press_sidebar(button),
            _ => {}
        }
        if button == Button::View {
            self.mode = match self.mode {
                Mode::Map => Mode::Largest,
                Mode::Largest => Mode::Marked,
                Mode::Marked => Mode::Map,
            };
            self.rows.clear();
            (self.row, self.scroll) = (0, 0);
            return true;
        }
        if button == Button::Mark {
            return self.toggle_mark(tree);
        }
        if self.mode != Mode::Map {
            return self.press_list(button, tree);
        }
        let dir = match button {
            Button::Up => Direction::Up,
            Button::Down => Direction::Down,
            Button::Left => Direction::Left,
            Button::Right => Direction::Right,
            Button::Open => return self.open(tree),
            Button::Back => return self.back(tree),
            Button::View | Button::Start | Button::Select | Button::Mark => return false,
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
        let was_open = self.ops_open();
        let changed = self.tap_on(x, y, tree);
        changed || (!was_open && self.ops_open())
    }

    fn tap_on(&mut self, x: i32, y: i32, tree: &Tree) -> bool {
        self.fit_to(tree);
        if self.viewers.is_open() {
            return viewer::tap(self, x, y);
        }
        if self.ops_open() {
            return self.tap_ops(x, y, tree);
        }
        if self.tailnet.is_open() {
            return tailnet::tap(self, x, y);
        }
        if self.settings.is_open {
            let changed = settings::tap(self, x, y);
            self.take_expert_confirm();
            return changed;
        }
        if let Some(redraw) = connect::tap(self, x, y) {
            return redraw;
        }
        if self.usb.panel.is_some() {
            return self.tap_usb(x, y);
        }
        if self.panel.is_none() && self.tap_usb_footer(x, y) {
            return true;
        }
        // An open panel takes every tap: outside it closes the panel, as
        // the mockup's backdrop does; a tap on the menu runs its row.
        if let Some(panel) = self.panel {
            if panel.contains(x, y) {
                return self.menu.is_some() && self.tap_menu(x, y, tree);
            }
            self.close_overlay();
            return true;
        }
        if let Some(cat) = legend_row_at(x, y) {
            self.solo(cat);
            return true;
        }
        if self.mode != Mode::Map {
            if self.sort_rect.is_some_and(|r| r.contains(x, y)) {
                let sort = self.sort();
                self.set_sort(sort.reversed());
                return true;
            }
            if x >= MAIN.w || y < LIST_TOP {
                return false;
            }
            let row = self.scroll + ((y - LIST_TOP) / ROW_H) as usize;
            if row > self.last_row() || self.rows.is_empty() || row >= self.scroll + VISIBLE_ROWS {
                return false;
            }
            if row == self.row {
                return self.open_row(tree);
            }
            self.row = row;
            self.draw_list(tree);
            self.draw_details(tree);
            return false;
        }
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
    /// The selection outline: 2 px, inset by 2 px on large tiles, or flush on
    /// small/thin tiles so the cursor never disappears.
    pub fn selection_rect(&self) -> Option<Rect> {
        if self.mode != Mode::Map {
            if self.rows.is_empty() || self.row > self.last_row() || self.row < self.scroll {
                return None;
            }
            let y = LIST_TOP + (self.row - self.scroll) as i32 * ROW_H;
            let h = if self.row == self.rows.len() { DELETE_ROW_H } else { ROW_H };
            return Some(Rect::new(2, y + 2, MAIN.w - 4, h - 4));
        }
        let r = self.layout.tiles.get(self.selected?)?.rect;
        if r.w <= 0 || r.h <= 0 {
            return None;
        }
        let inset_x = if r.w >= 8 { 2 } else { 0 };
        let inset_y = if r.h >= 8 { 2 } else { 0 };
        let w = (r.w - 2 * inset_x).max(2);
        let h = (r.h - 2 * inset_y).max(2);
        let x = (r.x + inset_x).min(MAP.right() - w).max(MAP.x);
        let y = (r.y + inset_y).min(MAP.bottom() - h).max(MAP.y);
        Some(Rect::new(x, y, w, h))
    }

    #[cfg_attr(not(target_os = "vita"), allow(dead_code))]
    fn open(&mut self, tree: &Tree) -> bool {
        let Some(TileKind::Node(id)) = self.selected.map(|i| self.layout.tiles[i].kind) else { return false };
        let n = tree.node(id);
        if n.kind == NodeKind::File {
            self.show_details(id, tree);
            return false;
        }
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

    /// Solos `cat` in the legend, or clears the highlight when it's
    /// already soloed. Only palette entries change, so the map and the
    /// hit-test buffer stay as they are.
    pub fn solo(&mut self, cat: Category) {
        self.highlight = if self.highlight == Some(cat) { None } else { Some(cat) };
        self.palette = palette::dark();
        if let Some(keep) = self.highlight {
            palette::grey_out(&mut self.palette, |c, _| c == keep);
        }
        self.dirty = true;
    }

    #[cfg_attr(not(target_os = "vita"), allow(dead_code))]
    /// One line of the interface's state, for the end-to-end tests to check
    /// after each input: `key=value` pairs separated by spaces, with
    /// values that may hold spaces quoted.
    pub fn trace(&self, tree: &Tree) -> String {
        if !self.ids_fit(tree) {
            return format!("tab={} stale", self.tabs.get(self.tab).cloned().unwrap_or_default());
        }
        let selected = match self.mode {
            Mode::Map => self.selected.and_then(|i| self.layout.tiles.get(i)).map(|t| match t.kind {
                TileKind::Node(id) => tree.path(id),
                TileKind::SmallFiles { count, .. } => format!("{count} small files"),
            }),
            Mode::Largest | Mode::Marked => self.rows.get(self.row).map(|&id| tree.path(id)),
        };
        let menu = self.menu.map_or("closed".to_string(), |m| {
            let item = self.menu_items(tree).get(m.index).map_or("?".to_string(), |i| format!("{i:?}"));
            format!("{item}:{}", self.tabs.get(m.device).cloned().unwrap_or_default())
        });
        format!(
            "tab={} view={:?} mode={:?} selected={:?} kind={} marked={} focus={:?} legend={} highlight={} menu={} details={:?} toast={:?} ops={:?} sort={} expert={}{} {} {} {} {}",
            self.tabs.get(self.tab).cloned().unwrap_or_default(),
            tree.path(self.view),
            self.mode,
            selected.unwrap_or_default(),
            self.target().map_or("none", |id| if tree.node(id).is_dir() { "dir" } else { "file" }),
            self.marks.len(),
            self.focus,
            Category::ALL[self.legend_row].name(),
            self.highlight.map_or("none", |c| c.name()),
            menu,
            self.details_of.map(|id| tree.path(id)).unwrap_or_default(),
            self.toast.clone().unwrap_or_default(),
            self.ops_trace(),
            self.sort().value(),
            self.expert(),
            self.viewers.trace(),
            self.connect.trace(&self.tailnet.seen),
            self.tailnet.trace(),
            self.settings.trace(),
            self.usb_trace(),
        )
    }

    #[cfg_attr(not(target_os = "vita"), allow(dead_code))]
    /// The frontend's to-do list from the Start menu, emptied.
    pub fn take_actions(&mut self) -> Vec<Action> {
        std::mem::take(&mut self.actions)
    }

    #[cfg_attr(not(target_os = "vita"), allow(dead_code))]
    /// Whether an overlay covers the screen, so the frontend leaves out
    /// the selection outline.
    pub fn has_overlay(&self) -> bool {
        self.panel.is_some() || self.ops_open() || self.viewers.is_open()
    }

    #[cfg_attr(not(target_os = "vita"), allow(dead_code))]
    /// Whether `r` is covered by the active toast card.
    pub fn toast_covers(&self, r: &Rect) -> bool {
        self.toast_card.is_some_and(|t| t.intersects(r))
    }

    #[cfg_attr(not(target_os = "vita"), allow(dead_code))]
    /// Whether a modal panel (the Start menu or Details) is open.
    pub fn has_panel(&self) -> bool {
        self.panel.is_some() || self.ops_open()
    }

    fn close_overlay(&mut self) {
        self.menu = None;
        self.details_of = None;
        self.panel = None;
        self.usb.panel = None;
        self.connect.overlay = None;
    }

    /// The node the selection stands for, if it's a real file or folder.
    fn target(&self) -> Option<NodeId> {
        let kind = match self.mode {
            Mode::Map => self.layout.tiles.get(self.selected?)?.kind,
            Mode::Largest | Mode::Marked => TileKind::Node(*self.rows.get(self.row)?),
        };
        match kind {
            TileKind::Node(id) => Some(id),
            TileKind::SmallFiles { .. } => None,
        }
    }

    fn show_details(&mut self, id: NodeId, tree: &Tree) {
        self.close_overlay();
        self.details_of = Some(id);
        self.draw_details_panel(tree);
    }

    /// The Details overlay as the mockup's `Details.svelte` draws it: the
    /// name, then label and value rows, then how to close it.
    fn draw_details_panel(&mut self, tree: &Tree) {
        let Some(id) = self.details_of else { return };
        if id as usize >= tree.len() {
            self.close_overlay();
            return;
        }
        let n = tree.node(id);
        let path = tree.path(id);
        let c = self.classify(&path, n.is_dir());
        let (cat, sub) = Classification::unpack(n.class);
        let mut rows: Vec<(&str, String)> = vec![
            ("Path", path.clone()),
            ("Space on disk", format::size(n.allocated)),
            ("Logical size", format::size(n.size)),
        ];
        if n.is_dir() {
            rows.push(("Files", format!("{} {}", n.files, if n.files == 1 { "file" } else { "files" })));
        }
        if n.flags & vitdirstat_core::tree::flags::UNREADABLE != 0 {
            rows.push(("Scan", "Could not open this folder".into()));
        }
        rows.push(("Category", match sub {
            Some(s) => format!("{} › {}", cat.name(), cat.subtype_name(s)),
            None => cat.name().to_string(),
        }));
        let rule = c.protection_rule.or(c.category_rule).map(|r| self.rules.rules()[r].id.clone());
        rows.push(("Rule", rule.unwrap_or_else(|| "none".into())));
        if let Some((lead, text)) = self.note(&path, &c) {
            rows.push(("Protection", format!("{lead} {text}").trim_end().to_string()));
        }

        let (x, inner) = ((SCREEN_W as i32 - DETAILS_W) / 2 + 1 + 24, DETAILS_W - 2 - 48);
        let value_x = x + DETAILS_LABEL_W + 16;
        let value_w = inner - DETAILS_LABEL_W - 16;
        let wrapped: Vec<Vec<String>> = rows
            .iter()
            .map(|(_, v)| {
                let spans = [Span { text: v.clone(), style: META }];
                text::wrap(&mut Shapes(self.font.as_mut()), &spans, value_w).into_iter().map(|l| l.into_iter().map(|s| s.text).collect()).collect()
            })
            .collect();
        let lines: i32 = wrapped.iter().map(|w| w.len().max(1) as i32).sum();
        let body = 16 + lines * 23 + (rows.len() as i32 - 1) * 8 + 16;
        let h = (2 + 60 + 1 + body + 1 + 47).min(496);
        let panel = Rect::new((SCREEN_W as i32 - DETAILS_W) / 2, (SCREEN_H as i32 - h) / 2, DETAILS_W, h);
        self.panel = Some(panel);
        self.fill(panel, palette::BORDER);
        self.fill(Rect::new(panel.x + 1, panel.y + 1, panel.w - 2, panel.h - 2), palette::BG);

        let name = self.truncate(&display_name(tree, id), HEADING.bold(), inner);
        let y = self.baseline(panel.y + 1 + 16, 28.0, HEADING.bold());
        self.text(x, y, &name, HEADING.bold(), palette::FG);
        self.fill(Rect::new(panel.x + 1, panel.y + 1 + 60, panel.w - 2, 1), palette::BORDER);

        let footer_top = panel.bottom() - 1 - 47;
        let mut top = panel.y + 1 + 61 + 16;
        for ((label, _), lines) in rows.iter().zip(&wrapped) {
            for (i, line) in lines.iter().enumerate() {
                if top + 23 > footer_top {
                    break;
                }
                let y = self.baseline(top, 22.5, META);
                if i == 0 {
                    self.text(x, y, label, META, palette::FG_MUTED);
                }
                self.text(value_x, y, line, META, palette::FG);
                top += 23;
            }
            top += 8;
        }

        self.fill(Rect::new(panel.x + 1, footer_top, panel.w - 2, 1), palette::BORDER);
        let y = self.baseline(footer_top + 1 + 12, 22.5, META);
        self.ring(x + 5, y - 6, 5);
        self.text(x + 11 + 6, y, "Close", META, palette::FG_MUTED);
        self.dirty = true;
    }

    /// The legend with focus: ↑ and ↓ pick a row, × solos it, ○ clears the
    /// highlight and hands focus back to the main area.
    fn press_sidebar(&mut self, button: Button) -> bool {
        match button {
            Button::Up => self.legend_row = self.legend_row.saturating_sub(1),
            Button::Down => self.legend_row = (self.legend_row + 1).min(Category::ALL.len() - 1),
            Button::Open => self.solo(Category::ALL[self.legend_row]),
            Button::Back => {
                if self.highlight.is_some() {
                    self.solo(self.highlight.unwrap());
                }
                self.focus = Focus::Main;
            }
            _ => return false,
        }
        self.draw_legend();
        true
    }

    /// Whether `class` is greyed out by the legend highlight.
    fn is_dimmed(&self, class: u8) -> bool {
        self.highlight.is_some_and(|keep| Classification::unpack(class).0 != keep)
    }

    /// D-pad and buttons in the Largest list. × opens a folder and ○ goes up
    /// a level, both staying in the list until △ changes the view.
    fn press_list(&mut self, button: Button, tree: &Tree) -> bool {
        let row = match button {
            Button::Up => self.row.saturating_sub(1),
            Button::Down => (self.row + 1).min(self.last_row()),
            Button::Left => self.row.saturating_sub(VISIBLE_ROWS),
            Button::Right => (self.row + VISIBLE_ROWS).min(self.last_row()),
            Button::Open => return self.open_row(tree),
            // ○ in Marked goes back to the map, as in the mockup.
            Button::Back if self.mode == Mode::Marked => {
                self.mode = Mode::Map;
                self.rows.clear();
                (self.row, self.scroll) = (0, 0);
                return true;
            }
            Button::Back => {
                self.rows.clear();
                (self.row, self.scroll) = (0, 0);
                return self.back(tree);
            }
            _ => return false,
        };
        if row != self.row {
            self.row = row;
            self.scroll_to_row();
            self.draw_list(tree);
            self.draw_details(tree);
        }
        false
    }

    /// The last selectable row: the Marked view has a Delete row after its
    /// items.
    fn last_row(&self) -> usize {
        match self.mode {
            Mode::Marked if !self.rows.is_empty() => self.rows.len(),
            _ => self.rows.len().saturating_sub(1),
        }
    }

    /// The marked paths that exist in `tree`, biggest first.
    fn marked_rows(&self, tree: &Tree) -> Vec<NodeId> {
        let mut rows: Vec<NodeId> = self.marks.iter().filter_map(|p| find_path(tree, p)).collect();
        rows.sort_by(|&a, &b| tree.node(b).measure(self.options.metric).cmp(&tree.node(a).measure(self.options.metric)));
        rows
    }

    #[cfg_attr(not(target_os = "vita"), allow(dead_code))]
    /// The depth-1 tiles that are marked, for the frontend's 2 px yellow
    /// border.
    pub fn marked_rects(&self, tree: &Tree) -> Vec<Rect> {
        if self.mode != Mode::Map || self.marks.is_empty() {
            return Vec::new();
        }
        self.layout
            .selectable()
            .filter_map(|i| match self.layout.tiles[i].kind {
                TileKind::Node(id) if self.marks.contains(&tree.path(id)) => Some(self.layout.tiles[i].rect),
                _ => None,
            })
            .collect()
    }

    /// □ on the selection, following the mockup's `toggleMark`: unmark a
    /// marked item; refuse locked and uninstall-only items and say why;
    /// refuse an item whose folder is marked; and drop the marks inside a
    /// folder when the folder is marked.
    fn toggle_mark(&mut self, tree: &Tree) -> bool {
        if self.mode == Mode::Map
            && matches!(self.selected.and_then(|i| self.layout.tiles.get(i)).map(|t| t.kind), Some(TileKind::SmallFiles { .. }))
        {
            self.say("Go into the folder to mark small files one by one.");
            return true;
        }
        let Some(id) = self.target() else { return false };
        if tree.node(id).kind == NodeKind::Unscanned || is_device(tree, id) || tree.parent(id).is_none() {
            return false;
        }
        let path = tree.path(id);
        if self.marks.remove(&path) {
            return true;
        }
        match self.access().change(&path, tree.node(id).is_dir()) {
            Err(vitdirstat_core::fileop::Denied::Locked(_)) => {
                self.show_details(id, tree);
                return false;
            }
            Err(d) => {
                self.say(&d.sentence());
                return true;
            }
            Ok(_) => {}
        }
        let inside = |outer: &str, inner: &str| {
            inner.len() > outer.len() && inner.starts_with(outer) && (outer.ends_with(':') || inner.as_bytes()[outer.len()] == b'/')
        };
        if self.marks.iter().any(|m| inside(m, &path)) {
            self.say("Its folder is already marked.");
            return true;
        }
        self.marks.retain(|m| !inside(&path, m));
        self.marks.insert(path);
        true
    }

    /// Shows a toast; the frontend clears it after a few seconds.
    fn say(&mut self, message: &str) {
        self.toast = Some(message.to_string());
        self.actions.push(Action::Toast);
    }

    /// × on a row: a folder opens on the map, a file opens its details.
    fn open_row(&mut self, tree: &Tree) -> bool {
        if self.mode == Mode::Marked && self.row == self.rows.len() {
            self.open_delete(tree);
            return false;
        }
        let Some(&id) = self.rows.get(self.row) else { return false };
        let n = tree.node(id);
        if n.kind == NodeKind::File {
            self.show_details(id, tree);
            return false;
        }
        if n.kind != NodeKind::Dir || n.first_child == vitdirstat_core::tree::NO_NODE {
            return false;
        }
        self.view = id;
        self.selected_node = None;
        self.mode = Mode::Largest;
        self.rows.clear();
        (self.row, self.scroll) = (0, 0);
        true
    }

    fn scroll_to_row(&mut self) {
        if self.row < self.scroll {
            self.scroll = self.row;
        } else if self.row >= self.scroll + VISIBLE_ROWS {
            self.scroll = self.row + 1 - VISIBLE_ROWS;
        }
        // The Delete row is taller, so it needs one row's room more.
        if self.mode == Mode::Marked && self.row == self.rows.len() {
            self.scroll = self.scroll.max(self.rows.len().saturating_sub(VISIBLE_ROWS - 1));
        }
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
        self.status = status;
        (self.text_ms, self.classify_ms) = (0.0, 0.0);
        self.pixels.fill(palette::BG);
        self.hit.fill(NO_TILE);
        // A full-screen file operation hides everything else; drawing the
        // map under it costs a press over 200 ms on the Vita.
        if self.ops_covers_screen() {
            self.panel = None;
            self.draw_ops(tree);
            self.dirty = true;
            return;
        }
        if self.mode == Mode::Map {
            let t = std::time::Instant::now();
            self.layout.rasterize(&mut self.pixels, &mut self.hit, SCREEN_W);
            self.timing("rasterize", t);
        }

        self.fill(Rect::new(0, HEADER_H - 1, SCREEN_W as i32, 1), palette::BORDER);
        self.fill(Rect::new(0, MAIN.bottom(), SCREEN_W as i32, 1), palette::BORDER);
        self.fill(Rect::new(SIDEBAR.x, SIDEBAR.y, 1, SIDEBAR.h), palette::BORDER);
        self.fill(Rect::new(SIDEBAR.x + 1, DETAILS.bottom() - 1, SIDEBAR.w - 1, 1), palette::BORDER);

        let t = std::time::Instant::now();
        self.draw_header(tree);
        match self.mode {
            Mode::Map => self.draw_title(tree),
            Mode::Largest | Mode::Marked => self.draw_list(tree),
        }
        self.timing("header and title", t);
        let t = std::time::Instant::now();
        self.draw_details(tree);
        self.timing("details", t);
        self.draw_legend();
        self.draw_footer(status);
        self.panel = None;
        self.draw_menu(tree);
        self.draw_details_panel(tree);
        connect::draw(self);
        settings::draw(self);
        tailnet::draw(self);
        self.ops.backdrop = self.ops_open().then(|| self.pixels.clone());
        self.draw_ops(tree);
        viewer::draw(self);
        self.draw_usb_panel();
        // Last, so a refusal raised while a modal is open shows over it.
        self.draw_toast();
        let (text_ms, classify_ms) = (self.text_ms, self.classify_ms);
        self.record("text drawing", text_ms);
        self.record("rule lookups", classify_ms);
        self.dirty = true;
    }

    /// The toast as the mockup's `Screen.svelte` draws it: a bordered card
    /// 24 px from the left and 52 px from the bottom.
    fn draw_toast(&mut self) {
        self.toast_card = None;
        let Some(message) = self.toast.clone() else { return };
        let (message, fitted) = self.fit(&message, META, 640 - 34);
        let w = self.width(&message, fitted) + 34;
        let h = 12 + 23 + 12 + 2;
        let card = Rect::new(MARGIN, SCREEN_H as i32 - 52 - h, w, h);
        self.fill(card, palette::BORDER);
        self.fill(Rect::new(card.x + 1, card.y + 1, w - 2, h - 2), palette::CARD);
        self.toast_card = Some(card);
        let y = self.baseline(card.y + 1 + 12, 22.5, META);
        self.text_on(card.x + 17, y, &message, fitted, palette::FG, palette::CARD);
    }

    fn text(&mut self, x: i32, y: i32, s: &str, style: Style, colour: u8) -> i32 {
        self.text_on(x, y, s, style, colour, palette::BG)
    }

    fn text_on(&mut self, x: i32, y: i32, s: &str, style: Style, colour: u8, ground: u8) -> i32 {
        let t = std::time::Instant::now();
        // The system's Latin face has no ○, △ or □: a line such as "Press □
        // to mark it" draws the button shapes between its runs of text.
        let mut end = x;
        let mut rest = s;
        while let Some(i) = rest.find(['○', '△', '□']) {
            end = font::draw(&mut self.pixels, SCREEN_W, self.font.as_mut(), font::Pen { x: end, y, colour, ground }, &rest[..i], style);
            let ch = rest[i..].chars().next().unwrap();
            end = self.button_shape(end, y, ch, colour, ground);
            rest = &rest[i + ch.len_utf8()..];
        }
        if !rest.is_empty() || end == x {
            end = font::draw(&mut self.pixels, SCREEN_W, self.font.as_mut(), font::Pen { x: end, y, colour, ground }, rest, style);
        }
        self.text_ms += t.elapsed().as_secs_f64() * 1000.0;
        end
    }

    /// ○, △ or □ the size of a capital, [`SHAPE_W`] wide with its space,
    /// standing on the baseline at `y`,
    /// with a space's room either side. Returns the x after it.
    fn button_shape(&mut self, x: i32, y: i32, ch: char, colour: u8, ground: u8) -> i32 {
        let x0 = x + 1;
        match ch {
            '○' => self.ring_on(x0 + 5, y - 6, 5, colour, ground),
            '△' => self.triangle_on(x0, y, 11, colour, ground),
            _ => {
                for r in [Rect::new(x0, y - 10, 10, 1), Rect::new(x0, y - 1, 10, 1), Rect::new(x0, y - 10, 1, 10), Rect::new(x0 + 9, y - 10, 1, 10)] {
                    self.fill(r, colour);
                }
            }
        }
        x + SHAPE_W
    }

    fn classify(&mut self, path: &str, is_dir: bool) -> Classification {
        let t = std::time::Instant::now();
        let c = self.rules.classify(&Subject::new(path, is_dir));
        self.classify_ms += t.elapsed().as_secs_f64() * 1000.0;
        c
    }

    fn width(&mut self, s: &str, style: Style) -> i32 {
        text::width(&mut Shapes(self.font.as_mut()), s, style)
    }

    fn truncate(&mut self, s: &str, style: Style, max: i32) -> String {
        text::truncate(&mut Shapes(self.font.as_mut()), s, style, max)
    }

    /// Metadata text and the style to draw it in: smaller when it doesn't
    /// fit, then cut with an ellipsis.
    fn fit(&mut self, s: &str, style: Style, max: i32) -> (String, Style) {
        text::fit(&mut Shapes(self.font.as_mut()), s, style, max)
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

        let ty = self.baseline((HEADER_H - 1 - 22) / 2, 22.5, META);
        let mut x = SIDEBAR.x + 1 + 8;
        self.tab_rects.clear();
        for i in 0..self.tabs.len() {
            let label = self.tabs[i].clone();
            let open = i == self.tab;
            let style = if open { META.bold() } else { META };
            let w = (self.width(&label, style) + 16).max(44);
            let tab = Rect::new(x, 0, w, HEADER_H - 1);
            let tx = tab.x + (w - self.width(&label, style)) / 2;
            self.text(tx, ty, &label, style, if open { palette::FG } else { palette::FG_MUTED });
            if open {
                self.fill(Rect::new(tab.x, tab.bottom() - 2, w, 2), palette::FG);
            }
            self.tab_rects.push(tab);
            x += w;
        }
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
            self.dirty = true;
            return;
        };
        let name = self.truncate(&d.name, HEADING.bold(), w);
        let y = self.baseline(top, 27.5, HEADING.bold());
        self.text(x, y, &name, HEADING.bold(), palette::FG);
        top += 28 + 4;
        let y = self.baseline(top, 24.75, BODY);
        let (size, fitted) = self.fit(&d.size, BODY, w);
        self.text(x, y, &size, fitted, palette::FG);
        top += 25 + 4;
        if !d.category.is_empty() {
            let y = self.baseline(top, 22.5, META);
            let (category, fitted) = self.fit(&d.category, META, w);
            self.text(x, y, &category, fitted, palette::FG_MUTED);
        }
        self.dirty = true;
    }

    fn details(&mut self, tree: &Tree) -> Option<Details> {
        let kind = match self.mode {
            Mode::Map => self.layout.tiles.get(self.selected?)?.kind,
            Mode::Largest | Mode::Marked => TileKind::Node(*self.rows.get(self.row)?),
        };
        let whole = tree.node(self.view).measure(self.options.metric);
        let share = |bytes: u64| format!("{} ({})", format::size(bytes), format::percent(bytes, whole));
        Some(match kind {
            TileKind::SmallFiles { count, bytes, .. } => Details {
                name: format!("{count} small {}", if count == 1 { "file" } else { "files" }),
                size: share(bytes),
                category: String::new(),
            },
            TileKind::Node(id) if tree.node(id).kind == NodeKind::Unscanned => Details {
                name: "Not scanned yet".into(),
                size: share(tree.node(id).size),
                category: String::new(),
            },
            TileKind::Node(id) => {
                let n = tree.node(id);
                let path = tree.path(id);
                let c = self.classify(&path, n.is_dir());
                let (cat, sub) = Classification::unpack(n.class);
                // A device's own folder has no category of its own.
                let category = match sub {
                    _ if is_device(tree, id) => "Storage device".to_string(),
                    // A folder no rule claims, such as ux0:app, holds a mix;
                    // name what most of it is, as the mockup does.
                    _ if n.is_dir() && c.category_rule.is_none() => {
                        let (most, _) = Classification::unpack(self.classes.class(id));
                        format!("Mixed, mostly {}", most.name())
                    }
                    Some(s) => format!("{} › {}", cat.name(), cat.subtype_name(s)),
                    None => cat.name().to_string(),
                };
                let name = display_name(tree, id);
                Details { name, size: share(n.measure(self.options.metric)), category }
            }
        })
    }

    /// The protection note, one sentence with a bold lead, as the mockup's
    /// `protectionNote` writes it.
    fn note(&self, path: &str, c: &Classification) -> Option<(&'static str, String)> {
        let explain = c.protection_rule.and_then(|r| self.rules.rules()[r].explain.as_deref());
        let ur0 = vitdirstat_core::fileop::device(path).eq_ignore_ascii_case(vitdirstat_core::fileop::READ_ONLY_DEVICE);
        rules::note(c.protection, explain, self.expert() && !ur0).map(|n| (n.lead, n.text))
    }

    /// The Largest or Marked list in the main area: a bar naming it, then
    /// one 48 px row per item with its swatch, name, detail line and size.
    /// Marked ends with a row to delete them all.
    fn draw_list(&mut self, tree: &Tree) {
        self.fill(Rect::new(MAIN.x, MAIN.y, MAIN.w, MAIN.h), palette::BG);
        self.fill(Rect::new(MAIN.x, LIST_TOP - 1, MAIN.w, 1), palette::BORDER);
        let y = self.baseline(MAIN.y + (LIST_BAR_H - 1 - 22) / 2, 22.5, META);
        let marked = self.mode == Mode::Marked;
        let total = self.rows.iter().fold(0u64, |a, &id| a.saturating_add(tree.node(id).measure(self.options.metric)));
        let count = format!("{} {}", self.rows.len(), if self.rows.len() == 1 { "item" } else { "items" });
        let (title, caption) = if marked {
            ("Marked in Folders".to_string(), format!("{count}, {}", format::size(total)))
        } else {
            (format!("Largest in {}", display_name(tree, self.view)), String::new())
        };
        let sort = self.sort();
        let mut caption_x = MAIN.w - MARGIN - self.width(&caption, META);
        self.text(caption_x, y, &caption, META, palette::FG_MUTED);
        if !caption.is_empty() {
            caption_x -= 16;
        }
        caption_x -= self.width(sort.caption(), META);
        self.text(caption_x, y, sort.caption(), META, palette::FG_MUTED);
        self.sort_rect = Some(Rect::new(caption_x - 8, MAIN.y, self.width(sort.caption(), META) + 16, LIST_BAR_H - 1));
        let title = self.truncate(&title, META.bold(), caption_x - 16 - MARGIN);
        self.text(MARGIN, y, &title, META.bold(), palette::FG);
        if self.rows.is_empty() {
            self.dirty = true;
            return;
        }
        let end = (self.scroll + VISIBLE_ROWS).min(self.rows.len());
        for i in self.scroll..end {
            let id = self.rows[i];
            let top = LIST_TOP + (i - self.scroll) as i32 * ROW_H;
            let ground = if i == self.row { palette::HOVER } else { palette::BG };
            self.fill(Rect::new(MAIN.x, top, MAIN.w, ROW_H), ground);
            let n = tree.node(id);
            let class = self.classes.class(id);
            self.fill(Rect::new(MARGIN, top + (ROW_H - 12) / 2, 12, 12), palette::index_for(class));

            let ink = if self.is_dimmed(class) { palette::FG_MUTED } else { palette::FG };
            let size = format::size(n.measure(self.options.metric));
            let size_x = MAIN.w - MARGIN - self.width(&size, META);
            let size_y = self.baseline(top, ROW_H as f32, META);
            self.text_on(size_x, size_y, &size, META, ink, ground);

            let x = MARGIN + 12 + 12;
            let max = MAIN.w - MARGIN - 88 - 12 - x;
            let name = format!("{}{}", tree.name(id), if n.is_dir() { "/" } else { "" });
            let name = self.truncate(&name, META, max);
            let name_y = self.baseline(top + 3, 22.5, META);
            self.text_on(x, name_y, &name, META, ink, ground);
            // Largest shows the parent folder, Marked the full path, both
            // after the date while the list is sorted by it.
            let mut detail = if marked {
                tree.path(id)
            } else {
                tree.parent(id).map(|p| tree.path(p)).unwrap_or_default()
            };
            if sort.key == sort::Key::Date && n.mtime > 0 {
                let local = (n.mtime as u64).saturating_add_signed(self.status.utc_offset);
                detail = format!("{}, {detail}", format::full_date(local));
            }
            let (detail, fitted) = self.fit(&detail, SMALL, max);
            let detail_y = self.baseline(top + 3 + 22, 19.5, SMALL);
            self.text_on(x, detail_y, &detail, fitted, palette::FG_MUTED, ground);
        }
        let delete_top = LIST_TOP + (self.rows.len() as i32 - self.scroll as i32) * ROW_H;
        if marked && self.scroll <= self.rows.len() && delete_top + DELETE_ROW_H <= MAIN.bottom() {
            let ground = if self.row == self.rows.len() { palette::HOVER } else { palette::BG };
            self.fill(Rect::new(MAIN.x, delete_top, MAIN.w, DELETE_ROW_H), ground);
            let y = self.baseline(delete_top, DELETE_ROW_H as f32, BODY.bold());
            self.text_on(MARGIN, y, &format!("Delete {count}…"), BODY.bold(), palette::FG, ground);
            let size = format::size(total);
            let size_x = MAIN.w - MARGIN - self.width(&size, BODY.bold());
            self.text_on(size_x, y, &size, BODY.bold(), palette::FG, ground);
        }
        self.dirty = true;
    }

    /// One 36 px row per category: swatch, name and size on the device.
    fn draw_legend(&mut self) {
        let mut top = DETAILS.bottom() + 4;
        let size_right = SCREEN_W as i32 - 16;
        self.fill(Rect::new(SIDEBAR.x + 1, top - 4, SIDEBAR.w - 1, MAIN.bottom() - top + 4), palette::BG);
        for (row, cat) in Category::ALL.into_iter().enumerate() {
            let ground = if self.focus == Focus::Sidebar && row == self.legend_row { palette::HOVER } else { palette::BG };
            self.fill(Rect::new(SIDEBAR.x + 1, top, SIDEBAR.w - 1, 36), ground);
            let colour = palette::index_for((cat as u8) << 4);
            self.fill(Rect::new(SIDEBAR.x + 1 + 32, top + 12, 12, 12), colour);
            let y = self.baseline(top + 7, 22.5, META);
            let size = format::size(self.totals[cat as usize]);
            let size_w = self.width(&size, META);
            self.text_on(size_right - size_w, y, &size, META, palette::FG_MUTED, ground);
            let name_x = SIDEBAR.x + 1 + 32 + 12 + 10;
            // The soloed row reads bold; the others mute while one is soloed.
            let style = if self.highlight == Some(cat) { META.bold() } else { META };
            let name_colour = if self.is_dimmed((cat as u8) << 4) { palette::FG_MUTED } else { palette::FG };
            let name = self.truncate(cat.name(), style, size_right - size_w - 8 - name_x);
            self.text_on(name_x, y, &name, style, name_colour, ground);
            top += 36;
        }
        self.dirty = true;
    }

    /// Button hints on the left; the scan state and free space on the right.
    fn draw_footer(&mut self, status: Status) {
        let y = self.baseline(MAIN.bottom() + 1 + (FOOTER_H - 1 - 22) / 2, 22.5, META);
        let mut x = MARGIN;
        let hints: &[(&str, &str)] = match (self.focus, self.mode) {
            (Focus::Sidebar, _) => &[("×", "Solo"), ("○", "Back"), ("SELECT", "Map"), ("START", "Menu")],
            (_, Mode::Marked) => &[("×", "Open"), ("○", "Map"), ("△", "View"), ("□", "Unmark"), ("L", "Sort"), ("R", "Reverse"), ("START", "Menu")],
            (_, Mode::Largest) => &[("×", "Open"), ("○", "Up"), ("△", "View"), ("□", "Mark"), ("L", "Sort"), ("R", "Reverse"), ("START", "Menu")],
            _ => &[("×", "Open"), ("○", "Up"), ("△", "View"), ("□", "Mark"), ("START", "Menu")],
        };
        for &(glyph, label) in hints {
            // The system's Latin face has no ○, △ or □; draw them the size of
            // a capital.
            x = match glyph {
                "○" => {
                    self.ring(x + 5, y - 6, 5);
                    x + 11
                }
                "△" => {
                    self.triangle(x, y, 11);
                    x + 12
                }
                "□" => {
                    self.fill(Rect::new(x, y - 10, 10, 1), palette::FG);
                    self.fill(Rect::new(x, y - 1, 10, 1), palette::FG);
                    self.fill(Rect::new(x, y - 10, 1, 10), palette::FG);
                    self.fill(Rect::new(x + 9, y - 10, 1, 10), palette::FG);
                    x + 11
                }
                _ => self.text(x, y, glyph, META.bold(), palette::FG),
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
        let mut left = free_x - 16;
        // In a list the hints can need the scan date's room while FTP runs.
        let room = left - connect::footer_item_width(self) - x;
        if !state.is_empty() && self.width(&state, META) + 16 <= room {
            left -= self.width(&state, META);
            self.text(left, y, &state, META, palette::FG_MUTED);
            left -= 16;
        }
        let left = connect::draw_footer_item(self, y, left);
        self.draw_usb_footer(left, y);
    }

    /// A 1 px circle outline of radius `r` around (`cx`, `cy`).
    fn ring(&mut self, cx: i32, cy: i32, r: i32) {
        self.ring_on(cx, cy, r, palette::FG, palette::BG);
    }

    /// One pixel, left out when it falls off the screen: a ○ in a line of
    /// text can sit at any edge.
    fn plot(&mut self, x: i32, y: i32, index: u8) {
        if (0..SCREEN_W as i32).contains(&x) && (0..SCREEN_H as i32).contains(&y) {
            self.pixels[y as usize * SCREEN_W + x as usize] = index;
        }
    }

    fn ring_on(&mut self, cx: i32, cy: i32, r: i32, colour: u8, ground: u8) {
        for dy in -r..=r {
            for dx in -r..=r {
                let d = ((dx * dx + dy * dy) as f32).sqrt();
                let a = (1.0 - (d - r as f32 + 0.5).abs()).clamp(0.0, 1.0);
                if a > 0.0 {
                    self.plot(cx + dx, cy + dy, palette::text(colour, (a * 255.0) as u8, ground));
                }
            }
        }
    }

    /// A 1 px outline of an upward triangle `size` px wide, standing on
    /// the baseline at `y`.
    fn triangle(&mut self, x: i32, y: i32, size: i32) {
        self.triangle_on(x, y, size, palette::FG, palette::BG);
    }

    fn triangle_on(&mut self, x: i32, y: i32, size: i32, colour: u8, ground: u8) {
        let s = size as f32;
        let (l, r, top, bottom) = (x as f32 + 0.5, x as f32 + s - 0.5, y as f32 - s + 1.5, y as f32 - 0.5);
        let apex = ((l + r) / 2.0, top);
        let edges = [(apex, (r, bottom)), ((r, bottom), (l, bottom)), ((l, bottom), apex)];
        for py in y - size..=y {
            for px in x - 1..=x + size {
                let p = (px as f32 + 0.5, py as f32 + 0.5);
                let d = edges.iter().map(|&(a, b)| font::distance(p, a, b)).fold(f32::MAX, f32::min);
                let a = (1.0 - d).clamp(0.0, 1.0);
                if a > 0.0 {
                    self.plot(px, py, palette::text(colour, (a * 255.0) as u8, ground));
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
    /// Dimmed areas show through a palette faded toward the background:
    /// everything outside the open Start menu by 70%, the mockup's
    /// `bg-bg/70` backdrop, or the main area by 30% while the sidebar has
    /// focus, its `bg-bg/30`.
    pub fn expand(&self, out: &mut [u8], pitch: usize) {
        let pal = self.palette.map(|c| (0xff00_0000 | c).to_le_bytes());
        let full = Rect::new(0, 0, SCREEN_W as i32, SCREEN_H as i32);
        let (keep, dimmed, amount) = match self.panel {
            Some(panel) => (panel, full, 0.7),
            None if self.focus == Focus::Sidebar => (Rect::default(), MAIN, 0.3),
            None => (full, Rect::default(), 0.0),
        };
        if amount == 0.0 {
            for (y, row) in self.pixels.chunks_exact(SCREEN_W).enumerate() {
                let line = &mut out[y * pitch..y * pitch + SCREEN_W * 4];
                for (px, &p) in line.chunks_exact_mut(4).zip(row) {
                    px.copy_from_slice(&pal[p as usize]);
                }
            }
            return;
        }
        let bg = self.palette[palette::BG as usize];
        let dim = self.palette.map(|c| (0xff00_0000 | palette::blend(c, bg, amount)).to_le_bytes());
        for (y, row) in self.pixels.chunks_exact(SCREEN_W).enumerate() {
            let yi = y as i32;
            let line = &mut out[y * pitch..y * pitch + SCREEN_W * 4];
            if yi < dimmed.y || yi >= dimmed.bottom() {
                for (px, &p) in line.chunks_exact_mut(4).zip(row) {
                    px.copy_from_slice(&pal[p as usize]);
                }
                continue;
            }
            let in_keep_y = yi >= keep.y && yi < keep.bottom();
            let toast_y = self.toast_card.filter(|t| yi >= t.y && yi < t.bottom());
            for (x, (px, &p)) in line.chunks_exact_mut(4).zip(row).enumerate() {
                let xi = x as i32;
                let bright = (in_keep_y && xi >= keep.x && xi < keep.right())
                    || toast_y.is_some_and(|t| xi >= t.x && xi < t.right());
                let colours = if xi >= dimmed.x && xi < dimmed.right() && !bright { &dim } else { &pal };
                px.copy_from_slice(&colours[p as usize]);
            }
        }
    }
}

/// The legend row under a touch: 36 px rows below the details panel.
fn legend_row_at(x: i32, y: i32) -> Option<Category> {
    let top = DETAILS.bottom() + 4;
    if x <= SIDEBAR.x || y < top {
        return None;
    }
    Category::ALL.get(((y - top) / 36) as usize).copied()
}

/// The node at `path`, such as `ux0:app/PCSE00001`, in `tree`, which is
/// one device's or the combined tree for All.
fn find_path(tree: &Tree, path: &str) -> Option<NodeId> {
    let (device, rest) = path.split_once(':')?;
    let device = format!("{device}:");
    let mut at = tree.root();
    if tree.name(at) != device {
        at = tree.children(at).find(|&c| tree.name(c) == device)?;
    }
    for part in rest.split('/').filter(|p| !p.is_empty()) {
        at = tree.children(at).find(|&c| tree.name(c) == part)?;
    }
    Some(at)
}

/// The biggest files and folders below `view`, without `view` itself or
/// the unscanned block, at most [`LARGEST_ROWS`] of them, biggest first.
/// A folder is never smaller than anything inside it, so once the list is
/// full, a folder no bigger than its smallest entry is skipped with
/// everything below it.
fn largest(tree: &Tree, view: NodeId, metric: Metric) -> Vec<NodeId> {
    use std::cmp::Reverse;
    use std::collections::BinaryHeap;
    // The smallest kept entry is on top; ties keep the lower id.
    let mut kept: BinaryHeap<(Reverse<u64>, NodeId)> = BinaryHeap::with_capacity(LARGEST_ROWS + 1);
    let mut stack: Vec<NodeId> = tree.children(view).collect();
    while let Some(id) = stack.pop() {
        let n = tree.node(id);
        let size = n.measure(metric);
        if n.kind == NodeKind::Unscanned || size == 0 {
            continue;
        }
        if kept.len() == LARGEST_ROWS && kept.peek().is_some_and(|&(Reverse(min), _)| size <= min) {
            continue;
        }
        kept.push((Reverse(size), id));
        if kept.len() > LARGEST_ROWS {
            kept.pop();
        }
        stack.extend(tree.children(id));
    }
    let mut rows: Vec<(u64, NodeId)> = kept.into_iter().map(|(Reverse(s), id)| (s, id)).collect();
    rows.sort_unstable_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    rows.into_iter().map(|(_, id)| id).collect()
}

/// How many trees' colour classes and views' layouts are kept.
const CACHED: usize = 4;

/// Puts `value` last in `cache`, dropping the oldest past [`CACHED`].
fn remember<K: PartialEq, V>(cache: &mut Vec<(K, V)>, key: K, value: V) {
    cache.retain(|(k, _)| *k != key);
    cache.push((key, value));
    if cache.len() > CACHED {
        cache.remove(0);
    }
}

/// Changes whenever the tree does: its size, its totals or which device
/// it is. A scan adds nodes, a rescan or a device switch swaps the tree.
fn tree_key(tree: &Tree) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let root = tree.node(tree.root());
    (tree.len(), root.size, root.allocated, root.files, tree.name(tree.root())).hash(&mut h);
    h.finish()
}

/// How wide `App::button_shape` draws ○, △ or □, with a pixel either side.
const SHAPE_W: i32 = 13;

/// The font as the screen measures it: ○, △ and □ take the width the app
/// draws them at, not the advance of the font's missing-glyph box, so
/// width, truncate and wrap agree with what `text_on` draws.
struct Shapes<'a>(&'a mut dyn Font);

impl text::Measure for Shapes<'_> {
    fn advance(&mut self, c: char, style: Style) -> i32 {
        if matches!(c, '○' | '△' | '□') { SHAPE_W << 6 } else { self.0.advance(c, style) }
    }
    fn ascent(&mut self, style: Style) -> i32 {
        self.0.ascent(style)
    }
    fn descent(&mut self, style: Style) -> i32 {
        self.0.descent(style)
    }
}
