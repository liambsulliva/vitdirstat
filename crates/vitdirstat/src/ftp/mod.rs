//! The FTP server behind "Start FTP server", on the console's own network
//! stack through `std::net`.
//!
//! Adapted from the MIT-licensed ts-ftp crate in tailscale-vita. That one
//! binds a userspace WireGuard stack and reads whole files into memory;
//! this one binds plain sockets, streams every transfer in fixed chunks,
//! and adds the app's rules: the PIN, the protection levels, ur0's access
//! setting and the device that USB mode has (`crate::usb::lock`).
//!
//! The server runs on its own threads and touches files only through
//! [`FtpFs`], so the host tests drive it against a temporary folder.

mod command;
mod session;
mod vfs;

use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, TcpListener};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use vitdirstat_core::Rules;

use crate::log::log;

pub use vfs::Ur0Access;

pub const DEFAULT_PORT: u16 = 2121;
/// Data connections take the first free port from here.
const PASSIVE_PORTS: (u16, u16) = (50100, 50119);
const MAX_SESSIONS: usize = 8;
/// Connections that haven't signed in yet. Past this, the oldest of them
/// is dropped for the newcomer, so strangers can't fill every slot and keep
/// the owner out.
const MAX_UNSIGNED: usize = 4;
const SESSION_STACK: usize = 128 * 1024;
const ACCEPT_TICK: Duration = Duration::from_millis(100);

/// One file or folder in a listing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FtpEntry {
    pub name: String,
    pub size: u64,
    pub is_dir: bool,
}

/// The file operations the server needs, on Vita paths such as
/// `ux0:data/a.txt`.
pub trait FtpFs: Send + Sync {
    fn list(&self, path: &str) -> io::Result<Vec<FtpEntry>>;
    fn open(&self, path: &str) -> io::Result<Box<dyn Read + Send>>;
    /// Creates or truncates `path` for writing.
    fn create(&self, path: &str) -> io::Result<Box<dyn Write + Send>>;
    /// Fails when `to` exists.
    fn rename(&self, from: &str, to: &str) -> io::Result<()>;
    fn remove_file(&self, path: &str) -> io::Result<()>;
    fn remove_dir(&self, path: &str) -> io::Result<()>;
    fn make_dir(&self, path: &str) -> io::Result<()>;
}

#[derive(Clone, Debug)]
pub struct Config {
    /// `UNSPECIFIED` for Wi-Fi; `LOCALHOST` for Tailnet, where the daemon's
    /// forward is the only way in.
    pub bind: Ipv4Addr,
    pub port: u16,
    /// The password, with any username; `None` is open mode.
    pub pin: Option<String>,
    /// Devices the root lists, such as `ux0:`, in tab order.
    pub devices: Vec<String>,
    pub ur0: Ur0Access,
}

/// What the stop confirm and the toast after it report.
#[derive(Default)]
pub struct Stats {
    pub clients: AtomicUsize,
    pub transfers: AtomicUsize,
    /// Something was uploaded, deleted, renamed or created.
    pub changed: AtomicBool,
}

/// Shared by the accept loop and every session.
pub(crate) struct Ctx {
    pub(crate) cfg: Config,
    pub(crate) fs: Arc<dyn FtpFs>,
    pub(crate) rules: Arc<Rules>,
    pub(crate) stats: Arc<Stats>,
    pub(crate) shutdown: Arc<AtomicBool>,
    pub(crate) next_passive: AtomicU16,
    pub(crate) upload_seq: AtomicU64,
    /// Wrong PINs across every connection, for the lockout.
    pub(crate) sign_ins: Mutex<SignIns>,
}

/// Wrong PINs count across connections, so reconnecting doesn't reset
/// them. Every [`MISSES_PER_LOCK`] misses lock sign-in for a while,
/// doubling each time up to [`LOCK_MAX`]: guessing a 6-digit PIN that way
/// takes years, not hours.
#[derive(Default)]
pub(crate) struct SignIns {
    pub(crate) misses: u32,
    pub(crate) locked_until: Option<Instant>,
}

