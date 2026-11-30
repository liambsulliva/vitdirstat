//! Archive reading and zip writing: zip, 7z, RAR and tar (plain, gzip and
//! bzip2). Every function reads from a caller's `Read + Seek` and writes
//! through a [`Sink`], so this module never touches the file system. The
//! frontend opens the archive file, points the sink at a staging folder and
//! moves the result into place.
//!
//! Solid 7z and RAR archives decode through a dictionary that can be as big
//! as the archive's compressor chose. [`Listing::memory`] reads that size
//! from the headers before anything unpacks, and [`fits`] compares it with
//! the free heap. The decoders then allocate it fallibly, so a heap that
//! fragments between the check and the allocation gives an error, not an
//! abort.

pub mod produce;
mod rar;
mod sevenz;
mod tar;
mod tree;
mod zip;

pub use produce::{Files, Source, Unpacker};
pub use tree::ArchiveTree;
pub use zip::{ZipInput, ZipItem, read_member, write_zip};

use std::io::{self, Read, Seek, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crate::format;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Zip,
    SevenZ,
    Rar,
    Tar,
    TarGz,
    TarBz2,
}

impl Format {
    pub fn label(self) -> &'static str {
        match self {
            Format::Zip => "zip",
            Format::SevenZ => "7z",
            Format::Rar => "RAR",
            Format::Tar => "tar",
            Format::TarGz => "tar.gz",
            Format::TarBz2 => "tar.bz2",
        }
    }
}

/// Recognises an archive by its first bytes, falling back to the name for
/// tar, whose magic sits at offset 257. `head` should hold at least 512
/// bytes when the file has them.
pub fn detect(name: &str, head: &[u8]) -> Option<Format> {
    if head.starts_with(b"PK\x03\x04") || head.starts_with(b"PK\x05\x06") {
        return Some(Format::Zip);
    }
    if head.starts_with(b"7z\xBC\xAF\x27\x1C") {
        return Some(Format::SevenZ);
    }
    if head.starts_with(b"Rar!\x1A\x07") || head.starts_with(b"RE~^") {
        return Some(Format::Rar);
    }
    let lower = name.to_ascii_lowercase();
    if head.starts_with(b"\x1F\x8B") {
        return (lower.ends_with(".tar.gz") || lower.ends_with(".tgz")).then_some(Format::TarGz);
    }
    if head.starts_with(b"BZh") {
        return (lower.ends_with(".tar.bz2") || lower.ends_with(".tbz2") || lower.ends_with(".tbz"))
            .then_some(Format::TarBz2);
    }
    if head.len() >= 262 && &head[257..262] == b"ustar" {
        return Some(Format::Tar);
    }
    // VPKs are zips, but they belong to Install, not Extract.
    None
}

/// Whether a name looks like an archive, for menus that decide before
/// reading the file. [`detect`] has the final say.
pub fn is_archive_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    [".zip", ".7z", ".rar", ".tar", ".tar.gz", ".tgz", ".tar.bz2", ".tbz2", ".tbz"]
        .iter()
        .any(|ext| lower.ends_with(ext))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Relative path with `/` separators, already passed through
    /// [`safe_path`].
    pub path: String,
    pub size: u64,
    /// Compressed size, when the format keeps one per entry.
    pub packed: u64,
    pub is_dir: bool,
}

/// Memory an extraction needs on top of what the app already uses.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MemoryNeed {
    /// The largest decoder dictionary or model, capped at the data it
    /// decodes, since the decoders grow their window with the output.
    pub dictionary: u64,
    /// Buffers, decoder state and the window's growth step.
    pub working: u64,
}

impl MemoryNeed {
    pub fn total(&self) -> u64 {
        self.dictionary.saturating_add(self.working)
    }
}

/// Room the app keeps for itself while an extraction runs: drawing, the
/// log, the journal and the sink's own buffers.
pub const RESERVE: u64 = 8 << 20;

