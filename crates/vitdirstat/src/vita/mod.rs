//! The Vita frontend: a scanner thread feeding the shared tree, and an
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
use vitdirstat_core::{DirSource, Metric, Rules, Tree, Walker};

use crate::app::{App, Button, Status, Usage};
use crate::log::log;
use io::{SAFE_MODE_ERROR, VitaSource};

const DATA_DIR: &str = "ux0:data/VitDirStat";
const LOG_PATH: &str = "ux0:data/VitDirStat/log.txt";
const CACHE_PATH: &str = "ux0:data/VitDirStat/cache.bin";
const CACHE_TMP: &str = "ux0:data/VitDirStat/cache.bin.tmp";
const DEVICE: &str = "ux0:";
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
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn run() {
    crate::log::init(DATA_DIR, LOG_PATH);
    log!("VitDirStat {} starting", env!("CARGO_PKG_VERSION"));

    let (usage, cluster) = device_state();
    let shared = Arc::new(Mutex::new(match load_cache(usage, cluster) {
        Some((tree, meta)) => Scan { walker: Walker::new(&tree), tree, done: true, scanned_at: meta.scanned_at },
        None => fresh_scan(cluster),
    }));
    if !lock(&shared).done {
        start_scan(&shared, usage);
    }
    if let Err(e) = frontend(&shared, usage) {
        log!("frontend stopped: {e}");
    }
}

fn device_state() -> (Usage, u64) {
    match io::device_info(DEVICE) {
        Ok(info) => {
            log!("{DEVICE} total {} free {} cluster {}", info.total, info.free, info.cluster);
            (Usage { total: info.total, free: info.free }, u64::from(info.cluster))
        }
        Err(e) => {
            let hint = if e == SAFE_MODE_ERROR { " (safe mode: enable unsafe homebrew in HENkaku settings)" } else { "" };
            log!("sceIoDevctl({DEVICE}) failed: {:#010x}{hint}", e as u32);
            (Usage::default(), FALLBACK_CLUSTER)
        }
    }
}

fn fresh_scan(cluster: u64) -> Scan {
    let tree = Tree::new(DEVICE, cluster);
    Scan { walker: Walker::new(&tree), tree, done: false, scanned_at: 0 }
}

fn start_scan(shared: &Arc<Mutex<Scan>>, usage: Usage) {
    let scanner = Arc::clone(shared);
    if let Err(e) = thread::Builder::new().name("scan".into()).stack_size(SCAN_STACK).spawn(move || scan(&scanner, usage)) {
        log!("can't start the scanner: {e}");
    }
}

/// The last finished scan of this card, unless it's missing, damaged, from
/// another version or for another cluster size. A cache whose free space
/// no longer matches still loads, because the spec leaves rescans to the
/// user.
fn load_cache(usage: Usage, cluster: u64) -> Option<(Tree, Meta)> {
    let started = Instant::now();
    let bytes = std::fs::read(CACHE_PATH).ok()?;
    let (tree, meta) = match snapshot::decode(&bytes) {
        Ok(t) => t,
        Err(e) => {
            log!("ignoring the cache: {e:?}");
            return None;
        }
    };
    if tree.cluster() != cluster || tree.name(tree.root()) != DEVICE {
        log!("ignoring the cache: it's for another cluster size or device");
        return None;
    }
    log!("loaded the cache in {} ms: {} nodes, scanned at {}", started.elapsed().as_millis(), tree.len(), meta.scanned_at);
    if meta.is_stale(usage.total, usage.free) {
        log!("card changed since the cached scan: free was {}, now {}", meta.free, usage.free);
    }
    Some((tree, meta))
}

/// Writes the cache to a temporary file and renames it over the old one,
/// so a crash mid-write leaves the previous cache intact.
fn save_cache(bytes: &[u8]) {
    let started = Instant::now();
    let result = std::fs::write(CACHE_TMP, bytes).and_then(|()| {
        // Rename onto an existing file fails on the Vita.
        let _ = std::fs::remove_file(CACHE_PATH);
        std::fs::rename(CACHE_TMP, CACHE_PATH)
    });
    if let Err(e) = result {
        log!("can't save the cache: {e}");
        return;
    }
    if let Ok(info) = io::device_info(DEVICE) {
        let patched = std::fs::OpenOptions::new().write(true).open(CACHE_PATH).and_then(|mut f| {
            f.seek(SeekFrom::Start(snapshot::FREE_OFFSET))?;
            f.write_all(&info.free.to_le_bytes())
        });
        if let Err(e) = patched {
            log!("can't update the cache's free space: {e}");
        }
    }
    log!("saved the cache in {} ms: {} bytes", started.elapsed().as_millis(), bytes.len());
}

