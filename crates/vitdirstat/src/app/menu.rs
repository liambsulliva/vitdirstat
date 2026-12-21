//! The Start menu, as the mockup's `StartMenu.svelte` draws it: a 760 px
//! panel with two columns. The left one acts on the selection or on the
//! marked items; the right one holds the device switcher and the global
//! actions. ↑ and ↓ run through both columns, ← and → jump between them
//! or pick a device on the Device row or a key on the Sort row.

use vitdirstat_core::fileop::{Denied, Op, is_inside};
use vitdirstat_core::text::{BODY, META, SMALL};
use vitdirstat_core::tree::NodeKind;
use vitdirstat_core::{Rect, Tree, format, palette};

use super::sort::Key;
use super::{Action, App, Mode, is_device};

const MENU_W: i32 = 760;
const RIGHT_W: i32 = 320;
const HEADER_H: i32 = 48;
pub(super) const ROW_H: i32 = 40;
/// A row with a note under its label.
const NOTE_ROW_H: i32 = 60;
const MAX_H: i32 = 496;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MenuItem {
    Details,
    Mark,
    Copy,
    Move,
    Rename,
    NewFolder,
    Delete,
    Device,
    /// The list's order, while Largest or Marked is open (app/sort.rs).
    Sort,
    Rescan,
    Export,
    /// Start or stop the FTP server, over Wi-Fi or over Tailnet
    /// (app/connect.rs).
    Ftp,
    /// Start or stop USB mode (app/usb_ui.rs).
    Usb,
    Tailnet,
    Settings,
    /// Viewer, archive and install rows (app/files.rs).
    Files(super::files::Item),
}

pub(super) struct Row {
    pub item: MenuItem,
    pub label: String,
    pub disabled: bool,
    pub note: Option<String>,
}

impl Row {
    fn new(item: MenuItem, label: impl Into<String>) -> Row {
        Row { item, label: label.into(), disabled: false, note: None }
    }

    fn blocked(mut self, why: Option<String>) -> Row {
        self.disabled = why.is_some();
        self.note = why;
        self
    }

    fn height(&self) -> i32 {
        if self.note.is_some() { NOTE_ROW_H } else { ROW_H }
    }
}

/// The open Start menu: its highlighted row and the device the Device row
/// points at.
#[derive(Clone, Copy, Debug)]
pub(super) struct Menu {
    pub index: usize,
    pub device: usize,
}

/// Where the open menu drew its rows and device choices, for touch.
#[derive(Default)]
pub(super) struct MenuHits {
    rows: Vec<(Rect, usize)>,
    devices: Vec<(Rect, usize)>,
    sorts: Vec<(Rect, Key)>,
}

