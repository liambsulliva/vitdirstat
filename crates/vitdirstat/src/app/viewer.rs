//! The read-only viewers as full-screen overlays: text with search, hex,
//! images, audio and `param.sfo`. A header names the file, a footer lists
//! the buttons, and the body is the viewer's own. The app only asks for
//! files and pages; the frontend reads them and fills [`Viewer::content`].
//!
//! A press inside a viewer redraws the viewer alone, never the map, so
//! scrolling stays quick.

// The host runner draws one frame and opens no files.
#![cfg_attr(not(target_os = "vita"), allow(dead_code))]

use vitdirstat_core::layout::{SCREEN_H, SCREEN_W};
use vitdirstat_core::text::{HEADING, META, SMALL, Style};
use vitdirstat_core::viewer::{self, Kind, audio, hex, image, text as vtext};
use vitdirstat_core::{Rect, format, palette};

use super::{App, Button};

// The frontend answers the confirms through these.
#[cfg_attr(not(target_os = "vita"), allow(unused_imports))]
pub use super::files::{InstallInfo, set_install_info, set_uninstall_step, set_uninstall_title, set_unpacked, uninstall_ended};

pub const TOP: i32 = 56;
pub const BOTTOM: i32 = SCREEN_H as i32 - 41;
/// Where an image draws, between the header and the footer.
pub const BODY: Rect = Rect::new(0, TOP, SCREEN_W as i32, BOTTOM - TOP);
const PAD: i32 = 24;
const LINE_H: i32 = 22;
const TEXT_STYLE: Style = META;
const ROWS: usize = ((BOTTOM - TOP - 8) / LINE_H) as usize;
const HEX_CELL: i32 = 27;
const HEX_X: i32 = PAD + 112;
const ASCII_X: i32 = HEX_X + 16 * HEX_CELL + 24;
const ASCII_CELL: i32 = 11;
const SFO_W: i32 = 600;
const SFO_KEY_W: i32 = 184;

/// What the app asks the frontend for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// Read `path` (`size` bytes, from the scan) and open it in `kind`.
    Open { path: String, size: u64, kind: Kind },
    /// Read the hex rows from `offset` on.
    HexPage { offset: u64 },
    /// Show the on-screen keyboard for a search term.
    Search,
    /// Read an archive's index for the Extract here confirm.
    Measure { path: String },
    /// Read a VPK's or folder's param.sfo for the Install confirm.
    InstallInfo { path: String, size: u64 },
    /// The confirm closed before its reading finished: stop it.
    StopMeasure,
    /// Read the title's param.sfo for the Uninstall modal's heading.
    UninstallInfo { title_id: String },
    /// Close the app, remove `paths`, then have the promoter remove the
    /// title's app folder and LiveArea bubble.
    /// `expert` is the person's Expert setting, for the last check.
    Uninstall { title_id: String, paths: Vec<String>, keep: Vec<String>, expert: bool },
    /// Play (true) or pause, or seek by seconds. The viewer shows the new
    /// state at once, so the frame that took the press draws and traces it.
    AudioPlay(bool),
    AudioSeek(i32),
    /// The viewer closed; drop its file and stop any audio.
    Close,
}

pub struct AudioShown {
    pub position: f64,
    pub duration: Option<f64>,
    pub playing: bool,
    pub rate: u32,
    /// Why playback stopped, if it failed.
    pub problem: Option<String>,
}

pub struct ImageShown {
    pub width: u32,
    pub height: u32,
    /// 0 fits the screen, 1 is one image pixel a screen pixel, 2 doubles.
    pub zoom: u8,
    pub view: image::View,
}

pub enum Content {
    Loading,
    Failed(String),
    Text { text: String, rows: Vec<vtext::Row>, top: usize, search: Option<vtext::Search>, truncated: bool },
    Hex { size: u64, top: u64, cursor: u64, page_at: u64, page: Vec<u8> },
    Image(ImageShown),
    Audio(AudioShown),
    Sfo { rows: Vec<(String, String)>, index: usize, top: usize },
}

