//! The Vita's side of USB mode: the real backend, which loads `vdsusb` and
//! drives Sony's USB storage driver, and the control the frontend uses to
//! start, stop and show a session.
//!
//! Builds with the `usb-stub` feature use [`super::stub::Stub`] instead, so
//! the device tests never load the module, touch the USB driver or unmount
//! anything.

#[cfg(all(feature = "usb-stub", feature = "usb-real"))]
compile_error!("build usb-real and usb-probe without usb-stub");

#[cfg(any(feature = "usb-real", feature = "usb-stub"))]
use std::ffi::CString;
#[cfg(feature = "usb-real")]
use std::ffi::{c_char, c_int, c_void};
use std::sync::Arc;
#[cfg(any(feature = "usb-real", feature = "usb-stub"))]
use std::thread::{self, JoinHandle};
#[cfg(feature = "usb-real")]
use std::time::Duration;

#[cfg(any(feature = "usb-real", feature = "usb-stub"))]
use vitasdk_sys as sce;

#[cfg(any(feature = "usb-real", feature = "usb-stub"))]
use super::{devices, session};
#[cfg(feature = "usb-real")]
use super::{
    backing::{self, Mount, Refusal},
    bridge::{self, Bridge},
    devices::Exposable,
    retry,
    session::{Backend, Failure},
};
use super::session::{Ending, Shared, View};
use super::firmware;
#[cfg(feature = "usb-stub")]
use super::stub;
use crate::log::log;

#[cfg(any(feature = "usb-real", feature = "usb-stub"))]
fn c(s: &str) -> CString {
    CString::new(s).unwrap_or_default()
}

#[cfg(any(feature = "usb-real", feature = "usb-stub"))]
fn tailnet_running() -> bool {
    [crate::tailnet::APP_ID, crate::tailnet::SERVICE_ID].iter().any(|id| {
        let mut pid: sce::SceUID = 0;
        let name = c(id);
        // SAFETY: `pid` is written, `name` is NUL-terminated.
        unsafe { sce::sceAppMgrGetIdByName(&mut pid, name.as_ptr()) >= 0 }
    })
}

/// The shell's events, which its lock calls need, set up once.
pub fn shell_events() {
    static EVENTS: std::sync::Once = std::sync::Once::new();
    EVENTS.call_once(|| {
        // SAFETY: plain call; the lock calls need it once per process.
        let r = unsafe { vitasdk_sys::sceShellUtilInitEvents(0) };
        log!("shell events: {r:#010x}");
    });
}

/// The real backend. Stub builds leave it out, so they can't load the
/// module or reach the USB driver.
#[cfg(feature = "usb-real")]
mod real {
    use super::*;

    /// Where the real backend writes the embedded modules before loading them.
    const MODULE_DIR: &str = "ux0:data/VitDirStat/module";
    const MODULE_PATH: &str = "ux0:data/VitDirStat/module/vdsusb.skprx";
    const MODULE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/kmod/vdsusb.skprx"));
    /// The user module that hands the app the syscalls' addresses (see
    /// [`crate::usb::bridge`]).
    const BRIDGE_PATH: &str = "ux0:data/VitDirStat/module/vdsbridge.suprx";
    const BRIDGE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/kmod/vdsbridge.suprx"));
    const VSTOR_DRIVER: &str = "SceUsbstorVStorDriver";
    /// The module's own name, as kmod/exports.yml gives it.
    const MODULE_NAME: &str = "vdsusb";
    /// What the session locks: leaving the app, its quick menu and the
    /// power-off menu.
    const SHELL_LOCKS: sce::SceShellUtilLockType =
        sce::SCE_SHELL_UTIL_LOCK_TYPE_PS_BTN | sce::SCE_SHELL_UTIL_LOCK_TYPE_QUICK_MENU | sce::SCE_SHELL_UTIL_LOCK_TYPE_POWEROFF_MENU;
    /// What the computer shows as the disk's maker and revision.
    const DISK_NAME: &str = "PS Vita";
    const DISK_VERSION: &str = "1.00";

    #[repr(C)]
    struct TaiModuleArgs {
        size: usize,
        pid: sce::SceUID,
        args: usize,
        argp: *mut c_void,
        flags: c_int,
    }