impl App {
    /// The menu's two columns for the current selection and marks.
    pub(super) fn menu_rows(&self, tree: &Tree) -> (Vec<Row>, Vec<Row>) {
        let mut context = Vec::new();
        let targets = self.op_targets(tree);
        let many = |verb: &str, tail: &str| {
            if targets.len() > 1 { format!("{verb} {} items{tail}", targets.len()) } else { format!("{verb}{tail}") }
        };
        let expert_note = "Locked without Expert mode.".to_string();
        let new_folder = self.open_folder(tree).map(|folder| {
            let why = self.access().create_in(&folder).err().map(|d| d.sentence());
            Row::new(MenuItem::NewFolder, "New folder…").blocked(why)
        });
        let target = self.target().filter(|&id| tree.node(id).kind != NodeKind::Unscanned);
        if let Some(id) = target {
            let path = tree.path(id);
            let is_dir = tree.node(id).is_dir();
            let is_real = !is_device(tree, id) && tree.parent(id).is_some();
            let change = self.access().change(&path, is_dir);
            let unlocked = self.expert() && self.access_without_expert().change(&path, is_dir).is_err();
            let note = |r: &Result<_, Denied>| match r {
                Err(d) => Some(d.sentence()),
                Ok(_) if unlocked => Some(expert_note.clone()),
                Ok(_) => None,
            };
            context.push(Row::new(MenuItem::Details, "Details"));
            context.extend(self.file_rows(tree, id));
            let marked = self.marks.contains(&path);
            context.push(Row {
                item: MenuItem::Mark,
                label: if marked { "Unmark".into() } else { "Mark for deletion".into() },
                disabled: !marked && (change.is_err() || !is_real),
                note: None,
            });
            if is_real {
                let read = self.access().read(&path).err().map(|d| d.sentence());
                context.push(Row::new(MenuItem::Copy, many("Copy", " to…")).blocked(read));
                let mut row = Row::new(MenuItem::Move, many("Move", " to…"));
                (row.disabled, row.note) = (change.is_err(), note(&change));
                context.push(row);
                let mut row = Row::new(MenuItem::Rename, "Rename…");
                (row.disabled, row.note) = (change.is_err(), note(&change));
                context.push(row);
            }
            context.extend(new_folder);
            if is_real {
                let mut row = Row::new(MenuItem::Delete, many("Delete", "…"));
                (row.disabled, row.note) = (change.is_err(), note(&change));
                context.push(row);
            }
        } else {
            let n = self.marks.len();
            let noun = format!("{n} marked {}", if n == 1 { "item" } else { "items" });
            if n > 0 {
                context.push(Row::new(MenuItem::Copy, format!("Copy {noun} to…")));
                context.push(Row::new(MenuItem::Move, format!("Move {noun} to…")));
            }
            context.extend(new_folder);
            if n > 0 {
                context.push(Row::new(MenuItem::Delete, format!("Delete {noun}…")));
            }
        }
        let scanning = self.status.progress.is_some();
        let mut rescan = Row::new(MenuItem::Rescan, "Rescan");
        rescan.disabled = scanning;
        let mut export = Row::new(MenuItem::Export, "Export report");
        export.disabled = scanning;
        for row in [&mut rescan, &mut export] {
            if let Some(why) = self.usb_blocks(row.item) {
                (row.disabled, row.note) = (true, Some(why));
            }
        }
        let mut global = vec![Row::new(MenuItem::Device, "Device")];
        if self.mode != Mode::Map {
            let mut sort = Row::new(MenuItem::Sort, "Sort");
            sort.note = Some(format!("{}, × reverses", self.sort().order()));
            global.push(sort);
        }
        global.extend([rescan, export]);
        global.extend(super::connect::menu_items().into_iter().map(|item| Row::new(item, "").blocked(super::connect::blocked(self, item))));
        if self.has_usb_item() {
            // In the Connect group, after FTP and Tailnet and before Settings.
            let mut usb = Row::new(MenuItem::Usb, "Start USB mode");
            usb.disabled = !self.usb.enabled;
            usb.note = self.usb_note().map(String::from);
            global.insert(global.len() - 1, usb);
        }
        (context, global)
    }

    /// The menu's items in order, for the trace line.
    pub(super) fn menu_items(&self, tree: &Tree) -> Vec<MenuItem> {
        let (context, global) = self.menu_rows(tree);
        context.iter().chain(&global).map(|r| r.item).collect()
    }

    /// The folder the map or list has open, when it can take a new folder.
    pub(super) fn open_folder(&self, tree: &Tree) -> Option<String> {
        let view = self.view;
        (tree.node(view).is_dir() && !tree.name(view).is_empty()).then(|| tree.path(view))
    }

    pub(super) fn open_menu(&mut self, tree: &Tree) {
        self.menu = Some(Menu { index: 0, device: self.tab });
        self.draw_menu(tree);
    }

