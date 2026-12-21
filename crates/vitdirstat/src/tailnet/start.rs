//! Starts Tailvita-MCP's service without opening its bubble, by the numbered
//! steps in tailvita-mcp's `tailnet/API.md`. The file names and their order
//! are part of API version 2.

use std::io::Write;
use std::time::Duration;

use super::{Client, Error, State};

/// Unfinished starts in a row after which one start does nothing, the guard
/// against a start that restarts the Vita.
const MAX_ATTEMPTS: u64 = 3;
const MODULE: &str = "tailnet_shell.suprx";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartError {
    Failed,
    /// SceShell still has an older module, so the Vita has to restart first.
    NeedsRestart,
    /// The module knows no hook for this firmware.
    Unsupported,
    Cancelled,
}

pub struct Starter<'a> {
    pub client: &'a Client,
    /// `ux0:data/tailnet-listener`.
    pub dir: &'a str,
    /// Tailvita-MCP's app folder, which holds the module.
    pub app_dir: &'a str,
    /// Loads the module at a path into SceShell.
    pub load: &'a dyn Fn(&str),
    /// How long the service gets to answer, and how often it's asked.
    pub wait: Duration,
    pub poll: Duration,
}

impl Starter<'_> {
    fn path(&self, name: &str) -> String {
        format!("{}/{name}", self.dir)
    }

    /// Returns once the service answers. `is_cancelled` is only asked before
    /// anything is loaded: once SceShell starts the service, this app has to
    /// stay open until it's up.
    pub fn run(&self, is_cancelled: &dyn Fn() -> bool) -> Result<State, StartError> {
        match self.client.state() {
            Ok(state) => return Ok(state),
            Err(Error::NotRunning) => {}
            // an older service is running, which the caller updates first
            Err(Error::Status(_)) => return Err(StartError::Failed),
        }
        if is_cancelled() {
            return Err(StartError::Cancelled);
        }
        let _ = std::fs::create_dir_all(self.dir);
        // the person's own way to keep SceShell untouched, which no start works without
        if std::fs::metadata(self.path("no-shell-module")).is_ok() {
            return Err(StartError::Failed);
        }
        let attempts = self.path("open-attempts");
        if std::fs::read(&attempts).map_or(0, |b| b.len() as u64) >= MAX_ATTEMPTS {
            let _ = std::fs::remove_file(&attempts);
            return Err(StartError::Failed);
        }
        let counted = std::fs::OpenOptions::new().create(true).append(true).open(&attempts).and_then(|mut f| f.write_all(b"x"));
        // without the count nothing guards against a start that restarts the Vita
        counted.map_err(|_| StartError::Failed)?;
        for name in ["stop", "start-now", "shell-ready"] {
            let _ = std::fs::remove_file(self.path(name));
        }
        let module = self.path(MODULE);
        std::fs::read(format!("{}/{MODULE}", self.app_dir)).and_then(|m| std::fs::write(&module, m)).map_err(|_| StartError::Failed)?;
        (self.load)(&module);
        match std::fs::read_to_string(self.path("shell-ready")).map(|t| t.trim().to_string()) {
            Err(_) => return Err(StartError::Failed),
            Ok(t) if t.is_empty() || t == "unsupported" => {
                let _ = std::fs::remove_file(&attempts);
                return Err(if t.is_empty() { StartError::NeedsRestart } else { StartError::Unsupported });
            }
            Ok(_) => {}
        }
        for name in ["keepalive", "start-now"] {
            std::fs::write(self.path(name), b"").map_err(|_| StartError::Failed)?;
        }
        let started = std::time::Instant::now();
        while started.elapsed() < self.wait {
            if let Ok(state) = self.client.state() {
                return Ok(state);
            }
            std::thread::sleep(self.poll);
        }
        Err(StartError::Failed)
    }
}

#[cfg(test)]
mod tests {
    use super::super::mock::{Mock, V2};
    use super::*;

    struct Rig {
        m: Mock,
        dir: String,
        app: String,
    }

    fn rig() -> Rig {
        let m = Mock::start(None);
        m.state.lock().unwrap().v2 = Some(V2 { link: "up", step: "none", ..V2::default() });
        let at = |n: &str| m.dir.join(n).to_string_lossy().into_owned();
        let (dir, app) = (at("listener"), at("app"));
        std::fs::create_dir_all(&app).unwrap();
        std::fs::write(format!("{app}/{MODULE}"), b"module").unwrap();
        Rig { m, dir, app }
    }

    impl Rig {
        /// Runs a start whose module writes `ready`, and whose service comes
        /// up with it when `up`.
        fn start(&self, ready: Option<&str>, up: bool) -> Result<State, StartError> {
            let load = |path: &str| {
                assert_eq!(std::fs::read(path).unwrap(), b"module");
                if let Some(text) = ready {
                    std::fs::write(format!("{}/shell-ready", self.dir), text).unwrap();
                }
                if up {
                    self.serve();
                }
            };
            let (wait, poll) = (Duration::from_millis(300), Duration::from_millis(20));
            Starter { client: &self.m.client, dir: &self.dir, app_dir: &self.app, load: &load, wait, poll }.run(&|| false)
        }

        fn serve(&self) {
            std::fs::write(self.m.dir.join("daemon-token"), "t").unwrap();
            std::fs::write(&self.m.client.token_path, "t").unwrap();
        }

        fn has(&self, name: &str) -> bool {
            std::fs::metadata(format!("{}/{name}", self.dir)).is_ok()
        }
    }

    #[test]
    fn starts_and_waits_for_the_answer() {
        let r = rig();
        std::fs::create_dir_all(&r.dir).unwrap();
        std::fs::write(format!("{}/stop", r.dir), "").unwrap();
        assert!(r.start(Some("2"), true).is_ok());
        assert!(r.has("keepalive") && r.has("start-now") && !r.has("stop"));
    }

    #[test]
    fn a_running_service_is_left_alone() {
        let r = rig();
        r.serve();
        assert!(r.start(None, false).is_ok());
        assert!(!r.has("open-attempts"));
    }

    #[test]
    fn an_old_module_or_an_unknown_firmware_starts_nothing() {
        for (ready, want) in [("", StartError::NeedsRestart), ("unsupported", StartError::Unsupported)] {
            let r = rig();
            assert_eq!(r.start(Some(ready), false), Err(want));
            assert!(!r.has("keepalive") && !r.has("open-attempts"), "{ready:?}");
        }
        let r = rig();
        assert_eq!(r.start(None, false), Err(StartError::Failed));
        assert!(!r.has("keepalive") && r.has("open-attempts"));
    }

    #[test]
    fn three_starts_without_a_service_skip_the_next_one() {
        let r = rig();
        for _ in 0..3 {
            assert_eq!(r.start(Some("2"), false), Err(StartError::Failed));
        }
        let load = |_: &str| panic!("loaded the module again");
        let s = Starter { client: &r.m.client, dir: &r.dir, app_dir: &r.app, load: &load, wait: Duration::ZERO, poll: Duration::ZERO };
        assert_eq!(s.run(&|| false), Err(StartError::Failed));
        assert!(r.start(Some("2"), true).is_ok(), "the one after that tries again");
    }

    #[test]
    fn an_older_service_is_not_started_over() {
        let r = rig();
        r.serve();
        r.m.state.lock().unwrap().v2 = None;
        assert_eq!(r.start(Some("2"), true), Err(StartError::Failed));
        assert!(!r.has("open-attempts"));
    }
}