/// `Ok` when an extraction needing `need` fits in `free` bytes of heap,
/// keeping [`RESERVE`] back. The error is the message the app shows.
pub fn fits(need: &MemoryNeed, free: u64) -> Result<(), String> {
    if need.total().saturating_add(RESERVE) <= free {
        return Ok(());
    }
    Err(format!(
        "Needs {} of memory, {} free.",
        format::size(need.total().saturating_add(RESERVE)),
        format::size(free)
    ))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listing {
    pub format: Format,
    pub entries: Vec<Entry>,
    pub memory: MemoryNeed,
    /// Solid archives decode as one stream, so extracting one file costs
    /// the time of everything before it.
    pub solid: bool,
    /// Some entries need a password, which VitDirStat doesn't ask for.
    pub encrypted: bool,
    /// Entries [`safe_path`] refused, or links. Extraction leaves them out.
    pub skipped: u32,
}

impl Listing {
    pub fn total_size(&self) -> u64 {
        self.entries.iter().filter(|e| !e.is_dir).map(|e| e.size).sum()
    }

    pub fn file_count(&self) -> usize {
        self.entries.iter().filter(|e| !e.is_dir).count()
    }
}

#[derive(Debug)]
pub enum Error {
    /// The bytes aren't the format the name or magic said.
    Corrupt(String),
    Unsupported(String),
    Encrypted,
    /// The heap can't hold what the archive needs.
    Memory { need: u64, free: u64 },
    /// A decoder's allocation failed partway, after the check passed.
    OutOfMemory,
    Cancelled,
    Io(io::Error),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Corrupt(why) => write!(f, "The archive is damaged ({why})."),
            Error::Unsupported(what) => write!(f, "{what} isn't supported."),
            Error::Encrypted => f.write_str("The archive needs a password."),
            Error::Memory { need, free } => {
                write!(f, "Needs {} of memory, {} free.", format::size(*need), format::size(*free))
            }
            Error::OutOfMemory => f.write_str("Ran out of memory while unpacking."),
            Error::Cancelled => f.write_str("Stopped."),
            Error::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        if e.kind() == io::ErrorKind::OutOfMemory {
            return Error::OutOfMemory;
        }
        if e.kind() == io::ErrorKind::Interrupted && e.to_string() == CANCELLED {
            return Error::Cancelled;
        }
        Error::Io(e)
    }
}

const CANCELLED: &str = "cancelled";

/// Where extracted entries go. Paths are relative and already safe.
pub trait Sink {
    fn dir(&mut self, path: &str) -> io::Result<()>;
    /// A writer for one file. `size` is the size the archive declares.
    fn file(&mut self, path: &str, size: u64) -> io::Result<Box<dyn Write>>;
}

/// Shared between the extracting thread and the UI: bytes written so far,
/// and a flag the UI sets to stop.
#[derive(Clone, Debug, Default)]
pub struct Progress {
    written: Arc<AtomicU64>,
    cancel: Arc<AtomicBool>,
}

impl Progress {
    pub fn written(&self) -> u64 {
        self.written.load(Ordering::Relaxed)
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    fn check(&self) -> Result<(), Error> {
        if self.is_cancelled() { Err(Error::Cancelled) } else { Ok(()) }
    }

    /// Wraps a writer so it counts bytes and stops on cancel.
    fn wrap<W: Write>(&self, inner: W) -> Counted<W> {
        Counted { inner, progress: self.clone() }
    }
}

struct Counted<W: Write> {
    inner: W,
    progress: Progress,
}

impl<W: Write> Write for Counted<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.progress.is_cancelled() {
            return Err(io::Error::new(io::ErrorKind::Interrupted, CANCELLED));
        }
        let n = self.inner.write(buf)?;
        self.progress.written.fetch_add(n as u64, Ordering::Relaxed);
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// Totals of a finished extraction.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Extracted {
    pub files: u32,
    pub dirs: u32,
    pub bytes: u64,
    pub skipped: u32,
}

/// Reads the archive's table of contents and its memory need.
pub fn list<R: Read + Seek + Send + 'static>(format: Format, reader: R) -> Result<Listing, Error> {
    list_with(format, reader, &Progress::default())
}