pub struct Viewer {
    pub path: String,
    pub name: String,
    pub size: u64,
    pub kind: Kind,
    pub content: Content,
}

/// Rows of the hex page the frontend reads at a time.
pub const HEX_ROWS: u64 = ROWS as u64;

#[derive(Default)]
pub struct Viewers {
    pub open: Option<Viewer>,
    /// The Extract here, Install or Uninstall modal, over the map.
    pub confirm: Option<super::files::Confirm>,
    pub stage: super::files::Stage,
    /// Where the modal drew what a finger can press.
    pub hits: Vec<(vitdirstat_core::Rect, super::files::Hit)>,
}

impl Viewers {
    /// ` viewer="..."` for the trace line, or nothing while none is open.
    pub fn trace(&self) -> String {
        let viewer = self.open.as_ref().map(|v| format!(" viewer={:?}", v.trace())).unwrap_or_default();
        let confirm =
            self.confirm.as_ref().map(|c| format!(" confirm={:?}", c.trace() + &self.stage.trace())).unwrap_or_default();
        viewer + &confirm
    }

    /// A viewer or a confirm has the buttons.
    pub fn is_open(&self) -> bool {
        self.open.is_some() || self.confirm.is_some()
    }
}

impl Viewer {
    pub fn trace(&self) -> String {
        let detail = match &self.content {
            Content::Loading => "loading".to_string(),
            Content::Failed(why) => format!("failed:{why}"),
            Content::Text { top, search, rows, .. } => format!(
                "top={top} rows={} search={}",
                rows.len(),
                search.as_ref().map(|s| format!("{}:{}", s.needle, s.status())).unwrap_or_default()
            ),
            Content::Hex { top, cursor, .. } => format!("top={top} cursor={cursor}"),
            Content::Image(i) => format!("{}x{} zoom={}", i.width, i.height, i.zoom),
            Content::Audio(a) => format!("playing={} at={:.0}", a.playing, a.position),
            Content::Sfo { index, rows, .. } => format!("index={index} rows={}", rows.len()),
        };
        format!("{:?}:{} {detail}", self.kind, self.name)
    }
}

/// Starts a viewer on `path`; the frontend reads the file next.
pub fn open(app: &mut App, path: String, size: u64, kind: Kind) {
    let name = path.rsplit(['/', ':']).find(|s| !s.is_empty()).unwrap_or(&path).to_string();
    app.close_overlay();
    app.actions.push(super::Action::View(Request::Open { path: path.clone(), size, kind }));
    app.viewers.open = Some(Viewer { path, name, size, kind, content: Content::Loading });
    draw(app);
}

/// Text arrived: decode and wrap it for the screen.
pub fn set_text(app: &mut App, bytes: &[u8], truncated: bool) {
    let text = vtext::decode(bytes);
    let rows = vtext::wrap(&text, app.font.as_mut(), TEXT_STYLE, SCREEN_W as i32 - 2 * PAD - 64);
    if let Some(v) = app.viewers.open.as_mut() {
        v.content = Content::Text { text, rows, top: 0, search: None, truncated };
    }
    draw(app);
}

pub fn set_content(app: &mut App, content: Content) {
    if let Some(v) = app.viewers.open.as_mut() {
        v.content = content;
    }
    draw(app);
}

/// A search term from the keyboard: jump to the first match after the top
/// of the screen.
pub fn search(app: &mut App, needle: &str) {
    let Some(Viewer { content: Content::Text { text, rows, top, search, .. }, .. }) = app.viewers.open.as_mut() else {
        return;
    };
    let from = rows.get(*top).map_or(0, |r| r.start);
    let s = vtext::Search::new(text, needle, from);
    if let Some(at) = s.at() {
        *top = scroll_to(vtext::row_of(rows, at), *top, rows.len());
    }
    *search = Some(s);
    draw(app);
}

