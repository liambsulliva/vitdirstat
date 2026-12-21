//! The Start menu's Connect group and the FTP screens, as the mockup's
//! `FtpScreen.svelte`, `FtpStop.svelte` and `Footer.svelte` draw them: the
//! dialog with the address and the PIN, the stop confirm, and the footer
//! item that reopens the dialog while the server runs.
//!
//! The app only asks; the frontend starts and stops the server and fills
//! in [`Connect::ftp`] and [`Connect::wifi`].

use std::sync::Arc;
use std::sync::atomic::Ordering;

use vitdirstat_core::text::{BODY, HEADING, META, SMALL, Style};
use vitdirstat_core::{Rect, palette};

use crate::ftp::{DEFAULT_PORT, Ur0Access};
use crate::settings::{Choice, Row, Section, Settings};
use super::{Action, App, Button, MENU_ROW_H, MenuItem};
use super::tailnet::Goal;
use crate::ftp::Stats;
use crate::tailnet::Seen;

const DIALOG_W: i32 = 520;
const STOP_W: i32 = 480;
const PAD_X: i32 = 24;
const PAD_Y: i32 = 16;
const DISPLAY: Style = Style::new(40);
const BOX_W: i32 = 52;
const BOX_H: i32 = 64;
const BOX_GAP: i32 = 8;
/// The Connect heading in the menu: small muted text over a line.
pub(super) const GROUP_H: i32 = 32;
/// The bar under a dialog with its button hints.
const HINTS_H: i32 = 1 + 12 + 23 + 12;

/// What the app asks the frontend for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    StartFtp,
    StartTailnet,
    /// Stops whichever session runs.
    StopFtp,
}

/// Which network the session runs on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Via {
    Wifi,
    Tailnet,
}

/// The running server as the dialog shows it.
pub struct FtpShown {
    pub via: Via,
    /// `ftp://host:port`, for the dialog.
    pub address: String,
    /// `host:port`, for the footer.
    pub short: String,
    pub pin: Option<String>,
    pub stats: Arc<Stats>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Overlay {
    Dialog,
    StopConfirm,
}

#[derive(Default)]
pub struct Connect {
    pub ftp: Option<FtpShown>,
    /// Whether the console has a Wi-Fi connection, as last checked.
    pub wifi: bool,
    /// A start is under way; the dialog reads "Starting…".
    pub starting: bool,
    /// Why the last start failed, shown in the dialog instead.
    pub failure: Option<String>,
    /// The network the last start was for, for the dialog's title.
    pub(super) via: Option<Via>,
    pub(super) overlay: Option<Overlay>,
    /// Where the footer item was drawn, for touch.
    footer: Option<Rect>,
}

impl Connect {
    pub(super) fn is_open(&self) -> bool {
        self.overlay.is_some()
    }

    /// Opens the dialog, for the frontend once the server starts or fails.
    #[cfg_attr(not(target_os = "vita"), allow(dead_code))]
    pub fn show_dialog(&mut self) {
        self.overlay = Some(Overlay::Dialog);
    }

    pub(super) fn trace(&self, seen: &Seen) -> String {
        let ftp = match (&self.ftp, &self.failure) {
            (Some(f), _) => f.address.clone(),
            // Not "starting": the tests find each launch in the log by
            // that word.
            (None, _) if self.starting => "pending".into(),
            (None, Some(_)) => "failed".into(),
            (None, None) => "off".into(),
        };
        let overlay = self.overlay.map_or("none".to_string(), |o| format!("{o:?}"));
        // The tests sign in with the PIN; this line is only logged while
        // the trace flag exists.
        let pin = self.ftp.as_ref().and_then(|f| f.pin.clone()).unwrap_or_default();
        let item = self.footer.map_or(String::new(), |r| format!("{},{}", r.x + r.w / 2, r.y + r.h / 2));
        let via = self.ftp.as_ref().map(|f| f.via).or(self.via).map_or("none".to_string(), |v| format!("{v:?}"));
        format!("ftp={ftp} via={via} pin={pin} ftpitem={item} connect={overlay} wifi={} tailnet={}", self.wifi, seen.trace())
    }
}

const SIGN_IN: Row = Row {
    key: "ftp_sign_in",
    section: Section::Connections,
    label: "FTP sign-in",
    hint: None,
    choices: &[Choice::new("pin", "PIN"), Choice::new("open", "Open, no PIN").hint("Anyone on the network can change the card")],
    confirm: false,
};
const PORT: Row = Row {
    key: "ftp_port",
    section: Section::Connections,
    label: "FTP port",
    hint: None,
    // 1337 stays free for VitaCompanion.
    choices: &[Choice::new("2121", "2121"), Choice::new("2122", "2122"), Choice::new("21", "21")],
    confirm: false,
};
const UR0: Row = Row {
    key: "ftp_ur0",
    section: Section::Connections,
    label: "ur0 over FTP",
    hint: None,
    choices: &[Choice::new("hidden", "Hidden"), Choice::new("read-only", "Read-only")],
    confirm: false,
};

/// Adds the FTP rows to Settings.
pub fn register(settings: &mut Settings) {
    for row in [SIGN_IN, PORT, UR0] {
        settings.register(row);
    }
}

/// How the next FTP session runs, from Settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FtpSettings {
    pub port: u16,
    pub open: bool,
    pub ur0: Ur0Access,
}

