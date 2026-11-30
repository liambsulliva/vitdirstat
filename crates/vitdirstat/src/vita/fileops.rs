//! File operations on the Vita: the worker thread that runs a job, the
//! journal, the system keyboard, and the launch check
//! for a job that didn't finish.

use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use vitdirstat_core::fileop::{
    Access, Choice, Hooks, Job, Op, Producer, Progress, Run, STAGING, Summary, device, join, keep_both_name, measure, names_in, remove_all,
};
use vitdirstat_core::{Rules, format, journal::DecodeError};

use super::card::{DryCard, VitaCard};
use super::ime::Ime;
use super::lock;
use crate::app::{App, ConflictView, JobView, Request, Side};
use crate::log::log;
use crate::store;

const JOURNAL: &str = "ux0:data/VitDirStat/journal.bin";
/// How often the worker hands the screen new numbers.
const PUBLISH_EVERY: Duration = Duration::from_millis(100);
const WORKER_STACK: usize = 256 * 1024;

/// What the worker and the frontend share.
#[derive(Default)]
struct Shared {
    view: Option<JobView>,
    /// Bumped on every new view, so the frontend redraws only on change.
    version: u64,
    cancel: bool,
    answer: Option<(Choice, bool)>,
    /// The ended job's op, summary and the devices it touched.
    done: Option<(Op, Summary, Vec<String>)>,
    running: bool,
}

pub struct FileOps {
    shared: Arc<(Mutex<Shared>, Condvar)>,
    seen: u64,
    ime: Ime,
    /// A job found unfinished at launch, waiting for Finish or Stop.
    recovered: Option<Job>,
    /// Test runs: nothing is written, only logged.
    dry: bool,
}

/// What the frontend should do after a frame's file operation work.
#[derive(Default)]
pub struct Outcome {
    /// Something on screen changed.
    pub redraw: bool,
    /// Devices to scan again, since a job or a rename changed them.
    pub rescan: Vec<String>,
}

impl FileOps {
    /// Gives the app the card, clears staging nobody
    /// needs and opens the launch screen for an unfinished job.
    pub fn start(app: &mut App, utc_offset: i64) -> FileOps {
        let dry = std::fs::read_to_string(super::TRACE_FLAG).is_ok_and(|t| t.contains("dry"));
        if dry {
            log!("file operations: dry run, nothing on the card changes");
        }
        if dry {
            app.set_card(Box::new(DryCard));
        } else {
            app.set_card(Box::new(VitaCard));
        }
        // Finds the mounted devices now, so the picker opens fast.
        let _ = crate::card::Card::devices(&mut VitaCard);
        let mut ops = FileOps { shared: Arc::default(), seen: 0, ime: Ime::new(), recovered: None, dry };
        let valid = |b: &[u8]| Job::decode(b).is_ok();
        match store::read(&mut store::Disk, JOURNAL, &valid).map(|b| Job::decode(&b)) {
            Some(Ok(mut job)) => {
                let unfinished = job.settle(&mut VitaCard);
                log!("journal: {:?} job {} with {} items, unfinished {unfinished}", job.op, job.id, job.items.len());
                if unfinished {
                    let local = job.started_at.saturating_add_signed(utc_offset);
                    let when = format!("{}, {}", format::date(local), clock(local));
                    app.open_recovery(job.recovery(&when));
                    ops.recovered = Some(job);
                } else {
                    clear_journal();
                }
            }
            Some(Err(DecodeError::Format | DecodeError::Corrupt)) => clear_journal(),
            None if dry => {}
            None => {
                // No job is running, so anything in staging is left over.
                if let Err(e) = remove_all(&mut VitaCard, STAGING) {
                    log!("can't clear {STAGING}: {:#010x}", e.0);
                }
            }
        }
        ops
    }

    pub fn is_busy(&self) -> bool {
        lock(&self.shared.0).running || self.ime.is_open()
    }

    /// The keyboard is up, so every frame must reach the screen.
    pub fn keyboard_open(&self) -> bool {
        self.ime.is_open()
    }

