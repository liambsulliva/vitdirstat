//! Crash-safe file writes and the recovery that goes with them.
//!
//! A write goes through four steps, each of which can be cut off by a
//! crash, a power loss or a full card:
//!
//! 1. write the new bytes to `<path>.tmp` and flush them to the card;
//! 2. move the current file, if any, to `<path>.bak`. On the Vita, std's
//!    rename onto an existing file deletes the destination and then
//!    renames, which leaves a moment with neither; moving the old file
//!    aside first keeps a named copy throughout;
//! 3. rename `<path>.tmp` to `<path>`;
//! 4. remove `<path>.bak`.
//!
//! At every point at least one of the three names holds a complete
//! version, old or new. [`read`] takes the first one that passes the
//! caller's check, in the order `<path>`, `<path>.tmp`, `<path>.bak`, and
//! puts it back at `<path>`. A `.tmp` only passes when it's complete,
//! because the check (the cache's checksum) fails on a torn file.

use std::io;

/// The file operations a write needs, so tests can cut them off.
pub trait Fs {
    /// Creates or truncates `path`, writes `bytes` and flushes them to the
    /// card before returning.
    fn write_synced(&mut self, path: &str, bytes: &[u8]) -> io::Result<()>;
    fn read(&mut self, path: &str) -> io::Result<Vec<u8>>;
    fn rename(&mut self, from: &str, to: &str) -> io::Result<()>;
    fn remove(&mut self, path: &str) -> io::Result<()>;
    fn exists(&mut self, path: &str) -> bool;
}

/// The real file system.
pub struct Disk;

impl Fs for Disk {
    fn write_synced(&mut self, path: &str, bytes: &[u8]) -> io::Result<()> {
        use std::io::Write;
        let mut f = std::fs::File::create(path)?;
        f.write_all(bytes)?;
        f.sync_all()
    }

    fn read(&mut self, path: &str) -> io::Result<Vec<u8>> {
        std::fs::read(path)
    }

    fn rename(&mut self, from: &str, to: &str) -> io::Result<()> {
        std::fs::rename(from, to)
    }

    fn remove(&mut self, path: &str) -> io::Result<()> {
        std::fs::remove_file(path)
    }

    fn exists(&mut self, path: &str) -> bool {
        std::fs::metadata(path).is_ok()
    }
}

fn tmp(path: &str) -> String {
    format!("{path}.tmp")
}

fn bak(path: &str) -> String {
    format!("{path}.bak")
}

/// Replaces `path` with `bytes` so that a crash at any step leaves a
/// complete old or new version for [`read`] to find.
pub fn write(fs: &mut dyn Fs, path: &str, bytes: &[u8]) -> io::Result<()> {
    let (tmp, bak) = (tmp(path), bak(path));
    if let Err(e) = fs.write_synced(&tmp, bytes) {
        // A partial .tmp on a full card holds the space that's missing;
        // give it back so the card isn't left with less than before.
        let _ = fs.remove(&tmp);
        return Err(e);
    }
    if fs.exists(path) {
        // A .bak left by an earlier crash is older than `path`; drop it.
        if fs.exists(&bak) {
            fs.remove(&bak)?;
        }
        fs.rename(path, &bak)?;
    }
    fs.rename(&tmp, path)?;
    if fs.exists(&bak) {
        fs.remove(&bak)?;
    }
    Ok(())
}

/// Puts `path` back in order after a crash, judging only by which names
/// exist, since the write order says how far it got:
///
/// - `.tmp` with no `.bak`: the crash came during or right after writing
///   it, so it may be partial; it goes, and `path` (old or absent) stays.
/// - `.tmp` and `.bak` but no `path`: the old version had been moved
///   aside and the flushed `.tmp` is complete; it becomes `path`.
/// - `path` and `.bak`: the swap finished; `.bak` goes.
/// - `.bak` alone: it's the only version; it becomes `path` again.
///
/// Files that carry their own check, such as the cache, still go through
/// [`read`], which also catches damage after the fact.
pub fn recover(fs: &mut dyn Fs, path: &str) {
    let (tmp, bak) = (tmp(path), bak(path));
    let (has_path, has_tmp, has_bak) = (fs.exists(path), fs.exists(&tmp), fs.exists(&bak));
    match (has_path, has_tmp, has_bak) {
        (false, true, true) => {
            if fs.rename(&tmp, path).is_ok() {
                let _ = fs.remove(&bak);
            }
        }
        (_, true, false) => {
            let _ = fs.remove(&tmp);
        }
        (true, _, true) => {
            let _ = fs.remove(&bak);
            if has_tmp {
                let _ = fs.remove(&tmp);
            }
        }
        (false, false, true) => {
            let _ = fs.rename(&bak, path);
        }
        _ => {}
    }
}