pub fn ftp_settings(settings: &Settings) -> FtpSettings {
    FtpSettings {
        port: settings.get(PORT.key).parse().unwrap_or(DEFAULT_PORT),
        open: settings.get(SIGN_IN.key) == "open",
        ur0: if settings.get(UR0.key) == "read-only" { Ur0Access::ReadOnly } else { Ur0Access::Hidden },
    }
}

/// The Connect rows, then Settings.
pub(super) fn menu_items() -> Vec<MenuItem> {
    vec![MenuItem::Ftp, MenuItem::Tailnet, MenuItem::Settings]
}

fn running(app: &App) -> Option<Via> {
    app.connect.ftp.as_ref().map(|f| f.via)
}

/// The line under a row that can't run now, which the menu also says as a
/// toast when the row is pressed anyway.
pub(super) fn blocked(app: &App, item: MenuItem) -> Option<String> {
    let why = match (item, running(app)) {
        (MenuItem::Ftp | MenuItem::Tailnet, _) if app.connect.starting => "Wait for FTP to start.",
        (MenuItem::Ftp, Some(Via::Tailnet)) => "FTP is running over Tailnet.",
        (MenuItem::Tailnet, Some(Via::Wifi)) => "FTP is running on Wi-Fi.",
        (MenuItem::Tailnet, None) => match super::tailnet::blocked(app) {
            None if ftp_settings(&app.settings).port < 1024 => "Port 21 can't go over Tailnet.",
            why => return why,
        },
        _ => return None,
    };
    Some(why.into())
}

/// × on a Connect or Settings row.
pub(super) fn run(app: &mut App, item: MenuItem) {
    app.close_overlay();
    if let Some(why) = blocked(app, item) {
        app.say(&why);
        return;
    }
    match item {
        MenuItem::Ftp | MenuItem::Tailnet if running(app).is_some() => app.connect.overlay = Some(Overlay::StopConfirm),
        MenuItem::Ftp => start(app, Via::Wifi),
        MenuItem::Tailnet if app.tailnet.seen.is_up() => start(app, Via::Tailnet),
        MenuItem::Tailnet => super::tailnet::open(app, Goal::Ftp),
        MenuItem::Settings => app.settings.open(),
        _ => {}
    }
}

pub(super) fn start(app: &mut App, via: Via) {
    app.connect.failure = None;
    app.connect.via = Some(via);
    let request = if via == Via::Tailnet { Request::StartTailnet } else { Request::StartFtp };
    app.actions.push(Action::Connect(request));
}

/// Buttons while a Connect screen is open. Returns true when the screen
/// needs a redraw.
pub(super) fn press(app: &mut App, button: Button) -> bool {
    match app.connect.overlay {
        Some(Overlay::Dialog) => {
            if matches!(button, Button::Open | Button::Back | Button::Start) {
                app.connect.overlay = None;
                app.connect.failure = None;
                return true;
            }
            false
        }
        Some(Overlay::StopConfirm) => match button {
            Button::Open => {
                app.connect.overlay = None;
                app.actions.push(Action::Connect(Request::StopFtp));
                true
            }
            Button::Back | Button::Start => {
                app.connect.overlay = None;
                true
            }
            _ => false,
        },
        None => false,
    }
}