    /// Acts on the app's requests, passes the worker's news to the app,
    /// and polls the keyboard. Called once a frame.
    pub fn frame(&mut self, app: &mut App) -> Outcome {
        let mut out = Outcome::default();
        for r in app.take_requests() {
            match r {
                Request::Start(job) => self.spawn(job, None),
                Request::Recover(finish) => {
                    if let Some(mut job) = self.recovered.take() {
                        // Expert mode comes from Settings now; the journal's
                        // own flag is never trusted.
                        job.expert = app.expert_mode();
                        self.spawn(job, Some(finish));
                    }
                }
                Request::Resolve(choice, all) => {
                    let (m, cv) = &*self.shared;
                    lock(m).answer = Some((choice, all));
                    cv.notify_all();
                }
                Request::Cancel => {
                    let (m, cv) = &*self.shared;
                    lock(m).cancel = true;
                    cv.notify_all();
                }
                Request::Keyboard { title, text } => {
                    if !self.ime.open(&title, &text) {
                        app.keyboard_done(None);
                        out.redraw = true;
                    }
                }
                Request::Rescan(devices) => out.rescan.extend(devices),
            }
        }
        if let Some(text) = self.ime.poll() {
            app.keyboard_done(text);
            out.redraw = true;
        }
        let (view, done) = {
            let mut s = lock(&self.shared.0);
            let view = (s.version != self.seen).then(|| s.view.clone()).flatten();
            self.seen = s.version;
            (view, s.done.take())
        };
        if let Some(view) = view {
            app.update_job(view);
            out.redraw = true;
        }
        if let Some((op, summary, devices)) = done {
            log!("job done: {}. {}", summary.title, summary.lead);
            app.job_done(op, summary);
            out.rescan.extend(devices);
            out.redraw = true;
        }
        out
    }

    /// Runs `job` on its own thread; `recover` is Some(finish) for a job
    /// from the journal.
    fn spawn(&mut self, mut job: Job, recover: Option<bool>) {
        {
            let mut s = lock(&self.shared.0);
            if s.running {
                return;
            }
            *s = Shared { running: true, view: Some(JobView::new(&job)), version: s.version + 1, ..Shared::default() };
        }
        let shared = Arc::clone(&self.shared);
        let dry = self.dry;
        let spawned = thread::Builder::new().name("fileop".into()).stack_size(WORKER_STACK).spawn(move || {
            let started = Instant::now();
            let devices = touched(&job);
            // USB mode can't take a device while the job uses it; one it
            // already has fails the job's items there with the reason.
            let _holds: Vec<_> = involved(&job).iter().filter_map(|d| crate::usb::lock::hold(&format!("{d}:")).ok()).collect();
            let summary = if dry { rehearse(&mut job, &shared) } else { work(&mut job, recover, &shared) };
            log!("{:?} job {} ended in {} ms: {}", job.op, job.id, started.elapsed().as_millis(), summary.counts);
            let (m, _) = &*shared;
            let mut s = lock(m);
            s.done = Some((job.op, summary, devices));
            s.running = false;
        });
        if let Err(e) = spawned {
            log!("can't start the file operation: {e}");
            lock(&self.shared.0).running = false;
        }
    }
}

/// Every device a job reads or writes.
fn involved(job: &Job) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for path in job.items.iter().map(|i| i.src.as_str()).chain(job.dest.as_deref()) {
        let d = device(path).to_ascii_lowercase();
        if !out.contains(&d) {
            out.push(d);
        }
    }
    out
}

/// The rules with the job's Expert mode, and USB mode's device out of
/// reach.
fn job_access(rules: &Rules, expert: bool) -> Access<'_> {
    let mut a = Access::new(rules, expert);
    if let Some(d) = crate::usb::lock::device() {
        let reason = crate::usb::lock::Blocked { device: d.clone() }.to_string();
        a.unavailable.push((d, reason));
    }
    a
}

/// The devices a job changes, to scan again afterwards.
fn touched(job: &Job) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let sources = job.items.iter().map(|i| i.src.as_str()).filter(|_| job.op != Op::Copy && job.op != Op::Extract);
    for path in sources.chain(job.dest.as_deref()) {
        let d = device(path).to_string();
        if !out.contains(&d) {
            out.push(d);
        }
    }
    out
}

struct WorkerHooks<'a> {
    shared: &'a (Mutex<Shared>, Condvar),
    last: Instant,
}

impl Hooks for WorkerHooks<'_> {
    fn save(&mut self, journal: Option<&[u8]>) -> Result<(), vitdirstat_core::fileop::FsError> {
        let r = match journal {
            Some(bytes) => store::write(&mut store::Disk, JOURNAL, bytes),
            None => {
                clear_journal();
                Ok(())
            }
        };
        r.map_err(|e| vitdirstat_core::fileop::FsError(e.raw_os_error().unwrap_or(5) as u32))
    }

    fn progress(&mut self, p: &Progress) {
        if self.last.elapsed() < PUBLISH_EVERY && !p.current.is_empty() {
            return;
        }
        self.last = Instant::now();
        let mut s = lock(&self.shared.0);
        if let Some(v) = s.view.as_mut() {
            v.progress = p.clone();
            s.version += 1;
        }
        // Keep the Vita awake through a long copy.
        // SAFETY: a plain request with no pointers.
        unsafe { vitasdk_sys::sceKernelPowerTick(vitasdk_sys::SCE_KERNEL_POWER_TICK_DISABLE_AUTO_SUSPEND) };
    }

    fn keep_going(&mut self) -> bool {
        !lock(&self.shared.0).cancel
    }
}