    /// ↑ and ↓ move, ← and → change the device on its row and otherwise
    /// jump between the columns, × runs the row, ○ or START closes.
    pub(super) fn press_menu(&mut self, button: super::Button, tree: &Tree) -> bool {
        use super::Button;
        let Some(mut menu) = self.menu else { return false };
        let (context, global) = self.menu_rows(tree);
        let n = context.len() + global.len();
        menu.index = menu.index.min(n - 1);
        let devices = self.tabs.len().max(1);
        let item = |i: usize| if i < context.len() { context[i].item } else { global[i - context.len()].item };
        match button {
            Button::Up => menu.index = (menu.index + n - 1) % n,
            Button::Down => menu.index = (menu.index + 1) % n,
            Button::Left | Button::Right if item(menu.index) == MenuItem::Device => {
                let step = if button == Button::Left { devices - 1 } else { 1 };
                menu.device = (menu.device + step) % devices;
            }
            Button::Left | Button::Right if item(menu.index) == MenuItem::Sort => {
                let sort = self.sort();
                let step = if button == Button::Left { Key::ALL.len() - 1 } else { 1 };
                let at = Key::ALL.iter().position(|&k| k == sort.key).unwrap_or(0);
                let key = Key::ALL[(at + step) % Key::ALL.len()];
                self.set_sort(super::sort::Sort { key, is_reversed: false });
            }
            Button::Left | Button::Right => {
                if menu.index < context.len() {
                    menu.index = context.len() + menu.index.min(global.len() - 1);
                } else if !context.is_empty() {
                    menu.index = (menu.index - context.len()).min(context.len() - 1);
                }
            }
            Button::Back | Button::Start => {
                self.close_overlay();
                return true;
            }
            Button::Open => {
                self.menu = Some(menu);
                return self.run_menu(menu.index, tree);
            }
            _ => return false,
        }
        self.menu = Some(menu);
        self.draw_menu(tree);
        false
    }

    /// A tap inside the open menu: a row runs it, a device picks it, and a
    /// sort key picks it or, when it's already picked, reverses it.
    pub(super) fn tap_menu(&mut self, x: i32, y: i32, tree: &Tree) -> bool {
        let Some(mut menu) = self.menu else { return false };
        if let Some(&(_, key)) = self.menu_hits.sorts.iter().find(|(r, _)| r.contains(x, y)) {
            let sort = self.sort();
            self.set_sort(if sort.key == key { sort.reversed() } else { super::sort::Sort { key, is_reversed: false } });
            if let Some(&(_, i)) = self.menu_hits.rows.iter().find(|(r, _)| r.contains(x, y)) {
                menu.index = i;
                self.menu = Some(menu);
            }
            self.draw_menu(tree);
            return true;
        }
        if let Some(&(_, d)) = self.menu_hits.devices.iter().find(|(r, _)| r.contains(x, y)) {
            menu.device = d;
            self.menu = Some(menu);
            return self.run_menu(menu.index, tree);
        }
        let Some(&(_, i)) = self.menu_hits.rows.iter().find(|(r, _)| r.contains(x, y)) else { return false };
        menu.index = i;
        self.menu = Some(menu);
        self.run_menu(i, tree)
    }

    fn run_menu(&mut self, index: usize, tree: &Tree) -> bool {
        let Some(menu) = self.menu else { return false };
        let (context, global) = self.menu_rows(tree);
        let row = if index < context.len() { &context[index] } else { &global[index - context.len()] };
        if row.disabled {
            if let Some(note) = row.note.clone() {
                self.say(&note);
            }
            self.draw_menu(tree);
            return false;
        }
        let item = row.item;
        // × on the Sort row reverses the order and leaves the menu open.
        if item == MenuItem::Sort {
            let sort = self.sort();
            self.set_sort(sort.reversed());
            self.draw_menu(tree);
            return true;
        }
        self.close_overlay();
        match item {
            MenuItem::Details => {
                if let Some(id) = self.target() {
                    self.show_details(id, tree);
                }
            }
            MenuItem::Mark => {
                self.toggle_mark(tree);
            }
            MenuItem::Copy => self.open_dest(Op::Copy, tree),
            MenuItem::Move => self.open_dest(Op::Move, tree),
            MenuItem::Rename => {
                if let Some(id) = self.target() {
                    self.open_rename(&tree.path(id), tree);
                }
            }
            MenuItem::NewFolder => {
                if let Some(folder) = self.open_folder(tree) {
                    self.open_new_folder(&folder);
                }
            }
            MenuItem::Delete => self.open_delete(tree),
            MenuItem::Files(item) => self.run_file_item(item, tree),
            item @ (MenuItem::Ftp | MenuItem::Tailnet | MenuItem::Settings) => super::connect::run(self, item),
            MenuItem::Usb => self.toggle_usb(),
            MenuItem::Device => self.actions.push(Action::Device(menu.device)),
            MenuItem::Sort => {}
            MenuItem::Rescan => self.actions.push(Action::Rescan),
            MenuItem::Export => self.actions.push(Action::Export),
        }
        true
    }

