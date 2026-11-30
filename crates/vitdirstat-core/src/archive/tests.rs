use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io::{self, Cursor, Read, Write};
use std::rc::Rc;

use super::*;

/// Collects extracted files in memory, keyed by path.
#[derive(Default)]
struct MemSink {
    dirs: Vec<String>,
    files: Rc<RefCell<BTreeMap<String, Vec<u8>>>>,
}

struct MemFile {
    path: String,
    files: Rc<RefCell<BTreeMap<String, Vec<u8>>>>,
}

impl Write for MemFile {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.files.borrow_mut().entry(self.path.clone()).or_default().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Sink for MemSink {
    fn dir(&mut self, path: &str) -> io::Result<()> {
        self.dirs.push(path.to_string());
        Ok(())
    }
    fn file(&mut self, path: &str, _size: u64) -> io::Result<Box<dyn Write>> {
        self.files.borrow_mut().insert(path.to_string(), Vec::new());
        Ok(Box::new(MemFile { path: path.to_string(), files: self.files.clone() }))
    }
}

impl MemSink {
    fn get(&self, path: &str) -> Option<Vec<u8>> {
        self.files.borrow().get(path).cloned()
    }
    fn paths(&self) -> Vec<String> {
        self.files.borrow().keys().cloned().collect()
    }
}

const PLENTY: u64 = 1 << 32;

/// Text that compresses, but not to nothing: a seeded pseudo-random walk
/// over a small alphabet.
fn sample(len: usize, seed: u32) -> Vec<u8> {
    let mut x = seed.wrapping_mul(2_654_435_761).wrapping_add(1);
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            b"abcdefgh \n"[(x % 10) as usize]
        })
        .collect()
}

fn fixture() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("readme.txt", b"made-up fixture\n".to_vec()),
        ("game/eboot.bin", sample(70_000, 1)),
        ("game/data/level1.dat", sample(5_000, 2)),
        ("game/empty.txt", Vec::new()),
    ]
}

fn extract_all(format: Format, bytes: Vec<u8>) -> (MemSink, Extracted) {
    let mut sink = MemSink::default();
    let done = extract(format, Cursor::new(bytes), &mut sink, PLENTY, &Progress::default()).unwrap();
    (sink, done)
}

fn assert_fixture(sink: &MemSink) {
    for (path, data) in fixture() {
        assert_eq!(sink.get(path).as_deref(), Some(&data[..]), "{path}");
    }
}

// Names and paths.

#[test]
fn safe_path_keeps_entries_inside_the_destination() {
    assert_eq!(safe_path("a/b/c.txt").as_deref(), Some("a/b/c.txt"));
    assert_eq!(safe_path("./a//b/").as_deref(), Some("a/b"));
    assert_eq!(safe_path("a\\b\\c.txt").as_deref(), Some("a/b/c.txt"));
    assert_eq!(safe_path("/abs/file").as_deref(), Some("abs/file"));
    assert_eq!(safe_path("../evil"), None);
    assert_eq!(safe_path("a/../../evil"), None);
    assert_eq!(safe_path("ux0:/tai/config.txt"), None);
    assert_eq!(safe_path("C:\\Windows"), None);
    assert_eq!(safe_path(""), None);
    assert_eq!(safe_path("./"), None);
}

#[test]
fn safe_path_replaces_what_exfat_cant_store() {
    assert_eq!(safe_path("what?.txt").as_deref(), Some("what_.txt"));
    assert_eq!(safe_path("a<b>|c*.bin").as_deref(), Some("a_b__c_.bin"));
    assert_eq!(safe_path("dir:name/x").as_deref(), Some("dir_name/x"));
    assert_eq!(safe_path("trailing. /x").as_deref(), Some("trailing/x"));
    assert_eq!(safe_path("...").as_deref(), Some("_"));
    assert_eq!(safe_path("tab\there").as_deref(), Some("tab_here"));
}

