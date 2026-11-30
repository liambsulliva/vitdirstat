//! Which device the computer has over USB. Everything that reads or writes
//! storage asks here first: scans, cache saves, exports, file operations,
//! the destination picker, param.sfo and the FTP server.
//!
//! - [`check`] answers once: `Err` while USB mode starts, runs or stops on
//!   the path's device. Its message is the line to show the user.
//! - [`hold`] is for work that keeps a file open. While a [`Hold`] lives,
//!   USB mode can't take that device: starting it waits for every hold to
//!   drop, then fails with "A file is still open." if one stays.
//!
//! The state is process-wide, so the FTP thread and the UI thread see the
//! same answer.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// The reason an action can't touch a device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Blocked {
    /// The device name without its colon, such as `ux0`.
    pub device: String,
}

impl fmt::Display for Blocked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if state().stranded.as_deref() == Some(self.device.as_str()) {
            return write!(f, "{} couldn't be mounted again, so restart the Vita.", self.device);
        }
        write!(f, "{} is connected over USB.", self.device)
    }
}

impl std::error::Error for Blocked {}

#[derive(Default)]
struct State {
    /// The device USB mode has, from the start of its first step until it
    /// is mounted again.
    claimed: Option<String>,
    /// Open holds per device.
    holds: BTreeMap<String, usize>,
    /// USB mode ended but couldn't mount the device again, so it stays
    /// claimed until the Vita restarts.
    stranded: Option<String>,
}

static STATE: Mutex<State> = Mutex::new(State { claimed: None, holds: BTreeMap::new(), stranded: None });
static RELEASED: Condvar = Condvar::new();

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// The device part of a path, lower case and without its colon:
/// `ux0:data/x` and `UX0:` give `ux0`. A path with no device gives `None`.
pub fn device_of(path: &str) -> Option<String> {
    let (device, _) = path.split_once(':')?;
    (!device.is_empty() && !device.contains('/')).then(|| device.to_ascii_lowercase())
}

/// The device USB mode has, if any.
pub fn device() -> Option<String> {
    state().claimed.clone()
}

/// Whether the computer has, or is being handed, the device of `path`.
pub fn is_on_usb(path: &str) -> bool {
    check(path).is_err()
}

/// `Err` while USB mode has the device of `path`. Paths with no device
/// pass.
pub fn check(path: &str) -> Result<(), Blocked> {
    let s = state();
    check_in(&s, path)
}

fn check_in(s: &State, path: &str) -> Result<(), Blocked> {
    match (&s.claimed, device_of(path)) {
        (Some(c), Some(d)) if *c == d => Err(Blocked { device: d }),
        _ => Ok(()),
    }
}

/// Keeps USB mode off the device of `path` until the hold drops. Fails
/// the same way [`check`] does.
pub fn hold(path: &str) -> Result<Hold, Blocked> {
    let mut s = state();
    check_in(&s, path)?;
    let device = device_of(path);
    if let Some(d) = &device {
        *s.holds.entry(d.clone()).or_default() += 1;
    }
    Ok(Hold { device })
}

/// See [`hold`].
#[must_use = "the device is only held while this lives"]
#[derive(Debug)]
pub struct Hold {
    device: Option<String>,
}

impl Drop for Hold {
    fn drop(&mut self) {
        let Some(d) = self.device.take() else { return };
        let mut s = state();
        if let Some(n) = s.holds.get_mut(&d) {
            *n -= 1;
            if *n == 0 {
                s.holds.remove(&d);
            }
        }
        drop(s);
        RELEASED.notify_all();
    }
}

/// Why USB mode couldn't take a device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClaimError {
    /// USB mode already has a device.
    Taken,
    /// Holds stayed open past the wait.
    Busy,
}

/// USB mode's own claim on a device. New holds and checks fail from the
/// moment it's made; dropping it gives the device back.
#[derive(Debug)]
pub struct Claim {
    device: String,
}

impl Claim {
    pub fn device(&self) -> &str {
        &self.device
    }
}

impl Claim {
    /// Keeps the device claimed for the rest of the run: it couldn't be
    /// mounted again, so nothing may touch it until the Vita restarts.
    pub fn strand(self) {
        let mut s = state();
        s.stranded = Some(self.device.clone());
        drop(s);
        std::mem::forget(self);
    }
}

