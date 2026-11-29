//! The Vita's system font through libpvf: the Latin sans-serif face,
//! regular and bold, scaled to any pixel size.

use std::collections::HashMap;
use std::ffi::c_void;

use vitasdk_sys::*;
use vitdirstat_core::text::{Measure, Style};

use crate::font::{Font, Glyph};
use crate::log::log;

unsafe extern "C" {
    fn malloc(size: usize) -> *mut c_void;
    fn realloc(ptr: *mut c_void, size: usize) -> *mut c_void;
    fn free(ptr: *mut c_void);
}

unsafe extern "C" fn pvf_alloc(_: ScePvfPointer, size: ScePvfU32) -> ScePvfPointer {
    // SAFETY: plain allocation for libpvf, freed through `pvf_free`.
    unsafe { malloc(size as usize) }
}

unsafe extern "C" fn pvf_realloc(_: ScePvfPointer, old: ScePvfPointer, size: ScePvfU32) -> ScePvfPointer {
    // SAFETY: `old` came from `pvf_alloc` or `pvf_realloc`.
    unsafe { realloc(old, size as usize) }
}

unsafe extern "C" fn pvf_free(_: ScePvfPointer, ptr: ScePvfPointer) {
    // SAFETY: `ptr` came from `pvf_alloc` or `pvf_realloc`.
    unsafe { free(ptr) }
}

const DPI: f32 = 128.0;

struct Face {
    id: ScePvfFontId,
    size: u8,
}

pub struct Pvf {
    faces: [Face; 2],
    glyphs: HashMap<(char, Style), Option<Glyph>>,
    advances: HashMap<(char, Style), i32>,
    metrics: HashMap<Style, (i32, i32)>,
}

// SAFETY: the font is used from the frontend thread only; the raw handles
// just make the type !Send by default.
unsafe impl Send for Pvf {}

impl Pvf {
    pub fn open() -> Result<Pvf, String> {
        let mut params = ScePvfInitRec {
            userData: std::ptr::null_mut(),
            maxNumFonts: 2,
            cache: std::ptr::null_mut(),
            reserved: std::ptr::null_mut(),
            allocFunc: Some(pvf_alloc),
            reallocFunc: Some(pvf_realloc),
            freeFunc: Some(pvf_free),
        };
        let mut err = 0;
        // SAFETY: `params` outlives the call; the library copies it.
        let lib = unsafe { scePvfNewLib(&mut params, &mut err) };
        if lib.is_null() {
            return Err(format!("scePvfNewLib: {:#010x}", err as u32));
        }
        // vita2d's settings: libpvf returns nothing until the EM is set.
        // SAFETY: `lib` is a live library handle.
        unsafe {
            scePvfSetEM(lib, 72.0 / (10.125 * DPI));
            scePvfSetResolution(lib, DPI, DPI);
        }
        let regular = open_face(lib, SCE_PVF_STYLE_REGULAR)?;
        let bold = match open_face(lib, SCE_PVF_STYLE_BOLD) {
            Ok(b) if b != regular => b,
            _ => {
                log!("no bold Latin face; emboldening the regular one");
                let b = open_face(lib, SCE_PVF_STYLE_REGULAR)?;
                // SAFETY: `b` is a live font handle.
                unsafe { scePvfSetEmboldenRate(b, 10.0) };
                b
            }
        };
        Ok(Pvf {
            faces: [Face { id: regular, size: 0 }, Face { id: bold, size: 0 }],
            glyphs: HashMap::new(),
            advances: HashMap::new(),
            metrics: HashMap::new(),
        })
    }

    fn face(&mut self, style: Style) -> ScePvfFontId {
        let face = &mut self.faces[style.bold as usize];
        if face.size != style.size {
            let pt = style.size as f32 * 72.0 / DPI;
            // SAFETY: a live font handle.
            unsafe { scePvfSetCharSize(face.id, pt, pt) };
            face.size = style.size;
        }
        face.id
    }

    fn info(&mut self, c: char, style: Style) -> Option<ScePvfCharInfo> {
        let code = u16::try_from(c as u32).ok()?;
        let id = self.face(style);
        // SAFETY: plain data the call fills in.
        let mut info: ScePvfCharInfo = unsafe { std::mem::zeroed() };
        // SAFETY: `id` is live and `info` is writable.
        let err = unsafe { scePvfGetCharInfo(id, code, &mut info) };
        (err == 0).then_some(info)
    }
}