#[test]
fn detect_reads_magic_and_falls_back_to_the_name_for_tar() {
    assert_eq!(detect("x.bin", b"PK\x03\x04rest"), Some(Format::Zip));
    assert_eq!(detect("x", b"7z\xBC\xAF\x27\x1C\0\x04"), Some(Format::SevenZ));
    assert_eq!(detect("x", b"Rar!\x1A\x07\x01\x00"), Some(Format::Rar));
    assert_eq!(detect("x", b"Rar!\x1A\x07\x00"), Some(Format::Rar));
    assert_eq!(detect("a.tar.gz", b"\x1F\x8B\x08"), Some(Format::TarGz));
    assert_eq!(detect("a.TGZ", b"\x1F\x8B\x08"), Some(Format::TarGz));
    assert_eq!(detect("a.gz", b"\x1F\x8B\x08"), None);
    assert_eq!(detect("a.tar.bz2", b"BZh9"), Some(Format::TarBz2));
    let mut tar = vec![0u8; 512];
    tar[257..262].copy_from_slice(b"ustar");
    assert_eq!(detect("anything", &tar), Some(Format::Tar));
    assert_eq!(detect("notes.txt", b"hello"), None);
    assert!(is_archive_name("Pack.TAR.BZ2"));
    assert!(!is_archive_name("game.vpk"));
}

#[test]
fn fits_keeps_a_reserve_and_says_what_it_needs() {
    let need = MemoryNeed { dictionary: 64 << 20, working: 8 << 20 };
    assert!(fits(&need, 80 << 20).is_ok());
    assert_eq!(fits(&need, (80 << 20) - 1).unwrap_err(), "Needs 80.0 MB of memory, 80.0 MB free.");
    assert_eq!(fits(&need, 20 << 20).unwrap_err(), "Needs 80.0 MB of memory, 20.0 MB free.");
}

// Zip.

struct MemInput(BTreeMap<String, Vec<u8>>);

impl ZipInput for MemInput {
    fn open(&mut self, item: &ZipItem) -> io::Result<Box<dyn Read>> {
        Ok(Box::new(Cursor::new(self.0[&item.path].clone())))
    }
}

fn make_zip(files: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut items = vec![ZipItem { path: "game".into(), is_dir: true, size: 0 }];
    let mut input = MemInput(BTreeMap::new());
    for (path, data) in files {
        items.push(ZipItem { path: path.to_string(), is_dir: false, size: data.len() as u64 });
        input.0.insert(path.to_string(), data.clone());
    }
    write_zip(Cursor::new(Vec::new()), &items, &mut input, &Progress::default()).unwrap().into_inner()
}

#[test]
fn zip_round_trips_through_write_list_and_extract() {
    let bytes = make_zip(&fixture());
    assert_eq!(detect("pack.zip", &bytes), Some(Format::Zip));
    let listing = list(Format::Zip, Cursor::new(bytes.clone())).unwrap();
    assert_eq!(listing.file_count(), 4);
    assert_eq!(listing.total_size(), fixture().iter().map(|(_, d)| d.len() as u64).sum::<u64>());
    assert!(!listing.solid && !listing.encrypted);
    let eboot = listing.entries.iter().find(|e| e.path == "game/eboot.bin").unwrap();
    assert!(eboot.packed < eboot.size, "deflated");
    let (sink, done) = extract_all(Format::Zip, bytes);
    assert_fixture(&sink);
    assert_eq!(done.files, 4);
    assert!(sink.dirs.contains(&"game".to_string()) && sink.dirs.contains(&"game/data".to_string()));
}

#[test]
fn read_member_reads_one_small_file() {
    let bytes = make_zip(&fixture());
    assert_eq!(read_member(Cursor::new(bytes.clone()), "readme.txt", 1024).unwrap().unwrap(), b"made-up fixture\n");
    assert_eq!(read_member(Cursor::new(bytes.clone()), "missing.txt", 1024).unwrap(), None);
    assert_eq!(read_member(Cursor::new(bytes), "game/eboot.bin", 1024).unwrap(), None, "over the limit");
}

