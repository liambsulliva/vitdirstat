//! USB mode's steps, in order, and how they're undone. The steps run on
//! their own thread against a [`Backend`]: the Vita's real one, the stub the
//! device tests use, or a fake in the host tests. The popup reads the
//! progress from [`Shared`].

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use super::lock::{self, ClaimError};
use super::spool;

/// How often the waits look again.
pub const POLL: Duration = Duration::from_millis(250);
/// How long the scan, the Tailnet Daemon and the app's own open files get
/// to let go of the device.
const LET_GO_POLLS: u32 = 40;
const DRAIN_WAIT: Duration = Duration::from_secs(3);
/// How long to wait for the computer: 30 s.
const CONNECT_POLLS: u32 = 120;
/// Tries at mounting the device again, a poll apart.
const MOUNT_TRIES: u32 = 4;
/// Looks again at a mount still listed after its unmount, a poll apart:
/// 2 s, in case the unmount finishes late.
const LINGER_POLLS: u32 = 8;

/// One line of the popup. Closing other apps runs with no line of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    StopScan,
    CloseTailnet,
    CloseApps,
    LoadModule,
    StopMtp,
    Unmount,
    Connect,
}

impl Step {
    /// The muted line under the heading while this step runs.
    pub fn line(self, device: &str) -> Option<String> {
        Some(match self {
            Step::StopScan => "Stopping scan…".into(),
            Step::CloseTailnet => "Closing Tailnet…".into(),
            Step::CloseApps => return None,
            Step::LoadModule => "Loading kernel module…".into(),
            Step::StopMtp => "Stopping MTP driver…".into(),
            Step::Unmount => format!("Unmounting {device}…"),
            Step::Connect => "Waiting for the computer…".into(),
        })
    }
}

/// Why USB mode didn't start, as the popup's reason line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// USB mode is already running.
    Running,
    ScanStuck,
    TailnetStuck,
    ModuleMissing,
    DriverMissing,
    ModuleRefused,
    Mtp,
    /// The app's own file work didn't let go of the device in time.
    AppFileOpen,
    /// The system refused to unmount: another app has a file open.
    FileOpen,
    Driver,
    NoComputer,
    /// The mount table didn't settle which card backs the device.
    UnknownCard,
    /// Another mount uses the card, before or after the unmount.
    CardShared,
    /// A step panicked; the steps already done were still undone.
    Crashed,
    /// Mounting the device again failed (only from [`Backend::mount`]).
    Remount,
    /// The mount the unmount took down is still listed (only from
    /// [`Backend::card_free`]); the session looks again before refusing.
    CardLingers,
    /// Right after the unmount, the device was mounted again with a new
    /// handle, by something outside VitDirStat.
    Remounted,
    /// vdsusb is still loaded from an older VitDirStat and speaks another
    /// ABI; only a restart replaces it.
    ModuleOutdated,
}

impl Failure {
    pub fn reason(self) -> &'static str {
        match self {
            Failure::Running => "USB mode is already running.",
            Failure::ScanStuck => "The scan didn't stop.",
            Failure::TailnetStuck => "Tailnet didn't close.",
            Failure::ModuleMissing => "The USB module is missing, so reinstall VitDirStat.",
            Failure::DriverMissing => "USB storage driver not found.",
            Failure::ModuleRefused => "This USB driver isn't supported.",
            Failure::Mtp => "The MTP driver didn't stop.",
            Failure::AppFileOpen => "A file is still open.",
            Failure::FileOpen => "Another app has a file open.",
            Failure::Driver => "The USB driver didn't start.",
            Failure::NoComputer => "No computer answered, so check the cable.",
            Failure::UnknownCard => "Can't tell which card to hand over.",
            Failure::CardShared => "Another device is mounted from the same card.",
            Failure::Crashed => "Something went wrong in USB mode.",
            Failure::Remount => "The device couldn't be mounted again.",
            Failure::CardLingers => "The card didn't let go after the unmount.",
            Failure::Remounted => "The card was mounted again by something else.",
            Failure::ModuleOutdated => "Restart the Vita to update the USB module.",
        }
    }
}

/// What the Vita does for each step. Every call returns once its step is
/// done or has failed.
pub trait Backend {
    fn scan_running(&mut self, device: &str) -> bool;
    fn tailnet_running(&mut self) -> bool;
    fn close_tailnet(&mut self) -> Result<(), Failure>;
    fn close_apps(&mut self);
    fn load_module(&mut self) -> Result<(), Failure>;
    fn unload_module(&mut self);
    /// Finds the card behind `device`'s mount, while it's still mounted, and
    /// refuses if it can't tell or another mount uses that card.
    fn find_card(&mut self, device: &str) -> Result<(), Failure>;
    /// After the unmount: refuses if any mount still uses the card.
    fn card_free(&mut self) -> Result<(), Failure>;
    fn stop_mtp(&mut self) -> Result<(), Failure>;
    fn start_mtp(&mut self);
    fn unmount(&mut self, device: &str) -> Result<(), Failure>;
    fn mount(&mut self, device: &str) -> Result<(), Failure>;
    /// Keeps the PS button and the system menus from leaving or closing
    /// the app while the session has the device: closing it would leave the
    /// device unmounted and the module loaded until a restart.
    fn lock_shell(&mut self);
    fn unlock_shell(&mut self);
    /// Hands the device to the USB storage driver.
    fn expose(&mut self, device: &str) -> Result<(), Failure>;
    fn unexpose(&mut self);
    /// Whether a computer has picked up the storage device.
    fn computer_connected(&mut self) -> bool;
    fn cable_connected(&mut self) -> bool;
    /// Whether the kernel module took the card back for a suspend. The
    /// session then ends as if stopped, and mounts the device again now
    /// that the Vita has resumed.
    fn slept(&mut self) -> bool {
        false
    }
    fn sleep(&mut self, d: Duration);
    /// Whether the device really leaves the Vita, so the app's log and
    /// settings writes must wait. The stub hands nothing over, and the
    /// device tests read the log while it runs.
    fn hands_over(&self) -> bool {
        true
    }
}

/// What the popup and footer show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Phase {
    /// The running step's line.
    Starting(String),
    Connected,
    /// The reason line.
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct View {
    pub device: String,
    pub phase: Phase,
}

