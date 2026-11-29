//! The Vita frontend: a scanner thread feeding one tree per device, and an
//! SDL2 loop that draws the treemap and handles buttons and touch.

mod font;
mod io;

use std::io::{Seek, SeekFrom, Write};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use sdl2::controller::Button as Pad;
use sdl2::event::Event;
use sdl2::pixels::{Color, PixelFormatEnum};
use sdl2::rect::Rect as SdlRect;
use vitasdk_sys::{SceRtcTick, sceRtcConvertUtcToLocalTime, sceRtcGetCurrentTick};
use vitdirstat_core::layout::{SCREEN_H, SCREEN_W};
use vitdirstat_core::snapshot::{self, Meta};
use vitdirstat_core::report::{self, DeviceScan};
use vitdirstat_core::{DirSource, Metric, NodeId, Rules, Tree, Walker, format};

use crate::app::{Action, App, Button, Status, Usage};
use crate::log::log;
use io::{SAFE_MODE_ERROR, VitaSource};

const DATA_DIR: &str = "ux0:data/VitDirStat";
const LOG_PATH: &str = "ux0:data/VitDirStat/log.txt";
/// The single-device cache from before devices had tabs.
const OLD_CACHE: &str = "ux0:data/VitDirStat/cache.bin";
/// User storage in tab order (spec, "Devices"). ur0 is shown and locked;
/// the rest of the system's devices stay hidden.
const DEVICES: [&str; 6] = ["ux0:", "uma0:", "imc0:", "xmc0:", "grw0:", "ur0:"];
const REPORTS_DIR: &str = "ux0:data/VitDirStat/reports";
/// While this file exists, the log gets a line of interface state after
/// every input, for the end-to-end tests in `test/e2e.py`.
const TRACE_FLAG: &str = "ux0:data/VitDirStat/trace";
/// SDL's joystick indices for the handheld's L and R triggers
/// (SCE_CTRL_LTRIGGER and SCE_CTRL_RTRIGGER).
const VITA_L: u8 = 12;
const VITA_R: u8 = 13;
/// How long a toast stays up.
const TOAST_FOR: Duration = Duration::from_secs(4);
/// The spec asks for two to four treemap updates a second during a scan.
const LIVE_EVERY: Duration = Duration::from_millis(300);
const SCAN_STACK: usize = 256 * 1024;
/// Used when devctl fails; the usual exFAT cluster on Sony cards.
const FALLBACK_CLUSTER: u64 = 32 * 1024;

struct Scan {
    tree: Tree,
    walker: Walker,
    done: bool,
    /// When the scan finished, in seconds since the Unix epoch.
    scanned_at: u64,
    /// The device's space when the scan started.
    usage: Usage,
}

/// One mounted device and its scan.
struct Device {
    name: &'static str,
    scan: Mutex<Scan>,
}

impl Device {
    fn label(&self) -> String {
        self.name.trim_end_matches(':').to_string()
    }

