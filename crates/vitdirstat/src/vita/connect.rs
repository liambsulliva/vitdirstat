//! The Vita side of the Connect group: the network library, Wi-Fi state,
//! the FTP server's file access and its start and stop, and the state of
//! Tailvita-MCP, which a background thread checks every few seconds.

use std::ffi::CStr;
use std::io::{self, Read, Write};
use std::mem::MaybeUninit;
use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use vitasdk_sys::{
    SCE_NETCTL_INFO_GET_IP_ADDRESS, SCE_NETCTL_STATE_CONNECTED, SCE_SYSMODULE_NET, SceNetCtlInfo, SceNetInitParam,
    sceKernelGetRandomNumber, sceNetCtlInetGetInfo, sceNetCtlInetGetState, sceNetCtlInit, sceNetInit,
    sceSysmoduleLoadModule,
};
use vitdirstat_core::{DirSource, Rules};

use super::io::VitaSource;
use crate::app::App;
use crate::app::connect::{self as ui, FtpShown, Request, Via};
use crate::ftp::{self, FtpEntry, FtpFs, Server};
use crate::log::log;
use crate::tailnet::{Seen, flow};
use crate::{settings, store, tailnet};

/// How often the watch thread checks Wi-Fi, the daemon and the forward.
const WATCH_EVERY: Duration = Duration::from_secs(2);
/// How often it asks VitaCompanion itself, while Settings is open.
const COMPANION_EVERY: Duration = Duration::from_secs(10);
/// Whether the Vita was signed in when the service last ran.
const SIGNED_IN: &str = "ux0:data/VitDirStat/tailnet-signed-in";
/// The network library's working memory.
const NET_MEMORY: usize = 1024 * 1024;

pub struct Connections {
    server: Option<Server>,
    devices: Vec<String>,
    rules: Arc<Rules>,
    net_ready: bool,
    watched: Arc<Mutex<Watched>>,
    /// The start thread's answer, while a start runs.
    starting: Option<mpsc::Receiver<Result<(Server, FtpShown), String>>>,
}

/// What the watch thread last saw, and the forward it keeps up. The frame
/// only reads this; every network and daemon call runs on the thread.
#[derive(Default)]
struct Watched {
    wifi: bool,
    tailnet: Seen,
    /// Settings is open and shows whether VitaCompanion runs.
    wants_companion: bool,
    forward: Option<u16>,
}

fn lock_watched(w: &Mutex<Watched>) -> std::sync::MutexGuard<'_, Watched> {
    w.lock().unwrap_or_else(|e| e.into_inner())
}

/// Brings `seen` up to date with the card and the service, and notes a
/// change of sign-in for the next launch.
fn look(seen: &mut Seen, client: &tailnet::Client) {
    if crate::usb::lock::is_on_usb(tailnet::APP_DIR) {
        (seen.link, seen.name) = (None, None);
        return;
    }
    seen.installed = flow::installed_at(tailnet::APP_DIR);
    let was_signed_in = seen.signed_in;
    if seen.installed.is_some() {
        seen.read(client);
    } else {
        // an update takes the app away for a moment, and a removal leaves the Vita signed in
        (seen.link, seen.name) = (None, None);
    }
    if seen.link.is_none() {
        seen.shared = std::fs::read_to_string(format!("{}/sharing", tailnet::SERVICE_DIR)).is_ok_and(|t| t.trim() == "on");
    }
    if seen.signed_in != was_signed_in {
        let _ = std::fs::write(SIGNED_IN, if seen.signed_in == Some(true) { "yes" } else { "no" });
    }
}

