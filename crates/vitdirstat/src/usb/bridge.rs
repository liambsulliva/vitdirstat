//! The table `vdsbridge.suprx` fills with the addresses of `vdsusb`'s
//! syscalls (kmod/bridge/main.c).
//!
//! The app doesn't import those syscalls. A process's imports are resolved
//! once, when it starts, and `vdsusb` only loads when USB mode starts, so an
//! import made at launch stays unresolved: the first call jumps to address
//! 0 and the app crashes (C2-12828-1, seen on the Vita). The bridge is a
//! user module loaded after `vdsusb`, so its imports resolve; the app calls
//! only through this table, and only once [`Bridge::is_ready`].

use std::ffi::{c_int, c_void};

/// What the bridge writes into `version`, last, once every entry is set.
pub const VERSION: u32 = 2;

/// The vdsusb ABI this app speaks: `VDSUSB_ABI` in kmod/src/main.c. A copy
/// still loaded from an older VitDirStat answers another number, or has no
/// `vdsusbVersion` at all, which keeps the bridge from loading.
pub const ABI: c_int = 2;

/// What the loaded vdsusb turned out to be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Module {
    /// It speaks [`ABI`]: go ahead.
    Matches,
    /// A copy left loaded by an older VitDirStat: only a restart replaces it.
    Outdated,
    /// The copy this session loaded didn't work.
    Refused,
}

/// Same fields, same order and, on the Vita's 32-bit ARM, the same 0x20
/// bytes as `VdsBridge` in kmod/bridge/main.c.
#[repr(C)]
#[derive(Debug, Default)]
pub struct Bridge {
    /// Set by the app, so the bridge can refuse a table of another layout.
    pub size: u32,
    pub version: u32,
    pub list_mounts: Option<unsafe extern "C" fn(out: *mut c_void, capacity: c_int) -> c_int>,
    pub begin: Option<unsafe extern "C" fn(mount_id: c_int) -> c_int>,
    pub exposed: Option<unsafe extern "C" fn(on: c_int) -> c_int>,
    pub ended: Option<unsafe extern "C" fn() -> c_int>,
    pub end: Option<unsafe extern "C" fn() -> c_int>,
    pub module_version: Option<unsafe extern "C" fn() -> c_int>,
}

/// The fields in order, checked against the C struct by a host test.
#[cfg(test)]
const FIELDS: [&str; 8] = ["size", "version", "list_mounts", "begin", "exposed", "ended", "end", "module_version"];

impl Bridge {
    /// A table for the bridge to fill: its size set, everything else empty.
    pub fn empty() -> Bridge {
        Bridge { size: std::mem::size_of::<Bridge>() as u32, ..Bridge::default() }
    }

    /// Whether the bridge filled every entry; nothing may be called before.
    pub fn is_ready(&self) -> bool {
        self.version == VERSION
            && self.list_mounts.is_some()
            && self.begin.is_some()
            && self.exposed.is_some()
            && self.ended.is_some()
            && self.end.is_some()
            && self.module_version.is_some()
    }

    /// Checks the loaded vdsusb before anything else calls it. `reused`
    /// says it was already loaded when USB mode started. A bridge that
    /// didn't load or fill its table means a syscall it imports is missing:
    /// an older copy, if reused.
    pub fn check_module(&self, reused: bool) -> Module {
        let version = self.module_version.filter(|_| self.is_ready()).map(|f| {
            // SAFETY: the bridge filled the table with vdsusb's syscalls.
            unsafe { f() }
        });
        match version {
            Some(v) if v == ABI => Module::Matches,
            _ if reused => Module::Outdated,
            _ => Module::Refused,
        }
    }

