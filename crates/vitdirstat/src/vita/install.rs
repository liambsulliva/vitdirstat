//! Installing a VPK or an app folder: what the confirm screen shows, the
//! producer that stages it, and the promoter call that puts it in ux0:app.
//! The promoter moves the staged folder into place, so nothing is left in
//! staging when it succeeds.

use std::io::Read;

use vitdirstat_core::archive::{self, Unpacker};
use vitdirstat_core::fileop::{DirEntry, Failure, Fs, Item, Producer, join};
use vitdirstat_core::install::Resume;
use vitdirstat_core::sfo::Sfo;

use crate::log::log;

use super::card::VitaCard;
use super::produce::VitaFiles;
use super::viewer::VitaFile;
use crate::app::viewer::InstallInfo;

const SFO: &str = "sce_sys/param.sfo";
const HEAD_BIN: &str = "sce_sys/package/head.bin";
const MAX_SFO: u64 = 64 << 10;

fn is_vpk(path: &str) -> bool {
    path.to_ascii_lowercase().ends_with(".vpk")
}

fn read_all(path: &str, max: u64) -> Option<Vec<u8>> {
    let f = VitaFile::open(path).ok()?;
    if f.len() > max {
        return None;
    }
    let mut out = Vec::new();
    f.take(max).read_to_end(&mut out).ok()?;
    Some(out)
}

/// Bytes and files below a folder, through `sceIoDread`.
fn folder_size(card: &mut VitaCard, path: &str, progress: &archive::Progress) -> u64 {
    let mut total = 0u64;
    let mut stack = vec![path.to_string()];
    let mut entries: Vec<DirEntry> = Vec::new();
    while let Some(dir) = stack.pop() {
        if progress.is_cancelled() {
            break;
        }
        entries.clear();
        if card.list(&dir, &mut entries).is_err() {
            continue;
        }
        for e in &entries {
            if e.is_dir {
                stack.push(join(&dir, &e.name));
            } else {
                total = total.saturating_add(e.size);
            }
        }
    }
    total
}

/// Title, title ID, version and sizes for the install confirm. `Err` is
/// the line the confirm shows instead.
pub fn info(path: &str, package_bytes: u64, progress: &archive::Progress) -> Result<InstallInfo, String> {
    let (sfo, installed_bytes) = if is_vpk(path) {
        let f = VitaFile::open(path).map_err(|e| e.to_string())?;
        let sfo = archive::read_member(f, SFO, MAX_SFO).map_err(|e| e.to_string())?;
        let listing = archive::list(archive::Format::Zip, VitaFile::open(path).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        (sfo, listing.total_size())
    } else {
        (read_all(&join(path, SFO), MAX_SFO), folder_size(&mut VitaCard, path, progress))
    };
    let sfo = sfo.ok_or("It has no sce_sys/param.sfo.")?;
    let sfo = Sfo::parse(&sfo).map_err(|_| "Its param.sfo can't be read.".to_string())?;
    let title_id = sfo.title_id().unwrap_or_default().to_string();
    if title_id.len() != 9 || !title_id.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(format!("Its title ID \"{title_id}\" isn't valid."));
    }
    let installed = read_all(&format!("ux0:app/{title_id}/{SFO}"), MAX_SFO).and_then(|b| Sfo::parse(&b).ok());
    Ok(InstallInfo {
        title: sfo.title().unwrap_or(&title_id).to_string(),
        version: sfo.str("APP_VER").unwrap_or("").to_string(),
        destination: format!("ux0:app/{title_id}"),
        replaces: installed.map(|s| s.str("APP_VER").unwrap_or("").to_string()),
        title_id,
        package_bytes,
        installed_bytes,
    })
}

pub struct Installer {
    unpacker: Unpacker<VitaFiles>,
}

impl Installer {
    pub fn new() -> Installer {
        Installer { unpacker: Unpacker::new(VitaFiles) }
    }
}

/// Copies a folder tree file by file, for an app folder on another device.
fn copy_tree(fs: &mut dyn Fs, from: &str, to: &str, report: &mut dyn FnMut(u64, &str)) -> Result<(), Failure> {
    let mut done = 0u64;
    let mut stack = vec![(from.to_string(), to.to_string())];
    let mut entries = Vec::new();
    while let Some((src, dst)) = stack.pop() {
        entries.clear();
        fs.list(&src, &mut entries).map_err(|e| Failure::fs(&src, e))?;
        for e in entries.clone() {
            let (s, d) = (join(&src, &e.name), join(&dst, &e.name));
            if e.is_dir {
                fs.make_dir(&d).map_err(|err| Failure::fs(&d, err))?;
                stack.push((s, d));
            } else {
                report(done, &s);
                done += fs.copy_file(&s, &d, &mut |_| {}).map_err(|err| Failure::fs(&d, err))?;
            }
        }
    }
    report(done, "");
    Ok(())
}