/// Clears a stranded device between host tests, which share the state.
#[cfg(test)]
pub(crate) fn unstrand() {
    let mut s = state();
    if let Some(d) = s.stranded.take() {
        if s.claimed.as_deref() == Some(d.as_str()) {
            s.claimed = None;
        }
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        let mut s = state();
        if s.claimed.as_deref() == Some(self.device.as_str()) {
            s.claimed = None;
        }
    }
}

/// Claims `device` at once, so nothing new opens a file there, without
/// waiting for the holds already open. [`Claim::drain`] waits for those.
pub(crate) fn claim(device: &str) -> Result<Claim, ClaimError> {
    let device = device.trim_end_matches(':').to_ascii_lowercase();
    let mut s = state();
    if s.claimed.is_some() {
        return Err(ClaimError::Taken);
    }
    s.claimed = Some(device.clone());
    Ok(Claim { device })
}

impl Claim {
    /// Waits up to `wait` for every hold on the device to drop.
    pub(crate) fn drain(&self, wait: Duration) -> Result<(), ClaimError> {
        let deadline = Instant::now() + wait;
        let mut s = state();
        while s.holds.get(&self.device).is_some_and(|&n| n > 0) {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(ClaimError::Busy);
            }
            s = RELEASED.wait_timeout(s, left).unwrap_or_else(|e| e.into_inner()).0;
        }
        Ok(())
    }
}

#[cfg(test)]
pub(crate) static TEST_SERIAL: Mutex<()> = Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    fn serial() -> MutexGuard<'static, ()> {
        TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner())
    }

    #[test]
    fn devices_come_from_the_text_before_the_colon() {
        assert_eq!(device_of("ux0:data/VitDirStat/log.txt").as_deref(), Some("ux0"));
        assert_eq!(device_of("UMA0:").as_deref(), Some("uma0"));
        assert_eq!(device_of("ux0:/app").as_deref(), Some("ux0"));
        assert_eq!(device_of("relative/path"), None);
        assert_eq!(device_of("a/b:c"), None);
        assert_eq!(device_of(":x"), None);
    }

    #[test]
    fn nothing_is_blocked_without_a_claim() {
        let _s = serial();
        assert_eq!(device(), None);
        assert!(check("ux0:data").is_ok());
        assert!(!is_on_usb("ux0:"));
    }

    #[test]
    fn a_claim_blocks_only_its_device() {
        let _s = serial();
        let c = claim("ux0:").unwrap();
        assert_eq!(c.device(), "ux0");
        assert_eq!(device().as_deref(), Some("ux0"));
        let e = check("ux0:data/x").unwrap_err();
        assert_eq!(e.to_string(), "ux0 is connected over USB.");
        assert!(check("uma0:x").is_ok());
        assert!(check("no device").is_ok());
        assert!(hold("ux0:x").is_err());
        assert!(hold("uma0:x").is_ok());
        assert_eq!(claim("uma0").unwrap_err(), ClaimError::Taken);
        drop(c);
        assert!(check("ux0:data/x").is_ok());
    }

    #[test]
    fn drain_waits_for_holds_to_drop() {
        let _s = serial();
        let h = hold("ux0:data/a").unwrap();
        let c = claim("ux0").unwrap();
        let dropped = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&dropped);
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            flag.store(true, Ordering::SeqCst);
            drop(h);
        });
        c.drain(Duration::from_secs(5)).unwrap();
        assert!(dropped.load(Ordering::SeqCst));
        t.join().unwrap();
    }

    #[test]
    fn drain_gives_up_on_a_hold_that_stays() {
        let _s = serial();
        let h = hold("ux0:data/a").unwrap();
        let c = claim("ux0").unwrap();
        let started = Instant::now();
        assert_eq!(c.drain(Duration::from_millis(60)), Err(ClaimError::Busy));
        assert!(started.elapsed() >= Duration::from_millis(60));
        drop(c);
        drop(h);
        assert!(state().holds.is_empty());
    }

    #[test]
    fn holds_on_other_devices_dont_delay_a_drain() {
        let _s = serial();
        let _h = hold("uma0:x").unwrap();
        let c = claim("ux0").unwrap();
        c.drain(Duration::ZERO).unwrap();
    }
}
