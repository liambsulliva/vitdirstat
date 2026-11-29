//! Zip through the `zip` crate, with deflate only. Reading takes stored and
//! deflated entries, which is what VPKs and nearly every other zip use.
//! Writing deflates, except files that are already compressed.

use std::collections::HashSet;
use std::io::{self, Read, Seek, Write};

use ::zip::result::ZipError;
use ::zip::write::SimpleFileOptions;
use ::zip::{CompressionMethod, ZipArchive, ZipWriter};

use super::{Entry, Error, Extracted, Format, Listing, MemoryNeed, Progress, Sink};

/// Deflate's 32 KiB window, its tables and the copy buffer.
const MEMORY: MemoryNeed = MemoryNeed { dictionary: 32 << 10, working: 256 << 10 };

impl From<ZipError> for Error {
    fn from(e: ZipError) -> Self {
        match e {
            ZipError::Io(e) => e.into(),
            ZipError::InvalidPassword => Error::Encrypted,
            ZipError::UnsupportedArchive(what) if what.contains("ncrypt") || what.contains("assword") => {
                Error::Encrypted
            }
            ZipError::UnsupportedArchive(what) => Error::Unsupported(what.into()),
            ZipError::CompressionMethodNotSupported(_) => Error::Unsupported("This zip's compression".into()),
            other => Error::Corrupt(other.to_string()),
        }
    }
}

pub(super) fn list<R: Read + Seek>(reader: R) -> Result<Listing, Error> {
    let mut zip = ZipArchive::new(reader)?;
    let mut entries = Vec::with_capacity(zip.len().min(1 << 16));
    let mut skipped = 0;
    let mut encrypted = false;
    for i in 0..zip.len() {
        let file = zip.by_index_raw(i)?;
        encrypted |= file.encrypted();
        let name = file.name()?.into_owned();
        match super::safe_path(&name) {
            Some(path) if !file.is_symlink() => entries.push(Entry {
                path,
                size: if file.is_dir() { 0 } else { file.size() },
                packed: file.compressed_size(),
                is_dir: file.is_dir(),
            }),
            _ => skipped += 1,
        }
    }
    Ok(Listing { format: Format::Zip, entries, memory: MEMORY, solid: false, encrypted, skipped })
}

pub(super) fn extract<R: Read + Seek>(
    reader: R,
    sink: &mut dyn Sink,
    free: u64,
    progress: &Progress,
) -> Result<Extracted, Error> {
    super::refuse_if_too_big(&MEMORY, free)?;
    let mut zip = ZipArchive::new(reader)?;
    let mut done = Extracted::default();
    let mut made = HashSet::new();
    for i in 0..zip.len() {
        progress.check()?;
        let mut file = zip.by_index(i)?;
        let name = file.name()?.into_owned();
        let Some(path) = super::safe_path(&name).filter(|_| !file.is_symlink()) else {
            done.skipped += 1;
            continue;
        };
        if file.is_dir() {
            super::make_dir(sink, &path, &mut made, &mut done)?;
            continue;
        }
        super::ensure_parents(sink, &path, &mut made, &mut done)?;
        let size = file.size();
        let mut out = progress.wrap(sink.file(&path, size)?);
        let copied = io::copy(&mut file, &mut out)?;
        out.flush()?;
        done.files += 1;
        done.bytes += copied;
    }
    Ok(done)
}

/// One file or folder for [`write_zip`]. `path` is relative, with `/`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ZipItem {
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
}

/// Opens the items [`write_zip`] adds, so the core never touches files.
pub trait ZipInput {
    fn open(&mut self, item: &ZipItem) -> io::Result<Box<dyn Read>>;
}

/// Extensions whose data is already compressed. Deflating them again costs
/// CPU time on the Vita for nothing, so they go in stored.
const STORED: &[&str] = &[
    "zip", "7z", "rar", "gz", "tgz", "bz2", "xz", "vpk", "png", "jpg", "jpeg", "gif", "webp", "mp3", "ogg", "at9",
    "mp4", "m4a", "pbp", "cso", "chd", "psarc",
];

fn method_for(path: &str) -> CompressionMethod {
    let ext = path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    if STORED.contains(&ext.as_str()) { CompressionMethod::Stored } else { CompressionMethod::Deflated }
}

/// Writes `items` into a new zip on `out`, in order, and returns `out`.
/// Files of 4 GiB and over get zip64 records.
pub fn write_zip<W: Write + Seek>(
    out: W,
    items: &[ZipItem],
    input: &mut dyn ZipInput,
    progress: &Progress,
) -> Result<W, Error> {
    let mut zip = ZipWriter::new(out);
    for item in items {
        progress.check()?;
        let Some(path) = super::safe_path(&item.path) else {
            return Err(Error::Unsupported(format!("The name {}", item.path)));
        };
        if item.is_dir {
            zip.add_directory(format!("{path}/"), SimpleFileOptions::default())?;
            continue;
        }
        let method = method_for(&path);
        let level = (method == CompressionMethod::Deflated).then_some(6);
        let options = SimpleFileOptions::default()
            .compression_method(method)
            .compression_level(level)
            .large_file(item.size >= u32::MAX as u64);
        zip.start_file(path, options)?;
        let mut reader = input.open(item)?;
        io::copy(&mut reader, &mut progress.wrap(&mut zip))?;
    }
    Ok(zip.finish()?)
}

/// One member's bytes, for small files such as a VPK's `param.sfo`.
/// `None` when the zip has no member by that name or it's over `max`.
pub fn read_member<R: Read + Seek>(reader: R, name: &str, max: u64) -> Result<Option<Vec<u8>>, Error> {
    let mut zip = ZipArchive::new(reader)?;
    let Ok(mut file) = zip.by_name(name) else { return Ok(None) };
    if file.size() > max {
        return Ok(None);
    }
    let mut out = Vec::with_capacity(file.size() as usize);
    file.read_to_end(&mut out)?;
    Ok(Some(out))
}
