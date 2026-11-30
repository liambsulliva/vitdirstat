//! The image viewer: PNG, JPEG and BMP decoded to RGBA, fitted to the
//! screen with a box filter, and zoomed by sampling the full image.

use std::io::Cursor;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Png,
    Jpeg,
    Bmp,
}

pub fn format(head: &[u8]) -> Option<Format> {
    if head.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(Format::Png)
    } else if head.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(Format::Jpeg)
    } else if head.starts_with(b"BM") && head.len() >= 26 {
        Some(Format::Bmp)
    } else {
        None
    }
}

/// Largest image the viewer decodes: 64 megapixels, 256 MiB as RGBA. The
/// frontend also checks the heap before it decodes.
pub const MAX_PIXELS: u64 = 64 << 20;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    /// Row-major RGBA, 4 bytes a pixel.
    pub rgba: Vec<u8>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Unsupported,
    TooLarge { width: u32, height: u32 },
    Corrupt(String),
    OutOfMemory,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Unsupported => f.write_str("This image type isn't supported."),
            Error::TooLarge { width, height } => write!(f, "{width}×{height} is too large to open."),
            Error::Corrupt(why) => write!(f, "The image is damaged ({why})."),
            Error::OutOfMemory => f.write_str("Not enough free memory to open it."),
        }
    }
}

/// Width and height from the header alone, for the memory check.
pub fn dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    match format(bytes)? {
        Format::Png => {
            let d = png::Decoder::new(Cursor::new(bytes)).read_info().ok()?;
            Some((d.info().width, d.info().height))
        }
        Format::Jpeg => {
            let mut d = zune_jpeg::JpegDecoder::new(bytes);
            d.decode_headers().ok()?;
            let i = d.info()?;
            Some((i.width as u32, i.height as u32))
        }
        Format::Bmp => bmp_header(bytes).ok().map(|h| (h.width, h.height)),
    }
}

/// RGBA bytes an image of this size needs while decoding: the output plus
/// the decoder's own copy at worst.
pub fn memory_need(width: u32, height: u32) -> u64 {
    width as u64 * height as u64 * 4 * 2
}

fn alloc(len: usize) -> Result<Vec<u8>, Error> {
    let mut v = Vec::new();
    v.try_reserve_exact(len).map_err(|_| Error::OutOfMemory)?;
    v.resize(len, 0);
    Ok(v)
}

pub fn decode(bytes: &[u8]) -> Result<Image, Error> {
    let (width, height) = dimensions(bytes).ok_or(Error::Unsupported)?;
    if width == 0 || height == 0 {
        return Err(Error::Corrupt("empty".into()));
    }
    if width as u64 * height as u64 > MAX_PIXELS {
        return Err(Error::TooLarge { width, height });
    }
    match format(bytes).ok_or(Error::Unsupported)? {
        Format::Png => decode_png(bytes),
        Format::Jpeg => decode_jpeg(bytes),
        Format::Bmp => decode_bmp(bytes),
    }
}

fn decode_png(bytes: &[u8]) -> Result<Image, Error> {
    let mut d = png::Decoder::new(Cursor::new(bytes));
    d.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = d.read_info().map_err(|e| Error::Corrupt(e.to_string()))?;
    let size = reader.output_buffer_size().ok_or_else(|| Error::Corrupt("size".into()))?;
    let mut buf = alloc(size)?;
    let info = reader.next_frame(&mut buf).map_err(|e| Error::Corrupt(e.to_string()))?;
    let (w, h) = (info.width, info.height);
    let channels = info.color_type.samples();
    let mut rgba = alloc(w as usize * h as usize * 4)?;
    for y in 0..h as usize {
        let row = &buf[y * info.line_size..];
        for x in 0..w as usize {
            let s = &row[x * channels..x * channels + channels];
            let px = match channels {
                1 => [s[0], s[0], s[0], 255],
                2 => [s[0], s[0], s[0], s[1]],
                3 => [s[0], s[1], s[2], 255],
                _ => [s[0], s[1], s[2], s[3]],
            };
            rgba[(y * w as usize + x) * 4..][..4].copy_from_slice(&px);
        }
    }
    Ok(Image { width: w, height: h, rgba })
}