    fn cache_path(&self) -> String {
        format!("{DATA_DIR}/cache-{}.bin", self.label())
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn run() {
    crate::log::init(DATA_DIR, LOG_PATH);
    log!("VitDirStat {} starting", env!("CARGO_PKG_VERSION"));
    let _ = std::fs::remove_file(OLD_CACHE);

    let mut devices = Vec::new();
    let mut queue = Vec::new();
    for name in DEVICES {
        let Some((usage, cluster)) = device_state(name) else { continue };
        let scan = match load_cache(name, usage, cluster) {
            Some((tree, meta)) => {
                Scan { walker: Walker::new(&tree), tree, done: true, scanned_at: meta.scanned_at, usage }
            }
            None => fresh_scan(name, usage, cluster),
        };
        let device = Arc::new(Device { name, scan: Mutex::new(scan) });
        if !lock(&device.scan).done {
            queue.push(Arc::clone(&device));
        }
        devices.push(device);
    }
    if devices.is_empty() {
        log!("no storage device answered; nothing to show");
        return;
    }
    start_scan(queue);
    if let Err(e) = frontend(&devices) {
        log!("frontend stopped: {e}");
    }
}

/// The device's space and cluster size, or `None` when it isn't mounted.
fn device_state(name: &str) -> Option<(Usage, u64)> {
    match io::device_info(name) {
        Ok(info) if info.total > 0 => {
            log!("{name} total {} free {} cluster {}", info.total, info.free, info.cluster);
            Some((Usage { total: info.total, free: info.free }, u64::from(info.cluster)))
        }
        Ok(_) => None,
        // ux0 always exists, so a failure there is the safe-mode case, not
        // a missing card.
        Err(e) if name == DEVICES[0] => {
            let hint = if e == SAFE_MODE_ERROR { " (safe mode: enable unsafe homebrew in HENkaku settings)" } else { "" };
            log!("sceIoDevctl({name}) failed: {:#010x}{hint}", e as u32);
            Some((Usage::default(), FALLBACK_CLUSTER))
        }
        Err(_) => None,
    }
}

fn fresh_scan(name: &str, usage: Usage, cluster: u64) -> Scan {
    let tree = Tree::new(name, cluster);
    Scan { walker: Walker::new(&tree), tree, done: false, scanned_at: 0, usage }
}

/// Scans `queue` one device after another on one thread, so two devices
/// on the same card don't compete for it.
fn start_scan(queue: Vec<Arc<Device>>) {
    if queue.is_empty() {
        return;
    }
    let spawned = thread::Builder::new().name("scan".into()).stack_size(SCAN_STACK).spawn(move || {
        for device in &queue {
            scan(device);
        }
    });
    if let Err(e) = spawned {
        log!("can't start the scanner: {e}");
    }
}

/// The device's last finished scan, unless it's missing, damaged, from
/// another version or for another cluster size. A cache whose free space
/// no longer matches still loads, because the spec leaves rescans to the
/// user.
fn load_cache(name: &str, usage: Usage, cluster: u64) -> Option<(Tree, Meta)> {
    let started = Instant::now();
    let path = format!("{DATA_DIR}/cache-{}.bin", name.trim_end_matches(':'));
    let bytes = std::fs::read(&path).ok()?;
    let (tree, meta) = match snapshot::decode(&bytes) {
        Ok(t) => t,
        Err(e) => {
            log!("ignoring {path}: {e:?}");
            return None;
        }
    };
    if tree.cluster() != cluster || tree.name(tree.root()) != name {
        log!("ignoring {path}: it's for another cluster size or device");
        return None;
    }
    log!("loaded {path} in {} ms: {} nodes, scanned at {}", started.elapsed().as_millis(), tree.len(), meta.scanned_at);
    if meta.is_stale(usage.total, usage.free) {
        log!("{name} changed since the cached scan: free was {}, now {}", meta.free, usage.free);
    }
    Some((tree, meta))
}

/// Writes the cache to a temporary file and renames it over the old one,
/// so a crash mid-write leaves the previous cache intact. Then records the
/// device's free space after the write, so the write doesn't count as a
/// change.
fn save_cache(device: &Device, bytes: &[u8]) {
    let started = Instant::now();
    let path = device.cache_path();
    let tmp = format!("{path}.tmp");
    let result = std::fs::write(&tmp, bytes).and_then(|()| {
        // Rename onto an existing file fails on the Vita.
        let _ = std::fs::remove_file(&path);
        std::fs::rename(&tmp, &path)
    });
    if let Err(e) = result {
        log!("can't save {path}: {e}");
        return;
    }
    if let Ok(info) = io::device_info(device.name) {
        let patched = std::fs::OpenOptions::new().write(true).open(&path).and_then(|mut f| {
            f.seek(SeekFrom::Start(snapshot::FREE_OFFSET))?;
            f.write_all(&info.free.to_le_bytes())
        });
        if let Err(e) = patched {
            log!("can't update the free space in {path}: {e}");
        }
    }
    log!("saved {path} in {} ms: {} bytes", started.elapsed().as_millis(), bytes.len());
}

fn scan(device: &Device) {
    let started = Instant::now();
    let rules = Rules::builtin();
    let mut source = VitaSource;
    let mut entries = Vec::new();
    loop {
        let next = lock(&device.scan).walker.next_dir();
        let Some((dir, path)) = next else { break };
        entries.clear();
        let result = source.read_dir(&path, &mut entries);
        Walker::classify(&path, &mut entries, &rules);
        let mut s = lock(&device.scan);
        let Scan { tree, walker, .. } = &mut *s;
        walker.apply(tree, dir, &path, &entries, None);
        if let Err(e) = result {
            walker.fail(tree, dir);
            log!("can't read {path}: {:#010x}", e as u32);
        }
    }
    let bytes = {
        let mut s = lock(&device.scan);
        s.tree.sort_children(Metric::Allocated);
        s.tree.set_unscanned(0);
        s.done = true;
        log!(
            "{} scan done in {} ms: {} nodes, {} folders, {} unreadable, {} bytes on disk",
            device.name,
            started.elapsed().as_millis(),
            s.tree.len(),
            s.walker.dirs_read(),
            s.walker.errors(),
            s.tree.scanned(Metric::Allocated)
        );
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        s.scanned_at = now;
        snapshot::encode(&s.tree, &Meta { total: s.usage.total, free: s.usage.free, scanned_at: now })
    };
    save_cache(device, &bytes);
}

/// The All view's combined tree and where each device starts in it.
struct Combined {
    tree: Tree,
    offsets: Vec<NodeId>,
}

impl Combined {
    /// Which device a combined id came from, and its id there.
    fn split(&self, id: NodeId) -> Option<(usize, NodeId)> {
        let d = self.offsets.iter().rposition(|&o| o <= id)?;
        Some((d, id - self.offsets[d]))
    }
}

fn frontend(devices: &[Arc<Device>]) -> Result<(), String> {
    sdl2::hint::set("SDL_TOUCH_MOUSE_EVENTS", "0");
    let sdl = sdl2::init()?;
    let video = sdl.video()?;
    let pads = sdl.game_controller()?;
    let _pad = (0..pads.num_joysticks()?).find_map(|i| pads.open(i).ok());
    let window = video.window("VitDirStat", SCREEN_W as u32, SCREEN_H as u32).build().map_err(|e| e.to_string())?;
    let mut canvas = window.into_canvas().present_vsync().build().map_err(|e| e.to_string())?;
    let textures = canvas.texture_creator();
    let mut screen = textures
        .create_texture_streaming(PixelFormatEnum::ARGB8888, SCREEN_W as u32, SCREEN_H as u32)
        .map_err(|e| e.to_string())?;
    // SAFETY: plain query; device 0 is the front panel, 1 the rear.
    let front = unsafe { sdl2::sys::SDL_GetTouchDevice(0) };
    let mut events = sdl.event_pump()?;

    let font: Box<dyn crate::font::Font> = match font::Pvf::open() {
        Ok(f) => Box::new(f),
        Err(e) => {
            log!("no system font, drawing without text: {e}");
            Box::new(crate::font::NoFont)
        }
    };
    let mut app = App::new(&lock(&devices[0].scan).tree, font);
    app.set_tabs(app_labels(devices), 0);
    // An index into `devices`, or `devices.len()` for All.
    let mut open = 0;
    let mut combined: Option<Combined> = None;
    let mut needs_layout = true;
    let mut needs_reset = false;
    let mut last_layout = Instant::now();
    let mut was_done = false;
    let mut toast_at: Option<Instant> = None;
    let utc_offset = utc_offset();
    let tracing = std::fs::metadata(TRACE_FLAG).is_ok();
    let mut trace_pending = false;
    log!("frontend up with {} devices, local time is UTC{utc_offset:+} s", devices.len());

    'frame: loop {
        for event in events.poll_iter() {
            if matches!(event, Event::ControllerButtonDown { .. } | Event::JoyButtonDown { .. } | Event::FingerDown { .. }) {
                trace_pending = tracing;
            }
            let picked = match event {
                Event::Quit { .. } => break 'frame,
                // L and R step through the device tabs until the Library tab
                // claims them.
                Event::ControllerButtonDown { button: Pad::LeftShoulder, .. } => Some((open + devices.len()) % (devices.len() + 1)),
                Event::ControllerButtonDown { button: Pad::RightShoulder, .. } => Some((open + 1) % (devices.len() + 1)),
                Event::FingerDown { touch_id, x, y, .. } if touch_id == front => {
                    let (px, py) = ((x * SCREEN_W as f32) as i32, (y * SCREEN_H as f32) as i32);
                    match app.tab_at(px, py) {
                        Some(t) => Some(t),
                        None => {
                            needs_layout |= with_tree(devices, open, &combined, |tree| app.tap(px, py, tree));
                            None
                        }
                    }
                }
                Event::ControllerButtonDown { button, .. } => {
                    if let Some(b) = map_button(button) {
                        needs_layout |= with_tree(devices, open, &combined, |tree| app.press(b, tree));
                    }
                    None
                }
                // The handheld's L and R come through only as raw joystick
                // buttons; SDL's controller mapping has the PS TV's L1 and R1.
                Event::JoyButtonDown { button_idx: VITA_L, .. } => Some((open + devices.len()) % (devices.len() + 1)),
                Event::JoyButtonDown { button_idx: VITA_R, .. } => Some((open + 1) % (devices.len() + 1)),
                _ => None,
            };
            let mut picked = picked;
            for action in app.take_actions() {
                match action {
                    Action::Device(t) => picked = Some(t),
                    Action::Rescan => {
                        if rescan(devices, open) {
                            (needs_layout, needs_reset, was_done) = (true, true, false);
                            combined = None;
                        }
                    }
                    Action::Export => {
                        app.toast = Some(export(devices, utc_offset));
                        toast_at = Some(Instant::now());
                        needs_layout = true;
                    }
                }
            }
            if let Some(t) = picked.filter(|&t| t != open) {
                open = t;
                combined = None;
                (needs_layout, needs_reset, was_done) = (true, true, false);
            }
        }

        if toast_at.is_some_and(|t| t.elapsed() >= TOAST_FOR) {
            app.toast = None;
            toast_at = None;
            needs_layout = true;
        }

        let shown: Vec<&Arc<Device>> = if open < devices.len() { vec![&devices[open]] } else { devices.iter().collect() };
        let mut scans: Vec<MutexGuard<Scan>> = shown.iter().map(|d| lock(&d.scan)).collect();
        let done = scans.iter().all(|s| s.done);
        if (!done && last_layout.elapsed() >= LIVE_EVERY) || (done && !was_done) {
            needs_layout = true;
        }
        let used: u64 = scans.iter().filter(|s| !s.done).map(|s| s.usage.used()).sum();
        let scanned: u64 = scans.iter().filter(|s| !s.done).map(|s| s.tree.scanned(Metric::Allocated)).sum();
        let progress = match (done, used) {
            (true, _) => None,
            (false, 0) => Some(0.0),
            (false, used) => Some((scanned as f64 / used as f64).min(1.0)),
        };
        if needs_layout {
            for s in scans.iter_mut() {
                let left = if s.done { 0 } else { s.usage.used().saturating_sub(s.tree.scanned(Metric::Allocated)) };
                s.tree.set_unscanned(left);
            }
            let usage = Usage {
                total: scans.iter().map(|s| s.usage.total).sum(),
                free: scans.iter().map(|s| s.usage.free).sum(),
            };
            let status = Status { usage, progress, scanned_at: scans.iter().map(|s| s.scanned_at).max().unwrap_or(0), utc_offset };
            if open < devices.len() {
                if needs_reset {
                    app.reset(&scans[0].tree);
                }
                app.set_tabs(app_labels(devices), open);
                app.relayout(&scans[0].tree, status);
            } else {
                // Rebuild the combined tree while scans run, carrying the
                // view and selection over to the new ids.
                if combined.is_none() || !done {
                    let trees: Vec<&Tree> = scans.iter().map(|s| &s.tree).collect();
                    let (tree, offsets) = Tree::combine(&trees);
                    let next = Combined { tree, offsets };
                    if let Some(old) = &combined {
                        app.remap(|id| match old.split(id) {
                            Some((d, local)) => next.offsets[d] + local,
                            None => id,
                        });
                    }
                    combined = Some(next);
                }
                let tree = &combined.as_ref().unwrap().tree;
                if needs_reset {
                    app.reset(tree);
                }
                app.set_tabs(app_labels(devices), open);
                app.relayout(tree, status);
            }
            needs_layout = false;
            needs_reset = false;
            last_layout = Instant::now();
        }
        drop(scans);
        was_done = done;
        if trace_pending && !needs_layout {
            let line = with_tree_ref(devices, open, &combined, |tree| app.trace(tree));
            if let Some(line) = line {
                log!("ui: {line}");
            }
            trace_pending = false;
        }

        if app.dirty {
            screen.with_lock(None, |buf, pitch| app.expand(buf, pitch))?;
            app.dirty = false;
        }
        canvas.copy(&screen, None, None)?;
        // A toast or the menu covers the map, so the outline would cross it.
        if let Some(r) = app.selection_rect().filter(|_| !app.has_overlay()) {
            canvas.set_draw_color(Color::RGB(0xff, 0xff, 0xff));
            canvas.draw_rect(SdlRect::new(r.x, r.y, r.w as u32, r.h as u32))?;
            canvas.draw_rect(SdlRect::new(r.x + 1, r.y + 1, (r.w - 2) as u32, (r.h - 2) as u32))?;
        }
        if let Some(p) = progress {
            canvas.set_draw_color(Color::RGB(0xff, 0xff, 0xff));
            let w = (p * SCREEN_W as f64).round() as u32;
            if w > 0 {
                canvas.fill_rect(SdlRect::new(0, SCREEN_H as i32 - 3, w, 3))?;
            }
        }
        canvas.present();
    }
    Ok(())
}

/// Writes the report of every device to `reports/<date>.md` and `.csv`,
/// and returns the toast that says where, or why not.
fn export(devices: &[Arc<Device>], utc_offset: i64) -> String {
    let started = Instant::now();
    let scans: Vec<MutexGuard<Scan>> = devices.iter().map(|d| lock(&d.scan)).collect();
    if scans.iter().any(|s| !s.done) {
        return "Wait for the scan to finish, then export.".into();
    }
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let date = format::iso_date(now.saturating_add_signed(utc_offset));
    let list: Vec<DeviceScan> =
        scans.iter().map(|s| DeviceScan { tree: &s.tree, total: s.usage.total, free: s.usage.free }).collect();
    let md = report::markdown(&list, &date, Metric::Allocated);
    let csv = report::csv(&list, Metric::Allocated);
    drop(list);
    drop(scans);
    let base = format!("{REPORTS_DIR}/{date}");
    let written = std::fs::create_dir_all(REPORTS_DIR)
        .and_then(|()| std::fs::write(format!("{base}.md"), md))
        .and_then(|()| std::fs::write(format!("{base}.csv"), &csv));
    match written {
        Ok(()) => {
            log!("exported {base}.md and .csv in {} ms, {} bytes of CSV", started.elapsed().as_millis(), csv.len());
            format!("Saved {base}.md and {date}.csv.")
        }
        Err(e) => {
            log!("can't export to {base}: {e}");
            format!("Couldn't save the report: {e}")
        }
    }
}

fn app_labels(devices: &[Arc<Device>]) -> Vec<String> {
    devices.iter().map(|d| d.label()).chain(std::iter::once("All".to_string())).collect()
}

/// Runs `f` on the tree the app is showing: one device's, or the combined
/// one for All. Input that comes before All's first layout is dropped,
/// since the app still holds the previous tree's ids.
fn with_tree(devices: &[Arc<Device>], open: usize, combined: &Option<Combined>, f: impl FnOnce(&Tree) -> bool) -> bool {
    match (devices.get(open), combined) {
        (Some(d), _) => f(&lock(&d.scan).tree),
        (None, Some(c)) => f(&c.tree),
        (None, None) => false,
    }
}

/// Like [`with_tree`], for reads that return anything.
fn with_tree_ref<R>(devices: &[Arc<Device>], open: usize, combined: &Option<Combined>, f: impl FnOnce(&Tree) -> R) -> Option<R> {
    match (devices.get(open), combined) {
        (Some(d), _) => Some(f(&lock(&d.scan).tree)),
        (None, Some(c)) => Some(f(&c.tree)),
        (None, None) => None,
    }
}

/// Rescans the open device, or every device under All. Nothing happens
/// while one of them is still scanning.
fn rescan(devices: &[Arc<Device>], open: usize) -> bool {
    let chosen: Vec<Arc<Device>> =
        if open < devices.len() { vec![Arc::clone(&devices[open])] } else { devices.to_vec() };
    if chosen.iter().any(|d| !lock(&d.scan).done) {
        return false;
    }
    for d in &chosen {
        log!("rescan {}", d.name);
        let (usage, cluster) = device_state(d.name).unwrap_or((Usage::default(), FALLBACK_CLUSTER));
        *lock(&d.scan) = fresh_scan(d.name, usage, cluster);
    }
    start_scan(chosen);
    true
}

/// The console's time zone and daylight saving, in seconds ahead of UTC.
fn utc_offset() -> i64 {
    let mut utc = SceRtcTick { tick: 0 };
    let mut local = SceRtcTick { tick: 0 };
    // SAFETY: both ticks are plain data the calls fill in.
    let ok = unsafe { sceRtcGetCurrentTick(&mut utc) == 0 && sceRtcConvertUtcToLocalTime(&utc, &mut local) == 0 };
    // Ticks are microseconds; round to whole minutes, as zones are.
    if ok { ((local.tick as i64 - utc.tick as i64) / 60_000_000) * 60 } else { 0 }
}

fn map_button(b: Pad) -> Option<Button> {
    Some(match b {
        Pad::DPadUp => Button::Up,
        Pad::DPadDown => Button::Down,
        Pad::DPadLeft => Button::Left,
        Pad::DPadRight => Button::Right,
        Pad::A => Button::Open,
        Pad::B => Button::Back,
        Pad::Y => Button::View,
        Pad::Start => Button::Start,
        Pad::Back => Button::Select,
        _ => return None,
    })
}