    pub(super) fn draw_menu(&mut self, tree: &Tree) {
        let Some(menu) = self.menu else { return };
        let (context, global) = self.menu_rows(tree);
        let left_h: i32 = context.iter().map(Row::height).sum::<i32>().max(ROW_H);
        let global_items: Vec<MenuItem> = global.iter().map(|r| r.item).collect();
        let right_h: i32 = global.iter().map(Row::height).sum::<i32>() + super::connect::menu_gap_height(&global_items);
        let h = (2 + HEADER_H + left_h.max(right_h)).min(MAX_H);
        let panel = Rect::new((super::SCREEN_W as i32 - MENU_W) / 2, (super::SCREEN_H as i32 - h) / 2, MENU_W, h);
        self.panel = Some(panel);
        self.menu_hits = MenuHits::default();
        self.fill(panel, palette::BORDER);
        self.fill(Rect::new(panel.x + 1, panel.y + 1, panel.w - 2, panel.h - 2), palette::BG);
        let split = panel.right() - 1 - RIGHT_W;
        self.fill(Rect::new(split, panel.y + 1, 1, panel.h - 2), palette::BORDER);
        let header_bottom = panel.y + 1 + HEADER_H - 1;
        self.fill(Rect::new(panel.x + 1, header_bottom, panel.w - 2, 1), palette::BORDER);

        // Left header: the selection's name, size and category, or what the
        // left column acts on.
        let (name, detail) = match self.details(tree) {
            Some(d) if self.target().is_some() => (d.name.clone(), vec![d.size.split(" (").next().unwrap_or("").to_string(), d.category.clone()]),
            _ if !self.marks.is_empty() => ("Marked items".to_string(), Vec::new()),
            _ => ("Menu".to_string(), Vec::new()),
        };
        let (x, w) = (panel.x + 1 + 20, split - panel.x - 1 - 40);
        let y = self.baseline(panel.y + 1 + 12, 22.5, META.bold());
        let name = self.truncate(&name, META.bold(), w);
        let mut end = self.text(x, y, &name, META.bold(), palette::FG);
        for part in detail.iter().filter(|p| !p.is_empty()) {
            let room = x + w - end - 12;
            if room <= 0 {
                break;
            }
            let (part, fitted) = self.fit(part, META, room);
            end = self.text(end + 12, y, &part, fitted, palette::FG_MUTED);
        }
        // Right header: the open device and its free space.
        let status = if self.tab + 1 == self.tabs.len() && self.tabs.len() > 1 {
            "All devices".to_string()
        } else {
            format!("{}, {} free", self.tabs.get(self.tab).cloned().unwrap_or_default(), format::size(self.status.usage.free))
        };
        let (status, fitted) = self.fit(&status, META, RIGHT_W - 40);
        self.text(split + 1 + 20, y, &status, fitted, palette::FG_MUTED);

        let body = header_bottom + 1;
        let mut top = body;
        for (i, row) in context.iter().enumerate() {
            let r = Rect::new(panel.x + 1, top, split - panel.x - 1, row.height());
            self.draw_menu_row(r, row, i == menu.index, menu.device);
            self.menu_hits.rows.push((r, i));
            top += row.height();
        }
        let mut top = body;
        let column = Rect::new(split, panel.y, panel.right() - split, panel.h);
        for (i, row) in global.iter().enumerate() {
            // The Connect group gets its heading and Settings its line.
            top = super::connect::menu_gap(self, &global_items, i, column, top);
            let r = Rect::new(split + 1, top, panel.right() - 1 - split - 1, row.height());
            let index = context.len() + i;
            self.draw_menu_row(r, row, index == menu.index, menu.device);
            self.menu_hits.rows.push((r, index));
            top += row.height();
        }
        self.dirty = true;
    }

