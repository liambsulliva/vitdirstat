//! The file operation screens and what their buttons do: the destination
//! picker, the name dialog, the delete confirm, progress, name conflicts,
//! the finish summary, the launch screen for an unfinished job and the
//! Expert mode confirm. Drawing is in `ops_draw`.
//!
//! The app never runs a job itself. It asks the frontend with a
//! [`Request`], and the frontend reports back with [`App::update_job`] and
//! [`App::job_done`]. Rename and New folder are one call each, so they run
//! here, through the [`Card`].

use std::time::Instant;

use vitdirstat_core::fileop::{Access, Choice, Denied, Job, Op, Progress, Recovery, Summary, TEMP_SUFFIX};
use vitdirstat_core::fileop::{device, file_name, is_inside, join, name_error, parent, same_name};
use vitdirstat_core::{Rect, Tree};

use super::{App, Button, find_path};
use crate::card::{Card, Space};
use super::ops_settings::OpSettings;
use crate::settings::{Choice as SettingChoice, Event, Row as SettingRow, Section, Settings};

/// What the app asks the frontend to do.
#[cfg_attr(not(target_os = "vita"), allow(dead_code))]
#[derive(Debug)]
pub enum Request {
    /// Run this job on the worker.
    Start(Job),
    /// The answer to the conflict on screen; true for all conflicts.
    Resolve(Choice, bool),
    /// Stop the job after the file in hand.
    Cancel,
    /// The launch screen's choice: true to finish the job, false to stop.
    Recover(bool),
    /// Open the system keyboard over the name dialog.
    Keyboard { title: String, text: String },
    /// Scan these folders again, such as `ux0:data`, since the card
    /// changed there.
    Rescan(Vec<String>),
}

/// One side of a name conflict.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Side {
    pub bytes: u64,
    pub files: u64,
    pub is_dir: bool,
}

/// A name conflict the job waits on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConflictView {
    pub item: usize,
    pub name: String,
    /// The folder it's going into.
    pub dest: String,
    pub there: Side,
    pub this: Side,
    /// Why Replace isn't offered, if it isn't.
    pub replace_block: Option<String>,
    /// The name Keep both would give it.
    pub both: String,
    /// Conflicts found further on.
    pub left: usize,
}

/// The running job, as the progress screen shows it.
#[derive(Clone, Debug)]
pub struct JobView {
    pub title: String,
    pub op: Op,
    pub dest: Option<String>,
    pub progress: Progress,
    pub started: Instant,
    /// Stop was pressed; the job ends after the file in hand.
    pub stopping: bool,
    pub conflict: Option<ConflictView>,
    /// Started from a confirm modal such as Extract or Install, which
    /// ends it itself (see `App::modal_job_ended` in `files.rs`).
    pub modal: bool,
}

impl JobView {
    pub fn new(job: &Job) -> JobView {
        JobView {
            title: job.title(),
            op: job.op,
            dest: job.dest.clone(),
            progress: job.progress.clone(),
            started: Instant::now(),
            stopping: false,
            conflict: None,
            modal: false,
        }
    }
}

#[derive(Clone, Debug)]
pub(super) enum NameMode {
    Rename(String),
    Folder(String),
    /// "New folder here" in the destination picker; the folder is made
    /// when the job starts.
    Pick(String),
}

pub(super) struct Dest {
    pub op: Op,
    /// Each source and its size.
    pub sources: Vec<(String, u64)>,
    pub devices: Vec<Space>,
    pub device: usize,
    pub folder: String,
    pub new_folder: Option<String>,
    /// The folders inside `folder`, by name.
    pub folders: Vec<String>,
    /// 0 is New folder here, then the folders, then the action.
    pub index: usize,
}

pub(super) struct ConfirmRow {
    pub name: String,
    pub path: String,
    pub bytes: u64,
    pub warning: Option<(&'static str, String)>,
}

pub(super) enum Screen {
    Dest(Dest),
    Name { mode: NameMode, value: String, original: String, index: usize, keyboard: bool, taken: Vec<String>, caution: Option<String> },
    Confirm { rows: Vec<ConfirmRow>, total: u64 },
    Progress,
    Summary { summary: Summary, scroll: usize },
    Recovery { recovery: Recovery, index: usize },
    Expert { index: usize },
}

/// How many entries Rename looks at on the frame before leaving the rest
/// of the check to the worker. Each costs a listing's share on the card.
const RENAME_QUICK: usize = 256;

/// Where a screen drew something a finger can press.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Hit {
    Row(usize),
    Device(usize),
    Hold,
    ForAll,
    Back,
}

