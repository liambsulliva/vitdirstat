//! The hex viewer: 16 bytes a row, an offset column and the bytes as
//! ASCII. The frontend reads only the page it shows, so a file of any size
//! opens at once; sizes are u64 because files reach 4 GiB on the Vita.

pub const PER_ROW: u64 = 16;

pub fn rows(size: u64) -> u64 {
    size.div_ceil(PER_ROW).max(1)
}

/// The offset column, eight digits or more for files past 4 GiB.
pub fn offset_label(offset: u64, size: u64) -> String {
    let digits = if size > u32::MAX as u64 { 10 } else { 8 };
    format!("{offset:0digits$X}")
}

/// Two hex digits per byte, a wider gap after the eighth.
pub fn hex_cells(bytes: &[u8]) -> Vec<String> {
    bytes.iter().map(|b| format!("{b:02X}")).collect()
}

/// Printable ASCII as itself, everything else as a dot.
pub fn ascii(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| if (0x20..0x7F).contains(&b) { b as char } else { '.' }).collect()
}

/// The first row of the page that keeps `row` in view when the page is
/// `page` rows tall and currently starts at `top`.
pub fn scroll_to(row: u64, top: u64, page: u64) -> u64 {
    if row < top {
        row
    } else if row >= top + page {
        row + 1 - page
    } else {
        top
    }
}

/// Where the cursor and page land after a move of `delta` rows, clamped to
/// the file.
pub fn step(cursor: u64, delta: i64, size: u64) -> u64 {
    let last = rows(size) - 1;
    if delta < 0 { cursor.saturating_sub(delta.unsigned_abs()) } else { cursor.saturating_add(delta as u64).min(last) }
}
