//! The memory card for the file operations, through `sceIo*`. Sizes come
//! from `SceIoStat`, never `std::fs`, which truncates sizes of 2 GiB and
//! up on this target.

use std::ffi::{CStr, CString, c_void};
use std::mem::MaybeUninit;

use vitasdk_sys::{
    SCE_O_CREAT, SCE_O_EXCL, SCE_O_RDONLY, SCE_O_WRONLY, SceIoDirent, SceIoStat, SceUID, sceIoClose, sceIoDclose, sceIoDopen,
    sceIoDread, sceIoGetstat, sceIoMkdir, sceIoOpen, sceIoRead, sceIoRemove, sceIoRename, sceIoRmdir, sceIoSyncByFd, sceIoWrite,
};
use vitdirstat_core::fileop::{DirEntry, Fs, FsError, Meta, same_name};

use super::DEVICES;
use super::io;
use crate::card::{Card, Space};
use crate::log::log;

const S_IFMT: i32 = 0xf000;
const S_IFDIR: i32 = 0x1000;
/// Big enough to keep the card busy, small enough for the heap.
const CHUNK: usize = 512 * 1024;

pub struct VitaCard;

fn c(path: &str) -> Result<CString, FsError> {
    CString::new(path).map_err(|_| FsError(22))
}

fn check(r: i32) -> Result<(), FsError> {
    if r < 0 { Err(FsError(r as u32)) } else { Ok(()) }
}

/// Opens a folder as written, then as `ux0:/name`: some top-level folders
/// list only with the slash.
fn open_dir(path: &str) -> Result<SceUID, FsError> {
    let open = |p: &str| -> SceUID {
        let Ok(cp) = CString::new(p) else { return -1 };
        // SAFETY: cp is a valid NUL-terminated path.
        unsafe { sceIoDopen(cp.as_ptr()) }
    };
    let first = open(path);
    if first >= 0 {
        return Ok(first);
    }
    if let Some((dev, rest)) = path.split_once(':').filter(|(_, r)| !r.starts_with('/')) {
        let fd = open(&format!("{dev}:/{rest}"));
        if fd >= 0 {
            return Ok(fd);
        }
    }
    Err(FsError(first as u32))
}

/// Closes an open file when it goes out of scope.
struct Fd(SceUID);

impl Drop for Fd {
    fn drop(&mut self) {
        // SAFETY: the handle was opened by sceIoOpen and is closed once.
        unsafe { sceIoClose(self.0) };
    }
}

impl Fs for VitaCard {
    fn stat(&mut self, path: &str) -> Result<Meta, FsError> {
        if path.ends_with(':') {
            return Ok(Meta { is_dir: true, size: 0 });
        }
        let cp = c(path)?;
        let mut st = MaybeUninit::<SceIoStat>::zeroed();
        // SAFETY: st is a writable SceIoStat.
        check(unsafe { sceIoGetstat(cp.as_ptr(), st.as_mut_ptr()) })?;
        // SAFETY: sceIoGetstat filled it.
        let st = unsafe { st.assume_init() };
        let is_dir = st.st_mode & S_IFMT == S_IFDIR;
        Ok(Meta { is_dir, size: if is_dir { 0 } else { st.st_size.max(0) as u64 } })
    }

    fn list(&mut self, path: &str, out: &mut Vec<DirEntry>) -> Result<(), FsError> {
        let fd = open_dir(path)?;
        let mut d = MaybeUninit::<SceIoDirent>::zeroed();
        let result = loop {
            // SAFETY: fd is an open folder and d a writable SceIoDirent.
            let r = unsafe { sceIoDread(fd, d.as_mut_ptr()) };
            if r <= 0 {
                break check(r);
            }
            // SAFETY: sceIoDread filled it, and d_name ends with a NUL.
            let e = unsafe { d.assume_init_ref() };
            let name = unsafe { CStr::from_ptr(e.d_name.as_ptr()) }.to_string_lossy().into_owned();
            if name == "." || name == ".." {
                continue;
            }
            let is_dir = e.d_stat.st_mode & S_IFMT == S_IFDIR;
            out.push(DirEntry { name, is_dir, size: if is_dir { 0 } else { e.d_stat.st_size.max(0) as u64 } });
        };
        // SAFETY: closes the folder opened above.
        unsafe { sceIoDclose(fd) };
        result
    }

    fn make_dir(&mut self, path: &str) -> Result<(), FsError> {
        let cp = c(path)?;
        // SAFETY: cp is a valid path.
        check(unsafe { sceIoMkdir(cp.as_ptr(), 0o777) })
    }