pub struct Ops {
    pub(super) screens: Vec<Screen>,
    pub settings: OpSettings,
    /// When × or a finger went down on a hold bar.
    pub(super) hold: Option<Instant>,
    pub(super) requests: Vec<Request>,
    pub job: Option<JobView>,
    pub(super) conflict_index: usize,
    pub(super) conflict_for_all: bool,
    pub card: Option<Box<dyn Card>>,
    pub(super) hits: Vec<(Rect, Hit)>,
    /// The rename running on the worker, from and to, for its marks and
    /// its line when it ends.
    pub(super) renaming: Option<(String, String)>,
    /// The screen as compose left it under the open modal, so a press can
    /// redraw the modal alone and give back what a bigger one covered.
    pub(super) backdrop: Option<Vec<u8>>,
    /// Where each hint of the last modal footer was drawn, in order, for
    /// a tap on one hint.
    pub(super) hint_rects: Vec<Rect>,
}

impl Ops {
    pub fn new() -> Ops {
        Ops {
            screens: Vec::new(),
            settings: OpSettings::default(),
            hold: None,
            requests: Vec::new(),
            job: None,
            conflict_index: 1,
            conflict_for_all: false,
            card: None,
            hits: Vec::new(),
            renaming: None,
            backdrop: None,
            hint_rects: Vec::new(),
        }
    }
}

#[cfg_attr(not(target_os = "vita"), allow(dead_code))]
impl App {
    /// Whether a file operation screen is open.
    pub fn ops_open(&self) -> bool {
        !self.ops.screens.is_empty()
    }

    /// Whether the open file operation screen fills the whole screen: only
    /// the Expert mode confirm does; the rest are modals over the map.
    pub(super) fn ops_covers_screen(&self) -> bool {
        matches!(self.ops.screens.last(), Some(Screen::Expert { .. }))
    }

    /// The app's requests for the frontend, emptied.
    pub fn take_requests(&mut self) -> Vec<Request> {
        std::mem::take(&mut self.ops.requests)
    }

