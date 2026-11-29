//! RAR 1.3 to 7 through `rars`, patched in `vendor/rars` to build for the
//! Vita and to allocate its decoder workspace fallibly. The archive is read
//! through the caller's `Read + Seek`, never mapped.

use std::collections::HashSet;

use rars::{ArchiveMemberRef, ArchiveReadOptions, ArchiveReader, ErrorKind, ExtractionDecision};

use super::{Entry, Error, Extracted, Format, Listing, MemoryNeed, Progress, Sink};

/// RAR 5 decodes members up to 16 MiB whole, in memory, by default.
const BUFFERED: u64 = 16 << 20;

impl From<rars::Error> for Error {
    fn from(e: rars::Error) -> Self {
        let root = e.root_cause();
        // The patched decoders report a refused allocation as an I/O error
        // of kind OutOfMemory, which can arrive wrapped in a codec error.
        let oom = matches!(root, rars::Error::Io(io) if io.kind == std::io::ErrorKind::OutOfMemory)
            || root.to_string().contains("out of memory");
        if oom {
            return Error::OutOfMemory;
        }
        match e.kind() {
            ErrorKind::PasswordRequired | ErrorKind::BadPassword => Error::Encrypted,
            ErrorKind::ResourceLimit => Error::OutOfMemory,
            ErrorKind::Cancelled => Error::Cancelled,
            ErrorKind::UnsupportedFormat | ErrorKind::UnsupportedFeature => Error::Unsupported(root.to_string()),
            _ => Error::Corrupt(root.to_string()),
        }
    }
}

struct Member {
    name: String,
    size: u64,
    packed: u64,
    is_dir: bool,
    /// A RAR 5 link, which extraction leaves out.
    is_link: bool,
    encrypted: bool,
    solid: bool,
    /// The dictionary the member declares, 0 when it's stored.
    dictionary: u64,
}

fn member(m: ArchiveMemberRef<'_>) -> Member {
    let name = m.decoded_name(None).map(|n| String::from_utf8_lossy(&n).into_owned()).unwrap_or_default();
    let mut out = Member {
        name,
        size: 0,
        packed: 0,
        is_dir: m.is_directory(),
        is_link: m.is_redirection(),
        encrypted: false,
        solid: m.is_solid(),
        dictionary: 0,
    };
    match m {
        ArchiveMemberRef::Rar13(e) => {
            out.size = e.header.unp_size as u64;
            out.packed = e.header.pack_size as u64;
            out.encrypted = e.is_encrypted();
            out.dictionary = 64 << 10;
        }
        ArchiveMemberRef::Rar15To40(f) => {
            out.size = f.unp_size;
            out.packed = f.pack_size;
            out.encrypted = f.is_encrypted();
            // Bits 5 to 7 of the flags: 64 KiB << n, up to RAR 3's 4 MiB.
            // A RAR 3 PPMd block declares its model inside the data, so the
            // decoder checks that one when it allocates.
            if !f.is_stored() {
                out.dictionary = (64u64 << 10 << ((f.block.flags >> 5) & 7)).min(4 << 20);
            }
        }
        ArchiveMemberRef::Rar50Plus(f) => {
            out.size = f.unpacked_size;
            out.packed = f.packed_size();
            out.encrypted = f.encrypted;
            if !f.is_stored() {
                out.dictionary = f.decoded_compression_info().map(|c| c.dictionary_size).unwrap_or(u64::MAX);
            }
        }
        _ => {}
    }
    if out.is_dir {
        out.size = 0;
    }
    out
}

/// The window a decoder grows to is the dictionary, capped at the data it
/// has decoded: the member's size, or the whole solid run so far.
fn memory(members: &[Member]) -> MemoryNeed {
    let mut largest = 0u64;
    let mut run = 0u64;
    for m in members {
        run = if m.solid { run.saturating_add(m.size) } else { m.size };
        largest = largest.max(m.dictionary.min(run));
    }
    MemoryNeed { dictionary: largest, working: largest / 2 + BUFFERED + (4 << 20) }
}

fn read<R: std::io::Read + std::io::Seek + Send + 'static>(reader: R) -> Result<(rars::Archive, Vec<Member>), Error> {
    let archive = ArchiveReader::read_reader(reader)?;
    let members = archive.member_refs().map(member).collect();
    Ok((archive, members))
}

pub(super) fn list<R: std::io::Read + std::io::Seek + Send + 'static>(reader: R) -> Result<Listing, Error> {
    let (_, members) = read(reader)?;
    let mut entries = Vec::with_capacity(members.len());
    let mut skipped = 0;
    for m in &members {
        match super::safe_path(&m.name) {
            Some(path) if !m.is_link => {
                entries.push(Entry { path, size: m.size, packed: m.packed, is_dir: m.is_dir })
            }
            _ => skipped += 1,
        }
    }
    Ok(Listing {
        format: Format::Rar,
        memory: memory(&members),
        solid: members.iter().any(|m| m.solid),
        encrypted: members.iter().any(|m| m.encrypted),
        entries,
        skipped,
    })
}

pub(super) fn extract<R: std::io::Read + std::io::Seek + Send + 'static>(
    reader: R,
    sink: &mut dyn Sink,
    free: u64,
    progress: &Progress,
) -> Result<Extracted, Error> {
    let (archive, members) = read(reader)?;
    if members.iter().any(|m| m.encrypted) {
        return Err(Error::Encrypted);
    }
    super::refuse_if_too_big(&memory(&members), free)?;
    // A bound on the decoder workspace makes rars charge every allocation
    // against it and take the fallible path.
    let options = ArchiveReadOptions::new()
        .with_max_reader_workspace_bytes(free.saturating_sub(super::RESERVE))
        .with_solid_skip_budget(u64::MAX);
    let mut done = Extracted::default();
    let mut made = HashSet::new();
    let mut failure: Option<Error> = None;
    let result = archive.extract_with_control(options, |m| {
        let step = (|| -> Result<ExtractionDecision, Error> {
            progress.check()?;
            let name = m.decoded_name(None).map(|n| String::from_utf8_lossy(&n).into_owned()).unwrap_or_default();
            let path = match super::safe_path(&name) {
                Some(path) if !m.meta.is_redirection => path,
                _ => {
                    done.skipped += 1;
                    return Ok(ExtractionDecision::Skip);
                }
            };
            if m.meta.is_directory {
                super::make_dir(sink, &path, &mut made, &mut done)?;
                return Ok(ExtractionDecision::Skip);
            }
            super::ensure_parents(sink, &path, &mut made, &mut done)?;
            let size = m.meta.unpacked_size;
            let out = sink.file(&path, size)?;
            done.files += 1;
            done.bytes += size;
            Ok(ExtractionDecision::Extract(Box::new(progress.wrap(out))))
        })();
        step.or_else(|e| {
            failure = Some(e);
            Ok(ExtractionDecision::Stop)
        })
    });
    if let Some(e) = failure {
        return Err(e);
    }
    if progress.is_cancelled() {
        return Err(Error::Cancelled);
    }
    result?;
    Ok(done)
}