/// As [`list`], stopping with [`Error::Cancelled`] once `progress` is
/// cancelled. Only tar needs it: zip, 7z and RAR keep a table of contents,
/// while a compressed tar decodes all of its data to reach the last header.
pub fn list_with<R: Read + Seek + Send + 'static>(format: Format, reader: R, progress: &Progress) -> Result<Listing, Error> {
    match format {
        Format::Zip => zip::list(reader),
        Format::SevenZ => sevenz::list(reader),
        Format::Rar => rar::list(reader),
        Format::Tar | Format::TarGz | Format::TarBz2 => tar::list(format, reader, progress),
    }
}

/// Unpacks every entry into `sink`. `free` is the free heap in bytes,
/// measured just before; the call refuses up front when the archive's
/// [`MemoryNeed`] doesn't fit, and passes the same bound to the decoders.
pub fn extract<R: Read + Seek + Send + 'static>(
    format: Format,
    reader: R,
    sink: &mut dyn Sink,
    free: u64,
    progress: &Progress,
) -> Result<Extracted, Error> {
    match format {
        Format::Zip => zip::extract(reader, sink, free, progress),
        Format::SevenZ => sevenz::extract(reader, sink, free, progress),
        Format::Rar => rar::extract(reader, sink, free, progress),
        Format::Tar | Format::TarGz | Format::TarBz2 => tar::extract(format, reader, sink, free, progress),
    }
}

fn refuse_if_too_big(need: &MemoryNeed, free: u64) -> Result<(), Error> {
    fits(need, free).map_err(|_| Error::Memory { need: need.total().saturating_add(RESERVE), free })
}

/// Turns an entry name from an archive into a relative path that stays
/// inside the destination: `\` becomes `/`, `.` and empty parts go,
/// characters exFAT can't store become `_`, and any `..` or device prefix
/// (`ux0:`, `C:`) refuses the entry. `None` means leave it out.
pub fn safe_path(name: &str) -> Option<String> {
    let name = name.replace('\\', "/");
    let mut parts: Vec<String> = Vec::new();
    for (i, part) in name.split('/').enumerate() {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            return None;
        }
        if i == 0 && part.ends_with(':') {
            return None;
        }
        let clean: String = part
            .chars()
            .map(|c| if c.is_control() || "\"*:<>?|".contains(c) { '_' } else { c })
            .collect();
        // exFAT drops trailing dots and spaces, which would merge names.
        let trimmed = clean.trim_end_matches(['.', ' ']);
        parts.push(if trimmed.is_empty() { "_".into() } else { trimmed.into() });
    }
    if parts.is_empty() { None } else { Some(parts.join("/")) }
}

/// Adds the folders an entry's path implies, which zip and tar often leave
/// out, so a sink can create them before the files.
fn parent_dirs(path: &str, seen: &mut std::collections::HashSet<String>, out: &mut Vec<String>) {
    let mut end = 0;
    while let Some(i) = path[end..].find('/') {
        let dir = &path[..end + i];
        if seen.insert(dir.to_string()) {
            out.push(dir.to_string());
        }
        end += i + 1;
    }
}

/// Creates the parent folders of `path` in the sink once each.
fn ensure_parents(
    sink: &mut dyn Sink,
    path: &str,
    made: &mut std::collections::HashSet<String>,
    done: &mut Extracted,
) -> io::Result<()> {
    let mut dirs = Vec::new();
    parent_dirs(path, made, &mut dirs);
    for dir in dirs {
        sink.dir(&dir)?;
        done.dirs += 1;
    }
    Ok(())
}

fn make_dir(
    sink: &mut dyn Sink,
    path: &str,
    made: &mut std::collections::HashSet<String>,
    done: &mut Extracted,
) -> io::Result<()> {
    ensure_parents(sink, path, made, done)?;
    if made.insert(path.to_string()) {
        sink.dir(path)?;
        done.dirs += 1;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
