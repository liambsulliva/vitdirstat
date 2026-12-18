//! The server end to end over loopback, against temporary folders that
//! stand in for ux0, uma0 and ur0.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, MutexGuard};
use std::time::{Duration, Instant};

use super::*;
use crate::usb::lock;

static NEXT: AtomicU32 = AtomicU32::new(0);

struct Card {
    dir: PathBuf,
    server: Option<Server>,
    /// USB mode's lock is process-wide; cards take turns with its tests.
    _serial: MutexGuard<'static, ()>,
}

impl Card {
    fn new(pin: Option<&str>, ur0: Ur0Access) -> Card {
        Card::with_fs(pin, ur0, |fs| Arc::new(fs))
    }

    fn with_fs(pin: Option<&str>, ur0: Ur0Access, wrap: impl FnOnce(HostFs) -> Arc<dyn FtpFs>) -> Card {
        let serial = lock::TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("vdst-ftp-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&dir);
        for d in ["ux0", "uma0", "ur0"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        std::fs::create_dir_all(dir.join("ux0/tai")).unwrap();
        std::fs::write(dir.join("ux0/tai/config.txt"), b"*KERNEL\n").unwrap();
        std::fs::create_dir_all(dir.join("ux0/data/sample")).unwrap();
        std::fs::write(dir.join("ux0/data/sample/notes.txt"), b"hello").unwrap();
        std::fs::write(dir.join("ur0/temp.txt"), b"system").unwrap();
        std::fs::create_dir_all(dir.join("ux0/data/VitDirStat")).unwrap();
        std::fs::write(dir.join("ux0/data/VitDirStat/settings.toml"), b"ftp_sign_in = \"pin\"\n").unwrap();
        let roots = ["ux0:", "uma0:", "ur0:"].iter().map(|d| (d.to_string(), dir.join(d.trim_end_matches(':')))).collect();
        let cfg = Config {
            bind: Ipv4Addr::LOCALHOST,
            port: 0,
            pin: pin.map(String::from),
            devices: vec!["ux0:".into(), "uma0:".into(), "ur0:".into()],
            ur0,
        };
        let server = Server::start(cfg, wrap(HostFs { roots }), Arc::new(Rules::builtin())).unwrap();
        Card { dir, server: Some(server), _serial: serial }
    }

    fn client(&self) -> Client {
        let s = TcpStream::connect(("127.0.0.1", self.server.as_ref().unwrap().port())).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let mut c = Client { w: s.try_clone().unwrap(), r: BufReader::new(s) };
        assert_eq!(c.read().0, 220);
        c
    }

    fn signed_in(&self) -> Client {
        let mut c = self.client();
        c.cmd("USER anyone");
        assert_eq!(c.cmd("PASS 123456").0, 230);
        c
    }

    fn path(&self, p: &str) -> PathBuf {
        self.dir.join(p)
    }
}

impl Drop for Card {
    fn drop(&mut self) {
        drop(self.server.take());
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

struct Client {
    w: TcpStream,
    r: BufReader<TcpStream>,
}

impl Client {
    fn read(&mut self) -> (u16, String) {
        loop {
            let mut line = String::new();
            self.r.read_line(&mut line).unwrap();
            if line.as_bytes().get(3) == Some(&b'-') || line.starts_with(' ') {
                continue;
            }
            return (line[..3].parse().unwrap(), line[4..].trim_end().to_string());
        }
    }

    fn cmd(&mut self, line: &str) -> (u16, String) {
        self.w.write_all(format!("{line}\r\n").as_bytes()).unwrap();
        self.read()
    }

    fn data(&mut self) -> TcpStream {
        let (code, text) = self.cmd("EPSV");
        assert_eq!(code, 229, "{text}");
        let port: u16 = text.split("|||").nth(1).unwrap().trim_end_matches(['|', ')']).parse().unwrap();
        TcpStream::connect(("127.0.0.1", port)).unwrap()
    }

    /// Runs a command that sends data back and returns it with the final reply.
    fn fetch(&mut self, line: &str) -> (u16, Vec<u8>) {
        let mut d = self.data();
        let (code, text) = self.cmd(line);
        if code != 150 {
            return (code, text.into_bytes());
        }
        let mut body = Vec::new();
        d.read_to_end(&mut body).unwrap();
        (self.read().0, body)
    }

    fn upload(&mut self, name: &str, bytes: &[u8]) -> (u16, String) {
        let mut d = self.data();
        let (code, text) = self.cmd(&format!("STOR {name}"));
        if code != 150 {
            return (code, text);
        }
        d.write_all(bytes).unwrap();
        drop(d);
        self.read()
    }
}

#[test]
fn pin_is_the_password_with_any_username() {
    let card = Card::new(Some("123456"), Ur0Access::Hidden);
    let mut c = card.client();
    assert_eq!(c.cmd("LIST").0, 530);
    c.cmd("USER whoever");
    assert_eq!(c.cmd("PASS 000000").0, 530);
    c.cmd("USER someone-else");
    assert_eq!(c.cmd("PASS 123456").0, 230);
}

#[test]
fn too_many_wrong_pins_drop_the_connection() {
    let card = Card::new(Some("123456"), Ur0Access::Hidden);
    let mut c = card.client();
    for _ in 0..4 {
        assert_eq!(c.cmd("PASS 1").0, 530);
    }
    assert_eq!(c.cmd("PASS 1").0, 421);
}

#[test]
fn open_mode_takes_any_password() {
    let card = Card::new(None, Ur0Access::Hidden);
    let mut c = card.client();
    c.cmd("USER x");
    assert_eq!(c.cmd("PASS anything").0, 230);
}

#[test]
fn root_lists_devices_and_hides_ur0() {
    let card = Card::new(Some("123456"), Ur0Access::Hidden);
    let mut c = card.signed_in();
    let (code, body) = c.fetch("NLST");
    assert_eq!(code, 226);
    assert_eq!(String::from_utf8(body).unwrap(), "ux0:\r\numa0:\r\n");
    assert_eq!(c.cmd("CWD /ur0:").0, 550);
}

#[test]
fn ur0_shown_is_read_only() {
    let card = Card::new(Some("123456"), Ur0Access::ReadOnly);
    let mut c = card.signed_in();
    assert!(String::from_utf8(c.fetch("NLST /").1).unwrap().contains("ur0:"));
    assert_eq!(c.fetch("RETR /ur0:/temp.txt"), (226, b"system".to_vec()));
    let (code, text) = c.upload("/ur0:/new.txt", b"x");
    assert_eq!((code, text.as_str()), (550, "ur0 is read-only."));
    assert_eq!(c.cmd("DELE /ur0:/temp.txt").0, 550);
    assert!(card.path("ur0/temp.txt").exists());
}

#[test]
fn navigation_pwd_cwd_size() {
    let card = Card::new(Some("123456"), Ur0Access::Hidden);
    let mut c = card.signed_in();
    assert_eq!(c.cmd("PWD"), (257, "\"/\" is the current folder.".into()));
    assert_eq!(c.cmd("CWD ux0:/data").0, 250);
    assert_eq!(c.cmd("CWD sample").0, 250);
    assert_eq!(c.cmd("PWD").1, "\"/ux0:/data/sample\" is the current folder.");
    assert_eq!(c.cmd("SIZE notes.txt"), (213, "5".into()));
    assert_eq!(c.cmd("CDUP").0, 250);
    assert_eq!(c.cmd("CWD ../..").0, 250);
    assert_eq!(c.cmd("CWD ..").0, 550);
    assert_eq!(c.cmd("CWD /ux0:/missing").0, 550);
    let (code, body) = c.fetch("LIST /ux0:/data/sample");
    assert_eq!(code, 226);
    let listing = String::from_utf8(body).unwrap();
    assert!(listing.starts_with("-rw-r--r--") && listing.trim_end().ends_with(" 5 Jan  1 00:00 notes.txt"), "{listing}");
}

#[test]
fn downloads_stream_the_whole_file() {
    let card = Card::new(Some("123456"), Ur0Access::Hidden);
    let big: Vec<u8> = (0..5 * 1024 * 1024 + 17).map(|i| (i * 31 % 251) as u8).collect();
    std::fs::write(card.path("ux0/data/big.bin"), &big).unwrap();
    let mut c = card.signed_in();
    let (code, body) = c.fetch("RETR /ux0:/data/big.bin");
    assert_eq!(code, 226);
    assert!(body == big);
}

#[test]
fn uploads_land_whole_and_leave_no_partial() {
    let card = Card::new(Some("123456"), Ur0Access::Hidden);
    let mut c = card.signed_in();
    c.cmd("CWD /ux0:/data");
    let body: Vec<u8> = (0..300_000u32).map(|i| i as u8).collect();
    assert_eq!(c.upload("up.bin", &body).0, 226);
    assert_eq!(std::fs::read(card.path("ux0/data/up.bin")).unwrap(), body);
    assert_eq!(c.upload("up.bin", b"second").0, 226);
    assert_eq!(std::fs::read(card.path("ux0/data/up.bin")).unwrap(), b"second");
    let names: Vec<String> = std::fs::read_dir(card.path("ux0/data")).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into()).collect();
    assert!(!names.iter().any(|n| n.contains("vdst-upload")), "{names:?}");
    assert!(card.server.as_ref().unwrap().stats().changed.load(Ordering::Acquire));
}

#[test]
fn a_client_that_quits_mid_upload_leaves_the_old_file() {
    let card = Card::new(Some("123456"), Ur0Access::Hidden);
    let path = card.path("ux0/data/keep.bin");
    for abort in [false, true] {
        std::fs::write(&path, b"the old file").unwrap();
        let mut c = card.signed_in();
        let mut d = c.data();
        assert_eq!(c.cmd("STOR /ux0:/data/keep.bin").0, 150);
        d.write_all(&[7u8; 100_000]).unwrap();
        if abort {
            c.w.write_all(b"ABOR\r\n").unwrap();
            drop(d);
            assert_eq!(c.read().0, 426);
            assert_eq!(c.read().0, 226);
        } else {
            drop(d);
            drop(c);
            std::thread::sleep(Duration::from_millis(600));
        }
        assert_eq!(std::fs::read(&path).unwrap(), b"the old file");
        let names: Vec<String> = std::fs::read_dir(card.path("ux0/data")).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into()).collect();
        assert!(!names.iter().any(|n| n.contains("vdst-")), "{names:?}");
    }
}

#[test]
fn stopping_mid_upload_removes_the_partial() {
    let mut card = Card::new(Some("123456"), Ur0Access::Hidden);
    let mut c = card.signed_in();
    let mut d = c.data();
    assert_eq!(c.cmd("STOR /ux0:/data/cut.bin").0, 150);
    d.write_all(&[7u8; 100_000]).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    let stats = card.server.as_ref().unwrap().stats();
    assert_eq!(stats.transfers.load(Ordering::Acquire), 1);
    assert_eq!(stats.clients.load(Ordering::Acquire), 1);
    card.server.take().unwrap().stop();
    let names: Vec<String> = std::fs::read_dir(card.path("ux0/data")).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into()).collect();
    assert!(!names.iter().any(|n| n.starts_with("cut.bin")), "{names:?}");
}

#[test]
fn locked_items_cannot_be_deleted_renamed_or_overwritten() {
    let card = Card::new(Some("123456"), Ur0Access::Hidden);
    let mut c = card.signed_in();
    let locked = (550, "VitDirStat locks this item.".to_string());
    assert_eq!(c.cmd("DELE /ux0:/tai/config.txt"), locked);
    assert_eq!(c.cmd("RNFR /ux0:/tai/config.txt"), locked);
    assert_eq!(c.cmd("RMD /ux0:/tai"), locked);
    assert_eq!(c.upload("/ux0:/tai/config.txt", b"evil"), locked);
    assert_eq!(c.cmd("RMD /ux0:").0, 550);
    assert_eq!(std::fs::read(card.path("ux0/tai/config.txt")).unwrap(), b"*KERNEL\n");
}

#[test]
fn delete_rename_and_folders() {
    let card = Card::new(Some("123456"), Ur0Access::Hidden);
    let mut c = card.signed_in();
    c.cmd("CWD /ux0:/data");
    assert_eq!(c.cmd("MKD made").0, 257);
    assert!(card.path("ux0/data/made").is_dir());
    assert_eq!(c.cmd("RNFR sample/notes.txt").0, 350);
    assert_eq!(c.cmd("RNTO made/moved.txt").0, 250);
    assert_eq!(std::fs::read(card.path("ux0/data/made/moved.txt")).unwrap(), b"hello");
    assert_eq!(c.cmd("RNTO other.txt").0, 503);
    assert_eq!(c.cmd("RMD made").0, 550);
    assert_eq!(c.cmd("DELE made/moved.txt").0, 250);
    assert_eq!(c.cmd("RMD made").0, 250);
    assert!(!card.path("ux0/data/made").exists());
}

#[test]
fn usb_device_is_hidden_and_refused() {
    let card = Card::new(Some("123456"), Ur0Access::Hidden);
    let claim = lock::claim("ux0").unwrap();
    let mut c = card.signed_in();
    assert_eq!(String::from_utf8(c.fetch("NLST").1).unwrap(), "uma0:\r\n");
    assert_eq!(c.cmd("CWD /ux0:/data"), (550, "ux0 is connected over USB.".into()));
    assert_eq!(c.cmd("SIZE /ux0:/data/sample/notes.txt").0, 550);
    drop(claim);
    assert_eq!(c.cmd("CWD /ux0:/data").0, 250);
}

#[test]
fn pins_are_six_digits_and_need_a_working_random_source() {
    // A draw past the last whole million is thrown away.
    let mut n = 0u32;
    let pin = make_pin(|| {
        n += 1;
        Some(if n == 1 { u32::MAX } else { 42 })
    });
    assert_eq!(pin.as_deref(), Some("000042"));
    assert_eq!(make_pin(|| None), None);
}

#[test]
fn usb_mode_ends_a_stalled_download_and_gets_the_device() {
    let card = Card::new(Some("123456"), Ur0Access::Hidden);
    // Bigger than any loopback socket buffer, so the server can't hand the
    // whole file to the kernel and finish while nobody reads.
    std::fs::write(card.path("ux0/data/big.bin"), vec![1u8; 48 * 1024 * 1024]).unwrap();
    let mut c = card.signed_in();
    let mut d = c.data();
    assert_eq!(c.cmd("RETR /ux0:/data/big.bin").0, 150);
    let mut first = [0u8; 1024];
    d.read_exact(&mut first).unwrap();
    // The client stops reading. USB mode claims the device and waits.
    let claim = lock::claim("ux0").unwrap();
    assert!(claim.drain(Duration::from_secs(3)).is_ok(), "the stalled download kept the device");
    let mut rest = Vec::new();
    let _ = d.read_to_end(&mut rest);
    assert!(rest.len() + 1024 < 48 * 1024 * 1024);
    assert_eq!(c.read().0, 426);
}

#[test]
fn usb_mode_ends_a_stalled_upload_and_leaves_no_partial() {
    let card = Card::new(Some("123456"), Ur0Access::Hidden);
    let mut c = card.signed_in();
    let mut d = c.data();
    assert_eq!(c.cmd("STOR /ux0:/data/slow.bin").0, 150);
    d.write_all(&[3u8; 4096]).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    let claim = lock::claim("ux0").unwrap();
    assert!(claim.drain(Duration::from_secs(3)).is_ok(), "the stalled upload kept the device");
    assert_eq!(c.read().0, 426);
    drop(claim);
    let names: Vec<String> = std::fs::read_dir(card.path("ux0/data")).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into()).collect();
    assert!(!names.iter().any(|n| n.starts_with("slow.bin")), "{names:?}");
}

