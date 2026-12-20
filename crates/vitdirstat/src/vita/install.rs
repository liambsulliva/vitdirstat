//! Installing a VPK or an app folder: what the confirm screen shows, the
//! producer that stages it, and the promoter call that puts it in ux0:app.
//! The promoter moves the staged folder into place, so nothing is left in
//! staging when it succeeds. Uninstalling goes through the promoter too,
//! so LiveArea stays in step with the card.

use std::io::Read;

use vitdirstat_core::archive::{self, Unpacker};
use vitdirstat_core::fileop::{DirEntry, Failure, Fs, Item, Producer, join};
use vitdirstat_core::install::Resume;
use vitdirstat_core::sfo::Sfo;

use crate::log::log;
use crate::store;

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
    // USB mode waits for the reads, and a device it already has stops them.
    let _package = crate::usb::lock::hold(path).map_err(|b| b.to_string())?;
    let _ux0 = crate::usb::lock::hold("ux0:").map_err(|b| b.to_string())?;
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
                return Err(Failure::new(&item.src, "The install stopped partway, so install it again."));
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

/// Runs `call` with PAF and the promoter loaded and started, then unloads
/// them. The order (PAF, then the promoter module, Init, the call, Exit) is
/// the one pkgj (BSD-2) uses.
fn with_promoter(call: impl FnOnce() -> i32) -> Result<(), String> {
    use vitasdk_sys::{
        SCE_SYSMODULE_INTERNAL_PAF, SCE_SYSMODULE_INTERNAL_PROMOTER_UTIL, SceSysmoduleOpt, scePromoterUtilityExit, scePromoterUtilityInit,
        sceSysmoduleLoadModuleInternal, sceSysmoduleLoadModuleInternalWithArg, sceSysmoduleUnloadModuleInternal,
        sceSysmoduleUnloadModuleInternalWithArg,
    };
    let mut paf_args: [u32; 5] = [0x40_0000, 0xEA60, 0x4_0000, 0, 0];
    // Without these options the load fails with 0x80022005, a bad address.
    let mut started = -1;
    let opt = SceSysmoduleOpt { flags: 0, result: &mut started, unused: [0; 2] };
    // SAFETY: plain module loads and calls in the documented order; the
    // arguments live until the calls return.
    unsafe {
        let r = sceSysmoduleLoadModuleInternalWithArg(
            SCE_SYSMODULE_INTERNAL_PAF,
            std::mem::size_of_val(&paf_args) as u32,
            paf_args.as_mut_ptr().cast(),
            &opt,
        );
        if r < 0 {
            return Err(format!("The system's PAF module didn't load, with error {:#010x}.", r as u32));
        }
        let r = sceSysmoduleLoadModuleInternal(SCE_SYSMODULE_INTERNAL_PROMOTER_UTIL);
        let out = if r < 0 {
            Err(format!("The promoter didn't load, with error {:#010x}.", r as u32))
        } else {
            let r = scePromoterUtilityInit();
            let out = if r < 0 {
                Err(format!("The promoter didn't start, with error {:#010x}.", r as u32))
            } else {
                let r = call();
                scePromoterUtilityExit();
                if r < 0 { Err(promote_error(r as u32)) } else { Ok(()) }
            };
            sceSysmoduleUnloadModuleInternal(SCE_SYSMODULE_INTERNAL_PROMOTER_UTIL);
            out
        };
        let r = sceSysmoduleUnloadModuleInternalWithArg(SCE_SYSMODULE_INTERNAL_PAF, 0, std::ptr::null_mut(), &opt);
        if r < 0 {
            log!("PAF didn't unload: {:#010x}", r as u32);
        }
        out
    }
}

/// Hands a staged app folder to the system's promoter, which moves it to
/// ux0:app and adds its LiveArea bubble.
fn promote(staged: &str) -> Result<(), String> {
    let path = std::ffi::CString::new(staged).map_err(|_| "Bad path.".to_string())?;
    // SAFETY: the path lives until the call returns.
    with_promoter(|| unsafe { vitasdk_sys::scePromoterUtilityPromotePkgWithRif(path.as_ptr(), 1) })
}