    /// Back to empty, once the bridge is unloaded and its code is gone.
    pub fn clear(&mut self) {
        *self = Bridge::empty();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    unsafe extern "C" fn one(_: c_int) -> c_int {
        0
    }
    unsafe extern "C" fn none() -> c_int {
        0
    }
    unsafe extern "C" fn list(_: *mut c_void, _: c_int) -> c_int {
        0
    }
    unsafe extern "C" fn abi_now() -> c_int {
        ABI
    }
    unsafe extern "C" fn abi_older() -> c_int {
        ABI - 1
    }

    fn filled() -> Bridge {
        Bridge {
            version: VERSION,
            list_mounts: Some(list),
            begin: Some(one),
            exposed: Some(one),
            ended: Some(none),
            end: Some(none),
            module_version: Some(abi_now),
            ..Bridge::empty()
        }
    }

    #[test]
    fn nothing_is_ready_until_the_bridge_fills_every_entry_and_the_version() {
        assert!(!Bridge::empty().is_ready());
        assert!(filled().is_ready());
        assert!(!Bridge { version: VERSION + 1, ..filled() }.is_ready());
        assert!(!Bridge { version: 0, ..filled() }.is_ready(), "the version comes last");
        assert!(!Bridge { exposed: None, ..filled() }.is_ready());
        assert!(!Bridge { module_version: None, ..filled() }.is_ready());
        let mut b = filled();
        b.clear();
        assert!(!b.is_ready());
        assert_eq!(b.size as usize, std::mem::size_of::<Bridge>());
    }

    #[test]
    fn the_table_matches_the_c_struct() {
        let c = include_str!("../../../../kmod/bridge/main.c");
        let body = c.split("typedef struct {").nth(1).and_then(|s| s.split("} VdsBridge;").next()).expect("VdsBridge in main.c");
        let names: Vec<&str> = body
            .lines()
            .filter_map(|l| {
                let l = l.trim().trim_end_matches(';');
                if l.is_empty() || l.starts_with("//") {
                    return None;
                }
                // `uint32_t size` or `int (*begin)(int mount_id)`
                Some(match l.find("(*") {
                    Some(i) => &l[i + 2..l[i..].find(')').map_or(l.len(), |j| i + j)],
                    None => l.rsplit(' ').next().unwrap_or(l),
                })
            })
            .collect();
        assert_eq!(names, FIELDS);
        // Two u32s and five function pointers: 0x1C on the Vita, where a
        // pointer is 4 bytes, and the same layout wherever the tests run.
        assert!(c.contains("_Static_assert(sizeof(VdsBridge) == 0x20"));
        assert_eq!(std::mem::size_of::<Bridge>(), 8 + 6 * std::mem::size_of::<usize>());
        assert!(c.contains(&format!("#define BRIDGE_VERSION {VERSION}")));
    }

    #[test]
    fn the_abi_matches_the_kernel_modules() {
        let k = include_str!("../../../../kmod/src/main.c");
        assert!(k.contains(&format!("#define VDSUSB_ABI {ABI}")), "kmod/src/main.c and bridge.rs disagree on the ABI");
        assert!(k.contains("int vdsusbVersion(void)"));
        let exports = include_str!("../../../../kmod/exports.yml");
        assert!(exports.contains("- vdsusbVersion"));
    }

    #[test]
    fn a_module_that_speaks_this_abi_is_used() {
        assert_eq!(filled().check_module(false), Module::Matches);
        assert_eq!(filled().check_module(true), Module::Matches, "a copy left loaded is fine if it's the same build");
    }

    #[test]
    fn an_older_module_left_loaded_asks_for_a_restart() {
        let older = Bridge { module_version: Some(abi_older), ..filled() };
        assert_eq!(older.check_module(true), Module::Outdated);
        // A copy this session loaded is the app's own, so another number
        // there is a broken build, not an update.
        assert_eq!(older.check_module(false), Module::Refused);
    }

    #[test]
    fn a_module_without_the_version_syscall_never_reaches_a_call() {
        // The bridge imports vdsusbVersion normally, so against a copy that
        // lacks it the bridge doesn't load and the table stays empty.
        let empty = Bridge::empty();
        assert_eq!(empty.check_module(true), Module::Outdated);
        assert_eq!(empty.check_module(false), Module::Refused);
        // A table missing only that entry isn't ready, and nothing is called.
        let partial = Bridge { module_version: None, ..filled() };
        assert_eq!(partial.check_module(true), Module::Outdated);
        let bridge = include_str!("../../../../kmod/bridge/main.c");
        assert!(bridge.contains("int vdsusbVersion(void);"));
        let cmake = include_str!("../../../../kmod/CMakeLists.txt");
        assert!(
            cmake.contains("target_link_libraries(vdsbridge ${CMAKE_CURRENT_BINARY_DIR}/libvdsusb_stub.a)"),
            "the bridge must link the ordinary stub, not the weak one"
        );
    }

    #[test]
    fn the_app_never_imports_the_syscalls() {
        // Declaring them in the app is what crashed: they'd resolve at
        // launch, before vdsusb is loaded.
        let vita = include_str!("vita.rs");
        for f in ["vdsusbListMounts", "vdsusbBegin", "vdsusbExposed", "vdsusbEnded", "vdsusbEnd"] {
            assert!(!vita.contains(&format!("fn {f}(")), "{f} is declared in usb/vita.rs");
        }
        let build = include_str!("../../build.rs");
        assert!(!build.contains("vdsusb_stub"), "build.rs links a vdsusb stub into the app");
    }
}