fn watch(watched: Arc<Mutex<Watched>>, net_ready: bool) {
    let client = tailnet::Client::default();
    let mut companion_at: Option<Instant> = None;
    // A forward a quit from the home screen left behind takes one of the
    // daemon's two places until it's taken back.
    if !crate::usb::lock::is_on_usb(tailnet::SAVED_FORWARD) {
        tailnet::clear_saved(&client, tailnet::SAVED_FORWARD);
    }
    loop {
        let wifi = net_ready && wifi_ip().is_some();
        let (mut seen, wants_companion) = {
            let w = lock_watched(&watched);
            (w.tailnet.clone(), w.wants_companion)
        };
        look(&mut seen, &client);
        if seen.link.is_none() && wants_companion && companion_at.is_none_or(|t| t.elapsed() >= COMPANION_EVERY) {
            seen.companion_running = tailnet::is_companion_running();
            companion_at = Some(Instant::now());
        }
        let is_up = seen.is_up();
        let forward = {
            let mut w = lock_watched(&watched);
            (w.wifi, w.tailnet) = (wifi, seen);
            w.forward
        };
        // A daemon restart drops its forwards and changes the token.
        if let Some(port) = forward.filter(|_| is_up) {
            let wanted = || lock_watched(&watched).forward == Some(port);
            if !tailnet::keep(&client, port, wanted) && wanted() {
                log!("tailnet forward for {port} is gone and couldn't be added again");
            }
        }
        thread::sleep(WATCH_EVERY);
    }
}

impl Connections {
    pub fn new(app: &mut App, devices: Vec<String>) -> Connections {
        settings::load(&mut store::Disk, settings::PATH, &mut app.settings);
        let net_ready = init_net();
        Connections {
            server: None,
            devices,
            rules: Arc::new(Rules::builtin()),
            net_ready,
            starting: None,
            watched: {
                let signed_in = std::fs::read_to_string(SIGNED_IN).ok().map(|t| t == "yes");
                let tailnet = Seen { firmware: app.tailnet.seen.firmware, signed_in, ..Seen::default() };
                let watched = Arc::new(Mutex::new(Watched { tailnet, ..Watched::default() }));
                let w = Arc::clone(&watched);
                let spawned = thread::Builder::new().name("connect-watch".into()).stack_size(128 * 1024).spawn(move || watch(w, net_ready));
                if let Err(e) = spawned {
                    log!("can't start the watch thread: {e}");
                }
                watched
            },
        }
    }

    /// Whether the Vita should stay awake for a running server.
    pub fn keeps_awake(&self) -> bool {
        self.server.is_some() || self.starting.is_some()
    }

    /// Takes what the watch thread saw, without any call of its own.
    /// Returns true when the menu needs a redraw.
    pub fn tick(&mut self, app: &mut App) -> bool {
        if self.finish_start(app) {
            return true;
        }
        let mut w = lock_watched(&self.watched);
        w.wants_companion = app.settings_open();
        let mut changed = w.wifi != app.connect.wifi;
        app.connect.wifi = w.wifi;
        if w.tailnet != app.tailnet.seen {
            app.tailnet.seen = w.tailnet.clone();
            changed = true;
        }
        changed
    }

    /// The switch just moved, ahead of the watch thread's next look.
    pub fn note_shared(&self, on: bool) {
        lock_watched(&self.watched).tailnet.shared = on;
    }

    pub fn handle(&mut self, request: Request, app: &mut App) -> Option<String> {
        match request {
            Request::StartFtp => self.start(app, Via::Wifi),
            Request::StartTailnet => self.start(app, Via::Tailnet),
            Request::StopFtp => return self.stop(app),
        }
        None
    }

    /// Opens the dialog at once and starts the server on a thread of its
    /// own: binding, the thread spawns and the daemon's answer would
    /// otherwise hold up the frame that answers ×.
    fn start(&mut self, app: &mut App, via: Via) {
        app.connect.show_dialog();
        if self.starting.is_some() || self.server.is_some() {
            return;
        }
        let s = ui::ftp_settings(&app.settings);
        let pin = match s.open {
            true => None,
            false => match ftp::make_pin(random_u32) {
                Some(pin) => Some(pin),
                None => {
                    log!("ftp: the system's random numbers failed, so no PIN");
                    app.connect.failure = Some("FTP couldn't start".into());
                    return;
                }
            },
        };
        app.connect.starting = true;
        let bind = if via == Via::Tailnet { Ipv4Addr::LOCALHOST } else { Ipv4Addr::UNSPECIFIED };
        let cfg = ftp::Config { bind, port: s.port, pin, devices: self.devices.clone(), ur0: s.ur0 };
        let (rules, net_ready) = (Arc::clone(&self.rules), self.net_ready);
        let (send, receive) = mpsc::channel();
        self.starting = Some(receive);
        let spawned = thread::Builder::new()
            .name("ftp-start".into())
            .stack_size(64 * 1024)
            .spawn(move || {
                let _ = send.send(open(via, cfg, rules, net_ready));
            });
        if let Err(e) = spawned {
            log!("can't start the ftp start thread: {e}");
            self.starting = None;
            app.connect.starting = false;
            app.connect.failure = Some("FTP couldn't start".into());
        }
    }