/// A tap: the footer item opens the dialog; with a dialog open, a tap
/// outside closes it. `None` when this module
/// doesn't take the tap.
pub(super) fn tap(app: &mut App, x: i32, y: i32) -> Option<bool> {
    if app.connect.overlay.is_some() {
        if app.panel.is_some_and(|p| p.contains(x, y)) {
            return Some(false);
        }
        app.connect.overlay = None;
        app.connect.failure = None;
        return Some(true);
    }
    if app.panel.is_none() && app.connect.ftp.is_some() && app.connect.footer.is_some_and(|r| r.contains(x, y)) {
        app.connect.overlay = Some(Overlay::Dialog);
        return Some(true);
    }
    None
}

/// The heading over the Connect rows and the line before Settings.
pub(super) fn menu_gap(app: &mut App, items: &[MenuItem], i: usize, panel: Rect, top: i32) -> i32 {
    let (item, previous) = (items[i], i.checked_sub(1).map(|p| items[p]));
    let starts_group = item == MenuItem::Ftp && previous != Some(MenuItem::Ftp);
    if starts_group {
        app.fill(Rect::new(panel.x + 1, top, panel.w - 2, 1), palette::BORDER);
        let y = app.baseline(top + 12, 18.0, SMALL);
        app.text(panel.x + 1 + 20, y, "Connect", SMALL, palette::FG_MUTED);
        return top + GROUP_H;
    }
    if item == MenuItem::Settings {
        app.fill(Rect::new(panel.x + 1, top, panel.w - 2, 1), palette::BORDER);
        return top + 1;
    }
    top
}

/// The extra height [`menu_gap`] takes.
pub(super) fn menu_gap_height(items: &[MenuItem]) -> i32 {
    let mut h = 0;
    if items.contains(&MenuItem::Ftp) {
        h += GROUP_H;
    }
    if items.contains(&MenuItem::Settings) {
        h += 1;
    }
    h
}

/// One Connect row: its label, and a short state at the right edge.
pub(super) fn draw_menu_row(app: &mut App, item: MenuItem, x: i32, right: i32, top: i32, ground: u8) {
    let y = app.baseline(top, MENU_ROW_H as f32, BODY);
    let block = blocked(app, item);
    let sign_in = if ftp_settings(&app.settings).open { "Open, no PIN" } else { "PIN" };
    let (label, detail) = match item {
        MenuItem::Ftp if running(app) == Some(Via::Wifi) => ("Stop FTP server", ""),
        // A blocked row says why on the line under it, so it needs no state.
        MenuItem::Ftp => ("Start FTP server", if block.is_some() { "" } else if app.connect.wifi { sign_in } else { "Wi-Fi off" }),
        MenuItem::Tailnet if running(app) == Some(Via::Tailnet) => ("Stop FTP over Tailnet", ""),
        MenuItem::Tailnet if block.is_some() => ("Start FTP over Tailnet", ""),
        MenuItem::Tailnet => ("Start FTP over Tailnet", if app.tailnet.seen.installed.is_some() { sign_in } else { "Set up" }),
        _ => ("Settings", ""),
    };
    let colour = if block.is_some() { palette::FG_MUTED } else { palette::FG };
    app.text_on(x, y, label, BODY, colour, ground);
    if !detail.is_empty() {
        let dy = app.baseline(top, MENU_ROW_H as f32, META);
        let w = app.width(detail, META);
        app.text_on(right - w, dy, detail, META, palette::FG_MUTED, ground);
    }
}

/// The room [`draw_footer_item`] takes with its gap, or 0 while FTP is off.
pub(super) fn footer_item_width(app: &mut App) -> i32 {
    let Some(address) = app.connect.ftp.as_ref().map(|f| f.short.clone()) else { return 0 };
    app.width("FTP", META.bold()) + 6 + app.width(&address, META) + 16
}

/// "FTP <address>" in the footer while the server runs, ending at `right`.
/// Returns where it starts.
pub(super) fn draw_footer_item(app: &mut App, y: i32, right: i32) -> i32 {
    app.connect.footer = None;
    let Some(address) = app.connect.ftp.as_ref().map(|f| f.short.clone()) else {
        return right;
    };
    let label_w = app.width("FTP", META.bold());
    let w = label_w + 6 + app.width(&address, META);
    let x = right - w;
    app.text(x, y, "FTP", META.bold(), palette::FG);
    app.text(x + label_w + 6, y, &address, META, palette::FG);
    app.connect.footer = Some(Rect::new(x - 8, y - 24, w + 16, 40));
    x - 16
}

