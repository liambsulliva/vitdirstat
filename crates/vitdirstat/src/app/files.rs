//! Start menu rows for viewers, archives, installs and uninstalls, and the
//! one modal each of Extract here, Install and Uninstall runs in, as the
//! mockup's `ExtractHere.svelte`, `InstallConfirm.svelte` and
//! `Uninstall.svelte` draw it: the confirm, then a progress bar in the same
//! modal, then a toast when it worked or the reason in the modal when it
//! didn't. Extract to… goes through the file operations' destination
//! picker. Extract and Install run on the file operation worker, which
//! unpacks into staging and renames into place; Uninstall runs on the
//! frontend through the system's promoter.

use std::time::Instant;

use vitdirstat_core::fileop::{Choice, Job, Op, file_name, keep_both_name, parent, stem};
use vitdirstat_core::owner::{Title, TitleTable, attribute};
use vitdirstat_core::uninstall::{self, Row as UninstallRow};
use vitdirstat_core::viewer::Kind;
use vitdirstat_core::{NodeId, Tree, archive, format};

use super::menu::{MenuItem, Row};
use super::modal::{Block, Check, RowSpec};
use super::ops::Request as OpRequest;
use super::viewer::{self, Request};
use super::{Action, App, Button, find_path};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    Open,
    ShowSfo,
    ExtractHere,
    ExtractTo,
    Install,
    Uninstall,
}

/// What the install confirm shows, read from the package's param.sfo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstallInfo {
    pub title: String,
    pub title_id: String,
    pub version: String,
    pub package_bytes: u64,
    pub installed_bytes: u64,
    pub destination: String,
    /// The installed version this replaces, if the title is installed.
    pub replaces: Option<String>,
}

/// The save folders under `ux0:user/00/savedata`, with their sizes, kept
/// from the scan so the checklist can add the ones the title's param.sfo
/// names once it's read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaveDir {
    pub name: String,
    pub path: String,
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Confirm {
    /// Extract `src` into `<parent>/<stem>`; `unpacked` arrives once the
    /// frontend has read the archive's index. `replace` is the choice for
    /// a folder that's already there: false keeps both. `names` are what
    /// the folder held at the scan, and `into` the folder the job unpacks
    /// into, worked out as the engine does when × starts it.
    ExtractHere {
        src: String,
        unpacked: Option<Result<u64, String>>,
        free: u64,
        taken: bool,
        replace: bool,
        names: Vec<String>,
        into: Option<String>,
    },
    Install { src: String, info: Option<Result<InstallInfo, String>>, free: u64 },
    /// `index` is a row, or `rows.len()` for the hold bar. `name` is the
    /// title's, once its param.sfo is read.
    Uninstall { title_id: String, name: Option<String>, rows: Vec<UninstallRow>, index: usize, saves: Vec<SaveDir> },
}

/// Where the open modal is: the confirm, the job running in it, or the
/// reason it failed or stopped.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Stage {
    #[default]
    Confirm,
    /// Uninstall's step: 0 closing the app, 1 removing files, 2 LiveArea.
    Running { step: u8 },
    Failed(String),
}

impl Confirm {
    pub fn trace(&self) -> String {
        match self {
            Confirm::ExtractHere { unpacked, replace, taken, .. } => format!(
                "ExtractHere:{}{}",
                match unpacked {
                    None => "reading".into(),
                    Some(Ok(b)) => b.to_string(),
                    Some(Err(e)) => e.clone(),
                },
                if !taken {
                    ""
                } else if *replace {
                    " replace"
                } else {
                    " keepboth"
                }
            ),
            Confirm::Install { info, .. } => format!(
                "Install:{}",
                match info {
                    None => "reading".into(),
                    Some(Ok(i)) => i.title_id.clone(),
                    Some(Err(e)) => e.clone(),
                }
            ),
            Confirm::Uninstall { title_id, rows, index, .. } => {
                let ticked: Vec<&str> = rows.iter().filter(|r| r.checked).map(|r| r.label.as_str()).collect();
                format!("Uninstall:{title_id} index={index} ticked={}", ticked.join(","))
            }
        }
    }

    /// The name the headings use.
    fn name(&self) -> String {
        match self {
            Confirm::ExtractHere { src, .. } => file_name(src).to_string(),
            Confirm::Install { info: Some(Ok(i)), .. } if !i.title.is_empty() => i.title.clone(),
            Confirm::Install { src, .. } => file_name(src).to_string(),
            Confirm::Uninstall { title_id, name, .. } => name.clone().unwrap_or_else(|| title_id.clone()),
        }
    }
}

impl Stage {
    pub fn trace(&self) -> String {
        match self {
            Stage::Confirm => String::new(),
            Stage::Running { .. } => " running".into(),
            Stage::Failed(why) => format!(" failed:{why}"),
        }
    }
}

/// Where the open modal drew something a finger can press.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    /// Marks the footer while the blocks are built: what its first hint
    /// presses, or None when that hint cancels too. Drawing swaps it for
    /// one `Press` per hint.
    Footer(Option<Button>),
    /// A footer hint.
    Press(Button),
    /// The Keep both / Replace row.
    Choice,
    Row(usize),
    Hold,
}


/// Why nothing may read `path` right now, as the row's note.
fn read_block(path: &str) -> Option<String> {
    crate::usb::lock::check(path).err().map(|e| e.to_string())
}

/// `<folder>/sce_sys/param.sfo` and its size, when the scan saw one.
fn sfo_below(tree: &Tree, id: NodeId) -> Option<(String, u64)> {
    let path = format!("{}/sce_sys/param.sfo", tree.path(id));
    find_path(tree, &path).map(|s| (path, tree.node(s).size))
}

fn is_vpk(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".vpk")
}

/// An app folder ready to install: it has sce_sys/param.sfo and isn't
/// already in an app folder the system manages.
fn is_app_folder(tree: &Tree, id: NodeId) -> bool {
    let path = tree.path(id).to_ascii_lowercase();
    let installed = ["ux0:app/", "ur0:app/", "uma0:app/", "imc0:app/", "xmc0:app/", "grw0:app/", "ux0:patch/"]
        .iter()
        .any(|p| path.starts_with(p));
    !installed && sfo_below(tree, id).is_some()
}