    impl TaiModuleArgs {
        fn new() -> TaiModuleArgs {
            TaiModuleArgs { size: std::mem::size_of::<TaiModuleArgs>(), pid: 0, args: 0, argp: std::ptr::null_mut(), flags: 0 }
        }
    }

    /// One mount as `vdsusbListMounts` copies it out (kmod/src/main.c).
    #[repr(C)]
    struct VdsMount {
        mount_id: i32,
        name: [u8; 0x20],
        primary: [u8; 0x40],
        secondary: [u8; 0x40],
        handle: u32,
        state: u32,
        open_entries: u32,
        refs: u32,
        vnodes: u32,
        is_pfs: u32,
    }
    const _: () = assert!(std::mem::size_of::<VdsMount>() == 0xBC);
    const MAX_MOUNTS: usize = 64;

    fn text(bytes: &[u8]) -> String {
        let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
        String::from_utf8_lossy(&bytes[..end]).into_owned()
    }

    /// Writes `bytes` to `path` unless the file there already holds them.
    fn put(path: &str, bytes: &[u8]) -> Result<(), Failure> {
        if std::fs::read(path).is_ok_and(|b| b == bytes) {
            return Ok(());
        }
        std::fs::create_dir_all(MODULE_DIR).and_then(|()| crate::store::write(&mut crate::store::Disk, path, bytes)).map_err(|e| {
            log!("usb: can't write {path}: {e}");
            Failure::ModuleMissing
        })
    }

    /// The kernel's mount table, through the bridge, or its error.
    fn mounts(bridge: &Bridge) -> Result<Vec<Mount>, c_int> {
        let Some(list) = bridge.list_mounts.filter(|_| bridge.is_ready()) else { return Err(-1) };
        let mut out: Vec<VdsMount> = Vec::with_capacity(MAX_MOUNTS);
        // SAFETY: the module writes at most `MAX_MOUNTS` entries and returns
        // how many; only those are read.
        let n = unsafe { list(out.as_mut_ptr().cast(), MAX_MOUNTS as c_int) };
        if n < 0 {
            return Err(n);
        }
        unsafe { out.set_len((n as usize).min(MAX_MOUNTS)) };
        Ok(out
            .iter()
            .map(|m| Mount {
                id: m.mount_id,
                name: text(&m.name),
                primary: text(&m.primary),
                secondary: text(&m.secondary),
                handle: m.handle,
                state: m.state,
                open: m.open_entries,
                refs: m.refs,
                vnodes: m.vnodes,
                pfs: m.is_pfs != 0,
            })
            .collect())
    }

    // vdsusb's own syscalls are reached through the bridge's table, never
    // imported here; see crate::usb::bridge.
    unsafe extern "C" {
        fn taiLoadStartKernelModuleForUser(path: *const c_char, args: *mut TaiModuleArgs) -> sce::SceUID;
        fn taiStopUnloadKernelModuleForUser(modid: sce::SceUID, args: *mut TaiModuleArgs, opt: *mut c_void, res: *mut c_int) -> c_int;
    }

    pub struct Real {
        pub scan_running: Box<dyn FnMut(&str) -> bool + Send>,
        pub device: Exposable,
        pub module: Option<sce::SceUID>,
        /// The block device behind the mount, once [`Backend::find_card`] has
        /// settled it. Nothing is exposed without it.
        pub block: Option<String>,
        /// The table the bridge fills; boxed, so its address holds still
        /// while the bridge has it.
        pub bridge: Box<Bridge>,
        pub bridge_id: Option<sce::SceUID>,
        /// The device's own entry just before the unmount, to tell a mount
        /// that lingers from one made again.
        pub before: Option<Mount>,
        /// The tries since the unmount, so the whole table is logged once.
        pub looks: u32,
    }

    fn log_mount(m: &Mount) {
        log!(
            "usb: mount {:#x} {} on {:?} / {:?}: handle {:#010x}, state {:#x}, open {}, refs {}, vnodes {}{}",
            m.id,
            m.name,
            m.primary,
            m.secondary,
            m.handle,
            m.state,
            m.open,
            m.refs,
            m.vnodes,
            if m.pfs { ", pfs" } else { "" }
        );
    }

