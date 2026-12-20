//! USB mode on screen, as the mockup's `UsbScreen`, `UsbStop`, `StartMenu`
//! and `Footer` draw it: the popup, the stop confirm, the Start menu row
//! and the footer item.

use vitdirstat_core::text::{HEADING, META};
use vitdirstat_core::{Rect, palette};

use super::{Action, App, Button, MenuItem};
use crate::settings::{Choice, Row, Section, Settings};
use crate::usb::session::{Phase, View};

const POPUP_W: i32 = 520;
const PAD_X: i32 = 24;
const PAD_Y: i32 = 20;
const HEADING_H: i32 = 28;
const LINE_H: i32 = 23;
const FOOTER_ROW_H: i32 = 12 + 23 + 12;

pub const EXPOSES_KEY: &str = "usb_exposes";

/// "USB exposes": the device USB mode hands to the computer. The values
/// match `usb::devices::EXPOSABLE`. Changes go through
/// [`App::confirm_usb_exposes`], which refuses while USB mode runs.
const EXPOSES: Row = Row {
    key: EXPOSES_KEY,
    section: Section::Connections,
    label: "USB exposes",
    hint: None,
    choices: &[Choice::new("ux0", "ux0"), Choice::new("uma0", "uma0"), Choice::new("imc0", "imc0"), Choice::new("grw0", "grw0")],
    confirm: true,
};