/// The newest complete version of `path`: the first of `path`,
/// `<path>.tmp` and `<path>.bak` whose bytes `valid` accepts. A version
/// found under another name is moved back to `path`, and leftovers are
/// cleared, so the next write starts clean. `None` when no version is
/// valid.
pub fn read(fs: &mut dyn Fs, path: &str, valid: &dyn Fn(&[u8]) -> bool) -> Option<Vec<u8>> {
    read_decoded(fs, path, |bytes| valid(&bytes).then_some(bytes))
}

pub fn read_decoded<T>(fs: &mut dyn Fs, path: &str, mut decode: impl FnMut(Vec<u8>) -> Option<T>) -> Option<T> {
    let (tmp, bak) = (tmp(path), bak(path));
    for name in [path, tmp.as_str(), bak.as_str()] {
        let Ok(bytes) = fs.read(name) else { continue };
        let Some(decoded) = decode(bytes) else { continue };
        if name != path {
            let _ = fs.remove(path);
            if fs.rename(name, path).is_err() {
                // Still usable this time; the next write repairs the names.
                return Some(decoded);
            }
        }
        for leftover in [&tmp, &bak] {
            if fs.exists(leftover) {
                let _ = fs.remove(leftover);
            }
        }
        return Some(decoded);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    /// An in-memory card that loses power after `budget` operations: the
    /// operation that runs out of budget fails, and so does everything
    /// after it. With `tear`, the failing write leaves half its bytes, as
    /// a cut during a write can.
    #[derive(Clone, Default)]
    struct Card {
        files: BTreeMap<String, Vec<u8>>,
        budget: Option<usize>,
        tear: bool,
        full: bool,
        /// Bytes the card holds in all; a write past it fails as ENOSPC
        /// after filling what's left, as a real card does.
        capacity: Option<usize>,
    }

    impl Card {
        fn used(&self) -> usize {
            self.files.values().map(Vec::len).sum()
        }

        fn spend(&mut self) -> io::Result<()> {
            match self.budget {
                Some(0) => Err(io::Error::other("power lost")),
                Some(ref mut n) => {
                    *n -= 1;
                    Ok(())
                }
                None => Ok(()),
            }
        }
    }

    impl Fs for Card {
        fn write_synced(&mut self, path: &str, bytes: &[u8]) -> io::Result<()> {
            if self.full {
                self.files.insert(path.into(), bytes[..bytes.len() / 3].to_vec());
                return Err(io::Error::other("card full"));
            }
            if let Err(e) = self.spend() {
                if self.tear {
                    self.files.insert(path.into(), bytes[..bytes.len() / 2].to_vec());
                }
                return Err(e);
            }
            if let Some(capacity) = self.capacity {
                let room = capacity.saturating_sub(self.used() - self.files.get(path).map_or(0, Vec::len));
                if bytes.len() > room {
                    self.files.insert(path.into(), bytes[..room].to_vec());
                    return Err(io::Error::from_raw_os_error(28));
                }
            }
            self.files.insert(path.into(), bytes.to_vec());
            Ok(())
        }

        fn read(&mut self, path: &str) -> io::Result<Vec<u8>> {
            self.files.get(path).cloned().ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))
        }

        fn rename(&mut self, from: &str, to: &str) -> io::Result<()> {
            self.spend()?;
            if self.files.contains_key(to) {
                // Stricter than the Vita, which deletes the destination
                // first: the store must never rely on that.
                return Err(io::Error::other("rename onto an existing file"));
            }
            let bytes = self.files.remove(from).ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
            self.files.insert(to.into(), bytes);
            Ok(())
        }

        fn remove(&mut self, path: &str) -> io::Result<()> {
            self.spend()?;
            self.files.remove(path).map(|_| ()).ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))
        }

        fn exists(&mut self, path: &str) -> bool {
            self.files.contains_key(path)
        }
    }

    /// A stand-in for the cache's checksum: a version is a fixed-length
    /// run of one repeated byte, so any torn copy fails.
    fn version(tag: u8) -> Vec<u8> {
        vec![tag; 64]
    }

    fn valid(b: &[u8]) -> bool {
        b.len() == 64 && b.iter().all(|&x| x == b[0])
    }

    const PATH: &str = "ux0:data/VitDirStat/cache-ux0.bin";

    #[test]
    fn recovery_returns_the_tree_it_checked() {
        use vitdirstat_core::{Tree, snapshot};

        let mut tree = Tree::new("ux0:", 32768);
        tree.add_file(0, "large", 3 << 30);
        let meta = snapshot::Meta { scanned_at: 123, ..Default::default() };
        let bytes = snapshot::encode(&tree, &meta);
        for repairs in 0..=2 {
            let mut card = Card::default();
            let names = [PATH.to_string(), tmp(PATH), bak(PATH)];
            for name in &names[..repairs] {
                card.files.insert(name.clone(), bytes[..bytes.len() / 2].to_vec());
            }
            card.files.insert(names[repairs].clone(), bytes.clone());
            let mut calls = 0;
            let (restored, stamp) = read_decoded(&mut card, PATH, |b| {
                calls += 1;
                snapshot::decode(&b).ok()
            }).unwrap();
            assert_eq!(calls, repairs + 1);
            assert_eq!(restored, tree);
            assert_eq!(stamp, meta);
            assert_eq!(card.files.len(), 1);
            assert_eq!(card.files[PATH], bytes);
        }
    }

    /// Cuts the power after every possible number of operations in a write
    /// over an existing version, with and without a torn last write, and
    /// checks that the next launch reads the old or the new version, never
    /// nothing and never a mix.
    #[test]
    fn a_write_cut_at_any_step_leaves_old_or_new() {
        for tear in [false, true] {
            for budget in 0..8 {
                let mut card = Card::default();
                write(&mut card, PATH, &version(1)).unwrap();
                card.budget = Some(budget);
                card.tear = tear;
                let finished = write(&mut card, PATH, &version(2)).is_ok();
                card.budget = None;
                let got = read(&mut card, PATH, &valid).expect("no version survived");
                assert!(got == version(1) || got == version(2), "budget {budget}: mixed bytes");
                if finished {
                    assert_eq!(got, version(2), "budget {budget}: a finished write was lost");
                }
                // Recovery left only the file itself.
                assert_eq!(card.files.keys().collect::<Vec<_>>(), [PATH], "budget {budget}, tear {tear}");
                // And the next write works from there.
                write(&mut card, PATH, &version(3)).unwrap();
                assert_eq!(read(&mut card, PATH, &valid), Some(version(3)));
            }
        }
    }

    /// Recovery by names alone, for files without a checksum such as the
    /// reports: after a cut at any step, `path` holds the complete old or
    /// new version, never a torn one, and no leftovers remain.
    #[test]
    fn recover_by_names_after_a_cut_at_any_step() {
        for tear in [false, true] {
            for budget in 0..8 {
                for first in [false, true] {
                    let mut card = Card::default();
                    if !first {
                        write(&mut card, PATH, &version(1)).unwrap();
                    }
                    card.budget = Some(budget);
                    card.tear = tear;
                    let finished = write(&mut card, PATH, &version(2)).is_ok();
                    card.budget = None;
                    recover(&mut card, PATH);
                    let left: Vec<_> = card.files.keys().cloned().collect();
                    match card.files.get(PATH) {
                        Some(b) => assert!(valid(b), "budget {budget}, tear {tear}: torn file in place"),
                        None => assert!(first && !finished, "budget {budget}: the old version vanished"),
                    }
                    if finished {
                        assert_eq!(card.files.get(PATH), Some(&version(2)));
                    }
                    assert!(left.iter().all(|k| k == PATH), "leftovers {left:?}");
                }
            }
        }
    }

    /// The same for the first write ever: a cut leaves no file or the new
    /// one, and recovery never returns torn bytes.
    #[test]
    fn a_first_write_cut_short_leaves_nothing_or_new() {
        for tear in [false, true] {
            for budget in 0..4 {
                let mut card = Card { budget: Some(budget), tear, ..Card::default() };
                let finished = write(&mut card, PATH, &version(7)).is_ok();
                card.budget = None;
                let got = read(&mut card, PATH, &valid);
                if finished {
                    assert_eq!(got, Some(version(7)));
                } else {
                    assert!(got.is_none() || got == Some(version(7)), "budget {budget}");
                }
            }
        }
    }

    /// A full card fails the write part-way; the old version stays.
    #[test]
    fn a_full_card_keeps_the_old_version() {
        let mut card = Card::default();
        write(&mut card, PATH, &version(1)).unwrap();
        card.full = true;
        assert!(write(&mut card, PATH, &version(2)).is_err());
        card.full = false;
        assert_eq!(read(&mut card, PATH, &valid), Some(version(1)));
    }

    /// A card with room for the old version but not a second copy beside
    /// it: the write fails as full, the old version stays, and the
    /// partial temporary file is gone, so the space it took comes back.
    #[test]
    fn a_nearly_full_card_keeps_the_old_version_and_its_headroom() {
        let mut card = Card { capacity: Some(64 + 40), ..Card::default() };
        write(&mut card, PATH, &version(1)).unwrap();
        let free_before = 104 - card.used();
        let err = write(&mut card, PATH, &version(2)).unwrap_err();
        assert_eq!(err.raw_os_error(), Some(28));
        assert_eq!(read(&mut card, PATH, &valid), Some(version(1)));
        assert_eq!(104 - card.used(), free_before, "the failed write kept space");
        assert_eq!(card.files.len(), 1);
    }

    /// Zero bytes free: even the first byte of the temporary copy fails,
    /// and nothing changes.
    #[test]
    fn zero_headroom_changes_nothing() {
        let mut card = Card { capacity: Some(64), ..Card::default() };
        write(&mut card, PATH, &version(1)).unwrap();
        assert_eq!(card.used(), 64);
        assert!(write(&mut card, PATH, &version(2)).is_err());
        assert_eq!(card.used(), 64);
        assert_eq!(read(&mut card, PATH, &valid), Some(version(1)));
    }

    /// Exactly enough room for both copies at once: the write succeeds and
    /// leaves one file.
    #[test]
    fn exactly_enough_room_succeeds() {
        let mut card = Card { capacity: Some(128), ..Card::default() };
        write(&mut card, PATH, &version(1)).unwrap();
        write(&mut card, PATH, &version(2)).unwrap();
        assert_eq!(read(&mut card, PATH, &valid), Some(version(2)));
        assert_eq!(card.used(), 64);
    }

    /// Bytes that rot after a good write fail the check, and the read
    /// falls back to nothing rather than handing back damaged data.
    #[test]
    fn silent_corruption_is_refused() {
        let mut card = Card::default();
        write(&mut card, PATH, &version(4)).unwrap();
        card.files.get_mut(PATH).unwrap()[10] ^= 0x40;
        assert_eq!(read(&mut card, PATH, &valid), None);
    }

    /// Leftovers from two different crashes at once: the newest complete
    /// copy wins and the rest is cleared.
    #[test]
    fn stale_leftovers_are_cleared() {
        let mut card = Card::default();
        card.files.insert(format!("{PATH}.bak"), version(1));
        card.files.insert(format!("{PATH}.tmp"), version(2)[..10].to_vec());
        card.files.insert(PATH.into(), version(3));
        assert_eq!(read(&mut card, PATH, &valid), Some(version(3)));
        assert_eq!(card.files.len(), 1);
    }

    /// Real files on the host, many threads writing the same path through
    /// a lock as the app does: every read sees one complete version.
    #[test]
    fn locked_writers_on_disk_never_tear() {
        use std::sync::{Arc, Mutex};
        let dir = std::env::temp_dir().join(format!("vitdirstat-store-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("cache.bin").to_string_lossy().into_owned();
        let lock = Arc::new(Mutex::new(()));
        let threads: Vec<_> = (1..=8u8)
            .map(|tag| {
                let (lock, path) = (Arc::clone(&lock), path.clone());
                std::thread::spawn(move || {
                    for _ in 0..25 {
                        let _held = lock.lock().unwrap();
                        write(&mut Disk, &path, &version(tag)).unwrap();
                        let got = read(&mut Disk, &path, &valid).unwrap();
                        assert!(valid(&got));
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        assert!(valid(&read(&mut Disk, &path, &valid).unwrap()));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A report of 16 MB goes to the card as one write of the whole file,
    /// plus the renames: never a write per row.
    #[test]
    fn a_large_file_is_one_write() {
        #[derive(Default)]
        struct Counting {
            card: Card,
            writes: usize,
        }
        impl Fs for Counting {
            fn write_synced(&mut self, path: &str, bytes: &[u8]) -> io::Result<()> {
                self.writes += 1;
                self.card.write_synced(path, bytes)
            }
            fn read(&mut self, path: &str) -> io::Result<Vec<u8>> {
                self.card.read(path)
            }
            fn rename(&mut self, from: &str, to: &str) -> io::Result<()> {
                self.card.rename(from, to)
            }
            fn remove(&mut self, path: &str) -> io::Result<()> {
                self.card.remove(path)
            }
            fn exists(&mut self, path: &str) -> bool {
                self.card.exists(path)
            }
        }
        let mut fs = Counting::default();
        let csv = vec![b'x'; 16 << 20];
        write(&mut fs, "ux0:data/VitDirStat/reports/2026-11-30.csv", &csv).unwrap();
        write(&mut fs, "ux0:data/VitDirStat/reports/2026-11-30.csv", &csv).unwrap();
        assert_eq!(fs.writes, 2, "one write per report save");
    }
}