/// VitDirStat's own title ID, which Uninstall never offers: the promoter
/// would remove the app that's running.
const OWN_TITLE: &str = "VDST00001";

/// The title an item belongs to, when that title is installed in
/// `ux0:app`, which Uninstall needs.
fn installed_title(tree: &Tree, path: &str, data: &[vitdirstat_core::rules::DataEntry]) -> Option<String> {
    let a = attribute(path, &TitleTable::default(), data)?;
    let id = a.title_id.filter(|id| !id.eq_ignore_ascii_case(OWN_TITLE))?;
    find_path(tree, &format!("ux0:app/{id}")).map(|_| id)
}

fn row(item: Item, label: impl Into<String>, why: Option<String>) -> Row {
    Row { item: MenuItem::Files(item), label: label.into(), disabled: why.is_some(), note: why }
}

/// The save folders on ux0, for the checklist.
fn save_dirs(tree: &Tree) -> Vec<SaveDir> {
    let Some(dir) = find_path(tree, "ux0:user/00/savedata") else { return Vec::new() };
    tree.children(dir)
        .filter(|&c| tree.node(c).is_dir())
        .map(|c| SaveDir { name: tree.name(c).to_string(), path: tree.path(c), size: tree.node(c).size })
        .collect()
}

impl App {
    pub(super) fn file_rows(&self, tree: &Tree, id: NodeId) -> Vec<Row> {
        let n = tree.node(id);
        let path = tree.path(id);
        let name = tree.name(id);
        let block = read_block(&path);
        let mut rows = Vec::new();
        if !n.is_dir() {
            rows.push(row(Item::Open, "Open", block.clone()));
        } else if sfo_below(tree, id).is_some() {
            rows.push(row(Item::ShowSfo, "Show param.sfo", block.clone()));
        }
        if !n.is_dir() && archive::is_archive_name(name) {
            let here = block.clone().or_else(|| {
                vitdirstat_core::fileop::device(&path)
                    .eq_ignore_ascii_case(vitdirstat_core::fileop::READ_ONLY_DEVICE)
                    .then(|| "ur0 is read-only, even in Expert mode.".to_string())
            });
            rows.push(row(Item::ExtractHere, "Extract here…", here));
            rows.push(row(Item::ExtractTo, "Extract to…", block.clone()));
        }
        if (!n.is_dir() && is_vpk(name)) || (n.is_dir() && is_app_folder(tree, id)) {
            rows.push(row(Item::Install, "Install", block.clone()));
        }
        if installed_title(tree, &path, self.rules.data_table()).is_some() {
            rows.push(row(Item::Uninstall, "Uninstall…", read_block("ux0:")));
        }
        rows
    }

    pub(super) fn run_file_item(&mut self, item: Item, tree: &Tree) {
        let Some(id) = self.target() else { return };
        let path = tree.path(id);
        if let Err(why) = crate::usb::lock::check(&path) {
            self.say(&why.to_string());
            return;
        }
        match item {
            Item::Open => {
                let kind = viewer::guess(tree.name(id));
                viewer::open(self, path, tree.node(id).size, kind);
            }
            Item::ShowSfo => {
                if let Some((sfo, size)) = sfo_below(tree, id) {
                    viewer::open(self, sfo, size, Kind::Sfo);
                }
            }
            Item::ExtractHere => {
                let folder = parent(&path).unwrap_or(&path).to_string();
                let into = vitdirstat_core::fileop::join(&folder, stem(file_name(&path)));
                let taken = find_path(tree, &into).is_some();
                let names = match find_path(tree, &folder) {
                    Some(f) if taken => tree.children(f).map(|c| tree.name(c).to_string()).collect(),
                    _ => Vec::new(),
                };
                let free = self.free_on(&path);
                self.open_modal(Confirm::ExtractHere {
                    src: path.clone(),
                    unpacked: None,
                    free,
                    taken,
                    replace: false,
                    names,
                    into: None,
                });
                self.actions.push(Action::View(Request::Measure { path }));
            }
            Item::ExtractTo => self.open_dest(Op::Extract, tree),
            Item::Install => {
                let free = self.free_on("ux0:");
                let size = tree.node(id).size;
                self.open_modal(Confirm::Install { src: path.clone(), info: None, free });
                self.actions.push(Action::View(Request::InstallInfo { path, size }));
            }
            Item::Uninstall => {
                let Some(title_id) = installed_title(tree, &path, self.rules.data_table()) else { return };
                let mut table = TitleTable::default();
                table.insert(Title {
                    id: title_id.clone(),
                    name: title_id.clone(),
                    kind: vitdirstat_core::owner::OwnerKind::Homebrew,
                    sfo_category: None,
                    save_dirs: vec![title_id.clone()],
                });
                let rows = uninstall::checklist(tree, &table, self.rules.data_table(), &title_id, self.options.metric);
                let rows = uninstall::reachable(rows, &self.access());
                let index = rows.len();
                let saves = save_dirs(tree);
                self.open_modal(Confirm::Uninstall { title_id: title_id.clone(), name: None, rows, index, saves });
                self.actions.push(Action::View(Request::UninstallInfo { title_id }));
            }
        }
    }

    fn open_modal(&mut self, c: Confirm) {
        self.viewers.confirm = Some(c);
        self.viewers.stage = Stage::Confirm;
        draw_confirm(self);
    }

    /// Free bytes on the device of `path`, from the card.
    fn free_on(&mut self, path: &str) -> u64 {
        let dev = vitdirstat_core::fileop::device(path).to_ascii_lowercase();
        self.ops.card.as_mut().map_or(0, |c| c.devices().into_iter().find(|d| d.device == dev).map_or(0, |d| d.free))
    }