fn scroll_to(row: usize, top: usize, total: usize) -> usize {
    let top = if row < top || row >= top + ROWS { row.saturating_sub(ROWS / 3) } else { top };
    top.min(total.saturating_sub(ROWS))
}

/// Handles a button while a viewer is open. Returns true when the viewer
/// closed and the map needs drawing again.
pub fn press(app: &mut App, button: Button) -> bool {
    if app.viewers.confirm.is_some() {
        return super::files::press_confirm(app, button);
    }
    let Some(v) = app.viewers.open.as_mut() else { return false };
    if button == Button::Back {
        app.viewers.open = None;
        app.actions.push(super::Action::View(Request::Close));
        return true;
    }
    let mut request = None;
    match &mut v.content {
        Content::Text { rows, top, search, .. } => {
            let last = rows.len().saturating_sub(ROWS);
            match button {
                Button::Up => *top = top.saturating_sub(1),
                Button::Down => *top = (*top + 1).min(last),
                Button::Left => *top = top.saturating_sub(ROWS - 1),
                Button::Right => *top = (*top + ROWS - 1).min(last),
                Button::View => request = Some(Request::Search),
                Button::Mark | Button::Open => {
                    let hit = match search.as_mut() {
                        Some(s) if button == Button::Mark => s.next(),
                        Some(s) => s.prev(),
                        None => None,
                    };
                    if let Some(at) = hit {
                        *top = scroll_to(vtext::row_of(rows, at), *top, rows.len());
                    }
                }
                _ => return false,
            }
        }
        Content::Hex { size, top, cursor, page_at, page } => {
            let delta = match button {
                Button::Up => -1,
                Button::Down => 1,
                Button::Left => -(ROWS as i64),
                Button::Right => ROWS as i64,
                _ => return false,
            };
            *cursor = hex::step(*cursor, delta, *size);
            *top = hex::scroll_to(*cursor, *top, ROWS as u64);
            let want = *top * hex::PER_ROW;
            let have = *page_at..*page_at + page.len() as u64;
            let need_end = (want + ROWS as u64 * hex::PER_ROW).min(*size);
            if !(have.contains(&want) || page.is_empty() && want == *page_at) || need_end > have.end {
                request = Some(Request::HexPage { offset: want });
            }
        }
        Content::Image(img) => {
            let step = 96.0 / img.view.zoom;
            match button {
                Button::View | Button::Open => {
                    img.zoom = (img.zoom + 1) % 3;
                    let centre = (img.view.cx, img.view.cy);
                    img.view = match img.zoom {
                        0 => image::View::fitted(img.width, img.height, BODY.w as u32, BODY.h as u32),
                        z => image::View { zoom: z as f32, cx: centre.0, cy: centre.1 },
                    };
                }
                Button::Up => img.view.cy -= step,
                Button::Down => img.view.cy += step,
                Button::Left => img.view.cx -= step,
                Button::Right => img.view.cx += step,
                _ => return false,
            }
            img.view.clamp(img.width, img.height, BODY.w as u32, BODY.h as u32);
        }
        Content::Audio(a) => match button {
            Button::Open => {
                a.playing = !a.playing;
                request = Some(Request::AudioPlay(a.playing));
            }
            Button::Left => request = Some(Request::AudioSeek(-10)),
            Button::Right => request = Some(Request::AudioSeek(10)),
            _ => return false,
        },
        Content::Sfo { rows, index, top } => {
            let visible = sfo_rows_visible();
            match button {
                Button::Up => *index = index.saturating_sub(1),
                Button::Down => *index = (*index + 1).min(rows.len().saturating_sub(1)),
                _ => return false,
            }
            if *index < *top {
                *top = *index;
            } else if *index >= *top + visible {
                *top = *index + 1 - visible;
            }
        }
        Content::Loading | Content::Failed(_) => return false,
    }
    if let Some(r) = request {
        app.actions.push(super::Action::View(r));
    }
    draw(app);
    false
}