#[test]
fn zip_stores_files_that_are_already_compressed() {
    let png = sample(4000, 9);
    let bytes = make_zip(&[("shot.png", png.clone()), ("notes.txt", png.clone())]);
    let listing = list(Format::Zip, Cursor::new(bytes)).unwrap();
    let packed = |p: &str| listing.entries.iter().find(|e| e.path == p).unwrap().packed;
    assert_eq!(packed("shot.png"), 4000);
    assert!(packed("notes.txt") < 4000);
}

#[test]
fn zip_entries_that_climb_out_are_left_out() {
    let mut zip = ::zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opts = ::zip::write::SimpleFileOptions::default();
    zip.start_file("../../escape.txt", opts).unwrap();
    zip.write_all(b"no").unwrap();
    zip.start_file("ux0:/tai/config.txt", opts).unwrap();
    zip.write_all(b"no").unwrap();
    zip.start_file("ok/inside.txt", opts).unwrap();
    zip.write_all(b"yes").unwrap();
    let bytes = zip.finish().unwrap().into_inner();
    let listing = list(Format::Zip, Cursor::new(bytes.clone())).unwrap();
    assert_eq!(listing.skipped, 2);
    assert_eq!(listing.entries.len(), 1);
    let (sink, done) = extract_all(Format::Zip, bytes);
    assert_eq!(sink.paths(), vec!["ok/inside.txt".to_string()]);
    assert_eq!(done.skipped, 2);
}

#[test]
fn a_cancelled_extract_stops_with_cancelled() {
    let bytes = make_zip(&fixture());
    let progress = Progress::default();
    progress.cancel();
    let mut sink = MemSink::default();
    let err = extract(Format::Zip, Cursor::new(bytes), &mut sink, PLENTY, &progress).unwrap_err();
    assert!(matches!(err, Error::Cancelled), "{err:?}");
}

#[test]
fn progress_counts_every_byte_written() {
    let bytes = make_zip(&fixture());
    let progress = Progress::default();
    let mut sink = MemSink::default();
    extract(Format::Zip, Cursor::new(bytes), &mut sink, PLENTY, &progress).unwrap();
    assert_eq!(progress.written(), fixture().iter().map(|(_, d)| d.len() as u64).sum::<u64>());
}

#[test]
fn garbage_is_corrupt_not_a_panic() {
    let mut bytes = make_zip(&fixture());
    let mid = bytes.len() / 2;
    bytes.truncate(mid);
    assert!(list(Format::Zip, Cursor::new(bytes)).is_err());
    for format in [Format::SevenZ, Format::Rar, Format::Tar, Format::TarGz, Format::TarBz2] {
        let r = list(format, Cursor::new(sample(3000, 4)));
        assert!(r.is_err() || r.unwrap().entries.is_empty(), "{format:?}");
    }
}

// Tar.

fn tar_header(name: &str, size: u64, kind: u8) -> [u8; 512] {
    let mut h = [0u8; 512];
    h[..name.len()].copy_from_slice(name.as_bytes());
    h[100..107].copy_from_slice(b"0000644");
    h[124..135].copy_from_slice(format!("{size:011o}").as_bytes());
    h[156] = kind;
    h[257..263].copy_from_slice(b"ustar\0");
    h[263..265].copy_from_slice(b"00");
    h[148..156].copy_from_slice(b"        ");
    let sum: u32 = h.iter().map(|&b| b as u32).sum();
    h[148..155].copy_from_slice(format!("{sum:06o}\0").as_bytes());
    h
}

fn tar_push(out: &mut Vec<u8>, name: &str, data: &[u8], kind: u8) {
    out.extend_from_slice(&tar_header(name, data.len() as u64, kind));
    out.extend_from_slice(data);
    out.resize(out.len().div_ceil(512) * 512, 0);
}

