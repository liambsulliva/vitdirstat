//! The server end to end over loopback, against temporary folders that
//! stand in for ux0, uma0 and ur0.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, MutexGuard};
use std::time::Duration;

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
        let roots = ["ux0:", "uma0:", "ur0:"].iter().map(|d| (d.to_string(), dir.join(d.trim_end_matches(':')))).collect();
        let cfg = Config {
            bind: Ipv4Addr::LOCALHOST,
            port: 0,
            pin: pin.map(String::from),
            devices: vec!["ux0:".into(), "uma0:".into(), "ur0:".into()],
            ur0,
        };
        let server = Server::start(cfg, Arc::new(HostFs { roots }), Arc::new(Rules::builtin())).unwrap();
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
    let locked = (550, "Locked. VitDirStat protects this item.".to_string());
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
fn a_download_holds_its_device_against_usb_mode() {
    let card = Card::new(Some("123456"), Ur0Access::Hidden);
    // Bigger than any loopback socket buffer, so the server can't hand the
    // whole file to the kernel and finish while nobody reads.
    std::fs::write(card.path("ux0/data/big.bin"), vec![1u8; 48 * 1024 * 1024]).unwrap();
    let mut c = card.signed_in();
    let mut d = c.data();
    assert_eq!(c.cmd("RETR /ux0:/data/big.bin").0, 150);
    // Read a little so the transfer is under way, then let it stall.
    let mut first = [0u8; 1024];
    d.read_exact(&mut first).unwrap();
    let claim = lock::claim("ux0").unwrap();
    assert!(claim.drain(Duration::from_millis(200)).is_err(), "USB took the device during a download");
    let mut rest = Vec::new();
    d.read_to_end(&mut rest).unwrap();
    assert_eq!(c.read().0, 226);
    assert!(claim.drain(Duration::from_secs(2)).is_ok());
}

#[test]
fn pins_are_six_digits() {
    // A draw past the last whole million is thrown away.
    let mut n = 0u32;
    let pin = make_pin(|| {
        n += 1;
        if n == 1 { u32::MAX } else { 42 }
    });
    assert_eq!(pin, "000042");
}