/// The text styles the first screen, the Start menu, the FTP dialogs and
/// Settings use, in the order they're first needed, and the characters
/// to have ready in each.
const WARM: &[(Style, &str)] = &[
    (META, LETTERS),
    (META.bold(), LETTERS),
    (HEADING.bold(), LETTERS),
    (SMALL, LETTERS),
    (BODY, LETTERS),
    (BODY.bold(), LETTERS),
    (DISPLAY.bold(), "0123456789"),
    (Style::new(28).bold(), "Settings"),
];
const LETTERS: &str = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789.,:;-?!/()'%\u{2026}\u{00d7}";

/// What the font warm-up thread renders ahead: every style's metrics
/// (`None`), then its glyphs. The system font takes up to 10 ms a glyph,
/// and longer for a style's first metrics, which the first frame, a first
/// Start menu or the PIN would otherwise wait for.
#[cfg_attr(not(target_os = "vita"), allow(dead_code))]
pub fn warm_list() -> Vec<(Option<char>, Style)> {
    let mut list: Vec<(Option<char>, Style)> = WARM.iter().map(|&(style, _)| (None, style)).collect();
    for &(style, chars) in WARM {
        for c in chars.chars() {
            if !list.contains(&(Some(c), style)) {
                list.push((Some(c), style));
            }
        }
    }
    list
}

/// Draws the open Connect screen over everything else.
pub(super) fn draw(app: &mut App) {
    match app.connect.overlay {
        Some(Overlay::Dialog) => draw_dialog(app),
        Some(Overlay::StopConfirm) => draw_stop(app),
        None => {}
    }
}

/// A centred panel with a 1 px border; returns its inside.
pub(super) fn panel(app: &mut App, w: i32, h: i32) -> Rect {
    let panel = Rect::new((super::SCREEN_W as i32 - w) / 2, (super::SCREEN_H as i32 - h) / 2, w, h);
    app.panel = Some(panel);
    app.fill(panel, palette::BORDER);
    let inside = Rect::new(panel.x + 1, panel.y + 1, w - 2, h - 2);
    app.fill(inside, palette::BG);
    inside
}

/// The bar of button hints along the bottom of a panel.
pub(super) fn hints(app: &mut App, inside: Rect, hints: &[(&str, &str)]) {
    let top = inside.bottom() - HINTS_H;
    app.fill(Rect::new(inside.x, top, inside.w, 1), palette::BORDER);
    let y = app.baseline(top + 1 + 12, 22.5, META);
    let mut x = inside.x + PAD_X;
    for &(glyph, label) in hints {
        x = match glyph {
            "○" => {
                app.ring(x + 5, y - 6, 5);
                x + 11
            }
            _ => app.text(x, y, glyph, META.bold(), palette::FG),
        };
        x = app.text(x + 6, y, label, META, palette::FG_MUTED) + 16;
    }
}