/// A tap: the top half of the body pages up, the bottom half down, and
/// a tap on the footer's ○ closes.
pub fn tap(app: &mut App, x: i32, y: i32) -> bool {
    if app.viewers.confirm.is_some() {
        return super::files::tap_confirm(app, x, y);
    }
    if app.viewers.open.is_none() {
        return false;
    }
    if y >= BOTTOM && x < 200 {
        return press(app, Button::Back);
    }
    let is_audio = matches!(app.viewers.open.as_ref().map(|v| &v.content), Some(Content::Audio(_)));
    let button = if is_audio {
        Button::Open
    } else if y < TOP + (BOTTOM - TOP) / 2 {
        Button::Left
    } else {
        Button::Right
    };
    press(app, button)
}

fn sfo_rows_visible() -> usize {
    ((SCREEN_H as i32 - 2 * 40 - 62 - 48 - 8) / 30) as usize
}

pub fn draw(app: &mut App) {
    if app.viewers.confirm.is_some() {
        super::files::draw_confirm(app);
        return;
    }
    let Some(v) = app.viewers.open.as_ref() else { return };
    let kind = v.kind;
    app.pixels.fill(palette::BG);
    if kind == Kind::Sfo {
        draw_sfo(app);
    } else {
        draw_chrome(app);
        draw_body(app);
    }
    app.dirty = true;
}

fn hints(kind: Kind, content: &Content) -> Vec<(&'static str, &'static str)> {
    match (kind, content) {
        (_, Content::Text { search: Some(_), .. }) => {
            vec![("↑↓", "Scroll"), ("←→", "Page"), ("△", "Search"), ("□", "Next"), ("×", "Previous"), ("○", "Close")]
        }
        (_, Content::Text { .. }) => vec![("↑↓", "Scroll"), ("←→", "Page"), ("△", "Search"), ("○", "Close")],
        (_, Content::Hex { .. }) => vec![("↑↓", "Row"), ("←→", "Page"), ("○", "Close")],
        (_, Content::Image(_)) => vec![("△", "Zoom"), ("✛", "Move"), ("○", "Close")],
        (_, Content::Audio(a)) if a.playing => vec![("×", "Pause"), ("←→", "10 s"), ("○", "Close")],
        (_, Content::Audio(_)) => vec![("×", "Play"), ("←→", "10 s"), ("○", "Close")],
        _ => vec![("○", "Close")],
    }
}

fn draw_hints(app: &mut App, hints: &[(&str, &str)], x: i32, y: i32) {
    let mut x = x;
    for &(glyph, label) in hints {
        x = match glyph {
            "○" => {
                app.ring(x + 5, y - 6, 5);
                x + 11
            }
            "△" => {
                app.triangle(x, y, 11);
                x + 12
            }
            "□" => {
                for r in [Rect::new(x, y - 10, 10, 1), Rect::new(x, y - 1, 10, 1), Rect::new(x, y - 10, 1, 10), Rect::new(x + 9, y - 10, 1, 10)] {
                    app.fill(r, palette::FG);
                }
                x + 11
            }
            "✛" => {
                app.fill(Rect::new(x, y - 6, 11, 1), palette::FG);
                app.fill(Rect::new(x + 5, y - 11, 1, 11), palette::FG);
                x + 11
            }
            "↑↓" | "←→" => {
                let label = if glyph == "↑↓" { "Up Down" } else { "Left Right" };
                app.text(x, y, label, META.bold(), palette::FG)
            }
            _ => app.text(x, y, glyph, META.bold(), palette::FG),
        };
        x = app.text(x + 6, y, label, META, palette::FG_MUTED) + 16;
    }
}