fn make_tar() -> Vec<u8> {
    let mut out = Vec::new();
    tar_push(&mut out, "game/", b"", b'5');
    for (path, data) in fixture() {
        tar_push(&mut out, path, &data, b'0');
    }
    tar_push(&mut out, "game/link", b"", b'2');
    let long = format!("{}/deep.txt", "d".repeat(120));
    tar_push(&mut out, "././@LongLink", format!("{long}\0").as_bytes(), b'L');
    tar_push(&mut out, "truncated-name", b"long name body", b'0');
    let pax_path = "pax/named by pax.txt";
    let record = format!("path={pax_path}\n");
    let len = record.len() + 3;
    tar_push(&mut out, "PaxHeader", format!("{len} {record}").as_bytes(), b'x');
    tar_push(&mut out, "short", b"pax body", b'0');
    tar_push(&mut out, "../escape", b"no", b'0');
    out.extend_from_slice(&[0u8; 1024]);
    out
}

#[test]
fn tar_reads_ustar_gnu_long_names_and_pax_paths() {
    let bytes = make_tar();
    assert_eq!(detect("x.tar", &bytes), Some(Format::Tar));
    let listing = list(Format::Tar, Cursor::new(bytes.clone())).unwrap();
    assert_eq!(listing.skipped, 2, "the link and the escape");
    let long = format!("{}/deep.txt", "d".repeat(120));
    assert!(listing.entries.iter().any(|e| e.path == long && e.size == 14));
    assert!(listing.entries.iter().any(|e| e.path == "pax/named by pax.txt" && e.size == 8));
    assert!(listing.entries.iter().any(|e| e.path == "game" && e.is_dir));
    let (sink, done) = extract_all(Format::Tar, bytes);
    assert_fixture(&sink);
    assert_eq!(sink.get(&long).unwrap(), b"long name body");
    assert_eq!(sink.get("pax/named by pax.txt").unwrap(), b"pax body");
    assert_eq!(done.files, 6);
    assert_eq!(done.skipped, 2);
}

#[test]
fn tar_gz_and_tar_bz2_extract_the_same_files() {
    let tar = make_tar();
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gz.write_all(&tar).unwrap();
    let gz = gz.finish().unwrap();
    let mut bz = bzip2::write::BzEncoder::new(Vec::new(), bzip2::Compression::default());
    bz.write_all(&tar).unwrap();
    let bz = bz.finish().unwrap();
    assert_eq!(detect("x.tar.gz", &gz), Some(Format::TarGz));
    assert_eq!(detect("x.tar.bz2", &bz), Some(Format::TarBz2));
    for (format, bytes) in [(Format::TarGz, gz), (Format::TarBz2, bz)] {
        let listing = list(format, Cursor::new(bytes.clone())).unwrap();
        assert_eq!(listing.file_count(), 6, "{format:?}");
        assert!(listing.memory.total() > 0);
        let (sink, _) = extract_all(format, bytes);
        assert_fixture(&sink);
    }
}

#[test]
fn a_bad_tar_checksum_is_corrupt() {
    let mut bytes = make_tar();
    bytes[0] ^= 1;
    assert!(matches!(list(Format::Tar, Cursor::new(bytes)), Err(Error::Corrupt(_))));
}

#[test]
fn a_tar_cut_short_is_an_error() {
    let mut bytes = make_tar();
    bytes.truncate(512 + 512 + 100);
    let mut sink = MemSink::default();
    assert!(extract(Format::Tar, Cursor::new(bytes), &mut sink, PLENTY, &Progress::default()).is_err());
}

/// A header whose size, in base-256, is `size`, the way GNU tar writes
/// sizes octal can't hold.
fn tar_header_base256(name: &str, size: u64, kind: u8) -> [u8; 512] {
    let mut h = tar_header(name, 0, kind);
    h[124] = 0x80;
    h[125..128].fill(0);
    h[128..136].copy_from_slice(&size.to_be_bytes());
    h[148..156].copy_from_slice(b"        ");
    let sum: u32 = h.iter().map(|&b| b as u32).sum();
    h[148..155].copy_from_slice(format!("{sum:06o}\0").as_bytes());
    h
}