impl View {
    pub fn heading(&self) -> &'static str {
        match self.phase {
            Phase::Starting(_) => "USB connecting…",
            Phase::Connected => "USB connected!",
            Phase::Failed(_) => "USB mode didn't start",
        }
    }

    pub fn line(&self) -> &str {
        match &self.phase {
            Phase::Starting(line) | Phase::Failed(line) => line,
            Phase::Connected => "",
        }
    }

    /// Whether the mode runs or starts; a failed start has handed the
    /// device back already.
    pub fn is_on(&self) -> bool {
        !matches!(self.phase, Phase::Failed(_))
    }
}

/// How a session that got going ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ending {
    /// Stopped from the menu, before or after the computer connected.
    Stopped { device: String },
    /// The cable came out.
    Unplugged { device: String },
    /// The device couldn't be mounted again after USB mode, so it stays
    /// out of reach until the Vita restarts.
    Stranded { device: String },
    /// The Vita went to sleep, which took the card back from the computer.
    Slept { device: String },
}

impl Ending {
    /// The toast once the device is back.
    pub fn message(&self) -> String {
        match self {
            Ending::Stopped { device } => {
                format!("USB mode stopped, so rescan {device} to see what changed.")
            }
            Ending::Unplugged { device } => {
                format!("The cable came out, so rescan {device} to see what changed.")
            }
            Ending::Stranded { device } => format!("{device} couldn't be mounted again, so restart the Vita."),
            Ending::Slept { device } => {
                format!("USB mode ended when the Vita slept, so rescan {device}.")
            }
        }
    }
}

/// The state the session thread and the UI share.
#[derive(Default)]
pub struct Shared {
    view: Mutex<Option<View>>,
    ending: Mutex<Option<Ending>>,
    stop: AtomicBool,
}

fn guard<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Shared {
    pub fn view(&self) -> Option<View> {
        guard(&self.view).clone()
    }

    /// Asks the session to hand the device back, whatever step it's on.
    pub fn request_stop(&self) {
        self.stop.store(true, Ordering::Release);
    }

    /// Forgets a failed start once its popup closes.
    pub fn dismiss_failure(&self) {
        let mut v = guard(&self.view);
        if v.as_ref().is_some_and(|v| !v.is_on()) {
            *v = None;
        }
    }

    /// How the last session ended, once.
    pub fn take_ending(&self) -> Option<Ending> {
        guard(&self.ending).take()
    }

    fn set(&self, view: Option<View>) {
        *guard(&self.view) = view;
    }

    fn stopping(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }
}

/// What has to be undone, in the order it was done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Done {
    Shell,
    Module,
    Mtp,
    Spool,
    Unmounted,
    Exposed,
}

enum Stop {
    Failed(Failure),
    Asked,
    Unplugged,
    Slept,
}

/// Runs USB mode on `device` from the first step until it stops or fails,
/// then gives everything back. Blocks; the frontend runs it on a thread.
pub fn run(device: &str, backend: &mut dyn Backend, shared: &Shared) {
    let device = device.trim_end_matches(':').to_ascii_lowercase();
    shared.stop.store(false, Ordering::Release);
    let starting = |step: Step| View { device: device.clone(), phase: Phase::Starting(step.line(&device).unwrap_or_default()) };
    // Asked before the claim, which stops the scanner within a folder or
    // two: after it, the scan would already look stopped.
    let scanning = backend.scan_running(&device);
    let claim = match lock::claim(&device) {
        Ok(c) => c,
        Err(_) => {
            shared.set(Some(View { device: device.clone(), phase: Phase::Failed(Failure::Running.reason().into()) }));
            return;
        }
    };
    // The popup shows a line from the first moment.
    let first = if scanning {
        Step::StopScan
    } else if backend.tailnet_running() {
        Step::CloseTailnet
    } else {
        Step::LoadModule
    };
    shared.set(Some(starting(first)));
    // The unlock is owed from before the lock call, so even a lock that
    // panics halfway is undone.
    let mut done = vec![Done::Shell];
    // A panic in any step still undoes the steps before it.
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        backend.lock_shell();
        match start(&device, scanning, backend, shared, &claim, &mut done, &starting) {
            Ok(()) => {
                shared.set(Some(View { device: device.clone(), phase: Phase::Connected }));
                hold_until_stopped(backend, shared)
            }
            Err(stop) => stop,
        }
    }))
    .unwrap_or(Stop::Failed(Failure::Crashed));
    let mut mounted = true;
    for step in done.iter().rev() {
        // Each on its own: an undo step that panics can't keep the ones
        // after it from running, the shell unlock last of all.
        let undone = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match step {
            Done::Exposed => backend.unexpose(),
            Done::Unmounted => mounted = remount(backend, &device),
            Done::Spool => {}
            Done::Mtp => backend.start_mtp(),
            Done::Module => backend.unload_module(),
            Done::Shell => backend.unlock_shell(),
        }));
        if undone.is_err() && *step == Done::Unmounted {
            mounted = false;
        }
    }
    if !mounted {
        // Nothing may touch the device, and the held log lines and saves
        // stay in memory rather than go to a device that isn't there.
        claim.strand();
        shared.set(None);
        *guard(&shared.ending) = Some(Ending::Stranded { device });
        return;
    }
    drop(claim);
    if done.contains(&Done::Spool) {
        spool::release();
    }
    match result {
        Stop::Failed(f) => shared.set(Some(View { device: device.clone(), phase: Phase::Failed(f.reason().into()) })),
        Stop::Asked => {
            shared.set(None);
            *guard(&shared.ending) = Some(Ending::Stopped { device });
        }
        Stop::Unplugged => {
            shared.set(None);
            *guard(&shared.ending) = Some(Ending::Unplugged { device });
        }
        Stop::Slept => {
            shared.set(None);
            *guard(&shared.ending) = Some(Ending::Slept { device });
        }
    }
}

/// The `usb-probe` build's start: loads the module, finds the card behind
/// `device` (the backend logs the mount table) and unloads the module again.
/// Nothing is stopped, closed, unmounted or exposed. It ends like a failed
/// start, with a line that says what the probe found, so the popup closes
/// as usual.
#[cfg_attr(not(feature = "usb-probe"), allow(dead_code))]
pub fn probe(device: &str, backend: &mut dyn Backend, shared: &Shared) {
    let device = device.trim_end_matches(':').to_ascii_lowercase();
    shared.stop.store(false, Ordering::Release);
    let line = Step::LoadModule.line(&device).unwrap_or_default();
    shared.set(Some(View { device: device.clone(), phase: Phase::Starting(line) }));
    let found = match backend.load_module() {
        Err(f) => f.reason().to_string(),
        Ok(()) => {
            let card = backend.find_card(&device);
            backend.unload_module();
            match card {
                Ok(()) => "The probe found the card, and the log has the details.".into(),
                Err(f) => format!("Probe only: {}", f.reason()),
            }
        }
    };
    shared.set(Some(View { device, phase: Phase::Failed(found) }));
}

