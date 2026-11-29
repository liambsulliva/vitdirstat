//! One control connection: greet, sign in, then run commands until QUIT,
//! a dropped connection, the idle limit or the server stopping.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::Ordering;
use std::thread;
use std::time::{Duration, Instant};

use super::command::{self, Command};
use super::vfs::{self, Denied, Policy};
use super::{Ctx, FtpEntry, PASSIVE_PORTS};
use crate::log::log;
use crate::usb::lock;

/// How often a blocked read looks at the stop flag.
const POLL: Duration = Duration::from_millis(250);
const IDLE_LIMIT: Duration = Duration::from_secs(300);
const DATA_ACCEPT_LIMIT: Duration = Duration::from_secs(15);
/// A transfer that moves nothing for this long fails.
const DATA_STALL_LIMIT: Duration = Duration::from_secs(30);
const MAX_LINE: usize = 4096;
const CHUNK: usize = 64 * 1024;
const MAX_WRONG_PINS: u32 = 5;
const WRONG_PIN_DELAY: Duration = Duration::from_secs(1);

pub(crate) fn run(stream: TcpStream, peer: SocketAddr, ctx: &Ctx) {
    let _ = stream.set_read_timeout(Some(POLL));
    let _ = stream.set_write_timeout(Some(DATA_STALL_LIMIT));
    let local = stream.local_addr().ok();
    let Ok(writer) = stream.try_clone() else { return };
    let mut s = Session {
        ctx,
        out: writer,
        cwd: "/".into(),
        authed: false,
        wrong_pins: 0,
        peer: peer.ip(),
        local_ip: local.map(|a| a.ip()),
        passive: None,
        rename_from: None,
    };
    log!("ftp client connected");
    if s.reply(220, "VitDirStat FTP ready.").is_err() {
        return;
    }
    let mut reader = BufReader::new(stream);
    while let Some(line) = read_line(&mut reader, ctx) {
        if line.is_empty() {
            continue;
        }
        match s.dispatch(command::parse(&line)) {
            Ok(true) => {}
            Ok(false) | Err(_) => break,
        }
    }
    log!("ftp client disconnected");
}

/// One line without its line ending, or `None` on a closed connection, the
/// idle limit, the server stopping or a line over [`MAX_LINE`].
fn read_line<R: BufRead>(reader: &mut R, ctx: &Ctx) -> Option<String> {
    let mut buf = Vec::new();
    let deadline = Instant::now() + IDLE_LIMIT;
    loop {
        let budget = (MAX_LINE + 1).saturating_sub(buf.len()) as u64;
        match (&mut *reader).take(budget).read_until(b'\n', &mut buf) {
            Ok(_) if buf.len() > MAX_LINE => return None,
            Ok(0) => return None,
            Ok(_) if buf.ends_with(b"\n") => {
                while matches!(buf.last(), Some(b'\n' | b'\r')) {
                    buf.pop();
                }
                return Some(String::from_utf8_lossy(&buf).into_owned());
            }
            Ok(_) => {}
            Err(e) if is_timeout(&e) => {
                if ctx.shutdown.load(Ordering::Acquire) || Instant::now() >= deadline {
                    return None;
                }
            }
            Err(_) => return None,
        }
    }
}

fn is_timeout(e: &io::Error) -> bool {
    matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted)
}

struct Session<'a> {
    ctx: &'a Ctx,
    out: TcpStream,
    cwd: String,
    authed: bool,
    wrong_pins: u32,
    peer: IpAddr,
    local_ip: Option<IpAddr>,
    passive: Option<TcpListener>,
    rename_from: Option<(String, bool)>,
}

/// Whether the session goes on.
type Flow = io::Result<bool>;