fn scan(shared: &Mutex<Scan>, usage: Usage) {
    let started = Instant::now();
    let rules = Rules::builtin();
    let mut source = VitaSource;
    let mut entries = Vec::new();
    loop {
        let next = lock(shared).walker.next_dir();
        let Some((dir, path)) = next else { break };
        entries.clear();
        let result = source.read_dir(&path, &mut entries);
        Walker::classify(&path, &mut entries, &rules);
        let mut s = lock(shared);
        let Scan { tree, walker, .. } = &mut *s;
        walker.apply(tree, dir, &path, &entries, None);
        if let Err(e) = result {
            walker.fail(tree, dir);
            log!("can't read {path}: {:#010x}", e as u32);
        }
    }
    let bytes = {
        let mut s = lock(shared);
        s.tree.sort_children(Metric::Allocated);
        s.tree.set_unscanned(0);
        s.done = true;
        log!(
            "scan done in {} ms: {} nodes, {} folders, {} unreadable, {} bytes on disk",
            started.elapsed().as_millis(),
            s.tree.len(),
            s.walker.dirs_read(),
            s.walker.errors(),
            s.tree.scanned(Metric::Allocated)
        );
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        s.scanned_at = now;
        snapshot::encode(&s.tree, &Meta { total: usage.total, free: usage.free, scanned_at: now })
    };
    save_cache(&bytes);
}

fn frontend(shared: &Arc<Mutex<Scan>>, mut usage: Usage) -> Result<(), String> {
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
    let mut app = App::new(&lock(shared).tree, font);
    let mut needs_layout = true;
    let mut last_layout = Instant::now();
    let mut was_done = false;
    let utc_offset = utc_offset();
    log!("frontend up, local time is UTC{utc_offset:+} s");

    'frame: loop {
        for event in events.poll_iter() {
            if let Event::ControllerButtonDown { button: Pad::Start, .. } = event {
                if let Some(u) = rescan(shared) {
                    usage = u;
                    app.reset(&lock(shared).tree);
                    (needs_layout, was_done) = (true, false);
                }
                continue;
            }
            let s = lock(shared);
            match event {
                Event::Quit { .. } => break 'frame,
                Event::ControllerButtonDown { button, .. } => {
                    if let Some(b) = map_button(button) {
                        needs_layout |= app.press(b, &s.tree);
                    }
                }
                Event::FingerDown { touch_id, x, y, .. } if touch_id == front => {
                    let (px, py) = ((x * SCREEN_W as f32) as i32, (y * SCREEN_H as f32) as i32);
                    needs_layout |= app.tap(px, py, &s.tree);
                }
                _ => {}
            }
        }

        let progress = {
            let mut s = lock(shared);
            let done = s.done;
            if (!done && last_layout.elapsed() >= LIVE_EVERY) || (done && !was_done) {
                needs_layout = true;
            }
            let scanned = s.tree.scanned(Metric::Allocated);
            let progress = match (done, usage.used()) {
                (true, _) => None,
                (false, 0) => Some(0.0),
                (false, used) => Some((scanned as f64 / used as f64).min(1.0)),
            };
            if needs_layout {
                let left = if done { 0 } else { usage.used().saturating_sub(scanned) };
                s.tree.set_unscanned(left);
                app.relayout(&s.tree, Status { usage, progress, scanned_at: s.scanned_at, utc_offset });
                needs_layout = false;
                last_layout = Instant::now();
            }
            was_done = done;
            progress
        };

        if app.dirty {
            screen.with_lock(None, |buf, pitch| app.expand(buf, pitch))?;
            app.dirty = false;
        }
        canvas.copy(&screen, None, None)?;
        if let Some(r) = app.selection_rect() {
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

/// Start rescans until the Start menu exists. A scan already running
/// keeps going.
fn rescan(shared: &Arc<Mutex<Scan>>) -> Option<Usage> {
    if !lock(shared).done {
        return None;
    }
    log!("rescan");
    let (usage, cluster) = device_state();
    *lock(shared) = fresh_scan(cluster);
    start_scan(shared, usage);
    Some(usage)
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
        _ => return None,
    })
}