    /// An Extract or Install job started from its modal ended. One that
    /// worked closes the modal with a toast; a failure or a stop stays in
    /// it with its reason.
    pub(super) fn modal_job_ended(&mut self, failed: Option<String>, stopped: bool) {
        let Some(c) = self.viewers.confirm.clone() else { return };
        let is_install = matches!(c, Confirm::Install { .. });
        let reason = if stopped {
            Some(if is_install { "Stopped before anything was installed." } else { "Stopped and removed the part already written." }.to_string())
        } else {
            failed
        };
        if let Some(why) = reason {
            self.viewers.stage = Stage::Failed(why);
            draw_confirm(self);
            return;
        }
        self.close_modal();
        match &c {
            Confirm::Install { .. } => self.say(&format!("Installed {}.", c.name())),
            Confirm::ExtractHere { src, into, .. } => {
                let name = into.clone().unwrap_or_else(|| stem(file_name(src)).to_string());
                let into = vitdirstat_core::fileop::join(parent(src).unwrap_or(src), &name);
                self.say(&format!("Extracted to {into}."));
            }
            Confirm::Uninstall { .. } => {}
        }
    }

    fn close_modal(&mut self) {
        self.viewers.confirm = None;
        self.viewers.stage = Stage::Confirm;
        self.viewers.hits.clear();
        self.panel = None;
        self.ops.hold = None;
    }

    /// Fills Uninstall's hold bar each frame and starts the uninstall once
    /// it's full. Returns true when the screen needs drawing again.
    pub fn tick_modal(&mut self) -> bool {
        if self.ops.hold.is_none() || !matches!(self.viewers.confirm, Some(Confirm::Uninstall { .. })) {
            return false;
        }
        if self.hold_share() < 1.0 {
            draw_confirm(self);
            return false;
        }
        self.ops.hold = None;
        let Some(Confirm::Uninstall { title_id, rows, .. }) = self.viewers.confirm.clone() else { return false };
        // The promoter removes the base app; the rest goes first, file by file.
        let paths: Vec<String> = rows.iter().filter(|r| r.checked && !r.locked).flat_map(|r| r.paths.clone()).collect();
        // The promoter would take these too, so they're set aside for it.
        let keep: Vec<String> = rows.iter().filter(|r| !r.checked).flat_map(|r| r.paths.clone()).collect();
        self.viewers.stage = Stage::Running { step: 0 };
        let expert = self.expert();
        self.actions.push(Action::View(Request::Uninstall { title_id, paths, keep, expert }));
        draw_confirm(self);
        true
    }
}

/// The frontend read the archive's index.
pub fn set_unpacked(app: &mut App, result: Result<u64, String>) {
    if let Some(Confirm::ExtractHere { unpacked, .. }) = app.viewers.confirm.as_mut() {
        *unpacked = Some(result);
        draw_confirm(app);
    }
}

pub fn set_install_info(app: &mut App, result: Result<InstallInfo, String>) {
    if let Some(Confirm::Install { info, .. }) = app.viewers.confirm.as_mut() {
        *info = Some(result);
        draw_confirm(app);
    }
}

/// The frontend read the title's param.sfo: its name for the heading, and
/// any save folders it names besides its title ID.
pub fn set_uninstall_title(app: &mut App, title: Option<Title>) {
    let Some(Confirm::Uninstall { name, rows, saves, index, .. }) = app.viewers.confirm.as_mut() else { return };
    let Some(title) = title else { return };
    *name = Some(title.name.clone());
    let extra: Vec<&SaveDir> = saves
        .iter()
        .filter(|s| title.save_dirs.iter().any(|d| d.eq_ignore_ascii_case(&s.name)))
        .filter(|s| !rows.iter().any(|r| r.paths.contains(&s.path)))
        .collect();
    if !extra.is_empty() {
        let at = match rows.iter().position(|r| r.label == "Saves") {
            Some(i) => i,
            None => {
                rows.push(UninstallRow {
                    label: "Saves".into(),
                    detail: String::new(),
                    size: 0,
                    paths: Vec::new(),
                    checked: false,
                    locked: false,
                    confidence: None,
                });
                rows.len() - 1
            }
        };
        let r = &mut rows[at];
        for s in extra {
            r.paths.push(s.path.clone());
            r.size += s.size;
        }
        r.detail = if r.paths.len() == 1 { r.paths[0].clone() } else { format!("{} folders", r.paths.len()) };
        if *index == rows.len() - 1 {
            *index = rows.len();
        }
    }
    draw_confirm(app);
}

/// The uninstall moved on to `step`.
pub fn set_uninstall_step(app: &mut App, step: u8) {
    if let Stage::Running { step: s } = &mut app.viewers.stage {
        *s = step;
        draw_confirm(app);
    }
}

/// The uninstall ended: a toast, or the reason in the modal. Either way
/// the folders it may have touched are scanned again, since a failure
/// can come after some of them are gone.
pub fn uninstall_ended(app: &mut App, result: Result<(), String>) {
    let Some(Confirm::Uninstall { rows, .. }) = app.viewers.confirm.clone() else { return };
    let name = app.viewers.confirm.as_ref().map(Confirm::name).unwrap_or_default();
    let gone: Vec<&UninstallRow> = rows.iter().filter(|r| r.checked).collect();
    let mut folders: Vec<String> =
        gone.iter().flat_map(|r| r.paths.iter()).map(|p| parent(p).unwrap_or(p).to_string()).collect();
    folders.sort();
    folders.dedup();
    app.ops.requests.push(OpRequest::Rescan(folders));
    match result {
        Err(why) => {
            app.viewers.stage = Stage::Failed(why);
            draw_confirm(app);
        }
        Ok(()) => {
            let freed: u64 = gone.iter().map(|r| r.size).sum();
            app.close_modal();
            app.say(&format!("Uninstalled {name} and freed {}.", format::size(freed)));
        }
    }
}

/// Whether × may start the job: the size is known and fits.
fn ready(c: &Confirm) -> bool {
    match c {
        Confirm::ExtractHere { unpacked: Some(Ok(b)), free, .. } => b <= free,
        Confirm::Install { info: Some(Ok(i)), free, .. } => i.installed_bytes <= *free,
        Confirm::Uninstall { .. } => true,
        _ => false,
    }
}