impl Session<'_> {
    fn reply(&mut self, code: u16, text: &str) -> io::Result<()> {
        self.out.write_all(format!("{code} {text}\r\n").as_bytes())?;
        self.out.flush()
    }

    fn policy(&self) -> Policy<'_> {
        Policy { devices: &self.ctx.cfg.devices, ur0: self.ctx.cfg.ur0, rules: &self.ctx.rules }
    }

    fn dispatch(&mut self, cmd: Command) -> Flow {
        use Command::*;
        match cmd {
            User(_) => return self.reply(331, "Send the PIN as the password.").map(|_| true),
            Pass(pin) => return self.sign_in(&pin),
            Quit => {
                self.reply(221, "Goodbye.")?;
                return Ok(false);
            }
            Syst => return self.reply(215, "UNIX Type: L8").map(|_| true),
            Feat => {
                self.out.write_all(b"211-Features\r\n EPSV\r\n PASV\r\n SIZE\r\n UTF8\r\n211 End\r\n")?;
                return Ok(true);
            }
            Opts(_) => return self.reply(200, "OK.").map(|_| true),
            Noop => return self.reply(200, "OK.").map(|_| true),
            _ if !self.authed => return self.reply(530, "Sign in with USER and PASS.").map(|_| true),
            _ => {}
        }
        match cmd {
            Type(_) => self.reply(200, "Binary mode.")?,
            Pwd => {
                let text = format!("\"{}\" is the current folder.", self.cwd.replace('"', "\"\""));
                self.reply(257, &text)?;
            }
            Cwd(arg) => self.cwd(&arg)?,
            Cdup => self.cwd("..")?,
            Pasv => self.passive(false)?,
            Epsv(Some(a)) if a.eq_ignore_ascii_case("ALL") => self.reply(200, "OK.")?,
            Epsv(_) => self.passive(true)?,
            List(arg) => self.list(arg.as_deref(), false)?,
            Nlst(arg) => self.list(arg.as_deref(), true)?,
            Retr(arg) => self.retr(&arg)?,
            Stor(arg) => self.stor(&arg)?,
            Size(arg) => self.size(&arg)?,
            Dele(arg) => self.remove(&arg, false)?,
            Rmd(arg) => self.remove(&arg, true)?,
            Mkd(arg) => self.mkd(&arg)?,
            Rnfr(arg) => self.rnfr(&arg)?,
            Rnto(arg) => self.rnto(&arg)?,
            Abor => self.reply(226, "Nothing to abort.")?,
            _ => self.reply(502, "Not supported.")?,
        }
        Ok(true)
    }

    fn sign_in(&mut self, given: &str) -> Flow {
        let ok = match &self.ctx.cfg.pin {
            None => true,
            Some(pin) => same(pin.as_bytes(), given.as_bytes()),
        };
        if ok {
            self.authed = true;
            self.reply(230, "Signed in.")?;
            return Ok(true);
        }
        self.wrong_pins += 1;
        log!("ftp wrong PIN ({} on this connection)", self.wrong_pins);
        thread::sleep(WRONG_PIN_DELAY);
        if self.wrong_pins >= MAX_WRONG_PINS {
            self.reply(421, "Too many wrong PINs.")?;
            return Ok(false);
        }
        self.reply(530, "Wrong PIN.")?;
        Ok(true)
    }

    /// The Vita path for `arg`, or the reply to send instead.
    fn target(&self, arg: &str) -> Result<(String, String), Denied> {
        let vpath = vfs::resolve(&self.cwd, arg).ok_or(Denied::NotFound)?;
        let real = vfs::to_real(&vpath).ok_or(Denied::NotFound)?;
        Ok((vpath, real))
    }

    fn deny(&mut self, d: Denied) -> io::Result<()> {
        self.reply(550, &d.text())
    }

    /// The entry at `real`; a device reads as a folder.
    fn lookup(&self, real: &str) -> Option<FtpEntry> {
        let dev = vfs::device_of(real);
        if real == dev {
            return self.ctx.fs.list(dev).ok().map(|_| FtpEntry { name: dev.into(), size: 0, is_dir: true });
        }
        let (parent, name) = match real.rfind('/') {
            Some(i) => (&real[..i], &real[i + 1..]),
            None => (dev, &real[dev.len()..]),
        };
        self.ctx.fs.list(parent).ok()?.into_iter().find(|e| e.name == name)
    }

    fn cwd(&mut self, arg: &str) -> io::Result<()> {
        let Some(vpath) = vfs::resolve(&self.cwd, arg) else { return self.deny(Denied::NotFound) };
        if vpath == "/" {
            self.cwd = vpath;
            return self.reply(250, "OK.");
        }
        let Some(real) = vfs::to_real(&vpath) else { return self.deny(Denied::NotFound) };
        if let Err(d) = self.policy().read(&real) {
            return self.deny(d);
        }
        match self.lookup(&real) {
            Some(e) if e.is_dir => {
                self.cwd = vpath;
                self.reply(250, "OK.")
            }
            _ => self.deny(Denied::NotFound),
        }
    }

    fn passive(&mut self, extended: bool) -> io::Result<()> {
        self.passive = None;
        let Some(IpAddr::V4(ip)) = self.local_ip else { return self.reply(425, "No IPv4 address.") };
        let (lo, hi) = PASSIVE_PORTS;
        let span = hi - lo + 1;
        for _ in 0..span {
            let port = lo + self.ctx.next_passive.fetch_add(1, Ordering::Relaxed) % span;
            let Ok(listener) = TcpListener::bind((ip, port)) else { continue };
            if listener.set_nonblocking(true).is_err() {
                continue;
            }
            self.passive = Some(listener);
            let text = if extended {
                format!("Entering Extended Passive Mode (|||{port}|)")
            } else {
                let o = ip.octets();
                format!("Entering Passive Mode ({},{},{},{},{},{}).", o[0], o[1], o[2], o[3], port >> 8, port & 0xff)
            };
            return self.reply(if extended { 229 } else { 227 }, &text);
        }
        self.reply(425, "No free data port.")
    }

    /// Waits for the client's data connection, from the same address as
    /// the control connection.
    fn data(&mut self) -> Result<TcpStream, &'static str> {
        let listener = self.passive.take().ok_or("Use PASV first.")?;
        let deadline = Instant::now() + DATA_ACCEPT_LIMIT;
        loop {
            match listener.accept() {
                Ok((stream, from)) if from.ip() == self.peer => {
                    let _ = stream.set_nonblocking(false);
                    let _ = stream.set_read_timeout(Some(POLL));
                    let _ = stream.set_write_timeout(Some(DATA_STALL_LIMIT));
                    return Ok(stream);
                }
                Ok(_) => return Err("Data connection from another address."),
                Err(e) if is_timeout(&e) => {
                    if Instant::now() >= deadline || self.ctx.shutdown.load(Ordering::Acquire) {
                        return Err("Data connection timed out.");
                    }
                    thread::sleep(Duration::from_millis(20));
                }
                Err(_) => return Err("Data connection failed."),
            }
        }
    }

    fn list(&mut self, arg: Option<&str>, names_only: bool) -> io::Result<()> {
        let arg = arg.filter(|a| !a.starts_with('-'));
        let Some(vpath) = vfs::resolve(&self.cwd, arg.unwrap_or(".")) else { return self.deny(Denied::NotFound) };
        let entries = if vpath == "/" {
            self.policy().listed().into_iter().map(|d| FtpEntry { name: d, size: 0, is_dir: true }).collect()
        } else {
            let Some(real) = vfs::to_real(&vpath) else { return self.deny(Denied::NotFound) };
            if let Err(d) = self.policy().read(&real) {
                return self.deny(d);
            }
            match self.ctx.fs.list(&real) {
                Ok(e) => e,
                Err(_) => return self.deny(Denied::NotFound),
            }
        };
        let mut body = String::new();
        for e in &entries {
            if names_only {
                body.push_str(&e.name);
            } else {
                let perms = if e.is_dir { "drwxr-xr-x" } else { "-rw-r--r--" };
                body.push_str(&format!("{perms} 1 vita vita {:>12} Jan  1 00:00 {}", e.size, e.name));
            }
            body.push_str("\r\n");
        }
        self.reply(150, "Sending the listing.")?;
        match self.data() {
            Ok(mut d) => {
                let sent = d.write_all(body.as_bytes()).and_then(|_| d.flush());
                drop(d);
                match sent {
                    Ok(()) => self.reply(226, "Done."),
                    Err(_) => self.reply(426, "Transfer failed."),
                }
            }
            Err(why) => self.reply(425, why),
        }
    }

    fn size(&mut self, arg: &str) -> io::Result<()> {
        let (_, real) = match self.target(arg) {
            Ok(t) => t,
            Err(d) => return self.deny(d),
        };
        if let Err(d) = self.policy().read(&real) {
            return self.deny(d);
        }
        match self.lookup(&real) {
            Some(e) if !e.is_dir => self.reply(213, &e.size.to_string()),
            _ => self.deny(Denied::NotFound),
        }
    }

    fn retr(&mut self, arg: &str) -> io::Result<()> {
        let (_, real) = match self.target(arg) {
            Ok(t) => t,
            Err(d) => return self.deny(d),
        };
        if let Err(d) = self.policy().read(&real) {
            return self.deny(d);
        }
        if !self.lookup(&real).is_some_and(|e| !e.is_dir) {
            return self.deny(Denied::NotFound);
        }
        // USB mode waits for the transfer, or fails, rather than take the
        // device from under an open file.
        let _hold = match lock::hold(&real) {
            Ok(h) => h,
            Err(b) => return self.deny(Denied::Usb(b.device)),
        };
        let mut file = match self.ctx.fs.open(&real) {
            Ok(f) => f,
            Err(_) => return self.deny(Denied::NotFound),
        };
        self.reply(150, "Sending the file.")?;
        let mut data = match self.data() {
            Ok(d) => d,
            Err(why) => return self.reply(425, why),
        };
        self.ctx.stats.transfers.fetch_add(1, Ordering::AcqRel);
        let result = pump(&mut *file, &mut data, self.ctx);
        self.ctx.stats.transfers.fetch_sub(1, Ordering::AcqRel);
        drop(data);
        match result {
            Ok(_) => self.reply(226, "Done."),
            Err(e) => {
                log!("ftp download stopped: {e}");
                self.reply(426, "Transfer stopped.")
            }
        }
    }

    fn stor(&mut self, arg: &str) -> io::Result<()> {
        let (_, real) = match self.target(arg) {
            Ok(t) => t,
            Err(d) => return self.deny(d),
        };
        let existing = self.lookup(&real);
        let allowed = match &existing {
            Some(e) if e.is_dir => Err(Denied::NotFound),
            Some(_) => self.policy().change(&real, false),
            None => self.policy().write(&real),
        };
        if let Err(d) = allowed {
            return self.deny(d);
        }
        // The upload lands under a temporary name next to the target, so a
        // dropped connection never leaves a partial file under the real name.
        let _hold = match lock::hold(&real) {
            Ok(h) => h,
            Err(b) => return self.deny(Denied::Usb(b.device)),
        };
        let seq = self.ctx.upload_seq.fetch_add(1, Ordering::Relaxed);
        let partial = format!("{real}.{seq}.vdst-upload");
        let mut file = match self.ctx.fs.create(&partial) {
            Ok(f) => f,
            Err(_) => return self.reply(550, "Can't write there."),
        };
        self.reply(150, "Ready for the file.")?;
        let mut data = match self.data() {
            Ok(d) => d,
            Err(why) => {
                drop(file);
                let _ = self.ctx.fs.remove_file(&partial);
                return self.reply(425, why);
            }
        };
        self.ctx.stats.transfers.fetch_add(1, Ordering::AcqRel);
        let received = pump(&mut data, &mut *file, self.ctx).and_then(|n| file.flush().map(|_| n));
        self.ctx.stats.transfers.fetch_sub(1, Ordering::AcqRel);
        drop(file);
        drop(data);
        let placed = received.and_then(|_| {
            if existing.is_some() {
                self.ctx.fs.remove_file(&real)?;
            }
            self.ctx.fs.rename(&partial, &real)
        });
        match placed {
            Ok(()) => {
                self.ctx.stats.changed.store(true, Ordering::Release);
                self.reply(226, "Stored.")
            }
            Err(e) => {
                log!("ftp upload stopped: {e}");
                let _ = self.ctx.fs.remove_file(&partial);
                self.reply(426, "Upload stopped. Nothing was saved.")
            }
        }
    }

    fn remove(&mut self, arg: &str, is_dir: bool) -> io::Result<()> {
        let (_, real) = match self.target(arg) {
            Ok(t) => t,
            Err(d) => return self.deny(d),
        };
        if let Err(d) = self.policy().read(&real) {
            return self.deny(d);
        }
        if !self.lookup(&real).is_some_and(|e| e.is_dir == is_dir) {
            return self.deny(Denied::NotFound);
        }
        if let Err(d) = self.policy().change(&real, is_dir) {
            return self.deny(d);
        }
        let done = if is_dir { self.ctx.fs.remove_dir(&real) } else { self.ctx.fs.remove_file(&real) };
        match done {
            Ok(()) => {
                self.ctx.stats.changed.store(true, Ordering::Release);
                self.reply(250, "Deleted.")
            }
            Err(_) if is_dir => self.reply(550, "The folder isn't empty."),
            Err(_) => self.reply(550, "Can't delete it."),
        }
    }

    fn mkd(&mut self, arg: &str) -> io::Result<()> {
        let (vpath, real) = match self.target(arg) {
            Ok(t) => t,
            Err(d) => return self.deny(d),
        };
        if let Err(d) = self.policy().write(&real) {
            return self.deny(d);
        }
        match self.ctx.fs.make_dir(&real) {
            Ok(()) => {
                self.ctx.stats.changed.store(true, Ordering::Release);
                self.reply(257, &format!("\"{}\" created.", vpath.replace('"', "\"\"")))
            }
            Err(_) => self.reply(550, "Can't create the folder."),
        }
    }

    fn rnfr(&mut self, arg: &str) -> io::Result<()> {
        self.rename_from = None;
        let (_, real) = match self.target(arg) {
            Ok(t) => t,
            Err(d) => return self.deny(d),
        };
        if let Err(d) = self.policy().read(&real) {
            return self.deny(d);
        }
        let Some(entry) = self.lookup(&real) else { return self.deny(Denied::NotFound) };
        if let Err(d) = self.policy().change(&real, entry.is_dir) {
            return self.deny(d);
        }
        self.rename_from = Some((real, entry.is_dir));
        self.reply(350, "Send RNTO.")
    }

    fn rnto(&mut self, arg: &str) -> io::Result<()> {
        let Some((from, _)) = self.rename_from.take() else { return self.reply(503, "Send RNFR first.") };
        let (_, to) = match self.target(arg) {
            Ok(t) => t,
            Err(d) => return self.deny(d),
        };
        if let Err(d) = self.policy().write(&to) {
            return self.deny(d);
        }
        if self.lookup(&to).is_some() {
            return self.reply(550, "Something already has that name.");
        }
        match self.ctx.fs.rename(&from, &to) {
            Ok(()) => {
                self.ctx.stats.changed.store(true, Ordering::Release);
                self.reply(250, "Renamed.")
            }
            Err(_) => self.reply(550, "Can't rename it."),
        }
    }
}

/// Copies `from` to `to` in chunks until the end, the server stopping, or
/// [`DATA_STALL_LIMIT`] without progress.
fn pump(from: &mut dyn Read, to: &mut dyn Write, ctx: &Ctx) -> io::Result<u64> {
    let mut buf = vec![0u8; CHUNK];
    let mut total = 0u64;
    let mut last_progress = Instant::now();
    loop {
        if ctx.shutdown.load(Ordering::Acquire) {
            return Err(io::Error::other("server stopped"));
        }
        let n = match from.read(&mut buf) {
            Ok(0) => return Ok(total),
            Ok(n) => n,
            Err(e) if is_timeout(&e) => {
                if last_progress.elapsed() >= DATA_STALL_LIMIT {
                    return Err(e);
                }
                continue;
            }
            Err(e) => return Err(e),
        };
        to.write_all(&buf[..n])?;
        total += n as u64;
        last_progress = Instant::now();
    }
}

/// Compares in time that doesn't depend on where the bytes differ.
fn same(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}