#[test]
fn own_folder_takes_no_writes_but_can_be_read() {
    let card = Card::new(Some("123456"), Ur0Access::Hidden);
    let mut c = card.signed_in();
    let own = (550, "VitDirStat keeps its journal and settings here.".to_string());
    assert_eq!(c.upload("/ux0:/data/VitDirStat/settings.toml", b"ftp_sign_in = \"open\"\n"), own);
    assert_eq!(c.upload("/ux0:/DATA/vitdirstat/journal.bin", b"forged"), own);
    assert_eq!(c.upload("/ux0:/data/VitDirStat/trace", b"dry"), own);
    assert_eq!(c.cmd("DELE /ux0:/data/VitDirStat/settings.toml"), own);
    assert_eq!(c.cmd("MKD /ux0:/data/VitDirStat/x"), own);
    assert_eq!(c.cmd("RNFR /ux0:/data/VitDirStat"), own);
    assert_eq!(c.cmd("RNFR /ux0:/data"), own);
    assert_eq!(c.cmd("RNFR /ux0:/data/sample/notes.txt").0, 350);
    assert_eq!(c.cmd("RNTO /ux0:/data/VitDirStat/notes.txt"), own);
    assert_eq!(c.fetch("RETR /ux0:/data/VitDirStat/settings.toml"), (226, b"ftp_sign_in = \"pin\"\n".to_vec()));
    assert_eq!(std::fs::read(card.path("ux0/data/VitDirStat/settings.toml")).unwrap(), b"ftp_sign_in = \"pin\"\n");
}