fn start(
    device: &str,
    scanning: bool,
    backend: &mut dyn Backend,
    shared: &Shared,
    claim: &lock::Claim,
    done: &mut Vec<Done>,
    starting: &dyn Fn(Step) -> View,
) -> Result<(), Stop> {
    let check = |shared: &Shared| if shared.stopping() { Err(Stop::Asked) } else { Ok(()) };
    if scanning {
        shared.set(Some(starting(Step::StopScan)));
        // The claim already stops the scanner at its next folder. The line
        // stays up for a poll at least, so it can be read.
        backend.sleep(POLL);
        wait_for(backend, LET_GO_POLLS, |b| !b.scan_running(device)).map_err(|()| Stop::Failed(Failure::ScanStuck))?;
    }
    check(shared)?;
    if backend.tailnet_running() {
        shared.set(Some(starting(Step::CloseTailnet)));
        backend.close_tailnet().map_err(Stop::Failed)?;
        wait_for(backend, LET_GO_POLLS, |b| !b.tailnet_running()).map_err(|()| Stop::Failed(Failure::TailnetStuck))?;
    }
    check(shared)?;
    backend.close_apps();
    shared.set(Some(starting(Step::LoadModule)));
    backend.load_module().map_err(Stop::Failed)?;
    done.push(Done::Module);
    backend.find_card(device).map_err(Stop::Failed)?;
    check(shared)?;
    shared.set(Some(starting(Step::StopMtp)));
    backend.stop_mtp().map_err(Stop::Failed)?;
    done.push(Done::Mtp);
    check(shared)?;
    shared.set(Some(starting(Step::Unmount)));
    claim.drain(DRAIN_WAIT).map_err(|e| match e {
        ClaimError::Busy | ClaimError::Taken => Stop::Failed(Failure::AppFileOpen),
    })?;
    if backend.hands_over() {
        spool::hold(device);
        done.push(Done::Spool);
    }
    backend.unmount(device).map_err(Stop::Failed)?;
    done.push(Done::Unmounted);
    let mut lingered = 0;
    loop {
        match backend.card_free() {
            Ok(()) => break,
            Err(Failure::CardLingers) if lingered < LINGER_POLLS => {
                lingered += 1;
                backend.sleep(POLL);
            }
            Err(f) => return Err(Stop::Failed(f)),
        }
    }
    check(shared)?;
    shared.set(Some(starting(Step::Connect)));
    backend.expose(device).map_err(Stop::Failed)?;
    done.push(Done::Exposed);
    for _ in 0..CONNECT_POLLS {
        check(shared)?;
        if backend.slept() {
            return Err(Stop::Slept);
        }
        if backend.computer_connected() {
            return Ok(());
        }
        backend.sleep(POLL);
    }
    Err(Stop::Failed(Failure::NoComputer))
}

/// Mounts the device again, trying a few times, since a card the computer
/// just let go of can take a moment. False when every try failed.
fn remount(backend: &mut dyn Backend, device: &str) -> bool {
    for n in 0..MOUNT_TRIES {
        if n > 0 {
            backend.sleep(POLL);
        }
        if backend.mount(device).is_ok() {
            return true;
        }
    }
    false
}

fn wait_for(backend: &mut dyn Backend, polls: u32, mut ready: impl FnMut(&mut dyn Backend) -> bool) -> Result<(), ()> {
    for _ in 0..polls {
        if ready(backend) {
            return Ok(());
        }
        backend.sleep(POLL);
    }
    if ready(backend) { Ok(()) } else { Err(()) }
}

