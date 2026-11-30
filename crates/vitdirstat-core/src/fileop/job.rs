//! The job: a list of items, each moved through its phases, with the
//! journal written before every phase change.
//!
//! Phases by operation, with the journal saved on each arrow:
//!
//! - Copy: Pending → (Clearing) → Copying → Done
//! - Move within a device: Pending → (Clearing) → Renaming → Done
//! - Move between devices: Pending → (Clearing) → Copying → Copied →
//!   Removing → Done. The original goes only after the copy is complete
//!   and its sizes match, so a crash can leave both copies, never neither.
//! - Delete: Pending → Removing → Done
//! - Extract: Pending → Copying (into staging) → (Clearing) → Placing → Done
//! - Install: Pending → Copying (into staging) → Placing → Done
//!
//! Clearing removes what a Replace replaces. Skipped and Failed end an
//! item early.

use super::access::{Access, Denied};
use super::fs::{DirEntry, Fs, FsError, TEMP_SUFFIX};
use super::names::{keep_both_name, same_name};
use super::paths::{device, file_name, is_inside, join, parent};

/// Where extract and install unpack before anything is put in place.
pub const STAGING: &str = "ux0:data/VitDirStat/staging";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Copy,
    Move,
    Delete,
    Extract,
    Install,
    /// A new name in the same folder: one rename, checked on the worker
    /// like a move, since it moves everything inside a folder too.
    Rename,
}

impl Op {
    fn code(self) -> u8 {
        self as u8
    }

    fn from_code(c: u8) -> Option<Op> {
        [Op::Copy, Op::Move, Op::Delete, Op::Extract, Op::Install, Op::Rename].get(c as usize).copied()
    }

    /// Whether the op writes at a destination folder.
    pub fn has_dest(self) -> bool {
        matches!(self, Op::Copy | Op::Move | Op::Extract | Op::Rename)
    }

    /// Whether the op removes or renames its sources, so they and
    /// everything in them must be allowed to change.
    pub fn changes_source(self) -> bool {
        matches!(self, Op::Move | Op::Delete | Op::Rename)
    }
}

/// What to do when the destination already has an item by that name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Replace,
    KeepBoth,
    Skip,
}

impl Choice {
    fn code(c: Option<Choice>) -> u8 {
        c.map_or(0, |c| c as u8 + 1)
    }

    fn from_code(c: u8) -> Option<Option<Choice>> {
        match c {
            0 => Some(None),
            1 => Some(Some(Choice::Replace)),
            2 => Some(Some(Choice::KeepBoth)),
            3 => Some(Some(Choice::Skip)),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Pending,
    /// Removing what was at the destination, for Replace.
    Clearing,
    /// Writing the copy at the destination, or unpacking into staging.
    Copying,
    /// Move between devices: the copy is complete and checked, and the
    /// original is untouched.
    Copied,
    /// Removing the original of a move, or the item of a delete.
    Removing,
    /// Move within a device: the one rename.
    Renaming,
    /// Extract and install: putting the staged files in place.
    Placing,
    Done,
    Skipped,
    Failed,
}

const PHASES: [Phase; 10] = [
    Phase::Pending,
    Phase::Clearing,
    Phase::Copying,
    Phase::Copied,
    Phase::Removing,
    Phase::Renaming,
    Phase::Placing,
    Phase::Done,
    Phase::Skipped,
    Phase::Failed,
];

impl Phase {
    /// Started and not ended: a crash here leaves work half done.
    pub fn is_in_flight(self) -> bool {
        !matches!(self, Phase::Pending | Phase::Done | Phase::Skipped | Phase::Failed)
    }

    pub fn is_ended(self) -> bool {
        matches!(self, Phase::Done | Phase::Skipped | Phase::Failed)
    }
}

/// Why an item failed: the path at fault and a sentence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub path: String,
    pub reason: String,
    /// The card is full, so every later item would fail too and the job
    /// stops. Not kept in the journal.
    pub full: bool,
}

impl Failure {
    pub fn new(path: &str, reason: &str) -> Failure {
        Failure { path: path.to_string(), reason: reason.to_string(), full: false }
    }

    pub fn fs(path: &str, e: FsError) -> Failure {
        Failure { path: path.to_string(), reason: e.describe(), full: e.is_no_space() }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    /// The file or folder the item acts on; for extract and install, the
    /// archive or package.
    pub src: String,
    /// Its name at the destination. Keep both changes it.
    pub name: String,
    pub is_dir: bool,
    /// Logical bytes and files, measured when the job is prepared. Extract
    /// and install set them to the unpacked size before.
    pub bytes: u64,
    pub files: u64,
    pub phase: Phase,
    pub choice: Option<Choice>,
    /// Something by this name was at the destination when the job was
    /// prepared.
    pub conflict: bool,
    /// Replace took away what was there.
    pub replaced: bool,
    pub failure: Option<Failure>,
    /// Stopped in the middle; not saved, since a stopped job ends.
    pub partial: bool,
    /// The scan's copy of the source (see [`crate::Tree::subtree`]), so
    /// preparing the job takes its size and checks its locks in memory
    /// instead of reading every folder on the card. Not saved.
    pub scanned: Option<crate::Tree>,
}

impl Item {
    pub fn new(src: &str) -> Item {
        Item {
            src: src.to_string(),
            name: file_name(src).to_string(),
            is_dir: false,
            bytes: 0,
            files: 0,
            phase: Phase::Pending,
            choice: None,
            conflict: false,
            replaced: false,
            failure: None,
            partial: false,
            scanned: None,
        }
    }
}

/// Where the job stands, for the progress screen.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    /// The item in hand.
    pub item: usize,
    pub done_bytes: u64,
    pub total_bytes: u64,
    pub done_files: u64,
    pub total_files: u64,
    /// The file in hand, or a step such as "Checking the copy".
    pub current: String,
}

impl Progress {
    /// Share done, by files for a delete and by bytes otherwise; 0 until
    /// the job is measured.
    pub fn share(&self, op: Op) -> f64 {
        let (done, total) =
            if op == Op::Delete { (self.done_files, self.total_files) } else { (self.done_bytes, self.total_bytes) };
        if total == 0 { 0.0 } else { (done as f64 / total as f64).min(1.0) }
    }
}

/// What a run of the job ended on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Run {
    /// Item `n` has a name conflict and no choice; call [`Job::resolve`],
    /// then run again.
    Conflict(usize),
    /// Every item ended, or the job was stopped; the journal is gone.
    Finished,
    /// The journal couldn't be written, or the card is full, so the job
    /// stopped before its next change. [`Job::halted`] says why.
    Halted,
}

/// What the frontend does for the job.
pub trait Hooks {
    /// Writes the journal, or removes it for `None`. The job halts on an
    /// error, before its next change.
    fn save(&mut self, journal: Option<&[u8]>) -> Result<(), FsError>;
    /// Called after each file and each phase.
    fn progress(&mut self, p: &Progress);
    /// False once the person asked to stop. The job stops after the file
    /// in hand.
    fn keep_going(&mut self) -> bool;
}

/// Fills staging for extract and install. Implemented by the archive and
/// package code.
pub trait Producer {
    /// Writes item `item`'s files into `into`, an empty folder in staging,
    /// telling `progress` the bytes written so far and the file in hand.
    fn produce(&mut self, fs: &mut dyn Fs, item: &Item, into: &str, progress: &mut dyn FnMut(u64, &str)) -> Result<(), Failure>;