fn draw_chrome(app: &mut App) {
    let Some(v) = app.viewers.open.as_ref() else { return };
    let (name, path, kind, size) = (v.name.clone(), v.path.clone(), v.kind, v.size);
    let hints = hints(kind, &v.content);
    let info = match &v.content {
        Content::Text { search: Some(s), .. } => format!("\"{}\" {}", s.needle, s.status()),
        Content::Image(i) => format!("{}×{}  {}", i.width, i.height, ["Fit", "100%", "200%"][i.zoom as usize]),
        _ => format::size(size),
    };
    let right = SCREEN_W as i32 - PAD;
    let info_w = app.width(&info, META);
    let y = app.baseline(8, 28.0, HEADING.bold());
    let name = app.truncate(&name, HEADING.bold(), right - PAD - info_w - 24 - 80);
    let end = app.text(PAD, y, &name, HEADING.bold(), palette::FG);
    app.text(end + 12, y, kind.label(), META, palette::FG_MUTED);
    app.text(right - info_w, y, &info, META, palette::FG_MUTED);
    let y = app.baseline(36, 16.0, SMALL);
    let (path, fitted) = app.fit(&path, SMALL, right - PAD);
    app.text(PAD, y, &path, fitted, palette::FG_MUTED);
    app.fill(Rect::new(0, TOP - 1, SCREEN_W as i32, 1), palette::BORDER);
    app.fill(Rect::new(0, BOTTOM, SCREEN_W as i32, 1), palette::BORDER);
    let y = app.baseline(BOTTOM + 1 + 8, 22.5, META);
    draw_hints(app, &hints, PAD, y);
}

fn draw_body(app: &mut App) {
    let Some(v) = app.viewers.open.take() else { return };
    match &v.content {
        Content::Loading => message(app, "Opening…"),
        Content::Failed(why) => message(app, why),
        Content::Text { text, rows, top, search, truncated } => {
            draw_text(app, text, rows, *top, search.as_ref(), *truncated)
        }
        Content::Hex { size, top, cursor, page_at, page } => draw_hex(app, *size, *top, *cursor, *page_at, page),
        // The frontend draws the picture itself over this box.
        Content::Image(_) => {}
        Content::Audio(a) => draw_audio(app, a),
        Content::Sfo { .. } => {}
    }
    app.viewers.open = Some(v);
}

fn message(app: &mut App, text: &str) {
    let y = app.baseline(TOP + 24, 22.5, META);
    app.text(PAD, y, text, META, palette::FG_MUTED);
}

fn draw_text(app: &mut App, text: &str, rows: &[vtext::Row], top: usize, search: Option<&vtext::Search>, truncated: bool) {
    let digits = rows.last().map_or(1, |r| r.line.to_string().len()) as i32;
    let num_w = (digits * 9).max(27);
    let x = PAD + num_w + 16;
    let hit = search.and_then(|s| s.at().map(|at| (at, at + s.needle.len())));
    for (i, row) in rows.iter().skip(top).take(ROWS).enumerate() {
        let row_top = TOP + 4 + i as i32 * LINE_H;
        let y = app.baseline(row_top, LINE_H as f32, TEXT_STYLE);
        if row.first {
            let n = row.line.to_string();
            let w = app.width(&n, SMALL);
            app.text(PAD + num_w - w, y, &n, SMALL, palette::FG_MUTED);
        }
        let line = &text[row.start..row.end];
        let ground = match hit {
            Some((a, b)) if a < row.end.max(row.start + 1) && b > row.start => palette::HOVER,
            _ => palette::BG,
        };
        if ground != palette::BG {
            app.fill(Rect::new(x - 4, row_top, SCREEN_W as i32 - x - PAD + 8, LINE_H), ground);
        }
        let end = app.text_on(x, y, line, TEXT_STYLE, palette::FG, ground);
        // Underline the current match.
        if let Some((a, b)) = hit.filter(|&(a, b)| a >= row.start && b <= row.end) {
            let before = app.width(&text[row.start..a], TEXT_STYLE);
            let w = app.width(&text[a..b], TEXT_STYLE);
            app.fill(Rect::new(x + before, y + 3, w, 2), palette::FG);
        }
        let _ = end;
    }
    if truncated && top + ROWS >= rows.len() {
        let y = app.baseline(BOTTOM - LINE_H - 4, LINE_H as f32, SMALL);
        let note = format!("Showing the first {}.", format::size(vtext::MAX_BYTES as u64));
        app.text(x, y, &note, SMALL, palette::FG_MUTED);
    }
}