    fn remove_file(&mut self, path: &str) -> Result<(), FsError> {
        let cp = c(path)?;
        // SAFETY: cp is a valid path.
        check(unsafe { sceIoRemove(cp.as_ptr()) })
    }

    fn remove_dir(&mut self, path: &str) -> Result<(), FsError> {
        let cp = c(path)?;
        // SAFETY: cp is a valid path.
        check(unsafe { sceIoRmdir(cp.as_ptr()) })
    }

    fn rename(&mut self, from: &str, to: &str) -> Result<(), FsError> {
        // The Vita deletes a file in the way; never let it.
        if !same_name(from, to) && self.stat(to).is_ok() {
            return Err(FsError::EXISTS);
        }
        let (a, b) = (c(from)?, c(to)?);
        // SAFETY: both are valid paths.
        check(unsafe { sceIoRename(a.as_ptr(), b.as_ptr()) })
    }

    fn copy_file(&mut self, from: &str, to: &str, progress: &mut dyn FnMut(u64)) -> Result<u64, FsError> {
        let (a, b) = (c(from)?, c(to)?);
        // SAFETY: valid paths; the handles close when Fd drops.
        let src = unsafe { sceIoOpen(a.as_ptr(), SCE_O_RDONLY as i32, 0) };
        check(src)?;
        let src = Fd(src);
        let dst = unsafe { sceIoOpen(b.as_ptr(), (SCE_O_WRONLY | SCE_O_CREAT | SCE_O_EXCL) as i32, 0o666) };
        check(dst)?;
        let dst = Fd(dst);
        let mut buf = Vec::new();
        buf.try_reserve_exact(CHUNK).map_err(|_| FsError(12))?;
        buf.resize(CHUNK, 0u8);
        let mut done = 0u64;
        loop {
            // SAFETY: buf has CHUNK writable bytes.
            let n = unsafe { sceIoRead(src.0, buf.as_mut_ptr().cast::<c_void>(), CHUNK as u32) };
            check(n)?;
            if n == 0 {
                break;
            }
            let mut written = 0usize;
            while written < n as usize {
                // SAFETY: the range lies inside the bytes just read.
                let w = unsafe { sceIoWrite(dst.0, buf[written..].as_ptr().cast::<c_void>(), (n as usize - written) as u32) };
                check(w)?;
                if w == 0 {
                    return Err(FsError::NO_SPACE);
                }
                written += w as usize;
            }
            done += n as u64;
            progress(done);
        }
        // SAFETY: an open handle.
        check(unsafe { sceIoSyncByFd(dst.0, 0) })?;
        Ok(done)
    }
}

/// The devices that answered at launch. Asking an unmounted one costs
/// tens of milliseconds, too much for each time the picker opens.
static MOUNTED: std::sync::OnceLock<Vec<&'static str>> = std::sync::OnceLock::new();

impl Card for VitaCard {
    fn devices(&mut self) -> Vec<Space> {
        let mounted = MOUNTED.get_or_init(|| DEVICES.iter().copied().filter(|d| io::device_info(d).is_ok_and(|i| i.total > 0)).collect());
        mounted
            .iter()
            .filter_map(|d| {
                let info = io::device_info(d).ok().filter(|i| i.total > 0)?;
                Some(Space { device: d.trim_end_matches(':').to_string(), free: info.free, total: info.total })
            })
            .collect()
    }
}

/// The card for test runs: reads go to the card, writes only to the log.
/// The end-to-end tests turn it on with `dry` in the trace flag, so a
/// stray press in a spam run can't change anything.
pub struct DryCard;

impl Fs for DryCard {
    fn stat(&mut self, path: &str) -> Result<Meta, FsError> {
        VitaCard.stat(path)
    }

    fn list(&mut self, path: &str, out: &mut Vec<DirEntry>) -> Result<(), FsError> {
        VitaCard.list(path, out)
    }

    fn make_dir(&mut self, path: &str) -> Result<(), FsError> {
        log!("dry run: make {path}");
        Ok(())
    }

    fn remove_file(&mut self, path: &str) -> Result<(), FsError> {
        log!("dry run: remove {path}");
        Ok(())
    }

    fn remove_dir(&mut self, path: &str) -> Result<(), FsError> {
        log!("dry run: remove {path}");
        Ok(())
    }

    fn rename(&mut self, from: &str, to: &str) -> Result<(), FsError> {
        log!("dry run: rename {from} to {to}");
        Ok(())
    }

    fn copy_file(&mut self, from: &str, to: &str, _: &mut dyn FnMut(u64)) -> Result<u64, FsError> {
        log!("dry run: copy {from} to {to}");
        Ok(0)
    }
}

impl Card for DryCard {
    fn devices(&mut self) -> Vec<Space> {
        VitaCard.devices()
    }
}