    impl Real {
        fn udcd() -> Option<sce::SceUdcdDeviceState> {
            // SAFETY: plain data the call fills in.
            let mut state: sce::SceUdcdDeviceState = unsafe { std::mem::zeroed() };
            let r = unsafe { sce::sceUdcdGetDeviceState(&mut state) };
            (r >= 0).then_some(state)
        }
    }

    /// At launch: nothing of this run can hold the PS button or the menus
    /// yet, so whatever is locked in the app's name goes.
    pub fn unlock_at_launch() {
        shell_events();
        // SAFETY: plain call with the flags a session locks.
        let r = unsafe { sce::sceShellUtilUnlock(SHELL_LOCKS) };
        log!("usb: unlock the PS button and menus at launch: {r:#010x}");
    }

    impl Real {
        /// Loads the bridge, now that vdsusb is loaded, so its imports of
        /// the syscalls resolve, and checks it filled the whole table. Then
        /// tells the module the session began. On any refusal, unloads
        /// what this session loaded.
        fn bridge_and_begin(&mut self, reused: bool) -> Result<(), Failure> {
            // Before anything else calls vdsusb: a copy an older VitDirStat
            // left loaded may speak another ABI. The bridge asks through a
            // syscall every bridge-era copy has, so asking is always safe.
            let loaded = self.load_bridge();
            let module = self.bridge.check_module(reused);
            log!("usb: the loaded {MODULE_NAME}: {module:?} (bridge {}, app ABI {})", if loaded.is_ok() { "ready" } else { "not loaded" }, bridge::ABI);
            match module {
                bridge::Module::Matches => {}
                bridge::Module::Outdated => {
                    self.unload_module();
                    return Err(Failure::ModuleOutdated);
                }
                bridge::Module::Refused => {
                    self.unload_module();
                    return Err(loaded.err().unwrap_or(Failure::ModuleRefused));
                }
            }
            let begin = self.bridge.begin.filter(|_| self.bridge.is_ready());
            // SAFETY: the bridge filled the table with vdsusb's syscalls.
            let r = begin.map_or(-1, |f| unsafe { f(self.device.mount_id) });
            log!("usb: begin the module's session: {r:#010x}");
            if r < 0 {
                self.unload_module();
                return Err(Failure::ModuleRefused);
            }
            Ok(())
        }

        fn load_bridge(&mut self) -> Result<(), Failure> {
            put(BRIDGE_PATH, BRIDGE)?;
            self.bridge.clear();
            let mut table: *mut Bridge = &mut *self.bridge;
            let path = c(BRIDGE_PATH);
            let mut status: c_int = 0;
            // SAFETY: argp points at a pointer to the boxed table, which
            // lives in this process as long as `self`; the bridge's
            // module_start writes the table through it before it returns.
            let id = unsafe {
                sce::sceKernelLoadStartModule(
                    path.as_ptr(),
                    std::mem::size_of::<*mut Bridge>() as sce::SceSize,
                    (&mut table as *mut *mut Bridge).cast(),
                    0,
                    std::ptr::null_mut(),
                    &mut status,
                )
            };
            log!("usb: load the bridge {BRIDGE_PATH}: {id:#010x} (start {status:#x}), ready {}", self.bridge.is_ready());
            if id < 0 {
                self.bridge.clear();
                return Err(Failure::ModuleRefused);
            }
            self.bridge_id = Some(id);
            if !self.bridge.is_ready() {
                return Err(Failure::ModuleRefused);
            }
            Ok(())
        }

        /// The bridge's entry for marking the card exposed, once it's ready.
        fn mark_exposed(&self, on: bool) {
            if let Some(f) = self.bridge.exposed.filter(|_| self.bridge.is_ready()) {
                // SAFETY: the bridge filled the table with vdsusb's syscalls.
                unsafe { f(c_int::from(on)) };
            }
        }
    }

    impl Backend for Real {
        fn scan_running(&mut self, device: &str) -> bool {
            (self.scan_running)(device)
        }

