//! The Tailnet MCP screens, as the mockup's `TailnetSetup.svelte`,
//! `TailnetManage.svelte`, `Ask.svelte` and `LinkCode.svelte` draw them,
//! and the two Settings rows that open them. The app only asks: the jobs in
//! [`crate::tailnet::flow`] do the work and answer with events.

use qrcodegen::{QrCode, QrCodeEcc};
use vitdirstat_core::text::{HEADING, META};
use vitdirstat_core::{Rect, format, palette};

use super::connect::{self, Via};
use super::modal::{Block, RowSpec, of};
use super::{Action, App, Button, SCREEN_H};
use crate::settings::{Choice, Row, Section, Settings};
use crate::tailnet::flow::{BACKGROUND, Event, Job};
use crate::tailnet::release::{self, Release};
use crate::tailnet::{Link, Seen};

const MCP_KEY: &str = "tailnet_mcp";
const COMPANION_KEY: &str = "tailnet_companion";
/// The heading, link, hints and padding above and below a code.
const CODE_CHROME: i32 = 168;
const QUIET: i32 = 4;
const MODULE_PX: i32 = 6;
const HINTS_H: i32 = 1 + 12 + 23 + 12;
const PAD_X: i32 = 24;

/// What opened setup, and so what follows once the tailnet is up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Goal {
    Ftp,
    /// Signing in, from Settings.
    Settings,
    Update,
    /// Asks whether to share VitaCompanion.
    Companion,
    Share,
    /// VitaCompanion's setup page.
    Setup,
}

