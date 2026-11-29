//! A plain append-only log file, with a panic hook that writes to it. On
//! the Vita a panic's message would otherwise go to a stderr nobody reads.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

static FILE: Mutex<Option<File>> = Mutex::new(None);
static START: OnceLock<Instant> = OnceLock::new();
static PATH: OnceLock<String> = OnceLock::new();
/// Lines kept while USB mode has the log's device, oldest first.
static HELD: Mutex<Option<Vec<String>>> = Mutex::new(None);
/// Past this many held lines, the oldest go.
const HELD_LINES: usize = 4000;

/// Older runs past this size are dropped at start-up.
const KEEP_BYTES: u64 = 512 * 1024;

pub fn init(dir: &str, path: &str) {
    START.get_or_init(Instant::now);
    PATH.get_or_init(|| path.to_string());
    let _ = std::fs::create_dir_all(dir);
    // A log this small never reaches 2 GiB, so std's 32-bit sizes are fine.
    let too_big = std::fs::metadata(path).is_ok_and(|m| m.len() > KEEP_BYTES);
    let file = OpenOptions::new().create(true).append(!too_big).write(true).truncate(too_big).open(path);
    if let Ok(f) = file {
        *FILE.lock().unwrap_or_else(|e| e.into_inner()) = Some(f);
    }
    std::panic::set_hook(Box::new(|info| {
        let thread = std::thread::current();
        write(&format!("panic in {}: {info}", thread.name().unwrap_or("?")));
    }));
}

pub fn write(line: &str) {
    let ms = START.get().map_or(0, |s| s.elapsed().as_millis());
    let line = format!("[{:>6}.{:03}] {line}", ms / 1000, ms % 1000);
    if let Some(held) = HELD.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        if held.len() >= HELD_LINES {
            held.remove(0);
        }
        held.push(line);
        return;
    }
    let mut guard = FILE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(f) = guard.as_mut() {
        let _ = writeln!(f, "{line}");
        let _ = f.flush();
    }
}

/// Closes the log file and keeps new lines in memory, if the log is on
/// `device`, which USB mode is about to hand to a computer.
pub fn hold(device: &str) {
    let on_device = PATH.get().is_some_and(|p| crate::usb::lock::device_of(p).as_deref() == Some(device));
    if !on_device {
        return;
    }
    *HELD.lock().unwrap_or_else(|e| e.into_inner()) = Some(Vec::new());
    *FILE.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// Opens the log again and writes the lines kept since [`hold`].
pub fn release() {
    let Some(held) = HELD.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
    let Some(path) = PATH.get() else { return };
    let mut guard = FILE.lock().unwrap_or_else(|e| e.into_inner());
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
        for line in held {
            let _ = writeln!(f, "{line}");
        }
        let _ = f.flush();
        *guard = Some(f);
    }
}

macro_rules! log {
    ($($arg:tt)*) => { $crate::log::write(&format!($($arg)*)) };
}
pub(crate) use log;
