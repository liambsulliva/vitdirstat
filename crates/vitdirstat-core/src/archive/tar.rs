//! A tar reader for ustar, GNU and pax archives, plain or inside gzip or
//! bzip2. The `tar` crate pulls in `filetime`, which doesn't build for the
//! Vita, and reading needs only the 512-byte headers, so this is our own.
//! Regular files and folders come out; links, devices and FIFOs are
//! counted as skipped.

use std::collections::HashSet;
use std::io::{self, Read, Seek, SeekFrom};

use super::{Entry, Error, Extracted, Format, Listing, MemoryNeed, Progress, Sink};

const BLOCK: usize = 512;

/// Decoder memory: gzip's 32 KiB window, or bzip2's four bytes per byte of
/// its largest 900 KB block plus tables. The copy buffer is 64 KiB.
fn memory(format: Format) -> MemoryNeed {
    match format {
        Format::TarBz2 => MemoryNeed { dictionary: 3_700_000, working: 128 << 10 },
        Format::TarGz => MemoryNeed { dictionary: 32 << 10, working: 128 << 10 },
        _ => MemoryNeed { dictionary: 0, working: 128 << 10 },
    }
}

enum Input<R: Read + Seek> {
    /// The reader and its length, so a skip past the end is an error.
    Plain(R, u64),
    Gz(flate2::read::MultiGzDecoder<io::BufReader<R>>),
    Bz(bzip2::read::MultiBzDecoder<io::BufReader<R>>),
}

impl<R: Read + Seek> Input<R> {
    fn new(format: Format, mut reader: R) -> io::Result<Self> {
        reader.seek(SeekFrom::Start(0))?;
        Ok(match format {
            Format::TarGz => Input::Gz(flate2::read::MultiGzDecoder::new(io::BufReader::new(reader))),
            Format::TarBz2 => Input::Bz(bzip2::read::MultiBzDecoder::new(io::BufReader::new(reader))),
            _ => {
                let len = reader.seek(SeekFrom::End(0))?;
                reader.seek(SeekFrom::Start(0))?;
                Input::Plain(reader, len)
            }
        })
    }

    /// Skips `n` bytes. A compressed stream decodes them, a chunk at a
    /// time, so `progress`'s Stop ends a long skip.
    fn skip(&mut self, n: u64, progress: &Progress) -> io::Result<()> {
        match self {
            Input::Plain(r, len) => {
                // Forward only, and never past the end: a size near u64::MAX
                // would otherwise seek backwards onto the same header for ever.
                let at = r.stream_position()?;
                match at.checked_add(n) {
                    Some(to) if to <= *len => {
                        r.seek(SeekFrom::Start(to))?;
                        Ok(())
                    }
                    _ => Err(io::ErrorKind::UnexpectedEof.into()),
                }
            }
            _ => {
                let mut left = n;
                let mut buf = vec![0u8; 64 << 10];
                while left > 0 {
                    if progress.is_cancelled() {
                        return Err(io::Error::new(io::ErrorKind::Interrupted, super::CANCELLED));
                    }
                    let want = left.min(buf.len() as u64) as usize;
                    let got = self.read(&mut buf[..want])?;
                    if got == 0 {
                        return Err(io::ErrorKind::UnexpectedEof.into());
                    }
                    left -= got as u64;
                }
                Ok(())
            }
        }
    }
}

impl<R: Read + Seek> Read for Input<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Input::Plain(r, _) => r.read(buf),
            Input::Gz(r) => r.read(buf),
            Input::Bz(r) => r.read(buf),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Kind {
    File,
    Dir,
    /// A link, device or anything else extraction leaves out.
    Other,
}

struct Header {
    name: String,
    size: u64,
    kind: Kind,
}

/// Reads headers one at a time, folding GNU long names and pax records
/// into the header they belong to.
struct Reader<R: Read + Seek> {
    input: Input<R>,
    progress: Progress,
}

