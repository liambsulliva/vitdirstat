//! A thread that samples the buttons every few milliseconds, so presses
//! shorter than a slow frame still reach the app (see `crate::input`).

use std::mem::MaybeUninit;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use sdl2::controller::Button as Pad;
use sdl2::event::Event;
use vitasdk_sys::{SceCtrlData, sceCtrlPeekBufferPositive2, sceKernelChangeThreadPriority, sceKernelGetThreadCurrentPriority};

use crate::input::{Edge, Sampler};
use crate::log::log;

/// About a quarter of the shortest press a person makes, while buttons
/// are in use.
const BUSY_EVERY: Duration = Duration::from_millis(4);
/// After [`QUIET_AFTER`] with no change and nothing held: one sample a
/// frame, which still sees two samples of a 35 ms tap and lets the CPU
/// sleep between them.
const IDLE_EVERY: Duration = Duration::from_millis(16);
const QUIET_AFTER: Duration = Duration::from_secs(2);
/// How far above its starting priority the pad thread runs (a lower number
/// is a higher priority; 64 is the highest a user thread may have).
const PRIORITY_LIFT: i32 = 32;
const HIGHEST_USER_PRIORITY: i32 = 64;

pub struct PadReader {
    edges: Arc<Mutex<Vec<Edge>>>,
}

impl PadReader {
    pub fn start() -> PadReader {
        let edges = Arc::new(Mutex::new(Vec::new()));
        let out = Arc::clone(&edges);
        let spawned = thread::Builder::new().name("pad".into()).stack_size(16 * 1024).spawn(move || {
            raise_priority();
            let mut sampler = Sampler::default();
            let mut found = Vec::new();
            let mut last_change = std::time::Instant::now();
            loop {
                let mut data = MaybeUninit::<SceCtrlData>::zeroed();
                // SAFETY: data is a writable SceCtrlData; one sample of port 0, the
                // call and port SDL itself reads.
                let n = unsafe { sceCtrlPeekBufferPositive2(0, data.as_mut_ptr(), 1) };
                if n > 0 {
                    // SAFETY: the call filled the sample.
                    let buttons = unsafe { data.assume_init_ref() }.buttons;
                    // SAFETY: SDL's tick counter may be read from any thread.
                    let at = unsafe { sdl2::sys::SDL_GetTicks() };
                    sampler.sample(buttons, at, &mut found);
                    if !found.is_empty() {
                        last_change = std::time::Instant::now();
                        out.lock().unwrap_or_else(|e| e.into_inner()).append(&mut found);
                    }
                }
                let busy = sampler.held() != 0 || last_change.elapsed() < QUIET_AFTER;
                thread::sleep(if busy { BUSY_EVERY } else { IDLE_EVERY });
            }
        });
        if let Err(e) = spawned {
            log!("can't start the pad thread: {e}");
        }
        PadReader { edges }
    }

    /// The presses and releases since the last call, oldest first, as the
    /// SDL events the frame loop already handles.
    pub fn take(&self) -> Vec<Event> {
        let edges = std::mem::take(&mut *self.edges.lock().unwrap_or_else(|e| e.into_inner()));
        edges.into_iter().filter_map(to_event).collect()
    }
}

/// The Vita doesn't share a core between threads of equal priority: one
/// runs until it blocks. While the main thread rasterizes a large glyph
/// or lays out a slow frame, a pad thread at its priority waits, and a
/// short press can begin and end in that wait. Above the main thread it
/// always gets its sample; it needs only microseconds of each 4 ms.
fn raise_priority() {
    // SAFETY: plain calls on the current thread (id 0).
    let before = unsafe { sceKernelGetThreadCurrentPriority() };
    if before < 0 {
        log!("pad thread priority unknown ({:#010x})", before as u32);
        return;
    }
    let wanted = (before - PRIORITY_LIFT).max(HIGHEST_USER_PRIORITY);
    // SAFETY: as above.
    let r = unsafe { sceKernelChangeThreadPriority(0, wanted) };
    log!("pad thread priority {before} -> {wanted} ({:#010x})", r as u32);
}

fn to_event(e: Edge) -> Option<Event> {
    let button = match e.bit {
        0x0010 => Pad::DPadUp,
        0x0040 => Pad::DPadDown,
        0x0080 => Pad::DPadLeft,
        0x0020 => Pad::DPadRight,
        0x4000 => Pad::A,
        0x2000 => Pad::B,
        0x1000 => Pad::Y,
        0x8000 => Pad::X,
        0x0008 => Pad::Start,
        0x0001 => Pad::Back,
        0x0100 | 0x0400 => Pad::LeftShoulder,
        0x0200 | 0x0800 => Pad::RightShoulder,
        _ => return None,
    };
    Some(if e.down {
        Event::ControllerButtonDown { timestamp: e.at, which: 0, button }
    } else {
        Event::ControllerButtonUp { timestamp: e.at, which: 0, button }
    })
}

/// SDL's own button events, which the pad thread replaces.
pub fn is_sdl_button(event: &Event) -> bool {
    matches!(
        event,
        Event::ControllerButtonDown { .. }
            | Event::ControllerButtonUp { .. }
            | Event::JoyButtonDown { .. }
            | Event::JoyButtonUp { .. }
    )
}
