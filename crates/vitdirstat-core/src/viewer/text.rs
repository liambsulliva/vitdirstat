//! The text viewer: decoding, wrapping into screen lines and search.

use crate::text::{Measure, Style};

/// Bytes the viewer loads. Bigger files show their start and say so.
pub const MAX_BYTES: usize = 4 << 20;

/// Whether the first bytes read as text: no NUL bytes outside a UTF-16
/// file, and few control characters.
pub fn looks_like_text(head: &[u8]) -> bool {
    if head.is_empty() {
        return true;
    }
    if head.starts_with(&[0xFF, 0xFE]) || head.starts_with(&[0xFE, 0xFF]) {
        return true;
    }
    let sample = &head[..head.len().min(4096)];
    if sample.contains(&0) {
        return false;
    }
    let odd = sample.iter().filter(|&&b| b < 0x20 && !matches!(b, b'\n' | b'\r' | b'\t' | 0x0C | 0x1B)).count();
    odd * 100 <= sample.len()
}

/// UTF-8 (with or without a BOM), UTF-16 with a BOM, or Latin-1 when the
/// bytes aren't UTF-8. Tabs become four spaces and line ends become `\n`.
pub fn decode(bytes: &[u8]) -> String {
    let text = if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        String::from_utf8_lossy(rest).into_owned()
    } else if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        utf16(rest, u16::from_le_bytes)
    } else if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        utf16(rest, u16::from_be_bytes)
    } else {
        match std::str::from_utf8(bytes) {
            Ok(s) => s.to_string(),
            // A cut at the load limit can split the last character.
            Err(e) if e.error_len().is_none() => String::from_utf8_lossy(&bytes[..e.valid_up_to()]).into_owned(),
            Err(_) => bytes.iter().map(|&b| b as char).collect(),
        }
    };
    text.replace("\r\n", "\n").replace('\r', "\n").replace('\t', "    ")
}

fn utf16(bytes: &[u8], word: fn([u8; 2]) -> u16) -> String {
    let units = bytes.chunks_exact(2).map(|c| word([c[0], c[1]]));
    char::decode_utf16(units).map(|c| c.unwrap_or('\u{FFFD}')).collect()
}

/// One screen line: a byte range of the text and the number of the file
/// line it belongs to, from 1. A wrapped file line spans several.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    pub start: usize,
    pub end: usize,
    pub line: u32,
    /// The first screen line of its file line, which gets the number.
    pub first: bool,
}

/// Wraps `text` into rows no wider than `max` pixels, breaking after a
/// space when one fits and between characters otherwise.
pub fn wrap(text: &str, m: &mut dyn Measure, style: Style, max: i32) -> Vec<Row> {
    let max64 = max.max(1) << 6;
    let mut rows = Vec::new();
    let mut offset = 0;
    for (n, line) in text.split('\n').enumerate() {
        let line_no = n as u32 + 1;
        let base = offset;
        offset += line.len() + 1;
        if line.is_empty() {
            rows.push(Row { start: base, end: base, line: line_no, first: true });
            continue;
        }
        let mut start = 0;
        let mut used = 0;
        let mut last_space: Option<usize> = None;
        let mut first = true;
        for (i, c) in line.char_indices() {
            let a = m.advance(c, style);
            if used + a > max64 && i > start {
                let cut = match last_space {
                    Some(s) if s > start => s + 1,
                    _ => i,
                };
                rows.push(Row { start: base + start, end: base + cut, line: line_no, first });
                first = false;
                used = line[cut..i].chars().map(|c| m.advance(c, style)).sum();
                start = cut;
                last_space = None;
            }
            if c == ' ' {
                last_space = Some(i);
            }
            used += a;
        }
        rows.push(Row { start: base + start, end: base + line.len(), line: line_no, first });
    }
    rows
}

/// Byte offsets of every match of `needle`, ignoring case for ASCII and
/// for the letters `to_lowercase` maps one to one.
pub fn find_all(text: &str, needle: &str) -> Vec<usize> {
    if needle.is_empty() {
        return Vec::new();
    }
    let fold = |s: &str| -> Vec<(usize, char)> {
        s.char_indices().map(|(i, c)| (i, c.to_lowercase().next().unwrap_or(c))).collect()
    };
    let hay = fold(text);
    let pat: Vec<char> = fold(needle).into_iter().map(|(_, c)| c).collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i + pat.len() <= hay.len() {
        if hay[i..i + pat.len()].iter().map(|(_, c)| *c).eq(pat.iter().copied()) {
            out.push(hay[i].0);
            i += pat.len();
        } else {
            i += 1;
        }
    }
    out
}

/// The row that holds byte `offset`.
pub fn row_of(rows: &[Row], offset: usize) -> usize {
    rows.partition_point(|r| r.start <= offset).saturating_sub(1)
}

/// The search state: the needle, its matches and which one is current.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Search {
    pub needle: String,
    pub hits: Vec<usize>,
    pub current: usize,
}

impl Search {
    pub fn new(text: &str, needle: &str, from: usize) -> Search {
        let hits = find_all(text, needle);
        let current = hits.iter().position(|&h| h >= from).unwrap_or(0);
        Search { needle: needle.to_string(), hits, current }
    }

    pub fn next(&mut self) -> Option<usize> {
        if self.hits.is_empty() {
            return None;
        }
        self.current = (self.current + 1) % self.hits.len();
        Some(self.hits[self.current])
    }

    pub fn prev(&mut self) -> Option<usize> {
        if self.hits.is_empty() {
            return None;
        }
        self.current = (self.current + self.hits.len() - 1) % self.hits.len();
        Some(self.hits[self.current])
    }

    pub fn at(&self) -> Option<usize> {
        self.hits.get(self.current).copied()
    }

    /// "3 of 12", or "No matches".
    pub fn status(&self) -> String {
        if self.hits.is_empty() {
            "No matches".into()
        } else {
            format!("{} of {}", self.current + 1, self.hits.len())
        }
    }
}
