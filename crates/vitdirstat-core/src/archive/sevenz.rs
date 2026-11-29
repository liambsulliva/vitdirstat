//! 7z through `sevenz-rust2`, on one thread. Its LZMA decoder grows the
//! window with `try_reserve_exact` as output arrives, so the memory a block
//! needs is its dictionary capped at the block's unpacked size.

use std::collections::HashSet;
use std::io::{self, Read, Seek};

use sevenz_rust2::{Archive, ArchiveReader, Block, Coder, Password};

use super::{Entry, Error, Extracted, Format, Listing, MemoryNeed, Progress, Sink};

const LZMA: &[u8] = &[3, 1, 1];
const LZMA2: &[u8] = &[0x21];
const PPMD: &[u8] = &[3, 4, 1];
const BZIP2: &[u8] = &[4, 2, 2];
const DEFLATE: &[u8] = &[4, 1, 8];
const DEFLATE64: &[u8] = &[4, 1, 9];
const AES: &[u8] = &[6, 0xF1, 7, 1];

impl From<sevenz_rust2::Error> for Error {
    fn from(e: sevenz_rust2::Error) -> Self {
        use sevenz_rust2::Error as E;
        match e {
            E::Io(e, _) | E::FileOpen(e, _) => e.into(),
            E::PasswordRequired | E::MaybeBadPassword(_) => Error::Encrypted,
            E::MaxMemLimited { max_kb, actaul_kb } => {
                Error::Memory { need: actaul_kb as u64 * 1024, free: max_kb as u64 * 1024 }
            }
            E::UnsupportedCompressionMethod(_) => Error::Unsupported("This 7z's compression".into()),
            E::Unsupported(what) => Error::Unsupported(what.into_owned()),
            E::Other(what) if what.contains("allocat") || what.contains("memory") => Error::OutOfMemory,
            other => Error::Corrupt(other.to_string()),
        }
    }
}

fn u32_le(props: &[u8], at: usize) -> u64 {
    props.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as u64).unwrap_or(0)
}

/// What one coder holds while it decodes `out` bytes.
fn coder_memory(coder: &Coder, out: u64) -> u64 {
    let props = coder.properties();
    match coder.encoder_method_id() {
        LZMA => u32_le(props, 1).min(out),
        LZMA2 => {
            let bits = props.first().copied().unwrap_or(0) as u32;
            let dict = if bits >= 40 { u32::MAX as u64 } else { (2 | (bits as u64 & 1)) << (bits / 2 + 11) };
            dict.min(out)
        }
        // The PPMd model takes its whole declared size at the start.
        PPMD => u32_le(props, 1),
        BZIP2 => 3_700_000,
        DEFLATE => 32 << 10,
        DEFLATE64 => 64 << 10,
        _ => 0,
    }
}

fn block_memory(block: &Block) -> u64 {
    block.coders.iter().map(|c| coder_memory(c, block.get_unpack_size_for_coder(c))).sum()
}

fn memory(archive: &Archive) -> MemoryNeed {
    let dictionary = archive.blocks.iter().map(block_memory).max().unwrap_or(0);
    // The window doubles as it grows, so the old and new buffers overlap
    // for a moment; the rest is stream buffers and decoder state.
    MemoryNeed { dictionary, working: dictionary / 2 + (1 << 20) }
}

fn is_encrypted(archive: &Archive) -> bool {
    archive.blocks.iter().any(|b| b.coders.iter().any(|c| c.encoder_method_id() == AES))
}

fn read_archive<R: Read + Seek>(reader: &mut R) -> Result<Archive, Error> {
    Ok(Archive::read(reader, &Password::empty())?)
}

pub(super) fn list<R: Read + Seek>(mut reader: R) -> Result<Listing, Error> {
    let archive = read_archive(&mut reader)?;
    let mut entries = Vec::with_capacity(archive.files.len());
    let mut skipped = 0;
    for file in &archive.files {
        if file.is_anti_item {
            continue;
        }
        match super::safe_path(&file.name) {
            Some(path) => entries.push(Entry {
                path,
                size: if file.is_directory { 0 } else { file.size },
                packed: file.compressed_size,
                is_dir: file.is_directory,
            }),
            None => skipped += 1,
        }
    }
    Ok(Listing {
        format: Format::SevenZ,
        memory: memory(&archive),
        solid: archive.is_solid,
        encrypted: is_encrypted(&archive),
        entries,
        skipped,
    })
}

pub(super) fn extract<R: Read + Seek>(
    reader: R,
    sink: &mut dyn Sink,
    free: u64,
    progress: &Progress,
) -> Result<Extracted, Error> {
    // The crate's own limit compares the declared dictionary, not the
    // capped one, so it would refuse small files packed with a big
    // dictionary. The window grows fallibly instead, and our check runs
    // below.
    let mut seven = ArchiveReader::new(reader, Password::empty())?;
    seven.set_thread_count(1);
    if is_encrypted(seven.archive()) {
        return Err(Error::Encrypted);
    }
    super::refuse_if_too_big(&memory(seven.archive()), free)?;
    let mut done = Extracted::default();
    let mut made = HashSet::new();
    // The callback can only return the crate's error, so ours waits here.
    let mut failure: Option<Error> = None;
    let result = seven.for_each_entries(|file, data| {
        let step = (|| -> Result<(), Error> {
            progress.check()?;
            if file.is_anti_item {
                return Ok(());
            }
            let Some(path) = super::safe_path(&file.name) else {
                done.skipped += 1;
                return Ok(());
            };
            if file.is_directory {
                super::make_dir(sink, &path, &mut made, &mut done)?;
                return Ok(());
            }
            super::ensure_parents(sink, &path, &mut made, &mut done)?;
            let mut out = progress.wrap(sink.file(&path, file.size)?);
            let copied = io::copy(data, &mut out)?;
            io::Write::flush(&mut out)?;
            done.files += 1;
            done.bytes += copied;
            Ok(())
        })();
        match step {
            Ok(()) => Ok(true),
            Err(e) => {
                failure = Some(e);
                Err(sevenz_rust2::Error::Other("stopped".into()))
            }
        }
    });
    if let Some(e) = failure {
        return Err(e);
    }
    result?;
    Ok(done)
}