    /// Takes the start thread's result when it's in. Returns true when the
    /// dialog changed.
    fn finish_start(&mut self, app: &mut App) -> bool {
        let Some(receive) = &self.starting else { return false };
        let result = match receive.try_recv() {
            Ok(r) => r,
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(mpsc::TryRecvError::Disconnected) => Err("FTP couldn't start".into()),
        };
        self.starting = None;
        app.connect.starting = false;
        match result {
            Ok((server, shown)) => {
                if shown.via == Via::Tailnet {
                    lock_watched(&self.watched).forward = Some(server.port());
                }
                app.connect.ftp = Some(shown);
                self.server = Some(server);
            }
            Err(why) => {
                if why.starts_with("Connect to Wi-Fi") {
                    app.connect.wifi = false;
                }
                app.connect.failure = Some(why);
            }
        }
        true
    }

    fn stop(&mut self, app: &mut App) -> Option<String> {
        let server = self.server.take()?;
        // Clearing the forward first tells the watch thread not to add it
        // back; the DELETE runs on a thread of its own, off the frame.
        if let Some(port) = lock_watched(&self.watched).forward.take() {
            let spawned = thread::Builder::new().name("tailnet-stop".into()).stack_size(32 * 1024).spawn(move || {
                take_back(port);
            });
            if spawned.is_err() {
                take_back(port);
            }
        }
        let changed = server.stats().changed.load(std::sync::atomic::Ordering::Acquire);
        server.stop_in_background();
        app.connect.ftp = None;
        Some(if changed { "FTP stopped, so rescan to see the files it changed." } else { "FTP stopped." }.into())
    }
}

/// Removes the daemon's forward for `port` and the note of it.
fn take_back(port: u16) {
    if tailnet::Client::default().remove(port).is_ok() && !crate::usb::lock::is_on_usb(tailnet::SAVED_FORWARD) {
        let _ = std::fs::remove_file(tailnet::SAVED_FORWARD);
    }
}

impl Drop for Connections {
    /// Quitting stops the server and takes the forward back, so it doesn't
    /// hold one of the daemon's two places. A quit from the home screen
    /// skips this; the next launch clears the saved forward instead.
    fn drop(&mut self) {
        if let Some(server) = self.server.take() {
            server.stop_in_background();
        }
        if let Some(port) = lock_watched(&self.watched).forward.take() {
            take_back(port);
        }
    }
}

/// Starts a session on the start thread: the server, and for Tailnet the
/// daemon's forward. Returns what the dialog shows, or why it didn't start.
fn open(via: Via, cfg: ftp::Config, rules: Arc<Rules>, net_ready: bool) -> Result<(Server, FtpShown), String> {
    let Some(ip) = net_ready.then(wifi_ip).flatten() else {
        return Err("Connect to Wi-Fi first".into());
    };
    let (port, pin) = (cfg.port, cfg.pin.clone());
    let started = Instant::now();
    let shown = |server: &Server, host: String, short: String| FtpShown {
        via,
        address: format!("ftp://{host}:{}", server.port()),
        short,
        pin: pin.clone(),
        stats: server.stats(),
    };
    let result = match via {
        Via::Wifi => match Server::start(cfg, Arc::new(VitaFs), rules) {
            Ok(server) => {
                let short = format!("{ip}:{}", server.port());
                let s = shown(&server, ip.to_string(), short);
                Ok((server, s))
            }
            Err(e) => {
                log!("ftp can't listen on {port}: {e}");
                Err(format!("Port {port} is busy"))
            }
        },
        Via::Tailnet => match tailnet::open(&tailnet::Client::default(), port, || Server::start(cfg, Arc::new(VitaFs), rules)) {
            Ok((server, node)) => {
                let host = node.host().unwrap_or_default();
                let short = node.ip.map_or_else(|| format!("{host}:{port}"), |ip| format!("{ip}:{port}"));
                if !crate::usb::lock::is_on_usb(tailnet::SAVED_FORWARD) {
                    tailnet::save(tailnet::SAVED_FORWARD, port);
                }
                let s = shown(&server, host, short);
                Ok((server, s))
            }
            Err(why) => {
                log!("ftp over tailnet didn't start: {why}");
                Err(why)
            }
        },
    };
    log!("ftp start took {} ms", started.elapsed().as_millis());
    result
}