/// Unpacks `vpk` into `staged` and installs it. Nothing stays in `staged`.
pub fn install_package(vpk: &str, staged: &str) -> Result<(), String> {
    use vitdirstat_core::fileop::{Job, Op, remove_all};
    let clear = || match remove_all(&mut VitaCard, staged) {
        Err(e) if !e.is_not_found() => log!("can't clear {staged}: {}", e.describe()),
        _ => {}
    };
    clear();
    let job = Job::new(1, Op::Install, Some("ux0:app".into()), &[vpk.to_string()], 0);
    let result = VitaCard.make_dir(staged).map_err(|e| e.describe()).and_then(|()| {
        Installer::new().produce(&mut VitaCard, &job.items[0], staged, &mut |_, _| {}).map_err(|e| e.reason)?;
        write_head_bin(&mut VitaCard, staged)?;
        promote(staged)
    });
    clear();
    result
}

/// Has the promoter remove an app and its LiveArea bubble.
pub fn delete_title(title_id: &str) -> Result<(), String> {
    let tid = std::ffi::CString::new(title_id).map_err(|_| "Bad title ID.".to_string())?;
    // SAFETY: the title ID lives until the call returns.
    with_promoter(|| unsafe { vitasdk_sys::scePromoterUtilityDeletePkg(tid.as_ptr()) })?;
    if VitaCard.stat(&format!("ux0:app/{title_id}")).is_ok() {
        return Err("The promoter left its app folder in place.".into());
    }
    Ok(())
}

/// The modal's one line for a promoter error.
fn promote_error(code: u32) -> String {
    match code {
        0x8010_111C => "The promoter refused it because head.bin is missing.".into(),
        0x8010_1104 => "The promoter refused it over a bad app database entry.".into(),
        0x8010_113D => "The promoter refused its LiveArea pictures.".into(),
        _ => format!("The promoter refused it with error {code:#010x}."),
    }
}

/// The title in `ux0:app/<title_id>`, from its param.sfo, for the
/// Uninstall modal's heading and save folders.
pub fn title(title_id: &str) -> Option<vitdirstat_core::owner::Title> {
    // USB mode waits for the read, and a ux0 it already has skips it.
    let _hold = crate::usb::lock::hold("ux0:").ok()?;
    let bytes = read_all(&format!("ux0:app/{title_id}/{SFO}"), MAX_SFO)?;
    let sfo = Sfo::parse(&bytes).ok()?;
    vitdirstat_core::owner::Title::from_sfo(&sfo, Default::default())
}

/// Uninstalls `title_id`: closes any other app that's running, removes
/// `paths` (the update, DLC, mods, data and saves the person ticked), then
/// has the promoter remove the app folder and its LiveArea bubble. `keep`
/// and whatever else the person didn't tick is set aside meanwhile.
/// `step` follows along for the modal. A dry run walks the steps and
/// changes nothing.
pub fn uninstall(
    title_id: &str,
    paths: &[String],
    keep: &[String],
    expert: bool,
    step: &std::sync::atomic::AtomicU8,
    dry: bool,
) -> Result<(), String> {
    use std::sync::atomic::Ordering;
    let tid = std::ffi::CString::new(title_id).map_err(|_| "Bad title ID.".to_string())?;
    // USB mode can't take a device while the uninstall works on it, and a
    // device it already has stops the uninstall before anything changes.
    let mut devices: Vec<String> = paths.iter().map(|p| vitdirstat_core::fileop::device(p).to_ascii_lowercase()).collect();
    devices.push("ux0".into());
    devices.sort();
    devices.dedup();
    let _holds = devices
        .iter()
        .map(|d| crate::usb::lock::hold(&format!("{d}:")))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|b| b.to_string())?;
    // The checklist already left out what the rules refuse; this holds
    // the line here too, with the person's Expert setting and USB mode's
    // device out of reach.
    let unavailable = crate::usb::lock::device()
        .map(|d| vec![(d.clone(), crate::usb::lock::Blocked { device: d }.to_string())])
        .unwrap_or_default();
    vitdirstat_core::uninstall::recheck(&vitdirstat_core::Rules::builtin(), expert, unavailable, paths)?;
    if dry {
        log!("uninstall: dry run for {title_id}, removing nothing ({} folders ticked)", paths.len());
        for s in 0..3 {
            step.store(s, Ordering::Release);
            std::thread::sleep(std::time::Duration::from_millis(400));
        }
        return Ok(());
    }
    // SAFETY: a plain call with no arguments.
    let r = unsafe { vitasdk_sys::sceAppMgrDestroyOtherApp() };
    log!("uninstall {title_id}: closed other apps ({r:#010x})");
    // A folder still aside from before needs its line in the list.
    if !put_back_kept() {
        return Err("Files from the last uninstall couldn't be put back, so nothing was removed.".into());
    }
    let kept = vitdirstat_core::uninstall::kept(&mut VitaCard, title_id, paths, keep);
    if !kept.is_empty() {
        log!("uninstall {title_id}: keeping {}", kept.join(", "));
        if let Err(e) = store::write(&mut store::Disk, KEPT, kept.join("\n").as_bytes()) {
            log!("uninstall {title_id}: can't write {KEPT}: {e}");
            return Err("The files to keep couldn't be protected, so nothing was removed.".into());
        }
        if let Err((path, e)) = vitdirstat_core::uninstall::set_aside(&mut VitaCard, &kept) {
            log!("uninstall {title_id}: can't set {path} aside: {}", e.describe());
            put_back_kept();
            return Err(format!("{} couldn't be protected, so nothing was removed.", file_name_of(&path)));
        }
    }
    let result = remove_title(title_id, &tid, paths, step);
    if !put_back_kept() {
        return Err("The files to keep couldn't be put back yet. Restart VitDirStat to try again.".into());
    }
    result
}