impl<R: Read + Seek> Reader<R> {
    /// The next real entry, or `None` at the end marker or a clean EOF.
    fn next(&mut self) -> Result<Option<Header>, Error> {
        let mut long_name: Option<String> = None;
        let mut pax_path: Option<String> = None;
        let mut pax_size: Option<u64> = None;
        loop {
            let mut block = [0u8; BLOCK];
            if !read_block(&mut self.input, &mut block)? {
                return Ok(None);
            }
            if block.iter().all(|&b| b == 0) {
                return Ok(None);
            }
            if !checksum_ok(&block) {
                return Err(Error::Corrupt("tar header checksum".into()));
            }
            let size = parse_size(&block[124..136])?;
            let padded = size
                .div_ceil(BLOCK as u64)
                .checked_mul(BLOCK as u64)
                .ok_or_else(|| Error::Corrupt("tar size".into()))?;
            match block[156] {
                b'L' => {
                    long_name = Some(read_string(&mut self.input, size, padded, &self.progress)?);
                    continue;
                }
                b'K' => {
                    self.input.skip(padded, &self.progress)?;
                    continue;
                }
                b'x' => {
                    let text = read_string(&mut self.input, size, padded, &self.progress)?;
                    for (key, value) in pax_records(&text) {
                        match key {
                            "path" => pax_path = Some(value.to_string()),
                            "size" => pax_size = value.parse().ok(),
                            _ => {}
                        }
                    }
                    continue;
                }
                b'g' => {
                    self.input.skip(padded, &self.progress)?;
                    continue;
                }
                _ => {}
            }
            let name = pax_path.take().or(long_name.take()).unwrap_or_else(|| ustar_name(&block));
            let kind = match block[156] {
                b'0' | 0 | b'7' if name.ends_with('/') => Kind::Dir,
                b'0' | 0 | b'7' => Kind::File,
                b'5' => Kind::Dir,
                _ => Kind::Other,
            };
            let size = pax_size.take().unwrap_or(size);
            return Ok(Some(Header { name, size, kind }));
        }
    }

    /// Skips the data of a header that `next` returned.
    fn skip_data(&mut self, header: &Header) -> io::Result<()> {
        let n = header.size.checked_add(padding(header.size)).ok_or(io::ErrorKind::UnexpectedEof)?;
        self.input.skip(n, &self.progress)
    }
}

fn padding(size: u64) -> u64 {
    (BLOCK as u64 - size % BLOCK as u64) % BLOCK as u64
}

/// Fills `block`, returning false on EOF before the first byte.
fn read_block(r: &mut impl Read, block: &mut [u8; BLOCK]) -> io::Result<bool> {
    let mut filled = 0;
    while filled < BLOCK {
        let n = r.read(&mut block[filled..])?;
        if n == 0 {
            if filled == 0 {
                return Ok(false);
            }
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        filled += n;
    }
    Ok(true)
}

fn read_string(r: &mut Input<impl Read + Seek>, size: u64, padded: u64, progress: &Progress) -> Result<String, Error> {
    if size > 1 << 20 {
        return Err(Error::Corrupt("tar name record too long".into()));
    }
    let mut bytes = vec![0u8; size as usize];
    r.read_exact(&mut bytes)?;
    r.skip(padded - size, progress)?;
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    Ok(String::from_utf8_lossy(&bytes[..end]).into_owned())
}

/// pax records are `<len> <key>=<value>\n`.
fn pax_records(text: &str) -> Vec<(&str, &str)> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(space) = rest.find(' ') {
        let Ok(len) = rest[..space].parse::<usize>() else { break };
        if len <= space || len > rest.len() {
            break;
        }
        let record = rest[space + 1..len].trim_end_matches('\n');
        if let Some((key, value)) = record.split_once('=') {
            out.push((key, value));
        }
        rest = &rest[len..];
    }
    out
}

fn field(bytes: &[u8]) -> &[u8] {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    &bytes[..end]
}

