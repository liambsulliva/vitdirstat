//! A plain append-only log file, with a panic hook that writes to it. On
//! the Vita a panic's message would otherwise go to a stderr nobody reads.
//!
//! The log never loses the session before the current one: a log too big
//! to keep appending to moves to `<name>.1.<ext>` (replacing an older one)
//! instead of being emptied, so after a freeze and a relaunch the frozen
//! session is still there. The two files stay under [`ROTATE_BYTES`] each.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

static FILE: Mutex<Option<LogFile>> = Mutex::new(None);
static START: OnceLock<Instant> = OnceLock::new();
static PATH: OnceLock<String> = OnceLock::new();
/// Lines kept while USB mode has the log's device, oldest first.
static HELD: Mutex<Option<Vec<String>>> = Mutex::new(None);
/// Past this many held lines, the oldest go.
const HELD_LINES: usize = 4000;

/// A log at least this big at launch moves aside instead of growing.
const KEEP_BYTES: u64 = 512 * 1024;
/// A session that writes this much moves its log aside and starts afresh,
/// so neither file grows without bound.
const ROTATE_BYTES: u64 = 4 * 1024 * 1024;
/// Each line reaches the kernel at once; the card gets the data at least
/// this often, so a hard reboot loses about a second at most. Syncing every
/// line would cost the frame thread a card write each time.
const SYNC_EVERY: Duration = Duration::from_secs(1);

/// `log.txt` becomes `log.1.txt`.
pub fn previous_path(path: &str) -> String {
    match path.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && !ext.contains('/') => format!("{stem}.1.{ext}"),
        _ => format!("{path}.1"),
    }
}

/// The open log, with what it needs to rotate and sync.
pub(crate) struct LogFile {
    file: File,
    path: String,
    size: u64,
    rotate_at: u64,
    last_sync: Instant,
}

impl LogFile {
    /// Opens `path` for appending. A log already `keep` bytes or more
    /// moves to [`previous_path`] first.
    pub(crate) fn open(path: &str, keep: u64, rotate_at: u64) -> io::Result<LogFile> {
        // A log this small never reaches 2 GiB, so std's 32-bit sizes are
        // fine.
        let size = std::fs::metadata(path).map_or(0, |m| m.len());
        let size = if size >= keep {
            move_aside(path)?;
            0
        } else {
            size
        };
        let file = OpenOptions::new().create(true).append(true).open(path)?;
        Ok(LogFile { file, path: path.to_string(), size, rotate_at, last_sync: Instant::now() })
    }

    /// Writes one line in a single write, rotating first when the file is
    /// full, and syncs to the card when [`SYNC_EVERY`] has passed.
    pub(crate) fn line(&mut self, line: &str) {
        if self.size >= self.rotate_at {
            if let Ok(fresh) = LogFile::open(&self.path, 0, self.rotate_at) {
                *self = fresh;
            }
        }
        let mut text = String::with_capacity(line.len() + 1);
        text.push_str(line);
        text.push('\n');
        if self.file.write_all(text.as_bytes()).is_ok() {
            self.size += text.len() as u64;
        }
        if self.last_sync.elapsed() >= SYNC_EVERY {
            let _ = self.file.sync_data();
            self.last_sync = Instant::now();
        }
    }
}

/// Moves `path` to its previous name, replacing whatever had it.
fn move_aside(path: &str) -> io::Result<()> {
    let old = previous_path(path);
    // The Vita's rename won't replace a file, so the older one goes first.
    let _ = std::fs::remove_file(&old);
    std::fs::rename(path, &old)
}

fn open_session(path: &str, tracing: bool) -> io::Result<LogFile> {
    let keep = if tracing { 1024 * 1024 } else { KEEP_BYTES };
    LogFile::open(path, keep, ROTATE_BYTES)
}

