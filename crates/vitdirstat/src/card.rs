//! The memory card as the file operations see it: the engine's [`Fs`]
//! plus each device's free space. The Vita's lives in `vita::card`; the
//! host's maps `ux0:` to a folder, for the tests.

use vitdirstat_core::fileop::Fs;
#[cfg(test)]
use vitdirstat_core::fileop::{DirEntry, FsError, Meta};

/// A storage device the destination picker can offer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Space {
    /// Without the colon, such as `ux0`.
    pub device: String,
    pub free: u64,
    pub total: u64,
}

pub trait Card: Fs + Send {
    /// Every user device that is mounted, in tab order, with its space.
    fn devices(&mut self) -> Vec<Space>;
}

/// Vita paths on the host: `ux0:data/x` is `<root>/ux0/data/x`.
#[cfg(test)]
pub struct HostCard {
    pub root: std::path::PathBuf,
    pub devices: Vec<String>,
}

#[cfg(test)]
impl HostCard {
    pub fn new(root: impl Into<std::path::PathBuf>, devices: &[&str]) -> HostCard {
        let root = root.into();
        for d in devices {
            let _ = std::fs::create_dir_all(root.join(d));
        }
        HostCard { root, devices: devices.iter().map(|d| d.to_string()).collect() }
    }

    pub fn real(&self, path: &str) -> std::path::PathBuf {
        let (dev, rest) = path.split_once(':').unwrap_or((path, ""));
        let mut p = self.root.join(dev);
        for part in rest.split('/').filter(|s| !s.is_empty()) {
            p.push(part);
        }
        p
    }
}

#[cfg(test)]
fn err(e: std::io::Error) -> FsError {
    match e.raw_os_error() {
        Some(n) => FsError(n as u32),
        None if e.kind() == std::io::ErrorKind::NotFound => FsError::NOT_FOUND,
        None if e.kind() == std::io::ErrorKind::AlreadyExists => FsError::EXISTS,
        None => FsError::IO,
    }
}

#[cfg(test)]
impl Fs for HostCard {
    fn stat(&mut self, path: &str) -> Result<Meta, FsError> {
        let m = std::fs::metadata(self.real(path)).map_err(err)?;
        Ok(Meta { is_dir: m.is_dir(), size: if m.is_dir() { 0 } else { m.len() } })
    }

    fn list(&mut self, path: &str, out: &mut Vec<DirEntry>) -> Result<(), FsError> {
        for e in std::fs::read_dir(self.real(path)).map_err(err)? {
            let e = e.map_err(err)?;
            let m = e.metadata().map_err(err)?;
            out.push(DirEntry {
                name: e.file_name().to_string_lossy().into_owned(),
                is_dir: m.is_dir(),
                size: if m.is_dir() { 0 } else { m.len() },
            });
        }
        Ok(())
    }

    fn make_dir(&mut self, path: &str) -> Result<(), FsError> {
        std::fs::create_dir(self.real(path)).map_err(err)
    }

    fn remove_file(&mut self, path: &str) -> Result<(), FsError> {
        std::fs::remove_file(self.real(path)).map_err(err)
    }

    fn remove_dir(&mut self, path: &str) -> Result<(), FsError> {
        std::fs::remove_dir(self.real(path)).map_err(err)
    }

    fn rename(&mut self, from: &str, to: &str) -> Result<(), FsError> {
        // POSIX rename replaces a file in the way; the engine relies on
        // never asking for that, and this keeps the host as strict.
        if self.real(to).exists() && !from.eq_ignore_ascii_case(to) {
            return Err(FsError::EXISTS);
        }
        std::fs::rename(self.real(from), self.real(to)).map_err(err)
    }

    fn copy_file(&mut self, from: &str, to: &str, progress: &mut dyn FnMut(u64)) -> Result<u64, FsError> {
        use std::io::{Read, Write};
        let mut src = std::fs::File::open(self.real(from)).map_err(err)?;
        let mut dst = std::fs::OpenOptions::new().write(true).create_new(true).open(self.real(to)).map_err(err)?;
        let mut buf = vec![0u8; 256 * 1024];
        let mut done = 0u64;
        loop {
            let n = src.read(&mut buf).map_err(err)?;
            if n == 0 {
                break;
            }
            dst.write_all(&buf[..n]).map_err(err)?;
            done += n as u64;
            progress(done);
        }
        dst.sync_all().map_err(err)?;
        Ok(done)
    }
}

#[cfg(test)]
impl Card for HostCard {
    fn devices(&mut self) -> Vec<Space> {
        self.devices
            .iter()
            .map(|d| Space { device: d.trim_end_matches(':').to_string(), free: 8 << 30, total: 16 << 30 })
            .collect()
    }
}