/// Buttons on the open modal. Returns true when the map needs drawing.
pub fn press_confirm(app: &mut App, button: Button) -> bool {
    let Some(c) = app.viewers.confirm.clone() else { return false };
    match app.viewers.stage.clone() {
        Stage::Failed(_) => {
            if matches!(button, Button::Open | Button::Back | Button::Start) {
                app.close_modal();
                return true;
            }
            false
        }
        Stage::Running { .. } => {
            // Extract and Install stop after the file in hand; Uninstall
            // runs to the end once the promoter has it.
            if button == Button::Back && !matches!(c, Confirm::Uninstall { .. }) {
                app.stop_job();
                draw_confirm(app);
            }
            false
        }
        Stage::Confirm => press_confirm_stage(app, c, button),
    }
}

fn press_confirm_stage(app: &mut App, c: Confirm, button: Button) -> bool {
    if matches!(button, Button::Back | Button::Start) {
        app.close_modal();
        // Reading a big compressed tar can take minutes; ○ ends it.
        app.actions.push(Action::View(Request::StopMeasure));
        return true;
    }
    if let Some(Confirm::Uninstall { rows, index, .. }) = app.viewers.confirm.as_mut() {
        match button {
            Button::Up => *index = index.saturating_sub(1),
            Button::Down => *index = (*index + 1).min(rows.len()),
            Button::Open if *index < rows.len() => {
                let r = &mut rows[*index];
                if !r.locked {
                    r.checked = !r.checked;
                }
            }
            Button::Open => app.ops.hold = Some(Instant::now()),
            _ => return false,
        }
        draw_confirm(app);
        return false;
    }
    match button {
        Button::Left | Button::Right => {
            if let Some(Confirm::ExtractHere { taken: true, replace, .. }) = app.viewers.confirm.as_mut() {
                *replace = !*replace;
                draw_confirm(app);
            }
            false
        }
        Button::Open if ready(&c) => {
            let job = match c {
                Confirm::ExtractHere { src, unpacked: Some(Ok(bytes)), taken, replace, names, .. } => {
                    let dest = parent(&src).unwrap_or(&src).to_string();
                    let folder = stem(file_name(&src)).to_string();
                    let mut job = Job::new(app.job_id(), Op::Extract, Some(dest.clone()), std::slice::from_ref(&src), app.now());
                    job.items[0].bytes = bytes;
                    // Always a choice, so a folder the scan didn't see never
                    // leaves the worker waiting on a prompt the modal can't
                    // show. The engine turns a Replace the rules refuse into
                    // Keep both, and so does the name for the toast.
                    let replaces = taken && replace && app.access().change(&vitdirstat_core::fileop::join(&dest, &folder), true).is_ok();
                    job.for_all = Some(if replaces { Choice::Replace } else { Choice::KeepBoth });
                    let into = if taken && !replaces { keep_both_name(&folder, &names) } else { folder };
                    if let Some(Confirm::ExtractHere { into: i, .. }) = app.viewers.confirm.as_mut() {
                        *i = Some(into);
                    }
                    job
                }
                Confirm::Install { src, info: Some(Ok(info)), .. } => {
                    let mut job = Job::new(app.job_id(), Op::Install, None, std::slice::from_ref(&src), app.now());
                    job.items[0].bytes = info.installed_bytes;
                    job
                }
                _ => return false,
            };
            // The modal stays open: the job runs inside it.
            app.viewers.stage = Stage::Running { step: 0 };
            app.start_modal_job(job);
            draw_confirm(app);
            false
        }
        _ => false,
    }
}

/// A tap on the open modal. Outside the panel cancels a confirm or closes
/// a failure, as the mockup's backdrop does; a running modal ignores it.
pub fn tap_confirm(app: &mut App, x: i32, y: i32) -> bool {
    let inside = app.panel.is_some_and(|p| p.contains(x, y));
    if !inside {
        return match app.viewers.stage {
            Stage::Running { .. } => false,
            _ => press_confirm(app, Button::Back),
        };
    }
    let Some(&(_, hit)) = app.viewers.hits.iter().find(|(r, _)| r.contains(x, y)) else { return false };
    match hit {
        Hit::Press(b) => press_confirm(app, b),
        Hit::Footer(_) => false,
        Hit::Choice => press_confirm(app, Button::Right),
        Hit::Row(i) => {
            if let Some(Confirm::Uninstall { index, .. }) = app.viewers.confirm.as_mut() {
                *index = i;
            }
            press_confirm(app, Button::Open)
        }
        Hit::Hold => {
            if let Some(Confirm::Uninstall { rows, index, .. }) = app.viewers.confirm.as_mut() {
                *index = rows.len();
            }
            app.ops.hold = Some(Instant::now());
            draw_confirm(app);
            false
        }
    }
}

/// Uninstall's running line, by step.
fn uninstall_step(step: u8) -> &'static str {
    match step {
        0 => "Closing the app…",
        1 => "Removing its files…",
        _ => "Updating LiveArea…",
    }
}