/// What the screens ask the frontend for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    Run { id: u64, job: Job },
    Cancel,
    RestartVita,
    /// "Not now" on this version.
    Skip(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Stage {
    Looking,
    Confirm(Release),
    Downloading(Release, u64),
    Installing,
    Starting,
    SignIn(String),
    Failed { title: &'static str, reason: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Ask {
    Share,
    SetupAgain(Option<&'static str>),
    Restart,
    Update(Release),
    SignOut,
    Remove,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Overlay {
    /// `retry` is what "Try again" runs.
    Setup { stage: Stage, goal: Goal, retry: Job },
    Manage { index: usize },
    Ask(Ask),
    Code { url: String, can_restart: bool },
    /// A job nobody can stop, under its name.
    Busy(&'static str),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Pick {
    Update,
    SignIn,
    SignOut,
    Remove,
}

#[derive(Default)]
pub struct Tailnet {
    pub seen: Seen,
    /// The version "Not now" was for.
    pub skipped: Option<String>,
    overlays: Vec<Overlay>,
    /// The newest release, once the check at launch found one.
    latest: Option<Release>,
    /// The job the open screen waits for.
    job: u64,
    /// What the jobs at launch want to show, once no other screen is open.
    waiting: Vec<Event>,
    hits: Vec<(Rect, Button)>,
    rows: Vec<Rect>,
}

impl Tailnet {
    pub fn is_open(&self) -> bool {
        !self.overlays.is_empty()
    }

    /// The release to offer, when it's newer than the installed one.
    fn update(&self) -> Option<&Release> {
        let installed = self.seen.installed.as_ref().filter(|i| !i.is_too_new())?;
        self.latest.as_ref().filter(|r| installed.version().is_none_or(|v| release::is_newer(&r.version, v)))
    }

    fn needs_update(&self) -> bool {
        self.update().is_some() || self.seen.installed.as_ref().is_some_and(|i| i.is_too_old())
    }

    /// The open screen and the switch, for the log. It never holds the
    /// sign-in link.
    pub fn trace(&self) -> String {
        let flow = match self.overlays.last() {
            None => "none".into(),
            Some(Overlay::Setup { stage, .. }) => match stage {
                Stage::Looking => "looking".into(),
                Stage::Confirm(r) => format!("confirm:{}", r.version),
                Stage::Downloading(..) => "downloading".into(),
                Stage::Installing => "installing".into(),
                Stage::Starting => "connecting".into(),
                Stage::SignIn(_) => "code".into(),
                Stage::Failed { reason, .. } => format!("failed:{}", reason.replace(' ', "_")),
            },
            Some(Overlay::Manage { index }) => format!("manage:{:?}", self.picks()[*index].0),
            Some(Overlay::Ask(ask)) => match ask {
                Ask::Share => "ask:share".into(),
                Ask::SetupAgain(_) => "ask:setup".into(),
                Ask::Restart => "ask:restart".into(),
                Ask::Update(r) => format!("ask:update:{}", r.version),
                Ask::SignOut => "ask:signout".into(),
                Ask::Remove => "ask:remove".into(),
            },
            Some(Overlay::Code { url, can_restart }) => format!("page:{url}:{can_restart}"),
            Some(Overlay::Busy(_)) => "busy".into(),
        };
        format!("flow={flow} shared={} companion={}", self.seen.shared, self.seen.companion_running)
    }

    fn picks(&self) -> Vec<(Pick, String)> {
        let mut rows = Vec::new();
        if !self.seen.is_too_new() {
            if let Some(r) = self.update() {
                rows.push((Pick::Update, format!("Update to {}", r.version)));
            } else if self.needs_update() {
                rows.push((Pick::Update, "Update".into()));
            }
            rows.push(if self.seen.signed_in == Some(true) { (Pick::SignOut, "Sign out".into()) } else { (Pick::SignIn, "Sign in".into()) });
        }
        rows.push((Pick::Remove, "Remove".into()));
        rows
    }
}

/// The rows open screens, so there is nothing to step through or save.
const NO_CHOICE: &[Choice] = &[Choice::new("", "")];

const fn action_row(key: &'static str, label: &'static str) -> Row {
    Row { key, section: Section::Connections, label, hint: None, choices: NO_CHOICE, confirm: false }
}

pub fn register(settings: &mut Settings) {
    settings.register(action_row(MCP_KEY, "Tailnet MCP"));
    settings.register(action_row(COMPANION_KEY, "VitaCompanion over Tailnet"));
}

/// What a Settings row shows at the right, and whether it's muted. `None`
/// for a row that isn't one of these.
pub(super) fn row_value(app: &App, key: &str) -> Option<(String, bool)> {
    let t = &app.tailnet;
    let seen = &t.seen;
    let (value, is_muted) = match key {
        MCP_KEY if !seen.is_supported() => return Some((format!("Not on {}", seen.firmware_name()), true)),
        MCP_KEY if seen.installed.is_none() => ("Set up", false),
        MCP_KEY if seen.is_too_new() => ("Update VitDirStat first", false),
        MCP_KEY if t.needs_update() => ("Update", false),
        MCP_KEY => match seen.signed_in {
            Some(true) => ("Signed in", false),
            Some(false) => ("Signed out", false),
            None => ("Installed", false),
        },
        COMPANION_KEY if seen.shared && seen.link.is_some() => ("On", false),
        COMPANION_KEY if seen.shared => ("Not running", false),
        COMPANION_KEY if seen.companion_running => ("Off", true),
        COMPANION_KEY => ("Set up", false),
        _ => return None,
    };
    Some((value.into(), is_muted))
}

/// × on one of the Settings rows. Returns whether `key` is one of them.
pub(super) fn press_row(app: &mut App, key: &str) -> bool {
    match key {
        MCP_KEY if !app.tailnet.seen.is_supported() => {}
        MCP_KEY if app.tailnet.seen.installed.is_some() => app.tailnet.overlays.push(Overlay::Manage { index: 0 }),
        MCP_KEY => open_or_say(app, Goal::Settings),
        COMPANION_KEY if app.tailnet.seen.is_too_new() => app.say(TOO_NEW),
        COMPANION_KEY if app.tailnet.seen.shared && app.tailnet.seen.link.is_some() => run(app, Job::Share(false)),
        COMPANION_KEY if app.tailnet.seen.shared => open_or_say(app, Goal::Share),
        COMPANION_KEY => {
            let goal = if app.tailnet.seen.companion_running { Goal::Companion } else { Goal::Setup };
            open_or_say(app, goal);
        }
        _ => return false,
    }
    true
}

const TOO_NEW: &str = "Update VitDirStat first.";

/// Why nothing can start now, as the line under the menu row says.
pub(super) fn blocked(app: &App) -> Option<String> {
    let seen = &app.tailnet.seen;
    let why = if crate::usb::lock::device().is_some() {
        "Tailnet can't run while USB mode does."
    } else if !seen.is_supported() {
        return Some(format!("Not on firmware {}.", seen.firmware_name()));
    } else if seen.is_too_new() {
        TOO_NEW
    } else if !app.connect.wifi {
        "Wi-Fi is off."
    } else if seen.link == Some(Link::Offline) {
        "Tailnet offline."
    } else {
        return None;
    };
    Some(why.into())
}

fn open_or_say(app: &mut App, goal: Goal) {
    match blocked(app) {
        Some(why) => app.say(&why),
        None => open(app, goal),
    }
}

/// Opens setup at the first step this Vita still needs.
pub(super) fn open(app: &mut App, goal: Goal) {
    let is_usable = app.tailnet.seen.installed.as_ref().is_some_and(|i| !i.is_too_old());
    begin(app, goal, if is_usable { Job::Open } else { Job::Look });
}

/// Shows setup at `job`'s stage and runs it.
fn begin(app: &mut App, goal: Goal, job: Job) {
    let stage = match &job {
        Job::Look => Stage::Looking,
        Job::Install { release, .. } => Stage::Downloading(release.clone(), 0),
        _ => Stage::Starting,
    };
    app.tailnet.overlays.push(match job {
        Job::SignOut => Overlay::Busy("Signing out…"),
        Job::Remove => Overlay::Busy("Removing Tailnet MCP…"),
        _ => Overlay::Setup { stage, goal, retry: job.clone() },
    });
    run(app, job);
}

fn run(app: &mut App, job: Job) {
    app.tailnet.job += 1;
    let id = app.tailnet.job;
    app.actions.push(Action::Tailnet(Request::Run { id, job }));
}

fn run_quietly(app: &mut App, job: Job) {
    app.actions.push(Action::Tailnet(Request::Run { id: BACKGROUND, job }));
}

fn install(app: &mut App, goal: Goal, release: Release) {
    let open = goal != Goal::Update;
    begin(app, goal, Job::Install { release, open });
}

/// Takes the progress screen of the job that just ended away.
fn end_progress(app: &mut App) {
    if matches!(app.tailnet.overlays.last(), Some(Overlay::Setup { .. } | Overlay::Busy(_))) {
        app.tailnet.overlays.pop();
    }
}

#[cfg_attr(not(target_os = "vita"), allow(dead_code))]
impl App {
    pub fn set_firmware(&mut self, version: u32) {
        self.tailnet.seen.firmware = version;
        if !self.tailnet.seen.is_supported() {
            self.settings.unregister(COMPANION_KEY);
        }
    }

    /// What a job said. Returns true when the screen changed.
    pub fn tailnet_event(&mut self, id: u64, event: Event) -> bool {
        if id == BACKGROUND {
            if let Event::Newer(release) = &event {
                let is_skipped = self.tailnet.skipped.as_ref().is_some_and(|v| !release::is_newer(&release.version, v));
                self.tailnet.latest = Some(release.clone());
                if is_skipped {
                    return self.settings.is_open;
                }
            }
            self.tailnet.waiting.push(event);
            return false;
        }
        if id != self.tailnet.job {
            return false;
        }
        self.show_event(event)
    }

    /// Shows what the jobs at launch found, once no other screen is open.
    pub fn tailnet_tick(&mut self) -> bool {
        if self.tailnet.waiting.is_empty() || self.has_panel() || self.settings.is_open || self.tailnet.is_open() || self.viewers.is_open() {
            return false;
        }
        let event = self.tailnet.waiting.remove(0);
        self.show_event(event)
    }

    fn show_event(&mut self, event: Event) -> bool {
        if let Some(Overlay::Setup { stage, retry, .. }) = self.tailnet.overlays.last_mut() {
            let next = match &event {
                Event::Found(r) => Some(Stage::Confirm(r.clone())),
                Event::Downloading(now) => {
                    let Stage::Downloading(release, done) = stage else { return false };
                    // a redraw of the whole screen for each block would slow the download
                    let step = |n: u64| n * 25 / release.size.max(1);
                    let is_seen = step(*now) != step(*done);
                    if is_seen {
                        *done = *now;
                    }
                    return is_seen;
                }
                Event::Installing => Some(Stage::Installing),
                Event::Installed => {
                    *retry = Job::Open;
                    return false;
                }
                Event::Starting => Some(Stage::Starting),
                Event::SignIn(url) => Some(Stage::SignIn(url.clone())),
                Event::Failed { title, reason } => Some(Stage::Failed { title, reason: reason.clone() }),
                _ => None,
            };
            if let Some(next) = next {
                *stage = next;
                return true;
            }
        }
        match event {
            Event::Ready => self.tailnet_ready(),
            Event::Updated => {
                end_progress(self);
                self.say("Tailnet MCP is up to date.");
            }
            Event::Shared(on) => {
                self.tailnet.seen.shared = on;
                end_progress(self);
            }
            Event::SetupPage { url, can_restart } => {
                end_progress(self);
                self.tailnet.overlays.push(Overlay::Code { url, can_restart });
            }
            Event::AskShare => {
                end_progress(self);
                self.tailnet.overlays.push(Overlay::Ask(Ask::Share));
            }
            Event::SetupAgain(why) => self.tailnet.overlays.push(Overlay::Ask(Ask::SetupAgain(why))),
            Event::AskRestart => self.tailnet.overlays.push(Overlay::Ask(Ask::Restart)),
            Event::RestartNow => self.actions.push(Action::Tailnet(Request::RestartVita)),
            Event::Newer(release) => self.tailnet.overlays.push(Overlay::Ask(Ask::Update(release))),
            Event::Removed => {
                self.tailnet.overlays.clear();
                (self.tailnet.latest, self.tailnet.skipped) = (None, None);
                self.say("Tailnet MCP removed.");
            }
            Event::Say(line) => {
                end_progress(self);
                self.say(line);
            }
            Event::Failed { title, reason } => {
                let retry = match self.tailnet.overlays.pop() {
                    Some(Overlay::Busy("Signing out…")) => Job::SignOut,
                    Some(Overlay::Busy(_)) => Job::Remove,
                    other => {
                        self.tailnet.overlays.extend(other);
                        self.say(title);
                        return true;
                    }
                };
                self.tailnet.overlays.push(Overlay::Setup { stage: Stage::Failed { title, reason }, goal: Goal::Settings, retry });
            }
            _ => return false,
        }
        true
    }

    fn tailnet_ready(&mut self) {
        let Some(Overlay::Setup { goal, .. }) = self.tailnet.overlays.last() else { return };
        match *goal {
            Goal::Ftp => {
                self.tailnet.overlays.clear();
                // the forward counts as a user of its own within the minute
                run_quietly(self, Job::Leave);
                connect::start(self, Via::Tailnet);
            }
            Goal::Settings | Goal::Update => {
                self.tailnet.overlays.pop();
                run_quietly(self, Job::Leave);
            }
            Goal::Companion => {
                self.tailnet.overlays.pop();
                self.tailnet.overlays.push(Overlay::Ask(Ask::Share));
            }
            Goal::Share => run(self, Job::Share(true)),
            Goal::Setup => run(self, Job::Setup),
        }
    }
}

pub(super) fn press(app: &mut App, button: Button) -> bool {
    let Some(top) = app.tailnet.overlays.last().cloned() else { return false };
    let (is_yes, is_no) = (button == Button::Open, matches!(button, Button::Back | Button::Start));
    match top {
        Overlay::Busy(_) | Overlay::Setup { stage: Stage::Installing, .. } => return false,
        Overlay::Setup { stage, goal, retry } => {
            if is_no {
                app.tailnet.overlays.pop();
                // whatever the job still says is for a closed screen
                app.tailnet.job += 1;
                app.actions.push(Action::Tailnet(Request::Cancel));
                return true;
            }
            match stage {
                Stage::Confirm(release) if is_yes => {
                    app.tailnet.overlays.pop();
                    install(app, goal, release);
                }
                Stage::Failed { .. } if is_yes => {
                    app.tailnet.overlays.pop();
                    begin(app, goal, retry);
                }
                _ => return false,
            }
        }
        Overlay::Manage { index } => {
            let n = app.tailnet.picks().len();
            let to = match button {
                Button::Up => index.saturating_sub(1),
                Button::Down => (index + 1).min(n - 1),
                Button::Open => {
                    pick(app, index.min(n - 1));
                    return true;
                }
                _ if is_no => {
                    app.tailnet.overlays.pop();
                    return true;
                }
                _ => return false,
            };
            app.tailnet.overlays.pop();
            app.tailnet.overlays.push(Overlay::Manage { index: to });
        }
        Overlay::Ask(ask) if is_yes => {
            app.tailnet.overlays.pop();
            answer(app, ask);
        }
        Overlay::Ask(ask) if is_no => {
            app.tailnet.overlays.pop();
            match ask {
                Ask::Share | Ask::SetupAgain(_) => run_quietly(app, Job::EndSetup),
                Ask::Update(r) => {
                    app.tailnet.skipped = Some(r.version.clone());
                    app.actions.push(Action::Tailnet(Request::Skip(r.version)));
                }
                _ => {}
            }
        }
        Overlay::Code { can_restart: true, .. } if is_yes => run(app, Job::CheckRestart),
        Overlay::Code { .. } if is_no => {
            app.tailnet.overlays.pop();
            app.tailnet.job += 1;
            run_quietly(app, Job::EndSetup);
        }
        _ => return false,
    }
    true
}

/// × on the question `ask`.
fn answer(app: &mut App, ask: Ask) {
    let stop_ftp = |app: &mut App| {
        if app.connect.ftp.as_ref().is_some_and(|f| f.via == Via::Tailnet) {
            app.actions.push(Action::Connect(connect::Request::StopFtp));
        }
    };
    match ask {
        Ask::Share => open_or_say(app, Goal::Share),
        Ask::SetupAgain(_) => open_or_say(app, Goal::Setup),
        Ask::Restart => run(app, Job::Restart),
        Ask::Update(release) => match blocked(app) {
            Some(why) => app.say(&why),
            None => install(app, Goal::Update, release),
        },
        Ask::SignOut => {
            stop_ftp(app);
            begin(app, Goal::Settings, Job::SignOut);
        }
        Ask::Remove => {
            stop_ftp(app);
            begin(app, Goal::Settings, Job::Remove);
        }
    }
}

/// × on a row of the Tailnet MCP menu.
fn pick(app: &mut App, index: usize) {
    let (pick, _) = app.tailnet.picks().swap_remove(index);
    if pick == Pick::Remove {
        app.tailnet.overlays.push(Overlay::Ask(Ask::Remove));
        return;
    }
    if let Some(why) = blocked(app) {
        app.say(&why);
        return;
    }
    if pick == Pick::SignOut {
        app.tailnet.overlays.push(Overlay::Ask(Ask::SignOut));
        return;
    }
    if app.connect.ftp.as_ref().is_some_and(|f| f.via == Via::Tailnet) {
        app.say("Stop FTP over Tailnet first.");
        return;
    }
    app.tailnet.overlays.pop();
    match app.tailnet.update().cloned() {
        Some(release) if pick == Pick::Update => {
            let stage = Stage::Confirm(release);
            app.tailnet.overlays.push(Overlay::Setup { stage, goal: Goal::Update, retry: Job::Look });
        }
        _ if pick == Pick::Update => open(app, Goal::Update),
        _ => open(app, Goal::Settings),
    }
}

/// A tap: a hint presses its button, a menu row runs, and outside the panel
/// is ○.
pub(super) fn tap(app: &mut App, x: i32, y: i32) -> bool {
    if let Some(&(_, button)) = app.tailnet.hits.iter().find(|(r, _)| r.contains(x, y)) {
        return press(app, button);
    }
    if let Some(i) = app.tailnet.rows.iter().position(|r| r.contains(x, y)) {
        app.tailnet.overlays.pop();
        app.tailnet.overlays.push(Overlay::Manage { index: i });
        return press(app, Button::Open);
    }
    if app.panel.is_some_and(|p| p.contains(x, y)) {
        return false;
    }
    press(app, Button::Back)
}

pub(super) fn draw(app: &mut App) {
    let Some(top) = app.tailnet.overlays.last().cloned() else { return };
    app.tailnet.hits.clear();
    app.tailnet.rows.clear();
    let heading = |title: &str, line: Option<String>| Block::Heading { title: title.into(), line };
    let info = |label: &str, value: String| Block::Info { label: label.into(), value };
    let verb = if app.tailnet.seen.installed.is_some() { "Update" } else { "Install" };
    let cancel = vec![("○", "Cancel")];
    let (mut blocks, hints) = match top {
        Overlay::Setup { stage: Stage::SignIn(url), .. } => {
            return draw_code(app, "Sign in to Tailscale", &url, &cancel);
        }
        Overlay::Code { url, can_restart } => {
            return match can_restart {
                true => draw_code(app, "Set up VitaCompanion", &url, &[("×", "Restart Vita"), ("○", "Cancel")]),
                false => draw_code(app, "Connect a computer", &url, &[("○", "Close")]),
            };
        }
        Overlay::Setup { stage, .. } => match stage {
            Stage::Looking => (vec![heading("Looking for Tailnet MCP…", None)], cancel),
            Stage::Confirm(r) => (
                vec![
                    heading(&format!("{verb} Tailnet MCP?"), None),
                    info("Version", format!("{}, experimental", r.version)),
                    info("Download", format::size(r.size)),
                    Block::Gap(16),
                ],
                vec![("×", verb), ("○", "Cancel")],
            ),
            Stage::Downloading(r, done) => (
                vec![
                    heading("Downloading Tailnet MCP", None),
                    Block::Progress { share: done as f64 / r.size.max(1) as f64, line: format!("Version {}, {}", r.version, of(done, r.size)) },
                    Block::Gap(8),
                ],
                cancel,
            ),
            Stage::Installing => (vec![heading("Installing Tailnet MCP…", None)], Vec::new()),
            Stage::Starting | Stage::SignIn(_) => (vec![heading("Connecting to Tailscale…", None)], cancel),
            Stage::Failed { title, reason } => (vec![heading(title, Some(reason))], vec![("×", "Try again"), ("○", "Cancel")]),
        },
        Overlay::Busy(title) => (vec![heading(title, None)], Vec::new()),
        Overlay::Ask(ask) => {
            let (title, note, yes, no) = match &ask {
                Ask::Share => (
                    "Share VitaCompanion over Tailnet?",
                    Some("Your tailnet can then control this Vita without a password.".to_string()),
                    "Share",
                    "Cancel",
                ),
                Ask::SetupAgain(why) => ("VitaCompanion isn't running", why.map(String::from), "Open setup", "Cancel"),
                Ask::Restart => (
                    "Restart the Vita?",
                    Some("If it gets stuck starting, turn it off and hold L as it starts.".into()),
                    "Restart",
                    "Cancel",
                ),
                Ask::Update(r) => ("New version available, update?", Some(format!("Tailnet MCP {}", r.version)), "Update", "Not now"),
                Ask::SignOut => ("Sign out of Tailscale?", None, "Sign out", "Cancel"),
                Ask::Remove => ("Remove Tailnet MCP?", None, "Remove", "Cancel"),
            };
            (vec![heading(title, note)], vec![("×", yes), ("○", no)])
        }
        Overlay::Manage { index } => {
            let version = app.tailnet.seen.installed.as_ref().and_then(|i| i.version()).unwrap_or_default();
            let title = format!("Tailnet MCP {version}");
            let name = app.tailnet.seen.name.clone().filter(|_| app.tailnet.seen.is_up());
            let mut blocks = vec![heading(title.trim_end(), name)];
            let rows = app.tailnet.picks();
            blocks.extend(rows.into_iter().enumerate().map(|(i, (_, label))| {
                Block::Row(RowSpec { focused: i == index, rule: i == 0, ..RowSpec::new(label) })
            }));
            (blocks, vec![("×", "Select"), ("○", "Close")])
        }
    };
    let has_hints = !hints.is_empty();
    if has_hints {
        blocks.push(Block::Footer(hints.iter().map(|(g, l)| (g.to_string(), l.to_string())).collect()));
    } else {
        blocks.push(Block::Gap(4));
    }
    let rects = app.modal(&blocks);
    app.tailnet.rows = blocks.iter().zip(&rects).filter(|(b, _)| matches!(b, Block::Row(_))).map(|(_, r)| *r).collect();
    if has_hints {
        app.tailnet.hits = app.ops.hint_rects.iter().copied().zip(hints.iter().map(|(g, _)| button_of(g))).collect();
    }
}

fn button_of(glyph: &str) -> Button {
    if glyph == "×" { Button::Open } else { Button::Back }
}

/// The square box with a code: its heading, the code and the link centred,
/// and the hints at the left.
fn draw_code(app: &mut App, title: &str, url: &str, hints: &[(&str, &str)]) {
    let Ok(code) = QrCode::encode_text(url, QrCodeEcc::Medium) else { return };
    let modules = code.size() + 2 * QUIET;
    let scale = MODULE_PX.min((SCREEN_H as i32 - CODE_CHROME) / modules);
    let code_px = modules * scale;
    let side = code_px + CODE_CHROME;
    let inside = connect::panel(app, side, side);
    let centre = inside.x + inside.w / 2;
    let mut top = inside.y + (inside.h - HINTS_H - (28 + 16 + code_px + 16 + 23)) / 2;

    let w = app.width(title, HEADING.bold());
    let y = app.baseline(top, 28.0, HEADING.bold());
    app.text(centre - w / 2, y, title, HEADING.bold(), palette::FG);
    top += 28 + 16;

    let left = centre - code_px / 2;
    app.fill(Rect::new(left, top, code_px, code_px), palette::FG);
    for row in 0..code.size() {
        for col in (0..code.size()).filter(|&col| code.get_module(col, row)) {
            app.fill(Rect::new(left + (col + QUIET) * scale, top + (row + QUIET) * scale, scale, scale), palette::BG);
        }
    }
    top += code_px + 16;

    let link = url.trim_start_matches("https://").trim_start_matches("http://");
    let (link, fitted) = app.fit(link, META, inside.w - 2 * PAD_X);
    let w = app.width(&link, fitted);
    let y = app.baseline(top, 23.0, META);
    app.text(centre - w / 2, y, &link, fitted, palette::FG);

    let bar = inside.bottom() - HINTS_H;
    app.fill(Rect::new(inside.x, bar, inside.w, 1), palette::BORDER);
    let y = app.baseline(bar + 1 + 12, 23.0, META);
    let spans = app.hints(inside.x + PAD_X, y, hints);
    app.tailnet.hits = spans
        .into_iter()
        .zip(hints)
        .map(|((from, to), (glyph, _))| (Rect::new(from - 8, bar + 1, to - from + 16, HINTS_H - 1), button_of(glyph)))
        .collect();
    app.dirty = true;
}

#[cfg(test)]
#[path = "tailnet_tests.rs"]
mod tests;
