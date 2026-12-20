//! The Settings screen, as the mockup's `Settings.svelte` draws it: the
//! whole screen, a title bar, the registered rows under their section
//! headings, and the button hints along the bottom. The rows and values
//! live in [`crate::settings`].

use std::ops::{Deref, DerefMut};

use vitdirstat_core::text::{BODY, META, SMALL, Style};
use vitdirstat_core::{Rect, palette};

use super::{Action, App, Button, SCREEN_H, SCREEN_W, tailnet};
use crate::settings::{Event, Section, Settings};

const TITLE: Style = Style::new(28);
const BAR_H: i32 = 48;
const HINTS_H: i32 = 1 + 12 + 23 + 12;
const ROW_H: i32 = 44;
const HEADING_H: i32 = 16 + 21 + 4;
const PAD_X: i32 = 24;
const VALUE_W: i32 = 140;
const LIST: Rect = Rect::new(0, BAR_H, SCREEN_W as i32, SCREEN_H as i32 - BAR_H - HINTS_H);

/// The settings and the screen that shows them. Derefs to [`Settings`],
/// so `app.settings.register(...)` and `app.settings.get(...)` work.
#[derive(Default)]
pub struct Screen {
    settings: Settings,
    pub(super) is_open: bool,
    row: usize,
    /// How far the list is scrolled, in pixels.
    scroll: i32,
}

impl Deref for Screen {
    type Target = Settings;
    fn deref(&self) -> &Settings {
        &self.settings
    }
}

impl DerefMut for Screen {
    fn deref_mut(&mut self) -> &mut Settings {
        &mut self.settings
    }
}

impl Screen {
    pub(super) fn open(&mut self) {
        (self.is_open, self.row, self.scroll) = (true, 0, 0);
    }

    pub(super) fn trace(&self) -> String {
        if !self.is_open {
            return "settings=closed".into();
        }
        let row = self.key();
        format!("settings={row}:{}", self.settings.get(row))
    }

    fn key(&self) -> &'static str {
        self.settings.rows().get(self.row).map_or("", |r| r.key)
    }

    /// Where each row and heading sits in the list, before scrolling:
    /// (top, height, row index or `None` for a heading).
    fn layout(&self) -> Vec<(i32, i32, Option<usize>, Section)> {
        let mut out = Vec::new();
        let mut top = 0;
        let mut section = None;
        for (i, row) in self.settings.rows().iter().enumerate() {
            if section != Some(row.section) {
                section = Some(row.section);
                out.push((top, HEADING_H, None, row.section));
                top += HEADING_H;
            }
            out.push((top, ROW_H, Some(i), row.section));
            top += ROW_H;
        }
        out
    }

    fn keep_row_visible(&mut self) {
        let layout = self.layout();
        let Some(at) = layout.iter().position(|e| e.2 == Some(self.row)) else { return };
        let (top, h, _, _) = layout[at];
        // A section's first row brings its heading into view with it.
        let first = match at.checked_sub(1).map(|p| layout[p]) {
            Some((head, _, None, _)) => head,
            _ => top,
        };
        if first < self.scroll {
            self.scroll = first;
        } else if top + h > self.scroll + LIST.h {
            self.scroll = top + h - LIST.h;
        }
    }
}

fn report(app: &mut App, event: Option<Event>) {
    if let Some(e) = event {
        app.actions.push(Action::Settings(e));
    }
}

/// ↑ ↓ move, ← → change, × steps forward, ○ or START close.
pub(super) fn press(app: &mut App, button: Button) -> bool {
    let n = app.settings.rows().len();
    let key = app.settings.key();
    if button == Button::Open && tailnet::press_row(app, key) {
        return true;
    }
    match button {
        Button::Up if n > 0 => app.settings.row = (app.settings.row + n - 1) % n,
        Button::Down if n > 0 => app.settings.row = (app.settings.row + 1) % n,
        Button::Left => {
            let row = app.settings.row;
            let e = app.settings.step(row, -1);
            report(app, e);
        }
        Button::Right | Button::Open => {
            let row = app.settings.row;
            let e = app.settings.step(row, 1);
            report(app, e);
        }
        Button::Back | Button::Start => {
            app.settings.is_open = false;
            report(app, Some(Event::Close));
        }
        _ => return false,
    }
    app.settings.keep_row_visible();
    true
}

