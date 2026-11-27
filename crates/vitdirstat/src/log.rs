//! A plain append-only log file, with a panic hook that writes to it. On
//! the Vita a panic's message would otherwise go to a stderr nobody reads.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

static FILE: Mutex<Option<File>> = Mutex::new(None);
static START: OnceLock<Instant> = OnceLock::new();

/// Older runs past this size are dropped at start-up.
const KEEP_BYTES: u64 = 512 * 1024;

pub fn init(dir: &str, path: &str) {
    START.get_or_init(Instant::now);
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
    let mut guard = FILE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(f) = guard.as_mut() {
        let _ = writeln!(f, "[{:>6}.{:03}] {line}", ms / 1000, ms % 1000);
        let _ = f.flush();
    }
}

macro_rules! log {
    ($($arg:tt)*) => { $crate::log::write(&format!($($arg)*)) };
}
pub(crate) use log;