/// Builds the open modal's blocks, and what a tap on each one does.
fn blocks(app: &App, c: &Confirm, stage: &Stage) -> Vec<(Block, Option<Hit>)> {
    let name = c.name();
    let heading = |title: String, line: Option<String>| (Block::Heading { title, line }, None);
    let info = |label: &str, value: String| (Block::Info { label: label.into(), value }, None);
    let note = |text: String, bold: bool| (Block::Note { text, bold, muted: !bold }, None);
    let mut out = Vec::new();
    match (c, stage) {
        (_, Stage::Failed(why)) => {
            let verb = match c {
                Confirm::ExtractHere { .. } => "extract",
                Confirm::Install { .. } => "install",
                Confirm::Uninstall { .. } => "uninstall",
            };
            out.push(heading(format!("{name} didn't {verb}"), Some(why.clone())));
            out.push((Block::Footer(vec![("×".into(), "Done".into())]), Some(Hit::Footer(None))));
        }
        (Confirm::Uninstall { .. }, Stage::Running { step }) => {
            out.push(heading(format!("Uninstalling {name}"), None));
            let share = [0.15, 0.6, 0.95][(*step).min(2) as usize];
            let detail = format!("{}%", (share * 100.0f64).round());
            out.push((Block::Progress { share, line: uninstall_step(*step).into(), detail }, None));
            out.push((Block::Gap(8), None));
        }
        (_, Stage::Running { .. }) => {
            let is_extract = matches!(c, Confirm::ExtractHere { .. });
            out.push(heading(format!("{} {name}", if is_extract { "Extracting" } else { "Installing" }), None));
            let job = app.ops.job.as_ref();
            let share = job.map_or(0.0, |j| j.progress.share(j.op));
            let line = job.map_or(String::new(), |j| file_name(&j.progress.current).to_string());
            let detail = match job {
                Some(j) if is_extract => {
                    format!("{} of {}", format::size(j.progress.done_bytes), format::size(j.progress.total_bytes))
                }
                _ => format!("{}%", (share * 100.0).round()),
            };
            out.push((Block::Progress { share, line, detail }, None));
            if !job.is_some_and(|j| j.stopping) {
                out.push((Block::Footer(vec![("○".into(), "Stop".into())]), Some(Hit::Footer(None))));
            }
        }
        (Confirm::ExtractHere { src, unpacked, free, taken, replace, .. }, Stage::Confirm) => {
            let folder = stem(file_name(src)).to_string();
            let into = vitdirstat_core::fileop::join(parent(src).unwrap_or(src), &folder);
            let dev = vitdirstat_core::fileop::device(src).to_string();
            out.push(heading(format!("Extract {name}"), None));
            out.push(info("Into", format!("{into}/")));
            let size = match unpacked {
                None => "Reading the archive…".to_string(),
                Some(Ok(b)) => format!("About {}", format::size(*b)),
                Some(Err(_)) => "Unknown".to_string(),
            };
            out.push(info("Unpacked", size));
            out.push(info(&format!("Free on {dev}"), format::size(*free)));
            if *taken {
                out.push((Block::Gap(12), None));
                let spec = RowSpec {
                    label: format!("{folder} is already here"),
                    small_label: true,
                    muted: true,
                    right: Some(format!("< {} >", if *replace { "Replace" } else { "Keep both" })),
                    rule: true,
                    ..RowSpec::default()
                };
                out.push((Block::Row(spec), Some(Hit::Choice)));
            }
            if let Some(Err(e)) = unpacked {
                out.push(note(e.clone(), false));
            }
            if matches!(unpacked, Some(Ok(b)) if b > free) {
                out.push(note(format!("{dev} doesn't have room for it."), true));
            }
            out.push((Block::Gap(12), None));
            out.push(footer(c, "Extract"));
        }
        (Confirm::Install { src, info: read, free }, Stage::Confirm) => {
            out.push(heading(format!("Install {name}"), Some(src.clone())));
            match read {
                None => out.push(note("Reading the package…".into(), false)),
                Some(Err(e)) => out.push(note(e.clone(), false)),
                Some(Ok(i)) => {
                    out.push(info("Title ID", i.title_id.clone()));
                    out.push(info("Version", i.version.clone()));
                    out.push(info("Package", format::size(i.package_bytes)));
                    out.push(info("Installed", format!("About {}", format::size(i.installed_bytes))));
                    out.push(info("Free on ux0", format::size(*free)));
                    out.push(info("Installs to", i.destination.clone()));
                    if let Some(v) = &i.replaces {
                        out.push((Block::Gap(4), None));
                        out.push(note(format!("Replaces version {v} and keeps its saves."), false));
                    }
                    if i.installed_bytes > *free {
                        out.push(note("ux0 doesn't have room for it.".into(), true));
                    }
                }
            }
            out.push((Block::Gap(12), None));
            out.push(footer(c, "Install"));
        }
        (Confirm::Uninstall { rows, index, .. }, Stage::Confirm) => {
            out.push(heading(format!("Uninstall {name}"), None));
            out.push((Block::Rule, None));
            for (i, r) in rows.iter().enumerate() {
                let check = if r.locked {
                    Check::Locked
                } else if r.checked {
                    Check::On
                } else {
                    Check::Off
                };
                let spec = RowSpec {
                    label: r.label.clone(),
                    small_label: true,
                    detail: Some(r.line()),
                    focused: *index == i,
                    check: Some(check),
                    right: Some(format::size(r.size)),
                    ..RowSpec::default()
                };
                out.push((Block::Row(spec), Some(Hit::Row(i))));
            }
            out.push((Block::Rule, None));
            out.push((Block::Gap(12), None));
            let total: u64 = rows.iter().filter(|r| r.checked).map(|r| r.size).sum();
            let hold = Block::Hold {
                label: "Hold × to uninstall".into(),
                detail: format::size(total),
                share: app.hold_share(),
                focused: *index == rows.len(),
            };
            out.push((hold, Some(Hit::Hold)));
            out.push((Block::Gap(4), None));
            // × Tick needs a row, so its hint takes no tap.
            out.push((
                Block::Footer(vec![("×".into(), "Tick".into()), ("○".into(), "Cancel".into())]),
                Some(Hit::Footer(Some(Button::Select))),
            ));
        }
    }
    out
}

/// × Extract or × Install when the size is known and fits, then ○ Cancel.
/// The footer is one touch target, so a tap on it goes when it can.
fn footer(c: &Confirm, go: &str) -> (Block, Option<Hit>) {
    let can_go = ready(c);
    let mut hints = Vec::new();
    if can_go {
        hints.push(("×".to_string(), go.to_string()));
    }
    hints.push(("○".to_string(), "Cancel".to_string()));
    (Block::Footer(hints), Some(Hit::Footer(can_go.then_some(Button::Open))))
}