/// A tap on a row selects it; a tap on the selected row, or on any row's
/// value, changes it. The hint bar's Close closes the screen.
pub(super) fn tap(app: &mut App, x: i32, y: i32) -> bool {
    if y >= LIST.bottom() {
        if x < 320 {
            app.settings.is_open = false;
            report(app, Some(Event::Close));
            return true;
        }
        return false;
    }
    if !LIST.contains(x, y) {
        return false;
    }
    let at = y - LIST.y + app.settings.scroll;
    let hit = app.settings.layout().into_iter().find(|&(top, h, i, _)| i.is_some() && at >= top && at < top + h);
    let Some((_, _, Some(i), _)) = hit else { return false };
    let on_value = x >= SCREEN_W as i32 - PAD_X - VALUE_W;
    let is_chosen = i == app.settings.row || on_value;
    app.settings.row = i;
    let key = app.settings.key();
    if is_chosen && !tailnet::press_row(app, key) {
        let e = app.settings.step(i, 1);
        report(app, e);
    }
    true
}

impl App {
    /// Whether the Settings screen is open, for the frontend.
    #[cfg_attr(not(target_os = "vita"), allow(dead_code))]
    pub fn settings_open(&self) -> bool {
        self.settings.is_open
    }
}

pub(super) fn draw(app: &mut App) {
    if !app.settings.is_open {
        return;
    }
    let full = Rect::new(0, 0, SCREEN_W as i32, SCREEN_H as i32);
    app.panel = Some(full);
    app.fill(full, palette::BG);
    let right = SCREEN_W as i32 - PAD_X;

    let scroll = app.settings.scroll;
    for (top, h, index, section) in app.settings.layout() {
        let top = LIST.y + top - scroll;
        if top + h <= LIST.y || top >= LIST.bottom() {
            continue;
        }
        match index {
            None => {
                let y = app.baseline(top + 16, 21.0, META.bold());
                app.text(PAD_X, y, section.title(), META.bold(), palette::FG);
            }
            Some(i) => {
                let row = app.settings.rows()[i];
                let choice = app.settings.choice(&row);
                let ground = if i == app.settings.row { palette::HOVER } else { palette::BG };
                app.fill(Rect::new(0, top, SCREEN_W as i32, h), ground);
                let y = app.baseline(top, h as f32, BODY);
                let room = right - VALUE_W - 16 - PAD_X;
                let label = app.truncate(row.label, BODY, room);
                let end = app.text_on(PAD_X, y, &label, BODY, palette::FG, ground);
                if let Some(hint) = choice.hint.or(row.hint) {
                    let (hint, fitted) = app.fit(hint, SMALL, PAD_X + room - end - 6);
                    let hy = app.baseline(top, h as f32, SMALL);
                    app.text_on(end + 6, hy, &hint, fitted, palette::FG_MUTED, ground);
                }
                let (value, is_muted) = tailnet::row_value(app, row.key).unwrap_or((choice.label.into(), choice.is_muted));
                let (style, colour) = if is_muted { (META, palette::FG_MUTED) } else { (META.bold(), palette::FG) };
                let w = app.width(&value, style);
                let vy = app.baseline(top, h as f32, style);
                app.text_on(right - w, vy, &value, style, colour, ground);
            }
        }
    }
    // Rows scrolled under the bars are covered by them.
    app.fill(Rect::new(0, 0, SCREEN_W as i32, BAR_H), palette::BG);
    let y = app.baseline(BAR_H - 12 - 28, 28.0, TITLE.bold());
    app.text(PAD_X, y, "Settings", TITLE.bold(), palette::FG);
    app.fill(Rect::new(0, BAR_H - 1, SCREEN_W as i32, 1), palette::BORDER);

    let bar = LIST.bottom();
    app.fill(Rect::new(0, bar, SCREEN_W as i32, SCREEN_H as i32 - bar), palette::BG);
    app.fill(Rect::new(0, bar, SCREEN_W as i32, 1), palette::BORDER);
    let y = app.baseline(bar + 1 + 12, 22.5, META);
    let mut x = PAD_X;
    x = app.text(x, y, "< >", META.bold(), palette::FG);
    x = app.text(x + 6, y, "Change", META, palette::FG_MUTED) + 16;
    x = app.text(x, y, "×", META.bold(), palette::FG);
    x = app.text(x + 6, y, "Toggle", META, palette::FG_MUTED) + 16;
    app.ring(x + 5, y - 6, 5);
    app.text(x + 17, y, "Close", META, palette::FG_MUTED);
    app.dirty = true;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{Status, Usage};
    use crate::font::NoFont;
    use crate::settings::{Choice, Row};
    use vitdirstat_core::Tree;

    const MANY: &[Choice] = &[Choice::new("a", "A"), Choice::new("b", "B")];

    fn app_with_rows(n: usize) -> (App, Tree) {
        let tree = Tree::new("ux0:", 4096);
        let mut app = App::new(&tree, Box::new(NoFont));
        let keys: &'static [&'static str] =
            Box::leak((0..n).map(|i| &*Box::leak(format!("k{i}").into_boxed_str())).collect::<Vec<_>>().into_boxed_slice());
        for (i, key) in keys.iter().enumerate() {
            let section = if i < n / 2 { Section::Display } else { Section::Rules };
            app.settings.register(Row { key, section, label: "Row", hint: None, choices: MANY, confirm: false });
        }
        app.relayout(&tree, Status { usage: Usage { total: 1 << 30, free: 1 << 29 }, ..Status::default() });
        (app, tree)
    }

    /// Where row `i` sits on screen right now.
    fn row_y(app: &App, i: usize) -> i32 {
        let (top, h, _, _) = app.settings.layout().into_iter().find(|e| e.2 == Some(i)).unwrap();
        LIST.y + top - app.settings.scroll + h / 2
    }

    #[test]
    fn scrolls_to_keep_the_row_in_view() {
        let (mut app, tree) = app_with_rows(20);
        app.settings.open();
        let n = app.settings.rows().len();
        for _ in 1..n {
            app.press(Button::Down, &tree);
            let y = row_y(&app, app.settings.row);
            assert!(y > LIST.y && y < LIST.bottom(), "row {} at {y}", app.settings.row);
        }
        assert_eq!(app.settings.row, n - 1);
        app.press(Button::Down, &tree);
        assert_eq!((app.settings.row, app.settings.scroll), (0, 0));
    }

    #[test]
    fn taps_select_then_change() {
        let (mut app, tree) = app_with_rows(2);
        // Rows other features add under Connections push k1 off the screen.
        for key in ["c0", "c1", "c2", "c3", "c4", "c5", "c6", "c7"] {
            app.settings.register(Row { key, section: Section::Connections, label: "Row", hint: None, choices: MANY, confirm: false });
        }
        app.settings.open();
        // Other features' rows may push k1 below the screen, so bring it
        // into view with the D-pad, then step back up one row.
        let i = app.settings.rows().iter().position(|r| r.key == "k1").unwrap();
        while app.settings.row != i {
            app.press(Button::Down, &tree);
        }
        app.press(Button::Up, &tree);
        app.relayout(&tree, app.status);
        let y = row_y(&app, i);
        assert!(y > LIST.y && y < LIST.bottom(), "k1 at {y}");
        assert!(app.tap(100, y, &tree));
        assert_eq!(app.settings.row, i);
        assert_eq!(app.settings.get("k1"), "a");
        app.tap(100, y, &tree);
        assert_eq!(app.settings.get("k1"), "b");
        // The value at the right edge changes a row without selecting it first.
        let port = app.settings.rows().iter().position(|r| r.key == "ftp_port").unwrap();
        while app.settings.row != port {
            app.press(Button::Up, &tree);
        }
        app.press(Button::Down, &tree);
        let y = row_y(&app, port);
        assert!(y > LIST.y && y < LIST.bottom(), "ftp_port at {y}");
        app.tap(SCREEN_W as i32 - 40, y, &tree);
        assert_eq!(app.settings.get("ftp_port"), "2122");
        app.tap(100, SCREEN_H as i32 - 10, &tree);
        assert!(!app.settings.is_open);
        let events: Vec<Action> = app.take_actions();
        assert!(events.contains(&Action::Settings(Event::Close)));
    }
}
