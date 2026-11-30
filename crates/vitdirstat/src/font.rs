//! Glyphs for the text layer, and the pass that draws them into the P8
//! screen buffer through the palette's antialiasing ramps.

use vitdirstat_core::palette;
use vitdirstat_core::text::{Measure, Span, Style};

/// One rendered character: coverage from 0 to 255, `w` × `h`, placed
/// `left` px right of the pen and `top` px above the baseline.
#[derive(Clone)]
pub struct Glyph {
    pub left: i32,
    pub top: i32,
    pub w: usize,
    pub h: usize,
    pub alpha: Vec<u8>,
}

/// Glyphs, advances and metrics one font thread has worked out, for
/// another to take instead of rendering again. The Vita's warm-up thread
/// fills it while the app loads its caches.
#[cfg_attr(not(target_os = "vita"), allow(dead_code))]
#[derive(Default)]
pub struct GlyphCache {
    pub glyphs: std::collections::HashMap<(char, Style), Option<Glyph>>,
    pub advances: std::collections::HashMap<(char, Style), i32>,
    pub metrics: std::collections::HashMap<Style, (i32, i32)>,
}

pub trait Font: Measure {
    /// `None` when the font has no picture for `c`, such as a space.
    fn glyph(&mut self, c: char, style: Style) -> Option<&Glyph>;
}

/// The host runner's stand-in: Zen Kaku Gothic New's rough proportions,
/// so layout and truncation behave, and no pictures, so the host image
/// has no text.
#[cfg_attr(target_os = "vita", allow(dead_code))]
pub struct NoFont;

impl Measure for NoFont {
    fn advance(&mut self, c: char, style: Style) -> i32 {
        let em = if c == ' ' { 0.28 } else { 0.55 } + if style.bold { 0.03 } else { 0.0 };
        (style.size as f32 * em * 64.0) as i32
    }
    fn ascent(&mut self, style: Style) -> i32 {
        (style.size as f32 * 0.86).round() as i32
    }
    fn descent(&mut self, style: Style) -> i32 {
        (style.size as f32 * 0.24).round() as i32
    }
}

impl Font for NoFont {
    fn glyph(&mut self, _: char, _: Style) -> Option<&Glyph> {
        None
    }
}

/// Where and how [`draw`] puts text: the baseline's start, and the palette
/// colours of the text and of what it sits on ([`palette::BG`] or
/// [`palette::HOVER`]).
#[derive(Clone, Copy)]
pub struct Pen {
    pub x: i32,
    pub y: i32,
    pub colour: u8,
    pub ground: u8,
}

/// Draws `s` from `pen`. Returns the pen's x after the last character.
pub fn draw(pixels: &mut [u8], stride: usize, font: &mut dyn Font, pen: Pen, s: &str, style: Style) -> i32 {
    let pen_at = pen;
    let Pen { x, y, colour, ground } = pen;
    let rows = (pixels.len() / stride) as i32;
    let mut pen = x << 6;
    for c in s.chars() {
        let advance = font.advance(c, style);
        if c == '›' {
            chevron(pixels, stride, Pen { x: pen >> 6, ..pen_at }, style);
        } else if let Some(g) = font.glyph(c, style) {
            let gx = (pen >> 6) + g.left;
            let gy = y - g.top;
            for row in 0..g.h as i32 {
                let py = gy + row;
                if py < 0 || py >= rows {
                    continue;
                }
                for col in 0..g.w as i32 {
                    let px = gx + col;
                    let a = g.alpha[row as usize * g.w + col as usize];
                    if a == 0 || px < 0 || px >= stride as i32 {
                        continue;
                    }
                    let at = py as usize * stride + px as usize;
                    let shade = palette::text(colour, a, ground);
                    // Overlapping glyph edges keep the stronger coverage.
                    if shade != ground && (pixels[at] == ground || shade == colour) {
                        pixels[at] = shade;
                    }
                }
            }
        }
        pen += advance;
    }
    (pen + 63) >> 6
}

/// Draws a line of styled spans, each in its own colour.
pub fn draw_spans(pixels: &mut [u8], stride: usize, font: &mut dyn Font, pen: Pen, spans: &[(Span, u8)]) -> i32 {
    let mut x = pen.x;
    for (span, colour) in spans {
        x = draw(pixels, stride, font, Pen { x, colour: *colour, ..pen }, &span.text, span.style);
    }
    x
}

/// › drawn as two antialiased strokes, since the system's Latin face
/// substitutes `>` for it. It fills the x-height, like the mockup's font.
fn chevron(pixels: &mut [u8], stride: usize, pen: Pen, style: Style) {
    let Pen { x, y, colour, ground } = pen;
    let size = style.size as f32;
    let (left, w) = (x as f32 + size * 0.14, size * 0.24);
    let (top, bottom) = (y as f32 - size * 0.52, y as f32 - size * 0.02);
    let mid = (top + bottom) / 2.0;
    let half = size * if style.bold { 0.065 } else { 0.045 } + 0.25;
    let segs = [((left, top), (left + w, mid)), ((left + w, mid), (left, bottom))];
    let rows = (pixels.len() / stride) as i32;
    for py in (top - 2.0) as i32..=(bottom + 2.0) as i32 {
        for px in (left - 2.0) as i32..=(left + w + 2.0) as i32 {
            if py < 0 || py >= rows || px < 0 || px >= stride as i32 {
                continue;
            }
            let p = (px as f32 + 0.5, py as f32 + 0.5);
            let d = segs.iter().map(|&(a, b)| distance(p, a, b)).fold(f32::MAX, f32::min);
            let a = (half + 0.5 - d).clamp(0.0, 1.0);
            if a > 0.0 {
                let at = py as usize * stride + px as usize;
                let shade = palette::text(colour, (a * 255.0) as u8, ground);
                if shade != ground && (pixels[at] == ground || shade == colour) {
                    pixels[at] = shade;
                }
            }
        }
    }
}

/// How far `p` is from the segment `a`–`b`.
pub fn distance(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
    ((p.0 - a.0 - t * dx).powi(2) + (p.1 - a.1 - t * dy).powi(2)).sqrt()
}