pub fn init(dir: &str, path: &str, tracing: bool) {
    START.get_or_init(Instant::now);
    PATH.get_or_init(|| path.to_string());
    let _ = std::fs::create_dir_all(dir);
    if let Ok(f) = open_session(path, tracing) {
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
        f.line(&line);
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
    if let Some(f) = FILE.lock().unwrap_or_else(|e| e.into_inner()).take() {
        let _ = f.file.sync_data();
    }
}

/// Opens the log again and writes the lines kept since [`hold`].
pub fn release() {
    let Some(held) = HELD.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
    let Some(path) = PATH.get() else { return };
    let mut guard = FILE.lock().unwrap_or_else(|e| e.into_inner());
    // Appends whatever its size: this session's earlier lines are in it.
    if let Ok(mut f) = LogFile::open(path, u64::MAX, ROTATE_BYTES) {
        for line in held {
            f.line(&line);
        }
        *guard = Some(f);
    }
}

macro_rules! log {
    ($($arg:tt)*) => { $crate::log::write(&format!($($arg)*)) };
}
pub(crate) use log;

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("vdst-log-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn read(path: &str) -> String {
        std::fs::read_to_string(path).unwrap_or_default()
    }

    #[test]
    fn previous_names() {
        assert_eq!(previous_path("ux0:data/VitDirStat/log.txt"), "ux0:data/VitDirStat/log.1.txt");
        assert_eq!(previous_path("vitdirstat.log"), "vitdirstat.1.log");
        assert_eq!(previous_path("log"), "log.1");
    }

    #[test]
    fn a_small_log_keeps_growing_across_launches() {
        let d = dir("small");
        let path = d.join("log.txt").to_string_lossy().into_owned();
        LogFile::open(&path, 1024, 1 << 20).unwrap().line("first session");
        LogFile::open(&path, 1024, 1 << 20).unwrap().line("second session");
        assert_eq!(read(&path), "first session\nsecond session\n");
        assert!(std::fs::metadata(previous_path(&path)).is_err());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_big_log_moves_aside_at_launch_instead_of_being_emptied() {
        let d = dir("big");
        let path = d.join("log.txt").to_string_lossy().into_owned();
        let old = previous_path(&path);
        std::fs::write(&old, "two sessions ago\n").unwrap();
        // The session that froze, big enough to move aside.
        let frozen = format!("{}the last line before the freeze\n", "x".repeat(2000));
        std::fs::write(&path, &frozen).unwrap();
        LogFile::open(&path, 1024, 1 << 20).unwrap().line("relaunch");
        assert_eq!(read(&old), frozen, "the frozen session was lost");
        assert_eq!(read(&path), "relaunch\n");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn trace_launches_keep_the_previous_run_through_a_long_scan() {
        let d = dir("trace");
        let path = d.join("log.txt").to_string_lossy().into_owned();
        let old = previous_path(&path);
        std::fs::write(&old, "previous run").unwrap();
        let trace = "x".repeat(600 * 1024);
        std::fs::write(&path, &trace).unwrap();
        open_session(&path, true).unwrap().line("rescan");
        assert_eq!(read(&old), "previous run");
        assert_eq!(read(&path), format!("{trace}rescan\n"));
        open_session(&path, false).unwrap().line("normal launch");
        assert_eq!(read(&old), format!("{trace}rescan\n"));
        assert_eq!(read(&path), "normal launch\n");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_long_session_rotates_and_both_files_stay_bounded() {
        let d = dir("long");
        let path = d.join("log.txt").to_string_lossy().into_owned();
        let mut log = LogFile::open(&path, 1024, 1000).unwrap();
        for n in 0..500 {
            log.line(&format!("line {n:04} of a busy session"));
        }
        let (now, before) = (read(&path), read(&previous_path(&path)));
        assert!(now.len() <= 1000 + 64 && before.len() <= 1000 + 64, "{} and {} bytes", now.len(), before.len());
        assert!(now.ends_with("line 0499 of a busy session\n"));
        // The newest lines are in the current file, the ones just before in
        // the previous, with nothing lost between them.
        let first_now: u32 = now[5..9].parse().unwrap();
        let last_before: u32 = before.lines().last().unwrap()[5..9].parse().unwrap();
        assert_eq!(last_before + 1, first_now);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn every_line_is_in_the_file_as_soon_as_it_is_written() {
        let d = dir("now");
        let path = d.join("log.txt").to_string_lossy().into_owned();
        let mut log = LogFile::open(&path, 1024, 1 << 20).unwrap();
        log.line("one");
        assert_eq!(read(&path), "one\n");
        log.line("two");
        assert_eq!(read(&path), "one\ntwo\n");
        let _ = std::fs::remove_dir_all(d);
    }
}
