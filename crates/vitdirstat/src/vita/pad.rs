//! A thread that samples the buttons every few milliseconds, so presses
//! shorter than a slow frame still reach the app (see `crate::input`).

use std::mem::MaybeUninit;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use sdl2::controller::Button as Pad;
use sdl2::event::Event;
use vitasdk_sys::{SceCtrlData, sceCtrlPeekBufferPositive2};

use crate::input::{Edge, Sampler};
use crate::log::log;

/// About a quarter of the shortest press a person makes.
const EVERY: Duration = Duration::from_millis(4);

pub struct PadReader {
    edges: Arc<Mutex<Vec<Edge>>>,
}

impl PadReader {
    pub fn start() -> PadReader {
        let edges = Arc::new(Mutex::new(Vec::new()));
        let out = Arc::clone(&edges);
        let spawned = thread::Builder::new().name("pad".into()).stack_size(16 * 1024).spawn(move || {
            let mut sampler = Sampler::default();
            let mut found = Vec::new();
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
                        out.lock().unwrap_or_else(|e| e.into_inner()).append(&mut found);
                    }
                }
                thread::sleep(EVERY);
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