        fn tailnet_running(&mut self) -> bool {
            tailnet_running()
        }

        fn close_tailnet(&mut self) -> Result<(), Failure> {
            crate::tailnet::ask_to_stop(&crate::tailnet::Client::default(), crate::tailnet::SERVICE_DIR);
            let name = c(crate::tailnet::APP_ID);
            // the session waits for both to be gone, so an app that wasn't open is no failure
            // SAFETY: NUL-terminated title ID.
            let r = unsafe { sce::sceAppMgrDestroyAppByName(name.as_ptr()) };
            log!("usb: close {}: {r:#010x}", crate::tailnet::APP_ID);
            Ok(())
        }

        fn close_apps(&mut self) {
            // SAFETY: no arguments.
            let r = unsafe { sce::sceAppMgrDestroyOtherApp() };
            log!("usb: close other apps: {r:#010x}");
        }

        fn load_module(&mut self) -> Result<(), Failure> {
            let driver = c(VSTOR_DRIVER);
            let buf = [0u8; 8];
            // SAFETY: the name is NUL-terminated and the buffer is the 8 bytes the call asks for.
            let found = unsafe { sce::_vshKernelSearchModuleByName(driver.as_ptr(), buf.as_ptr().cast()) };
            if found < 0 {
                log!("usb: {VSTOR_DRIVER} not loaded: {found:#010x}");
                return Err(Failure::DriverMissing);
            }
            // A copy left from an earlier session (the app was closed, or an
            // unload failed) still has the driver patched, and a second copy
            // would refuse to start on the bytes the first one cleared.
            let own = c(MODULE_NAME);
            let mine = [0u8; 8];
            // SAFETY: as above.
            let loaded = unsafe { sce::_vshKernelSearchModuleByName(own.as_ptr(), mine.as_ptr().cast()) };
            if loaded >= 0 {
                log!("usb: {MODULE_NAME} is still loaded from an earlier session; checking it");
                return self.bridge_and_begin(true);
            }
            // The module ships inside the app and goes to the card only now.
            put(MODULE_PATH, MODULE)?;
            let path = c(MODULE_PATH);
            let mut args = TaiModuleArgs::new();
            // SAFETY: the path is NUL-terminated and `args` is the struct taiHEN expects.
            let id = unsafe { taiLoadStartKernelModuleForUser(path.as_ptr(), &mut args) };
            log!("usb: load {MODULE_PATH}: {id:#010x}");
            if id < 0 {
                return Err(Failure::ModuleRefused);
            }
            self.module = Some(id);
            self.bridge_and_begin(false)
        }

        fn unload_module(&mut self) {
            if let Some(end) = self.bridge.end.filter(|_| self.bridge.is_ready()) {
                // SAFETY: the bridge filled the table with vdsusb's syscalls.
                let r = unsafe { end() };
                log!("usb: end the module's session: {r:#010x}");
            }
            // The bridge first: its code goes, so the table is emptied with it.
            if let Some(id) = self.bridge_id.take() {
                let mut status: c_int = 0;
                // SAFETY: `id` came from the load; no arguments are passed.
                let r = unsafe { sce::sceKernelStopUnloadModule(id, 0, std::ptr::null_mut(), 0, std::ptr::null_mut(), &mut status) };
                log!("usb: unload the bridge: {r:#010x}");
            }
            self.bridge.clear();
            let Some(id) = self.module.take() else { return };
            let mut args = TaiModuleArgs::new();
            let mut res = 0;
            // SAFETY: `id` came from the load; the pointers are valid for the call.
            let r = unsafe { taiStopUnloadKernelModuleForUser(id, &mut args, std::ptr::null_mut(), &mut res) };
            // SCE_KERNEL_ERROR_MODULEMGR_IN_USE: a module that exports a
            // syscall library doesn't unload. It stays until a restart, and
            // the next start finds it and checks its ABI (see bridge.rs).
            if r as u32 == 0x8002_D002 {
                log!("usb: unload module: {r:#010x} (in use: it stays loaded until a restart, and the next start reuses it)");
            } else {
                log!("usb: unload module: {r:#010x} ({res:#x})");
            }
        }

