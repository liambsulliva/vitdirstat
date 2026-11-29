//! Writes that wait for USB mode to end. While the computer has the
//! device that holds the app's log or settings, log lines and saves
//! collect here and go out, in order, once the device is mounted again.

use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard};

use super::lock;

type Write = Box<dyn FnOnce() + Send>;

struct State {
    /// The device whose writes are held.
    device: Option<String>,
    /// Saves by path, oldest first; a newer save of a path replaces the
    /// older one.
    saves: VecDeque<(String, Write)>,
}

static STATE: Mutex<State> = Mutex::new(State { device: None, saves: VecDeque::new() });

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Runs `write` now, or keeps it until USB mode hands back the device of
/// `path`. For files that must not be lost, such as settings; cache saves
/// are dropped instead (see [`lock::check`]).
pub fn save(path: &str, write: impl FnOnce() + Send + 'static) {
    let mut s = state();
    let held = s.device.is_some() && lock::device_of(path) == s.device;
    if !held {
        drop(s);
        write();
        return;
    }
    s.saves.retain(|(p, _)| p != path);
    s.saves.push_back((path.to_string(), Box::new(write)));
}

/// Starts holding writes for `device`, and the log's lines if the log is
/// there.
pub(crate) fn hold(device: &str) {
    state().device = Some(device.to_string());
    crate::log::hold(device);
}

/// Writes out everything held, then lets writes through again.
pub(crate) fn release() {
    let saves = {
        let mut s = state();
        s.device = None;
        std::mem::take(&mut s.saves)
    };
    crate::log::release();
    for (_, write) in saves {
        write();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn serial() -> MutexGuard<'static, ()> {
        lock::TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn recorder() -> (Arc<Mutex<Vec<String>>>, impl Fn(&str) -> Box<dyn FnOnce() + Send>) {
        let out = Arc::new(Mutex::new(Vec::new()));
        let o = Arc::clone(&out);
        (out, move |s: &str| {
            let (o, s) = (Arc::clone(&o), s.to_string());
            Box::new(move || o.lock().unwrap().push(s)) as Box<dyn FnOnce() + Send>
        })
    }

    #[test]
    fn saves_go_through_while_nothing_is_held() {
        let _s = serial();
        let (out, w) = recorder();
        save("ux0:data/VitDirStat/settings.bin", w("a"));
        assert_eq!(*out.lock().unwrap(), ["a"]);
    }

    #[test]
    fn held_saves_wait_keep_the_newest_per_path_and_run_in_order() {
        let _s = serial();
        let (out, w) = recorder();
        hold("ux0");
        save("ux0:data/VitDirStat/settings.bin", w("old"));
        save("ux0:data/VitDirStat/rules.bin", w("rules"));
        save("uma0:other", w("uma0 now"));
        save("ux0:data/VitDirStat/settings.bin", w("new"));
        assert_eq!(*out.lock().unwrap(), ["uma0 now"]);
        release();
        assert_eq!(*out.lock().unwrap(), ["uma0 now", "rules", "new"]);
        save("ux0:data/VitDirStat/settings.bin", w("after"));
        assert_eq!(out.lock().unwrap().last().unwrap(), "after");
    }
}
