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
pub const VERSION: u32 = 1;

/// Same fields, same order and, on the Vita's 32-bit ARM, the same 0x1C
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
}

/// The fields in order, checked against the C struct by a host test.
#[cfg(test)]
const FIELDS: [&str; 7] = ["size", "version", "list_mounts", "begin", "exposed", "ended", "end"];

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

    fn filled() -> Bridge {
        Bridge {
            version: VERSION,
            list_mounts: Some(list),
            begin: Some(one),
            exposed: Some(one),
            ended: Some(none),
            end: Some(none),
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
        assert!(c.contains("_Static_assert(sizeof(VdsBridge) == 0x1C"));
        assert_eq!(std::mem::size_of::<Bridge>(), 8 + 5 * std::mem::size_of::<usize>());
        assert!(c.contains(&format!("#define BRIDGE_VERSION {VERSION}")));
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