fn draw_dialog(app: &mut App) {
    let failure = app.connect.failure.clone();
    let shown = app.connect.ftp.as_ref().map(|f| (f.address.clone(), f.pin.clone()));
    let tailnet = app.connect.ftp.as_ref().map(|f| f.via).or(app.connect.via) == Some(Via::Tailnet);
    let usb = crate::usb::lock::device().filter(|_| shown.is_some());
    let Some((address, pin)) = shown else {
        let message = match failure {
            Some(why) => why,
            None if app.connect.starting => "Starting…".into(),
            None => "Connect to Wi-Fi first".into(),
        };
        let inside = panel(app, DIALOG_W, 2 + PAD_Y + 28 + PAD_Y + HINTS_H);
        let y = app.baseline(inside.y + PAD_Y, 28.0, HEADING.bold());
        let message = app.truncate(&message, HEADING.bold(), inside.w - 2 * PAD_X);
        app.text(inside.x + PAD_X, y, &message, HEADING.bold(), palette::FG);
        hints(app, inside, &[("×", "Done")]);
        app.dirty = true;
        return;
    };
    let pin_block = if pin.is_some() { 18 + 6 + BOX_H } else { 1 + 12 + 24 + 4 + 21 + 12 + 1 };
    let usb_block = if usb.is_some() { 16 + 21 } else { 0 };
    let body = 28 + 12 + 24 + 16 + pin_block + usb_block;
    let inside = panel(app, DIALOG_W, 2 + PAD_Y + body + PAD_Y + HINTS_H);
    let (x, right) = (inside.x + PAD_X, inside.right() - PAD_X);
    let mut top = inside.y + PAD_Y;

    let y = app.baseline(top, 28.0, HEADING.bold());
    app.text(x, y, if tailnet { "FTP over Tailnet" } else { "FTP server" }, HEADING.bold(), palette::FG);
    top += 28 + 12;
    let y = app.baseline(top, 24.0, BODY.bold());
    let (address, fitted) = app.fit(&address, BODY.bold(), right - x);
    app.text(x, y, &address, fitted, palette::FG);
    top += 24 + 16;

    match pin {
        Some(pin) => {
            let y = app.baseline(top, 18.0, SMALL);
            app.text(x, y, "PIN, as the password, with any username", SMALL, palette::FG_MUTED);
            top += 18 + 6;
            for (i, digit) in pin.chars().enumerate() {
                let b = Rect::new(x + i as i32 * (BOX_W + BOX_GAP), top, BOX_W, BOX_H);
                app.fill(b, palette::BORDER);
                app.fill(Rect::new(b.x + 1, b.y + 1, b.w - 2, b.h - 2), palette::BG);
                let d = digit.to_string();
                let dw = app.width(&d, DISPLAY.bold());
                let dy = app.baseline(b.y, BOX_H as f32, DISPLAY.bold());
                app.text(b.x + (BOX_W - dw) / 2, dy, &d, DISPLAY.bold(), palette::FG);
            }
            top += BOX_H;
        }
        None => {
            let h = pin_block;
            let b = Rect::new(x, top, right - x, h);
            app.fill(b, palette::BORDER);
            app.fill(Rect::new(b.x + 1, b.y + 1, b.w - 2, b.h - 2), palette::BG);
            let y = app.baseline(top + 1 + 12, 24.0, BODY.bold());
            app.text(x + 16, y, "Open mode, no PIN", BODY.bold(), palette::FG);
            let y = app.baseline(top + 1 + 12 + 24 + 4, 21.0, META);
            let who = if tailnet { "Anyone on your tailnet can change the card." } else { "Anyone on this Wi-Fi network can change the card." };
            app.text(x + 16, y, who, META, palette::FG);
            top += h;
        }
    }
    if let Some(dev) = usb {
        top += 16;
        let y = app.baseline(top, 21.0, META);
        let line = format!("{} is connected over USB, so FTP can't reach it.", dev.trim_end_matches(':'));
        let (line, fitted) = app.fit(&line, META, right - x);
        app.text(x, y, &line, fitted, palette::FG);
    }
    hints(app, inside, &[("×", "Done")]);
    app.dirty = true;
}

/// "Stop the FTP server?" with who gets disconnected.
fn draw_stop(app: &mut App) {
    let (clients, transfers) = app.connect.ftp.as_ref().map_or((0, 0), |f| {
        (f.stats.clients.load(Ordering::Acquire), f.stats.transfers.load(Ordering::Acquire))
    });
    let note = stop_note(clients, transfers);
    let note_h = if note.is_empty() { 0 } else { 8 + 21 };
    let inside = panel(app, STOP_W, 2 + PAD_Y + 28 + note_h + PAD_Y + HINTS_H);
    let x = inside.x + PAD_X;
    let y = app.baseline(inside.y + PAD_Y, 28.0, HEADING.bold());
    let title = match running(app) {
        Some(Via::Tailnet) => "Stop FTP over Tailnet?",
        _ => "Stop the FTP server?",
    };
    app.text(x, y, title, HEADING.bold(), palette::FG);
    if !note.is_empty() {
        let y = app.baseline(inside.y + PAD_Y + 28 + 8, 21.0, META);
        let (note, fitted) = app.fit(&note, META, inside.w - 2 * PAD_X);
        app.text(x, y, &note, fitted, palette::FG);
    }
    hints(app, inside, &[("×", "Stop"), ("○", "Keep running")]);
    app.dirty = true;
}