/// Adds the USB row to Settings.
pub fn register(settings: &mut Settings) {
    if cfg!(any(feature = "usb-real", feature = "usb-stub")) {
        settings.register(EXPOSES);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Panel {
    Popup,
    StopConfirm,
}

#[derive(Debug, Default)]
pub(super) struct UsbUi {
    /// What the session reports; `None` while USB mode is off.
    view: Option<View>,
    /// Set by the app the moment the user starts the mode, until the
    /// session's first report.
    is_starting: bool,
    pub(super) panel: Option<Panel>,
    /// Whether this console gets USB mode.
    supported: bool,
    pub(super) enabled: bool,
    footer: Option<Rect>,
    buttons: Vec<(Rect, Button)>,
    /// A usb-stub build: nothing reaches a computer, and the popup and the
    /// menu row say so.
    test_build: bool,
}

impl UsbUi {
    fn is_on(&self) -> bool {
        self.is_starting || self.view.as_ref().is_some_and(View::is_on)
    }

}

impl App {
    #[cfg_attr(not(target_os = "vita"), allow(dead_code))]
    /// Whether the Start menu offers USB mode.
    pub fn set_usb_support(&mut self, supported: bool) {
        self.usb.supported = supported;
        self.usb.enabled = supported && cfg!(any(feature = "usb-real", feature = "usb-stub"));
        self.usb.test_build = cfg!(feature = "usb-stub");
    }

    /// The stub's note for the popup and the menu row, in a test build.
    pub(super) fn usb_note(&self) -> Option<&'static str> {
        self.usb.test_build.then_some(crate::usb::stub::NOTE)
    }

    /// The device the "USB exposes" setting names.
    pub fn usb_exposes(&self) -> String {
        self.settings.get(EXPOSES_KEY).to_string()
    }

    #[cfg_attr(not(target_os = "vita"), allow(dead_code))]
    /// A change to "USB exposes" from Settings: applies unless USB mode
    /// runs.
    pub fn confirm_usb_exposes(&mut self, value: &str) {
        if self.usb.is_on() {
            self.say("Stop USB mode first.");
        } else {
            self.settings.set(EXPOSES_KEY, value);
        }
    }

    /// The device the computer has, or is being handed.
    fn device_on_usb(&self) -> Option<String> {
        if self.usb.is_starting {
            return Some(self.usb_exposes());
        }
        self.usb.view.as_ref().filter(|v| v.is_on()).map(|v| v.device.clone())
    }

    #[cfg_attr(not(target_os = "vita"), allow(dead_code))]
    /// The session's latest state. Returns true when the screen changed.
    pub fn set_usb(&mut self, view: Option<View>) -> bool {
        let starting = self.usb.is_starting && view.is_none();
        if view == self.usb.view && starting == self.usb.is_starting {
            return false;
        }
        self.usb.is_starting = starting;
        self.usb.view = view;
        true
    }

    /// The line to show when `item` can't run because of USB mode.
    pub(super) fn usb_blocks(&self, item: MenuItem) -> Option<String> {
        let device = self.device_on_usb()?;
        let device = device.as_str();
        let tab = self.tabs.get(self.tab).map(String::as_str).unwrap_or_default();
        let blocked = match item {
            MenuItem::Rescan => tab == device || tab == "All",
            // Reports go to ux0.
            MenuItem::Export => device == "ux0",
            _ => false,
        };
        blocked.then(|| format!("{device} is connected over USB."))
    }

    pub(super) fn has_usb_item(&self) -> bool {
        self.usb.supported
    }

    /// × on the Start menu's USB row: start the mode, or ask before stopping it.
    pub(super) fn toggle_usb(&mut self) {
        if !self.usb.enabled {
            return;
        }
        if self.usb.is_on() {
            self.usb.panel = Some(Panel::StopConfirm);
        } else {
            self.usb.view = None;
            self.usb.is_starting = true;
            self.usb.panel = Some(Panel::Popup);
            self.actions.push(Action::UsbStart);
        }
    }

    fn close_usb_panel(&mut self) {
        if self.usb.panel == Some(Panel::Popup) && self.usb.view.as_ref().is_some_and(|v| !v.is_on()) {
            // A failed start has nothing left to show.
            self.usb.view = None;
            self.actions.push(Action::UsbDismiss);
        }
        self.close_overlay();
    }

    pub(super) fn press_usb(&mut self, button: Button) -> bool {
        match (self.usb.panel, button) {
            (Some(Panel::Popup), Button::Open | Button::Back) => self.close_usb_panel(),
            (Some(Panel::StopConfirm), Button::Open) => {
                self.actions.push(Action::UsbStop);
                self.close_overlay();
            }
            (Some(Panel::StopConfirm), Button::Back) => self.close_overlay(),
            _ => return false,
        }
        true
    }

    /// A tap while a USB panel is open: its buttons act, outside closes it.
    pub(super) fn tap_usb(&mut self, x: i32, y: i32) -> bool {
        let hit = self.usb.buttons.iter().find(|(r, _)| r.contains(x, y)).map(|&(_, b)| b);
        if let Some(b) = hit {
            return self.press_usb(b);
        }
        if self.panel.is_some_and(|p| p.contains(x, y)) {
            return false;
        }
        self.close_usb_panel();
        true
    }

    /// A tap on the footer's "USB ux0" item reopens the popup.
    pub(super) fn tap_usb_footer(&mut self, x: i32, y: i32) -> bool {
        if !self.usb.is_on() || !self.usb.footer.is_some_and(|r| r.contains(x, y)) {
            return false;
        }
        self.usb.panel = Some(Panel::Popup);
        true
    }

    /// The Start menu row: "Start USB mode" or "Stop USB mode", with the
    /// device in muted text at the right edge.
    pub(super) fn draw_usb_row(&mut self, x: i32, right: i32, top: i32, row_h: i32, ground: u8) {
        let label = if self.usb.is_on() { "Stop USB mode" } else { "Start USB mode" };
        let y = self.baseline(top, row_h as f32, vitdirstat_core::text::BODY);
        self.text_on(x, y, label, vitdirstat_core::text::BODY, palette::FG, ground);
        let device = self.device_on_usb().unwrap_or_else(|| self.usb_exposes());
        let ty = self.baseline(top, row_h as f32, META);
        let w = self.width(&device, META);
        self.text_on(right - w, ty, &device, META, palette::FG_MUTED, ground);
    }

    /// "USB ux0" (or "USB starting") left of the scan state, ending at
    /// `right`. Returns where it starts.
    pub(super) fn draw_usb_footer(&mut self, right: i32, y: i32) -> i32 {
        self.usb.footer = None;
        if !self.usb.is_on() {
            return right;
        }
        let connected = self.usb.view.as_ref().is_some_and(|v| v.phase == Phase::Connected);
        let device = if connected { self.device_on_usb().unwrap_or_default() } else { "starting".into() };
        let w = self.width("USB", META.bold()) + 6 + self.width(&device, META);
        let x = right - w;
        let end = self.text(x, y, "USB", META.bold(), palette::FG);
        self.text(end + 6, y, &device, META, palette::FG);
        self.usb.footer = Some(Rect::new(x - 8, super::MAIN.bottom() + 1, w + 16, super::FOOTER_H - 1));
        x
    }

    /// The open USB panel, if any.
    pub(super) fn draw_usb_panel(&mut self) {
        self.usb.buttons.clear();
        let Some(which) = self.usb.panel else { return };
        let device = self.device_on_usb().unwrap_or_else(|| self.usb_exposes());
        let (heading, line, line_colour, buttons): (String, String, u8, Vec<(&str, &str, Button)>) = match which {
            Panel::Popup => {
                let (h, l) = match &self.usb.view {
                    Some(v) => (v.heading().to_string(), v.line().to_string()),
                    None => ("USB connecting…".to_string(), String::new()),
                };
                (h, l, palette::FG_MUTED, vec![("×", "Done", Button::Open)])
            }
            Panel::StopConfirm => (
                "Stop USB mode?".to_string(),
                format!("Eject {device} on the computer first."),
                palette::FG,
                vec![("×", "Stop", Button::Open), ("○", "Keep running", Button::Back)],
            ),
        };
        let note = if which == Panel::Popup { self.usb_note() } else { None };
        let body_h = PAD_Y + HEADING_H + if line.is_empty() { 0 } else { 4 + LINE_H } + if note.is_some() { 4 + LINE_H } else { 0 } + PAD_Y;
        let h = 2 + body_h + 1 + FOOTER_ROW_H;
        let panel = Rect::new((vitdirstat_core::layout::SCREEN_W as i32 - POPUP_W) / 2, (vitdirstat_core::layout::SCREEN_H as i32 - h) / 2, POPUP_W, h);
        self.panel = Some(panel);
        self.fill(panel, palette::BORDER);
        self.fill(Rect::new(panel.x + 1, panel.y + 1, panel.w - 2, panel.h - 2), palette::BG);
        let x = panel.x + 1 + PAD_X;
        let w = panel.w - 2 - 2 * PAD_X;
        let mut top = panel.y + 1 + PAD_Y;
        let heading = self.truncate(&heading, HEADING.bold(), w);
        let y = self.baseline(top, HEADING_H as f32, HEADING.bold());
        self.text(x, y, &heading, HEADING.bold(), palette::FG);
        top += HEADING_H;
        if !line.is_empty() {
            top += 4;
            let (line, fitted) = self.fit(&line, META, w);
            let y = self.baseline(top, LINE_H as f32, META);
            self.text(x, y, &line, fitted, line_colour);
            top += LINE_H;
        }
        if let Some(note) = note {
            top += 4;
            let (note, fitted) = self.fit(note, META, w);
            let y = self.baseline(top, LINE_H as f32, META);
            self.text(x, y, &note, fitted, palette::FG_MUTED);
        }
        let rule = panel.y + 1 + body_h;
        self.fill(Rect::new(panel.x + 1, rule, panel.w - 2, 1), palette::BORDER);
        let y = self.baseline(rule + 1 + 12, LINE_H as f32, META);
        let mut bx = x;
        for (glyph, label, button) in buttons {
            let start = bx;
            let after_glyph = if glyph == "○" {
                self.ring(bx + 5, y - 6, 5);
                bx + 11
            } else {
                self.text(bx, y, glyph, META.bold(), palette::FG)
            };
            let end = self.text(after_glyph + 6, y, label, META, palette::FG_MUTED);
            self.usb.buttons.push((Rect::new(start - 8, rule + 1, end - start + 16, FOOTER_ROW_H), button));
            bx = end + 16;
        }
        self.dirty = true;
    }

    /// The trace's `usb=` value: off, connecting, connected or failed, the
    /// open panel and the popup's two lines.
    pub(super) fn usb_trace(&self) -> String {
        let state = match (&self.usb.view, self.usb.is_starting) {
            // Not "starting": the device tests find each launch by that word.
            (_, true) => "connecting",
            (None, false) => "off",
            (Some(v), _) => match v.phase {
                Phase::Starting(_) => "connecting",
                Phase::Connected => "connected",
                Phase::Failed(_) => "failed",
            },
        };
        let panel = match self.usb.panel {
            None => "none",
            Some(Panel::Popup) => "popup",
            Some(Panel::StopConfirm) => "stop",
        };
        let (heading, line) = match &self.usb.view {
            Some(v) => (v.heading(), v.line().to_string()),
            None if self.usb.is_starting => ("USB connecting…", String::new()),
            None => ("", String::new()),
        };
        let footer = self.usb.footer.map_or("none".to_string(), |r| format!("{},{}", r.x + r.w / 2, r.y + r.h / 2));
        let note = self.usb_note().unwrap_or_default();
        format!("usb={state} usbpanel={panel} usbheading={heading:?} usbline={line:?} usbnote={note:?} usbfooter={footer}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::font::NoFont;
    use vitdirstat_core::Tree;

    fn app(supported: bool) -> (App, Tree) {
        let tree = Tree::new("ux0:", 32 * 1024);
        let mut app = App::new(&tree, Box::new(NoFont));
        app.set_tabs(vec!["ux0".into(), "uma0".into(), "All".into()], 0);
        app.set_usb_support(supported);
        app.usb.enabled = supported;
        app.settings.register(EXPOSES);
        (app, tree)
    }

    fn view(phase: Phase) -> Option<View> {
        Some(View { device: "ux0".into(), phase })
    }

    /// START, then ↑↑: ↑ wraps to Settings, the last row, and USB is
    /// just above it.
    fn to_usb_row(app: &mut App, tree: &Tree) {
        app.press(Button::Start, tree);
        app.press(Button::Up, tree);
        app.press(Button::Up, tree);
    }

    #[test]
    fn the_usb_row_shows_only_where_usb_is_supported() {
        let (app, tree) = app(false);
        assert!(!app.menu_items(&tree).contains(&MenuItem::Usb));
        let (app, tree) = app_supported();
        let items = app.menu_items(&tree);
        assert_eq!(items[items.len() - 3..], [MenuItem::Tailnet, MenuItem::Usb, MenuItem::Settings]);
    }

    fn app_supported() -> (App, Tree) {
        app(true)
    }

    #[test]
    fn starting_opens_the_popup_on_connecting_at_once() {
        let (mut app, tree) = app(true);
        to_usb_row(&mut app, &tree);
        app.press(Button::Open, &tree);
        assert_eq!(app.take_actions(), [Action::UsbStart]);
        assert_eq!(app.usb.panel, Some(Panel::Popup));
        assert!(app.usb_trace().contains("usb=connecting usbpanel=popup usbheading=\"USB connecting…\""));
        // The session hasn't reported yet: still connecting.
        assert!(!app.set_usb(None));
        assert!(app.usb.is_on());
        assert!(app.set_usb(view(Phase::Starting("Loading kernel module…".into()))));
        assert!(app.usb_trace().contains("usbline=\"Loading kernel module…\""));
    }

    #[test]
    fn cross_closes_the_popup_and_the_mode_keeps_running() {
        let (mut app, tree) = app(true);
        to_usb_row(&mut app, &tree);
        app.press(Button::Open, &tree);
        app.set_usb(view(Phase::Connected));
        app.take_actions();
        app.press(Button::Open, &tree);
        assert_eq!(app.usb.panel, None);
        assert!(app.take_actions().is_empty());
        assert!(app.usb.is_on());
    }

    #[test]
    fn the_stop_confirm_stops_or_keeps_running() {
        let (mut app, tree) = app(true);
        app.set_usb(view(Phase::Connected));
        to_usb_row(&mut app, &tree);
        app.press(Button::Open, &tree);
        assert_eq!(app.usb.panel, Some(Panel::StopConfirm));
        app.press(Button::Back, &tree);
        assert_eq!(app.usb.panel, None);
        assert!(app.take_actions().is_empty());
        to_usb_row(&mut app, &tree);
        app.press(Button::Open, &tree);
        app.press(Button::Open, &tree);
        assert_eq!(app.take_actions(), [Action::UsbStop]);
        assert_eq!(app.usb.panel, None);
    }

    #[test]
    fn a_failed_start_is_forgotten_when_its_popup_closes() {
        let (mut app, tree) = app(true);
        to_usb_row(&mut app, &tree);
        app.press(Button::Open, &tree);
        app.take_actions();
        app.set_usb(view(Phase::Failed("Another app has a file open.".into())));
        assert!(app.usb_trace().contains("usb=failed"));
        assert!(app.usb_trace().contains("usbheading=\"USB mode didn't start\""));
        assert!(!app.usb.is_on());
        app.press(Button::Back, &tree);
        assert_eq!(app.take_actions(), [Action::UsbDismiss]);
        assert!(app.usb_trace().starts_with("usb=off"));
    }

    #[test]
    fn export_and_rescan_are_blocked_while_ux0_is_on_usb() {
        let (mut app, tree) = app(true);
        app.set_usb(view(Phase::Connected));
        assert_eq!(app.usb_blocks(MenuItem::Export).as_deref(), Some("ux0 is connected over USB."));
        assert!(app.usb_blocks(MenuItem::Rescan).is_some());
        assert_eq!(app.usb_blocks(MenuItem::Device), None);
        // START, ↑↑ to USB, ↑↑↑ past Tailnet and FTP to Export, ×: a toast, no export.
        to_usb_row(&mut app, &tree);
        for _ in 0..3 {
            app.press(Button::Up, &tree);
        }
        app.press(Button::Open, &tree);
        assert_eq!(app.toast.as_deref(), Some("ux0 is connected over USB."));
        assert_eq!(app.take_actions(), [Action::Toast]);
        // Another device's tab rescans as usual.
        app.set_tabs(vec!["ux0".into(), "uma0".into(), "All".into()], 1);
        assert_eq!(app.usb_blocks(MenuItem::Rescan), None);
        app.set_tabs(vec!["ux0".into(), "uma0".into(), "All".into()], 2);
        assert!(app.usb_blocks(MenuItem::Rescan).is_some());
    }

    #[test]
    fn a_tap_on_the_footer_item_reopens_the_popup() {
        let (mut app, tree) = app(true);
        app.set_usb(view(Phase::Connected));
        app.relayout(&tree, crate::app::Status::default());
        let r = app.usb.footer.expect("the footer item is drawn");
        assert!(app.tap(r.x + r.w / 2, r.y + r.h / 2, &tree));
        assert_eq!(app.usb.panel, Some(Panel::Popup));
        // Outside the popup closes it.
        assert!(app.tap(10, 100, &tree));
        assert_eq!(app.usb.panel, None);
        assert!(app.usb.is_on());
    }

    #[test]
    fn usb_exposes_is_a_connections_row_that_waits_while_usb_runs() {
        let (mut app, _) = app(true);
        assert_eq!(app.usb_exposes(), "ux0");
        assert!(app.settings.rows().iter().any(|r| r.key == EXPOSES_KEY && r.section == Section::Connections));
        app.confirm_usb_exposes("uma0");
        assert_eq!(app.usb_exposes(), "uma0");
        app.set_usb(view(Phase::Connected));
        app.confirm_usb_exposes("imc0");
        assert_eq!(app.usb_exposes(), "uma0");
        assert_eq!(app.toast.as_deref(), Some("Stop USB mode first."));
    }

    #[test]
    fn every_choice_is_a_device_usb_can_expose() {
        for c in EXPOSES.choices {
            assert!(crate::usb::devices::find(c.value).is_some(), "{}", c.value);
        }
    }

    #[test]
    fn a_test_build_says_so_in_the_popup_the_menu_row_and_the_trace() {
        let (mut app, tree) = app_supported();
        app.usb.test_build = true;
        let note = "In this test build, the computer won't see the card.";
        assert_eq!(crate::usb::stub::NOTE, note);
        // The Start menu row carries the note under its label.
        let (_, global) = app.menu_rows(&tree);
        let row = global.iter().find(|r| r.item == MenuItem::Usb).unwrap();
        assert_eq!(row.note.as_deref(), Some(note));
        assert!(!row.disabled, "the row still starts the stub");
        // Every popup state shows it under the step line, and the trace has it.
        app.toggle_usb();
        for phase in [Phase::Starting("Unmounting ux0…".into()), Phase::Connected, Phase::Failed("No computer answered, so check the cable.".into())] {
            app.set_usb(view(phase));
            app.draw_usb_panel();
            assert!(app.usb_trace().contains(&format!("usbnote={note:?}")), "{}", app.usb_trace());
        }
        let with_note = app.panel.unwrap().h;
        app.usb.test_build = false;
        app.draw_usb_panel();
        assert_eq!(app.panel.unwrap().h, with_note - 4 - LINE_H, "the note takes one more line");
    }

    #[test]
    #[cfg(not(feature = "usb-stub"))]
    fn a_real_build_has_no_note() {
        let (mut app, tree) = app_supported();
        assert_eq!(app.usb_note(), None);
        let (_, global) = app.menu_rows(&tree);
        assert_eq!(global.iter().find(|r| r.item == MenuItem::Usb).unwrap().note, None);
        app.toggle_usb();
        assert!(app.usb_trace().contains("usbnote=\"\""), "{}", app.usb_trace());
    }

    /// The other build of the same check: with the usb-stub feature, the
    /// app sets the note itself, nothing in the test sets it.
    #[test]
    #[cfg(feature = "usb-stub")]
    fn a_stub_build_has_the_note_without_being_told() {
        let (mut app, tree) = app_supported();
        let note = crate::usb::stub::NOTE;
        assert_eq!(app.usb_note(), Some(note));
        let (_, global) = app.menu_rows(&tree);
        assert_eq!(global.iter().find(|r| r.item == MenuItem::Usb).unwrap().note.as_deref(), Some(note));
        app.toggle_usb();
        assert!(app.usb_trace().contains(&format!("usbnote={note:?}")), "{}", app.usb_trace());
    }
}
