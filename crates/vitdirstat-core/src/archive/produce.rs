//! Fills a job's staging folder from an archive, for the file operation
//! engine's Extract and for installing a VPK. Folders go through the
//! engine's [`Fs`]; the archive is read and files are written through
//! [`Files`], which the frontend backs with `sceIo` and host tests with
//! `std::fs`.

use std::io::{self, Read, Seek, Write};

use super::{Error, Format, Progress, Sink, detect, extract, fits, list};
use crate::fileop::{Failure, Fs, Item, Producer, file_name, join};

/// A reader the archive code can keep across threads.
pub trait Source: Read + Seek + Send + 'static {}
impl<T: Read + Seek + Send + 'static> Source for T {}

pub trait Files {
    fn open(&mut self, path: &str) -> io::Result<Box<dyn Source>>;
    /// Creates a new file; staging is fresh, so nothing is overwritten.
    fn create(&mut self, path: &str) -> io::Result<Box<dyn Write>>;
    /// Free heap in bytes, measured now.
    fn free_heap(&self) -> u64;
}

/// Unpacks each item's archive into its staging folder.
pub struct Unpacker<F: Files> {
    pub files: F,
    /// Shared with the progress screen's Stop.
    pub progress: Progress,
}

impl<F: Files> Unpacker<F> {
    pub fn new(files: F) -> Self {
        Unpacker { files, progress: Progress::default() }
    }

    fn format_of(&mut self, path: &str) -> Result<Format, Failure> {
        let mut head = [0u8; 512];
        let mut r = self.files.open(path).map_err(|e| Failure::new(path, &e.to_string()))?;
        let mut n = 0;
        while n < head.len() {
            match r.read(&mut head[n..]) {
                Ok(0) => break,
                Ok(k) => n += k,
                Err(e) => return Err(Failure::new(path, &e.to_string())),
            }
        }
        // A VPK is a zip by another name.
        let name = file_name(path).to_ascii_lowercase();
        let name = name.strip_suffix(".vpk").map(|s| format!("{s}.zip")).unwrap_or(name);
        detect(&name, &head[..n]).ok_or_else(|| Failure::new(path, "This isn't an archive VitDirStat can open."))
    }
}

struct StageSink<'a> {
    fs: &'a mut dyn Fs,
    files: &'a mut dyn FnMut(&str) -> io::Result<Box<dyn Write>>,
    into: &'a str,
    report: &'a mut dyn FnMut(u64, &str),
    progress: &'a Progress,
}

impl Sink for StageSink<'_> {
    fn dir(&mut self, path: &str) -> io::Result<()> {
        let full = join(self.into, path);
        match self.fs.make_dir(&full) {
            Ok(()) => Ok(()),
            Err(e) if e.is_exists() => Ok(()),
            Err(e) => Err(io::Error::other(e.describe())),
        }
    }

    fn file(&mut self, path: &str, _size: u64) -> io::Result<Box<dyn Write>> {
        (self.report)(self.progress.written(), path);
        (self.files)(&join(self.into, path))
    }
}

impl<F: Files> Producer for Unpacker<F> {
    fn produce(&mut self, fs: &mut dyn Fs, item: &Item, into: &str, report: &mut dyn FnMut(u64, &str)) -> Result<(), Failure> {
        let src = item.src.as_str();
        let fail = |e: Error| Failure::new(src, &e.to_string());
        let format = self.format_of(src)?;
        let listing = list(format, self.files.open(src).map_err(|e| Failure::new(src, &e.to_string()))?).map_err(fail)?;
        if listing.encrypted {
            return Err(fail(Error::Encrypted));
        }
        let free = self.files.free_heap();
        fits(&listing.memory, free).map_err(|why| Failure::new(src, &why))?;
        let reader = self.files.open(src).map_err(|e| Failure::new(src, &e.to_string()))?;
        let files = &mut self.files;
        let mut create = |p: &str| files.create(p);
        let mut sink = StageSink { fs, files: &mut create, into, report, progress: &self.progress };
        let progress = self.progress.clone();
        extract(format, reader, &mut sink, free, &progress).map_err(fail)?;
        (sink.report)(progress.written(), "");
        Ok(())
    }
}