fn draw_hex(app: &mut App, size: u64, top: u64, cursor: u64, page_at: u64, page: &[u8]) {
    for i in 0..ROWS as u64 {
        let row = top + i;
        if row >= hex::rows(size) || (size == 0 && row > 0) {
            break;
        }
        let offset = row * hex::PER_ROW;
        let row_top = TOP + 4 + i as i32 * LINE_H;
        let ground = if row == cursor { palette::HOVER } else { palette::BG };
        if ground != palette::BG {
            app.fill(Rect::new(PAD - 8, row_top, SCREEN_W as i32 - 2 * PAD + 16, LINE_H), ground);
        }
        let y = app.baseline(row_top, LINE_H as f32, TEXT_STYLE);
        let label = hex::offset_label(offset, size);
        app.text_on(PAD, y, &label, TEXT_STYLE, palette::FG_MUTED, ground);
        let start = offset.saturating_sub(page_at) as usize;
        if offset < page_at || start >= page.len() {
            continue;
        }
        let bytes = &page[start..(start + hex::PER_ROW as usize).min(page.len())];
        for (j, cell) in hex::hex_cells(bytes).iter().enumerate() {
            let cx = HEX_X + j as i32 * HEX_CELL + if j >= 8 { 8 } else { 0 };
            app.text_on(cx, y, cell, TEXT_STYLE, palette::FG, ground);
        }
        for (j, c) in hex::ascii(bytes).chars().enumerate() {
            let mut buf = [0u8; 4];
            let colour = if c == '.' && bytes[j] != b'.' { palette::FG_MUTED } else { palette::FG };
            app.text_on(ASCII_X + j as i32 * ASCII_CELL, y, c.encode_utf8(&mut buf), TEXT_STYLE, colour, ground);
        }
    }
}

fn draw_audio(app: &mut App, a: &AudioShown) {
    let x = PAD;
    let mut top = TOP + 48;
    let state = match (&a.problem, a.playing) {
        (Some(p), _) => p.clone(),
        (None, true) => "Playing".into(),
        (None, false) => "Paused".into(),
    };
    let y = app.baseline(top, 28.0, HEADING.bold());
    app.text(x, y, &state, HEADING.bold(), palette::FG);
    top += 48;
    let w = SCREEN_W as i32 - 2 * PAD;
    app.fill(Rect::new(x, top, w, 1), palette::BORDER);
    if let Some(d) = a.duration.filter(|d| *d > 0.0) {
        let done = ((a.position / d).clamp(0.0, 1.0) * w as f64) as i32;
        app.fill(Rect::new(x, top - 1, done, 3), palette::FG);
    }
    top += 12;
    let y = app.baseline(top, 22.5, META);
    let left = audio::clock(a.position);
    app.text(x, y, &left, META, palette::FG);
    if let Some(d) = a.duration {
        let right = audio::clock(d);
        let rw = app.width(&right, META);
        app.text(x + w - rw, y, &right, META, palette::FG_MUTED);
    }
    let y = app.baseline(top + 32, 22.5, SMALL);
    let rate = format!("{} Hz", a.rate);
    app.text(x, y, &rate, SMALL, palette::FG_MUTED);
}