#[test]
fn wrong_pins_lock_sign_in_across_connections() {
    let card = Card::new(Some("123456"), Ur0Access::Hidden);
    // Spread over two connections, as a guesser that reconnects would.
    let mut a = card.client();
    for _ in 0..3 {
        assert_eq!(a.cmd("PASS 111111").0, 530);
    }
    let mut b = card.client();
    assert_eq!(b.cmd("PASS 222222").0, 530);
    assert_eq!(b.cmd("PASS 333333").0, 421);
    // Locked: even the right PIN waits.
    let mut c = card.client();
    let (code, text) = c.cmd("PASS 123456");
    assert_eq!(code, 421);
    assert!(text.starts_with("Too many wrong PINs, so try again in"), "{text}");
}

#[test]
fn the_lock_doubles_and_stops_at_a_cap() {
    let now = Instant::now();
    let mut s = SignIns::default();
    let mut locks = Vec::new();
    for _ in 0..(MISSES_PER_LOCK * 12) {
        s.miss(now);
        if s.misses % MISSES_PER_LOCK == 0 {
            locks.push(s.locked_for(now).unwrap().as_secs());
        }
    }
    assert_eq!(&locks[..4], &[30, 60, 120, 240]);
    assert_eq!(*locks.last().unwrap(), 15 * 60);
    assert_eq!(s.locked_for(now + Duration::from_secs(16 * 60)), None);
}