pub(crate) const MISSES_PER_LOCK: u32 = 5;
const LOCK_FIRST: Duration = Duration::from_secs(30);
const LOCK_MAX: Duration = Duration::from_secs(15 * 60);

impl SignIns {
    /// How long sign-in stays locked from `now`, if it is.
    pub(crate) fn locked_for(&self, now: Instant) -> Option<Duration> {
        self.locked_until.and_then(|t| t.checked_duration_since(now)).filter(|d| !d.is_zero())
    }

    pub(crate) fn miss(&mut self, now: Instant) {
        self.misses += 1;
        if self.misses % MISSES_PER_LOCK == 0 {
            let doublings = (self.misses / MISSES_PER_LOCK - 1).min(16);
            let lock = LOCK_FIRST.saturating_mul(1 << doublings).min(LOCK_MAX);
            self.locked_until = Some(now + lock);
        }
    }
}

/// What the accept loop and a session share about one connection.
#[derive(Default)]
pub(crate) struct Slot {
    pub(crate) signed_in: AtomicBool,
    /// Set by the accept loop to drop a connection that hasn't signed in.
    pub(crate) evict: AtomicBool,
    pub(crate) done: AtomicBool,
}

/// A running server. [`Server::stop`] or dropping it ends every session.
pub struct Server {
    ctx: Arc<Ctx>,
    worker: Option<JoinHandle<()>>,
    port: u16,
}

impl Server {
    /// Binds the control port on every interface and starts accepting.
    pub fn start(
        cfg: Config,
        fs: Arc<dyn FtpFs>,
        rules: Arc<Rules>,
    ) -> io::Result<Server> {
        let listener = TcpListener::bind((cfg.bind, cfg.port))?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let ctx = Arc::new(Ctx {
            cfg,
            fs,
            rules,
            stats: Arc::new(Stats::default()),
            shutdown: Arc::new(AtomicBool::new(false)),
            next_passive: AtomicU16::new(PASSIVE_PORTS.0),
            upload_seq: AtomicU64::new(0),
            sign_ins: Mutex::new(SignIns::default()),
        });
        let loop_ctx = Arc::clone(&ctx);
        let worker = thread::Builder::new()
            .name("ftp".into())
            .stack_size(SESSION_STACK)
            .spawn(move || accept_loop(listener, loop_ctx))?;
        log!("ftp listening on port {port}, {}", if ctx.cfg.pin.is_some() { "PIN" } else { "open mode" });
        Ok(Server { ctx, worker: Some(worker), port })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn stats(&self) -> Arc<Stats> {
        Arc::clone(&self.ctx.stats)
    }

    /// Disconnects every client, stops transfers, removes their partial
    /// uploads and waits for the threads.
    #[cfg_attr(target_os = "vita", allow(dead_code))]
    pub fn stop(mut self) {
        self.shut();
    }

    /// Tells every thread to stop and returns at once; the threads finish
    /// within a quarter second, on a thread of their own, so the interface
    /// never waits on them.
    #[cfg_attr(not(target_os = "vita"), allow(dead_code))]
    pub fn stop_in_background(self) {
        self.ctx.shutdown.store(true, Ordering::Release);
        let _ = thread::Builder::new().name("ftp-stop".into()).stack_size(16 * 1024).spawn(move || drop(self));
    }

    fn shut(&mut self) {
        self.ctx.shutdown.store(true, Ordering::Release);
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.shut();
    }
}

fn accept_loop(listener: TcpListener, ctx: Arc<Ctx>) {
    // Oldest first.
    let mut live: Vec<(JoinHandle<()>, Arc<Slot>)> = Vec::new();
    while !ctx.shutdown.load(Ordering::Acquire) {
        live.retain(|(_, slot)| !slot.done.load(Ordering::Acquire));
        match listener.accept() {
            Ok((stream, peer)) => {
                let _ = stream.set_nonblocking(false);
                let unsigned: Vec<&Arc<Slot>> = live
                    .iter()
                    .map(|(_, slot)| slot)
                    .filter(|slot| !slot.signed_in.load(Ordering::Acquire) && !slot.evict.load(Ordering::Acquire))
                    .collect();
                let full = live.len() >= MAX_SESSIONS;
                if unsigned.len() >= MAX_UNSIGNED || (full && !unsigned.is_empty()) {
                    unsigned[0].evict.store(true, Ordering::Release);
                } else if full {
                    let mut stream = stream;
                    let _ = stream.write_all(b"421 Too many connections.\r\n");
                    continue;
                }
                let slot = Arc::new(Slot::default());
                let (sctx, sslot) = (Arc::clone(&ctx), Arc::clone(&slot));
                let spawned = thread::Builder::new().name("ftp-session".into()).stack_size(SESSION_STACK).spawn(move || {
                    sctx.stats.clients.fetch_add(1, Ordering::AcqRel);
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| session::run(stream, peer, &sctx, &sslot)));
                    sctx.stats.clients.fetch_sub(1, Ordering::AcqRel);
                    sslot.done.store(true, Ordering::Release);
                });
                match spawned {
                    Ok(h) => live.push((h, slot)),
                    Err(e) => log!("ftp can't start a session for {peer}: {e}"),
                }
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => thread::sleep(ACCEPT_TICK),
            Err(e) => {
                log!("ftp accept failed: {e}");
                thread::sleep(ACCEPT_TICK);
            }
        }
    }
    for (h, _) in live {
        let _ = h.join();
    }
    log!("ftp stopped");
}

