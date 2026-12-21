//! Raw directory reads and device info through SceIofilemgr. std::fs can't
//! be used for sizes here: newlib's 32-bit `off_t` breaks files of 2 GiB
//! and more, and `DirEntry::file_type` costs a second stat per entry.

use std::ffi::{CStr, CString, c_void};
use std::mem::{MaybeUninit, size_of};

use vitasdk_sys::{SceDateTime, SceIoDirent, SceUID, sceIoDclose, sceIoDevctl, sceIoDopen, sceIoDread};
use vitdirstat_core::{DirSource, Entry};

const S_IFMT: i32 = 0xf000;
const S_IFDIR: i32 = 0x1000;
/// `sceIoDevctl` fails with this in HENkaku's safe mode (VitaShell, file.c).
pub const SAFE_MODE_ERROR: i32 = 0x8001_0030_u32 as i32;

#[derive(Default)]
pub struct VitaSource {
    #[cfg(feature = "scan-profile")]
    pub times: ReadTimes,
}

#[cfg(feature = "scan-profile")]
#[derive(Default)]
pub struct ReadTimes {
    pub open: u64,
    pub read: u64,
    pub close: u64,
    pub names: u64,
    pub dates: u64,
    pub calls: u64,
}

#[cfg(feature = "scan-profile")]
fn record(total: &mut u64, last: &mut u32) {
    let now = unsafe { vitasdk_sys::sceKernelGetProcessTimeLow() };
    *total += u64::from(now.wrapping_sub(*last));
    *last = now;
}

impl DirSource for VitaSource {
    type Error = i32;

    fn read_dir(&mut self, path: &str, out: &mut Vec<Entry>) -> Result<(), i32> {
        #[cfg(feature = "scan-profile")]
        let mut t = unsafe { vitasdk_sys::sceKernelGetProcessTimeLow() };
        let fd = open_dir(path);
        #[cfg(feature = "scan-profile")]
        record(&mut self.times.open, &mut t);
        let fd = fd?;
        let mut dirent = MaybeUninit::<SceIoDirent>::zeroed();
        let result = loop {
            // SAFETY: fd is an open directory and dirent is a writable SceIoDirent.
            let r = unsafe { sceIoDread(fd, dirent.as_mut_ptr()) };
            #[cfg(feature = "scan-profile")]
            {
                record(&mut self.times.read, &mut t);
                self.times.calls += 1;
            }
            if r <= 0 {
                break if r == 0 { Ok(()) } else { Err(r) };
            }
            // SAFETY: sceIoDread filled the struct, and d_name is NUL-terminated.
            let d = unsafe { dirent.assume_init_ref() };
            let mtime = unix_secs(&d.d_stat.st_mtime);
            #[cfg(feature = "scan-profile")]
            record(&mut self.times.dates, &mut t);
            let name = unsafe { CStr::from_ptr(d.d_name.as_ptr()) }.to_string_lossy();
            let is_dir = d.d_stat.st_mode & S_IFMT == S_IFDIR;
            out.push(Entry::new(&name, d.d_stat.st_size.max(0) as u64, is_dir).with_mtime(mtime));
            #[cfg(feature = "scan-profile")]
            record(&mut self.times.names, &mut t);
        };
        // SAFETY: closes the handle opened above, before the walker goes deeper.
        unsafe { sceIoDclose(fd) };
        #[cfg(feature = "scan-profile")]
        record(&mut self.times.close, &mut t);
        result
    }
}

/// A stat time, which the Vita keeps in UTC, as seconds since the Unix
/// epoch, or 0 when it's unset or past what a u32 holds.
fn unix_secs(t: &SceDateTime) -> u32 {
    if t.year < 1970 || !(1..=12).contains(&t.month) || t.day == 0 {
        return 0;
    }
    let f = |v: u16| v as i64;
    let secs = vitdirstat_core::format::from_civil(f(t.year), f(t.month), f(t.day), f(t.hour), f(t.minute), f(t.second));
    u32::try_from(secs).unwrap_or(0)
}

/// Opens `ux0:music` as written, then as `ux0:/music`: syncthing-vita found
/// some top-level folders list only with the slash.
fn open_dir(path: &str) -> Result<SceUID, i32> {
    let first = dopen(path);
    if first >= 0 {
        return Ok(first);
    }
    match path.split_once(':') {
        Some((dev, rest)) if !rest.starts_with('/') => {
            let fd = dopen(&format!("{dev}:/{rest}"));
            if fd >= 0 { Ok(fd) } else { Err(first) }
        }
        _ => Err(first),
    }
}

fn dopen(path: &str) -> SceUID {
    if path.len() < 512 {
        if path.as_bytes().contains(&0) {
            return -1;
        }
        let mut buf = [0u8; 512];
        buf[..path.len()].copy_from_slice(path.as_bytes());
        return unsafe { sceIoDopen(buf.as_ptr().cast()) };
    }
    let Ok(c) = CString::new(path) else { return -1 };
    // SAFETY: c is a valid NUL-terminated path.
    unsafe { sceIoDopen(c.as_ptr()) }
}

#[derive(Clone, Copy, Debug)]
pub struct DeviceInfo {
    pub total: u64,
    pub free: u64,
    pub cluster: u32,
}

#[repr(C)]
#[derive(Default)]
struct RawDevInfo {
    max_size: u64,
    free_size: u64,
    cluster_size: u32,
    unk: u32,
}

/// Free, total and cluster size from `sceIoDevctl(dev, 0x3001)`.
pub fn device_info(dev: &str) -> Result<DeviceInfo, i32> {
    let c = CString::new(dev).map_err(|_| -1)?;
    let mut info = RawDevInfo::default();
    // SAFETY: info is a writable buffer of the size passed.
    let r = unsafe {
        sceIoDevctl(
            c.as_ptr(),
            0x3001,
            std::ptr::null_mut(),
            0,
            (&mut info as *mut RawDevInfo).cast::<c_void>(),
            size_of::<RawDevInfo>() as i32,
        )
    };
    if r < 0 {
        return Err(r);
    }
    Ok(DeviceInfo { total: info.max_size, free: info.free_size, cluster: info.cluster_size })
}