fn closed_soon(c: &mut Client) -> bool {
    c.r.get_ref().set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    let mut line = String::new();
    matches!(c.r.read_line(&mut line), Ok(0) | Err(_))
}

#[test]
fn strangers_cant_fill_the_slots() {
    let card = Card::new(Some("123456"), Ur0Access::Hidden);
    let mut owner = card.signed_in();
    let mut strangers: Vec<Client> = (0..4).map(|_| card.client()).collect();
    // A fifth stranger drops the oldest one, not the signed-in owner.
    let mut late = card.client();
    assert!(closed_soon(&mut strangers[0]), "the oldest stranger kept its slot");
    assert_eq!(owner.cmd("NOOP").0, 200);
    late.cmd("USER owner");
    assert_eq!(late.cmd("PASS 123456").0, 230);
    // With every slot taken, a new owner still gets in by pushing a
    // stranger out.
    let _more: Vec<Client> = (0..3).map(|_| card.client()).collect();
    let mut again = card.client();
    again.cmd("USER owner");
    assert_eq!(again.cmd("PASS 123456").0, 230);
}

/// Host files whose rename of a finished upload into place fails, as on a
/// card that is busy or full.
struct FailingPlace(HostFs);

impl FtpFs for FailingPlace {
    fn list(&self, path: &str) -> io::Result<Vec<FtpEntry>> {
        self.0.list(path)
    }
    fn open(&self, path: &str) -> io::Result<Box<dyn Read + Send>> {
        self.0.open(path)
    }
    fn create(&self, path: &str) -> io::Result<Box<dyn Write + Send>> {
        self.0.create(path)
    }
    fn rename(&self, from: &str, to: &str) -> io::Result<()> {
        if from.ends_with(".vdst-upload") {
            return Err(io::Error::other("card busy"));
        }
        self.0.rename(from, to)
    }
    fn remove_file(&self, path: &str) -> io::Result<()> {
        self.0.remove_file(path)
    }
    fn remove_dir(&self, path: &str) -> io::Result<()> {
        self.0.remove_dir(path)
    }
    fn make_dir(&self, path: &str) -> io::Result<()> {
        self.0.make_dir(path)
    }
}