/// A fresh six-digit PIN from `random`, which gives uniform 32-bit values,
/// or `None` when the random source fails: a PIN from a broken source
/// would be guessable.
pub fn make_pin(mut random: impl FnMut() -> Option<u32>) -> Option<String> {
    // Rejection sampling keeps every PIN equally likely.
    let limit = u32::MAX - u32::MAX % 1_000_000;
    loop {
        let n = random()?;
        if n < limit {
            return Some(format!("{:06}", n % 1_000_000));
        }
    }
}

/// [`FtpFs`] on `std::fs`, with each device mapped to a folder. The host
/// tests use it with temporary folders.
#[cfg_attr(target_os = "vita", allow(dead_code))]
pub struct HostFs {
    pub roots: Vec<(String, std::path::PathBuf)>,
}

#[cfg_attr(target_os = "vita", allow(dead_code))]
impl HostFs {
    fn real(&self, path: &str) -> io::Result<std::path::PathBuf> {
        let (dev, rest) = path.split_once(':').ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        let dev = format!("{dev}:");
        let root = self.roots.iter().find(|(d, _)| *d == dev).ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        Ok(root.1.join(rest.trim_start_matches('/')))
    }
}

impl FtpFs for HostFs {
    fn list(&self, path: &str) -> io::Result<Vec<FtpEntry>> {
        let mut out = Vec::new();
        for e in std::fs::read_dir(self.real(path)?)? {
            let e = e?;
            let meta = e.metadata()?;
            out.push(FtpEntry { name: e.file_name().to_string_lossy().into_owned(), size: meta.len(), is_dir: meta.is_dir() });
        }
        Ok(out)
    }
    fn open(&self, path: &str) -> io::Result<Box<dyn Read + Send>> {
        Ok(Box::new(std::fs::File::open(self.real(path)?)?))
    }
    fn create(&self, path: &str) -> io::Result<Box<dyn Write + Send>> {
        Ok(Box::new(std::fs::File::create(self.real(path)?)?))
    }
    fn rename(&self, from: &str, to: &str) -> io::Result<()> {
        let to = self.real(to)?;
        if to.exists() {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        std::fs::rename(self.real(from)?, to)
    }
    fn remove_file(&self, path: &str) -> io::Result<()> {
        std::fs::remove_file(self.real(path)?)
    }
    fn remove_dir(&self, path: &str) -> io::Result<()> {
        std::fs::remove_dir(self.real(path)?)
    }
    fn make_dir(&self, path: &str) -> io::Result<()> {
        std::fs::create_dir(self.real(path)?)
    }
}

#[cfg(test)]
mod tests;