    fn draw_menu_row(&mut self, r: Rect, row: &Row, on: bool, device: usize) {
        if r.bottom() > self.panel.map_or(0, |p| p.bottom() - 1) {
            return;
        }
        let ground = if on { palette::HOVER } else { palette::BG };
        self.fill(r, ground);
        let x = r.x + 20;
        let y = self.baseline(r.y, ROW_H as f32, BODY);
        let ink = if row.disabled { palette::FG_MUTED } else { palette::FG };
        if row.item == MenuItem::Device {
            self.text_on(x, y, "Device", BODY, palette::FG, ground);
            let ty = self.baseline(r.y, ROW_H as f32, META);
            let mut tx = x + 72 + 16;
            for d in 0..self.tabs.len() {
                let label = self.tabs[d].clone();
                let picked = d == device;
                let style = if picked { META.bold() } else { META };
                let end = self.text_on(tx, ty, &label, style, if picked { palette::FG } else { palette::FG_MUTED }, ground);
                if picked {
                    self.fill(Rect::new(tx, r.y + (ROW_H + 28) / 2 - 2, end - tx, 2), palette::FG);
                }
                self.menu_hits.devices.push((Rect::new(tx - 4, r.y, end - tx + 8, ROW_H), d));
                tx = end + 16;
            }
            return;
        }
        if row.item == MenuItem::Sort {
            self.text_on(x, y, "Sort", BODY, palette::FG, ground);
            let ty = self.baseline(r.y, ROW_H as f32, META);
            let mut tx = x + 72 + 16;
            let picked = self.sort().key;
            for key in Key::ALL {
                let is_picked = key == picked;
                let style = if is_picked { META.bold() } else { META };
                let end = self.text_on(tx, ty, key.label(), style, if is_picked { palette::FG } else { palette::FG_MUTED }, ground);
                if is_picked {
                    self.fill(Rect::new(tx, r.y + (ROW_H + 28) / 2 - 2, end - tx, 2), palette::FG);
                }
                self.menu_hits.sorts.push((Rect::new(tx - 4, r.y, end - tx + 8, ROW_H), key));
                tx = end + 16;
            }
        } else if row.item == MenuItem::Usb && !row.disabled {
            self.draw_usb_row(x, r.right() - 20, r.y, ROW_H, ground);
        } else if matches!(row.item, MenuItem::Ftp | MenuItem::Tailnet | MenuItem::Settings) {
            super::connect::draw_menu_row(self, row.item, x, r.right() - 20, r.y, ground);
        } else {
            let label = self.truncate(&row.label, BODY, r.w - 40);
            self.text_on(x, y, &label, BODY, ink, ground);
        }
        if let Some(note) = &row.note {
            let (note, fitted) = self.fit(note, SMALL, r.w - 40);
            let ny = self.baseline(r.y + 34, 18.0, SMALL);
            self.text_on(x, ny, &note, fitted, palette::FG_MUTED, ground);
        }
    }

    /// What Copy, Move and Delete act on: every marked path, then the
    /// selection unless it's marked or inside a marked folder.
    pub(super) fn op_targets(&self, tree: &Tree) -> Vec<String> {
        let mut out: Vec<String> = self.marks.iter().cloned().collect();
        if let Some(id) = self.target().filter(|&id| !is_device(tree, id) && tree.parent(id).is_some()) {
            if tree.node(id).kind != NodeKind::Unscanned {
                let path = tree.path(id);
                if !out.iter().any(|m| is_inside(&path, m)) {
                    out.push(path);
                }
            }
        }
        out
    }
}

#[cfg(all(test, not(any(feature = "usb-real", feature = "usb-stub"))))]
#[test]
fn usb_is_disabled_for_buttons_and_touch_in_release_builds() {
    use super::{Button, usb_ui::EXPOSES_KEY};
    use crate::font::NoFont;

    let tree = Tree::new("ux0:", 32 * 1024);
    let mut app = App::new(&tree, Box::new(NoFont));
    app.set_tabs(vec!["ux0".into()], 0);
    app.set_usb_support(true);
    assert!(!app.settings.rows().iter().any(|row| row.key == EXPOSES_KEY));
    app.press(Button::Start, &tree);
    let (context, global) = app.menu_rows(&tree);
    let i = global.iter().position(|row| row.item == MenuItem::Usb).unwrap();
    assert_eq!(global[i].label, "Start USB mode");
    assert!(global[i].disabled);
    let index = context.len() + i;
    let (r, _) = *app.menu_hits.rows.iter().find(|(_, n)| *n == index).unwrap();
    app.tap(r.x + r.w / 2, r.y + r.h / 2, &tree);
    assert_eq!(app.menu.unwrap().index, index);
    app.press(Button::Open, &tree);
    assert!(app.menu.is_some());
    assert!(app.usb.panel.is_none());
    assert!(app.take_actions().is_empty());
}