impl Producer for Installer {
    fn produce(&mut self, fs: &mut dyn Fs, item: &Item, into: &str, report: &mut dyn FnMut(u64, &str)) -> Result<(), Failure> {
        if is_vpk(&item.src) {
            self.unpacker.produce(fs, item, into, report)?;
        } else {
            copy_tree(fs, &item.src, into, report)?;
        }
        if fs.stat(&join(into, SFO)).is_err() {
            return Err(Failure::new(&item.src, "It has no sce_sys/param.sfo."));
        }
        Ok(())
    }

    fn install(&mut self, fs: &mut dyn Fs, item: &Item, staged: &str) -> Result<(), Failure> {
        // A job resumed after a cut may find the promoter already moved
        // staging into ux0:app.
        let source_sfo = if is_vpk(&item.src) {
            VitaFile::open(&item.src).ok().and_then(|f| archive::read_member(f, SFO, MAX_SFO).ok().flatten())
        } else {
            read_all(&join(&item.src, SFO), MAX_SFO)
        };
        match vitdirstat_core::install::resume(fs, staged, source_sfo.as_deref()) {
            Resume::Promote => {}
            Resume::AlreadyInstalled(tid) => {
                log!("install: {tid} was already promoted before the cut");
                return Ok(());
            }
            Resume::Lost => {
                return Err(Failure::new(&item.src, "The install stopped partway, and the app isn't in ux0:app. Install it again."));
            }
        }
        if fs.stat(&join(staged, HEAD_BIN)).is_err() {
            write_head_bin(fs, staged).map_err(|why| Failure::new(&item.src, &why))?;
        }
        promote(staged).map_err(|why| Failure::new(&item.src, &why))
    }
}

/// Builds the head.bin the promoter needs, as VitaCompanion does for
/// every `vita install`.
fn write_head_bin(fs: &mut dyn Fs, staged: &str) -> Result<(), String> {
    use std::io::Write;
    let sfo = read_all(&join(staged, SFO), MAX_SFO).ok_or("It has no sce_sys/param.sfo.")?;
    let head = vitdirstat_core::headbin::build(&sfo).map_err(|e| e.to_string())?;
    let package = join(staged, "sce_sys/package");
    if let Err(e) = fs.make_dir(&package) {
        if !e.is_exists() {
            return Err(e.describe());
        }
    }
    let mut f = super::produce::NewFile::create(&join(staged, HEAD_BIN)).map_err(|e| e.to_string())?;
    f.write_all(&head).map_err(|e| e.to_string())
}

/// Hands a staged app folder to the system's promoter, which moves it to
/// ux0:app and adds its LiveArea bubble. The order (PAF, then the promoter
/// module, Init, PromotePkgWithRif, Exit) is the one pkgj (BSD-2) uses.
fn promote(staged: &str) -> Result<(), String> {
    use vitasdk_sys::{
        SCE_SYSMODULE_INTERNAL_PAF, SCE_SYSMODULE_INTERNAL_PROMOTER_UTIL, scePromoterUtilityExit, scePromoterUtilityInit,
        scePromoterUtilityPromotePkgWithRif, sceSysmoduleLoadModuleInternal, sceSysmoduleLoadModuleInternalWithArg,
        sceSysmoduleUnloadModuleInternal, sceSysmoduleUnloadModuleInternalWithArg,
    };
    let path = std::ffi::CString::new(staged).map_err(|_| "Bad path.".to_string())?;
    let mut paf_args: [u32; 5] = [0x40_0000, 0xEA60, 0x4_0000, 0, 0];
    // SAFETY: plain module loads and calls in the documented order; the
    // arguments live until the calls return.
    unsafe {
        let r = sceSysmoduleLoadModuleInternalWithArg(
            SCE_SYSMODULE_INTERNAL_PAF,
            std::mem::size_of_val(&paf_args) as u32,
            paf_args.as_mut_ptr().cast(),
            std::ptr::null(),
        );
        if r < 0 {
            return Err(format!("The system's PAF module didn't load ({:#010x}).", r as u32));
        }
        let r = sceSysmoduleLoadModuleInternal(SCE_SYSMODULE_INTERNAL_PROMOTER_UTIL);
        let out = if r < 0 {
            Err(format!("The promoter didn't load ({:#010x}).", r as u32))
        } else {
            let r = scePromoterUtilityInit();
            let out = if r < 0 {
                Err(format!("The promoter didn't start ({:#010x}).", r as u32))
            } else {
                let r = scePromoterUtilityPromotePkgWithRif(path.as_ptr(), 1);
                scePromoterUtilityExit();
                if r < 0 { Err(promote_error(r as u32)) } else { Ok(()) }
            };
            sceSysmoduleUnloadModuleInternal(SCE_SYSMODULE_INTERNAL_PROMOTER_UTIL);
            out
        };
        sceSysmoduleUnloadModuleInternalWithArg(SCE_SYSMODULE_INTERNAL_PAF, 0, std::ptr::null_mut(), std::ptr::null());
        out
    }
}

fn promote_error(code: u32) -> String {
    let why = match code {
        0x8010_111C => "head.bin is missing",
        0x8010_1104 => "the app database has a bad entry for it",
        0x8010_113D => "its LiveArea pictures aren't in the format the system wants",
        _ => "the system refused it",
    };
    format!("Not installed: {why} ({code:#010x}).")
}