    /// The protection rules with Expert mode, and the device USB mode
    /// has, if any, out of reach.
    pub(super) fn access(&self) -> Access<'_> {
        let mut a = Access::new(&self.rules, self.expert());
        if let Some(d) = crate::usb::lock::device() {
            let reason = crate::usb::lock::Blocked { device: d.clone() }.to_string();
            a.unavailable.push((d, reason));
        }
        a
    }

    /// Whether Expert mode is on, for the frontend.
    #[cfg_attr(not(target_os = "vita"), allow(dead_code))]
    pub fn expert_mode(&self) -> bool {
        self.expert()
    }

    /// Whether Expert mode is on, from its Settings row.
    pub(super) fn expert(&self) -> bool {
        self.settings.get(EXPERT.key) == "on"
    }

    /// Settings asks before Expert mode changes: on takes the hold
    /// confirm, off applies at once.
    pub(super) fn take_expert_confirm(&mut self) {
        let mut asked = None;
        self.actions.retain(|a| match a {
            super::Action::Settings(Event::Confirm { key, value }) if *key == EXPERT.key => {
                asked = Some(*value);
                false
            }
            _ => true,
        });
        match asked {
            Some("on") => self.ops.screens.push(Screen::Expert { index: 0 }),
            Some(_) => {
                self.settings.set(EXPERT.key, "off");
                self.say("Expert mode is off, so locked items are locked again.");
            }
            None => {}
        }
    }

    pub(super) fn access_without_expert(&self) -> Access<'_> {
        Access::new(&self.rules, false)
    }

    pub fn set_card(&mut self, card: Box<dyn Card>) {
        self.ops.card = Some(card);
    }

    fn request(&mut self, r: Request) {
        self.ops.requests.push(r);
        self.actions.push(super::Action::Ops);
    }

    fn top(&mut self) -> Option<&mut Screen> {
        self.ops.screens.last_mut()
    }

    fn list_folders(&mut self, folder: &str) -> Vec<String> {
        let Some(card) = self.ops.card.as_mut() else { return Vec::new() };
        let mut entries = Vec::new();
        let _ = card.list(folder, &mut entries);
        let mut names: Vec<String> =
            entries.into_iter().filter(|e| e.is_dir && !e.name.ends_with(TEMP_SUFFIX)).map(|e| e.name).collect();
        names.sort_by_key(|n| n.to_lowercase());
        names
    }

    fn names_in(&mut self, folder: &str) -> Vec<String> {
        let Some(card) = self.ops.card.as_mut() else { return Vec::new() };
        let mut entries = Vec::new();
        let _ = card.list(folder, &mut entries);
        entries.into_iter().map(|e| e.name).collect()
    }

    // Opening the screens

    /// Copy to… or Move to…: the picker starts in the first item's folder,
    /// or on the first device when that is ur0.
    pub(super) fn open_dest(&mut self, op: Op, tree: &Tree) {
        let targets = self.op_targets(tree);
        if targets.is_empty() {
            self.say("Select or mark something first.");
            return;
        }
        let Some(card) = self.ops.card.as_mut() else {
            self.say("File operations aren't available here.");
            return;
        };
        let devices = card.devices();
        if devices.is_empty() {
            return;
        }
        let sources: Vec<(String, u64)> = targets
            .into_iter()
            .map(|p| {
                let bytes = find_path(tree, &p).map_or(0, |id| tree.node(id).size);
                (p, bytes)
            })
            .collect();
        let first = &sources[0].0;
        let mut folder = parent(first).unwrap_or(first).to_string();
        let mut d = devices.iter().position(|s| s.device.eq_ignore_ascii_case(device(first)));
        if d.is_none_or(|i| devices[i].device == "ur0") {
            d = Some(0);
            folder = format!("{}:", devices[0].device);
        }
        let folders = self.list_folders(&folder);
        self.ops.screens.push(Screen::Dest(Dest { op, sources, devices, device: d.unwrap(), folder, new_folder: None, folders, index: 0 }));
    }

    /// Why `path` can't be renamed: the item itself, or anything inside
    /// it, since renaming a folder moves everything in it. `expert` false
    /// asks as if Expert mode were off.
    fn rename_block(&mut self, path: &str, is_dir: bool, expert: bool) -> Option<Denied> {
        let access = if expert { self.access() } else { self.access_without_expert() };
        if let Err(d) = access.change(path, is_dir) {
            return Some(d);
        }
        if !is_dir {
            return None;
        }
        let mut card = self.ops.card.take()?;
        let access = if expert { self.access() } else { self.access_without_expert() };
        // Bounded on the frame: a folder such as ux0:app is settled by its
        // first listing, and a deeper lock is found by the job's own check.
        let quick = vitdirstat_core::fileop::blocked_within_quick(card.as_mut(), &access, path, RENAME_QUICK);
        self.ops.card = Some(card);
        match quick {
            vitdirstat_core::fileop::Quick::Blocked(d) => Some(d),
            _ => None,
        }
    }

    pub(super) fn open_rename(&mut self, path: &str, tree: &Tree) {
        let is_dir = find_path(tree, path).is_some_and(|id| tree.node(id).is_dir())
            || self.ops.card.as_mut().is_some_and(|c| c.stat(path).is_ok_and(|m| m.is_dir));
        if let Some(d) = self.rename_block(path, is_dir, self.expert()) {
            self.say(&d.sentence());
            return;
        }
        // What only Expert mode allows gets its caution line.
        let caution = if self.expert() {
            self.rename_block(path, is_dir, false).map(|d| match d {
                Denied::Holds(_, why) => why.sentence(),
                d => d.sentence(),
            })
        } else {
            None
        };
        let name = file_name(path).to_string();
        let taken: Vec<String> = self.names_in(parent(path).unwrap_or("")).into_iter().filter(|n| *n != name).collect();
        self.ops.screens.push(Screen::Name {
            mode: NameMode::Rename(path.to_string()),
            value: name.clone(),
            original: name,
            index: 0,
            keyboard: false,
            taken,
            caution,
        });
    }

    pub(super) fn open_new_folder(&mut self, folder: &str) {
        if let Err(d) = self.access().create_in(folder) {
            self.say(&d.sentence());
            return;
        }
        let taken = self.names_in(folder);
        self.ops.screens.push(Screen::Name {
            mode: NameMode::Folder(folder.to_string()),
            value: "New folder".into(),
            original: String::new(),
            index: 0,
            keyboard: false,
            taken,
            caution: None,
        });
    }

    /// The delete confirm for the marked items and the selection. Items
    /// that can't be deleted stay out, and the first reason shows.
    pub(super) fn open_delete(&mut self, tree: &Tree) {
        let targets = self.op_targets(tree);
        if targets.is_empty() {
            self.say("Mark something with □ first.");
            return;
        }
        let mut rows = Vec::new();
        let mut refused: Option<Denied> = None;
        for path in targets {
            let node = find_path(tree, &path);
            let is_dir = node.is_some_and(|id| tree.node(id).is_dir());
            match self.access().change(&path, is_dir) {
                Ok(w) => rows.push(ConfirmRow {
                    name: file_name(&path).to_string(),
                    bytes: node.map_or(0, |id| tree.node(id).size),
                    warning: w.map(|w| (w.lead, w.text)),
                    path,
                }),
                Err(d) => {
                    refused.get_or_insert(d);
                }
            }
        }
        if let Some(d) = &refused {
            self.say(&d.sentence());
        }
        if rows.is_empty() {
            return;
        }
        rows.sort_by(|a, b| b.bytes.cmp(&a.bytes));
        let total = rows.iter().map(|r| r.bytes).sum();
        self.ops.screens.push(Screen::Confirm { rows, total });
    }

    /// The launch screen for a job the journal says didn't finish.
    pub fn open_recovery(&mut self, recovery: Recovery) {
        self.ops.screens = vec![Screen::Recovery { recovery, index: 0 }];
        self.close_overlay();
    }

    // Reports from the frontend

    /// The worker's latest view of the job.
    pub fn update_job(&mut self, view: JobView) {
        let new_conflict = view.conflict.as_ref().map(|c| c.item) != self.ops.job.as_ref().and_then(|j| j.conflict.as_ref().map(|c| c.item));
        if new_conflict {
            self.ops.conflict_index = 1;
            self.ops.conflict_for_all = false;
        }
        let stopping = self.ops.job.as_ref().is_some_and(|j| j.stopping);
        let modal = self.ops.job.as_ref().is_some_and(|j| j.modal);
        self.ops.job = Some(JobView { stopping: view.stopping || stopping, modal: view.modal || modal, ..view });
        // A confirm modal draws its own job from `ops.job`.
        if !modal && !matches!(self.ops.screens.last(), Some(Screen::Progress)) {
            self.ops.screens = vec![Screen::Progress];
            self.close_overlay();
        }
        self.dirty = true;
    }

    /// The job ended. Without a failure the modal closes and one line
    /// says how it went; a failure keeps the modal open on the summary.
    pub fn job_done(&mut self, op: Op, summary: Summary) {
        let modal = self.ops.job.take().is_some_and(|j| j.modal);
        if matches!(op, Op::Copy | Op::Move | Op::Delete) {
            self.marks.clear();
        }
        if let Some((from, to)) = self.ops.renaming.take().filter(|_| op == Op::Rename) {
            let renamed = summary.sections.first().is_some_and(|s| s.heading == "Done");
            if renamed && self.marks.remove(&from) {
                self.marks.insert(to);
            }
        }
        if modal {
            let failed = summary.keeps_open.then(|| {
                summary.sections.iter().find(|s| s.heading == "Failed").and_then(|s| s.rows.first()).map_or(summary.lead.clone(), |r| r.detail.clone())
            });
            let stopped = summary.stopped;
            self.ops.screens.clear();
            self.modal_job_ended(failed, stopped);
            return;
        }
        if summary.keeps_open {
            self.ops.screens = vec![Screen::Summary { summary, scroll: 0 }];
            return;
        }
        self.ops.screens.clear();
        self.say(&summary.toast);
    }

    /// The system keyboard closed, with the text typed or `None` for
    /// cancel.
    pub fn keyboard_done(&mut self, text: Option<String>) {
        if let Some(Screen::Name { value, index, keyboard, .. }) = self.top() {
            if *keyboard {
                *keyboard = false;
                if let Some(t) = text {
                    *value = t;
                    *index = 1;
                }
            }
        }
    }

    // Input

    pub(super) fn press_ops(&mut self, button: Button, tree: &Tree) -> bool {
        let changed = self.press_ops_on(button, tree);
        self.attach_scans(tree);
        changed
    }

    /// Hands every job about to start the scan's copy of its sources, so the
    /// worker checks them in memory instead of reading each folder on the
    /// card (see `Job::prepare`). Extract and install measure their archive
    /// instead.
    fn attach_scans(&mut self, tree: &Tree) {
        for r in &mut self.ops.requests {
            let Request::Start(job) = r else { continue };
            if matches!(job.op, Op::Extract | Op::Install) {
                continue;
            }
            for it in &mut job.items {
                if it.scanned.is_none() {
                    it.scanned = super::find_path(tree, &it.src).map(|id| tree.subtree(id));
                }
            }
        }
    }

    fn press_ops_on(&mut self, button: Button, tree: &Tree) -> bool {
        let Some(screen) = self.ops.screens.last_mut() else { return false };
        match screen {
            Screen::Dest(d) => {
                let last = d.folders.len() + 1;
                match button {
                    Button::Up => d.index = d.index.saturating_sub(1),
                    Button::Down => d.index = (d.index + 1).min(last),
                    Button::Left => self.dest_device(-1),
                    Button::Right => self.dest_device(1),
                    Button::Open => {
                        let i = d.index;
                        self.dest_pick(i);
                    }
                    Button::View => self.dest_run(),
                    Button::Back => self.dest_up(),
                    _ => return false,
                }
            }
            Screen::Name { keyboard: true, .. } => return false,
            Screen::Name { index, .. } => match button {
                Button::Up => *index = 0,
                Button::Down => *index = 1,
                Button::Open if *index == 0 => self.name_keyboard(),
                Button::Open => self.name_finish(),
                Button::Back => {
                    self.ops.screens.pop();
                }
                _ => return false,
            },
            Screen::Confirm { .. } => match button {
                Button::Open => self.ops.hold = Some(Instant::now()),
                Button::Back => {
                    self.ops.hold = None;
                    self.ops.screens.pop();
                }
                _ => return false,
            },
            Screen::Progress => return self.press_progress(button),
            Screen::Summary { summary, scroll } => match button {
                Button::Open | Button::Back => {
                    self.ops.screens.pop();
                    return true;
                }
                Button::Up => *scroll = scroll.saturating_sub(1),
                Button::Down => {
                    // Only the rows the summary draws: not Done, no headings.
                    let rows: usize = summary.sections.iter().filter(|s| s.heading != "Done").map(|s| s.rows.len()).sum();
                    *scroll = (*scroll + 1).min(rows.saturating_sub(super::ops_draw::LIST_ROWS));
                }
                _ => return false,
            },
            Screen::Recovery { index, .. } => match button {
                Button::Left | Button::Up => *index = 0,
                Button::Right | Button::Down => *index = 1,
                Button::Open => {
                    let finish = *index == 0;
                    self.request(Request::Recover(finish));
                    self.ops.screens = vec![Screen::Progress];
                }
                _ => return false,
            },
            Screen::Expert { index } => match button {
                Button::Up => *index = 0,
                Button::Down => *index = 1,
                Button::Open if *index == 1 => self.ops.hold = Some(Instant::now()),
                Button::Open | Button::Back => {
                    self.ops.hold = None;
                    self.ops.screens.pop();
                }
                _ => return false,
            },
        }
        // Closing the last screen brings the map back, which needs a
        // relayout; anything else only redraws.
        if self.ops.screens.is_empty() {
            return true;
        }
        self.draw_ops(tree);
        false
    }

    fn press_progress(&mut self, button: Button) -> bool {
        let Some(job) = self.ops.job.as_mut() else { return false };
        if let Some(c) = job.conflict.clone() {
            let lowest = usize::from(c.replace_block.is_some());
            match button {
                Button::Up => self.ops.conflict_index = self.ops.conflict_index.saturating_sub(1).max(lowest),
                Button::Down => self.ops.conflict_index = (self.ops.conflict_index + 1).min(2),
                Button::Mark => self.ops.conflict_for_all = !self.ops.conflict_for_all,
                Button::Open => self.resolve(self.ops.conflict_index),
                Button::Back => self.resolve(2),
                _ => return false,
            }
            self.dirty = true;
            return false;
        }
        if button == Button::Back {
            self.stop_job();
        }
        false
    }

    /// ○ Stop: the job ends after the file in hand. Confirm modals that
    /// run their own job call this too.
    pub(super) fn stop_job(&mut self) {
        let Some(job) = self.ops.job.as_mut() else { return };
        if job.stopping {
            return;
        }
        job.stopping = true;
        self.request(Request::Cancel);
        self.dirty = true;
    }

    fn resolve(&mut self, index: usize) {
        let choice = [Choice::Replace, Choice::KeepBoth, Choice::Skip][index.min(2)];
        let for_all = self.ops.conflict_for_all;
        if let Some(job) = self.ops.job.as_mut() {
            if choice == Choice::Replace && job.conflict.as_ref().is_some_and(|c| c.replace_block.is_some()) {
                return;
            }
            job.conflict = None;
        }
        self.request(Request::Resolve(choice, for_all));
    }

    /// × or the finger came off the hold bar before it filled.
    pub fn release(&mut self, button: Button) {
        if button == Button::Open {
            self.release_hold();
        }
    }

    pub fn release_hold(&mut self) {
        if self.ops.hold.take().is_some() {
            self.dirty = true;
        }
    }

    /// How long the open hold bar takes to fill.
    pub(super) fn hold_ms(&self) -> u32 {
        match self.ops.screens.last() {
            Some(Screen::Expert { .. }) => self.ops.settings.expert_hold_ms(),
            _ => self.ops.settings.hold_ms,
        }
    }

    /// How full the hold bar is, from 0 to 1.
    pub(super) fn hold_share(&self) -> f32 {
        self.ops.hold.map_or(0.0, |t| (t.elapsed().as_secs_f32() * 1000.0 / self.hold_ms() as f32).min(1.0))
    }

    /// Called every frame: fills the hold bar and confirms once it's full.
    /// Returns true when the screen needs drawing again.
    pub fn tick(&mut self, tree: &Tree) -> bool {
        self.fit_to(tree);
        if self.ops.hold.is_none() {
            return false;
        }
        if self.hold_share() >= 1.0 {
            self.ops.hold = None;
            self.confirm_held(tree);
            self.attach_scans(tree);
            return true;
        }
        self.draw_ops(tree);
        false
    }

    fn confirm_held(&mut self, tree: &Tree) {
        match self.ops.screens.last() {
            Some(Screen::Confirm { rows, .. }) => {
                let paths: Vec<String> = rows.iter().map(|r| r.path.clone()).collect();
                let mut job = Job::new(self.job_id(), Op::Delete, None, &paths, self.now());
                job.expert = self.expert();
                self.start_job(job);
            }
            Some(Screen::Expert { .. }) => {
                self.settings.set(EXPERT.key, "on");
                self.ops.screens.pop();
                self.say("Expert mode is on, so locked items show a caution line instead of a lock.");
            }
            _ => {}
        }
        if self.ops_open() {
            self.draw_ops(tree);
        }
    }

    pub(super) fn start_job(&mut self, job: Job) {
        self.ops.job = Some(JobView::new(&job));
        self.ops.screens = vec![Screen::Progress];
        self.request(Request::Start(job));
    }

    /// A job a confirm modal runs and draws itself, such as Extract or
    /// Install: no file operation screen opens, its progress is in
    /// `ops.job`, and `modal_job_ended` hears how it ended.
    pub(super) fn start_modal_job(&mut self, job: Job) {
        self.ops.job = Some(JobView { modal: true, ..JobView::new(&job) });
        self.ops.screens.clear();
        self.request(Request::Start(job));
    }

    /// A journal id: the time in microseconds, unique enough for one card.
    pub(super) fn job_id(&self) -> u64 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_micros() as u64)
    }

    pub(super) fn now(&self) -> u64 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
    }

    /// A tap on a file operation screen: rows select and act, the hold bar
    /// holds while the finger stays down.
    pub(super) fn tap_ops(&mut self, x: i32, y: i32, tree: &Tree) -> bool {
        let changed = self.tap_ops_on(x, y, tree);
        self.attach_scans(tree);
        changed
    }

    fn tap_ops_on(&mut self, x: i32, y: i32, tree: &Tree) -> bool {
        let Some(&(_, hit)) = self.ops.hits.iter().find(|(r, _)| r.contains(x, y)) else { return false };
        match hit {
            Hit::Hold => {
                if let Some(Screen::Expert { index }) = self.top() {
                    *index = 1;
                }
                self.ops.hold = Some(Instant::now());
                self.draw_ops(tree);
                false
            }
            Hit::Back => self.press_ops(Button::Back, tree),
            Hit::ForAll => self.press_ops(Button::Mark, tree),
            Hit::Device(i) => {
                if let Some(Screen::Dest(d)) = self.top() {
                    let step = i as i32 - d.device as i32;
                    self.dest_device(step);
                }
                self.draw_ops(tree);
                false
            }
            Hit::Row(i) => {
                let set = match self.top() {
                    Some(Screen::Dest(d)) => {
                        d.index = i;
                        true
                    }
                    Some(Screen::Name { index, .. } | Screen::Recovery { index, .. } | Screen::Expert { index }) => {
                        *index = i;
                        true
                    }
                    Some(Screen::Progress) => {
                        self.ops.conflict_index = i;
                        true
                    }
                    _ => false,
                };
                if set { self.press_ops(Button::Open, tree) } else { false }
            }
        }
    }

    // The destination picker

    fn dest(&mut self) -> Option<&mut Dest> {
        match self.ops.screens.last_mut() {
            Some(Screen::Dest(d)) => Some(d),
            _ => None,
        }
    }

    fn dest_device(&mut self, step: i32) {
        let Some(d) = self.dest() else { return };
        let n = d.devices.len() as i32;
        d.device = ((d.device as i32 + step).rem_euclid(n)) as usize;
        d.folder = format!("{}:", d.devices[d.device].device);
        d.new_folder = None;
        d.index = 0;
        let folder = d.folder.clone();
        let folders = self.list_folders(&folder);
        if let Some(d) = self.dest() {
            d.folders = folders;
        }
    }

    fn dest_pick(&mut self, index: usize) {
        let Some(d) = self.dest() else { return };
        if index == 0 {
            let folder = d.folder.clone();
            if let Err(e) = self.access().create_in(&folder) {
                self.say(&e.sentence());
                return;
            }
            let taken = self.names_in(&folder);
            self.ops.screens.push(Screen::Name {
                mode: NameMode::Pick(folder),
                value: "New folder".into(),
                original: String::new(),
                index: 0,
                keyboard: false,
                taken,
                caution: None,
            });
            return;
        }
        if index <= d.folders.len() {
            let next = join(&d.folder, &d.folders[index - 1]);
            if d.sources.iter().any(|(s, _)| same_name(s, &next)) {
                return;
            }
            d.folder = next.clone();
            d.index = 0;
            let folders = self.list_folders(&next);
            if let Some(d) = self.dest() {
                d.folders = folders;
            }
            return;
        }
        self.dest_run();
    }

    fn dest_up(&mut self) {
        let Some(d) = self.dest() else { return };
        if d.new_folder.take().is_some() {
            d.index = 0;
            let folder = d.folder.clone();
            let folders = self.list_folders(&folder);
            if let Some(d) = self.dest() {
                d.folders = folders;
            }
            return;
        }
        let Some(up) = parent(&d.folder).map(str::to_string) else {
            self.ops.screens.pop();
            return;
        };
        let from = file_name(&d.folder).to_string();
        d.folder = up.clone();
        let folders = self.list_folders(&up);
        if let Some(d) = self.dest() {
            d.index = folders.iter().position(|f| *f == from).map_or(0, |i| i + 1);
            d.folders = folders;
        }
    }

    pub(super) fn dest_path(d: &Dest) -> String {
        match &d.new_folder {
            Some(n) => join(&d.folder, n),
            None => d.folder.clone(),
        }
    }

    /// Bytes the destination device gains: everything for a copy, and what
    /// comes from another device for a move.
    pub(super) fn dest_need(d: &Dest) -> u64 {
        let dev = &d.devices[d.device].device;
        d.sources.iter().filter(|(s, _)| d.op == Op::Copy || !device(s).eq_ignore_ascii_case(dev)).map(|(_, b)| *b).sum()
    }

    /// Why the picker can't use the folder it shows, or `None`.
    pub(super) fn dest_block(&self, d: &Dest) -> Option<String> {
        let space = &d.devices[d.device];
        if let Err(e) = self.access().create_in(&d.folder) {
            return Some(e.sentence());
        }
        if d.new_folder.is_none() {
            if d.sources.iter().any(|(s, _)| is_inside(&d.folder, s)) {
                return Some("A folder can't go inside itself.".into());
            }
            if d.op == Op::Move && d.sources.iter().all(|(s, _)| parent(s).is_some_and(|p| same_name(p, &d.folder))) {
                return Some(if d.sources.len() > 1 { "They are already here." } else { "It is already here." }.into());
            }
        }
        let need = Self::dest_need(d);
        if need > space.free {
            return Some(format!("{} doesn't have room for it.", space.device));
        }
        None
    }

    fn dest_run(&mut self) {
        let Some(Screen::Dest(d)) = self.ops.screens.last() else { return };
        if let Some(why) = self.dest_block(d) {
            self.say(&why);
            return;
        }
        let paths: Vec<String> = d.sources.iter().map(|(s, _)| s.clone()).collect();
        let mut job = Job::new(self.job_id(), d.op, Some(Self::dest_path(d)), &paths, self.now());
        job.make_dest = d.new_folder.is_some();
        job.expert = self.expert();
        self.start_job(job);
    }

    // The name dialog

    pub(super) fn name_problem(&self) -> Option<String> {
        let Some(Screen::Name { mode, value, original, taken, .. }) = self.ops.screens.last() else { return None };
        if matches!(mode, NameMode::Rename(_)) && value == original {
            return Some("Type a new name first.".into());
        }
        name_error(value, taken)
    }

    pub(super) fn name_title(mode: &NameMode) -> (String, String) {
        match mode {
            NameMode::Rename(path) => (format!("Rename {}", file_name(path)), path.clone()),
            NameMode::Folder(p) | NameMode::Pick(p) => ("New folder".into(), format!("In {p}")),
        }
    }

    fn name_keyboard(&mut self) {
        let Some(Screen::Name { mode, value, keyboard, .. }) = self.ops.screens.last_mut() else { return };
        *keyboard = true;
        let (title, _) = Self::name_title(mode);
        let text = value.clone();
        self.request(Request::Keyboard { title, text });
    }

    fn name_finish(&mut self) {
        if let Some(problem) = self.name_problem() {
            self.say(&problem);
            return;
        }
        let Some(Screen::Name { mode, value, .. }) = self.ops.screens.pop() else { return };
        let name = value.trim().to_string();
        match mode {
            NameMode::Pick(_) => {
                if let Some(d) = self.dest() {
                    d.new_folder = Some(name);
                    d.folders.clear();
                    d.index = 1;
                }
            }
            NameMode::Rename(path) => {
                // The full check of what a folder holds runs on the worker,
                // like a move's: on a big folder it lists every file.
                let Some(folder) = parent(&path).map(str::to_string) else { return };
                let mut job = Job::new(self.job_id(), Op::Rename, Some(folder.clone()), &[path.clone()], self.now());
                job.items[0].name = name.clone();
                job.expert = self.expert();
                self.ops.renaming = Some((path, join(&folder, &name)));
                self.start_job(job);
            }
            NameMode::Folder(folder) => {
                let path = join(&folder, &name);
                // USB mode can't take the device while the folder is made.
                let _held = match crate::usb::lock::hold(&path) {
                    Ok(h) => h,
                    Err(why) => {
                        self.say(&why.to_string());
                        return;
                    }
                };
                let Some(card) = self.ops.card.as_mut() else { return };
                match card.make_dir(&path) {
                    Ok(()) => {
                        self.say(&format!("Made {path}."));
                        self.request(Request::Rescan(vec![folder.clone()]));
                    }
                    Err(e) => self.say(&e.describe()),
                }
            }
        }
    }

    /// One line of the file operation state for the trace.
    pub(super) fn ops_trace(&self) -> String {
        let Some(screen) = self.ops.screens.last() else { return "none".into() };
        let held = if self.ops.hold.is_some() { ":held" } else { "" };
        match screen {
            Screen::Dest(d) => format!("Dest:{}:{}:{}", d.op_name(), Self::dest_path(d), d.index),
            Screen::Name { mode, index, keyboard, value, .. } => {
                let kind = match mode {
                    NameMode::Rename(_) => "Rename",
                    NameMode::Folder(_) => "Folder",
                    NameMode::Pick(_) => "Pick",
                };
                format!("Name:{kind}:{index}:{}:{value}", if *keyboard { "kb" } else { "-" })
            }
            Screen::Confirm { rows, .. } => format!("Confirm:{}{held}", rows.len()),
            Screen::Progress => match &self.ops.job {
                Some(j) if j.conflict.is_some() => {
                    format!("Conflict:{}:{}", self.ops.conflict_index, if self.ops.conflict_for_all { "all" } else { "one" })
                }
                Some(j) => format!("Progress:{}{}", (j.progress.share(j.op) * 100.0).floor(), if j.stopping { ":stopping" } else { "" }),
                None => "Progress".into(),
            },
            Screen::Summary { summary, .. } => format!("Summary:{}", summary.title),
            Screen::Recovery { index, .. } => format!("Recovery:{index}"),
            Screen::Expert { index } => format!("Expert:{index}{held}"),
        }
    }
}

impl Dest {
    fn op_name(&self) -> &'static str {
        match self.op {
            Op::Copy => "Copy",
            Op::Move => "Move",
            _ => "Extract",
        }
    }
}

/// The Expert mode row in Settings. Changing it comes back as a confirm,
/// so turning it on can ask first.
const EXPERT: SettingRow = SettingRow {
    key: "expert_mode",
    section: Section::FileOperations,
    label: "Expert mode",
    hint: Some("Lets you change locked items, but ur0 stays read-only."),
    choices: &[SettingChoice::new("off", "Off"), SettingChoice::new("on", "On")],
    confirm: true,
};

/// Adds the file operations' rows to Settings.
pub(super) fn register(settings: &mut Settings) {
    settings.register(EXPERT);
}