/// Loads and starts the network library. newlib may have done it first,
/// which the calls report as an error that changes nothing.
fn init_net() -> bool {
    static mut MEMORY: [u8; NET_MEMORY] = [0; NET_MEMORY];
    // SAFETY: plain module load.
    let loaded = unsafe { sceSysmoduleLoadModule(SCE_SYSMODULE_NET) };
    if loaded < 0 {
        log!("can't load the network module: {:#010x}", loaded as u32);
        return false;
    }
    // The network library keeps this buffer for the life of the app;
    // nothing else touches it.
    let mut param = SceNetInitParam {
        memory: (&raw mut MEMORY).cast(),
        size: NET_MEMORY as i32,
        flags: 0,
    };
    // SAFETY: param points at a valid buffer of the size given.
    let net = unsafe { sceNetInit(&mut param) };
    // SAFETY: no arguments.
    let ctl = unsafe { sceNetCtlInit() };
    log!("network init: net {:#010x}, netctl {:#010x}", net as u32, ctl as u32);
    true
}

/// The Wi-Fi address, when connected.
fn wifi_ip() -> Option<Ipv4Addr> {
    let mut state = 0;
    // SAFETY: state is a writable int.
    if unsafe { sceNetCtlInetGetState(&mut state) } < 0 || state != SCE_NETCTL_STATE_CONNECTED as i32 {
        return None;
    }
    let mut info = MaybeUninit::<SceNetCtlInfo>::zeroed();
    // SAFETY: info is a writable SceNetCtlInfo.
    if unsafe { sceNetCtlInetGetInfo(SCE_NETCTL_INFO_GET_IP_ADDRESS as i32, info.as_mut_ptr()) } < 0 {
        return None;
    }
    // SAFETY: the call filled ip_address with a NUL-terminated string.
    let text = unsafe { CStr::from_ptr(info.assume_init_ref().ip_address.as_ptr()) };
    text.to_str().ok()?.parse().ok().filter(|ip: &Ipv4Addr| !ip.is_unspecified())
}

fn random_u32() -> Option<u32> {
    let mut n = 0u32;
    // SAFETY: n is a writable 4-byte buffer.
    let r = unsafe { sceKernelGetRandomNumber((&mut n as *mut u32).cast(), 4) };
    (r >= 0).then_some(n)
}

/// Directory sizes come from `sceIoDread`; std's would cut files of
/// 2 GiB and more. Streams go through std, which reads and writes in
/// order without needing the size.
struct VitaFs;

impl FtpFs for VitaFs {
    fn list(&self, path: &str) -> io::Result<Vec<FtpEntry>> {
        let mut out = Vec::new();
        VitaSource::default().read_dir(path, &mut out).map_err(|e| io::Error::other(format!("{e:#010x}")))?;
        Ok(out.into_iter().map(|e| FtpEntry { name: e.name, size: e.size, is_dir: e.is_dir }).collect())
    }
    fn open(&self, path: &str) -> io::Result<Box<dyn Read + Send>> {
        Ok(Box::new(std::fs::File::open(path)?))
    }
    fn create(&self, path: &str) -> io::Result<Box<dyn Write + Send>> {
        Ok(Box::new(std::fs::File::create(path)?))
    }
    fn rename(&self, from: &str, to: &str) -> io::Result<()> {
        if std::fs::symlink_metadata(to).is_ok() {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        std::fs::rename(from, to)
    }
    fn remove_file(&self, path: &str) -> io::Result<()> {
        std::fs::remove_file(path)
    }
    fn remove_dir(&self, path: &str) -> io::Result<()> {
        std::fs::remove_dir(path)
    }
    fn make_dir(&self, path: &str) -> io::Result<()> {
        std::fs::create_dir(path)
    }
}