/// Runs `f` on a thread and fails the test if it doesn't finish in time,
/// so a regression into an endless loop fails instead of hanging.
fn within<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx.recv_timeout(std::time::Duration::from_secs(10)).expect("it never returned")
}

#[test]
fn a_tar_size_near_u64_max_fails_instead_of_looping() {
    // 0xFFFF_FFFF_FFFF_FE00 as a signed seek is -512, straight back onto
    // the same header (review finding: archive::list never returned).
    for kind in [b'0', b'K', b'x'] {
        let mut bytes = tar_header_base256("loop", 0xFFFF_FFFF_FFFF_FE00, kind).to_vec();
        bytes.extend_from_slice(&[0u8; 1024]);
        let r = within(move || list(Format::Tar, Cursor::new(bytes)).map(|l| l.entries.len()));
        assert!(r.is_err(), "kind {}: {r:?}", kind as char);
    }
    let mut bytes = tar_header_base256("huge", u64::MAX, b'0').to_vec();
    bytes.extend_from_slice(&[0u8; 1024]);
    let r = within(move || {
        let mut sink = MemSink::default();
        extract(Format::Tar, Cursor::new(bytes), &mut sink, PLENTY, &Progress::default()).map(|d| d.files)
    });
    assert!(r.is_err(), "{r:?}");
}

#[test]
fn listing_a_compressed_tar_stops_when_asked() {
    let mut tar = Vec::new();
    tar_push(&mut tar, "big.bin", &vec![7u8; 4 << 20], b'0');
    tar.extend_from_slice(&[0u8; 1024]);
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    gz.write_all(&tar).unwrap();
    let gz = gz.finish().unwrap();
    let progress = Progress::default();
    progress.cancel();
    let err = list_with(Format::TarGz, Cursor::new(gz.clone()), &progress).unwrap_err();
    assert!(matches!(err, Error::Cancelled), "{err:?}");
    assert_eq!(list(Format::TarGz, Cursor::new(gz)).unwrap().file_count(), 1);
}

#[test]
fn tar_sizes_in_base_256_parse() {
    let mut field = [0u8; 12];
    field[0] = 0x80;
    field[7] = 0x02;
    field[11] = 0x01;
    assert_eq!(tar::parse_size_for_test(&field), (2u64 << 32) | 1);
}

// 7z.

fn make_7z(dict: u32) -> Vec<u8> {
    use sevenz_rust2::encoder_options::Lzma2Options;
    let mut w = sevenz_rust2::ArchiveWriter::new(Cursor::new(Vec::new())).unwrap();
    let mut opts = Lzma2Options::from_level(6);
    opts.set_dictionary_size(dict);
    w.set_content_methods(vec![opts.into()]);
    w.push_archive_entry::<&[u8]>(sevenz_rust2::ArchiveEntry::new_directory("game"), None).unwrap();
    for (path, data) in fixture() {
        w.push_archive_entry(sevenz_rust2::ArchiveEntry::new_file(path), Some(&data[..])).unwrap();
    }
    w.finish().unwrap().into_inner()
}

#[test]
fn sevenz_lists_extracts_and_caps_the_dictionary_at_the_data() {
    let bytes = make_7z(8 << 20);
    assert_eq!(detect("x.7z", &bytes), Some(Format::SevenZ));
    let listing = list(Format::SevenZ, Cursor::new(bytes.clone())).unwrap();
    assert_eq!(listing.file_count(), 4);
    let total = listing.total_size();
    assert!(listing.memory.dictionary <= total && listing.memory.dictionary > 0, "{:?}", listing.memory);
    let (sink, done) = extract_all(Format::SevenZ, bytes);
    assert_fixture(&sink);
    assert_eq!(done.files, 4);
}

