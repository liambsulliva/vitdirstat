//! A backend that loads no module, leaves Sony's USB driver alone and
//! mounts nothing, for the device tests. It shows the same steps, timings
//! and failures as the real one. Starts cycle through the outcomes in a
//! fixed order, so a test knows which one it gets: the first start goes
//! through, then the module fails, then the unmount, then no computer
//! answers, then it starts over.
//!
//! Stopping the scan is real, since the scan is the app's own. Closing the
//! Tailnet Daemon and other apps is only shown. The log and settings keep
//! writing, since the device never leaves the Vita.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use super::session::{Backend, Failure};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Connects,
    ModuleFails,
    UnmountFails,
    NoComputer,
}

/// What a stub build says wherever USB mode shows, since its steps and
/// "USB connected!" would otherwise look like the real thing.
pub const NOTE: &str = "In this test build, the computer won't see the card.";

const CYCLE: [Outcome; 4] = [Outcome::Connects, Outcome::ModuleFails, Outcome::UnmountFails, Outcome::NoComputer];
static STARTS: AtomicUsize = AtomicUsize::new(0);

/// The outcome of the next start.
pub fn next_outcome() -> Outcome {
    CYCLE[STARTS.fetch_add(1, Ordering::Relaxed) % CYCLE.len()]
}

pub struct Stub {
    outcome: Outcome,
    scan_running: Box<dyn FnMut(&str) -> bool + Send>,
    tailnet_running: Box<dyn FnMut() -> bool + Send>,
    tailnet_closed: bool,
    exposed_at: Option<Instant>,
    /// How long the computer takes to answer once the device is exposed.
    connect_after: Duration,
    /// Each step's own time; the host tests set it to zero.
    pace: f32,
}

impl Stub {
    pub fn new(
        outcome: Outcome,
        scan_running: impl FnMut(&str) -> bool + Send + 'static,
        tailnet_running: impl FnMut() -> bool + Send + 'static,
    ) -> Stub {
        Stub {
            outcome,
            scan_running: Box::new(scan_running),
            tailnet_running: Box::new(tailnet_running),
            tailnet_closed: false,
            exposed_at: None,
            connect_after: Duration::from_millis(1200),
            pace: 1.0,
        }
    }

    fn take(&self, ms: u64) {
        std::thread::sleep(Duration::from_millis(ms).mul_f32(self.pace));
    }
}

impl Backend for Stub {
    fn scan_running(&mut self, device: &str) -> bool {
        (self.scan_running)(device)
    }

    fn tailnet_running(&mut self) -> bool {
        !self.tailnet_closed && (self.tailnet_running)()
    }

    fn close_tailnet(&mut self) -> Result<(), Failure> {
        self.take(500);
        self.tailnet_closed = true;
        Ok(())
    }

    fn close_apps(&mut self) {}

    fn load_module(&mut self) -> Result<(), Failure> {
        self.take(400);
        if self.outcome == Outcome::ModuleFails { Err(Failure::ModuleMissing) } else { Ok(()) }
    }

    fn unload_module(&mut self) {}

    fn find_card(&mut self, _device: &str) -> Result<(), Failure> {
        Ok(())
    }

    fn card_free(&mut self) -> Result<(), Failure> {
        Ok(())
    }

    fn stop_mtp(&mut self) -> Result<(), Failure> {
        self.take(300);
        Ok(())
    }

    fn start_mtp(&mut self) {}

    fn unmount(&mut self, _device: &str) -> Result<(), Failure> {
        self.take(500);
        if self.outcome == Outcome::UnmountFails { Err(Failure::FileOpen) } else { Ok(()) }
    }

    fn mount(&mut self, _device: &str) -> Result<(), Failure> {
        Ok(())
    }

    // The device tests keep the PS button: the stub hands nothing over, so
    // leaving the app strands nothing.
    fn lock_shell(&mut self) {}

    fn unlock_shell(&mut self) {}

    fn expose(&mut self, _device: &str) -> Result<(), Failure> {
        self.exposed_at = Some(Instant::now());
        Ok(())
    }

    fn unexpose(&mut self) {
        self.exposed_at = None;
    }

    fn computer_connected(&mut self) -> bool {
        self.outcome != Outcome::NoComputer && self.exposed_at.is_some_and(|t| t.elapsed() >= self.connect_after.mul_f32(self.pace))
    }

    fn cable_connected(&mut self) -> bool {
        true
    }

    fn sleep(&mut self, d: Duration) {
        std::thread::sleep(d.mul_f32(self.pace));
    }

    fn hands_over(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usb::lock;
    use crate::usb::session::{Phase, Shared, run};
    use std::sync::{Arc, MutexGuard};

    fn serial() -> MutexGuard<'static, ()> {
        lock::TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn quick(outcome: Outcome) -> Stub {
        let mut s = Stub::new(outcome, |_| false, || false);
        s.pace = 0.0;
        s
    }

    #[test]
    fn starts_cycle_through_the_outcomes() {
        let first = STARTS.load(Ordering::Relaxed);
        let seen: Vec<Outcome> = (0..5).map(|_| next_outcome()).collect();
        let i = first % 4;
        assert_eq!(seen[0], CYCLE[i]);
        assert_eq!(seen[4], seen[0]);
    }

    #[test]
    fn each_outcome_ends_the_way_the_real_failure_would() {
        let _s = serial();
        let expect = [
            (Outcome::ModuleFails, "The USB module is missing, so reinstall VitDirStat."),
            (Outcome::UnmountFails, "Another app has a file open."),
            (Outcome::NoComputer, "No computer answered, so check the cable."),
        ];
        for (outcome, reason) in expect {
            let shared = Shared::default();
            run("ux0", &mut quick(outcome), &shared);
            assert_eq!(shared.view().unwrap().phase, Phase::Failed(reason.into()));
        }
    }

    #[test]
    fn a_good_start_connects_and_stops_on_request() {
        let _s = serial();
        let shared = Arc::new(Shared::default());
        let s2 = Arc::clone(&shared);
        let t = std::thread::spawn(move || run("ux0", &mut quick(Outcome::Connects), &s2));
        let deadline = Instant::now() + Duration::from_secs(5);
        while shared.view().map(|v| v.phase) != Some(Phase::Connected) {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(lock::is_on_usb("ux0:"));
        shared.request_stop();
        t.join().unwrap();
        assert!(!lock::is_on_usb("ux0:"));
        assert!(shared.take_ending().is_some());
    }

    #[test]
    fn tailnet_shows_its_line_once_then_counts_as_closed() {
        let mut s = Stub::new(Outcome::Connects, |_| false, || true);
        s.pace = 0.0;
        assert!(s.tailnet_running());
        s.close_tailnet().unwrap();
        assert!(!s.tailnet_running());
    }
}