fn open_face(lib: ScePvfLibId, style: ScePvfStyleCode) -> Result<ScePvfFontId, String> {
    // SAFETY: plain data.
    let mut want: ScePvfFontStyleInfo = unsafe { std::mem::zeroed() };
    want.familyCode = SCE_PVF_FAMILY_SANSERIF as u16;
    want.style = style as u16;
    want.languageCode = SCE_PVF_LANGUAGE_LATIN as u16;
    let mut err = 0;
    // SAFETY: `lib` is live and `want` outlives the call.
    let index = unsafe { scePvfFindOptimumFont(lib, &mut want, &mut err) };
    if err != 0 || index < 0 {
        return Err(format!("scePvfFindOptimumFont: {:#010x}", err as u32));
    }
    // SAFETY: as above; the index came from the library.
    let id = unsafe { scePvfOpen(lib, index, SCE_PVF_FILEBASEDSTREAM, &mut err) };
    if id.is_null() {
        return Err(format!("scePvfOpen({index}): {:#010x}", err as u32));
    }
    // SAFETY: plain data the call fills in.
    let mut got: ScePvfFontStyleInfo = unsafe { std::mem::zeroed() };
    // SAFETY: `lib` is live and `got` is writable.
    unsafe { scePvfGetFontInfoByIndexNumber(lib, &mut got, index) };
    let name = String::from_utf8_lossy(&got.styleName).trim_end_matches('\0').to_string();
    let file = String::from_utf8_lossy(&got.fileName).trim_end_matches('\0').to_string();
    log!("font {index} for style {style}: {name} ({file})");
    Ok(id)
}

impl Measure for Pvf {
    fn advance(&mut self, c: char, style: Style) -> i32 {
        if let Some(&a) = self.advances.get(&(c, style)) {
            return a;
        }
        let a = self.info(c, style).map_or(0, |i| i.glyphMetrics.horizontalAdvance64);
        self.advances.insert((c, style), a);
        a
    }

    fn ascent(&mut self, style: Style) -> i32 {
        self.metrics(style).0
    }

    fn descent(&mut self, style: Style) -> i32 {
        self.metrics(style).1
    }
}

impl Pvf {
    fn metrics(&mut self, style: Style) -> (i32, i32) {
        if let Some(&m) = self.metrics.get(&style) {
            return m;
        }
        // The font-wide metrics don't follow the character size, so measure
        // the face's height on H and its depth on g.
        let ascent = self.info('H', style).map_or(style.size as i32 * 3 / 4, |i| (i.glyphMetrics.horizontalBearingY64 + 32) >> 6);
        let descent = self.info('g', style).map_or(style.size as i32 / 4, |i| {
            let g = i.glyphMetrics;
            ((g.height64 as i32 - g.horizontalBearingY64).max(0) + 32) >> 6
        });
        let m = (ascent, descent);
        log!("font metrics at {}{}: ascent {} descent {}", style.size, if style.bold { " bold" } else { "" }, m.0, m.1);
        self.metrics.insert(style, m);
        m
    }
}

impl Font for Pvf {
    fn glyph(&mut self, c: char, style: Style) -> Option<&Glyph> {
        if !self.glyphs.contains_key(&(c, style)) {
            let g = self.render(c, style);
            self.glyphs.insert((c, style), g);
        }
        self.glyphs.get(&(c, style))?.as_ref()
    }
}

impl Pvf {
    fn render(&mut self, c: char, style: Style) -> Option<Glyph> {
        let info = self.info(c, style)?;
        let id = self.face(style);
        let mut rect = ScePvfIrect { width: 0, height: 0 };
        // SAFETY: `id` is live and `rect` is writable.
        if unsafe { scePvfGetCharImageRect(id, c as u16, &mut rect) } != 0 {
            return None;
        }
        let (w, h) = (rect.width as usize, rect.height as usize);
        if w == 0 || h == 0 {
            return None;
        }
        let g = info.glyphMetrics;
        let left = g.horizontalBearingX64 >> 6;
        let top = (g.horizontalBearingY64 + 63) >> 6;
        let mut alpha = vec![0u8; w * h];
        let mut image = ScePvfUserImageBufferRec {
            pixelFormat: SCE_PVF_USERIMAGE_DIRECT8,
            // Where the pen sits inside the buffer.
            xPos64: -left * 64,
            yPos64: top * 64,
            rect,
            bytesPerLine: w as u16,
            reserved: 0,
            buffer: alpha.as_mut_ptr(),
        };
        // SAFETY: `alpha` holds `rect` at `bytesPerLine` a row.
        if unsafe { scePvfGetCharGlyphImage(id, c as u16, &mut image) } != 0 {
            return None;
        }
        Some(Glyph { left, top, w, h, alpha })
    }
}