#[test]
fn sevenz_refuses_up_front_when_the_heap_is_too_small() {
    let bytes = make_7z(1 << 20);
    let listing = list(Format::SevenZ, Cursor::new(bytes.clone())).unwrap();
    let free = listing.memory.total() + RESERVE - 1;
    let mut sink = MemSink::default();
    let err = extract(Format::SevenZ, Cursor::new(bytes.clone()), &mut sink, free, &Progress::default()).unwrap_err();
    assert!(matches!(err, Error::Memory { .. }), "{err:?}");
    assert!(err.to_string().starts_with("Needs "), "{err}");
    assert!(sink.paths().is_empty(), "nothing written before the refusal");
    let mut sink = MemSink::default();
    extract(Format::SevenZ, Cursor::new(bytes), &mut sink, free + 1, &Progress::default()).unwrap();
    assert_fixture(&sink);
}

// RAR.

fn make_rar(version: rars::ArchiveVersion, solid: bool) -> Vec<u8> {
    let mut b = rars::Builder::new(version).solid(solid);
    b.add_directory(b"game".to_vec(), None, None).unwrap();
    for (path, data) in fixture() {
        b.add_bytes(path.as_bytes().to_vec(), data, None, None).unwrap();
    }
    b.to_bytes().unwrap()
}

#[test]
fn rar5_and_rar4_list_and_extract() {
    for (version, solid) in [
        (rars::ArchiveVersion::Rar50, false),
        (rars::ArchiveVersion::Rar50, true),
        (rars::ArchiveVersion::Rar29, true),
        (rars::ArchiveVersion::Rar70, false),
    ] {
        let bytes = make_rar(version, solid);
        assert_eq!(detect("x.rar", &bytes), Some(Format::Rar), "{version:?}");
        let listing = list(Format::Rar, Cursor::new(bytes.clone())).unwrap();
        assert_eq!(listing.file_count(), 4, "{version:?}");
        assert_eq!(listing.solid, solid, "{version:?}");
        assert!(listing.memory.dictionary <= listing.total_size(), "{version:?} {:?}", listing.memory);
        let (sink, done) = extract_all(Format::Rar, bytes);
        assert_fixture(&sink);
        assert_eq!(done.files, 4, "{version:?}");
    }
}

#[test]
fn rar_refuses_up_front_when_the_heap_is_too_small() {
    let bytes = make_rar(rars::ArchiveVersion::Rar50, true);
    let listing = list(Format::Rar, Cursor::new(bytes.clone())).unwrap();
    let free = listing.memory.total() + RESERVE - 1;
    let mut sink = MemSink::default();
    let err = extract(Format::Rar, Cursor::new(bytes), &mut sink, free, &Progress::default()).unwrap_err();
    assert!(matches!(err, Error::Memory { .. }), "{err:?}");
    assert!(sink.paths().is_empty());
}

#[test]
fn the_patched_rars_workspace_limit_is_an_error_not_an_abort() {
    let bytes = make_rar(rars::ArchiveVersion::Rar50, true);
    let archive = rars::ArchiveReader::read_reader(Cursor::new(bytes)).unwrap();
    let options = rars::ArchiveReadOptions::new().with_max_reader_workspace_bytes(1024);
    let err = archive.extract_to_with_options(options, |_| Ok(Box::new(io::sink()))).unwrap_err();
    assert_eq!(Error::from(err).to_string(), "Ran out of memory while unpacking.");
}

// Browsing and a real folder.

#[test]
fn archive_tree_sums_folders_for_the_map() {
    let listing = list(Format::Zip, Cursor::new(make_zip(&fixture()))).unwrap();
    let tree = ArchiveTree::build(&listing, "pack.zip");
    let root = tree.root();
    assert_eq!(tree.name(root), "pack.zip");
    assert_eq!(tree.node(root).size, listing.total_size());
    let game = tree.children(root).find(|&c| tree.name(c) == "game").unwrap();
    assert!(tree.node(game).is_dir());
    assert_eq!(tree.node(game).files, 3);
    // Largest first, for the layout.
    let first = tree.children(game).next().unwrap();
    assert_eq!(tree.name(first), "eboot.bin");
}

/// Writes into a real temporary folder, as the app's staging sink does.
struct DirSink(std::path::PathBuf);

