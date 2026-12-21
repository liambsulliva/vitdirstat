//! The jobs behind the Tailvita MCP screens: find, download, install, start,
//! sign in, share, set up VitaCompanion, sign out and remove. They run one
//! after another on one thread, and what they have to say comes back as
//! [`Event`]s that the screens in `app/tailnet.rs` show.

use std::io::{self, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::https::{Fetch, FetchError};
use super::release::{self, Installed, Release, ReleaseError};
use super::start::{StartError, Starter};
use super::{Client, Error, Install, Link, State};
use crate::log::log;

/// TLS and the promoter need more than the app's other threads.
const STACK: usize = 512 * 1024;
/// The id of a job no screen waits for, such as the check at launch.
pub const BACKGROUND: u64 = 0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Job {
    /// Finds the release to install.
    Look,
    /// Installs `release`, then opens the tailnet when `open` says so or
    /// when sharing was on.
    Install { release: Release, open: bool },
    /// Starts the service and signs in, up to a working tailnet.
    Open,
    Share(bool),
    /// Finds where VitaCompanion setup is: running, ready to restart, or
    /// not begun.
    Setup,
    /// Has the service install VitaCompanion, and follows its steps.
    InstallCompanion,
    CheckRestart,
    /// Notes the restart on the card.
    Restart,
    EndSetup,
    SignOut,
    Remove,
    /// Looks for a newer release than the installed one, at launch.
    Check,
    /// Continues a VitaCompanion setup that an earlier launch began.
    Resume,
    /// The service may end once nothing else needs it.
    Leave,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Found(Release),
    Downloading(u64),
    Installing,
    Installed,
    Starting,
    /// The service answered, so only Tailscale is left.
    Connecting,
    /// The sign-in link to show.
    SignIn(String),
    Ready,
    Updated,
    Failed { title: &'static str, reason: String },
    Shared(bool),
    /// The "Connect a computer" page's address.
    Page(String),
    /// The warning before VitaCompanion is installed.
    AskInstall,
    /// The installed Tailvita MCP is too old to install VitaCompanion.
    UpdateForCompanion,
    /// Where the VitaCompanion install is.
    Companion(Install),
    AskShare,
    /// VitaCompanion didn't start, with the failed check as the reason.
    SetupAgain(Option<&'static str>),
    AskRestart,
    RestartNow,
    Removed,
    /// A newer release than the installed one.
    Newer(Release),
    Say(&'static str),
}

pub const FILES_MISSING: &str = "VitaCompanion's two files are missing from ur0:tai.";
pub const CONFIG_MISSING: &str = "The taiHEN config doesn't load VitaCompanion yet.";
const NO_DOWNLOAD: &str = "Tailvita MCP didn't download";
const NO_INSTALL: &str = "Tailvita MCP didn't install";
const NO_START: &str = "Tailvita MCP didn't start";
const NO_CONNECTION: &str = "Tailscale didn't connect";
const NO_REMOVAL: &str = "Tailvita MCP wasn't removed";
pub const NO_COMPANION: &str = "VitaCompanion didn't install";

/// What only the Vita can do.
pub trait Platform: Send {
    /// Loads a module into SceShell.
    fn load_module(&self, path: &str);
    fn is_service_running(&self) -> bool;
    fn install(&self, vpk: &str) -> Result<(), String>;
    fn uninstall(&self) -> Result<(), String>;
    /// Keeps the person from closing the app, which can restart the Vita
    /// while the service starts.
    fn stay_open(&self, on: bool);
}

#[derive(Clone)]
pub struct Paths {
    /// The service's own folder.
    pub service: String,
    /// Tailvita MCP's app folder.
    pub app: String,
    /// Where the download goes, and nothing stays.
    pub vpk: String,
}

impl Default for Paths {
    fn default() -> Paths {
        Paths {
            service: super::SERVICE_DIR.into(),
            app: super::APP_DIR.into(),
            vpk: "ux0:data/VitDirStat/tailvita-mcp.vpk".into(),
        }
    }
}

/// How long the jobs wait for the service and for Tailscale.
#[derive(Clone, Copy)]
pub struct Waits {
    pub poll: Duration,
    pub start: Duration,
    pub stop: Duration,
    pub connect: Duration,
    /// VitaCompanion starts with the Vita, but not at once.
    pub companion: Duration,
}

impl Default for Waits {
    fn default() -> Waits {
        let s = Duration::from_secs;
        Waits { poll: s(1), start: s(30), stop: s(15), connect: s(45), companion: s(10) }
    }
}

pub struct Flow {
    pub client: Client,
    pub fetch: Box<dyn Fetch + Send>,
    pub platform: Box<dyn Platform>,
    pub paths: Paths,
    pub waits: Waits,
}

/// Why a job ended early. A cancelled job says nothing.
enum Stop {
    Cancelled,
    Failed(&'static str, String),
    Say(&'static str),
}

type Step<T> = Result<T, Stop>;

impl From<StartError> for Stop {
    fn from(e: StartError) -> Stop {
        match e {
            StartError::Cancelled => Stop::Cancelled,
            StartError::Failed | StartError::NeedsRestart => Stop::Failed(NO_START, "Restart the Vita, then try again.".into()),
            StartError::Unsupported => Stop::Failed(NO_START, "It doesn't know this firmware.".into()),
        }
    }
}

impl From<ReleaseError> for Stop {
    fn from(e: ReleaseError) -> Stop {
        let reason = match e {
            ReleaseError::Fetch(FetchError::Cancelled) => return Stop::Cancelled,
            ReleaseError::Fetch(FetchError::NoAnswer) => "GitHub didn't answer.",
            ReleaseError::Fetch(FetchError::Clock) => "The Vita's date and time are wrong.",
            ReleaseError::Fetch(FetchError::Card) => "The file couldn't be saved to ux0.",
            ReleaseError::Fetch(FetchError::TooBig) | ReleaseError::Invalid => "The file arrived damaged.",
            ReleaseError::None => "No release works with this VitDirStat.",
        };
        Stop::Failed(NO_DOWNLOAD, reason.into())
    }
}

impl From<FetchError> for Stop {
    fn from(e: FetchError) -> Stop {
        ReleaseError::Fetch(e).into()
    }
}

/// One job's way to talk back.
struct Talk<'a> {
    id: u64,
    cancel: &'a AtomicBool,
    events: &'a mpsc::Sender<(u64, Event)>,
}

impl Talk<'_> {
    fn say(&self, e: Event) {
        let _ = self.events.send((self.id, e));
    }

    fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Acquire)
    }

    fn check(&self) -> Step<()> {
        if self.is_cancelled() { Err(Stop::Cancelled) } else { Ok(()) }
    }
}

impl Flow {
    fn run(&self, job: Job, talk: &Talk) {
        let quiet = matches!(job, Job::Check | Job::Resume | Job::EndSetup | Job::Leave);
        let result = match job {
            Job::Look => self.look(talk),
            Job::Install { release, open } => self.install(&release, open, talk),
            Job::Open => self.open(talk),
            Job::Share(on) => self.share(on, talk),
            Job::Setup => self.setup(talk),
            Job::InstallCompanion => self.install_companion(talk),
            Job::CheckRestart => self.check_restart(talk),
            Job::Restart => self.restart(talk),
            Job::SignOut => self.sign_out(talk),
            Job::Remove => self.remove(talk),
            Job::Check => self.check(talk),
            Job::Resume => self.resume(talk),
            Job::EndSetup => {
                let _ = self.client.end_setup();
                let _ = self.client.let_go();
                Ok(())
            }
            Job::Leave => {
                let _ = self.client.let_go();
                Ok(())
            }
        };
        let Err(stop) = result else { return };
        let _ = self.client.let_go();
        match stop {
            Stop::Cancelled => log!("tailnet: cancelled"),
            Stop::Failed(title, reason) => {
                log!("tailnet: {title}: {reason}");
                if !quiet {
                    talk.say(Event::Failed { title, reason });
                }
            }
            Stop::Say(line) if quiet => log!("tailnet: {line}"),
            Stop::Say(line) => talk.say(Event::Say(line)),
        }
    }

    fn look(&self, talk: &Talk) -> Step<()> {
        let release = release::newest(self.fetch.as_ref())?;
        talk.check()?;
        talk.say(Event::Found(release));
        Ok(())
    }

    /// Downloads, checks and installs `release`. A download that stops
    /// partway is deleted.
    fn install(&self, release: &Release, open: bool, talk: &Talk) -> Step<()> {
        let held = crate::usb::lock::hold(&self.paths.vpk).map_err(|b| Stop::Failed(NO_DOWNLOAD, b.to_string()))?;
        let done = self.download(release, talk).and_then(|()| {
            talk.say(Event::Installing);
            self.platform.stay_open(true);
            let installed = self.replace();
            self.platform.stay_open(false);
            installed
        });
        let _ = std::fs::remove_file(&self.paths.vpk);
        drop(held);
        let was_needed = done?;
        log!("tailnet: installed {}", release.version);
        talk.say(Event::Installed);
        if open {
            return self.open(talk);
        }
        if was_needed {
            // the service itself stays for as long as sharing is on
            self.start(talk)?;
        }
        talk.say(Event::Updated);
        Ok(())
    }

    fn download(&self, release: &Release, talk: &Talk) -> Step<()> {
        talk.say(Event::Downloading(0));
        let _ = std::fs::remove_file(&self.paths.vpk);
        let mut file = std::fs::File::create(&self.paths.vpk).map_err(|_| FetchError::Card)?;
        let mut hash = ring::digest::Context::new(&ring::digest::SHA256);
        let mut done = 0u64;
        self.fetch.get(&release.url, release.size, &mut |b| {
            if talk.is_cancelled() {
                return Err(FetchError::Cancelled);
            }
            file.write_all(b).map_err(|_| FetchError::Card)?;
            hash.update(b);
            done += b.len() as u64;
            talk.say(Event::Downloading(done));
            Ok(())
        })?;
        file.sync_all().map_err(|_| FetchError::Card)?;
        let sha: String = hash.finish().as_ref().iter().map(|b| format!("{b:02x}")).collect();
        if done != release.size || sha != release.sha256 {
            return Err(ReleaseError::Invalid.into());
        }
        talk.check()
    }

    /// Puts the downloaded package in place of whatever is installed.
    /// Returns whether the service has to run again afterwards.
    fn replace(&self) -> Step<bool> {
        let was_needed = self.stop_service().map_err(|()| Stop::Failed(NO_INSTALL, "The running service didn't stop.".into()))?;
        self.platform.install(&self.paths.vpk).map_err(|why| Stop::Failed(NO_INSTALL, why))?;
        Ok(was_needed)
    }

    /// Ends the service and waits until it's gone. Returns whether sharing
    /// was on, or whether an older build ran, which can't say.
    fn stop_service(&self) -> Result<bool, ()> {
        let needed = match self.client.state() {
            Ok(state) => {
                super::ask_to_stop(&self.client, &self.paths.service);
                state.shared
            }
            Err(Error::NotRunning) if !self.platform.is_service_running() => return Ok(false),
            Err(_) => {
                super::ask_to_stop(&self.client, &self.paths.service);
                true
            }
        };
        let began = Instant::now();
        while began.elapsed() < self.waits.stop {
            if !self.platform.is_service_running() && self.client.state() == Err(Error::NotRunning) {
                return Ok(needed);
            }
            std::thread::sleep(self.waits.poll);
        }
        log!("tailnet: the service didn't stop");
        Err(())
    }

    /// Has the service running and this app counted as its user.
    fn start(&self, talk: &Talk) -> Step<State> {
        if let Ok(state) = self.client.state() {
            let _ = self.client.hold();
            return Ok(state);
        }
        let _held = crate::usb::lock::hold(&self.paths.service).map_err(|b| Stop::Failed(NO_START, b.to_string()))?;
        self.platform.stay_open(true);
        let began = Instant::now();
        let started = Starter {
            client: &self.client,
            dir: &self.paths.service,
            app_dir: &self.paths.app,
            load: &|path| self.platform.load_module(path),
            wait: self.waits.start,
            poll: self.waits.poll,
        }
        .run(&|| talk.is_cancelled());
        self.platform.stay_open(false);
        log!("tailnet: start took {} ms: {:?}", began.elapsed().as_millis(), started.as_ref().map(|_| ()));
        let state = started?;
        let _ = self.client.hold();
        Ok(state)
    }

    fn open(&self, talk: &Talk) -> Step<()> {
        self.connect(talk)?;
        talk.say(Event::Ready);
        Ok(())
    }

    /// Starts the service and waits for the tailnet, through the sign-in
    /// when the Vita needs one.
    fn connect(&self, talk: &Talk) -> Step<()> {
        talk.say(Event::Starting);
        let mut state = self.start(talk)?;
        talk.say(Event::Connecting);
        let mut shown: Option<String> = None;
        let mut waiting = Instant::now();
        loop {
            if talk.is_cancelled() {
                if matches!(state.link, Link::SigningIn { .. }) {
                    let _ = self.client.cancel_login();
                }
                return Err(Stop::Cancelled);
            }
            match &state.link {
                Link::Up => return Ok(()),
                Link::Error(why) => return Err(Stop::Failed(NO_CONNECTION, why.clone())),
                Link::SigningIn { url: Some(url) } => {
                    waiting = Instant::now();
                    if shown.as_ref() != Some(url) {
                        shown = Some(url.clone());
                        talk.say(Event::SignIn(url.clone()));
                    }
                }
                Link::SignedOut { .. } => {
                    let _ = self.client.login();
                }
                Link::SigningIn { url: None } | Link::Connecting | Link::Offline => {
                    if shown.take().is_some() {
                        talk.say(Event::Connecting);
                    }
                }
            }
            if waiting.elapsed() > self.waits.connect {
                if matches!(state.link, Link::SigningIn { .. }) {
                    let _ = self.client.cancel_login();
                }
                return Err(Stop::Failed(NO_CONNECTION, "Tailscale didn't answer.".into()));
            }
            std::thread::sleep(self.waits.poll);
            state = self.client.state().map_err(|_| Stop::Failed(NO_START, "The service stopped.".into()))?;
        }
    }

    fn share(&self, on: bool, talk: &Talk) -> Step<()> {
        let state = self.start(talk)?;
        match self.client.share(on) {
            Ok(()) => {}
            Err(Error::Status(409)) => return Err(Stop::Say("VitaCompanion isn't running.")),
            Err(_) => return Err(Stop::Say("Tailvita MCP didn't answer.")),
        }
        talk.say(Event::Shared(on));
        // the end of VitaCompanion setup, where the page says how to connect
        if on && state.setup.step != "none" {
            if let Some(url) = self.client.begin_setup().ok().and_then(|s| s.url) {
                talk.say(Event::Page(url));
                return Ok(());
            }
        }
        let _ = self.client.let_go();
        Ok(())
    }

    fn setup(&self, talk: &Talk) -> Step<()> {
        let state = self.start(talk)?;
        talk.check()?;
        match &state.setup.install {
            _ if state.companion_running => talk.say(Event::AskShare),
            Some(i) if i.state == "running" => return self.follow(talk),
            _ if state.setup.step == "ready" => talk.say(Event::Companion(ready(&state))),
            _ if !self.can_install_companion() => self.ask_for_update(talk),
            _ => talk.say(Event::AskInstall),
        }
        Ok(())
    }

    fn can_install_companion(&self) -> bool {
        installed_at(&self.paths.app).is_some_and(|i| i.version().is_some_and(release::can_install_companion))
    }

    fn ask_for_update(&self, talk: &Talk) {
        let _ = self.client.let_go();
        talk.say(Event::UpdateForCompanion);
    }

    fn install_companion(&self, talk: &Talk) -> Step<()> {
        let state = self.start(talk)?;
        if !state.companion_running && !self.can_install_companion() {
            self.ask_for_update(talk);
            return Ok(());
        }
        let setup = self.client.install_companion().map_err(|e| match e {
            Error::Status(409) => Stop::Say("Wi-Fi is off."),
            _ => Stop::Say("Tailvita MCP didn't answer."),
        })?;
        if setup.step == "done" {
            talk.say(Event::AskShare);
            return Ok(());
        }
        self.follow(talk)
    }

    /// Shows each step of the install until it waits for the restart, fails
    /// or VitaCompanion runs. Closing the screen leaves the service to finish.
    fn follow(&self, talk: &Talk) -> Step<()> {
        let mut shown: Option<Install> = None;
        let mut changed = Instant::now();
        loop {
            talk.check()?;
            let state = self.client.state().map_err(|_| Stop::Failed(NO_START, "The service stopped.".into()))?;
            if state.companion_running {
                talk.say(Event::AskShare);
                return Ok(());
            }
            let install = state.setup.install.clone().unwrap_or_else(|| ready(&state));
            if shown.as_ref() != Some(&install) {
                changed = Instant::now();
                talk.say(Event::Companion(install.clone()));
                shown = Some(install.clone());
            }
            match install.state.as_str() {
                "running" if changed.elapsed() > self.waits.connect => {
                    return Err(Stop::Failed(NO_COMPANION, "Tailvita MCP didn't answer.".into()));
                }
                "running" => std::thread::sleep(self.waits.poll),
                _ => return Ok(()),
            }
        }
    }

    fn check_restart(&self, talk: &Talk) -> Step<()> {
        let state = self.start(talk)?;
        talk.say(missing(&state).map_or(Event::AskRestart, Event::Say));
        Ok(())
    }

    fn restart(&self, talk: &Talk) -> Step<()> {
        let state = self.start(talk)?;
        talk.say(match self.client.note_restart() {
            Ok(()) => Event::RestartNow,
            Err(_) => Event::Say(missing(&state).unwrap_or("Tailvita MCP didn't answer.")),
        });
        Ok(())
    }

    fn sign_out(&self, talk: &Talk) -> Step<()> {
        let mut state = self.start(talk)?;
        let began = Instant::now();
        // Tailscale has to hear about it, so a fresh start connects first
        while matches!(state.link, Link::Connecting | Link::Offline) && began.elapsed() < self.waits.connect {
            std::thread::sleep(self.waits.poll);
            state = self.client.state().map_err(|_| Stop::Failed(NO_START, "The service stopped.".into()))?;
        }
        let line = if matches!(state.link, Link::SignedOut { .. } | Link::SigningIn { .. }) {
            "The Vita is signed out already."
        } else {
            match self.client.logout() {
                Ok(()) => "Signed out of Tailscale.",
                Err(Error::Status(409)) => "Tailnet offline.",
                Err(_) => "Tailscale didn't confirm it, so the Vita may still be signed in.",
            }
        };
        Err(Stop::Say(line))
    }

    fn remove(&self, talk: &Talk) -> Step<()> {
        let failed = |why: String| Stop::Failed(NO_REMOVAL, why);
        let _held = crate::usb::lock::hold(&self.paths.service).map_err(|b| failed(b.to_string()))?;
        if self.client.share(false).is_err() {
            let sharing = format!("{}/sharing", self.paths.service);
            if std::fs::metadata(&sharing).is_ok() {
                let _ = std::fs::write(&sharing, b"off");
            }
        }
        self.platform.stay_open(true);
        let removed = self
            .stop_service()
            .map_err(|()| "The running service didn't stop.".to_string())
            .and_then(|_| self.platform.uninstall());
        self.platform.stay_open(false);
        removed.map_err(failed)?;
        talk.say(Event::Removed);
        Ok(())
    }

    fn check(&self, talk: &Talk) -> Step<()> {
        let Some(installed) = installed_at(&self.paths.app) else { return Ok(()) };
        if installed.is_too_new() {
            return Ok(());
        }
        let release = release::newest(self.fetch.as_ref())?;
        if installed.version().is_none_or(|v| release::is_newer(&release.version, v)) {
            talk.say(Event::Newer(release));
        }
        Ok(())
    }

    fn resume(&self, talk: &Talk) -> Step<()> {
        let mut state = self.start(talk)?;
        let began = Instant::now();
        while state.setup.step == "restarting" && !state.companion_running && began.elapsed() < self.waits.companion {
            std::thread::sleep(self.waits.poll);
            state = self.client.state().map_err(|_| Stop::Failed(NO_START, "The service stopped.".into()))?;
        }
        match state.setup.step.as_str() {
            "none" => {}
            _ if state.companion_running && state.shared => {}
            _ if state.companion_running => {
                talk.say(Event::AskShare);
                return Ok(());
            }
            "restarting" => {
                talk.say(Event::SetupAgain(missing(&state)));
                return Ok(());
            }
            "ready" => {
                talk.say(Event::Companion(ready(&state)));
                return Ok(());
            }
            _ => {}
        }
        let _ = self.client.let_go();
        Ok(())
    }
}

/// The install as the service reports it, or as steps 1 to 3 done when it
/// only kept the step on the card.
fn ready(state: &State) -> Install {
    state.setup.install.clone().filter(|i| i.state == "ready").unwrap_or_else(|| Install::ready("1.08"))
}

/// The check that keeps VitaCompanion from starting, if one fails.
fn missing(state: &State) -> Option<&'static str> {
    if state.setup.files_missing {
        Some(FILES_MISSING)
    } else if state.setup.config_missing {
        Some(CONFIG_MISSING)
    } else {
        None
    }
}

/// What's installed in `app`, or `None` when nothing is.
pub fn installed_at(app: &str) -> Option<Installed> {
    std::fs::metadata(app).ok()?;
    Some(Installed::read(std::fs::read_to_string(format!("{app}/release.json")).ok().as_deref()))
}

/// The thread the jobs run on.
pub struct Worker {
    jobs: mpsc::Sender<(u64, Job, Arc<AtomicBool>)>,
    events: mpsc::Receiver<(u64, Event)>,
    cancel: Arc<AtomicBool>,
}

impl Worker {
    pub fn start(flow: Flow) -> io::Result<Worker> {
        let (jobs, inbox) = mpsc::channel::<(u64, Job, Arc<AtomicBool>)>();
        let (outbox, events) = mpsc::channel();
        std::thread::Builder::new().name("tailnet".into()).stack_size(STACK).spawn(move || {
            // an interrupted download leaves this behind
            if !crate::usb::lock::is_on_usb(&flow.paths.vpk) {
                let _ = std::fs::remove_file(&flow.paths.vpk);
            }
            for (id, job, cancel) in inbox {
                flow.run(job, &Talk { id, cancel: &cancel, events: &outbox });
            }
        })?;
        Ok(Worker { jobs, events, cancel: Arc::default() })
    }

    /// Queues `job`. A screen's job replaces the one it waited for before.
    pub fn run(&mut self, id: u64, job: Job) {
        let cancel = Arc::new(AtomicBool::new(false));
        if id != BACKGROUND {
            self.cancel();
            self.cancel = Arc::clone(&cancel);
        }
        let _ = self.jobs.send((id, job, cancel));
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Release);
    }

    pub fn take(&self) -> Vec<(u64, Event)> {
        self.events.try_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::super::mock::{Mock, V2};
    use super::super::release::tests::{Fake, entry};
    use super::*;
    use std::sync::Mutex;

    /// The Vita as the jobs see it, over the mock service.
    struct Vita {
        dir: std::path::PathBuf,
        calls: Arc<Mutex<Vec<String>>>,
        install_error: Option<String>,
    }

    impl Vita {
        fn note(&self, s: &str) {
            self.calls.lock().unwrap().push(s.into());
        }
    }

    impl Platform for Vita {
        fn load_module(&self, path: &str) {
            self.note("load");
            let folder = path.rsplit_once('/').unwrap().0;
            std::fs::write(format!("{folder}/shell-ready"), "2").unwrap();
            std::fs::write(self.dir.join("token"), "t").unwrap();
        }
        fn is_service_running(&self) -> bool {
            self.dir.join("token").exists()
        }
        fn install(&self, vpk: &str) -> Result<(), String> {
            self.note(&format!("install {}", std::fs::read_to_string(vpk).unwrap()));
            match &self.install_error {
                Some(why) => Err(why.clone()),
                None => {
                    put_app(&self.dir, "1.10.0", 2);
                    Ok(())
                }
            }
        }
        fn uninstall(&self) -> Result<(), String> {
            self.note("uninstall");
            std::fs::remove_dir_all(self.dir.join("app")).map_err(|e| e.to_string())
        }
        fn stay_open(&self, on: bool) {
            self.note(if on { "lock" } else { "unlock" });
        }
    }

    fn put_app(dir: &std::path::Path, version: &str, api: u32) {
        std::fs::create_dir_all(dir.join("app")).unwrap();
        std::fs::write(dir.join("app/tailnet_shell.suprx"), "module").unwrap();
        std::fs::write(dir.join("app/release.json"), format!("{{\"version\":\"{version}\",\"api\":{api}}}")).unwrap();
    }

    struct Rig {
        m: Mock,
        flow: Flow,
        calls: Arc<Mutex<Vec<String>>>,
        cancel: AtomicBool,
    }

    /// A Vita with nothing installed, and release 1.10.0 on GitHub.
    fn rig(v2: V2) -> Rig {
        let m = Mock::start(Some("t"));
        let _ = std::fs::remove_file(&m.client.token_path);
        m.state.lock().unwrap().v2 = Some(v2);
        let calls = Arc::new(Mutex::new(Vec::new()));
        let at = |n: &str| m.dir.join(n).to_string_lossy().into_owned();
        let paths = Paths { service: at("service"), app: at("app"), vpk: at("download.vpk") };
        std::fs::create_dir_all(&paths.service).unwrap();
        let mut fake = Fake::with(&[vec![entry("v1.10.0", 2, false, false)]]);
        fake.publish("v1.10.0", b"the vpk");
        let ms = Duration::from_millis;
        let waits = Waits { poll: ms(5), start: ms(400), stop: ms(400), connect: ms(400), companion: ms(60) };
        let vita = Vita { dir: m.dir.clone(), calls: Arc::clone(&calls), install_error: None };
        let client = m.client.clone();
        Rig { flow: Flow { client, fetch: Box::new(fake), platform: Box::new(vita), paths, waits }, m, calls, cancel: AtomicBool::new(false) }
    }

    fn v2(link: &'static str) -> V2 {
        V2 { link, step: "none", ..V2::default() }
    }

    impl Rig {
        fn installed(self) -> Rig {
            self.installed_as("1.0.1")
        }

        fn installed_as(self, version: &str) -> Rig {
            put_app(&self.m.dir, version, 2);
            self
        }

        fn has_asked(&self, line: &str) -> bool {
            self.m.state.lock().unwrap().requests.iter().any(|l| l.starts_with(line))
        }

        fn run(&self, job: Job) -> Vec<Event> {
            let (send, receive) = mpsc::channel();
            self.flow.run(job, &Talk { id: 1, cancel: &self.cancel, events: &send });
            receive.try_iter().map(|(_, e)| e).collect()
        }

        fn release(&self) -> Release {
            match self.run(Job::Look).pop() {
                Some(Event::Found(r)) => r,
                e => panic!("{e:?}"),
            }
        }

        fn calls(&self) -> Vec<String> {
            self.calls.lock().unwrap().iter().filter(|c| !c.ends_with("lock")).cloned().collect()
        }

        fn set(&self, f: impl FnOnce(&mut V2)) {
            f(self.m.state.lock().unwrap().v2.as_mut().unwrap());
        }

        fn users(&self) -> usize {
            self.m.state.lock().unwrap().v2.as_ref().unwrap().users.len()
        }
    }

    #[test]
    fn a_first_install_ends_signed_in() {
        let r = rig(V2 { url: Some("https://login.tailscale.com/a/x"), polls: 2, ..v2("signed_out") });
        let release = r.release();
        let events = r.run(Job::Install { release, open: true });
        let url = "https://login.tailscale.com/a/x".to_string();
        let want = [Event::Downloading(0), Event::Downloading(7), Event::Installing, Event::Installed, Event::Starting, Event::Connecting, Event::SignIn(url), Event::Ready];
        assert_eq!(events, want);
        assert_eq!(r.calls(), ["install the vpk", "load"]);
        assert!(!std::path::Path::new(&r.flow.paths.vpk).exists());
        assert_eq!(r.users(), 1, "held for the screen that follows");
        let calls = r.calls.lock().unwrap().clone();
        assert_eq!(calls.iter().filter(|c| *c == "lock").count(), calls.iter().filter(|c| *c == "unlock").count());
    }

    #[test]
    fn a_damaged_download_installs_nothing_and_leaves_nothing() {
        let r = rig(v2("up"));
        let release = Release { sha256: "0".repeat(64), ..r.release() };
        let events = r.run(Job::Install { release, open: true });
        assert_eq!(events.last(), Some(&Event::Failed { title: NO_DOWNLOAD, reason: "The file arrived damaged.".into() }));
        assert!(r.calls().is_empty() && !std::path::Path::new(&r.flow.paths.vpk).exists());
    }

    #[test]
    fn a_cancelled_download_says_nothing_and_leaves_nothing() {
        let r = rig(v2("up"));
        let release = r.release();
        r.cancel.store(true, Ordering::Release);
        assert_eq!(r.run(Job::Install { release, open: true }), [Event::Downloading(0)]);
        assert!(r.calls().is_empty() && !std::path::Path::new(&r.flow.paths.vpk).exists());
    }

    #[test]
    fn a_refused_install_says_why() {
        let mut r = rig(v2("up"));
        r.flow.platform = Box::new(Vita { dir: r.m.dir.clone(), calls: Arc::clone(&r.calls), install_error: Some("Refused.".into()) });
        let release = r.release();
        let events = r.run(Job::Install { release, open: true });
        assert_eq!(events.last(), Some(&Event::Failed { title: NO_INSTALL, reason: "Refused.".into() }));
    }

    #[test]
    fn an_update_stops_the_service_and_starts_it_again_only_for_sharing() {
        for shared in [false, true] {
            let r = rig(V2 { companion: true, shared, ..v2("up") }).installed();
            let release = r.release();
            assert_eq!(r.run(Job::Open).last(), Some(&Event::Ready));
            let events = r.run(Job::Install { release, open: false });
            assert_eq!(events.last(), Some(&Event::Updated));
            let want: &[&str] = if shared { &["load", "install the vpk", "load"] } else { &["load", "install the vpk"] };
            assert_eq!(r.calls(), want, "shared {shared}");
        }
    }

    #[test]
    fn leaving_the_code_drops_the_link() {
        let r = rig(V2 { url: Some("https://login.tailscale.com/a/x"), polls: 1000, ..v2("signed_out") }).installed();
        let Rig { m, flow, .. } = r;
        let (send, receive) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let theirs = Arc::clone(&cancel);
        let job = std::thread::spawn(move || flow.run(Job::Open, &Talk { id: 1, cancel: &theirs, events: &send }));
        while !matches!(receive.recv().unwrap().1, Event::SignIn(_)) {}
        cancel.store(true, Ordering::Release);
        job.join().unwrap();
        assert_eq!(receive.try_recv().ok(), None);
        let s = m.state.lock().unwrap();
        assert!(s.requests.iter().any(|l| l.starts_with("DELETE /login")));
        assert!(s.v2.as_ref().unwrap().users.is_empty());
    }

    #[test]
    fn no_answer_from_tailscale_ends_the_wait() {
        let r = rig(v2("offline")).installed();
        let want = Event::Failed { title: NO_CONNECTION, reason: "Tailscale didn't answer.".into() };
        assert_eq!(r.run(Job::Open), [Event::Starting, Event::Connecting, want]);
    }

    #[test]
    fn sharing_asks_for_a_running_vitacompanion_and_ends_setup_with_the_page() {
        let r = rig(v2("up")).installed();
        assert_eq!(r.run(Job::Share(true)), [Event::Say("VitaCompanion isn't running.")]);
        r.set(|v| v.companion = true);
        assert_eq!(r.run(Job::Share(true)), [Event::Shared(true)]);
        assert_eq!(r.users(), 0, "sharing itself keeps the service");
        assert_eq!(r.run(Job::Share(false)), [Event::Shared(false)]);
        r.set(|v| v.step = "done");
        let page = Event::Page("http://192.168.1.5:8080".into());
        assert_eq!(r.run(Job::Share(true)), [Event::Shared(true), page]);
    }

    #[test]
    fn the_restart_waits_for_the_files() {
        let r = rig(V2 { files_missing: true, ..v2("up") }).installed();
        assert_eq!(r.run(Job::Setup), [Event::AskInstall]);
        assert_eq!(r.run(Job::CheckRestart), [Event::Say(FILES_MISSING)]);
        assert_eq!(r.run(Job::Restart), [Event::Say(FILES_MISSING)]);
        r.set(|v| v.files_missing = false);
        assert_eq!(r.run(Job::CheckRestart), [Event::AskRestart]);
        assert_eq!(r.run(Job::Restart), [Event::RestartNow]);
    }

    #[test]
    fn a_launch_continues_setup_where_it_was() {
        let resume = |step, companion, shared, files_missing| {
            rig(V2 { step, companion, shared, files_missing, ..v2("up") }).installed().run(Job::Resume)
        };
        assert_eq!(resume("none", false, false, false), []);
        assert_eq!(resume("done", true, true, false), []);
        assert_eq!(resume("restarting", true, false, false), [Event::AskShare]);
        assert_eq!(resume("restarting", false, false, false), [Event::SetupAgain(None)]);
        assert_eq!(resume("restarting", false, false, true), [Event::SetupAgain(Some(FILES_MISSING))]);
        assert_eq!(resume("ready", false, false, false), [Event::Companion(Install::ready("1.08"))]);
        assert_eq!(resume("installing", false, false, false), [], "an interrupted install stays quiet");
    }

    /// The step states of each install screen in `events`.
    fn steps(events: &[Event]) -> Vec<Vec<String>> {
        let states = |i: &Install| i.steps.iter().map(|s| s.state.clone()).collect();
        events.iter().filter_map(|e| if let Event::Companion(i) = e { Some(states(i)) } else { None }).collect()
    }

    #[test]
    fn the_install_shows_each_step_and_waits_for_the_restart() {
        let r = rig(v2("up")).installed();
        assert_eq!(r.run(Job::Setup), [Event::AskInstall]);
        let events = r.run(Job::InstallCompanion);
        let want = [["done", "running", "waiting", "waiting"], ["done", "done", "running", "waiting"], ["done", "done", "done", "waiting"]];
        assert_eq!(steps(&events), want);
        let Some(Event::Companion(first)) = events.first() else { panic!("{events:?}") };
        assert_eq!(first.steps.iter().map(|s| s.detail.as_deref()).collect::<Vec<_>>(), [None, Some("Working on copy"), None, None]);
        assert_eq!(r.run(Job::Setup), [Event::Companion(Install::ready("1.08"))], "Later leaves it ready");
        r.set(|v| v.companion = true);
        assert_eq!(r.run(Job::Setup), [Event::AskShare]);
    }

    #[test]
    fn an_old_tailvita_mcp_updates_before_it_installs_vitacompanion() {
        let r = rig(v2("up")).installed_as("1.0.0");
        assert_eq!(r.run(Job::Setup), [Event::UpdateForCompanion]);
        assert_eq!(r.run(Job::InstallCompanion), [Event::UpdateForCompanion], "nor does Try again get past it");
        assert_eq!(r.users(), 0);
        assert!(!r.has_asked("POST /setup/install"));
        let damaged = Release { sha256: "0".repeat(64), ..r.release() };
        assert!(matches!(r.run(Job::Install { release: damaged, open: true }).last(), Some(Event::Failed { .. })));
        assert_eq!(r.run(Job::Setup), [Event::UpdateForCompanion], "a failed download changes nothing");
        let release = r.release();
        assert_eq!(r.run(Job::Install { release, open: true }).last(), Some(&Event::Ready));
        assert_eq!(r.run(Job::Setup), [Event::AskInstall]);
        r.run(Job::InstallCompanion);
        assert!(r.has_asked("POST /setup/install"));
    }

    #[test]
    fn an_old_tailvita_mcp_still_connects_shares_and_restarts() {
        let r = rig(v2("up")).installed_as("1.0.0");
        assert_eq!(r.run(Job::Open).last(), Some(&Event::Ready));
        r.set(|v| v.step = "ready");
        assert_eq!(r.run(Job::Setup), [Event::Companion(Install::ready("1.08"))], "an install that only waits for the restart");
        r.set(|v| (v.companion, v.step) = (true, "none"));
        assert_eq!(r.run(Job::Setup), [Event::AskShare]);
        assert_eq!(r.run(Job::Share(true)), [Event::Shared(true)]);
    }

    #[test]
    fn a_failed_step_stops_the_install_and_try_again_starts_over() {
        let r = rig(V2 { install_fails: Some((1, "ur0 is full.")), ..v2("up") }).installed();
        let events = r.run(Job::InstallCompanion);
        assert_eq!(steps(&events), [["done", "failed", "waiting", "waiting"]]);
        let Some(Event::Companion(failed)) = events.last() else { panic!("{events:?}") };
        assert_eq!((failed.state.as_str(), failed.steps[1].error.as_deref()), ("failed", Some("ur0 is full.")));
        assert_eq!(steps(&r.run(Job::InstallCompanion)).last().unwrap(), &["done", "done", "done", "waiting"]);
    }

    #[test]
    fn signing_out_needs_the_tailnet() {
        let r = rig(V2 { polls: 1, ..v2("connecting") }).installed();
        assert_eq!(r.run(Job::SignOut), [Event::Say("Signed out of Tailscale.")]);
        assert_eq!(r.run(Job::SignOut), [Event::Say("The Vita is signed out already.")]);
        r.set(|v| v.link = "offline");
        assert_eq!(r.run(Job::SignOut), [Event::Say("Tailnet offline.")]);
    }

    #[test]
    fn removing_turns_sharing_off_and_never_signs_out() {
        let r = rig(V2 { companion: true, shared: true, ..v2("up") }).installed();
        r.run(Job::Open);
        assert_eq!(r.run(Job::Remove), [Event::Removed]);
        assert_eq!(r.calls(), ["load", "uninstall"]);
        let s = r.m.state.lock().unwrap();
        assert!(!s.v2.as_ref().unwrap().shared);
        assert!(!s.requests.iter().any(|l| l.contains("/logout")));
    }

    #[test]
    fn the_launch_check_names_only_a_newer_release() {
        let newer = |version, api| {
            let r = rig(v2("up"));
            put_app(&r.m.dir, version, api);
            r.run(Job::Check).len()
        };
        assert_eq!((newer("1.9.0", 2), newer("1.10.0", 2), newer("2.0.0", 3), newer("1.9.0", 1)), (1, 0, 0, 1));
        let r = rig(v2("up"));
        assert_eq!(r.run(Job::Check), [], "nothing installed");
        assert!(r.calls().is_empty());
    }

    #[test]
    fn a_new_job_cancels_the_one_before() {
        let r = rig(V2 { url: Some("https://login.tailscale.com/a/x"), polls: 1000, ..v2("signed_out") }).installed();
        let Rig { m: _m, flow, .. } = r;
        let mut w = Worker::start(flow).unwrap();
        w.run(1, Job::Open);
        std::thread::sleep(Duration::from_millis(100));
        w.run(2, Job::Look);
        let began = Instant::now();
        let mut seen = Vec::new();
        while !seen.iter().any(|(_, e)| matches!(e, Event::Found(_))) {
            assert!(began.elapsed() < Duration::from_secs(5), "{seen:?}");
            seen.extend(w.take());
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(seen.iter().any(|(id, e)| *id == 1 && matches!(e, Event::SignIn(_))));
        assert_eq!(seen.last().unwrap().0, 2);
    }
}