/// The worker: runs the job, waits on the person at each conflict, and
/// returns the finish summary.
fn work(job: &mut Job, recover: Option<bool>, shared: &Arc<(Mutex<Shared>, Condvar)>) -> Summary {
    let rules = Rules::builtin();
    let access = job_access(&rules, job.expert);
    let mut fs = VitaCard;
    let mut hooks = WorkerHooks { shared, last: Instant::now() - PUBLISH_EVERY };
    if recover == Some(false) {
        job.stop(&mut fs, &access, &mut hooks);
        return job.summary();
    }
    let mut producer = super::produce::for_job(job);
    loop {
        match job.run(&mut fs, &access, &mut hooks, producer.as_mut().map(|p| &mut **p as &mut dyn Producer)) {
            Run::Conflict(i) => {
                let view = conflict_view(job, &mut fs, &access, i);
                let (m, cv) = &**shared;
                let mut s = lock(m);
                if let Some(v) = s.view.as_mut() {
                    v.conflict = Some(view);
                    v.progress = job.progress.clone();
                }
                s.version += 1;
                while s.answer.is_none() && !s.cancel {
                    s = cv.wait(s).unwrap_or_else(|e| e.into_inner());
                }
                let (choice, all) = s.answer.take().unwrap_or((Choice::Skip, false));
                if let Some(v) = s.view.as_mut() {
                    v.conflict = None;
                }
                s.version += 1;
                drop(s);
                job.resolve(i, choice, all);
            }
            Run::Finished | Run::Halted => return job.summary(),
        }
    }
}

/// A dry run: measures and checks the job on the card, logs what it
/// would do and ends it as stopped, writing nothing.
fn rehearse(job: &mut Job, shared: &Arc<(Mutex<Shared>, Condvar)>) -> Summary {
    struct Dry;
    impl Hooks for Dry {
        fn save(&mut self, _: Option<&[u8]>) -> Result<(), vitdirstat_core::fileop::FsError> {
            Ok(())
        }
        fn progress(&mut self, _: &Progress) {}
        fn keep_going(&mut self) -> bool {
            true
        }
    }
    let rules = Rules::builtin();
    let access = job_access(&rules, job.expert);
    job.prepare(&mut DryCard, &access, &mut Dry);
    {
        let mut s = lock(&shared.0);
        if let Some(v) = s.view.as_mut() {
            v.progress = job.progress.clone();
        }
        s.version += 1;
    }
    for it in &job.items {
        log!("dry run: {:?} {} ({} bytes, {} files) to {:?}: {:?}", job.op, it.src, it.bytes, it.files, job.dest, it.phase);
    }
    // Long enough for the progress screen to be seen and captured.
    thread::sleep(Duration::from_millis(1500));
    job.stop(&mut DryCard, &access, &mut Dry);
    job.summary()
}

fn conflict_view(job: &Job, fs: &mut VitaCard, access: &Access, i: usize) -> ConflictView {
    let item = &job.items[i];
    let dest = job.dest.clone().unwrap_or_default();
    let side = |m: Result<(u64, u64, bool), _>| m.map_or(Side::default(), |(bytes, files, is_dir)| Side { bytes, files, is_dir });
    let there = side(measure(fs, &join(&dest, &item.name)));
    let this = Side { bytes: item.bytes, files: item.files, is_dir: item.is_dir };
    ConflictView {
        item: i,
        name: item.name.clone(),
        both: keep_both_name(&item.name, &names_in(fs, &dest)),
        replace_block: job.replace_block(fs, access, i),
        left: job.conflicts_after(i),
        dest,
        there,
        this,
    }
}

/// Scans the named devices again after a job changed them. True when the
/// device on screen, or one under All, starts over.
pub fn rescan_devices(devices: &[Arc<super::Device>], names: &[String], open: usize) -> bool {
    if names.is_empty() {
        return false;
    }
    let chosen: Vec<Arc<super::Device>> = devices
        .iter()
        .filter(|d| {
            names.iter().any(|n| n.eq_ignore_ascii_case(&d.label())) && lock(&d.scan).done && !crate::usb::lock::is_on_usb(d.name)
        })
        .cloned()
        .collect();
    for d in &chosen {
        log!("rescan {} after a file operation", d.name);
    }
    let shown = open >= devices.len() || chosen.iter().any(|d| Arc::ptr_eq(d, &devices[open]));
    super::restart_scans(chosen);
    shown
}

fn clear_journal() {
    for p in [JOURNAL.to_string(), format!("{JOURNAL}.tmp"), format!("{JOURNAL}.bak")] {
        let _ = std::fs::remove_file(p);
    }
}

/// "14:05" for `secs` since the epoch, local.
fn clock(secs: u64) -> String {
    let day = secs % 86_400;
    format!("{:02}:{:02}", day / 3600, day % 3600 / 60)
}