impl Sink for DirSink {
    fn dir(&mut self, path: &str) -> io::Result<()> {
        std::fs::create_dir_all(self.0.join(path))
    }
    fn file(&mut self, path: &str, _size: u64) -> io::Result<Box<dyn Write>> {
        Ok(Box::new(std::fs::File::create(self.0.join(path))?))
    }
}

#[test]
fn every_format_unpacks_into_a_real_folder() {
    let tar = make_tar();
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    gz.write_all(&tar).unwrap();
    let cases = [
        (Format::Zip, make_zip(&fixture())),
        (Format::SevenZ, make_7z(1 << 20)),
        (Format::Rar, make_rar(rars::ArchiveVersion::Rar50, true)),
        (Format::Tar, tar.clone()),
        (Format::TarGz, gz.finish().unwrap()),
    ];
    let base = std::env::temp_dir().join(format!("vitdirstat-archive-{}", std::process::id()));
    for (format, bytes) in cases {
        let dir = base.join(format.label());
        std::fs::create_dir_all(&dir).unwrap();
        extract(format, Cursor::new(bytes), &mut DirSink(dir.clone()), PLENTY, &Progress::default()).unwrap();
        for (path, data) in fixture() {
            assert_eq!(std::fs::read(dir.join(path)).unwrap(), data, "{format:?} {path}");
        }
        assert!(!base.join("escape").exists() && !dir.join("..").join("escape").exists());
    }
    std::fs::remove_dir_all(&base).unwrap();
}

// Extract through the file operation engine, into a real folder.

mod staged {
    use std::io::{self, Cursor, Write};
    use std::path::PathBuf;

    use super::{fixture, make_7z, make_rar, make_zip};
    use crate::archive::{Files, Source, Unpacker};
    use crate::fileop::{Access, DirEntry, Fs, FsError, Hooks, Job, Meta, Op, Progress, Run, STAGING};
    use crate::rules::Rules;

    /// Vita paths under a temporary folder: `ux0:a/b` is `<root>/ux0/a/b`.
    struct Disk(PathBuf);

    impl Disk {
        fn at(&self, path: &str) -> PathBuf {
            let (dev, rest) = path.split_once(':').unwrap_or(("", path));
            let mut p = self.0.join(dev);
            for part in rest.split('/').filter(|s| !s.is_empty()) {
                p.push(part);
            }
            p
        }
    }

    fn err(e: io::Error) -> FsError {
        FsError(e.raw_os_error().unwrap_or(5) as u32)
    }

    impl Fs for Disk {
        fn stat(&mut self, path: &str) -> Result<Meta, FsError> {
            let m = std::fs::metadata(self.at(path)).map_err(err)?;
            Ok(Meta { is_dir: m.is_dir(), size: if m.is_dir() { 0 } else { m.len() } })
        }
        fn list(&mut self, path: &str, out: &mut Vec<DirEntry>) -> Result<(), FsError> {
            for e in std::fs::read_dir(self.at(path)).map_err(err)? {
                let e = e.map_err(err)?;
                let m = e.metadata().map_err(err)?;
                out.push(DirEntry { name: e.file_name().to_string_lossy().into_owned(), is_dir: m.is_dir(), size: m.len() });
            }
            Ok(())
        }
        fn make_dir(&mut self, path: &str) -> Result<(), FsError> {
            std::fs::create_dir(self.at(path)).map_err(err)
        }
        fn remove_file(&mut self, path: &str) -> Result<(), FsError> {
            std::fs::remove_file(self.at(path)).map_err(err)
        }
        fn remove_dir(&mut self, path: &str) -> Result<(), FsError> {
            std::fs::remove_dir(self.at(path)).map_err(err)
        }
        fn rename(&mut self, from: &str, to: &str) -> Result<(), FsError> {
            std::fs::rename(self.at(from), self.at(to)).map_err(err)
        }
        fn copy_file(&mut self, from: &str, to: &str, progress: &mut dyn FnMut(u64)) -> Result<u64, FsError> {
            let n = std::fs::copy(self.at(from), self.at(to)).map_err(err)?;
            progress(n);
            Ok(n)
        }
    }