fn hold_until_stopped(backend: &mut dyn Backend, shared: &Shared) -> Stop {
    loop {
        if shared.stopping() {
            return Stop::Asked;
        }
        // Before the cable: a suspend also powers the port down.
        if backend.slept() {
            return Stop::Slept;
        }
        if !backend.cable_connected() {
            return Stop::Unplugged;
        }
        backend.sleep(POLL);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::Arc;

    /// Records every call; `fail` names the call that fails.
    #[derive(Default)]
    pub struct Fake {
        pub calls: Vec<String>,
        pub fail: Option<(&'static str, Failure)>,
        pub scan_polls: u32,
        pub tailnet_polls: Option<u32>,
        pub connect_after: Option<u32>,
        pub unplug_after: Option<u32>,
        pub stop_after: Option<u32>,
        pub shared: Option<Arc<Shared>>,
        pub lines: Vec<String>,
        /// lock_shell and unlock_shell, apart from `calls`.
        pub shell: Vec<&'static str>,
        /// mount fails this many times before it works; None: always works
        /// unless `fail` names it.
        pub mount_fails: Option<u32>,
        /// The call that panics, to check the undo still runs.
        pub panic_on: Option<&'static str>,
        /// The kernel reports a suspend after this many polls.
        pub sleep_after: Option<u32>,
        /// card_free answers that the mount lingers this many times first.
        pub lingers: u32,
        polls: u32,
    }

    impl Fake {
        fn call(&mut self, name: &'static str) -> Result<(), Failure> {
            self.calls.push(name.into());
            if self.panic_on == Some(name) {
                panic!("{name} panicked on purpose");
            }
            match self.fail {
                Some((n, f)) if n == name => Err(f),
                _ => Ok(()),
            }
        }

        fn note_line(&mut self) {
            if let Some(v) = self.shared.as_ref().and_then(|s| s.view()) {
                let l = format!("{}|{}", v.heading(), v.line());
                if self.lines.last() != Some(&l) {
                    self.lines.push(l);
                }
            }
        }
    }

    impl Backend for Fake {
        fn scan_running(&mut self, _: &str) -> bool {
            self.scan_polls > 0
        }
        fn tailnet_running(&mut self) -> bool {
            self.tailnet_polls.is_some_and(|n| n > 0)
        }
        fn close_tailnet(&mut self) -> Result<(), Failure> {
            self.note_line();
            self.call("close_tailnet")
        }
        fn close_apps(&mut self) {
            let _ = self.call("close_apps");
        }
        fn load_module(&mut self) -> Result<(), Failure> {
            self.note_line();
            self.call("load_module")
        }
        fn unload_module(&mut self) {
            let _ = self.call("unload_module");
        }
        fn find_card(&mut self, _: &str) -> Result<(), Failure> {
            self.call("find_card")
        }
        fn card_free(&mut self) -> Result<(), Failure> {
            self.call("card_free")?;
            if self.lingers > 0 {
                self.lingers -= 1;
                return Err(Failure::CardLingers);
            }
            Ok(())
        }
        fn stop_mtp(&mut self) -> Result<(), Failure> {
            self.note_line();
            self.call("stop_mtp")
        }
        fn start_mtp(&mut self) {
            let _ = self.call("start_mtp");
        }
        fn unmount(&mut self, _: &str) -> Result<(), Failure> {
            self.note_line();
            self.call("unmount")
        }
        fn mount(&mut self, _: &str) -> Result<(), Failure> {
            let r = self.call("mount");
            match &mut self.mount_fails {
                Some(0) => r,
                Some(n) => {
                    *n -= 1;
                    Err(Failure::Remount)
                }
                None => r,
            }
        }
        fn lock_shell(&mut self) {
            self.shell.push("lock");
            if self.panic_on == Some("lock_shell") {
                panic!("lock_shell panicked on purpose");
            }
        }
        fn unlock_shell(&mut self) {
            self.shell.push("unlock");
        }
        fn expose(&mut self, _: &str) -> Result<(), Failure> {
            self.note_line();
            self.call("expose")
        }
        fn unexpose(&mut self) {
            let _ = self.call("unexpose");
        }
        fn computer_connected(&mut self) -> bool {
            self.connect_after.is_some_and(|n| self.polls >= n)
        }
        fn cable_connected(&mut self) -> bool {
            !self.unplug_after.is_some_and(|n| self.polls >= n)
        }
        fn slept(&mut self) -> bool {
            self.sleep_after.is_some_and(|n| self.polls >= n)
        }
        fn sleep(&mut self, _: Duration) {
            self.note_line();
            self.polls += 1;
            self.scan_polls = self.scan_polls.saturating_sub(1);
            if let Some(n) = &mut self.tailnet_polls {
                *n = n.saturating_sub(1);
            }
            if self.stop_after.is_some_and(|n| self.polls >= n) {
                self.shared.as_ref().unwrap().request_stop();
            }
        }
    }

    fn serial() -> MutexGuard<'static, ()> {
        lock::TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn session(mut fake: Fake) -> (Fake, Arc<Shared>) {
        let shared = Arc::new(Shared::default());
        fake.shared = Some(Arc::clone(&shared));
        run("ux0:", &mut fake, &shared);
        (fake, shared)
    }

    #[test]
    fn a_clean_start_runs_every_step_then_stops_and_undoes_in_reverse() {
        let _s = serial();
        let fake = Fake { connect_after: Some(2), stop_after: Some(5), ..Default::default() };
        let (fake, shared) = session(fake);
        assert_eq!(
            fake.calls,
            [
                "close_apps",
                "load_module",
                "find_card",
                "stop_mtp",
                "unmount",
                "card_free",
                "expose",
                "unexpose",
                "mount",
                "start_mtp",
                "unload_module"
            ]
        );
        assert_eq!(
            fake.lines,
            [
                "USB connecting…|Loading kernel module…",
                "USB connecting…|Stopping MTP driver…",
                "USB connecting…|Unmounting ux0…",
                "USB connecting…|Waiting for the computer…",
                "USB connected!|",
            ]
        );
        assert_eq!(shared.view(), None);
        assert_eq!(shared.take_ending(), Some(Ending::Stopped { device: "ux0".into() }));
        assert_eq!(shared.take_ending(), None);
        assert!(lock::check("ux0:x").is_ok());
    }

    #[test]
    fn scan_and_tailnet_lines_come_first_only_when_they_apply() {
        let _s = serial();
        let fake = Fake { scan_polls: 2, tailnet_polls: Some(5), connect_after: Some(8), stop_after: Some(9), ..Default::default() };
        let (fake, _) = session(fake);
        assert_eq!(fake.lines[0], "USB connecting…|Stopping scan…");
        assert_eq!(fake.lines[1], "USB connecting…|Closing Tailnet…");
        assert_eq!(fake.calls[0], "close_tailnet");
    }

    #[test]
    fn the_device_is_locked_from_the_first_step_until_it_is_back() {
        let _s = serial();
        let shared = Arc::new(Shared::default());
        struct Probe(Fake, Vec<bool>);
        impl Backend for Probe {
            fn scan_running(&mut self, d: &str) -> bool { self.0.scan_running(d) }
            fn tailnet_running(&mut self) -> bool { self.0.tailnet_running() }
            fn close_tailnet(&mut self) -> Result<(), Failure> { self.0.close_tailnet() }
            fn close_apps(&mut self) { self.1.push(lock::is_on_usb("ux0:a")); self.0.close_apps() }
            fn load_module(&mut self) -> Result<(), Failure> { self.0.load_module() }
            fn unload_module(&mut self) { self.1.push(lock::is_on_usb("ux0:a")); self.0.unload_module() }
            fn find_card(&mut self, d: &str) -> Result<(), Failure> { self.0.find_card(d) }
            fn card_free(&mut self) -> Result<(), Failure> { self.0.card_free() }
            fn stop_mtp(&mut self) -> Result<(), Failure> { self.0.stop_mtp() }
            fn start_mtp(&mut self) { self.0.start_mtp() }
            fn unmount(&mut self, d: &str) -> Result<(), Failure> { self.0.unmount(d) }
            fn mount(&mut self, d: &str) -> Result<(), Failure> { self.1.push(lock::is_on_usb("ux0:a")); self.0.mount(d) }
            fn lock_shell(&mut self) { self.0.lock_shell() }
            fn unlock_shell(&mut self) { self.0.unlock_shell() }
            fn expose(&mut self, d: &str) -> Result<(), Failure> { self.0.expose(d) }
            fn unexpose(&mut self) { self.0.unexpose() }
            fn computer_connected(&mut self) -> bool { self.0.computer_connected() }
            fn cable_connected(&mut self) -> bool { self.0.cable_connected() }
            fn sleep(&mut self, d: Duration) { self.0.sleep(d) }
        }
        let mut p = Probe(Fake { connect_after: Some(1), stop_after: Some(2), shared: Some(Arc::clone(&shared)), ..Default::default() }, vec![]);
        run("ux0", &mut p, &shared);
        assert_eq!(p.1, [true, true, true]);
        assert!(!lock::is_on_usb("ux0:a"));
    }

    #[test]
    fn each_failure_shows_its_reason_and_undoes_only_what_was_done() {
        let _s = serial();
        let cases: [(&str, Failure, &[&str]); 7] = [
            ("load_module", Failure::ModuleMissing, &["close_apps", "load_module"]),
            // A card it can't place stops everything before the unmount.
            ("find_card", Failure::UnknownCard, &["close_apps", "load_module", "find_card", "unload_module"]),
            ("find_card", Failure::CardShared, &["close_apps", "load_module", "find_card", "unload_module"]),
            ("stop_mtp", Failure::Mtp, &["close_apps", "load_module", "find_card", "stop_mtp", "unload_module"]),
            (
                "unmount",
                Failure::FileOpen,
                &["close_apps", "load_module", "find_card", "stop_mtp", "unmount", "start_mtp", "unload_module"],
            ),
            // Still in use after the unmount: mounted again, never exposed.
            (
                "card_free",
                Failure::CardShared,
                &["close_apps", "load_module", "find_card", "stop_mtp", "unmount", "card_free", "mount", "start_mtp", "unload_module"],
            ),
            (
                "expose",
                Failure::Driver,
                &[
                    "close_apps",
                    "load_module",
                    "find_card",
                    "stop_mtp",
                    "unmount",
                    "card_free",
                    "expose",
                    "mount",
                    "start_mtp",
                    "unload_module",
                ],
            ),
        ];
        for (call, failure, calls) in cases {
            let (fake, shared) = session(Fake { fail: Some((call, failure)), connect_after: Some(0), ..Default::default() });
            assert_eq!(fake.calls, calls, "{call}");
            let v = shared.view().unwrap();
            assert_eq!(v.heading(), "USB mode didn't start");
            assert_eq!(v.line(), failure.reason());
            assert!(!v.is_on());
            assert!(lock::check("ux0:x").is_ok(), "{call}");
            assert_eq!(shared.take_ending(), None);
            shared.dismiss_failure();
            assert_eq!(shared.view(), None);
        }
    }

    #[test]
    fn no_computer_times_out_and_hands_the_device_back() {
        let _s = serial();
        let (fake, shared) = session(Fake::default());
        assert_eq!(shared.view().unwrap().line(), "No computer answered, so check the cable.");
        assert_eq!(fake.calls.last().map(String::as_str), Some("unload_module"));
        assert!(fake.calls.contains(&"mount".to_string()));
    }

    #[test]
    fn a_pulled_cable_remounts_without_asking() {
        let _s = serial();
        let (fake, shared) = session(Fake { connect_after: Some(1), unplug_after: Some(4), ..Default::default() });
        assert!(fake.calls.ends_with(&["unexpose".into(), "mount".into(), "start_mtp".into(), "unload_module".into()]));
        let ending = shared.take_ending().unwrap();
        assert_eq!(ending, Ending::Unplugged { device: "ux0".into() });
        assert_eq!(ending.message(), "The cable came out, so rescan ux0 to see what changed.");
    }

    #[test]
    fn stopping_while_waiting_for_the_computer_hands_back_at_once() {
        let _s = serial();
        let (fake, shared) = session(Fake { stop_after: Some(3), ..Default::default() });
        assert!(fake.calls.ends_with(&["unexpose".into(), "mount".into(), "start_mtp".into(), "unload_module".into()]));
        assert_eq!(shared.view(), None);
        assert!(matches!(shared.take_ending(), Some(Ending::Stopped { .. })));
    }

    #[test]
    fn a_stuck_scan_fails_before_anything_is_loaded() {
        let _s = serial();
        let (fake, shared) = session(Fake { scan_polls: 1000, ..Default::default() });
        assert!(fake.calls.is_empty());
        assert_eq!(shared.view().unwrap().line(), "The scan didn't stop.");
    }

    #[test]
    fn an_open_file_of_the_apps_own_fails_the_unmount_step() {
        let _s = serial();
        let held = lock::hold("ux0:data/a").unwrap();
        let (fake, shared) = session(Fake { connect_after: Some(0), ..Default::default() });
        drop(held);
        assert_eq!(shared.view().unwrap().line(), "A file is still open.");
        assert!(!fake.calls.contains(&"unmount".to_string()));
        assert!(fake.calls.ends_with(&["start_mtp".into(), "unload_module".into()]));
    }

    #[test]
    fn a_second_start_while_one_runs_is_refused() {
        let _s = serial();
        let held = lock::claim("uma0").unwrap();
        let (fake, shared) = session(Fake::default());
        drop(held);
        assert!(fake.calls.is_empty());
        assert_eq!(shared.view().unwrap().line(), "USB mode is already running.");
    }

    #[test]
    fn every_line_has_no_middle_dot_and_ends_with_an_ellipsis() {
        for s in [Step::StopScan, Step::CloseTailnet, Step::LoadModule, Step::StopMtp, Step::Unmount, Step::Connect] {
            let l = s.line("ux0").unwrap();
            assert!(l.ends_with('…') && !l.contains('·'), "{l}");
        }
        assert_eq!(Step::CloseApps.line("ux0"), None);
    }

    #[test]
    fn a_scan_that_stops_at_once_still_shows_its_line() {
        let _s = serial();
        // The scan reads as running only before the claim.
        let (fake, _) = session(Fake { scan_polls: 1, connect_after: Some(3), stop_after: Some(4), ..Default::default() });
        assert_eq!(fake.lines[0], "USB connecting…|Stopping scan…");
    }

    #[test]
    fn a_backend_that_hands_nothing_over_keeps_the_log_writing() {
        let _s = serial();
        struct Keeps(Fake);
        impl Backend for Keeps {
            fn scan_running(&mut self, d: &str) -> bool { self.0.scan_running(d) }
            fn tailnet_running(&mut self) -> bool { self.0.tailnet_running() }
            fn close_tailnet(&mut self) -> Result<(), Failure> { self.0.close_tailnet() }
            fn close_apps(&mut self) { self.0.close_apps() }
            fn load_module(&mut self) -> Result<(), Failure> { self.0.load_module() }
            fn unload_module(&mut self) { self.0.unload_module() }
            fn find_card(&mut self, d: &str) -> Result<(), Failure> { self.0.find_card(d) }
            fn card_free(&mut self) -> Result<(), Failure> { self.0.card_free() }
            fn stop_mtp(&mut self) -> Result<(), Failure> { self.0.stop_mtp() }
            fn start_mtp(&mut self) { self.0.start_mtp() }
            fn unmount(&mut self, d: &str) -> Result<(), Failure> {
                let held = std::sync::Arc::new(std::sync::Mutex::new(false));
                let h = std::sync::Arc::clone(&held);
                spool::save("ux0:data/VitDirStat/settings.toml", move || *h.lock().unwrap() = true);
                assert!(*held.lock().unwrap(), "the save waited");
                self.0.unmount(d)
            }
            fn mount(&mut self, d: &str) -> Result<(), Failure> { self.0.mount(d) }
            fn lock_shell(&mut self) { self.0.lock_shell() }
            fn unlock_shell(&mut self) { self.0.unlock_shell() }
            fn expose(&mut self, d: &str) -> Result<(), Failure> { self.0.expose(d) }
            fn unexpose(&mut self) { self.0.unexpose() }
            fn computer_connected(&mut self) -> bool { self.0.computer_connected() }
            fn cable_connected(&mut self) -> bool { self.0.cable_connected() }
            fn sleep(&mut self, d: Duration) { self.0.sleep(d) }
            fn hands_over(&self) -> bool { false }
        }
        let shared = Arc::new(Shared::default());
        let mut k = Keeps(Fake { connect_after: Some(1), stop_after: Some(2), shared: Some(Arc::clone(&shared)), ..Default::default() });
        run("ux0", &mut k, &shared);
        assert!(k.0.calls.contains(&"unmount".to_string()));
    }

    /// A [`Fake`] whose scan is a real thread reading folders under the
    /// device lock, as the app's scanner does, and whose waits really wait.
    struct Live {
        fake: Fake,
        scanning: Arc<AtomicBool>,
    }

    impl Backend for Live {
        fn scan_running(&mut self, _: &str) -> bool { self.scanning.load(Ordering::Acquire) }
        fn tailnet_running(&mut self) -> bool { self.fake.tailnet_running() }
        fn close_tailnet(&mut self) -> Result<(), Failure> { self.fake.close_tailnet() }
        fn close_apps(&mut self) { self.fake.close_apps() }
        fn load_module(&mut self) -> Result<(), Failure> { self.fake.load_module() }
        fn unload_module(&mut self) { self.fake.unload_module() }
        fn find_card(&mut self, d: &str) -> Result<(), Failure> { self.fake.find_card(d) }
        fn card_free(&mut self) -> Result<(), Failure> { self.fake.card_free() }
        fn stop_mtp(&mut self) -> Result<(), Failure> { self.fake.stop_mtp() }
        fn start_mtp(&mut self) { self.fake.start_mtp() }
        fn unmount(&mut self, d: &str) -> Result<(), Failure> { self.fake.unmount(d) }
        fn mount(&mut self, d: &str) -> Result<(), Failure> { self.fake.mount(d) }
        fn lock_shell(&mut self) { self.fake.lock_shell() }
        fn unlock_shell(&mut self) { self.fake.unlock_shell() }
        fn expose(&mut self, d: &str) -> Result<(), Failure> { self.fake.expose(d) }
        fn unexpose(&mut self) { self.fake.unexpose() }
        fn computer_connected(&mut self) -> bool { self.fake.computer_connected() }
        fn cable_connected(&mut self) -> bool { self.fake.cable_connected() }
        fn sleep(&mut self, d: Duration) {
            std::thread::sleep(Duration::from_millis(5));
            self.fake.sleep(d)
        }
    }

    /// Reads "folders" of ux0 one at a time, each under `lock::hold`, until
    /// USB mode takes the device; returns how many it read.
    fn scanner(scanning: Arc<AtomicBool>) -> std::thread::JoinHandle<u32> {
        let (scan, first) = scanner_after(scanning, Duration::ZERO);
        first.recv().expect("the scanner must read a folder");
        scan
    }

    /// The same, with the thread's first folder `delay` after the scan is
    /// marked as running, as when a rescan swaps in an empty tree on one
    /// frame and its thread starts after.
    fn scanner_after(scanning: Arc<AtomicBool>, delay: Duration) -> (std::thread::JoinHandle<u32>, std::sync::mpsc::Receiver<()>) {
        let (ready, first) = std::sync::mpsc::channel();
        scanning.store(true, Ordering::Release);
        let scan = std::thread::spawn(move || {
            std::thread::sleep(delay);
            let mut folders = 0;
            while let Ok(held) = lock::hold(&format!("ux0:app/folder{folders}")) {
                std::thread::sleep(Duration::from_millis(1));
                drop(held);
                folders += 1;
                if folders == 1 {
                    ready.send(()).unwrap();
                }
            }
            scanning.store(false, Ordering::Release);
            folders
        });
        (scan, first)
    }

    #[test]
    fn a_scan_running_at_start_is_stopped_first_then_the_mode_connects() {
        let _s = serial();
        let scanning = Arc::new(AtomicBool::new(false));
        let scan = scanner(Arc::clone(&scanning));
        assert!(!scan.is_finished(), "the scan still runs when USB mode starts");
        let shared = Arc::new(Shared::default());
        let fake = Fake { connect_after: Some(1), stop_after: Some(3), shared: Some(Arc::clone(&shared)), ..Default::default() };
        let mut live = Live { fake, scanning: Arc::clone(&scanning) };
        run("ux0", &mut live, &shared);
        let folders = scan.join().unwrap();
        assert!(folders > 0, "the scan read folders before USB mode began");
        assert_eq!(live.fake.lines[0], "USB connecting…|Stopping scan…");
        assert!(live.fake.lines.contains(&"USB connected!|".to_string()), "{:?}", live.fake.lines);
        assert!(live.fake.calls.contains(&"expose".to_string()));
        assert_eq!(shared.take_ending(), Some(Ending::Stopped { device: "ux0".into() }));
        assert!(lock::hold("ux0:app/after").is_ok(), "the device is free again");
    }

    #[test]
    fn a_scan_that_has_not_read_a_folder_yet_still_counts_as_running() {
        let _s = serial();
        let scanning = Arc::new(AtomicBool::new(false));
        // The thread reaches its first folder only after USB mode has
        // claimed the device, so that first hold fails and the scan stops.
        let (scan, _first) = scanner_after(Arc::clone(&scanning), Duration::from_millis(60));
        let shared = Arc::new(Shared::default());
        let fake = Fake { connect_after: Some(1), stop_after: Some(60), shared: Some(Arc::clone(&shared)), ..Default::default() };
        let mut live = Live { fake, scanning: Arc::clone(&scanning) };
        run("ux0", &mut live, &shared);
        assert_eq!(scan.join().unwrap(), 0, "the scan read nothing once USB mode had the device");
        assert_eq!(live.fake.lines[0], "USB connecting…|Stopping scan…");
        assert!(live.fake.lines.contains(&"USB connected!|".to_string()), "{:?}", live.fake.lines);
    }

    #[test]
    fn the_probe_loads_reads_the_table_and_unloads_and_touches_nothing_else() {
        let _s = serial();
        let shared = Arc::new(Shared::default());
        let mut fake = Fake { connect_after: Some(0), shared: Some(Arc::clone(&shared)), ..Default::default() };
        probe("ux0:", &mut fake, &shared);
        assert_eq!(fake.calls, ["load_module", "find_card", "unload_module"]);
        assert!(fake.shell.is_empty(), "the probe never locks the PS button");
        assert_eq!(shared.view().unwrap().line(), "The probe found the card, and the log has the details.");
        assert!(!shared.view().unwrap().is_on());
        assert!(lock::check("ux0:x").is_ok(), "the probe never claims the device");

        let mut fake = Fake { fail: Some(("find_card", Failure::CardShared)), shared: Some(Arc::clone(&shared)), ..Default::default() };
        probe("ux0", &mut fake, &shared);
        assert_eq!(fake.calls, ["load_module", "find_card", "unload_module"]);
        assert_eq!(shared.view().unwrap().line(), "Probe only: Another device is mounted from the same card.");

        let mut fake = Fake { fail: Some(("load_module", Failure::ModuleRefused)), shared: Some(Arc::clone(&shared)), ..Default::default() };
        probe("ux0", &mut fake, &shared);
        assert_eq!(fake.calls, ["load_module"]);
        assert_eq!(shared.view().unwrap().line(), Failure::ModuleRefused.reason());
    }

    #[test]
    fn a_file_held_past_the_drain_wait_stops_the_start_before_the_unmount() {
        let _s = serial();
        // An export writing its report keeps its hold for seconds.
        let held = lock::hold("ux0:data/VitDirStat/reports").unwrap();
        let release = std::thread::spawn(move || {
            std::thread::sleep(DRAIN_WAIT + Duration::from_millis(500));
            drop(held);
        });
        let (fake, shared) = session(Fake { connect_after: Some(0), ..Default::default() });
        release.join().unwrap();
        assert_eq!(shared.view().unwrap().line(), Failure::AppFileOpen.reason());
        assert!(!fake.calls.contains(&"unmount".to_string()), "{:?}", fake.calls);
        assert_eq!(fake.calls.last().map(String::as_str), Some("unload_module"));
        assert!(lock::check("ux0:x").is_ok());
    }

    #[test]
    fn a_mount_that_fails_at_first_is_tried_again() {
        let _s = serial();
        let (fake, shared) = session(Fake { connect_after: Some(1), stop_after: Some(2), mount_fails: Some(2), ..Default::default() });
        assert_eq!(fake.calls.iter().filter(|c| *c == "mount").count(), 3);
        assert_eq!(shared.take_ending(), Some(Ending::Stopped { device: "ux0".into() }));
        assert!(lock::check("ux0:x").is_ok());
    }

    #[test]
    fn a_device_that_never_mounts_again_stays_out_of_reach_and_says_so() {
        let _s = serial();
        let (fake, shared) = session(Fake {
            connect_after: Some(1),
            stop_after: Some(2),
            fail: Some(("mount", Failure::Remount)),
            ..Default::default()
        });
        assert_eq!(fake.calls.iter().filter(|c| *c == "mount").count(), MOUNT_TRIES as usize);
        // The rest of the undo still ran.
        assert!(fake.calls.ends_with(&["start_mtp".to_string(), "unload_module".to_string()]), "{:?}", fake.calls);
        let ending = shared.take_ending().unwrap();
        assert_eq!(ending, Ending::Stranded { device: "ux0".into() });
        assert_eq!(ending.message(), "ux0 couldn't be mounted again, so restart the Vita.");
        assert_eq!(shared.view(), None);
        // Nothing may touch it, and the reason says why.
        let blocked = lock::check("ux0:data/x").unwrap_err();
        assert_eq!(blocked.to_string(), "ux0 couldn't be mounted again, so restart the Vita.");
        // Saves for it stay in memory instead of going to a missing device.
        let wrote = Arc::new(AtomicBool::new(false));
        let w = Arc::clone(&wrote);
        spool::save("ux0:data/VitDirStat/settings.toml", move || w.store(true, Ordering::Release));
        assert!(!wrote.load(Ordering::Acquire));
        lock::unstrand();
        spool::release();
        assert!(wrote.load(Ordering::Acquire));
        assert!(lock::check("ux0:x").is_ok());
    }

    #[test]
    fn the_shell_stays_locked_for_the_whole_session_whatever_the_end() {
        let _s = serial();
        let (fake, _) = session(Fake { connect_after: Some(1), stop_after: Some(2), ..Default::default() });
        assert_eq!(fake.shell, ["lock", "unlock"]);
        let (fake, _) = session(Fake { fail: Some(("unmount", Failure::FileOpen)), ..Default::default() });
        assert_eq!(fake.shell, ["lock", "unlock"]);
        let (fake, _) = session(Fake { connect_after: Some(1), stop_after: Some(2), fail: Some(("mount", Failure::Remount)), ..Default::default() });
        assert_eq!(fake.shell, ["lock", "unlock"]);
        lock::unstrand();
        spool::release();
    }

    #[test]
    fn a_panic_mid_start_still_undoes_every_step_before_it() {
        let _s = serial();
        let (fake, shared) = session(Fake { connect_after: Some(1), panic_on: Some("expose"), ..Default::default() });
        assert_eq!(
            fake.calls,
            [
                "close_apps",
                "load_module",
                "find_card",
                "stop_mtp",
                "unmount",
                "card_free",
                "expose",
                "mount",
                "start_mtp",
                "unload_module"
            ]
        );
        assert_eq!(fake.shell, ["lock", "unlock"]);
        assert_eq!(shared.view().unwrap().line(), Failure::Crashed.reason());
        assert!(lock::check("ux0:x").is_ok());
    }

    const UNDO_AFTER_EXPOSE: [&str; 4] = ["unexpose", "mount", "start_mtp", "unload_module"];

    #[test]
    fn a_suspend_while_connected_ends_the_session_and_mounts_again_on_resume() {
        let _s = serial();
        let (fake, shared) = session(Fake { connect_after: Some(1), sleep_after: Some(4), unplug_after: Some(4), ..Default::default() });
        // Asked before the cable, which the suspend also cut.
        assert_eq!(shared.take_ending(), Some(Ending::Slept { device: "ux0".into() }));
        assert!(fake.calls.ends_with(&UNDO_AFTER_EXPOSE.map(String::from)), "{:?}", fake.calls);
        assert_eq!(fake.shell, ["lock", "unlock"]);
        assert_eq!(shared.view(), None);
        assert!(lock::check("ux0:x").is_ok());
        assert_eq!(
            Ending::Slept { device: "ux0".into() }.message(),
            "USB mode ended when the Vita slept, so rescan ux0."
        );
    }

    #[test]
    fn a_suspend_while_waiting_for_the_computer_ends_it_the_same_way() {
        let _s = serial();
        let (fake, shared) = session(Fake { sleep_after: Some(2), ..Default::default() });
        assert_eq!(shared.take_ending(), Some(Ending::Slept { device: "ux0".into() }));
        assert!(fake.calls.contains(&"expose".to_string()));
        assert!(fake.calls.ends_with(&UNDO_AFTER_EXPOSE.map(String::from)), "{:?}", fake.calls);
        assert!(lock::check("ux0:x").is_ok());
    }

    #[test]
    fn a_device_that_wont_mount_after_a_suspend_is_stranded() {
        let _s = serial();
        let (_, shared) = session(Fake { connect_after: Some(1), sleep_after: Some(3), fail: Some(("mount", Failure::Remount)), ..Default::default() });
        assert_eq!(shared.take_ending(), Some(Ending::Stranded { device: "ux0".into() }));
        assert!(lock::check("ux0:x").is_err());
        lock::unstrand();
        spool::release();
    }

    #[test]
    fn a_suspend_before_the_card_is_exposed_changes_nothing() {
        let _s = serial();
        // The module only marks a session it took the card back from, so a
        // report before the connect wait can't come; the steps up to the
        // wait never ask.
        let (fake, shared) = session(Fake { sleep_after: Some(0), fail: Some(("unmount", Failure::FileOpen)), ..Default::default() });
        assert_eq!(shared.view().unwrap().line(), Failure::FileOpen.reason());
        assert!(!fake.calls.contains(&"expose".to_string()));
    }

    /// Every way a session can end, each with exactly one lock and one
    /// unlock of the PS button and menus, the unlock after everything else.
    #[test]
    fn every_ending_unlocks_the_shell_exactly_once() {
        let _s = serial();
        let base = || Fake { connect_after: Some(1), stop_after: Some(3), ..Default::default() };
        let mut cases: Vec<(String, Fake)> = vec![
            ("stopped".into(), base()),
            ("unplugged".into(), Fake { connect_after: Some(1), unplug_after: Some(3), ..Default::default() }),
            ("slept".into(), Fake { connect_after: Some(1), sleep_after: Some(3), ..Default::default() }),
            ("no computer".into(), Fake::default()),
            ("scan stuck".into(), Fake { scan_polls: 10_000, ..Default::default() }),
            ("tailnet stuck".into(), Fake { tailnet_polls: Some(10_000), ..Default::default() }),
            ("stranded".into(), Fake { fail: Some(("mount", Failure::Remount)), ..base() }),
            ("lock panics".into(), Fake { panic_on: Some("lock_shell"), ..base() }),
        ];
        for (call, failure) in [
            ("close_tailnet", Failure::TailnetStuck),
            ("load_module", Failure::ModuleRefused),
            ("find_card", Failure::UnknownCard),
            ("stop_mtp", Failure::Mtp),
            ("unmount", Failure::FileOpen),
            ("card_free", Failure::CardShared),
            ("expose", Failure::Driver),
        ] {
            cases.push((format!("{call} fails"), Fake { fail: Some((call, failure)), tailnet_polls: Some(1), ..base() }));
            cases.push((format!("{call} panics"), Fake { panic_on: Some(call), tailnet_polls: Some(1), ..base() }));
        }
        for call in ["unexpose", "mount", "start_mtp", "unload_module"] {
            cases.push((format!("undo {call} panics"), Fake { panic_on: Some(call), ..base() }));
        }
        for (name, fake) in cases {
            let (fake, shared) = session(fake);
            assert_eq!(fake.shell, ["lock", "unlock"], "{name}");
            assert!(shared.view().is_none_or(|v| !v.is_on()), "{name}: the session is over");
            lock::unstrand();
            spool::release();
            assert!(lock::check("ux0:x").is_ok(), "{name}");
        }
    }

    #[test]
    fn a_start_refused_before_its_first_step_never_locks() {
        let _s = serial();
        let held = lock::claim("ux0").unwrap();
        let (fake, shared) = session(Fake::default());
        drop(held);
        assert!(fake.shell.is_empty());
        assert_eq!(shared.view().unwrap().line(), Failure::Running.reason());
    }

    #[test]
    fn a_mount_that_lingers_briefly_is_waited_for_then_the_card_goes_out() {
        let _s = serial();
        let (fake, shared) = session(Fake { lingers: 3, connect_after: Some(5), stop_after: Some(7), ..Default::default() });
        assert_eq!(fake.calls.iter().filter(|c| *c == "card_free").count(), 4);
        assert!(fake.calls.contains(&"expose".to_string()));
        assert_eq!(shared.take_ending(), Some(Ending::Stopped { device: "ux0".into() }));
    }

    #[test]
    fn a_mount_that_never_lets_go_refuses_after_the_wait_and_mounts_again() {
        let _s = serial();
        let (fake, shared) = session(Fake { lingers: 100, connect_after: Some(0), ..Default::default() });
        assert_eq!(fake.calls.iter().filter(|c| *c == "card_free").count(), LINGER_POLLS as usize + 1);
        assert!(!fake.calls.contains(&"expose".to_string()), "nothing reaches the computer");
        assert!(fake.calls.ends_with(&["mount".to_string(), "start_mtp".to_string(), "unload_module".to_string()]), "{:?}", fake.calls);
        assert_eq!(shared.view().unwrap().line(), "The card didn't let go after the unmount.");
        assert!(lock::check("ux0:x").is_ok());
    }

    #[test]
    fn a_card_mounted_again_by_something_else_refuses_at_once_with_its_reason() {
        let _s = serial();
        let (fake, shared) = session(Fake { fail: Some(("card_free", Failure::Remounted)), connect_after: Some(0), ..Default::default() });
        assert_eq!(fake.calls.iter().filter(|c| *c == "card_free").count(), 1, "no wait for a remount");
        assert!(!fake.calls.contains(&"expose".to_string()));
        assert_eq!(shared.view().unwrap().line(), "The card was mounted again by something else.");
    }
}
