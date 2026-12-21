//! The Vita side of Tailvita-MCP: what only the Vita can do for the jobs in
//! [`crate::tailnet::flow`], and the frontend's part of its screens.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::time::{Duration, Instant};

use vitasdk_sys as sce;

use crate::app::App;
use crate::app::tailnet::Request;
use crate::log::log;
use crate::tailnet::flow::{BACKGROUND, Flow, Job, Paths, Platform, Waits, Worker};
use crate::tailnet::https::Github;
use crate::tailnet::{self, Client};
use crate::usb::lock as usb_lock;

/// The version "Not now" was for.
const SKIPPED: &str = "ux0:data/VitDirStat/tailnet-skipped";
/// Where the package unpacks before the promoter takes it.
const STAGED: &str = "ux0:data/VitDirStat/tailnet-staged";
const SHELL: &CStr = c"NPXS19999";
/// How often the running step's spinner turns.
const SPIN_EVERY: Duration = Duration::from_millis(120);

#[repr(C)]
struct TaiModuleArgs {
    size: usize,
    pid: sce::SceUID,
    args: usize,
    argp: *mut c_void,
    flags: c_int,
}

// what taihen.h's taiLoadStartModuleForPid, an inline helper, calls
unsafe extern "C" {
    fn taiLoadStartModuleForPidForUser(path: *const c_char, args: *mut TaiModuleArgs) -> sce::SceUID;
}

/// SceShell's process, checked by asking for its title back.
fn shell_pid() -> Option<sce::SceUID> {
    let mut pid: sce::SceUID = -1;
    let mut name = [0 as c_char; 32];
    // SAFETY: `pid` is written, and `name` has room for a title ID.
    let found = unsafe { sce::sceAppMgrGetIdByName(&mut pid, SHELL.as_ptr()) >= 0 && pid > 0 && sce::sceAppMgrGetNameById(pid, name.as_mut_ptr()) >= 0 };
    name[31] = 0;
    // SAFETY: the last byte is a NUL.
    (found && unsafe { CStr::from_ptr(name.as_ptr()) } == SHELL).then_some(pid)
}

struct Console;

impl Platform for Console {
    fn load_module(&self, path: &str) {
        let Some(pid) = shell_pid() else {
            log!("tailnet: no SceShell process");
            return;
        };
        let Ok(path) = CString::new(path) else { return };
        let mut args = TaiModuleArgs { size: size_of::<TaiModuleArgs>(), pid, args: 0, argp: std::ptr::null_mut(), flags: 0 };
        // SAFETY: the path and the arguments live until the call returns.
        let id = unsafe { taiLoadStartModuleForPidForUser(path.as_ptr(), &mut args) };
        log!("tailnet: SceShell module: {id:#010x}");
    }

    fn is_service_running(&self) -> bool {
        tailnet::SERVICE_ID.is_running()
    }

    fn install(&self, vpk: &str) -> Result<(), String> {
        tailnet::APP_ID.close();
        super::install::install_package(vpk, STAGED)
    }

    fn uninstall(&self) -> Result<(), String> {
        tailnet::APP_ID.close();
        super::install::delete_title(tailnet::APP_ID)
    }

    fn stay_open(&self, on: bool) {
        crate::usb::vita::shell_events();
        let lock = sce::SCE_SHELL_UTIL_LOCK_TYPE_PS_BTN;
        // SAFETY: plain calls with a lock flag.
        let r = unsafe { if on { sce::sceShellUtilLock(lock) } else { sce::sceShellUtilUnlock(lock) } };
        log!("tailnet: PS button {}: {r:#010x}", if on { "locked" } else { "unlocked" });
    }
}

/// A title by its ID, such as `TVIT00014`.
trait Title {
    fn is_running(&self) -> bool;
    fn close(&self);
}

impl Title for str {
    fn is_running(&self) -> bool {
        let Ok(name) = CString::new(self) else { return false };
        let mut pid: sce::SceUID = -1;
        // SAFETY: `pid` is written, `name` is NUL-terminated.
        unsafe { sce::sceAppMgrGetIdByName(&mut pid, name.as_ptr()) >= 0 && pid > 0 }
    }

    fn close(&self) {
        let Ok(name) = CString::new(self) else { return };
        if self.is_running() {
            // SAFETY: NUL-terminated title ID.
            let r = unsafe { sce::sceAppMgrDestroyAppByName(name.as_ptr()) };
            log!("tailnet: close {self}: {r:#010x}");
        }
    }
}