    struct DiskFiles(PathBuf, u64);

    impl Files for DiskFiles {
        fn open(&mut self, path: &str) -> io::Result<Box<dyn Source>> {
            Ok(Box::new(std::fs::File::open(Disk(self.0.clone()).at(path))?))
        }
        fn create(&mut self, path: &str) -> io::Result<Box<dyn Write>> {
            Ok(Box::new(std::fs::File::create_new(Disk(self.0.clone()).at(path))?))
        }
        fn free_heap(&self) -> u64 {
            self.1
        }
    }

    struct Quiet;

    impl Hooks for Quiet {
        fn save(&mut self, _journal: Option<&[u8]>) -> Result<(), FsError> {
            Ok(())
        }
        fn progress(&mut self, _p: &Progress) {}
        fn keep_going(&mut self) -> bool {
            true
        }
    }

    fn card(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("vitdirstat-stage-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for dir in ["ux0/downloads", "ux0/games", "ux0/data/VitDirStat"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        root
    }

    fn run(root: &PathBuf, archive: &str, bytes: Vec<u8>, free: u64) -> Job {
        let src = format!("ux0:downloads/{archive}");
        std::fs::write(Disk(root.clone()).at(&src), bytes).unwrap();
        let mut job = Job::new(7, Op::Extract, Some("ux0:games".into()), &[src], 0);
        job.items[0].name = archive.split('.').next().unwrap().to_string();
        let rules = Rules::builtin();
        let access = Access::new(&rules, false);
        let mut unpacker = Unpacker::new(DiskFiles(root.clone(), free));
        let mut disk = Disk(root.clone());
        assert_eq!(job.run(&mut disk, &access, &mut Quiet, Some(&mut unpacker)), Run::Finished);
        job
    }

    #[test]
    fn extract_jobs_unpack_through_staging_into_place() {
        for (name, bytes) in [
            ("pack.zip", make_zip(&fixture())),
            ("pack7.7z", make_7z(1 << 20)),
            ("packr.rar", make_rar(rars::ArchiveVersion::Rar50, true)),
        ] {
            let root = card(name);
            let job = run(&root, name, bytes, 1 << 32);
            assert!(job.items[0].failure.is_none(), "{name}: {:?}", job.items[0].failure);
            let dest = root.join("ux0/games").join(name.split('.').next().unwrap());
            for (path, data) in fixture() {
                assert_eq!(std::fs::read(dest.join(path)).unwrap(), data, "{name} {path}");
            }
            let staging = Disk(root.clone()).at(STAGING);
            let left: Vec<_> = std::fs::read_dir(&staging).map(|d| d.flatten().collect()).unwrap_or_default();
            assert!(left.iter().all(|e| std::fs::read_dir(e.path()).map_or(true, |mut d| d.next().is_none())), "{name}: staging left {left:?}");
            assert!(root.join("ux0/downloads").join(name).exists(), "the archive stays");
            std::fs::remove_dir_all(&root).unwrap();
        }
    }

    #[test]
    fn a_heap_too_small_fails_the_item_and_places_nothing() {
        let root = card("small");
        let job = run(&root, "big.7z", make_7z(1 << 20), 1 << 20);
        let failure = job.items[0].failure.clone().expect("refused");
        assert!(failure.reason.starts_with("Needs ") && failure.reason.contains(" free."), "{}", failure.reason);
        assert!(!root.join("ux0/games/big").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn not_an_archive_fails_cleanly() {
        let root = card("junk");
        let job = run(&root, "notes.zip", b"just text".to_vec(), 1 << 32);
        assert_eq!(job.items[0].failure.as_ref().unwrap().reason, "This isn't an archive VitDirStat can open.");
        assert!(!root.join("ux0/games/notes").exists());
        let _ = Cursor::new(());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
