//! The Vita frontend: a scanner thread feeding one tree per device, and an
//! SDL2 loop that draws the treemap and handles buttons and touch.

mod all_tree;
mod card;
mod fileops;
mod connect;
mod font;
mod ime;
mod io;
mod pad;
mod rescan;
mod memory;
mod install;
mod produce;
mod tailnet;
mod viewer;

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
use vitdirstat_core::ownership;
use vitdirstat_core::report::{self, DeviceScan};
use vitdirstat_core::{DirSource, Metric, NodeId, Rules, Tree, Walker, format};

use crate::app::tailnet::Request as TailnetRequest;
use crate::app::{Action, App, Button, Status, Usage};
use crate::store;
use crate::usb::lock as usb_lock;
use crate::log::log;
use crate::tailnet::flow::Job;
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
/// every input, for the end-to-end tests in `test/e2e.mts`.
const TRACE_FLAG: &str = "ux0:data/VitDirStat/trace";
/// Older inputs are dropped rather than acted on late.
const STALE_INPUT_MS: u32 = 400;
const SLOW_FRAME_MS: u128 = 50;
/// A finger down this soon after a lift, in the same spot, is the panel
/// losing and finding the same finger.
const TOUCH_BOUNCE: Duration = Duration::from_millis(80);
/// How long an idle frame sleeps: about a frame, so a short press isn't
/// missed between two looks at the buttons.
const IDLE_POLL: Duration = Duration::from_millis(16);
const POWER_SAMPLE_EVERY: Duration = Duration::from_secs(30);
/// How long a toast stays up.
const TOAST_FOR: Duration = Duration::from_secs(4);
const SCAN_STACK: usize = 256 * 1024;
/// How long the input rests before the All tab's tree is built ahead.
const ALL_TREE_AFTER: Duration = Duration::from_secs(2);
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
    /// Something the user should hear about, such as a failed save; the
    /// frontend shows it once.
    problem: Option<String>,
    /// Classes changed after the scan (owners were worked out), so what the
    /// app derived from them is out of date.
    reclassified: bool,
    /// A rescan after a file operation replaced the tree: each old node's
    /// new id, or `NO_NODE` for one that's gone.
    remap: Option<Vec<NodeId>>,
}

/// One mounted device and its scan.
struct Device {
    name: &'static str,
    scan: Mutex<Scan>,
    /// Held while this device's cache is written, so a rescan that ends
    /// during the previous save waits for it.
    saving: Mutex<()>,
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
    let tracing = std::fs::metadata(TRACE_FLAG).is_ok();
    crate::log::init(DATA_DIR, LOG_PATH, tracing);
    log!("VitDirStat {} starting", env!("CARGO_PKG_VERSION"));
    log_firmware();
    // Glyphs render on their own thread while the caches load, so the first
    // frame and the first presses don't wait on the font.
    font::start_warmer(crate::app::connect::warm_list());
    memory::log_state("at start");
    #[cfg(feature = "memprobe")]
    memory::probe_dictionaries();
    let _ = std::fs::remove_file(OLD_CACHE);
    recover_reports();

    let mut devices = Vec::new();
    let mut queue = Vec::new();
    for name in DEVICES {
        let Some((usage, cluster)) = device_state(name) else { continue };
        let scan = match load_cache(name, usage, cluster) {
            Some((tree, meta)) => {
                Scan { walker: Walker::new(&tree), tree, done: true, scanned_at: meta.scanned_at, usage, problem: None, reclassified: false, remap: None }
            }
            None => fresh_scan(name, usage, cluster),
        };
        let device = Arc::new(Device { name, scan: Mutex::new(scan), saving: Mutex::new(()) });
        if !lock(&device.scan).done {
            queue.push(Arc::clone(&device));
        }
        devices.push(device);
    }
    if devices.is_empty() {
        log!("no storage device answered; nothing to show");
        return;
    }
    memory::log_state("with caches");
    start_scan(queue, false);
    if let Err(e) = frontend(&devices, tracing) {
        log!("frontend stopped: {e}");
    }
}

/// Finishes or rolls back any report write a crash interrupted, so no
/// partial report is left under its real name or as a stray `.tmp`.
fn recover_reports() {
    let Ok(entries) = std::fs::read_dir(REPORTS_DIR) else { return };
    let mut bases = std::collections::BTreeSet::new();
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if let Some(base) = name.strip_suffix(".tmp").or_else(|| name.strip_suffix(".bak")) {
            bases.insert(format!("{REPORTS_DIR}/{base}"));
        }
    }
    for base in bases {
        log!("recovering {base} after an interrupted export");
        store::recover(&mut store::Disk, &base);
    }
}

/// The firmware version, as the system reports it and as the boot
/// partition holds it. HENkaku can spoof the first; USB support depends on
/// the real one.
fn log_firmware() {
    use vitasdk_sys::{SceKernelFwInfo, SceKernelSystemSwVersion, _vshSblGetSystemSwVersion, sceKernelGetSystemSwVersion};
    // SAFETY: both are plain data the calls fill in; `size` says how big.
    let mut reported: SceKernelSystemSwVersion = unsafe { std::mem::zeroed() };
    reported.size = std::mem::size_of::<SceKernelSystemSwVersion>() as u32;
    let mut real: SceKernelFwInfo = unsafe { std::mem::zeroed() };
    real.size = std::mem::size_of::<SceKernelFwInfo>() as u32;
    // SAFETY: each call writes only into the struct it's given.
    let (a, b) = unsafe { (sceKernelGetSystemSwVersion(&mut reported), _vshSblGetSystemSwVersion(&mut real)) };
    let text = |s: &[core::ffi::c_char]| s.iter().take_while(|&&c| c != 0).map(|&c| c as u8 as char).collect::<String>();
    log!(
        "firmware: reported {} ({:#010x}, {a:#x}), real {} ({:#010x}, {b:#x})",
        text(&reported.versionString),
        reported.version,
        text(&real.versionString),
        real.version
    );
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
    Scan { walker: Walker::new(&tree), tree, done: false, scanned_at: 0, usage, problem: None, reclassified: false, remap: None }
}