/// The folders an uninstall has set aside, one a line, while it runs.
const KEPT: &str = "ux0:data/VitDirStat/kept.txt";

/// Puts back what an uninstall set aside, at its end or at the next launch
/// after a crash. False when a folder is still aside.
pub fn put_back_kept() -> bool {
    let Some(bytes) = store::read(&mut store::Disk, KEPT, &|b| std::str::from_utf8(b).is_ok()) else { return true };
    let paths: Vec<String> = String::from_utf8_lossy(&bytes).lines().map(str::to_string).collect();
    let left = vitdirstat_core::uninstall::put_back(&mut VitaCard, &paths);
    if !left.is_empty() {
        log!("kept folders still aside: {}", left.join(", "));
        return false;
    }
    log!("kept folders are in place: {}", paths.join(", "));
    if let Err(e) = VitaCard.remove_file(KEPT) {
        log!("can't remove {KEPT}: {}", e.describe());
    }
    true
}

/// Removes the ticked folders, then the app through the promoter.
fn remove_title(title_id: &str, tid: &std::ffi::CStr, paths: &[String], step: &std::sync::atomic::AtomicU8) -> Result<(), String> {
    use std::sync::atomic::Ordering;
    step.store(1, Ordering::Release);
    for path in paths {
        match vitdirstat_core::fileop::remove_all(&mut VitaCard, path) {
            Ok(()) => log!("uninstall {title_id}: removed {path}"),
            Err(e) if e.is_not_found() => {}
            Err(e) => {
                log!("uninstall {title_id}: {path}: {}", e.describe());
                return Err(format!("{} couldn't be removed, so the app is still installed.", file_name_of(path)));
            }
        }
    }
    step.store(2, Ordering::Release);
    // SAFETY: the title ID lives until the call returns.
    with_promoter(|| unsafe { vitasdk_sys::scePromoterUtilityDeletePkg(tid.as_ptr()) })?;
    // What the promoter left, for the hardware test the spec asks for.
    let left: Vec<String> = ["app", "patch", "addcont", "appmeta", "license/app"]
        .iter()
        .map(|d| format!("ux0:{d}/{title_id}"))
        .filter(|p| VitaCard.stat(p).is_ok())
        .collect();
    log!("uninstall {title_id}: done; left {}", if left.is_empty() { "nothing".into() } else { left.join(", ") });
    if left.iter().any(|p| p.starts_with("ux0:app/")) {
        return Err("The promoter left its app folder in place.".into());
    }
    Ok(())
}

fn file_name_of(path: &str) -> &str {
    path.rsplit(['/', ':']).find(|s| !s.is_empty()).unwrap_or(path)
}
