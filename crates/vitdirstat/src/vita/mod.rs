//! The Vita frontend: a scanner thread feeding the shared tree, and an
//! SDL2 loop that draws the treemap and handles buttons and touch.

mod io;

use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use sdl2::controller::Button as Pad;
use sdl2::event::Event;
use sdl2::pixels::{Color, PixelFormatEnum};
use sdl2::rect::Rect as SdlRect;
use vitdirstat_core::layout::{SCREEN_H, SCREEN_W};
use vitdirstat_core::{DirSource, Metric, Rules, Tree, Walker};

use crate::app::{App, Button, Usage};
use crate::log::log;
use io::{SAFE_MODE_ERROR, VitaSource};

const DATA_DIR: &str = "ux0:data/VitDirStat";
const LOG_PATH: &str = "ux0:data/VitDirStat/log.txt";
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
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn run() {
    crate::log::init(DATA_DIR, LOG_PATH);
    log!("VitDirStat {} starting", env!("CARGO_PKG_VERSION"));

    let (usage, cluster) = match io::device_info(DEVICE) {
        Ok(info) => {
            log!("{DEVICE} total {} free {} cluster {}", info.total, info.free, info.cluster);
            (Usage { total: info.total, free: info.free }, u64::from(info.cluster))
        }
        Err(e) => {
            let hint = if e == SAFE_MODE_ERROR { " (safe mode: enable unsafe homebrew in HENkaku settings)" } else { "" };
            log!("sceIoDevctl({DEVICE}) failed: {:#010x}{hint}", e as u32);
            (Usage::default(), FALLBACK_CLUSTER)
        }
    };

    let tree = Tree::new(DEVICE, cluster);
    let walker = Walker::new(&tree);
    let shared = Arc::new(Mutex::new(Scan { tree, walker, done: false }));
    let scanner = Arc::clone(&shared);
    if let Err(e) = thread::Builder::new().name("scan".into()).stack_size(SCAN_STACK).spawn(move || scan(&scanner)) {
        log!("can't start the scanner: {e}");
    }
    if let Err(e) = frontend(&shared, usage) {
        log!("frontend stopped: {e}");
    }
}

fn scan(shared: &Mutex<Scan>) {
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
    let mut s = lock(shared);
    s.tree.sort_children(Metric::Allocated);
    s.done = true;
    log!(
        "scan done in {} ms: {} nodes, {} folders, {} unreadable, {} bytes on disk",
        started.elapsed().as_millis(),
        s.tree.len(),
        s.walker.dirs_read(),
        s.walker.errors(),
        s.tree.scanned(Metric::Allocated)
    );
}

fn frontend(shared: &Mutex<Scan>, usage: Usage) -> Result<(), String> {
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

    let mut app = App::new(&lock(shared).tree);
    let mut needs_layout = true;
    let mut last_layout = Instant::now();
    let mut was_done = false;
    log!("frontend up");

    'frame: loop {
        for event in events.poll_iter() {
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
            if needs_layout {
                let left = if done { 0 } else { usage.used().saturating_sub(scanned) };
                s.tree.set_unscanned(left);
                app.relayout(&s.tree, usage);
                needs_layout = false;
                last_layout = Instant::now();
            }
            was_done = done;
            match (done, usage.used()) {
                (true, _) => None,
                (false, 0) => Some(0.0),
                (false, used) => Some((scanned as f64 / used as f64).min(1.0)),
            }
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
            canvas.set_draw_color(Color::RGB(0xff, 0x84, 0x00));
            let w = (p * SCREEN_W as f64).round() as u32;
            if w > 0 {
                canvas.fill_rect(SdlRect::new(0, SCREEN_H as i32 - 4, w, 4))?;
            }
        }
        canvas.present();
    }
    Ok(())
}

fn map_button(b: Pad) -> Option<Button> {
    Some(match b {
        Pad::DPadUp => Button::Up,
        Pad::DPadDown => Button::Down,
        Pad::DPadLeft => Button::Left,
        Pad::DPadRight => Button::Right,
        Pad::A => Button::Open,
        Pad::B => Button::Back,
        _ => return None,
    })
}