/// Scans `queue` one device after another on one thread, so two devices
/// on the same card don't compete for it. With `refresh`, each device's
/// space is read again first, off the frame that asked for the scan.
fn start_scan(queue: Vec<Arc<Device>>, refresh: bool) {
    if queue.is_empty() {
        return;
    }
    let spawned = thread::Builder::new().name("scan".into()).stack_size(SCAN_STACK).spawn(move || {
        for device in &queue {
            // The space read touches the card, so USB start waits for it;
            // if USB mode has the device already, the first folder stops
            // the scan anyway.
            if refresh {
                if let Ok(_held) = usb_lock::hold(device.name) {
                    if let Some((usage, _)) = device_state(device.name) {
                        lock(&device.scan).usage = usage;
                    }
                }
            }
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
    // The newest complete copy, even if a crash interrupted the last save.
    let (tree, meta) = store::read_decoded(&mut store::Disk, &path, |bytes| snapshot::decode(&bytes).ok())?;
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

/// Writes the cache crash-safely (see `store`), then records the device's
/// free space after the write, so the write doesn't count as a change.
/// Returns a message for the user when the save failed.
fn save_cache(device: &Device, bytes: &[u8]) -> Option<String> {
    let _held = lock(&device.saving);
    let started = Instant::now();
    let path = device.cache_path();
    let Ok(_on_card) = usb_lock::hold(&path) else {
        log!("not saving {path}: its device is on USB");
        return None;
    };
    if let Err(e) = store::write(&mut store::Disk, &path, bytes) {
        log!("can't save {path}: {e}");
        return Some(format!("Couldn't save the {} scan {}.", device.label(), write_problem(&e)));
    }
    if let Ok(info) = io::device_info(device.name) {
        // Patching in place allocates nothing, and the free space field is
        // outside the checksum, so a torn patch can't spoil the cache.
        let patched = std::fs::OpenOptions::new().write(true).open(&path).and_then(|mut f| {
            f.seek(SeekFrom::Start(snapshot::FREE_OFFSET))?;
            f.write_all(&info.free.to_le_bytes())?;
            f.sync_all()
        });
        if let Err(e) = patched {
            log!("can't update the free space in {path}: {e}");
        }
    }
    log!("saved {path} in {} ms: {} bytes", started.elapsed().as_millis(), bytes.len());
    None
}

/// What went wrong with a write, as the end of the toast's sentence after
/// "Couldn't save the report". newlib's errno on the Vita is the low byte
/// of the Sce error code, so codes from other facilities read as nonsense
/// numbers; anything unknown gets the general ending.
fn write_problem(e: &std::io::Error) -> &'static str {
    if e.kind() == std::io::ErrorKind::WriteZero {
        return "because the card is full";
    }
    match e.raw_os_error() {
        Some(28) => "because the card is full",
        Some(30) => "because the card is read-only",
        // ENOENT, ENXIO and ENODEV: the folder or the whole device is gone.
        Some(2 | 6 | 19) => "because the card or its folder is gone",
        Some(5) => "because the card may be damaged",
        _ => "to the card",
    }
}

fn scan(device: &Device) {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Condvar;
    use vitdirstat_core::Entry;

    const WORKERS: usize = 4;

    type ReadyItem = (NodeId, String, Vec<Entry>, Result<(), i32>);
    struct Pool {
        pending: Vec<(NodeId, String)>,
        ready: Vec<ReadyItem>,
        in_flight: usize,
        stopped: bool,
    }

    let started = Instant::now();
    let rules = Rules::builtin();
    let mut initial = Vec::new();
    lock(&device.scan).walker.drain_pending(&mut initial);
    let pool = Mutex::new(Pool { pending: initial, ready: Vec::new(), in_flight: 0, stopped: false });
    let cvar = Condvar::new();
    let io_ms = AtomicU64::new(0);
    let classify_ms = AtomicU64::new(0);
    let lock_ms = AtomicU64::new(0);
    let apply_ms = AtomicU64::new(0);

    let apply_batch = |batch: Vec<ReadyItem>, new_pending: &mut Vec<(NodeId, String)>| {
        let t = Instant::now();
        let mut s = lock(&device.scan);
        lock_ms.fetch_add(t.elapsed().as_millis() as u64, Ordering::Relaxed);
        let t = Instant::now();
        let Scan { tree, walker, .. } = &mut *s;
        for (dir, path, entries, result) in batch {
            walker.apply(tree, dir, &path, &entries, None);
            if let Err(e) = result {
                walker.fail(tree, dir);
                log!("can't read {path}: {:#010x}", e as u32);
            }
        }
        walker.drain_pending(new_pending);
        apply_ms.fetch_add(t.elapsed().as_millis() as u64, Ordering::Relaxed);
    };

    let worker = || {
        let mut source = VitaSource;
        let mut new_pending = Vec::new();
        loop {
            let next = {
                let mut p = lock(&pool);
                loop {
                    if p.stopped {
                        return;
                    }
                    if let Some(item) = p.pending.pop() {
                        p.in_flight += 1;
                        break Some(item);
                    }
                    if !p.ready.is_empty() {
                        let batch = std::mem::take(&mut p.ready);
                        drop(p);
                        new_pending.clear();
                        apply_batch(batch, &mut new_pending);
                        p = lock(&pool);
                        p.pending.append(&mut new_pending);
                        cvar.notify_all();
                        continue;
                    }
                    if p.in_flight == 0 {
                        cvar.notify_all();
                        return;
                    }
                    p = cvar.wait(p).unwrap_or_else(|e| e.into_inner());
                }
            };
            let Some((dir, path)) = next else { return };
            // USB mode took the device: stop every worker and keep what was read.
            let Ok(_held) = usb_lock::hold(&path) else {
                let mut p = lock(&pool);
                p.in_flight -= 1;
                p.stopped = true;
                cvar.notify_all();
                return;
            };
            let mut entries = Vec::new();
            let t = Instant::now();
            let result = source.read_dir(&path, &mut entries);
            io_ms.fetch_add(t.elapsed().as_millis() as u64, Ordering::Relaxed);
            let t = Instant::now();
            Walker::classify(&path, &mut entries, &rules);
            classify_ms.fetch_add(t.elapsed().as_millis() as u64, Ordering::Relaxed);

            let maybe_flush = {
                let mut p = lock(&pool);
                p.in_flight -= 1;
                p.ready.push((dir, path, entries, result));
                if let Ok(s) = device.scan.try_lock() {
                    let batch = std::mem::take(&mut p.ready);
                    Some((s, batch))
                } else {
                    cvar.notify_one();
                    None
                }
            };
            if let Some((mut s, batch)) = maybe_flush {
                let t = Instant::now();
                let Scan { tree, walker, .. } = &mut *s;
                for (dir, path, entries, result) in batch {
                    walker.apply(tree, dir, &path, &entries, None);
                    if let Err(e) = result {
                        walker.fail(tree, dir);
                        log!("can't read {path}: {:#010x}", e as u32);
                    }
                }
                new_pending.clear();
                walker.drain_pending(&mut new_pending);
                apply_ms.fetch_add(t.elapsed().as_millis() as u64, Ordering::Relaxed);
                drop(s);
                if !new_pending.is_empty() {
                    let mut p = lock(&pool);
                    p.pending.append(&mut new_pending);
                    cvar.notify_all();
                }
            }
        }
    };

    thread::scope(|s| {
        for i in 1..WORKERS {
            let _ = thread::Builder::new().name(format!("scan-{i}")).stack_size(SCAN_STACK).spawn_scoped(s, worker);
        }
        worker();
    });

    let stopped = lock(&pool).stopped;
    if stopped {
        let mut s = lock(&device.scan);
        s.tree.sort_children(Metric::Allocated);
        s.tree.set_unscanned(0);
        s.done = true;
        log!("{} scan stopped for USB mode after {} folders", device.name, s.walker.dirs_read());
        return;
    }

    // Copy the finished tree under the lock and encode it outside, so the
    // frontend never waits on the encode.
    let (tree, meta) = {
        let t = Instant::now();
        let mut s = lock(&device.scan);
        lock_ms.fetch_add(t.elapsed().as_millis() as u64, Ordering::Relaxed);
        let sort_start = Instant::now();
        s.tree.sort_children(Metric::Allocated);
        let sort_ms = sort_start.elapsed().as_millis();
        s.tree.set_unscanned(0);
        s.done = true;
        log!(
            "{} scan done in {} ms (io {} ms, classify {} ms, lock {} ms, apply {} ms, sort {} ms): {} nodes, {} folders, {} unreadable, {} bytes on disk",
            device.name,
            started.elapsed().as_millis(),
            io_ms.load(Ordering::Relaxed),
            classify_ms.load(Ordering::Relaxed),
            lock_ms.load(Ordering::Relaxed),
            apply_ms.load(Ordering::Relaxed),
            sort_ms,
            s.tree.len(),
            s.walker.dirs_read(),
            s.walker.errors(),
            s.tree.scanned(Metric::Allocated)
        );
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        s.scanned_at = now;
        (s.tree.clone(), Meta { total: s.usage.total, free: s.usage.free, scanned_at: now })
    };
    // Owners: who each app folder and ux0:data folder belongs to, worked
    // out on the copy so the frontend keeps drawing meanwhile, then copied
    // back and saved with the cache.
    let mut tree = tree;
    let owned = Instant::now();
    let titles = ownership::read_titles(&tree, &mut read_unless_on_usb);
    let changes = ownership::reclassify(&tree, &rules, &titles, Metric::Allocated);
    for &(id, class) in &changes {
        tree.node_mut(id).class = class;
    }
    {
        let mut s = lock(&device.scan);
        for &(id, class) in &changes {
            if (id as usize) < s.tree.len() {
                s.tree.node_mut(id).class = class;
            }
        }
        s.reclassified = !changes.is_empty();
    }
    log!(
        "{} owners: {} titles, {} classes changed in {} ms",
        device.name,
        titles.titles().len(),
        changes.len(),
        owned.elapsed().as_millis()
    );
    let bytes = snapshot::encode(&tree, &meta);
    drop(tree);
    if let Some(message) = save_cache(device, &bytes) {
        lock(&device.scan).problem = Some(message);
    }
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

fn frontend(devices: &[Arc<Device>], tracing: bool) -> Result<(), String> {
    sdl2::hint::set("SDL_TOUCH_MOUSE_EVENTS", "0");
    // SDL otherwise ticks the power timers on every pump, so the screen
    // never dims and the Vita never sleeps while the app is open. The app
    // holds off sleep itself, only while a scan or export runs.
    sdl2::hint::set("SDL_VIDEO_ALLOW_SCREENSAVER", "1");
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
    memory::log_state("after SDL");
    // SAFETY: plain query; device 0 is the front panel, 1 the rear.
    let front = unsafe { sdl2::sys::SDL_GetTouchDevice(0) };
    let mut events = sdl.event_pump()?;
    let pad = pad::PadReader::start();

    let font: Box<dyn crate::font::Font> = match font::Pvf::open() {
        Ok(f) => Box::new(f),
        Err(e) => {
            log!("no system font, drawing without text: {e}");
            Box::new(crate::font::NoFont)
        }
    };
    let mut app = App::new(&lock(&devices[0].scan).tree, font);
    let mut viewers = viewer::Io::default();
    app.set_tabs(app_labels(devices), 0);
    let mut usb = crate::usb::vita::Control::new();
    app.set_usb_support(usb.supported);
    // Settings closed while their device was on USB, saved once it's back.
    let mut settings_waiting = false;
    let mut tail = tailnet::Control::new(&mut app);
    let mut conn = connect::Connections::new(&mut app, devices.iter().map(|d| d.name.to_string()).collect());
    // An index into `devices`, or `devices.len()` for All.
    let mut open = 0;
    let mut combined: Option<Combined> = None;
    let all_tree = all_tree::AllTree::default();
    let mut last_input = Instant::now();
    let mut needs_layout = true;
    let mut needs_reset = false;
    let mut pacer = crate::input::LivePacer::new();
    // When the loop last took inputs, so a press that waited out a slow
    // frame isn't counted as stale.
    let mut last_take = Instant::now();
    let mut was_done = false;
    let mut toast_at: Option<Instant> = None;
    let jobs = Arc::new(Jobs::default());
    let timer = sdl.timer()?;
    // Input events the app acted on, for the tests' ghost-input check.
    let mut inputs: u64 = 0;
    let mut oldest_input: u32 = 0;
    let mut last_slow_log = Instant::now();
    let mut last_power_tick = Instant::now();
    let mut last_power_sample: Option<Instant> = None;
    // The frame on screen is still current until something changes.
    let mut last_bar = u32::MAX;
    // Touch: fingers down now, and where and when the last one lifted.
    let mut fingers: Vec<i64> = Vec::new();
    let mut last_lift: Option<(Instant, i32, i32)> = None;
    let utc_offset = utc_offset();
    let mut fileops = fileops::FileOps::start(&mut app, utc_offset);
    let mut trace_pending = false;
    log!("frontend up with {} devices, local time is UTC{utc_offset:+} s", devices.len());

    'frame: loop {
        // Viewer reads the last frame's input asked for, after its trace
        // line, so the press that asked stays quick.
        viewers.run_pending(&mut app, &video);
        let frame_start = Instant::now();
        let mut had_input = false;
        let mut tab_changed = false;
        // Buttons come from the pad thread's samples, which keep presses
        // shorter than a frame; SDL's own button events would miss them.
        let gap_ms = last_take.elapsed().as_millis() as u32;
        last_take = Instant::now();
        let presses = pad.take();
        // background work queues actions with no input of its own, so a last empty event runs them
        let idle = Event::Unknown { timestamp: 0, type_: 0 };
        for event in presses.into_iter().chain(events.poll_iter().filter(|e| !pad::is_sdl_button(e))).chain([idle]) {
            let is_input = matches!(event, Event::ControllerButtonDown { .. } | Event::FingerDown { .. });
            if is_input {
                // An input that sat in SDL's queue through a stall would act
                // late, after the person has probably pressed again; drop it.
                let age = timer.ticks().saturating_sub(event.get_timestamp());
                if crate::input::is_stale(age, gap_ms, STALE_INPUT_MS) {
                    log!("dropped an input {age} ms old");
                    continue;
                }
                trace_pending = tracing;
                oldest_input = oldest_input.max(age);
                had_input = true;
            }
            if let Event::FingerUp { touch_id, finger_id, x, y, .. } = event {
                if touch_id == front {
                    app.release_hold();
                    fingers.retain(|&f| f != finger_id);
                    last_lift = Some((Instant::now(), (x * SCREEN_W as f32) as i32, (y * SCREEN_H as f32) as i32));
                }
                continue;
            }
            if let Event::FingerDown { touch_id, finger_id, x, y, .. } = event {
                if touch_id == front {
                    let (px, py) = ((x * SCREEN_W as f32) as i32, (y * SCREEN_H as f32) as i32);
                    let another = !fingers.is_empty();
                    fingers.push(finger_id);
                    // A second finger, or a finger the panel lost for a
                    // sample and found again, isn't a new tap.
                    let bounce = last_lift.is_some_and(|(t, lx, ly)| {
                        t.elapsed() < TOUCH_BOUNCE && (lx - px).abs() <= 12 && (ly - py).abs() <= 12
                    });
                    if another || bounce {
                        log!("ignored a touch ({})", if another { "second finger" } else { "bounce" });
                        continue;
                    }
                }
            }
            if is_acted_on(&event, front) {
                inputs += 1;
            }
            let picked = match event {
                Event::Quit { .. } => break 'frame,
                // In an open list, L and R change its sort.
                Event::ControllerButtonDown { button: b @ (Pad::LeftShoulder | Pad::RightShoulder), .. } if app.sorts_on_shoulders() => {
                    needs_layout |= with_app_tree(devices, open, &combined, &mut app, |app, tree| app.shoulder(b == Pad::RightShoulder, tree));
                    None
                }
                // L and R step through the device tabs until the Library tab
                // claims them.
                Event::ControllerButtonDown { button: Pad::LeftShoulder, .. } => Some((open + devices.len()) % (devices.len() + 1)),
                Event::ControllerButtonDown { button: Pad::RightShoulder, .. } => Some((open + 1) % (devices.len() + 1)),
                Event::FingerDown { touch_id, x, y, .. } if touch_id == front => {
                    let (px, py) = ((x * SCREEN_W as f32) as i32, (y * SCREEN_H as f32) as i32);
                    // The tabs sit under an open panel's backdrop.
                    match app.tab_at(px, py).filter(|_| !app.has_panel()) {
                        Some(t) => Some(t),
                        None => {
                            needs_layout |= with_app_tree(devices, open, &combined, &mut app, |app, tree| app.tap(px, py, tree));
                            None
                        }
                    }
                }
                // Letting go of × before a hold bar fills cancels it.
                Event::ControllerButtonUp { button: Pad::A, .. } => {
                    app.release(Button::Open);
                    None
                }
                Event::ControllerButtonDown { button, .. } => {
                    if let Some(b) = map_button(button) {
                        needs_layout |= with_app_tree(devices, open, &combined, &mut app, |app, tree| app.press(b, tree));
                    }
                    None
                }
                Event::TextInput { text, .. } => {
                    viewers.text(&text, &mut app, &video);
                    None
                }
                _ => None,
            };
            let mut picked = picked;
            for action in app.take_actions() {
                match action {
                    Action::Device(t) => picked = Some(t),
                    Action::Rescan => {
                        if rescan(devices, open) {
                            app.forget_tree();
                            (needs_layout, needs_reset, was_done) = (true, true, false);
                            combined = None;
                        }
                    }
                    Action::Export => export(devices, &jobs, utc_offset),
                    Action::Toast => {
                        toast_at = Some(Instant::now());
                        needs_layout = true;
                    }
                    #[cfg(not(any(feature = "usb-real", feature = "usb-stub")))]
                    Action::UsbStart => {}
                    #[cfg(any(feature = "usb-real", feature = "usb-stub"))]
                    Action::UsbStart => {
                        let scanned: Vec<Arc<Device>> = devices.to_vec();
                        usb.start(&app.usb_exposes(), move |name| scanned.iter().any(|d| d.label() == name && !lock(&d.scan).done));
                    }
                    Action::UsbStop => usb.stop(),
                    Action::UsbDismiss => usb.dismiss(),
                    Action::Settings(crate::settings::Event::Confirm { key: crate::app::usb_ui::EXPOSES_KEY, value }) => {
                        app.confirm_usb_exposes(value);
                        needs_layout = true;
                    }
                    Action::Settings(crate::settings::Event::Close) if usb_lock::is_on_usb(crate::settings::PATH) => {
                        settings_waiting = true;
                        needs_layout = true;
                    }
                    Action::View(request) => viewers.defer(request),
                    Action::Ops => {}
                    // A new list sort is saved straight away, as Close saves.
                    Action::Settings(crate::settings::Event::Changed { key: crate::app::sort::KEY, .. }) if usb_lock::is_on_usb(crate::settings::PATH) => {
                        settings_waiting = true;
                        needs_layout = true;
                    }
                    Action::Settings(crate::settings::Event::Close | crate::settings::Event::Changed { key: crate::app::sort::KEY, .. }) => {
                        if let Err(e) = crate::settings::save(&mut store::Disk, crate::settings::PATH, &mut app.settings) {
                            log!("can't save settings: {e}");
                            lock(&jobs.messages).push("Couldn't save the settings.".into());
                        }
                        needs_layout = true;
                    }
                    Action::Settings(_) => needs_layout = true,
                    // a restart would cut off whatever is being written
                    Action::Tailnet(TailnetRequest::Run { job: Job::Restart, .. } | TailnetRequest::RestartVita)
                        if fileops.is_busy() || usb.is_busy() || jobs.exporting.load(std::sync::atomic::Ordering::Acquire) =>
                    {
                        jobs.say("Wait for the running job to finish.".into());
                    }
                    Action::Tailnet(TailnetRequest::RestartVita) => {
                        conn.handle(crate::app::connect::Request::StopFtp, &mut app);
                        if let Err(e) = crate::settings::save(&mut store::Disk, crate::settings::PATH, &mut app.settings) {
                            log!("can't save settings: {e}");
                        }
                        tailnet::restart();
                    }
                    Action::Tailnet(request) => {
                        tail.handle(request);
                        needs_layout = true;
                    }
                    Action::Connect(request) => {
                        if let Some(message) = conn.handle(request, &mut app) {
                            lock(&jobs.messages).push(message);
                        }
                        needs_layout = true;
                    }
                }
            }
            // One tab change a frame, whatever reported it.
            // L and R don't switch tabs under an open viewer.
            if let Some(t) = picked.filter(|&t| t != open && !tab_changed && !app.viewers.is_open()) {
                tab_changed = true;
                open = t;
                combined = None;
                // Inputs later in this frame meet the new tree.
                app.forget_tree();
                (needs_layout, needs_reset, was_done) = (true, true, false);
            }
        }

        let usb_view = usb.view();
        if app.set_usb(usb_view.clone()) {
            needs_layout = true;
            log!("usb: {}", usb_view.as_ref().map_or("off".to_string(), |v| format!("{} | {}", v.heading(), v.line())));
        }
        if let Some(ending) = usb.take_ending() {
            log!("usb: {ending:?}");
            jobs.say(ending.message());
            tail.after_usb(&app);
        }
        if settings_waiting && !usb_lock::is_on_usb(crate::settings::PATH) {
            settings_waiting = false;
            if let Err(e) = crate::settings::save(&mut store::Disk, crate::settings::PATH, &mut app.settings) {
                log!("can't save settings: {e}");
            }
        }
        viewers.tick(&mut app, false);
        let out = fileops.frame(&mut app);
        needs_layout |= out.redraw;
        // A job rescans only the folders it changed, off the frame.
        if !out.rescan.is_empty() {
            rescan::start(devices, out.rescan);
        }
        if app.ops_open() && with_app_tree(devices, open, &combined, &mut app, |app, tree| app.tick(tree)) {
            needs_layout = true;
        }
        // Uninstall's hold bar, which fills while × is down.
        if app.tick_modal() {
            needs_layout = true;
        }

        needs_layout |= conn.tick(&mut app);
        needs_layout |= tail.tick(&mut app, |on| conn.note_shared(on));
        // Messages from background work and failed saves, one at a time.
        let mut news: Vec<String> = std::mem::take(&mut *lock(&jobs.messages));
        for d in devices {
            news.extend(lock(&d.scan).problem.take());
        }
        if let Some(message) = news.pop() {
            app.toast = Some(message);
            toast_at = Some(Instant::now());
            needs_layout = true;
        }
        if toast_at.is_some_and(|t| t.elapsed() >= TOAST_FOR) {
            app.toast = None;
            toast_at = None;
            needs_layout = true;
        }

        let shown: Vec<&Arc<Device>> = if open < devices.len() { vec![&devices[open]] } else { devices.iter().collect() };
        let mut scans: Vec<MutexGuard<Scan>> = shown.iter().map(|d| lock(&d.scan)).collect();
        for s in scans.iter_mut() {
            if let Some(map) = s.remap.take() {
                if open < devices.len() {
                    app.remap_scan(&map);
                } else {
                    needs_reset = true;
                }
                s.reclassified = true;
            }
        }
        if scans.iter_mut().any(|s| std::mem::take(&mut s.reclassified)) {
            app.forget_classes();
            all_tree.forget();
            combined = None;
            needs_layout = true;
        }
        let done = scans.iter().all(|s| s.done);
        // A live update during a scan recomputes the whole map, so it waits
        // for a pause in the input; an input's own relayout reuses the last
        // one (relayout_held) and stays quick.
        let live = (!done && !had_input && pacer.due(Instant::now(), last_input)) || (done && !was_done);
        if live {
            needs_layout = true;
        }
        let layout_started = Instant::now();
        let used = scans.iter().filter(|s| !s.done).fold(0u64, |a, s| a.saturating_add(s.usage.used()));
        let scanned = scans.iter().filter(|s| !s.done).fold(0u64, |a, s| a.saturating_add(s.tree.scanned(Metric::Allocated)));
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
                total: scans.iter().fold(0u64, |a, s| a.saturating_add(s.usage.total)),
                free: scans.iter().fold(0u64, |a, s| a.saturating_add(s.usage.free)),
            };
            let status = Status { usage, progress, scanned_at: scans.iter().map(|s| s.scanned_at).max().unwrap_or(0), utc_offset };
            if open < devices.len() {
                if needs_reset {
                    app.reset(&scans[0].tree);
                }
                app.set_tabs(app_labels(devices), open);
                if live || done || needs_reset {
                    app.relayout(&scans[0].tree, status);
                } else {
                    app.relayout_held(&scans[0].tree, status);
                }
            } else {
                // Rebuild the combined tree while scans run, carrying the
                // view and selection over to the new ids.
                let trees: Vec<&Tree> = scans.iter().map(|s| &s.tree).collect();
                let prebuilt = if combined.is_none() && done { all_tree.take(&trees) } else { None };
                if let Some(ready) = prebuilt {
                    app.prime_classes(&ready.combined.tree, ready.classes);
                    combined = Some(ready.combined);
                } else if combined.is_none() || (!done && live) {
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
            if live && !done {
                pacer.ran(Instant::now(), layout_started.elapsed());
            }
        }
        drop(scans);
        if had_input {
            last_input = Instant::now();
        }
        // Copying the trees holds each device's lock for a moment, so the
        // build waits for a pause in the input.
        if open < devices.len() && last_input.elapsed() >= ALL_TREE_AFTER && !app.has_panel() {
            all_tree.poke(devices);
        }
        was_done = done;
        let laid_out = frame_start.elapsed();

        let busy = !done
            || conn.keeps_awake()
            || app.tailnet.is_open()
            || jobs.exporting.load(std::sync::atomic::Ordering::Acquire)
            || fileops.is_busy()
            || usb.is_busy()
            || devices.iter().any(|d| !lock(&d.scan).done);
        if busy && last_power_tick.elapsed() >= Duration::from_secs(1) {
            // Keep the Vita awake through a scan, an export or FTP, but let the
            // screen dim as usual.
            // SAFETY: a plain request with no pointers.
            unsafe { vitasdk_sys::sceKernelPowerTick(vitasdk_sys::SCE_KERNEL_POWER_TICK_DISABLE_AUTO_SUSPEND) };
            last_power_tick = Instant::now();
        }
        if tracing && last_power_sample.is_none_or(|t| t.elapsed() >= POWER_SAMPLE_EVERY) {
            log_power(busy);
            last_power_sample = Some(Instant::now());
        }
        let bar = progress.map_or(0, |p| (p * SCREEN_W as f64).round() as u32);
        // The system keyboard draws as SDL presents, so it needs every frame.
        let redraw = app.dirty || had_input || bar != last_bar || fileops.keyboard_open();
        if app.dirty {
            screen.with_lock(None, |buf, pitch| {
                app.expand(buf, pitch);
                viewers.draw_image(&app, buf, pitch);
            })?;
            app.dirty = false;
        }
        let work = frame_start.elapsed();
        if trace_pending && !needs_layout {
            let line = with_tree_ref(devices, open, &combined, |tree| app.trace(tree));
            if let Some(line) = line {
                let lag = oldest_input + work.as_millis() as u32;
                log!("ui: {line} inputs={inputs} lag={lag}ms");
            }
            trace_pending = false;
            oldest_input = 0;
        }
        // Frames whose own work runs past 50 ms, the input lag a person
        // starts to feel; at most one line a second.
        if work.as_millis() > SLOW_FRAME_MS && last_slow_log.elapsed() >= Duration::from_secs(1) {
            let stages: Vec<String> = app.timings().iter().map(|(n, ms)| format!("{n} {ms:.0}")).collect();
            log!(
                "slow frame: {} ms ({} ms input and layout, {} ms upload; recent stages in ms: {}; recomputed {} classes, {} layouts so far)",
                work.as_millis(),
                laid_out.as_millis(),
                (work - laid_out).as_millis(),
                stages.join(", "),
                app.recomputed.classes,
                app.recomputed.layouts
            );
            last_slow_log = Instant::now();
        }
        if !redraw {
            // Nothing changed: the frame on screen stays, and the CPU and
            // GPU rest until the next look at the buttons.
            thread::sleep(IDLE_POLL);
            continue;
        }
        last_bar = bar;
        canvas.copy(&screen, None, None)?;
        // A modal covers the map, so the outline would cross it; a toast only
        // hides rects it actually intersects.
        let marked = if app.has_overlay() {
            Vec::new()
        } else {
            with_tree_ref(devices, open, &combined, |tree| app.marked_rects(tree))
                .unwrap_or_default()
                .into_iter()
                .filter(|r| !app.toast_covers(r))
                .collect()
        };
        canvas.set_draw_color(Color::RGB(0xff, 0xd6, 0x0a));
        for r in marked {
            canvas.draw_rect(SdlRect::new(r.x, r.y, r.w as u32, r.h as u32))?;
            if r.w > 2 && r.h > 2 {
                canvas.draw_rect(SdlRect::new(r.x + 1, r.y + 1, (r.w - 2) as u32, (r.h - 2) as u32))?;
            }
        }
        if let Some(r) = app.selection_rect().filter(|r| !app.has_overlay() && !app.toast_covers(r)) {
            canvas.set_draw_color(Color::RGB(0xff, 0xff, 0xff));
            canvas.draw_rect(SdlRect::new(r.x, r.y, r.w as u32, r.h as u32))?;
            if r.w > 2 && r.h > 2 {
                canvas.draw_rect(SdlRect::new(r.x + 1, r.y + 1, (r.w - 2) as u32, (r.h - 2) as u32))?;
            }
        }
        if let Some(p) = progress {
            canvas.set_draw_color(Color::RGB(0xff, 0xff, 0xff));
            let w = (p * SCREEN_W as f64).round() as u32;
            if w > 0 {
                canvas.fill_rect(SdlRect::new(0, SCREEN_H as i32 - 3, w, 3))?;
            }
        }
        canvas.present();
        if tracing && done && live {
            log!("finished map on screen, {} ms to draw and present", layout_started.elapsed().as_millis());
        }
    }
    Ok(())
}

/// Background work the UI thread hands off, and what it has to say when
/// it ends.
#[derive(Default)]
struct Jobs {
    exporting: std::sync::atomic::AtomicBool,
    messages: Mutex<Vec<String>>,
}

impl Jobs {
    fn say(&self, message: String) {
        lock(&self.messages).push(message);
    }
}

/// Starts writing the report of every device to `reports/<date>.md` and
/// `.csv` on its own thread, so the screen stays live. The trees are
/// copied first, so a scan or rescan can go on meanwhile. A second export
/// while one runs is ignored.
fn export(devices: &[Arc<Device>], jobs: &Arc<Jobs>, utc_offset: i64) {
    use std::sync::atomic::Ordering;
    let held = match usb_lock::hold(REPORTS_DIR) {
        Ok(h) => h,
        Err(blocked) => return jobs.say(blocked.to_string()),
    };
    if devices.iter().any(|d| !lock(&d.scan).done) {
        log!("export refused: a scan is still running");
        jobs.say("Wait for the scan to finish, then export.".into());
        return;
    }
    if jobs.exporting.swap(true, Ordering::AcqRel) {
        log!("export refused: one is already running");
        return;
    }
    log!("export started");
    let jobs = Arc::clone(jobs);
    let devices: Vec<Arc<Device>> = devices.to_vec();
    // The trees are copied on the export's thread, one device at a time:
    // copying them all on the frame that pressed × took over 300 ms.
    let spawned = thread::Builder::new().name("export".into()).stack_size(SCAN_STACK).spawn(move || {
        below_the_frame();
        let started = Instant::now();
        log!("export thread running");
        let copies: Vec<(Tree, Usage)> = devices.iter().map(|d| {
            let copy = {
                let s = lock(&d.scan);
                (s.tree.clone(), s.usage)
            };
            log!("export copied {} ({} nodes) at {} ms", d.name, copy.0.len(), started.elapsed().as_millis());
            copy
        }).collect();
        let message = write_report(&copies, utc_offset);
        drop(held);
        jobs.exporting.store(false, Ordering::Release);
        jobs.say(message);
    });
    if let Err(e) = spawned {
        log!("can't start the export: {e}");
    }
}

/// Lowers the calling thread below the frame's priority, so long
/// background work such as an export only runs while the frame waits for
/// its next look at the buttons.
pub(crate) fn below_the_frame() {
    // VitaSDK's SCE_KERNEL_DEFAULT_PRIORITY_USER, which the bindings
    // lack: the default, as a relative priority. A bigger number runs later.
    const BELOW: i32 = 0x1000_0100 + 16;
    // SAFETY: 0 is the calling thread; a plain request with no pointers.
    let r = unsafe { vitasdk_sys::sceKernelChangeThreadPriority(0, BELOW) };
    if r < 0 {
        log!("can't lower a background thread's priority: {:#010x}", r as u32);
    }
}

/// Builds and writes both report files, each crash-safely, and returns
/// the toast that says where they went or why they didn't.
fn write_report(copies: &[(Tree, Usage)], utc_offset: i64) -> String {
    let started = Instant::now();
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let date = format::iso_date(now.saturating_add_signed(utc_offset));
    let list: Vec<DeviceScan> = copies.iter().map(|(t, u)| DeviceScan { tree: t, total: u.total, free: u.free }).collect();
    let md = report::markdown(&list, &date, Metric::Allocated);
    log!("export: markdown at {} ms", started.elapsed().as_millis());
    let rules = Rules::builtin();
    let titles: Vec<_> = copies.iter().map(|(t, _)| ownership::read_titles(t, &mut read_unless_on_usb)).collect();
    log!("export: titles read at {} ms", started.elapsed().as_millis());
    // One owner lookup per folder, not per file: a data folder's owner is
    // a fuzzy match against every title, which took the CSV 135 s.
    let mut owner = ownership::cached_owner(|path: &str| {
        titles.iter().map(|t| ownership::owner_name(path, t, &rules)).find(|n| !n.is_empty()).unwrap_or_default()
    });
    // A short sleep every PACE_ROWS rows hands the CPU to the system's own
    // threads, such as the network, however long the report takes.
    let csv = report::csv_paced(&list, Metric::Allocated, &mut owner, &mut || thread::sleep(Duration::from_millis(1)));
    log!("export: {} bytes of CSV at {} ms", csv.len(), started.elapsed().as_millis());
    let base = format!("{REPORTS_DIR}/{date}");
    let written = std::fs::create_dir_all(REPORTS_DIR)
        .and_then(|()| store::write(&mut store::Disk, &format!("{base}.md"), md.as_bytes()))
        .and_then(|()| store::write(&mut store::Disk, &format!("{base}.csv"), csv.as_bytes()));
    match written {
        Ok(()) => {
            log!("exported {base}.md and .csv in {} ms, {} bytes of CSV", started.elapsed().as_millis(), csv.len());
            format!("Saved {date}.md and .csv in {REPORTS_DIR}.")
        }
        Err(e) => {
            log!("can't export to {base}: {e}");
            format!("Couldn't save the report {}.", write_problem(&e))
        }
    }
}

fn app_labels(devices: &[Arc<Device>]) -> Vec<String> {
    devices.iter().map(|d| d.label()).chain(std::iter::once("All".to_string())).collect()
}

/// Runs `f` on the tree the app is showing: one device's, or the combined
/// one for All. Input that comes before All's first layout is dropped,
/// since the app still holds the previous tree's ids. A targeted rescan
/// may have swapped the device's tree since the frame began, so the app's
/// ids move over first.
fn with_app_tree(devices: &[Arc<Device>], open: usize, combined: &Option<Combined>, app: &mut App, f: impl FnOnce(&mut App, &Tree) -> bool) -> bool {
    match (devices.get(open), combined) {
        (Some(d), _) => {
            let mut s = lock(&d.scan);
            let mut moved = false;
            if let Some(map) = s.remap.take() {
                app.remap_scan(&map);
                s.reclassified = true;
                moved = true;
            }
            f(app, &s.tree) | moved
        }
        (None, Some(c)) => f(app, &c.tree),
        (None, None) => false,
    }
}

/// Like [`with_app_tree`], for reads that return anything.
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
    if chosen.iter().any(|d| !lock(&d.scan).done || usb_lock::is_on_usb(d.name)) {
        return false;
    }
    for d in &chosen {
        log!("rescan {}", d.name);
    }
    restart_scans(chosen);
    true
}

/// Starts `chosen` from an empty tree. The frame only swaps the trees,
/// with the space last read; asking the card for its space on the frame
/// made Rescan take over 300 ms, so the scan thread does that first.
fn restart_scans(chosen: Vec<Arc<Device>>) {
    for d in &chosen {
        let old = {
            let mut s = lock(&d.scan);
            let (usage, cluster) = (s.usage, s.tree.cluster());
            std::mem::replace(&mut *s, fresh_scan(d.name, usage, cluster))
        };
        drop(old);
    }
    start_scan(chosen, true);
}

/// Reads a file for the owner pass, unless USB mode has its device.
fn read_unless_on_usb(path: &str) -> Option<Vec<u8>> {
    let _held = usb_lock::hold(path).ok()?;
    std::fs::read(path).ok()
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

/// One line of battery state for the power tests: charge in mAh, voltage,
/// temperature, whether it's charging or on mains power, and whether a
/// scan or export is running.
fn log_power(busy: bool) {
    // SAFETY: plain queries with no arguments.
    let (pct, mah, mv, temp, charging, online) = unsafe {
        use vitasdk_sys::*;
        (
            scePowerGetBatteryLifePercent(),
            scePowerGetBatteryRemainCapacity(),
            scePowerGetBatteryVolt(),
            scePowerGetBatteryTemp(),
            scePowerIsBatteryCharging() != 0,
            scePowerIsPowerOnline() != 0,
        )
    };
    log!("power: pct={pct} mah={mah} mv={mv} temp={}.{:02} charging={charging} online={online} busy={busy}", temp / 100, temp % 100);
}

/// Whether the frame loop acts on `event`: one count per press or tap.
/// SDL reports most buttons twice, as a controller button and as a raw
/// joystick button; only one of the two is handled, so only it counts.
fn is_acted_on(event: &Event, front: i64) -> bool {
    match event {
        Event::ControllerButtonDown { button, .. } => {
            map_button(*button).is_some() || matches!(button, Pad::LeftShoulder | Pad::RightShoulder)
        }
        Event::FingerDown { touch_id, .. } => *touch_id == front,
        _ => false,
    }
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
        Pad::X => Button::Mark,
        _ => return None,
    })
}