/// One line on who and what the stop cuts off, empty when nobody is
/// connected.
pub(super) fn stop_note(clients: usize, transfers: usize) -> String {
    let who = match clients {
        0 => return String::new(),
        1 => "1 client disconnects".to_string(),
        n => format!("{n} clients disconnect"),
    };
    match transfers {
        0 => format!("{who}."),
        1 => format!("{who} and 1 transfer stops."),
        n => format!("{who} and {n} transfers stop."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{Status, Usage};
    use crate::font::NoFont;
    use crate::tailnet::{Link, release::Installed};
    use vitdirstat_core::Tree;

    fn app() -> (App, Tree) {
        let mut tree = Tree::new("ux0:", 4096);
        let data = tree.add_dir(tree.root(), "data");
        tree.add_file(data, "a.bin", 1 << 20);
        tree.add_file(tree.root(), "b.bin", 1 << 19);
        tree.sort_children(vitdirstat_core::Metric::Allocated);
        let mut app = App::new(&tree, Box::new(NoFont));
        app.relayout(&tree, Status { usage: Usage { total: 1 << 30, free: 1 << 29 }, ..Status::default() });
        (app, tree)
    }

    fn seen(link: Option<Link>) -> Seen {
        let installed = Some(Installed::Release { version: "1.0.0".into(), api: 2 });
        Seen { firmware: 0x0365, installed, link, ..Seen::default() }
    }

    fn requests(app: &mut App) -> Vec<Request> {
        app.take_actions().into_iter().filter_map(|a| if let Action::Connect(r) = a { Some(r) } else { None }).collect()
    }

    #[test]
    fn start_asks_the_frontend_and_failure_shows_in_the_dialog() {
        let (mut app, tree) = app();
        pick_item(&mut app, &tree, MenuItem::Ftp);
        assert_eq!(requests(&mut app), vec![Request::StartFtp]);
        app.connect.failure = Some("Connect to Wi-Fi first".into());
        app.connect.show_dialog();
        app.relayout(&tree, app.status);
        assert!(app.has_panel());
        assert!(app.trace(&tree).contains("ftp=failed"));
        app.press(Button::Back, &tree);
        assert!(!app.connect.is_open() && app.connect.failure.is_none());
    }

    fn running(app: &mut App, tree: &Tree) {
        app.connect.ftp = Some(FtpShown {
            via: Via::Wifi,
            address: "ftp://10.0.0.5:2121".into(),
            short: "10.0.0.5:2121".into(),
            pin: Some("123456".into()),
            stats: Default::default(),
        });
        app.connect.show_dialog();
        app.relayout(tree, app.status);
    }

    #[test]
    fn dialog_closes_with_cross_and_the_footer_reopens_it() {
        let (mut app, tree) = app();
        running(&mut app, &tree);
        let trace = app.trace(&tree);
        assert!(trace.contains("ftp=ftp://10.0.0.5:2121 via=Wifi pin=123456"), "{trace}");
        assert!(app.press(Button::Open, &tree));
        app.relayout(&tree, app.status);
        assert!(!app.has_panel());
        let r = app.connect.footer.expect("footer item");
        assert!(app.tap(r.x + r.w / 2, r.y + r.h / 2, &tree));
        assert_eq!(app.connect.overlay, Some(Overlay::Dialog));
        app.relayout(&tree, app.status);
        // A tap outside the dialog closes it.
        assert!(app.tap(5, 60, &tree));
        assert!(!app.connect.is_open());
    }

    #[test]
    fn stop_asks_first() {
        let (mut app, tree) = app();
        running(&mut app, &tree);
        app.press(Button::Back, &tree);
        pick_item(&mut app, &tree, MenuItem::Ftp);
        assert_eq!(app.connect.overlay, Some(Overlay::StopConfirm));
        assert!(requests(&mut app).is_empty());
        app.press(Button::Back, &tree);
        assert!(!app.connect.is_open() && app.connect.ftp.is_some());
        pick_item(&mut app, &tree, MenuItem::Ftp);
        app.press(Button::Open, &tree);
        assert_eq!(requests(&mut app), vec![Request::StopFtp]);
    }

    /// START, then ↑ until the menu is on `item`, then ×.
    fn pick_item(app: &mut App, tree: &Tree, item: MenuItem) {
        // A greyed row leaves the menu open after it says why.
        if app.trace(tree).contains("menu=closed") {
            app.press(Button::Start, tree);
        }
        let want = format!("menu={item:?}:");
        for _ in 0..30 {
            if app.trace(tree).contains(&want) {
                break;
            }
            app.press(Button::Up, tree);
        }
        assert!(app.trace(tree).contains(&want), "no {item:?} row");
        app.press(Button::Open, tree);
        app.relayout(tree, app.status);
    }

    #[test]
    fn tailnet_row_greys_with_a_reason_and_starts_at_once_when_up() {
        let (mut app, tree) = app();
        app.connect.wifi = true;
        app.tailnet.seen = seen(None);
        app.tailnet.seen.firmware = 0x0374;
        pick_item(&mut app, &tree, MenuItem::Tailnet);
        assert_eq!(app.toast.as_deref(), Some("Not on firmware 3.74."));
        app.tailnet.seen = seen(Some(Link::Offline));
        pick_item(&mut app, &tree, MenuItem::Tailnet);
        assert_eq!(app.toast.as_deref(), Some("Tailnet offline."));
        app.connect.wifi = false;
        pick_item(&mut app, &tree, MenuItem::Tailnet);
        assert_eq!(app.toast.as_deref(), Some("Wi-Fi is off."));
        assert!(requests(&mut app).is_empty());
        app.connect.wifi = true;
        app.tailnet.seen = seen(Some(Link::Up));
        app.settings.set("ftp_port", "21");
        pick_item(&mut app, &tree, MenuItem::Tailnet);
        assert!(app.toast.as_deref().unwrap().starts_with("Port 21 can't go over Tailnet."));
        app.settings.set("ftp_port", "2121");
        pick_item(&mut app, &tree, MenuItem::Tailnet);
        assert_eq!(requests(&mut app), vec![Request::StartTailnet]);
    }

    #[test]
    fn one_session_at_a_time() {
        let (mut app, tree) = app();
        app.connect.wifi = true;
        app.tailnet.seen = seen(Some(Link::Up));
        app.connect.ftp = Some(FtpShown {
            via: Via::Tailnet,
            address: "ftp://vita.example.ts.net:2121".into(),
            short: "100.64.0.7:2121".into(),
            pin: Some("123456".into()),
            stats: Default::default(),
        });
        pick_item(&mut app, &tree, MenuItem::Ftp);
        assert_eq!(app.toast.as_deref(), Some("FTP is running over Tailnet."));
        assert!(!app.connect.is_open());
        pick_item(&mut app, &tree, MenuItem::Tailnet);
        assert_eq!(app.connect.overlay, Some(Overlay::StopConfirm));
        app.relayout(&tree, app.status);
        app.press(Button::Open, &tree);
        assert_eq!(requests(&mut app), vec![Request::StopFtp]);
        assert!(app.trace(&tree).contains("via=Tailnet"));
    }

    #[test]
    fn settings_row_opens_the_settings_screen_with_the_ftp_rows() {
        let (mut app, tree) = app();
        pick_item(&mut app, &tree, MenuItem::Settings);
        assert!(app.settings.is_open);
        assert_eq!(ftp_settings(&app.settings), FtpSettings { port: 2121, open: false, ur0: Ur0Access::Hidden });
        app.settings.set("ftp_port", "2122");
        app.settings.set("ftp_sign_in", "open");
        assert_eq!(ftp_settings(&app.settings).port, 2122);
        assert!(ftp_settings(&app.settings).open);
    }

    #[test]
    fn warm_list_puts_metrics_and_the_first_screen_first() {
        let list = warm_list();
        assert!(list[..WARM.len()].iter().all(|(c, _)| c.is_none()));
        assert_eq!(list[WARM.len()], (Some('a'), META));
        assert!(list.contains(&(Some('7'), DISPLAY.bold())));
        let unique: std::collections::HashSet<_> = list.iter().collect();
        assert_eq!(unique.len(), list.len());
    }

    #[test]
    fn a_start_under_way_shows_starting_and_refuses_another() {
        let (mut app, tree) = app();
        app.connect.starting = true;
        app.connect.show_dialog();
        app.relayout(&tree, app.status);
        assert!(app.trace(&tree).contains("ftp=pending"));
        app.press(Button::Back, &tree);
        pick_item(&mut app, &tree, MenuItem::Ftp);
        assert_eq!(app.toast.as_deref(), Some("Wait for FTP to start."));
        assert!(requests(&mut app).is_empty());
    }

    #[test]
    fn stop_note_counts() {
        assert_eq!(stop_note(0, 0), "");
        assert_eq!(stop_note(1, 0), "1 client disconnects.");
        assert_eq!(stop_note(2, 1), "2 clients disconnect and 1 transfer stops.");
        assert_eq!(stop_note(3, 2), "3 clients disconnect and 2 transfers stop.");
    }
}