fn decode_jpeg(bytes: &[u8]) -> Result<Image, Error> {
    use zune_jpeg::zune_core::colorspace::ColorSpace;
    use zune_jpeg::zune_core::options::DecoderOptions;
    let options = DecoderOptions::default()
        .jpeg_set_out_colorspace(ColorSpace::RGBA)
        .set_max_width(1 << 14)
        .set_max_height(1 << 14);
    let mut d = zune_jpeg::JpegDecoder::new_with_options(bytes, options);
    d.decode_headers().map_err(|e| Error::Corrupt(format!("{e:?}")))?;
    let size = d.output_buffer_size().ok_or_else(|| Error::Corrupt("size".into()))?;
    let mut rgba = alloc(size)?;
    d.decode_into(&mut rgba).map_err(|e| Error::Corrupt(format!("{e:?}")))?;
    let info = d.info().ok_or_else(|| Error::Corrupt("header".into()))?;
    Ok(Image { width: info.width as u32, height: info.height as u32, rgba })
}

struct BmpHeader {
    width: u32,
    height: u32,
    bottom_up: bool,
    bits: u16,
    data: usize,
}

fn le32(b: &[u8], at: usize) -> Option<u32> {
    b.get(at..at + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn bmp_header(b: &[u8]) -> Result<BmpHeader, Error> {
    let bad = || Error::Corrupt("BMP header".into());
    let data = le32(b, 10).ok_or_else(bad)? as usize;
    let width = le32(b, 18).ok_or_else(bad)? as i32;
    let height = le32(b, 22).ok_or_else(bad)? as i32;
    let bits = b.get(28..30).map(|s| u16::from_le_bytes([s[0], s[1]])).ok_or_else(bad)?;
    let compression = le32(b, 30).unwrap_or(0);
    if width <= 0 || height == 0 || !matches!(bits, 24 | 32) || !matches!(compression, 0 | 3) {
        return Err(Error::Unsupported);
    }
    Ok(BmpHeader { width: width as u32, height: height.unsigned_abs(), bottom_up: height > 0, bits, data })
}

/// Uncompressed 24- and 32-bit BMPs, the kinds screenshots and tools write.
/// Whether the pixel rows lie inside the file. In u64, because the Vita's
/// usize is 32 bits and a pixel offset near 4 GiB would wrap the sum to a
/// small number and pass.
fn bmp_fits(len: u64, data: u64, stride: u64, height: u64) -> bool {
    stride.checked_mul(height).and_then(|rows| rows.checked_add(data)).is_some_and(|end| end <= len)
}

#[cfg(test)]
pub(super) fn bmp_fits_for_test(len: u64, data: u64, stride: u64, height: u64) -> bool {
    bmp_fits(len, data, stride, height)
}

fn decode_bmp(b: &[u8]) -> Result<Image, Error> {
    let h = bmp_header(b)?;
    let bpp = h.bits as usize / 8;
    let stride = (h.width as usize * bpp).div_ceil(4) * 4;
    if !bmp_fits(b.len() as u64, h.data as u64, stride as u64, h.height as u64) {
        return Err(Error::Corrupt("BMP cut short".into()));
    }
    let mut rgba = alloc(h.width as usize * h.height as usize * 4)?;
    for y in 0..h.height as usize {
        let src_y = if h.bottom_up { h.height as usize - 1 - y } else { y };
        let row = &b[h.data + src_y * stride..];
        for x in 0..h.width as usize {
            let p = &row[x * bpp..];
            let a = if bpp == 4 { p[3] } else { 255 };
            rgba[(y * h.width as usize + x) * 4..][..4].copy_from_slice(&[p[2], p[1], p[0], a]);
        }
    }
    Ok(Image { width: h.width, height: h.height, rgba })
}

/// The largest size with the image's aspect ratio that fits the box,
/// never bigger than the image itself.
pub fn fit(width: u32, height: u32, box_w: u32, box_h: u32) -> (u32, u32) {
    if width <= box_w && height <= box_h {
        return (width, height);
    }
    let scale = (box_w as f64 / width as f64).min(box_h as f64 / height as f64);
    (((width as f64 * scale).round() as u32).max(1), ((height as f64 * scale).round() as u32).max(1))
}

/// Shrinks with a box filter, averaging every source pixel a target
/// pixel covers, so photos don't alias.
pub fn downscale(img: &Image, w: u32, h: u32) -> Image {
    let (sw, sh) = (img.width as usize, img.height as usize);
    let mut out = vec![0u8; w as usize * h as usize * 4];
    for ty in 0..h as usize {
        let y0 = ty * sh / h as usize;
        let y1 = ((ty + 1) * sh / h as usize).max(y0 + 1);
        for tx in 0..w as usize {
            let x0 = tx * sw / w as usize;
            let x1 = ((tx + 1) * sw / w as usize).max(x0 + 1);
            let mut sum = [0u32; 4];
            for y in y0..y1 {
                for x in x0..x1 {
                    let p = &img.rgba[(y * sw + x) * 4..][..4];
                    for c in 0..4 {
                        sum[c] += p[c] as u32;
                    }
                }
            }
            let n = ((y1 - y0) * (x1 - x0)) as u32;
            let o = &mut out[(ty * w as usize + tx) * 4..][..4];
            for c in 0..4 {
                o[c] = (sum[c] / n) as u8;
            }
        }
    }
    Image { width: w, height: h, rgba: out }
}

/// What part of the image a view shows: `zoom` screen pixels per image
/// pixel, centred on (`cx`, `cy`) in image pixels, clamped so the image
/// covers the box where it can.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub zoom: f32,
    pub cx: f32,
    pub cy: f32,
}

impl View {
    pub fn fitted(img_w: u32, img_h: u32, box_w: u32, box_h: u32) -> View {
        let (w, _) = fit(img_w, img_h, box_w, box_h);
        View { zoom: w as f32 / img_w as f32, cx: img_w as f32 / 2.0, cy: img_h as f32 / 2.0 }
    }

    /// Keeps the centre where the image still fills the box.
    pub fn clamp(&mut self, img_w: u32, img_h: u32, box_w: u32, box_h: u32) {
        let half_w = box_w as f32 / 2.0 / self.zoom;
        let half_h = box_h as f32 / 2.0 / self.zoom;
        let clamp_axis = |c: f32, half: f32, size: f32| {
            if half * 2.0 >= size { size / 2.0 } else { c.clamp(half, size - half) }
        };
        self.cx = clamp_axis(self.cx, half_w, img_w as f32);
        self.cy = clamp_axis(self.cy, half_h, img_h as f32);
    }
}

/// Draws the view into a `box_w`×`box_h` ARGB8888 buffer (`pitch` bytes a
/// row) by nearest sampling, filling the rest with `background`.
pub fn render(img: &Image, view: View, out: &mut [u8], pitch: usize, box_w: u32, box_h: u32, background: u32) {
    let (iw, ih) = (img.width as f32, img.height as f32);
    for y in 0..box_h as usize {
        let sy = view.cy + (y as f32 + 0.5 - box_h as f32 / 2.0) / view.zoom;
        let row = &mut out[y * pitch..y * pitch + box_w as usize * 4];
        for x in 0..box_w as usize {
            let sx = view.cx + (x as f32 + 0.5 - box_w as f32 / 2.0) / view.zoom;
            let px = if sx >= 0.0 && sy >= 0.0 && sx < iw && sy < ih {
                let p = &img.rgba[((sy as usize) * img.width as usize + sx as usize) * 4..][..4];
                let a = p[3] as u32;
                let bg = |shift: u32| (background >> shift) & 0xFF;
                let mix = |c: u8, shift: u32| (c as u32 * a + bg(shift) * (255 - a)) / 255;
                0xFF00_0000 | mix(p[0], 16) << 16 | mix(p[1], 8) << 8 | mix(p[2], 0)
            } else {
                background
            };
            row[x * 4..x * 4 + 4].copy_from_slice(&px.to_le_bytes());
        }
    }
}