        fn find_card(&mut self, device: &str) -> Result<(), Failure> {
            let table = mounts(&self.bridge).map_err(|e| {
                log!("usb: can't read the mount table: {e}");
                Failure::UnknownCard
            })?;
            for m in &table {
                log_mount(m);
            }
            match backing::backing(&table, self.device.mount_id) {
                Ok(block) => {
                    log!("usb: {device} is on {block}");
                    self.block = Some(block);
                    self.before = table.iter().find(|m| m.id == self.device.mount_id).cloned();
                    self.looks = 0;
                    Ok(())
                }
                Err(why) => {
                    log!("usb: won't expose {device}: {why}");
                    Err(if matches!(why, Refusal::Shared { .. }) { Failure::CardShared } else { Failure::UnknownCard })
                }
            }
        }

        fn card_free(&mut self) -> Result<(), Failure> {
            let (Some(block), Some(before)) = (self.block.clone(), self.before.clone()) else { return Err(Failure::UnknownCard) };
            let table = mounts(&self.bridge).map_err(|e| {
                log!("usb: can't read the mount table after the unmount: {e}");
                Failure::UnknownCard
            })?;
            self.looks += 1;
            let after = backing::after_unmount(&table, &before, &block);
            // The whole table on the first look that isn't free, then only
            // the device's own entry, so the log shows what changed.
            if after != backing::AfterUnmount::Free {
                if self.looks == 1 {
                    log!("usb: the mount table after the unmount:");
                    table.iter().for_each(log_mount);
                } else if let Some(m) = table.iter().find(|m| m.id == before.id) {
                    log_mount(m);
                }
            }
            log!("usb: after the unmount, look {}: {after:?} (handle before {:#010x})", self.looks, before.handle);
            match after {
                backing::AfterUnmount::Free => Ok(()),
                backing::AfterUnmount::Lingers => Err(Failure::CardLingers),
                backing::AfterUnmount::Remounted => Err(Failure::Remounted),
                backing::AfterUnmount::Shared(with) => {
                    log!("usb: {block} is still used by {with} after the unmount");
                    Err(Failure::CardShared)
                }
            }
        }

        fn stop_mtp(&mut self) -> Result<(), Failure> {
            // SAFETY: plain call. An error here usually means MTP wasn't running.
            let r = unsafe { sce::sceMtpIfStopDriver(1) };
            log!("usb: stop MTP: {r:#010x}");
            // The stop returns before MTP's driver is off the controller,
            // and USB storage can't start until it is: wait for the
            // controller to read deactivated, then go on either way, since
            // the start retries too.
            let activated = sce::SCE_UDCD_STATUS_ACTIVATED as i32;
            let mut last = 0;
            let (r, tries) = retry::retry(
                retry::TRIES,
                |_| {
                    last = Real::udcd().map_or(-1, |s| s.state);
                    if last >= 0 && last & activated != 0 { retry::DRIVER_IN_PROGRESS } else { 0 }
                },
                |r| r == retry::DRIVER_IN_PROGRESS,
                || thread::sleep(session::POLL),
            );
            log!("usb: the USB controller after MTP: state {last:#x}, {} after {tries} looks", if r >= 0 { "free" } else { "still active" });
            Ok(())
        }

        fn start_mtp(&mut self) {
            // Right after USB storage stops, the controller can still be
            // busy; Content Manager's link needs MTP back without a restart.
            let (r, tries) = retry::retry(
                retry::TRIES,
                |n| {
                    // SAFETY: plain call.
                    let r = unsafe { sce::sceMtpIfStartDriver(1) };
                    if r < 0 && n < retry::TRIES {
                        log!("usb: start MTP, try {n}: {r:#010x}");
                    }
                    r
                },
                |r| r == retry::DRIVER_IN_PROGRESS || r == retry::MTP_NOT_READY,
                || thread::sleep(session::POLL),
            );
            log!("usb: start MTP: {r:#010x} after {tries} tries");
        }

