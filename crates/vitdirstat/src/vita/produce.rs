//! Producers for the file operation worker: Extract unpacks an archive
//! into the job's staging folder, Install stages a VPK or app folder and
//! promotes it. Files are read and written through `sceIo*`, whose offsets
//! are 64-bit.

use std::ffi::CString;
use std::io::{self, Write};

use vitasdk_sys::{SCE_O_CREAT, SCE_O_EXCL, SCE_O_WRONLY, SceUID, sceIoClose, sceIoOpen, sceIoWrite};
use vitdirstat_core::archive::{Files, Source, Unpacker};
use vitdirstat_core::fileop::{Job, Op, Producer};

use super::memory;
use super::viewer::VitaFile;

pub fn for_job(job: &Job) -> Option<Box<dyn Producer>> {
    match job.op {
        Op::Extract => Some(Box::new(Unpacker::new(VitaFiles))),
        Op::Install => Some(Box::new(super::install::Installer::new())),
        _ => None,
    }
}

pub struct VitaFiles;

impl Files for VitaFiles {
    fn open(&mut self, path: &str) -> io::Result<Box<dyn Source>> {
        Ok(Box::new(VitaFile::open(path)?))
    }

    fn create(&mut self, path: &str) -> io::Result<Box<dyn Write>> {
        Ok(Box::new(NewFile::create(path)?))
    }

    fn free_heap(&self) -> u64 {
        memory::heap_free()
    }
}

/// A file made new for writing; opening fails if the name exists.
pub struct NewFile {
    fd: SceUID,
}

impl NewFile {
    pub fn create(path: &str) -> io::Result<NewFile> {
        let c = CString::new(path).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
        let flags = (SCE_O_WRONLY | SCE_O_CREAT | SCE_O_EXCL) as i32;
        // SAFETY: a NUL-terminated path and plain flags.
        let fd = unsafe { sceIoOpen(c.as_ptr(), flags, 0o777) };
        if fd < 0 {
            return Err(io::Error::other(format!("can't create {path} ({:#010x})", fd as u32)));
        }
        Ok(NewFile { fd })
    }
}

impl Write for NewFile {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = buf.len().min(1 << 20);
        // SAFETY: buf holds n readable bytes.
        let r = unsafe { sceIoWrite(self.fd, buf.as_ptr().cast(), n as u32) };
        if r < 0 { Err(io::Error::other(format!("write failed ({:#010x})", r as u32))) } else { Ok(r as usize) }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for NewFile {
    fn drop(&mut self) {
        // SAFETY: closes the handle this owns.
        unsafe { sceIoClose(self.fd) };
    }
}
