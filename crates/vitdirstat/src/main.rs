//! VitDirStat: a disk usage analyzer for the PS Vita.
//!
//! On the Vita this opens the SDL2 frontend. On the host it scans a folder
//! with `std::fs` and writes the treemap to `treemap.ppm`, for quick
//! iteration on the layout without a Vita.

mod app;
mod font;
#[cfg_attr(not(target_os = "vita"), allow(dead_code))]
mod ftp;
mod log;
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
/// card needs about 20 MB of tree; the rest of the 365 MiB budget
/// (ATTRIBUTE2=12) stays free for SDL's GPU memory.
#[cfg(target_os = "vita")]
#[allow(non_upper_case_globals)]
#[unsafe(no_mangle)]
#[used]
pub static _newlib_heap_size_user: u32 = 192 * 1024 * 1024;

fn main() {
    #[cfg(target_os = "vita")]
    vita::run();
    #[cfg(not(target_os = "vita"))]
    host::run();
}