        fn unmount(&mut self, device: &str) -> Result<(), Failure> {
            // Forced: the system keeps this app's own folder mounted as app0:,
            // so ux0 always reads as busy. Other apps are closed and this
            // app's files drained by now; app0: isn't used after start-up.
            // SAFETY: plain call with a mount ID from the table.
            let r = unsafe { sce::vshIoUmount(self.device.mount_id, 1, 0, 0) };
            log!("usb: unmount {device}: {r:#010x}");
            if r < 0 { Err(Failure::FileOpen) } else { Ok(()) }
        }

        fn mount(&mut self, device: &str) -> Result<(), Failure> {
            let mut work = [0u8; 0x100];
            // SAFETY: the work buffer is the zeroed 0x100 bytes the call asks for; 2 is read-write.
            let r = unsafe { sce::_vshIoMount(self.device.mount_id, std::ptr::null(), 2, work.as_mut_ptr().cast()) };
            log!("usb: mount {device}: {r:#010x}");
            if r < 0 { Err(Failure::Remount) } else { Ok(()) }
        }

        fn lock_shell(&mut self) {
            shell_events();
            // SAFETY: plain call with lock flags.
            let r = unsafe { sce::sceShellUtilLock(SHELL_LOCKS) };
            log!("usb: lock the PS button and menus: {r:#010x}");
        }

        fn unlock_shell(&mut self) {
            // SAFETY: plain call with the flags `lock_shell` set.
            let r = unsafe { sce::sceShellUtilUnlock(SHELL_LOCKS) };
            log!("usb: unlock the PS button and menus: {r:#010x}");
        }

        fn expose(&mut self, device: &str) -> Result<(), Failure> {
            let Some(card) = self.block.clone() else { return Err(Failure::UnknownCard) };
            let (name, version, block) = (c(DISK_NAME), c(DISK_VERSION), c(&card));
            // Marked before the start, so an exit at any point after it
            // still takes the card back.
            self.mark_exposed(true);
            // SAFETY: NUL-terminated strings that outlive the calls.
            let (a, b) = unsafe {
                (sce::sceUsbstorVStorSetDeviceInfo(name.as_ptr(), version.as_ptr()), sce::sceUsbstorVStorSetImgFilePath(block.as_ptr()))
            };
            // Only once both are set, and again while another driver is
            // still coming off the controller.
            let s = if a < 0 || b < 0 {
                -1
            } else {
                retry::retry(
                    retry::TRIES,
                    |n| {
                        // SAFETY: plain call.
                        let s = unsafe { sce::sceUsbstorVStorStart(sce::SCE_USBSTOR_VSTOR_TYPE_FAT) };
                        if s < 0 {
                            log!("usb: start USB storage, try {n}: {s:#010x}");
                        }
                        s
                    },
                    |s| s == retry::DRIVER_IN_PROGRESS,
                    || thread::sleep(session::POLL),
                )
                .0
            };
            log!("usb: expose {device} as {card}: info {a:#010x}, path {b:#010x}, start {s:#010x}");
            if a < 0 || b < 0 || s < 0 {
                if s >= 0 {
                    self.unexpose();
                } else {
                    self.mark_exposed(false);
                }
                return Err(Failure::Driver);
            }
            Ok(())
        }

        fn unexpose(&mut self) {
            // First, so a suspend or an exit in between doesn't stop it twice.
            self.mark_exposed(false);
            // SAFETY: plain call.
            let r = unsafe { sce::sceUsbstorVStorStop() };
            log!("usb: stop USB storage: {r:#010x}");
        }

        fn computer_connected(&mut self) -> bool {
            Real::udcd().is_some_and(|s| s.connection & sce::SCE_UDCD_STATUS_CONNECTION_ESTABLISHED as i32 != 0)
        }

        fn slept(&mut self) -> bool {
            let Some(ended) = self.bridge.ended.filter(|_| self.bridge.is_ready()) else { return false };
            // SAFETY: the bridge filled the table with vdsusb's syscalls.
            let r = unsafe { ended() };
            if r == 1 {
                log!("usb: the module took the card back for a suspend");
            }
            r == 1
        }

        fn cable_connected(&mut self) -> bool {
            // If the state can't be read, the cable counts as in, so a failed
            // read never pulls the device from under the computer.
            Real::udcd().is_none_or(|s| s.cable & sce::SCE_UDCD_STATUS_CABLE_CONNECTED as i32 != 0)
        }

