//! The Vita side of the Connect group: the network library, Wi-Fi state,
//! the FTP server's file access and its start and stop.

use std::ffi::CStr;
use std::io::{self, Read, Write};
use std::mem::MaybeUninit;
use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use vitasdk_sys::{
    SCE_NETCTL_INFO_GET_IP_ADDRESS, SCE_NETCTL_STATE_CONNECTED, SCE_SYSMODULE_NET, SceNetCtlInfo, SceNetInitParam,
    sceKernelGetRandomNumber, sceNetCtlInetGetInfo, sceNetCtlInetGetState, sceNetCtlInit, sceNetInit,
    sceSysmoduleLoadModule,
};
use vitdirstat_core::{DirSource, Rules};

use super::io::VitaSource;
use crate::app::App;
use crate::app::connect::{FtpShown, Request};
use crate::app::settings::FtpSettings;
use crate::ftp::{self, FtpEntry, FtpFs, Server};
use crate::log::log;
use crate::store;

const SETTINGS_PATH: &str = "ux0:data/VitDirStat/settings.toml";
const WIFI_EVERY: Duration = Duration::from_secs(2);
/// The network library's working memory.
const NET_MEMORY: usize = 1024 * 1024;

pub struct Connections {
    server: Option<Server>,
    devices: Vec<String>,
    rules: Arc<Rules>,
    /// The device USB mode holds; the FTP server reads it on every command.
    usb: Arc<Mutex<Option<String>>>,
    net_ready: bool,
    /// The settings as the file has them.
    saved: FtpSettings,
    last_wifi: Option<Instant>,
}

impl Connections {
    pub fn new(app: &mut App, devices: Vec<String>) -> Connections {
        let text = std::fs::read_to_string(SETTINGS_PATH).unwrap_or_default();
        let saved = FtpSettings::parse(&text);
        crate::app::connect::warm_glyphs(app);
        app.connect.settings = saved;
        Connections {
            server: None,
            devices,
            rules: Arc::new(Rules::builtin()),
            usb: Arc::new(Mutex::new(None)),
            net_ready: init_net(),
            saved,
            last_wifi: None,
        }
    }

    /// Whether the Vita should stay awake for a running server.
    pub fn keeps_awake(&self) -> bool {
        self.server.is_some()
    }

    /// Checks Wi-Fi now and then. Returns true when the menu needs a redraw.
    pub fn tick(&mut self, app: &mut App) -> bool {
        if self.last_wifi.is_some_and(|t| t.elapsed() < WIFI_EVERY) {
            return false;
        }
        self.last_wifi = Some(Instant::now());
        let wifi = self.net_ready && wifi_ip().is_some();
        let changed = wifi != app.connect.wifi;
        app.connect.wifi = wifi;
        changed
    }

    pub fn handle(&mut self, request: Request, app: &mut App) -> Option<String> {
        match request {
            Request::StartFtp => {
                self.start(app);
                None
            }
            Request::StopFtp => self.stop(app),
            Request::SaveSettings => {
                if app.connect.settings == self.saved {
                    return None;
                }
                let text = std::fs::read_to_string(SETTINGS_PATH).unwrap_or_default();
                let merged = app.connect.settings.merge(&text);
                if let Err(e) = store::write(&mut store::Disk, SETTINGS_PATH, merged.as_bytes()) {
                    log!("can't save settings: {e}");
                    return Some("Couldn't save the settings.".into());
                }
                self.saved = app.connect.settings;
                None
            }
        }
    }

    fn start(&mut self, app: &mut App) {
        app.connect.show_dialog();
        let Some(ip) = self.net_ready.then(wifi_ip).flatten() else {
            app.connect.wifi = false;
            app.connect.failure = Some("Connect to Wi-Fi first".into());
            return;
        };
        let s = app.connect.settings;
        let pin = (!s.open).then(|| ftp::make_pin(random_u32));
        let cfg = ftp::Config { port: s.port, pin: pin.clone(), devices: self.devices.clone(), ur0: s.ur0 };
        match Server::start(cfg, Arc::new(VitaFs), Arc::clone(&self.rules), Arc::clone(&self.usb)) {
            Ok(server) => {
                app.connect.ftp = Some(FtpShown { address: ftp::address(ip, server.port()), pin, stats: server.stats() });
                self.server = Some(server);
            }
            Err(e) => {
                log!("ftp can't listen on {}: {e}", s.port);
                app.connect.failure = Some(format!("Port {} is busy", s.port));
            }
        }
    }

    fn stop(&mut self, app: &mut App) -> Option<String> {
        let server = self.server.take()?;
        let changed = server.stats().changed.load(std::sync::atomic::Ordering::Acquire);
        server.stop_in_background();
        app.connect.ftp = None;
        Some(if changed { "FTP stopped. Files changed while it ran; rescan to see them." } else { "FTP stopped." }.into())
    }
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

fn random_u32() -> u32 {
    let mut n = 0u32;
    // SAFETY: n is a writable 4-byte buffer.
    unsafe { sceKernelGetRandomNumber((&mut n as *mut u32).cast(), 4) };
    n
}

/// Directory sizes come from `sceIoDread`; std's would cut files of
/// 2 GiB and more. Streams go through std, which reads and writes in
/// order without needing the size.
struct VitaFs;

impl FtpFs for VitaFs {
    fn list(&self, path: &str) -> io::Result<Vec<FtpEntry>> {
        let mut out = Vec::new();
        VitaSource.read_dir(path, &mut out).map_err(|e| io::Error::other(format!("{e:#010x}")))?;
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