/// The Vita's real firmware as `0x0365`, not the one HENkaku may spoof.
fn firmware() -> u32 {
    // SAFETY: plain data the call fills in; `size` says how big.
    let mut real: sce::SceKernelFwInfo = unsafe { std::mem::zeroed() };
    real.size = size_of::<sce::SceKernelFwInfo>() as u32;
    // SAFETY: the call writes only into the struct it's given.
    if unsafe { sce::_vshSblGetSystemSwVersion(&mut real) } < 0 { 0 } else { real.version >> 16 }
}

/// The frontend's end: it passes requests to the jobs and events back.
pub struct Control {
    worker: Option<Worker>,
    has_checked: bool,
    /// The state last logged, which the device tests wait for.
    logged: String,
    spun: Instant,
}

impl Control {
    pub fn new(app: &mut App) -> Control {
        app.set_firmware(firmware());
        app.tailnet.skipped = std::fs::read_to_string(SKIPPED).ok().filter(|v| !v.is_empty());
        if !app.tailnet.seen.is_supported() {
            return Control { worker: None, has_checked: true, logged: String::new(), spun: Instant::now() };
        }
        // a crash during a start or an install leaves the PS button locked
        Console.stay_open(false);
        let flow = Flow {
            client: Client::default(),
            fetch: Box::new(Github::new()),
            platform: Box::new(Console),
            paths: Paths::default(),
            waits: Waits::default(),
        };
        let worker = Worker::start(flow).inspect_err(|e| log!("can't start the tailnet thread: {e}")).ok();
        Control { worker, has_checked: false, logged: String::new(), spun: Instant::now() }
    }

    fn run(&mut self, id: u64, job: Job) {
        log!("tailnet: job {id} {}", name_of(&job));
        if let Some(w) = &mut self.worker {
            w.run(id, job);
        }
    }

    /// Does what a screen asked for. `RestartVita` is the frontend's.
    pub fn handle(&mut self, request: Request) {
        match request {
            Request::Run { id, job } => self.run(id, job),
            Request::Cancel => {
                if let Some(w) = &self.worker {
                    w.cancel();
                }
            }
            Request::Skip(version) => {
                if !usb_lock::is_on_usb(SKIPPED) {
                    let _ = std::fs::write(SKIPPED, version);
                }
            }
            Request::RestartVita => {}
        }
    }

    /// Starts the launch jobs once Wi-Fi is up, and passes on what the jobs
    /// said. Returns true when the screen changed.
    pub fn tick(&mut self, app: &mut App, shared: impl Fn(bool)) -> bool {
        if !self.has_checked && app.connect.wifi && usb_lock::device().is_none() {
            self.has_checked = true;
            let seen = &app.tailnet.seen;
            if seen.installed.as_ref().is_some_and(|i| !i.is_too_new()) {
                let is_setup_open = std::fs::read(format!("{}/setup", tailnet::SERVICE_DIR)).is_ok_and(|b| !b.is_empty());
                if is_setup_open && !seen.installed.as_ref().is_some_and(|i| i.is_too_old()) {
                    self.run(BACKGROUND, Job::Resume);
                }
                self.run(BACKGROUND, Job::Check);
            }
        }
        let events = self.worker.as_ref().map(Worker::take).unwrap_or_default();
        let mut changed = false;
        for (id, event) in events {
            if let tailnet::flow::Event::Shared(on) = event {
                shared(on);
            }
            changed |= app.tailnet_event(id, event);
        }
        changed |= app.tailnet_tick();
        if self.spun.elapsed() >= SPIN_EVERY {
            self.spun = Instant::now();
            changed |= app.tailnet_spin();
        }
        let now = format!("state={} {}", app.tailnet.seen.trace(), app.tailnet.trace());
        if now != self.logged {
            log!("tailnet: {now}");
            self.logged = now;
        }
        changed
    }

    /// USB mode stopped the service, so it starts again if VitaCompanion
    /// was shared.
    pub fn after_usb(&mut self, app: &App) {
        if app.tailnet.seen.shared && app.tailnet.seen.installed.is_some() {
            self.run(BACKGROUND, Job::Share(true));
        }
    }
}

/// The job without what it carries.
fn name_of(job: &Job) -> String {
    format!("{job:?}").split([' ', '{', '(']).next().unwrap_or_default().to_string()
}

/// Restarts the Vita. Returns only if the system refused.
pub fn restart() {
    // SAFETY: a plain call with no arguments.
    let r = unsafe { sce::scePowerRequestColdReset() };
    log!("tailnet: restart the Vita: {r:#010x}");
}