        fn sleep(&mut self, d: Duration) {
            thread::sleep(d);
        }
    }
}

/// The frontend's handle on USB mode.
pub struct Control {
    shared: Arc<Shared>,
    #[cfg(any(feature = "usb-real", feature = "usb-stub"))]
    thread: Option<JoinHandle<()>>,
    /// Whether this console gets USB mode at all.
    pub supported: bool,
}

impl Control {
    pub fn new() -> Control {
        use vitasdk_sys::{SceKernelFwInfo, _vshSblGetSystemSwVersion, sceKernelIsPSVitaTV};
        // SAFETY: plain data the call fills in; `size` says how big.
        let mut real: SceKernelFwInfo = unsafe { std::mem::zeroed() };
        real.size = std::mem::size_of::<SceKernelFwInfo>() as u32;
        let ok = unsafe { _vshSblGetSystemSwVersion(&mut real) } >= 0;
        // SAFETY: plain query.
        let is_pstv = unsafe { sceKernelIsPSVitaTV() } != 0;
        let supported = ok && firmware::usb_supported(real.version, is_pstv);
        log!(
            "usb: real firmware {:#010x}, PS TV {is_pstv}, {}{}",
            real.version,
            if supported { "supported" } else { "hidden" },
            if cfg!(feature = "usb-stub") {
                ", stub backend"
            } else if cfg!(feature = "usb-probe") {
                ", probe build"
            } else if !cfg!(feature = "usb-real") {
                ", disabled"
            } else {
                ""
            }
        );
        #[cfg(feature = "usb-real")]
        if supported {
            real::unlock_at_launch();
        }
        Control {
            shared: Arc::new(Shared::default()),
            #[cfg(any(feature = "usb-real", feature = "usb-stub"))]
            thread: None,
            supported,
        }
    }

    /// Starts a session on `device` (the "USB exposes" setting) on its own
    /// thread. `scan_running` says whether the app still scans a device.
    #[cfg(any(feature = "usb-real", feature = "usb-stub"))]
    pub fn start(&mut self, device: &str, scan_running: impl FnMut(&str) -> bool + Send + 'static) {
        if self.thread.as_ref().is_some_and(|t| !t.is_finished()) {
            return;
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        self.shared.dismiss_failure();
        let shared = Arc::clone(&self.shared);
        let Some(exposable) = devices::find(device) else {
            log!("usb: {device} can't be exposed");
            return;
        };
        let device = exposable.name;
        #[cfg(feature = "usb-stub")]
        let _ = exposable;
        let spawned = thread::Builder::new().name("usb".into()).stack_size(64 * 1024).spawn(move || {
            log!("usb: start on {device}");
            #[cfg(feature = "usb-stub")]
            let mut b = stub::Stub::new(stub::next_outcome(), scan_running, tailnet_running);
            #[cfg(feature = "usb-real")]
            let mut b = real::Real {
                scan_running: Box::new(scan_running),
                device: exposable,
                module: None,
                block: None,
                bridge: Box::new(super::bridge::Bridge::empty()),
                bridge_id: None,
                before: None,
                looks: 0,
            };
            #[cfg(feature = "usb-probe")]
            session::probe(device, &mut b, &shared);
            #[cfg(not(feature = "usb-probe"))]
            session::run(device, &mut b, &shared);
            log!("usb: session over: {:?}", shared.view());
        });
        match spawned {
            Ok(t) => self.thread = Some(t),
            Err(e) => log!("usb: can't start the session thread: {e}"),
        }
    }

    pub fn stop(&self) {
        self.shared.request_stop();
    }

    pub fn dismiss(&self) {
        self.shared.dismiss_failure();
    }

    pub fn view(&self) -> Option<View> {
        self.shared.view()
    }

    pub fn take_ending(&mut self) -> Option<Ending> {
        self.shared.take_ending()
    }

    /// Whether the Vita should stay awake: the mode runs or starts.
    pub fn is_busy(&self) -> bool {
        self.view().is_some_and(|v| v.is_on())
    }
}