#[test]
fn a_failed_replace_keeps_the_original() {
    let card = Card::with_fs(Some("123456"), Ur0Access::Hidden, |fs| Arc::new(FailingPlace(fs)));
    let mut c = card.signed_in();
    assert_eq!(c.upload("/ux0:/data/sample/notes.txt", b"new").0, 426);
    assert_eq!(std::fs::read(card.path("ux0/data/sample/notes.txt")).unwrap(), b"hello");
    let names: Vec<String> = std::fs::read_dir(card.path("ux0/data/sample")).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into()).collect();
    assert_eq!(names, vec!["notes.txt".to_string()]);
}

/// What the Tailnet Daemon's FTP forward relies on: over loopback, PASV
/// announces 127.0.0.1 (the forward rewrites it to the tailnet address and
/// binds the same port on the tailnet), and the data connection the forward
/// then opens from 127.0.0.1 is accepted.
#[test]
fn pasv_over_loopback_announces_loopback_for_the_tailnet_forward() {
    let card = Card::new(Some("123456"), Ur0Access::Hidden);
    let mut c = card.signed_in();
    let (code, text) = c.cmd("PASV");
    assert_eq!(code, 227, "{text}");
    let nums: Vec<u16> = text
        .split(['(', ')'])
        .nth(1)
        .unwrap()
        .split(',')
        .map(|n| n.trim().parse().unwrap())
        .collect();
    assert_eq!(&nums[..4], &[127, 0, 0, 1]);
    let port = nums[4] * 256 + nums[5];
    assert!((50100..=50119).contains(&port), "{port}");
    let mut d = TcpStream::connect(("127.0.0.1", port)).unwrap();
    assert_eq!(c.cmd("NLST /").0, 150);
    let mut body = String::new();
    d.read_to_string(&mut body).unwrap();
    assert!(body.contains("ux0:"));
    assert_eq!(c.read().0, 226);
}