fn ustar_name(block: &[u8; BLOCK]) -> String {
    let name = String::from_utf8_lossy(field(&block[0..100])).into_owned();
    if &block[257..262] == b"ustar" {
        let prefix = field(&block[345..500]);
        if !prefix.is_empty() {
            return format!("{}/{}", String::from_utf8_lossy(prefix), name);
        }
    }
    name
}

/// Octal, or GNU base-256 when the top bit of the first byte is set.
fn parse_size(bytes: &[u8]) -> Result<u64, Error> {
    if bytes[0] & 0x80 != 0 {
        let mut value: u64 = (bytes[0] & 0x7F) as u64;
        for &b in &bytes[1..] {
            value = value.checked_mul(256).ok_or_else(|| Error::Corrupt("tar size".into()))? | b as u64;
        }
        return Ok(value);
    }
    let text = std::str::from_utf8(field(bytes)).map_err(|_| Error::Corrupt("tar size".into()))?;
    let text = text.trim_matches(|c: char| c == ' ' || c == '\0');
    if text.is_empty() {
        return Ok(0);
    }
    u64::from_str_radix(text, 8).map_err(|_| Error::Corrupt("tar size".into()))
}

fn checksum_ok(block: &[u8; BLOCK]) -> bool {
    let Ok(stored) = parse_size(&block[148..156]) else { return false };
    let sum: u64 = block
        .iter()
        .enumerate()
        .map(|(i, &b)| if (148..156).contains(&i) { b' ' as u64 } else { b as u64 })
        .sum();
    sum == stored
}

pub(super) fn list<R: Read + Seek>(format: Format, reader: R, progress: &Progress) -> Result<Listing, Error> {
    let mut tar = Reader { input: Input::new(format, reader)?, progress: progress.clone() };
    let mut entries = Vec::new();
    let mut skipped = 0;
    while let Some(header) = tar.next()? {
        // A compressed tar decodes all of its data to reach the last header.
        progress.check()?;
        tar.skip_data(&header)?;
        match (header.kind, super::safe_path(&header.name)) {
            (Kind::Other, _) | (_, None) => skipped += 1,
            (kind, Some(path)) => {
                let size = if kind == Kind::File { header.size } else { 0 };
                entries.push(Entry { path, size, packed: size, is_dir: kind == Kind::Dir })
            }
        }
    }
    Ok(Listing {
        format,
        entries,
        memory: memory(format),
        solid: format != Format::Tar,
        encrypted: false,
        skipped,
    })
}

pub(super) fn extract<R: Read + Seek>(
    format: Format,
    reader: R,
    sink: &mut dyn Sink,
    free: u64,
    progress: &Progress,
) -> Result<Extracted, Error> {
    super::refuse_if_too_big(&memory(format), free)?;
    let mut tar = Reader { input: Input::new(format, reader)?, progress: progress.clone() };
    let mut done = Extracted::default();
    let mut made = HashSet::new();
    while let Some(header) = tar.next()? {
        progress.check()?;
        let path = match (&header.kind, super::safe_path(&header.name)) {
            (Kind::Other, _) | (_, None) => {
                done.skipped += 1;
                tar.skip_data(&header)?;
                continue;
            }
            (_, Some(path)) => path,
        };
        if header.kind == Kind::Dir {
            super::make_dir(sink, &path, &mut made, &mut done)?;
            tar.skip_data(&header)?;
            continue;
        }
        super::ensure_parents(sink, &path, &mut made, &mut done)?;
        let mut out = progress.wrap(sink.file(&path, header.size)?);
        let copied = io::copy(&mut (&mut tar.input).take(header.size), &mut out)?;
        out.flush()?;
        if copied < header.size {
            return Err(Error::Corrupt("tar file cut short".into()));
        }
        tar.input.skip(padding(header.size), progress)?;
        done.files += 1;
        done.bytes += header.size;
    }
    Ok(done)
}

use std::io::Write as _;

#[cfg(test)]
pub(super) fn parse_size_for_test(bytes: &[u8]) -> u64 {
    parse_size(bytes).unwrap()
}