    /// Install only: takes the complete staged folder, such as by promoting
    /// it. The engine removes what is left of staging afterwards.
    fn install(&mut self, _fs: &mut dyn Fs, _item: &Item, _staged: &str) -> Result<(), Failure> {
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Job {
    /// Chosen by the caller; also names the job's staging folder.
    pub id: u64,
    pub op: Op,
    /// The destination folder for copy, move and extract.
    pub dest: Option<String>,
    /// The destination folder is new and gets made first.
    pub make_dest: bool,
    pub expert: bool,
    /// Seconds since the Unix epoch, for the launch screen.
    pub started_at: u64,
    pub items: Vec<Item>,
    /// "Do this for all conflicts".
    pub for_all: Option<Choice>,
    /// The person stopped it, from the progress screen or at launch.
    pub stopped: bool,
    /// Why the job halted, if it did.
    pub halted: Option<String>,
    /// Loaded from a journal at launch.
    pub recovered: bool,
    pub progress: Progress,
    prepared: bool,
    journaled: bool,
    /// A job from the journal passed [`Job::verify`].
    verified: bool,
}

/// What `Job::step` asks the run loop to do next.
enum Next {
    Continue,
    Conflict,
    Halt(String),
    /// The card is full: the job stops and says so.
    Full,
}

impl Job {
    pub fn new(id: u64, op: Op, dest: Option<String>, sources: &[String], started_at: u64) -> Job {
        Job {
            id,
            op,
            dest,
            make_dest: false,
            expert: false,
            started_at,
            items: sources
                .iter()
                .map(|s| {
                    let mut item = Item::new(s);
                    // Extract unpacks into a folder named after the archive.
                    if op == Op::Extract {
                        item.name = super::names::stem(file_name(s)).to_string();
                    }
                    item
                })
                .collect(),
            for_all: None,
            stopped: false,
            halted: None,
            recovered: false,
            progress: Progress::default(),
            prepared: false,
            journaled: false,
            verified: false,
        }
    }

    /// This job's folder in staging.
    pub fn staging(&self) -> String {
        format!("{STAGING}/{}", self.id)
    }

    fn staged(&self, i: usize) -> String {
        format!("{}/{i}", self.staging())
    }

    fn dest_of(&self, i: usize) -> String {
        join(self.dest.as_deref().unwrap_or(""), &self.items[i].name)
    }

    fn same_device(&self, i: usize) -> bool {
        self.dest.as_deref().is_some_and(|d| device(d).eq_ignore_ascii_case(device(&self.items[i].src)))
    }

    /// The item a conflict waits on, if any.
    pub fn conflict(&self) -> Option<usize> {
        self.items.iter().position(|it| it.phase == Phase::Pending && it.conflict && it.choice.is_none() && self.for_all.is_none())
    }

    /// Conflicts found while preparing that come after item `i`.
    pub fn conflicts_after(&self, i: usize) -> usize {
        self.items.iter().skip(i + 1).filter(|it| it.phase == Phase::Pending && it.conflict).count()
    }

    /// Why Replace isn't allowed for item `i`, or `None`.
    pub fn replace_block(&self, fs: &mut dyn Fs, access: &Access, i: usize) -> Option<String> {
        let dst = self.dest_of(i);
        if same_name(&dst, &self.items[i].src) {
            return Some("It is the same item.".into());
        }
        // Replace removes what is there first, so a source inside it would
        // go too: a copy or an extract as surely as a move.
        if is_inside(&self.items[i].src, &dst) {
            return Some("It is inside the item there.".into());
        }
        let is_dir = fs.stat(&dst).is_ok_and(|m| m.is_dir);
        match access.change(&dst, is_dir) {
            Err(d) => Some(d.sentence()),
            Ok(_) => self.blocked_inside(fs, access, &dst).map(|d| d.sentence()),
        }
    }

    /// Sets the choice for item `i`'s conflict; with `for_all`, for every
    /// later conflict too.
    pub fn resolve(&mut self, i: usize, choice: Choice, for_all: bool) {
        if let Some(item) = self.items.get_mut(i) {
            item.choice = Some(choice);
        }
        if for_all {
            self.for_all = Some(choice);
        }
    }

    /// Measures every item, checks what it may do and finds conflicts.
    /// Changes nothing on the card. [`Job::run`] calls it first.
    pub fn prepare(&mut self, fs: &mut dyn Fs, access: &Access, hooks: &mut dyn Hooks) {
        if self.prepared {
            return;
        }
        self.progress.current = "Checking what to do".into();
        hooks.progress(&self.progress);
        let mut seen: Vec<String> = Vec::new();
        for i in 0..self.items.len() {
            if self.items[i].phase != Phase::Pending {
                continue;
            }
            if let Err(f) = self.check(fs, access, hooks, i, &seen) {
                let item = &mut self.items[i];
                item.phase = Phase::Failed;
                item.failure = Some(f);
            }
            seen.push(self.items[i].src.clone());
        }
        self.progress.total_bytes = self.items.iter().map(|it| it.bytes).sum();
        self.progress.total_files = self.items.iter().map(|it| it.files).sum();
        self.prepared = true;
    }

    fn check(&mut self, fs: &mut dyn Fs, access: &Access, hooks: &mut dyn Hooks, i: usize, seen: &[String]) -> Result<(), Failure> {
        let src = self.items[i].src.clone();
        let fail = |reason: String| Failure::new(&src, &reason);
        if seen.iter().any(|s| is_inside(&src, s)) {
            return Err(fail("Its folder is in this job already.".into()));
        }
        let meta = fs.stat(&src).map_err(|e| Failure::fs(&src, e))?;
        self.items[i].is_dir = meta.is_dir || matches!(self.op, Op::Extract | Op::Install);
        let changes_source = self.op.changes_source();
        if changes_source {
            access.change(&src, meta.is_dir).map_err(|d| fail(d.sentence()))?;
        } else {
            access.read(&src).map_err(|d| fail(d.sentence()))?;
        }
        if let Some(dest) = self.dest.clone().filter(|_| self.op.has_dest()) {
            access.create_in(&dest).map_err(|d| fail(d.sentence()))?;
            if self.op == Op::Rename {
                if !parent(&src).is_some_and(|p| same_name(p, &dest)) {
                    return Err(fail("A rename stays in its folder.".into()));
                }
                if let Some(why) = super::names::name_error::<&str>(&self.items[i].name, &[]) {
                    return Err(fail(why));
                }
            } else if meta.is_dir && is_inside(&dest, &src) {
                return Err(fail("A folder can't go inside itself.".into()));
            }
            if self.op == Op::Move && parent(&src).is_some_and(|p| same_name(p, &dest)) {
                return Err(fail("It is already here.".into()));
            }
            self.items[i].conflict = fs.stat(&self.dest_of(i)).is_ok();
        }
        if matches!(self.op, Op::Extract | Op::Install) {
            if self.items[i].bytes == 0 {
                self.items[i].bytes = meta.size;
                self.items[i].files = 1;
            }
            return Ok(());
        }
        if let Some(sub) = self.items[i].scanned.take() {
            if sub.node(sub.root()).is_dir() == meta.is_dir {
                let progress = &mut self.progress;
                let known = from_scan(&sub, access, changes_source, &mut |n| {
                    progress.current = format!("Checking {n} of {} files", sub.node(sub.root()).files);
                    hooks.progress(progress);
                });
                if let Some(known) = known {
                    let (bytes, files) = known.map_err(|d| fail(d.sentence()))?;
                    let item = &mut self.items[i];
                    (item.bytes, item.files) = if meta.is_dir { (bytes, files) } else { (meta.size, 1) };
                    return Ok(());
                }
            }
        }
        let (mut bytes, mut files) = (0u64, 0u64);
        let mut blocked = None;
        let progress = &mut self.progress;
        // Stops at the first locked item: the item fails, and its size no
        // longer matters.
        walk_until(fs, &src, usize::MAX, &mut |path, e| {
            if !e.is_dir {
                bytes = bytes.saturating_add(e.size);
                files += 1;
                if files % CHECK_EVERY == 0 {
                    progress.current = format!("Checking {files} files");
                    hooks.progress(progress);
                }
            }
            if changes_source {
                if let Err(d) = access.change(path, e.is_dir) {
                    blocked = Some(Denied::Holds(path.to_string(), Box::new(d)));
                    return false;
                }
            }
            true
        })
        .map_err(|(path, e)| Failure::fs(&path, e))?;
        if let Some(d) = blocked {
            return Err(fail(d.sentence()));
        }
        if !meta.is_dir {
            (bytes, files) = (meta.size, 1);
        }
        let item = &mut self.items[i];
        (item.bytes, item.files) = (bytes, files);
        Ok(())
    }

    /// The first thing inside `path` that can't change, if any.
    fn blocked_inside(&self, fs: &mut dyn Fs, access: &Access, path: &str) -> Option<Denied> {
        blocked_within(fs, access, path)
    }

    /// Every device the job reads or writes, lower case, ux0 always among
    /// them: the journal and the staging live there whatever the items are.
    pub fn devices(&self) -> Vec<String> {
        let mut out = vec![device(STAGING).to_ascii_lowercase()];
        for path in self.items.iter().map(|i| i.src.as_str()).chain(self.dest.as_deref()) {
            let d = device(path).to_ascii_lowercase();
            if !d.is_empty() && !out.contains(&d) {
                out.push(d);
            }
        }
        out
    }

    fn save(&mut self, hooks: &mut dyn Hooks) -> Result<(), String> {
        hooks.save(Some(&self.encode())).map_err(|e| format!("The journal couldn't be saved because {}", because(&e.describe())))?;
        self.journaled = true;
        Ok(())
    }

    fn set_phase(&mut self, i: usize, phase: Phase, hooks: &mut dyn Hooks) -> Result<(), String> {
        self.items[i].phase = phase;
        self.save(hooks)
    }

    /// Works through the items until they all end, a conflict needs an
    /// answer, the person stops it or the job halts. Run it again after
    /// [`Job::resolve`]. `producer` fills staging for extract and install.
    pub fn run(&mut self, fs: &mut dyn Fs, access: &Access, hooks: &mut dyn Hooks, mut producer: Option<&mut (dyn Producer + '_)>) -> Run {
        if let Some(refused) = self.check_recovered(fs, access, hooks) {
            return refused;
        }
        self.prepare(fs, access, hooks);
        if self.halted.is_some() {
            return Run::Halted;
        }
        if !self.journaled {
            if let Err(why) = self.save(hooks) {
                self.halted = Some(why);
                return Run::Halted;
            }
        }
        if self.make_dest {
            if let Some(dest) = self.dest.clone() {
                if let Err(e) = make_dir_ok(fs, &dest) {
                    self.halted = Some(format!("{dest} couldn't be made because {}", because(&e.describe())));
                    return Run::Halted;
                }
            }
        }
        for i in 0..self.items.len() {
            if self.items[i].phase.is_ended() {
                continue;
            }
            if !self.stopped && !hooks.keep_going() {
                self.stopped = true;
            }
            if self.stopped {
                break;
            }
            self.progress.item = i;
            let base = (self.progress.done_bytes, self.progress.done_files);
            loop {
                match self.step(fs, access, hooks, i, producer.as_deref_mut()) {
                    Next::Continue if self.items[i].phase.is_ended() || self.stopped => break,
                    Next::Continue => {}
                    Next::Conflict => {
                        (self.progress.done_bytes, self.progress.done_files) = base;
                        return Run::Conflict(i);
                    }
                    Next::Halt(why) => {
                        self.halted = Some(why);
                        return Run::Halted;
                    }
                    Next::Full => {
                        self.halted = Some(FsError::NO_SPACE.describe());
                        self.stopped = true;
                        break;
                    }
                }
            }
            // Whatever the item did, the bar counts it whole once it ends,
            // and not at all when it was stopped and undone.
            let it = &self.items[i];
            (self.progress.done_bytes, self.progress.done_files) = if it.phase.is_ended() {
                (base.0.saturating_add(it.bytes), base.1.saturating_add(it.files))
            } else {
                base
            };
            hooks.progress(&self.progress);
        }
        self.end(fs, hooks)
    }

    /// Removes staging and the journal once every item has ended or the
    /// job was stopped.
    fn end(&mut self, fs: &mut dyn Fs, hooks: &mut dyn Hooks) -> Run {
        if matches!(self.op, Op::Extract | Op::Install) {
            let _ = remove_tree(fs, &self.staging(), &mut |_| {});
        }
        self.progress.current.clear();
        hooks.progress(&self.progress);
        match hooks.save(None) {
            Ok(()) => Run::Finished,
            Err(e) => {
                self.halted = Some(format!("The journal couldn't be removed because {}", because(&e.describe())));
                Run::Halted
            }
        }
    }

    /// One phase of item `i`.
    fn step(&mut self, fs: &mut dyn Fs, access: &Access, hooks: &mut dyn Hooks, i: usize, producer: Option<&mut (dyn Producer + '_)>) -> Next {
        let phase = self.items[i].phase;
        let result = match phase {
            Phase::Pending => return self.begin(fs, access, hooks, i),
            Phase::Clearing => self.clear(fs, hooks, i),
            Phase::Copying if matches!(self.op, Op::Extract | Op::Install) => self.stage(fs, hooks, i, producer),
            Phase::Copying => self.copy(fs, hooks, i),
            Phase::Copied => self.set_phase(i, Phase::Removing, hooks).map(|()| Ok(())),
            Phase::Removing => self.remove_source(fs, hooks, i),
            Phase::Renaming => self.rename(fs, hooks, i),
            Phase::Placing => self.place(fs, hooks, i, producer),
            Phase::Done | Phase::Skipped | Phase::Failed => return Next::Continue,
        };
        match result {
            Err(why) => Next::Halt(why),
            Ok(Ok(())) => Next::Continue,
            Ok(Err(f)) => self.fail(fs, hooks, i, f),
        }
    }

    /// An item failed: tidy what it half did, record it and go on, or halt
    /// when the card is full, since every later item would fail too.
    fn fail(&mut self, fs: &mut dyn Fs, hooks: &mut dyn Hooks, i: usize, f: Failure) -> Next {
        let full = f.full;
        self.undo(fs, i);
        let item = &mut self.items[i];
        item.phase = Phase::Failed;
        item.failure = Some(f);
        if let Err(why) = self.save(hooks) {
            return Next::Halt(why);
        }
        if full {
            return Next::Full;
        }
        Next::Continue
    }

    /// Removes what an unfinished item left at the destination, so a
    /// failed or stopped copy leaves no half copy. A move's original is
    /// never touched here.
    fn undo(&mut self, fs: &mut dyn Fs, i: usize) {
        let phase = self.items[i].phase;
        match (self.op, phase) {
            (Op::Copy | Op::Move, Phase::Copying) => {
                let dst = self.dest_of(i);
                let _ = remove_tree(fs, &dst, &mut |_| {});
                // A single file's temporary copy sits beside it.
                let _ = remove_tree(fs, &format!("{dst}{TEMP_SUFFIX}"), &mut |_| {});
            }
            (Op::Extract | Op::Install, Phase::Copying | Phase::Placing) => {
                let _ = remove_tree(fs, &self.staged(i), &mut |_| {});
                // Only an extract places anything at a destination; an
                // install has none, and its staged folder is all there is.
                if self.op == Op::Extract && phase == Phase::Placing && !self.same_device_staging() && self.dest.is_some() {
                    let _ = remove_tree(fs, &self.dest_of(i), &mut |_| {});
                }
            }
            _ => {}
        }
    }

    fn same_device_staging(&self) -> bool {
        self.dest.as_deref().is_some_and(|d| device(d).eq_ignore_ascii_case(device(STAGING)))
    }

    /// Pending: settles a name conflict, then starts the first phase that
    /// changes something.
    fn begin(&mut self, fs: &mut dyn Fs, access: &Access, hooks: &mut dyn Hooks, i: usize) -> Next {
        let mut replace = false;
        if self.op.has_dest() {
            match self.settle_conflict(fs, access, i) {
                Some(Some(r)) => replace = r,
                Some(None) => return Next::Conflict,
                None if self.items[i].failure.is_some() => {
                    self.items[i].phase = Phase::Failed;
                    return self.saved(hooks);
                }
                None => {
                    self.items[i].phase = Phase::Skipped;
                    return self.saved(hooks);
                }
            }
        }
        self.items[i].replaced = replace;
        let next = match self.op {
            Op::Copy | Op::Move if replace => Phase::Clearing,
            // Extract unpacks first and clears what it replaces after.
            Op::Copy => Phase::Copying,
            Op::Move if self.same_device(i) => Phase::Renaming,
            Op::Move => Phase::Copying,
            Op::Rename => Phase::Renaming,
            Op::Delete => Phase::Removing,
            Op::Extract | Op::Install => Phase::Copying,
        };
        self.items[i].phase = next;
        self.saved(hooks)
    }

    fn saved(&mut self, hooks: &mut dyn Hooks) -> Next {
        match self.save(hooks) {
            Ok(()) => Next::Continue,
            Err(why) => Next::Halt(why),
        }
    }

    /// Looks at the destination for item `i`. `Some(Some(replace))` to go
    /// ahead, `Some(None)` to ask, `None` to skip. Keep both renames the
    /// item; a Replace that isn't allowed becomes Keep both.
    fn settle_conflict(&mut self, fs: &mut dyn Fs, access: &Access, i: usize) -> Option<Option<bool>> {
        if fs.stat(&self.dest_of(i)).is_err() {
            return Some(Some(false));
        }
        // A rename's dialog already refused names in use; one that turns up
        // since, other than the item itself in another case, fails it.
        if self.op == Op::Rename {
            if same_name(&self.dest_of(i), &self.items[i].src) {
                return Some(Some(false));
            }
            self.items[i].failure = Some(Failure::new(&self.dest_of(i), "Something with that name is already there."));
            return None;
        }
        self.items[i].conflict = true;
        let Some(choice) = self.items[i].choice.or(self.for_all) else { return Some(None) };
        let choice = match choice {
            Choice::Replace if self.replace_block(fs, access, i).is_some() => Choice::KeepBoth,
            c => c,
        };
        self.items[i].choice = Some(choice);
        match choice {
            Choice::Skip => None,
            Choice::Replace => Some(Some(true)),
            Choice::KeepBoth => {
                let taken = names_in(fs, self.dest.as_deref().unwrap_or(""));
                self.items[i].name = keep_both_name(&self.items[i].name, &taken);
                Some(Some(false))
            }
        }
    }

    /// Counts a skipped or failed item's bytes as done, so the bar still
    /// reaches the end.
    fn count_item(&mut self, i: usize) {
        self.progress.done_bytes = self.progress.done_bytes.saturating_add(self.items[i].bytes);
        self.progress.done_files = self.progress.done_files.saturating_add(self.items[i].files);
    }

    /// Clearing: removes what Replace replaces, then moves on.
    fn clear(&mut self, fs: &mut dyn Fs, hooks: &mut dyn Hooks, i: usize) -> Result<Result<(), Failure>, String> {
        let dst = self.dest_of(i);
        self.progress.current = format!("Removing the old {}", self.items[i].name);
        hooks.progress(&self.progress);
        if let Err((path, e)) = remove_tree(fs, &dst, &mut |_| {}) {
            return Ok(Err(Failure::fs(&path, e)));
        }
        let next = match self.op {
            Op::Move if self.same_device(i) => Phase::Renaming,
            Op::Extract => Phase::Placing,
            _ => Phase::Copying,
        };
        self.set_phase(i, next, hooks)?;
        Ok(Ok(()))
    }

    /// Copying: writes the copy, then checks it against the original.
    fn copy(&mut self, fs: &mut dyn Fs, hooks: &mut dyn Hooks, i: usize) -> Result<Result<(), Failure>, String> {
        let (src, dst) = (self.items[i].src.clone(), self.dest_of(i));
        match copy_tree(fs, &src, &dst, &mut self.progress, hooks) {
            Ok(()) => {}
            Err(CopyStop::Stopped) => {
                self.stopped = true;
                self.undo(fs, i);
                self.items[i].partial = true;
                self.items[i].phase = Phase::Pending;
                return Ok(Ok(()));
            }
            Err(CopyStop::Failed(f)) => return Ok(Err(f)),
        }
        self.progress.current = "Checking the copy".into();
        hooks.progress(&self.progress);
        if let Err(f) = compare_tree(fs, &src, &dst) {
            return Ok(Err(f));
        }
        let next = if self.op == Op::Move { Phase::Copied } else { Phase::Done };
        self.set_phase(i, next, hooks)?;
        Ok(Ok(()))
    }

    /// Removing: the original of a move, or the item of a delete.
    fn remove_source(&mut self, fs: &mut dyn Fs, hooks: &mut dyn Hooks, i: usize) -> Result<Result<(), Failure>, String> {
        let src = self.items[i].src.clone();
        let is_delete = self.op == Op::Delete;
        let mut stopped = false;
        let result = {
            let progress = &mut self.progress;
            remove_tree_until(fs, &src, &mut |path: &str, size: u64| {
                progress.current = path.to_string();
                if is_delete {
                    progress.done_files += 1;
                    progress.done_bytes = progress.done_bytes.saturating_add(size);
                }
                hooks.progress(progress);
                // A move finishes removing its original, so the item is
                // never left in both places half each.
                if is_delete && !hooks.keep_going() {
                    stopped = true;
                    return false;
                }
                true
            })
        };
        match result {
            Ok(true) => {}
            Ok(false) => {
                self.stopped = true;
                self.items[i].partial = stopped;
                self.items[i].phase = Phase::Pending;
                return Ok(Ok(()));
            }
            Err((path, e)) => return Ok(Err(Failure::fs(&path, e))),
        }
        self.set_phase(i, Phase::Done, hooks)?;
        Ok(Ok(()))
    }

    /// Renaming: a move within one device.
    fn rename(&mut self, fs: &mut dyn Fs, hooks: &mut dyn Hooks, i: usize) -> Result<Result<(), Failure>, String> {
        let (src, dst) = (self.items[i].src.clone(), self.dest_of(i));
        self.progress.current = src.clone();
        hooks.progress(&self.progress);
        // The card sees two spellings of one name as the same, so a change
        // of case alone goes through a temporary name.
        if src != dst && same_name(&src, &dst) {
            let step = format!("{dst}{TEMP_SUFFIX}");
            let first = if fs.stat(&step).is_ok() { Ok(()) } else { fs.rename(&src, &step) };
            if let Err(e) = first.and_then(|()| fs.rename(&step, &dst)) {
                let _ = fs.rename(&step, &src);
                return Ok(Err(Failure::fs(&src, e)));
            }
            self.set_phase(i, Phase::Done, hooks)?;
            return Ok(Ok(()));
        }
        if let Err(e) = fs.rename(&src, &dst) {
            // After a crash the rename may have happened already.
            if !(fs.stat(&src).is_err() && fs.stat(&dst).is_ok()) {
                return Ok(Err(Failure::fs(&src, e)));
            }
        }
        self.set_phase(i, Phase::Done, hooks)?;
        Ok(Ok(()))
    }

    /// Copying for extract and install: the producer fills staging.
    fn stage(&mut self, fs: &mut dyn Fs, hooks: &mut dyn Hooks, i: usize, producer: Option<&mut (dyn Producer + '_)>) -> Result<Result<(), Failure>, String> {
        let staged = self.staged(i);
        let Some(producer) = producer else {
            return Ok(Err(Failure::new(&self.items[i].src, "Nothing can unpack it.")));
        };
        // A crash may have left part of it; unpacking starts again clean.
        if let Err((path, e)) = remove_tree(fs, &staged, &mut |_| {}) {
            return Ok(Err(Failure::fs(&path, e)));
        }
        for dir in [STAGING.to_string(), self.staging(), staged.clone()] {
            if let Err(e) = make_dir_ok(fs, &dir) {
                return Ok(Err(Failure::fs(&dir, e)));
            }
        }
        let base = self.progress.done_bytes;
        let item = self.items[i].clone();
        let result = {
            let progress = &mut self.progress;
            producer.produce(fs, &item, &staged, &mut |bytes, path| {
                progress.done_bytes = base.saturating_add(bytes);
                progress.current = path.to_string();
                hooks.progress(progress);
            })
        };
        if let Err(f) = result {
            return Ok(Err(f));
        }
        let next = if self.items[i].replaced { Phase::Clearing } else { Phase::Placing };
        self.set_phase(i, next, hooks)?;
        Ok(Ok(()))
    }

    /// Placing: moves the staged files to the destination, or hands them
    /// to the installer.
    fn place(&mut self, fs: &mut dyn Fs, hooks: &mut dyn Hooks, i: usize, producer: Option<&mut (dyn Producer + '_)>) -> Result<Result<(), Failure>, String> {
        let staged = self.staged(i);
        if self.op == Op::Install {
            let Some(producer) = producer else {
                return Ok(Err(Failure::new(&self.items[i].src, "Nothing can install it.")));
            };
            let item = self.items[i].clone();
            if let Err(f) = producer.install(fs, &item, &staged) {
                return Ok(Err(f));
            }
            let _ = remove_tree(fs, &staged, &mut |_| {});
            self.set_phase(i, Phase::Done, hooks)?;
            return Ok(Ok(()));
        }
        let dst = self.dest_of(i);
        // After a cut while staging was being cleared, the placed copy is
        // complete and staging is partly or wholly gone.
        if fs.stat(&staged).is_err_and(FsError::is_not_found) && fs.stat(&dst).is_ok() {
            self.set_phase(i, Phase::Done, hooks)?;
            return Ok(Ok(()));
        }
        if self.same_device_staging() {
            if let Err(e) = fs.rename(&staged, &dst) {
                if !(fs.stat(&staged).is_err() && fs.stat(&dst).is_ok()) {
                    return Ok(Err(Failure::fs(&dst, e)));
                }
            }
        } else {
            // Placing always finishes; the person's stop waits for it.
            if let Err(CopyStop::Failed(f)) = copy_tree(fs, &staged, &dst, &mut Progress::default(), &mut Quiet) {
                return Ok(Err(f));
            }
            if let Err(f) = compare_tree(fs, &staged, &dst) {
                return Ok(Err(f));
            }
            let _ = remove_tree(fs, &staged, &mut |_| {});
        }
        self.set_phase(i, Phase::Done, hooks)?;
        Ok(Ok(()))
    }

    /// Settles a journal found at launch: a rename the crash may have
    /// finished is checked on the card. Returns true when any item was left
    /// half done or not started, which is when the launch screen offers to
    /// finish or stop.
    pub fn settle(&mut self, fs: &mut dyn Fs) -> bool {
        self.recovered = true;
        self.prepared = true;
        self.journaled = true;
        for i in 0..self.items.len() {
            if self.items[i].phase == Phase::Renaming && fs.stat(&self.items[i].src).is_err() && fs.stat(&self.dest_of(i)).is_ok() {
                self.items[i].phase = Phase::Done;
            }
        }
        self.progress.total_bytes = self.items.iter().map(|it| it.bytes).sum();
        self.progress.total_files = self.items.iter().map(|it| it.files).sum();
        for i in 0..self.items.len() {
            if self.items[i].phase.is_ended() {
                self.count_item(i);
            }
        }
        self.items.iter().any(|it| !it.phase.is_ended())
    }

    /// Stop, from the launch screen: undoes each half-done item so every
    /// file is in one place, leaves the rest, and removes the journal.
    /// A move whose original was being removed finishes removing it, since
    /// the copy is the only complete one.
    pub fn stop(&mut self, fs: &mut dyn Fs, access: &Access, hooks: &mut dyn Hooks) -> Run {
        if let Some(refused) = self.check_recovered(fs, access, hooks) {
            return refused;
        }
        self.stopped = true;
        for i in 0..self.items.len() {
            match (self.op, self.items[i].phase) {
                (Op::Move, Phase::Copied) => {
                    let _ = remove_tree(fs, &self.dest_of(i), &mut |_| {});
                    self.items[i].phase = Phase::Pending;
                }
                (Op::Move, Phase::Removing) => {
                    match remove_tree(fs, &self.items[i].src.clone(), &mut |_| {}) {
                        Ok(()) => self.items[i].phase = Phase::Done,
                        Err((path, e)) => {
                            self.items[i].phase = Phase::Failed;
                            self.items[i].failure = Some(Failure::fs(&path, e));
                        }
                    }
                }
                (_, Phase::Clearing | Phase::Copying | Phase::Placing) => {
                    self.undo(fs, i);
                    self.items[i].partial = true;
                    self.items[i].phase = Phase::Pending;
                }
                (Op::Delete, Phase::Removing) => {
                    self.items[i].partial = true;
                    self.items[i].phase = Phase::Pending;
                }
                _ => {}
            }
        }
        self.end(fs, hooks)
    }

    /// Checks a job read back from the journal before Finish or Stop acts
    /// on it, the way [`Job::prepare`] checks a new one. The journal is a
    /// file anything can write, so nothing in it is trusted: every item not
    /// yet ended must name plain paths, and pass the protection rules for
    /// what Finish or Stop would do to it, inside folders too. `access`
    /// must come from the current settings, never from the journal's own
    /// Expert mode flag.
    pub fn verify(&self, fs: &mut dyn Fs, access: &Access) -> Result<(), String> {
        let refuse = |path: &str, why: String| Err(format!("{path}: {why}"));
        if let Some(dest) = self.dest.as_deref().filter(|_| self.op.has_dest()) {
            if !plain_path(dest) {
                return refuse(dest, "not a plain path.".into());
            }
        }
        for i in 0..self.items.len() {
            let item = &self.items[i];
            if item.phase.is_ended() {
                continue;
            }
            if !plain_path(&item.src) || parent(&item.src).is_none() {
                return refuse(&item.src, "not a plain path.".into());
            }
            let changes_source = self.op.changes_source();
            let src_dir = fs.stat(&item.src).map(|m| m.is_dir).ok();
            if changes_source {
                if let Some(is_dir) = src_dir {
                    if let Err(d) = access.change(&item.src, is_dir) {
                        return refuse(&item.src, d.sentence());
                    }
                    if let Some(d) = self.blocked_inside(fs, access, &item.src) {
                        return refuse(&item.src, d.sentence());
                    }
                } else if let Err(d) = access.change(&item.src, false) {
                    // Gone or unreadable: the path alone still has to be one
                    // that may change.
                    return refuse(&item.src, d.sentence());
                }
            } else if let Err(d) = access.read(&item.src) {
                return refuse(&item.src, d.sentence());
            }
            if !self.op.has_dest() {
                continue;
            }
            if let Some(why) = super::names::name_error::<&str>(&item.name, &[]) {
                return refuse(&item.name, why);
            }
            let dest = self.dest.as_deref().unwrap_or("");
            if let Err(d) = access.create_in(dest) {
                return refuse(dest, d.sentence());
            }
            // What is at the destination now is what Finish or Stop may
            // remove: what a Replace clears, or the partial copy.
            let dst = self.dest_of(i);
            // These phases remove what is at the destination, which must not
            // hold the source. A Pending item still settles its conflict.
            let removes_dst = matches!(item.phase, Phase::Clearing | Phase::Copying | Phase::Placing | Phase::Copied);
            if removes_dst && is_inside(&item.src, &dst) {
                return refuse(&dst, "It holds the item being copied.".into());
            }
            if let Ok(m) = fs.stat(&dst) {
                if let Err(d) = access.change(&dst, m.is_dir) {
                    return refuse(&dst, d.sentence());
                }
                if let Some(d) = self.blocked_inside(fs, access, &dst) {
                    return refuse(&dst, d.sentence());
                }
            }
        }
        Ok(())
    }

    /// For a job from the journal: [`Job::verify`] once, and on a refusal,
    /// ends the job without changing anything and removes the journal, so
    /// it isn't offered again.
    fn check_recovered(&mut self, fs: &mut dyn Fs, access: &Access, hooks: &mut dyn Hooks) -> Option<Run> {
        if !self.recovered || self.verified {
            return None;
        }
        match self.verify(fs, access) {
            Ok(()) => {
                self.verified = true;
                None
            }
            Err(why) => {
                self.stopped = true;
                self.halted = Some(format!("VitDirStat won't act on this journal because {}", because(&why)));
                let _ = hooks.save(None);
                Some(Run::Finished)
            }
        }
    }

    /// Bytes freed on the source device by the items done: a delete's
    /// items, or a move's between devices.
    pub fn freed(&self) -> u64 {
        self.items
            .iter()
            .enumerate()
            .filter(|(i, it)| it.phase == Phase::Done && (self.op == Op::Delete || (self.op == Op::Move && !self.same_device(*i))))
            .map(|(_, it)| it.bytes)
            .sum()
    }

    // The journal: little-endian, the magic `VDSF`, a u16 version, then
    // the fields in the order below, strings as a u32 length and UTF-8,
    // and a 64-bit FNV-1a checksum of everything before it.

    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer(Vec::with_capacity(64 + self.items.len() * 64));
        w.0.extend_from_slice(MAGIC);
        w.u16(VERSION);
        w.u64(self.id);
        w.u8(self.op.code());
        w.u64(self.started_at);
        w.u8(u8::from(self.expert) | u8::from(self.make_dest) << 1 | u8::from(self.stopped) << 2);
        w.u8(Choice::code(self.for_all));
        w.opt_str(self.dest.as_deref());
        w.u32(self.items.len() as u32);
        for it in &self.items {
            w.str(&it.src);
            w.str(&it.name);
            w.u8(u8::from(it.is_dir) | u8::from(it.conflict) << 1 | u8::from(it.replaced) << 2);
            w.u64(it.bytes);
            w.u64(it.files);
            w.u8(it.phase as u8);
            w.u8(Choice::code(it.choice));
            match &it.failure {
                Some(f) => {
                    w.u8(1);
                    w.str(&f.path);
                    w.str(&f.reason);
                }
                None => w.u8(0),
            }
        }
        let sum = crate::journal::checksum(&w.0);
        w.u64(sum);
        w.0
    }

    /// Reads [`Job::encode`]'s bytes back; a cut or a flipped bit gives an
    /// error, never a wrong job.
    pub fn decode(bytes: &[u8]) -> Result<Job, crate::journal::DecodeError> {
        use crate::journal::DecodeError;
        if bytes.len() < 6 || &bytes[..4] != MAGIC || u16::from_le_bytes([bytes[4], bytes[5]]) != VERSION {
            return Err(DecodeError::Format);
        }
        let Some(body_len) = bytes.len().checked_sub(8).filter(|&n| n >= 6) else { return Err(DecodeError::Corrupt) };
        let (body, sum) = bytes.split_at(body_len);
        if crate::journal::checksum(body) != u64::from_le_bytes(sum.try_into().map_err(|_| DecodeError::Corrupt)?) {
            return Err(DecodeError::Corrupt);
        }
        let mut r = crate::journal::Reader::new(body, 6);
        let job = (|| {
            let id = r.u64()?;
            let op = Op::from_code(r.u8()?)?;
            let started_at = r.u64()?;
            let flags = r.u8()?;
            let for_all = Choice::from_code(r.u8()?)?;
            let dest = r.opt_str()?;
            let count = r.u32()? as usize;
            let mut items = Vec::with_capacity(count.min(body.len() / 32));
            for _ in 0..count {
                let src = r.str()?;
                let name = r.str()?;
                let iflags = r.u8()?;
                let bytes = r.u64()?;
                let files = r.u64()?;
                let phase = *PHASES.get(r.u8()? as usize)?;
                let choice = Choice::from_code(r.u8()?)?;
                let failure = match r.u8()? {
                    0 => None,
                    1 => Some(Failure { path: r.str()?, reason: r.str()?, full: false }),
                    _ => return None,
                };
                items.push(Item {
                    src,
                    name,
                    is_dir: iflags & 1 != 0,
                    bytes,
                    files,
                    phase,
                    choice,
                    conflict: iflags & 2 != 0,
                    replaced: iflags & 4 != 0,
                    failure,
                    partial: false,
                    scanned: None,
                });
            }
            if !r.at_end() || items.is_empty() || flags > 7 {
                return None;
            }
            Some(Job {
                id,
                op,
                dest,
                make_dest: flags & 2 != 0,
                expert: flags & 1 != 0,
                started_at,
                items,
                for_all,
                stopped: flags & 4 != 0,
                halted: None,
                recovered: false,
                progress: Progress::default(),
                prepared: true,
                journaled: true,
                verified: false,
            })
        })();
        job.ok_or(DecodeError::Corrupt)
    }
}

const MAGIC: &[u8; 4] = b"VDSF";
/// Bump when the layout or the meaning of a field changes.
const VERSION: u16 = 1;

struct Writer(Vec<u8>);

impl Writer {
    fn u8(&mut self, v: u8) {
        self.0.push(v);
    }
    fn u16(&mut self, v: u16) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u64(&mut self, v: u64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn str(&mut self, s: &str) {
        self.u32(s.len() as u32);
        self.0.extend_from_slice(s.as_bytes());
    }
    fn opt_str(&mut self, s: Option<&str>) {
        match s {
            Some(s) => {
                self.u8(1);
                self.str(s);
            }
            None => self.u8(0),
        }
    }
}

// Tree walks, all iterative.

/// Calls `f` for `root` and everything inside it, parents first. A file
/// root is visited alone.
fn walk(fs: &mut dyn Fs, root: &str, f: &mut dyn FnMut(&str, &DirEntry)) -> Result<(), (String, FsError)> {
    walk_until(fs, root, usize::MAX, &mut |p, e| {
        f(p, e);
        true
    })
    .map(|_| ())
}

/// How a [`walk_until`] ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Walked {
    All,
    /// The callback asked to stop.
    Stopped,
    /// `budget` entries were seen before the end.
    OutOfBudget,
}

/// [`walk`] that stops as soon as `f` returns false, or after `budget`
/// entries. Each folder's entries are all seen before any folder below
/// them, so a shallow answer comes after one listing.
fn walk_until(fs: &mut dyn Fs, root: &str, budget: usize, f: &mut dyn FnMut(&str, &DirEntry) -> bool) -> Result<Walked, (String, FsError)> {
    let meta = fs.stat(root).map_err(|e| (root.to_string(), e))?;
    if !f(root, &DirEntry { name: file_name(root).into(), is_dir: meta.is_dir, size: meta.size }) {
        return Ok(Walked::Stopped);
    }
    if !meta.is_dir {
        return Ok(Walked::All);
    }
    let mut seen = 1usize;
    let mut queue = std::collections::VecDeque::from([root.to_string()]);
    let mut entries = Vec::new();
    while let Some(dir) = queue.pop_front() {
        entries.clear();
        fs.list(&dir, &mut entries).map_err(|e| (dir.clone(), e))?;
        for e in &entries {
            seen += 1;
            if seen > budget {
                return Ok(Walked::OutOfBudget);
            }
            let path = join(&dir, &e.name);
            if !f(&path, e) {
                return Ok(Walked::Stopped);
            }
            if e.is_dir {
                queue.push_back(path);
            }
        }
    }
    Ok(Walked::All)
}

/// A reason sentence as the end of another: "The memory card is full."
/// becomes "the memory card is full.", for "… because the memory card is
/// full." Names such as VitDirStat keep their capital.
fn because(reason: &str) -> String {
    let mut c = reason.chars();
    match (c.next(), reason.split(' ').next()) {
        (Some(f), Some(word)) if word.chars().skip(1).all(|x| x.is_lowercase() || !x.is_alphabetic()) => f.to_lowercase().chain(c).collect(),
        _ => reason.to_string(),
    }
}

/// How many files the check reads between progress reports.
const CHECK_EVERY: u64 = 1024;

/// A source's logical bytes and files from the scan's copy of it, or the
/// first thing inside that can't change. `None` when the copy can't stand
/// in for the card: a folder in it couldn't be read, or wasn't reached.
/// `report` hears how many entries were checked, every [`CHECK_EVERY`].
fn from_scan(sub: &crate::Tree, access: &Access, changes_source: bool, report: &mut dyn FnMut(u64)) -> Option<Result<(u64, u64), Denied>> {
    use crate::tree::{NodeKind, flags};
    let root = sub.root();
    let whole = (0..sub.len() as crate::NodeId).all(|id| {
        let n = sub.node(id);
        n.kind != NodeKind::Unscanned && (n.kind != NodeKind::Dir || (n.flags & flags::UNREADABLE == 0 && n.flags & flags::SCANNED != 0))
    });
    if !whole {
        return None;
    }
    if changes_source {
        for id in 1..sub.len() as crate::NodeId {
            if id as u64 % CHECK_EVERY == 0 {
                report(id as u64);
            }
            let path = sub.path(id);
            if let Err(d) = access.change(&path, sub.node(id).is_dir()) {
                return Some(Err(Denied::Holds(path, Box::new(d))));
            }
        }
    }
    let n = sub.node(root);
    Some(Ok((n.size, n.files as u64)))
}

/// Logical bytes and files in `path`, and whether it's a folder, for the
/// conflict screen's two sides.
pub fn measure(fs: &mut dyn Fs, path: &str) -> Result<(u64, u64, bool), FsError> {
    let is_dir = fs.stat(path)?.is_dir;
    let (mut bytes, mut files) = (0u64, 0u64);
    walk(fs, path, &mut |_, e| {
        if !e.is_dir {
            bytes = bytes.saturating_add(e.size);
            files += 1;
        }
    })
    .map_err(|(_, e)| e)?;
    Ok((bytes, files, is_dir))
}

/// Removes `path` and everything in it, such as leftover staging at
/// launch. Anything already gone counts as removed.
pub fn remove_all(fs: &mut dyn Fs, path: &str) -> Result<(), FsError> {
    remove_tree(fs, path, &mut |_| {}).map_err(|(_, e)| e)
}

/// A path a journal may name: `dev:` and names with no empty, `.` or
/// `..` parts, and no backslashes or control characters.
fn plain_path(path: &str) -> bool {
    let Some((dev, rest)) = path.split_once(':') else { return false };
    !dev.is_empty()
        && dev.chars().all(|c| c.is_ascii_alphanumeric())
        && !path.chars().any(|c| c.is_control() || c == '\\')
        && (rest.is_empty() || rest.split('/').all(|n| !n.is_empty() && n != "." && n != ".."))
}

/// The first thing in `path`, itself included, that the rules won't let
/// change, as a "holds" refusal. Rename, Move and Delete use it, since
/// changing a folder changes everything inside it.
pub fn blocked_within(fs: &mut dyn Fs, access: &Access, path: &str) -> Option<Denied> {
    match blocked_within_quick(fs, access, path, usize::MAX) {
        Quick::Blocked(d) => Some(d),
        Quick::Clear | Quick::Unsure => None,
    }
}

/// What a bounded [`blocked_within`] found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Quick {
    Blocked(Denied),
    /// Nothing inside is locked.
    Clear,
    /// No lock among the first `budget` entries; the rest weren't looked
    /// at, so the job's own check on the worker decides.
    Unsure,
}

/// [`blocked_within`] that looks at no more than `budget` entries, for the
/// frame thread. It stops at the first locked item, and looks at each
/// folder's own entries before anything deeper, so a folder such as
/// ux0:app is settled by its first listing.
pub fn blocked_within_quick(fs: &mut dyn Fs, access: &Access, path: &str, budget: usize) -> Quick {
    let mut blocked = None;
    let walked = walk_until(fs, path, budget, &mut |p, e| match access.change(p, e.is_dir) {
        Ok(_) => true,
        Err(d) => {
            blocked = Some(if p == path { d } else { Denied::Holds(p.to_string(), Box::new(d)) });
            false
        }
    });
    match (blocked, walked) {
        (Some(d), _) => Quick::Blocked(d),
        (None, Ok(Walked::OutOfBudget)) => Quick::Unsure,
        // A folder that can't be read is left to the job, which reports it.
        (None, Err(_)) => Quick::Unsure,
        (None, _) => Quick::Clear,
    }
}

/// Every name in `folder`, for Keep both.
pub fn names_in(fs: &mut dyn Fs, folder: &str) -> Vec<String> {
    let mut entries = Vec::new();
    let _ = fs.list(folder, &mut entries);
    entries.into_iter().map(|e| e.name).collect()
}

/// Makes `path`, or accepts a folder already there.
fn make_dir_ok(fs: &mut dyn Fs, path: &str) -> Result<(), FsError> {
    match fs.make_dir(path) {
        Ok(()) => Ok(()),
        Err(e) => match fs.stat(path) {
            Ok(m) if m.is_dir => Ok(()),
            _ => Err(e),
        },
    }
}

fn remove_tree(fs: &mut dyn Fs, root: &str, f: &mut dyn FnMut(&str)) -> Result<(), (String, FsError)> {
    remove_tree_until(fs, root, &mut |p, _| {
        f(p);
        true
    })
    .map(|_| ())
}

/// Removes `root` and everything inside it, deepest first. Anything
/// already gone counts as removed, so it can run again after a crash.
/// `f` hears each file removed with its size and returns false to stop;
/// the result is then `Ok(false)`.
fn remove_tree_until(fs: &mut dyn Fs, root: &str, f: &mut dyn FnMut(&str, u64) -> bool) -> Result<bool, (String, FsError)> {
    // Only ever a whole Vita path below a device root: a bare name would be
    // read against whatever folder the system counts as current.
    if !plain_path(root) || parent(root).is_none() {
        return Err((root.to_string(), FsError(22)));
    }
    let meta = match fs.stat(root) {
        Ok(m) => m,
        Err(e) if e.is_not_found() => return Ok(true),
        Err(e) => return Err((root.to_string(), e)),
    };
    let gone = |r: Result<(), FsError>, path: &str| match r {
        Err(e) if !e.is_not_found() => Err((path.to_string(), e)),
        _ => Ok(()),
    };
    if !meta.is_dir {
        gone(fs.remove_file(root), root)?;
        return Ok(f(root, meta.size));
    }
    // (folder, listed): a folder comes off the stack twice, first to list
    // it and remove its files, then to remove it once its folders are gone.
    let mut stack = vec![(root.to_string(), false)];
    let mut entries = Vec::new();
    while let Some((dir, listed)) = stack.pop() {
        if listed {
            gone(fs.remove_dir(&dir), &dir)?;
            continue;
        }
        entries.clear();
        match fs.list(&dir, &mut entries) {
            Ok(()) => {}
            Err(e) if e.is_not_found() => continue,
            Err(e) => return Err((dir, e)),
        }
        stack.push((dir.clone(), true));
        for e in &entries {
            let path = join(&dir, &e.name);
            if e.is_dir {
                stack.push((path, false));
            } else {
                gone(fs.remove_file(&path), &path)?;
                if !f(&path, e.size) {
                    return Ok(false);
                }
            }
        }
    }
    Ok(true)
}

/// Hooks for work that reports nothing and can't be stopped.
struct Quiet;

impl Hooks for Quiet {
    fn save(&mut self, _: Option<&[u8]>) -> Result<(), FsError> {
        Ok(())
    }
    fn progress(&mut self, _: &Progress) {}
    fn keep_going(&mut self) -> bool {
        true
    }
}

enum CopyStop {
    Stopped,
    Failed(Failure),
}

/// Copies `src` to `dst`, which may hold part of an earlier attempt: a
/// file already there at full size is kept, anything else is written
/// again through a temporary name.
fn copy_tree(fs: &mut dyn Fs, src: &str, dst: &str, progress: &mut Progress, hooks: &mut dyn Hooks) -> Result<(), CopyStop> {
    let failed = |path: &str, e: FsError| CopyStop::Failed(Failure::fs(path, e));
    let meta = fs.stat(src).map_err(|e| failed(src, e))?;
    if !meta.is_dir {
        return copy_one(fs, src, dst, meta.size, progress, hooks);
    }
    make_dir_ok(fs, dst).map_err(|e| failed(dst, e))?;
    let mut stack = vec![String::new()];
    let mut entries = Vec::new();
    while let Some(rel) = stack.pop() {
        let (from_dir, to_dir) = if rel.is_empty() { (src.to_string(), dst.to_string()) } else { (join(src, &rel), join(dst, &rel)) };
        entries.clear();
        fs.list(&from_dir, &mut entries).map_err(|e| failed(&from_dir, e))?;
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        for e in entries.clone() {
            let (from, to) = (join(&from_dir, &e.name), join(&to_dir, &e.name));
            if e.is_dir {
                make_dir_ok(fs, &to).map_err(|err| failed(&to, err))?;
                stack.push(if rel.is_empty() { e.name.clone() } else { format!("{rel}/{}", e.name) });
            } else {
                copy_one(fs, &from, &to, e.size, progress, hooks)?;
            }
        }
    }
    Ok(())
}

fn copy_one(fs: &mut dyn Fs, from: &str, to: &str, size: u64, progress: &mut Progress, hooks: &mut dyn Hooks) -> Result<(), CopyStop> {
    if !hooks.keep_going() {
        return Err(CopyStop::Stopped);
    }
    progress.current = from.to_string();
    let base = progress.done_bytes;
    match fs.stat(to) {
        Ok(m) if !m.is_dir && m.size == size => {
            progress.done_bytes = base.saturating_add(size);
            progress.done_files += 1;
            hooks.progress(progress);
            return Ok(());
        }
        Ok(m) if !m.is_dir => fs.remove_file(to).map_err(|e| CopyStop::Failed(Failure::fs(to, e)))?,
        Ok(_) => return Err(CopyStop::Failed(Failure::fs(to, FsError::EXISTS))),
        Err(_) => {}
    }
    let tmp = format!("{to}{TEMP_SUFFIX}");
    if fs.stat(&tmp).is_ok() {
        fs.remove_file(&tmp).map_err(|e| CopyStop::Failed(Failure::fs(&tmp, e)))?;
    }
    hooks.progress(progress);
    let copied = {
        let mut report = |n: u64| {
            progress.done_bytes = base.saturating_add(n.min(size));
            hooks.progress(progress);
        };
        fs.copy_file(from, &tmp, &mut report)
    };
    if let Err(e) = copied {
        {
            let _ = fs.remove_file(&tmp);
            // A failed write is the card's fault, a failed read the
            // source's; name the side that makes sense to the person.
            return Err(CopyStop::Failed(Failure::fs(if e.is_no_space() { to } else { from }, e)));
        }
    }
    if let Err(e) = fs.rename(&tmp, to) {
        let _ = fs.remove_file(&tmp);
        return Err(CopyStop::Failed(Failure::fs(to, e)));
    }
    progress.done_bytes = base.saturating_add(size);
    progress.done_files += 1;
    hooks.progress(progress);
    Ok(())
}

/// Checks that `dst` holds every folder and file of `src` at the same
/// sizes: the check a move makes before it removes the original.
fn compare_tree(fs: &mut dyn Fs, src: &str, dst: &str) -> Result<(), Failure> {
    let mismatch = |path: &str| Failure::new(path, "The copy doesn't match the original.");
    let (a, b) = (fs.stat(src).map_err(|e| Failure::fs(src, e))?, fs.stat(dst).map_err(|e| Failure::fs(dst, e))?);
    if a.is_dir != b.is_dir || (!a.is_dir && a.size != b.size) {
        return Err(mismatch(dst));
    }
    if !a.is_dir {
        return Ok(());
    }
    let mut stack = vec![(src.to_string(), dst.to_string())];
    let (mut left, mut right) = (Vec::new(), Vec::new());
    while let Some((from, to)) = stack.pop() {
        left.clear();
        right.clear();
        fs.list(&from, &mut left).map_err(|e| Failure::fs(&from, e))?;
        fs.list(&to, &mut right).map_err(|e| Failure::fs(&to, e))?;
        for e in &left {
            let Some(other) = right.iter().find(|r| r.name == e.name) else { return Err(mismatch(&join(&to, &e.name))) };
            if other.is_dir != e.is_dir || (!e.is_dir && other.size != e.size) {
                return Err(mismatch(&join(&to, &e.name)));
            }
            if e.is_dir {
                stack.push((join(&from, &e.name), join(&to, &e.name)));
            }
        }
    }
    Ok(())
}