/// The `param.sfo` panel, as the mockup's `SfoViewer.svelte`: name and
/// path, then key and value rows, then how to scroll and close.
fn draw_sfo(app: &mut App) {
    let Some(v) = app.viewers.open.take() else { return };
    let visible = sfo_rows_visible();
    let (rows, index, top) = match &v.content {
        Content::Sfo { rows, index, top } => (rows.clone(), *index, *top),
        Content::Failed(why) => (vec![(String::new(), why.clone())], usize::MAX, 0),
        _ => (Vec::new(), usize::MAX, 0),
    };
    let shown = rows.len().min(visible) as i32;
    let h = 2 + 62 + 1 + 8 + shown.max(1) * 30 + 8 + 1 + 47;
    let panel = Rect::new((SCREEN_W as i32 - SFO_W) / 2, (SCREEN_H as i32 - h) / 2, SFO_W, h);
    app.fill(panel, palette::BORDER);
    app.fill(Rect::new(panel.x + 1, panel.y + 1, panel.w - 2, panel.h - 2), palette::BG);
    let x = panel.x + 1 + PAD;
    let inner = SFO_W - 2 - 2 * PAD;
    let y = app.baseline(panel.y + 1 + 14, 28.0, HEADING.bold());
    let name = app.truncate(&v.name, HEADING.bold(), inner);
    app.text(x, y, &name, HEADING.bold(), palette::FG);
    let y = app.baseline(panel.y + 1 + 42, 16.0, SMALL);
    let (path, fitted) = app.fit(&v.path, SMALL, inner);
    app.text(x, y, &path, fitted, palette::FG_MUTED);
    app.fill(Rect::new(panel.x + 1, panel.y + 1 + 62, panel.w - 2, 1), palette::BORDER);
    let mut row_top = panel.y + 1 + 63 + 8;
    for (i, (key, value)) in rows.iter().enumerate().skip(top).take(visible) {
        let ground = if i == index { palette::HOVER } else { palette::BG };
        if ground != palette::BG {
            app.fill(Rect::new(panel.x + 1, row_top, panel.w - 2, 30), ground);
        }
        let y = app.baseline(row_top, 30.0, META);
        app.text_on(x, y, key, META, palette::FG_MUTED, ground);
        let (value, fitted) = app.fit(value, META, inner - SFO_KEY_W - 16);
        app.text_on(x + SFO_KEY_W + 16, y, &value, fitted, palette::FG, ground);
        row_top += 30;
    }
    let footer = panel.bottom() - 1 - 47;
    app.fill(Rect::new(panel.x + 1, footer, panel.w - 2, 1), palette::BORDER);
    let y = app.baseline(footer + 1 + 12, 22.5, META);
    draw_hints(app, &[("↑↓", "Scroll"), ("○", "Close")], x, y);
    app.viewers.open = Some(v);
}

/// Picks the viewer for a file from its name alone, for the menu label.
pub fn guess(name: &str) -> Kind {
    viewer::kind_for_name(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Action;
    use vitdirstat_core::Tree;

    fn playing_sound(playing: bool) -> App {
        let tree = Tree::new("ux0:", 0);
        let mut app = App::new(&tree, Box::new(crate::font::NoFont));
        app.viewers.open = Some(Viewer {
            path: "ux0:music/a.ogg".into(),
            name: "a.ogg".into(),
            size: 1,
            kind: Kind::Audio,
            content: Content::Audio(AudioShown { position: 1.0, duration: Some(9.0), playing, rate: 44100, problem: None }),
        });
        app
    }

    // Run 11: the trace of the first × after opening a sound still said
    // playing=true, because the toggle waited for the next frame.
    #[test]
    fn cross_shows_the_new_play_state_in_its_own_frame() {
        let mut app = playing_sound(true);
        press(&mut app, Button::Open);
        assert!(app.viewers.trace().contains("playing=false"), "{}", app.viewers.trace());
        assert!(app.take_actions().contains(&Action::View(Request::AudioPlay(false))));
        press(&mut app, Button::Open);
        assert!(app.viewers.trace().contains("playing=true"), "{}", app.viewers.trace());
        assert!(app.take_actions().contains(&Action::View(Request::AudioPlay(true))));
    }

    #[test]
    fn cross_on_an_ended_sound_asks_to_play() {
        let mut app = playing_sound(false);
        press(&mut app, Button::Open);
        assert!(app.take_actions().contains(&Action::View(Request::AudioPlay(true))));
    }
}
