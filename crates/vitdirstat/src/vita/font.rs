//! The Vita's system font through libpvf: the Latin sans-serif face,
//! regular and bold, scaled to any pixel size.

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::Instant;

use vitasdk_sys::*;
use vitdirstat_core::text::{Measure, Style};

use crate::font::{Font, Glyph, GlyphCache};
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

/// Held around every call into libpvf. The frame thread and the warm-up
/// thread each have their own instance, and libpvf isn't documented as
/// safe to enter from two threads at once, so they take turns: the frame
/// waits at most for the one glyph the warm-up is rendering.
static PVF: Mutex<()> = Mutex::new(());

fn pvf() -> MutexGuard<'static, ()> {
    PVF.lock().unwrap_or_else(|e| e.into_inner())
}

/// What every font instance has worked out, shared between the frame
/// thread's font and the warm-up thread's.
static SHARED: OnceLock<Mutex<GlyphCache>> = OnceLock::new();

fn shared() -> MutexGuard<'static, GlyphCache> {
    SHARED.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

/// Renders `list` into the shared cache on a thread of its own, from
/// launch on, so the first frame and the first menu find their glyphs
/// ready instead of rasterizing on the frame thread. The thread runs
/// below the frame thread's priority and yields after every glyph, so it
/// only takes time the interface doesn't need.
pub fn start_warmer(list: Vec<(Option<char>, Style)>) {
    let spawned = std::thread::Builder::new().name("font-warm".into()).stack_size(64 * 1024).spawn(move || {
        lower_priority();
        let started = Instant::now();
        let mut font = match Pvf::open() {
            Ok(f) => f,
            Err(e) => {
                log!("font warm-up can't open the font: {e}");
                return;
            }
        };
        for (c, style) in list {
            match c {
                None => {
                    font.metrics(style);
                }
                Some(c) => {
                    font.advance(c, style);
                    let _ = font.glyph(c, style);
                }
            }
            std::thread::yield_now();
        }
        // The warm-up's own instance closes now rather than at process
        // exit, so none of it is open if the app is killed later.
        font.close();
        log!("glyphs ready in {} ms", started.elapsed().as_millis());
    });
    if let Err(e) = spawned {
        log!("can't start the font warm-up: {e}");
    }
}

fn lower_priority() {
    // SAFETY: plain calls on the current thread (id 0).
    let now = unsafe { sceKernelGetThreadCurrentPriority() };
    if now >= 0 {
        // SAFETY: as above. 191 is the lowest a user thread may have.
        unsafe { sceKernelChangeThreadPriority(0, (now + 16).min(191)) };
    }
}

pub struct Pvf {
    lib: ScePvfLibId,
    faces: [Face; 2],
    glyphs: HashMap<(char, Style), Option<Glyph>>,
    advances: HashMap<(char, Style), i32>,
    metrics: HashMap<Style, (i32, i32)>,
}

// SAFETY: each instance stays on the thread that opened it (the frame
// thread or the warm-up thread); the raw handles just make the type !Send
// by default.
unsafe impl Send for Pvf {}

impl Pvf {
    pub fn open() -> Result<Pvf, String> {
        let _pvf = pvf();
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
            lib,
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

    /// Closes the faces and the library instance. Only the warm-up's
    /// instance is closed; the frame's lives as long as the app.
    fn close(self) {
        let _pvf = pvf();
        let [a, b] = &self.faces;
        // SAFETY: live handles this instance opened and nothing else uses.
        unsafe {
            scePvfClose(a.id);
            if b.id != a.id {
                scePvfClose(b.id);
            }
            scePvfDoneLib(self.lib);
        }
    }

    fn info(&mut self, c: char, style: Style) -> Option<ScePvfCharInfo> {
        let code = u16::try_from(c as u32).ok()?;
        let _pvf = pvf();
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
        let known = shared().advances.get(&(c, style)).copied();
        let a = match known {
            Some(a) => a,
            None => {
                let a = self.info(c, style).map_or(0, |i| i.glyphMetrics.horizontalAdvance64);
                shared().advances.insert((c, style), a);
                a
            }
        };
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
        let known = shared().metrics.get(&style).copied();
        if let Some(m) = known {
            self.metrics.insert(style, m);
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
        shared().metrics.insert(style, m);
        m
    }
}

impl Font for Pvf {
    fn glyph(&mut self, c: char, style: Style) -> Option<&Glyph> {
        if !self.glyphs.contains_key(&(c, style)) {
            let known = shared().glyphs.get(&(c, style)).cloned();
            let g = match known {
                Some(g) => g,
                None => {
                    let g = self.render(c, style);
                    shared().glyphs.insert((c, style), g.clone());
                    g
                }
            };
            self.glyphs.insert((c, style), g);
        }
        self.glyphs.get(&(c, style))?.as_ref()
    }
}

impl Pvf {
    fn render(&mut self, c: char, style: Style) -> Option<Glyph> {
        let info = self.info(c, style)?;
        let _pvf = pvf();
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
