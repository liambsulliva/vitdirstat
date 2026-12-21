//! VitDirStat: a disk usage analyzer for the PS Vita.
//!
//! On the Vita this opens the SDL2 frontend. On the host it scans a folder
//! with `std::fs` and writes the treemap to `treemap.ppm`, for quick
//! iteration on the layout without a Vita.

mod app;
#[cfg_attr(not(target_os = "vita"), allow(dead_code))]
mod background;
mod card;
mod font;
#[cfg_attr(not(target_os = "vita"), allow(dead_code))]
mod ftp;
#[cfg_attr(not(target_os = "vita"), allow(dead_code))]
mod input;
mod log;
#[cfg_attr(not(target_os = "vita"), allow(dead_code))]
mod rescan;
mod recovery;
#[cfg(any(test, target_os = "vita"))]
mod scan;
mod settings;
#[cfg_attr(not(target_os = "vita"), allow(dead_code))]
mod tailnet;
#[cfg_attr(not(target_os = "vita"), allow(dead_code))]
mod store;
#[cfg_attr(not(target_os = "vita"), allow(dead_code))]
pub mod usb;

#[cfg(not(target_os = "vita"))]
mod host;
#[cfg(target_os = "vita")]
mod vita;

#[cfg(target_os = "vita")]
#[allow(non_upper_case_globals)]
#[unsafe(no_mangle)]
#[used]
pub static sceUserMainThreadStackSize: u32 = 1024 * 1024;

/// newlib takes its whole heap as one block at start-up. A 300k-entry
/// card needs about 20 MB of tree, and archive dictionaries take the rest.
/// With a 192 MiB heap, 152 MiB of the 365 MiB budget (ATTRIBUTE2=12) was
/// still free once SDL was up, so 288 MiB leaves about 56 MiB for SDL's
/// textures and thread stacks.
#[cfg(target_os = "vita")]
#[allow(non_upper_case_globals)]
#[unsafe(no_mangle)]
#[used]
pub static _newlib_heap_size_user: u32 = 288 * 1024 * 1024;

fn main() {
    #[cfg(target_os = "vita")]
    vita::run();
    #[cfg(not(target_os = "vita"))]
    host::run();
}