/// Draws the open modal over the map, which the expand step dims.
pub fn draw_confirm(app: &mut App) {
    let Some(c) = app.viewers.confirm.clone() else { return };
    let stage = app.viewers.stage.clone();
    let (blocks, hits): (Vec<Block>, Vec<Option<Hit>>) = blocks(app, &c, &stage).into_iter().unzip();
    let rects = app.modal(&blocks);
    let mut taps = Vec::new();
    for (r, h) in rects.into_iter().zip(hits) {
        match h {
            Some(Hit::Footer(first)) => {
                for (i, &hint) in app.ops.hint_rects.iter().enumerate() {
                    let b = match (i, first) {
                        (0, Some(Button::Select)) => continue,
                        (0, Some(b)) => b,
                        _ => Button::Back,
                    };
                    taps.push((hint, Hit::Press(b)));
                }
            }
            Some(h) => taps.push((r, h)),
            None => {}
        }
    }
    app.viewers.hits = taps;
    app.dirty = true;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::ops::{JobView, Request as OpRequest};
    use vitdirstat_core::Rect;

    fn info(bytes: u64) -> InstallInfo {
        InstallInfo {
            title: "Made Up".into(),
            title_id: "ABCD00001".into(),
            version: "01.00".into(),
            package_bytes: 10,
            installed_bytes: bytes,
            destination: "ux0:app/ABCD00001".into(),
            replaces: None,
        }
    }

    fn app() -> App {
        let tree = Tree::new("ux0:", 0);
        App::new(&tree, Box::new(crate::font::NoFont))
    }

    fn with(c: Confirm) -> App {
        let mut a = app();
        a.open_modal(c);
        a
    }

    fn extract(unpacked: Option<Result<u64, String>>, free: u64, taken: bool) -> Confirm {
        let names = if taken { vec!["Pocket Quest 1".into(), "Pocket Quest 1.zip".into()] } else { Vec::new() };
        Confirm::ExtractHere { src: "ux0:dl/Pocket Quest 1.zip".into(), unpacked, free, taken, replace: false, names, into: None }
    }

    fn started(a: &mut App) -> Job {
        let reqs = a.take_requests();
        let job = reqs.into_iter().find_map(|r| if let OpRequest::Start(j) = r { Some(j) } else { None });
        job.expect("a job started")
    }

    #[test]
    fn cancelling_a_confirm_stops_its_reading() {
        let mut a = with(extract(None, 1, false));
        assert!(press_confirm(&mut a, Button::Back));
        assert!(a.viewers.confirm.is_none());
        assert!(a.take_actions().contains(&Action::View(Request::StopMeasure)));
    }

    #[test]
    fn confirms_are_ready_only_once_the_size_is_known_and_fits() {
        let mut c = extract(None, 100, false);
        assert!(!ready(&c));
        assert_eq!(c.trace(), "ExtractHere:reading");
        if let Confirm::ExtractHere { unpacked, .. } = &mut c {
            *unpacked = Some(Ok(100));
        }
        assert!(ready(&c));
        if let Confirm::ExtractHere { unpacked, .. } = &mut c {
            *unpacked = Some(Ok(101));
        }
        assert!(!ready(&c));
        let i = Confirm::Install { src: "ux0:dl/a.vpk".into(), info: Some(Ok(info(50))), free: 49 };
        assert!(!ready(&i));
        assert_eq!(i.trace(), "Install:ABCD00001");
        let i = Confirm::Install { src: "ux0:dl/a.vpk".into(), info: Some(Err("It has no sce_sys/param.sfo.".into())), free: 49 };
        assert!(!ready(&i));
    }

    #[test]
    fn extract_runs_in_its_modal_and_ends_with_a_toast() {
        let mut a = with(extract(Some(Ok(10)), 100, false));
        assert!(!press_confirm(&mut a, Button::Open));
        assert_eq!(a.viewers.stage, Stage::Running { step: 0 });
        assert!(a.viewers.confirm.is_some(), "the modal stays open while the job runs");
        let job = started(&mut a);
        // Keep both even with nothing seen there, so an unseen folder can't
        // leave the worker waiting on a prompt the modal doesn't draw.
        assert_eq!((job.op, job.dest.as_deref(), job.for_all), (Op::Extract, Some("ux0:dl"), Some(Choice::KeepBoth)));
        assert!(a.viewers.trace().contains(" running"), "{}", a.viewers.trace());
        a.modal_job_ended(None, false);
        assert!(a.viewers.confirm.is_none());
        assert_eq!(a.toast.as_deref(), Some("Extracted to ux0:dl/Pocket Quest 1."));
    }

    #[test]
    fn keep_both_names_the_folder_the_engine_makes() {
        let mut a = with(extract(Some(Ok(10)), 100, true));
        press_confirm(&mut a, Button::Open);
        assert_eq!(started(&mut a).for_all, Some(Choice::KeepBoth));
        a.modal_job_ended(None, false);
        assert_eq!(a.toast.as_deref(), Some("Extracted to ux0:dl/Pocket Quest 1 (2)."));
    }

    #[test]
    fn a_replace_the_rules_refuse_keeps_both_and_says_so() {
        // ux0:tai is locked, so the engine turns Replace into Keep both.
        let mut a = with(Confirm::ExtractHere {
            src: "ux0:tai/plugins.zip".into(),
            unpacked: Some(Ok(10)),
            free: 100,
            taken: true,
            replace: true,
            names: vec!["plugins".into(), "plugins (2)".into()],
            into: None,
        });
        press_confirm(&mut a, Button::Open);
        assert_eq!(started(&mut a).for_all, Some(Choice::KeepBoth));
        a.modal_job_ended(None, false);
        assert_eq!(a.toast.as_deref(), Some("Extracted to ux0:tai/plugins (3)."));
    }

    #[test]
    fn a_taken_folder_picks_keep_both_or_replace() {
        let mut a = with(extract(Some(Ok(10)), 100, true));
        assert!(a.viewers.trace().ends_with(" keepboth\""), "{}", a.viewers.trace());
        press_confirm(&mut a, Button::Right);
        assert!(a.viewers.trace().ends_with(" replace\""), "{}", a.viewers.trace());
        press_confirm(&mut a, Button::Open);
        assert_eq!(started(&mut a).for_all, Some(Choice::Replace));
    }

    #[test]
    fn stop_and_failure_stay_in_the_modal_with_one_line() {
        let mut a = with(extract(Some(Ok(10)), 100, false));
        press_confirm(&mut a, Button::Open);
        let job = started(&mut a);
        a.ops.job = Some(JobView::new(&job));
        press_confirm(&mut a, Button::Back);
        assert!(a.take_requests().iter().any(|r| matches!(r, OpRequest::Cancel)));
        a.modal_job_ended(None, true);
        assert_eq!(a.viewers.stage, Stage::Failed("Stopped and removed the part already written.".into()));
        assert!(a.toast.is_none());
        assert!(press_confirm(&mut a, Button::Open), "× Done closes it");
        assert!(a.viewers.confirm.is_none());

        let mut a = with(Confirm::Install { src: "ux0:dl/a.vpk".into(), info: Some(Ok(info(5))), free: 9 });
        press_confirm(&mut a, Button::Open);
        a.modal_job_ended(None, true);
        assert_eq!(a.viewers.stage, Stage::Failed("Stopped before anything was installed.".into()));
        let mut a = with(Confirm::Install { src: "ux0:dl/a.vpk".into(), info: Some(Ok(info(5))), free: 9 });
        press_confirm(&mut a, Button::Open);
        a.modal_job_ended(Some("The promoter refused it with error 0x80870004.".into()), false);
        assert!(a.viewers.trace().contains("failed:The promoter refused it"), "{}", a.viewers.trace());
    }

    #[test]
    fn install_ends_with_its_title_in_the_toast() {
        let mut a = with(Confirm::Install { src: "ux0:dl/a.vpk".into(), info: Some(Ok(info(5))), free: 9 });
        press_confirm(&mut a, Button::Open);
        assert_eq!(started(&mut a).op, Op::Install);
        a.modal_job_ended(None, false);
        assert_eq!(a.toast.as_deref(), Some("Installed Made Up."));
    }

    #[test]
    fn a_running_job_ignores_taps_outside_and_a_confirm_cancels_on_them() {
        let mut a = with(extract(Some(Ok(10)), 100, false));
        a.panel = Some(Rect::new(200, 100, 520, 300));
        press_confirm(&mut a, Button::Open);
        assert!(!tap_confirm(&mut a, 5, 5));
        assert!(a.viewers.confirm.is_some());
        let mut a = with(extract(Some(Ok(10)), 100, false));
        a.panel = Some(Rect::new(200, 100, 520, 300));
        assert!(tap_confirm(&mut a, 5, 5));
        assert!(a.viewers.confirm.is_none());
    }

    /// The centre of the footer's `i`th hint.
    fn hint(a: &App, i: usize) -> (i32, i32) {
        let r = a.ops.hint_rects[i];
        (r.x + r.w / 2, r.y + r.h / 2)
    }

    #[test]
    fn the_modals_fixed_lines_are_one_sentence_on_one_line() {
        use vitdirstat_core::text::{self, META};
        // Inside the 520 px panel and its 24 px padding.
        const LINE_W: i32 = 520 - 2 - 2 * 24;
        for line in [
            "Stopped and removed the part already written.",
            "Stopped before anything was installed.",
            "The promoter refused it with error 0x80870004.",
            "Replaces version 01.00 and keeps its saves.",
            "ux0 doesn't have room for it.",
            "uma0 doesn't have room for it.",
            "ux0:user/00/savedata/PCSE00120, likely match, 62%",
            "Closing the app…",
            "Removing its files…",
            "Updating LiveArea…",
        ] {
            let inner = line.trim_end_matches('.');
            assert!(!inner.contains(". "), "{line:?} is more than one sentence");
            let w = text::width(&mut crate::font::NoFont, line, META);
            assert!(w <= LINE_W, "{line:?} is {w} px, over {LINE_W}");
        }
    }

    #[test]
    fn every_state_draws_in_one_520_px_modal() {
        let mut states = vec![
            with(extract(None, 100, false)),
            with(extract(Some(Ok(10)), 100, true)),
            with(extract(Some(Ok(1000)), 100, false)),
            with(extract(Some(Err("This isn't an archive VitDirStat can open.".into())), 100, false)),
            with(Confirm::Install { src: "ux0:dl/a.vpk".into(), info: None, free: 9 }),
            with(Confirm::Install { src: "ux0:dl/a.vpk".into(), info: Some(Ok(InstallInfo { replaces: Some("01.00".into()), ..info(50) })), free: 9 }),
            uninstall(),
        ];
        let mut running = with(extract(Some(Ok(10)), 100, false));
        press_confirm(&mut running, Button::Open);
        states.push(running);
        let mut failed = uninstall();
        failed.viewers.stage = Stage::Failed("The promoter refused it with error 0x80870004.".into());
        draw_confirm(&mut failed);
        states.push(failed);
        for a in &states {
            let p = a.panel.expect("a panel");
            assert_eq!(p.w, 520, "{}", a.viewers.trace());
            assert!(p.h <= 496, "{}", a.viewers.trace());
            assert!(a.viewers.hits.iter().all(|(r, _)| p.contains(r.x, r.y)), "{}", a.viewers.trace());
        }
    }

    #[test]
    fn the_footers_first_hint_goes_and_the_rest_cancels() {
        let mut a = with(extract(Some(Ok(10)), 100, false));
        let (x, y) = hint(&a, 0);
        tap_confirm(&mut a, x, y);
        assert_eq!(a.viewers.stage, Stage::Running { step: 0 }, "× Extract");
        let mut a = with(extract(Some(Ok(10)), 100, false));
        let (x, y) = hint(&a, 1);
        assert!(tap_confirm(&mut a, x, y), "○ Cancel");
        assert!(a.viewers.confirm.is_none());
        let mut a = with(extract(Some(Ok(1000)), 100, false));
        assert_eq!(a.ops.hint_rects.len(), 1, "only ○ Cancel when it can't fit");
        let (x, y) = hint(&a, 0);
        assert!(tap_confirm(&mut a, x, y));
        let mut a = uninstall();
        let (x, y) = hint(&a, 0);
        assert!(!tap_confirm(&mut a, x, y), "× Tick needs a row");
        assert!(a.ops.hold.is_none());
        let (x, y) = hint(&a, 1);
        assert!(tap_confirm(&mut a, x, y), "○ Cancel");
    }

    fn uninstall_rows() -> Vec<UninstallRow> {
        let r = |label: &str, path: &str, size, checked, locked| UninstallRow {
            label: label.into(),
            detail: path.into(),
            size,
            paths: vec![path.into()],
            checked,
            locked,
            confidence: None,
        };
        vec![
            r("Base app", "ux0:app/PCSE00120", 3000, true, true),
            r("Update", "ux0:patch/PCSE00120", 200, true, false),
            r("Saves", "ux0:user/00/savedata/PCSE00120", 7, false, false),
        ]
    }

    fn uninstall() -> App {
        with(Confirm::Uninstall { title_id: "PCSE00120".into(), name: None, rows: uninstall_rows(), index: 3, saves: Vec::new() })
    }

    #[test]
    fn uninstall_ticks_rows_but_never_the_base_app() {
        let mut a = uninstall();
        press_confirm(&mut a, Button::Up);
        press_confirm(&mut a, Button::Open);
        press_confirm(&mut a, Button::Up);
        press_confirm(&mut a, Button::Open);
        press_confirm(&mut a, Button::Up);
        press_confirm(&mut a, Button::Open);
        assert!(a.viewers.trace().contains("index=0 ticked=Base app,Saves"), "{}", a.viewers.trace());
    }

    #[test]
    fn the_hold_runs_the_uninstall_and_a_toast_names_what_it_freed() {
        let mut a = uninstall();
        press_confirm(&mut a, Button::Open);
        assert!(a.ops.hold.is_some(), "× on the hold bar starts the hold");
        a.ops.hold = Some(Instant::now() - std::time::Duration::from_secs(10));
        assert!(a.tick_modal());
        assert_eq!(a.viewers.stage, Stage::Running { step: 0 });
        let asked = a.take_actions();
        assert!(
            asked.contains(&Action::View(Request::Uninstall {
                title_id: "PCSE00120".into(),
                paths: vec!["ux0:patch/PCSE00120".into()],
                keep: vec!["ux0:user/00/savedata/PCSE00120".into()],
                expert: false,
            })),
            "{asked:?}"
        );
        set_uninstall_title(&mut a, Some(Title {
            id: "PCSE00120".into(),
            name: "Persona 4 Golden".into(),
            kind: vitdirstat_core::owner::OwnerKind::Retail,
            sfo_category: None,
            save_dirs: vec!["PCSE00120".into()],
        }));
        set_uninstall_step(&mut a, 1);
        assert_eq!(a.viewers.stage, Stage::Running { step: 1 });
        press_confirm(&mut a, Button::Back);
        assert!(a.viewers.confirm.is_some(), "○ doesn't stop an uninstall the promoter has");
        uninstall_ended(&mut a, Ok(()));
        assert!(a.viewers.confirm.is_none());
        assert_eq!(a.toast.as_deref(), Some(format!("Uninstalled Persona 4 Golden and freed {}.", format::size(3200)).as_str()));
        let asked = a.take_requests();
        assert!(asked.iter().any(|r| matches!(r, OpRequest::Rescan(f) if f == &["ux0:app", "ux0:patch"])));
    }

    #[test]
    fn a_released_hold_starts_nothing() {
        let mut a = uninstall();
        press_confirm(&mut a, Button::Open);
        a.release_hold();
        assert!(!a.tick_modal());
        assert_eq!(a.viewers.stage, Stage::Confirm);
    }

    #[test]
    fn an_uninstall_failure_stays_with_its_reason_and_still_rescans() {
        let mut a = uninstall();
        a.viewers.stage = Stage::Running { step: 2 };
        uninstall_ended(&mut a, Err("The promoter refused it with error 0x80870004.".into()));
        assert_eq!(a.viewers.stage, Stage::Failed("The promoter refused it with error 0x80870004.".into()));
        // The update may be gone already, so the map must not keep it.
        let asked = a.take_requests();
        assert!(asked.iter().any(|r| matches!(r, OpRequest::Rescan(f) if f == &["ux0:app", "ux0:patch"])));
    }

    #[test]
    fn uninstall_is_never_offered_for_vitdirstat_itself() {
        let mut tree = Tree::new("ux0:", 0);
        let app = tree.add_dir(tree.root(), "app");
        let own = tree.add_dir(app, "VDST00001");
        tree.add_file(own, "eboot.bin", 1);
        let other = tree.add_dir(app, "ABCD00001");
        tree.add_file(other, "eboot.bin", 1);
        assert_eq!(installed_title(&tree, "ux0:app/VDST00001", &[]), None);
        assert_eq!(installed_title(&tree, "ux0:app/VDST00001/eboot.bin", &[]), None);
        assert_eq!(installed_title(&tree, "ux0:app/ABCD00001", &[]).as_deref(), Some("ABCD00001"));
    }

    #[test]
    fn save_folders_the_param_sfo_names_join_the_saves_row() {
        let mut a = with(Confirm::Uninstall {
            title_id: "PCSE00120".into(),
            name: None,
            rows: uninstall_rows()[..2].to_vec(),
            index: 2,
            saves: vec![SaveDir { name: "P4GSAVE".into(), path: "ux0:user/00/savedata/P4GSAVE".into(), size: 9 }],
        });
        set_uninstall_title(&mut a, Some(Title {
            id: "PCSE00120".into(),
            name: "Persona 4 Golden".into(),
            kind: vitdirstat_core::owner::OwnerKind::Retail,
            sfo_category: None,
            save_dirs: vec!["PCSE00120".into(), "P4GSAVE".into()],
        }));
        let Some(Confirm::Uninstall { rows, index, .. }) = &a.viewers.confirm else { panic!() };
        assert_eq!(rows[2].label, "Saves");
        assert_eq!(rows[2].detail, "ux0:user/00/savedata/P4GSAVE");
        assert!(!rows[2].checked);
        assert_eq!(*index, 3, "the hold bar stays focused");
    }
}
