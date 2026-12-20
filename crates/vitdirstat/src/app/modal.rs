//! The 520 px modal the file operations share with USB, FTP, Extract,
//! Install and Uninstall, as the mockup's `Panel`, `ModalProgress` and
//! `HoldBar` draw it: a centred panel with a 1 px border, laid out top
//! down from a list of blocks. [`App::modal`] measures the blocks, draws
//! the panel and returns where each block landed, in order, for touch.
//! Every line is one line: metadata that doesn't fit gets smaller, and
//! whatever still doesn't fit ends with an ellipsis.

use vitdirstat_core::text::{BODY, HEADING, META, SMALL, Style};
use vitdirstat_core::{Rect, format, palette};

use super::{App, SCREEN_H, SCREEN_W};

pub(super) const MODAL_W: i32 = 520;
/// The tallest a modal gets; a longer list scrolls inside it.
pub(super) const MODAL_MAX_H: i32 = 496;
const PAD: i32 = 24;
/// How wide a line of text can be inside the panel's padding.
pub(super) const MODAL_TEXT_W: i32 = MODAL_W - 2 - 2 * PAD;
/// Above a heading's title.
const HEAD_TOP: i32 = 16;
const LINE_H: i32 = 23;
const SMALL_H: i32 = 18;
const ROW_H: i32 = 40;
const FOOTER_H: i32 = 12 + LINE_H + 12;
const STEP_H: i32 = 40;
/// The column the marks of steps sit in.
const MARK_W: i32 = 24;
const DOT: i32 = 10;

/// A checkbox at the start of a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Check {
    On,
    Off,
    /// Ticked and greyed: part of the job whatever the person picks.
    Locked,
}

/// A mark before a row's label.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Icon {
    /// "+" for New folder here.
    Plus,
    /// A small outlined square for a folder.
    Folder,
}

/// Where a step of a running job is, as the mark before its label shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mark {
    Waiting,
    /// A spinner at frame `n` of [`SPINNER`].
    Running(u8),
    Done,
    Failed,
}

/// A command-line spinner's frames.
pub(super) const SPINNER: [&str; 4] = ["|", "/", "-", "\\"];

/// One choice row: a label, an optional muted line under it, and an
/// optional muted text at the right.
#[derive(Clone, Debug, Default)]
pub(super) struct RowSpec {
    pub label: String,
    /// Body size and bold, as an action row ("Copy here").
    pub strong: bool,
    /// Meta size, as a folder or summary row.
    pub small_label: bool,
    pub detail: Option<String>,
    pub focused: bool,
    pub muted: bool,
    pub check: Option<Check>,
    pub icon: Option<Icon>,
    pub right: Option<String>,
    /// A border along its top.
    pub rule: bool,
    /// Taller than the plain 40 px, as the 48 px action rows.
    pub tall: bool,
}

impl RowSpec {
    pub(super) fn new(label: impl Into<String>) -> RowSpec {
        RowSpec { label: label.into(), ..RowSpec::default() }
    }
}

/// A piece of a modal, top to bottom.
#[derive(Clone, Debug)]
pub(super) enum Block {
    /// The bold title and an optional muted line under it.
    Heading { title: String, line: Option<String> },
    /// A 1 px rule across the panel.
    Rule,
    Row(RowSpec),
    /// A muted label column 120 px wide and a value, as "Into" or "Free".
    /// Extract, Install and a running job's numbers use it.
    Info { label: String, value: String },
    /// One line of text, bold or plain, with the panel's padding.
    Note { text: String, bold: bool, muted: bool },
    /// The hold-to-confirm bar across the panel, filled `share` of the way.
    Hold { label: String, detail: String, share: f32, focused: bool },
    /// The bar and the step or file in hand. Its numbers follow as `Info`.
    Progress { share: f64, line: String },
    /// The destination picker's device line: "< uma0 >" and its room.
    Device { device: String, muted: bool, room: String },
    /// One step of a running job: its mark, its label and a muted line under
    /// it, such as what the running step is doing or why it failed.
    Step { mark: Mark, label: String, detail: Option<String> },
    /// Lines of plain text, as [`App::wrap`] breaks them.
    Text { lines: Vec<String> },
    /// Empty space.
    Gap(i32),
    /// The button hints under a rule, such as "× Open ○ Up".
    Footer(Vec<(String, String)>),
}

impl Block {
    fn height(&self) -> i32 {
        match self {
            Block::Heading { line, .. } => HEAD_TOP + 28 + line.as_ref().map_or(0, |_| 4 + LINE_H) + 12,
            Block::Rule => 1,
            Block::Row(r) => match (&r.detail, r.tall) {
                (Some(_), _) => 8 + 25 + SMALL_H + 8,
                (None, true) => 48,
                (None, false) => ROW_H,
            },
            Block::Info { .. } => LINE_H,
            Block::Note { .. } => LINE_H + 8,
            Block::Hold { .. } => 56,
            Block::Progress { .. } => 6 + 8 + LINE_H + 8,
            Block::Device { .. } => 8 + LINE_H + 8,
            Block::Step { detail, .. } => STEP_H + detail.as_ref().map_or(0, |_| SMALL_H + 4),
            Block::Text { lines } => lines.len() as i32 * LINE_H + 8,
            Block::Gap(h) => *h,
            Block::Footer(_) => 1 + FOOTER_H,
        }
    }
}

impl App {
    /// Draws `blocks` in a centred 520 px panel and returns each block's
    /// rect, in order.
    pub(super) fn modal(&mut self, blocks: &[Block]) -> Vec<Rect> {
        let h = (2 + blocks.iter().map(Block::height).sum::<i32>()).min(MODAL_MAX_H);
        let panel = Rect::new((SCREEN_W as i32 - MODAL_W) / 2, (SCREEN_H as i32 - h) / 2, MODAL_W, h);
        self.panel = Some(panel);
        self.fill(panel, palette::BORDER);
        self.fill(Rect::new(panel.x + 1, panel.y + 1, panel.w - 2, panel.h - 2), palette::BG);
        let (left, width) = (panel.x + 1, panel.w - 2);
        let (x, inner) = (left + PAD, width - 2 * PAD);
        let mut top = panel.y + 1;
        let mut rects = Vec::with_capacity(blocks.len());
        for b in blocks {
            let r = Rect::new(left, top, width, b.height());
            match b {
                Block::Heading { title, line } => {
                    let t = self.truncate(title, HEADING.bold(), inner);
                    let y = self.baseline(top + HEAD_TOP, 28.0, HEADING.bold());
                    self.text(x, y, &t, HEADING.bold(), palette::FG);
                    if let Some(line) = line {
                        let (l, fitted) = self.fit(line, META, inner);
                        let y = self.baseline(top + HEAD_TOP + 28 + 4, LINE_H as f32, META);
                        self.text(x, y, &l, fitted, palette::FG_MUTED);
                    }
                }
                Block::Rule => self.fill(r, palette::BORDER),
                Block::Row(spec) => self.modal_row(r, spec),
                Block::Info { label, value } => {
                    let y = self.baseline(top, LINE_H as f32, META);
                    let (l, fitted) = self.fit(label, META, 112);
                    self.text(x, y, &l, fitted, palette::FG_MUTED);
                    let (v, fitted) = self.fit(value, META, inner - 120);
                    self.text(x + 120, y, &v, fitted, palette::FG);
                }
                Block::Note { text, bold, muted } => {
                    let style = if *bold { META.bold() } else { META };
                    let (t, fitted) = self.fit(text, style, inner);
                    let y = self.baseline(top + 4, LINE_H as f32, style);
                    self.text(x, y, &t, fitted, if *muted { palette::FG_MUTED } else { palette::FG });
                }
                Block::Hold { label, detail, share, focused } => self.modal_hold(r, label, detail, *share, *focused),
                Block::Progress { share, line } => {
                    let bar = Rect::new(x, top, inner, 6);
                    self.fill(bar, palette::BORDER);
                    self.fill(Rect::new(x, top, (inner as f64 * share.clamp(0.0, 1.0)) as i32, 6), palette::FG);
                    let y = self.baseline(top + 6 + 8, LINE_H as f32, META);
                    let (l, fitted) = self.fit(line, META, inner);
                    self.text(x, y, &l, fitted, palette::FG_MUTED);
                }
                Block::Device { device, muted, room } => {
                    let y = self.baseline(top + 8, LINE_H as f32, META.bold());
                    let mut cx = self.text(x, y, "<", META.bold(), palette::FG) + 12;
                    cx = self.text(cx, y, device, META.bold(), if *muted { palette::FG_MUTED } else { palette::FG }) + 12;
                    let end = self.text(cx, y, ">", META.bold(), palette::FG);
                    let room_w = inner - (end - x) - 16;
                    let (rm, fitted) = self.fit(room, SMALL, room_w);
                    let rw = self.width(&rm, fitted);
                    let ys = self.baseline(top + 8, LINE_H as f32, SMALL);
                    self.text(x + inner - rw, ys, &rm, fitted, palette::FG_MUTED);
                }
                Block::Text { lines } => {
                    for (i, line) in lines.iter().enumerate() {
                        let y = self.baseline(top + i as i32 * LINE_H, LINE_H as f32, META);
                        self.text(x, y, line, META, palette::FG);
                    }
                }
                Block::Step { mark, label, detail } => self.modal_step(r, x, inner, *mark, label, detail.as_deref()),
                Block::Gap(_) => {}
                Block::Footer(hints) => {
                    self.fill(Rect::new(left, top, width, 1), palette::BORDER);
                    let y = self.baseline(top + 1 + 12, LINE_H as f32, META);
                    let pairs: Vec<(&str, &str)> = hints.iter().map(|(g, l)| (g.as_str(), l.as_str())).collect();
                    let spans = self.hints(x, y, &pairs);
                    self.ops.hint_rects = spans.into_iter().map(|(a, b)| Rect::new(a - 8, top + 1, b - a + 16, FOOTER_H)).collect();
                }
            }
            rects.push(r);
            top += b.height();
        }
        self.dirty = true;
        rects
    }

    /// `text` broken between words into lines no wider than `width`.
    pub(super) fn wrap(&mut self, text: &str, style: Style, width: i32) -> Vec<String> {
        let mut lines: Vec<String> = Vec::new();
        for word in text.split(' ') {
            match lines.last_mut() {
                Some(line) if self.width(&format!("{line} {word}"), style) <= width => {
                    line.push(' ');
                    line.push_str(word);
                }
                _ => lines.push(word.to_string()),
            }
        }
        lines
    }

    fn modal_step(&mut self, r: Rect, x: i32, inner: i32, mark: Mark, label: &str, detail: Option<&str>) {
        let ink = if mark == Mark::Waiting { palette::FG_MUTED } else { palette::FG };
        let style = if mark == Mark::Done { META.bold() } else { META };
        let y = self.baseline(r.y, STEP_H as f32, style);
        match mark {
            Mark::Waiting => {}
            Mark::Running(n) => {
                self.text(x, y, SPINNER[n as usize % SPINNER.len()], META.bold(), ink);
            }
            Mark::Done => self.dot(x + 2, r.y + (STEP_H - DOT) / 2, ink),
            Mark::Failed => {
                self.text(x, y, "×", META.bold(), ink);
            }
        }
        let (l, fitted) = self.fit(label, style, inner - MARK_W);
        self.text(x + MARK_W, y, &l, fitted, ink);
        if let Some(detail) = detail {
            let (d, fitted) = self.fit(detail, SMALL, inner - MARK_W);
            let y = self.baseline(r.y + STEP_H - 6, SMALL_H as f32, SMALL);
            self.text(x + MARK_W, y, &d, fitted, palette::FG_MUTED);
        }
    }

    /// A round dot, `DOT` px across.
    fn dot(&mut self, x: i32, y: i32, ink: u8) {
        let r = DOT as f32 / 2.0;
        for row in 0..DOT {
            let dy = row as f32 + 0.5 - r;
            let half = (r * r - dy * dy).sqrt().round() as i32;
            self.fill(Rect::new(x + DOT / 2 - half, y + row, 2 * half, 1), ink);
        }
    }

    fn modal_row(&mut self, r: Rect, spec: &RowSpec) {
        let ground = if spec.focused { palette::HOVER } else { palette::BG };
        self.fill(r, ground);
        if spec.rule {
            self.fill(Rect::new(r.x, r.y, r.w, 1), palette::BORDER);
        }
        let mut x = r.x + PAD;
        let right_edge = r.right() - PAD;
        let has_detail = spec.detail.is_some();
        let label_style = if spec.strong {
            BODY.bold()
        } else if spec.small_label {
            META
        } else {
            BODY
        };
        let label_top = if has_detail { r.y + 8 } else { r.y };
        let label_h = if has_detail { 25.0 } else { r.h as f32 };
        let y = self.baseline(label_top, label_h, label_style);
        if let Some(check) = spec.check {
            let size = 16;
            let b = Rect::new(x, label_top + ((label_h as i32) - size) / 2, size, size);
            self.fill(b, palette::BORDER);
            self.fill(Rect::new(b.x + 1, b.y + 1, size - 2, size - 2), ground);
            if check != Check::Off {
                let ink = if check == Check::Locked { palette::FG_MUTED } else { palette::FG };
                self.fill(Rect::new(b.x + 4, b.y + 4, 8, 8), ink);
            }
            x += size + 12;
        }
        match spec.icon {
            Some(Icon::Plus) => {
                self.text_on(x, y, "+", label_style.bold(), if spec.muted { palette::FG_MUTED } else { palette::FG }, ground);
                x += 24;
            }
            Some(Icon::Folder) => {
                let sq = Rect::new(x, r.y + (r.h - 12) / 2, 12, 12);
                self.fill(sq, palette::FG_MUTED);
                self.fill(Rect::new(sq.x + 1, sq.y + 1, 10, 10), ground);
                x += 24;
            }
            None => {}
        }
        let right = spec.right.as_ref().map(|t| {
            let w = self.width(t, if spec.small_label { SMALL } else { META }).min((right_edge - x) / 2);
            (t.clone(), w)
        });
        let label_room = right_edge - x - right.as_ref().map_or(0, |(_, w)| w + 16);
        let label = self.truncate(&spec.label, label_style, label_room);
        self.text_on(x, y, &label, label_style, if spec.muted { palette::FG_MUTED } else { palette::FG }, ground);
        if let Some((t, w)) = right {
            let style: Style = if spec.small_label { SMALL } else { META };
            let (t, fitted) = self.fit(&t, style, w);
            let w = self.width(&t, fitted);
            let ry = self.baseline(label_top, label_h, style);
            self.text_on(right_edge - w, ry, &t, fitted, palette::FG_MUTED, ground);
        }
        if let Some(detail) = &spec.detail {
            let (d, fitted) = self.fit(detail, SMALL, right_edge - x);
            let dy = self.baseline(r.y + 8 + 25, SMALL_H as f32, SMALL);
            self.text_on(x, dy, &d, fitted, palette::FG_MUTED, ground);
        }
    }

    /// The mockup's `HoldBar`: a 1 px border on every side, inset by the
    /// panel's padding, tinted while focused, and filling with the hover
    /// colour from the left while × is held.
    fn modal_hold(&mut self, r: Rect, label: &str, detail: &str, share: f32, focused: bool) {
        let bar = Rect::new(r.x + PAD, r.y, r.w - 2 * PAD, r.h);
        self.fill(bar, palette::BORDER);
        let inside = Rect::new(bar.x + 1, bar.y + 1, bar.w - 2, bar.h - 2);
        let base = if focused { palette::TINT } else { palette::BG };
        self.fill(inside, base);
        let filled = (inside.w as f32 * share.clamp(0.0, 1.0)) as i32;
        self.fill(Rect::new(inside.x, inside.y, filled, inside.h), palette::HOVER);
        let ground = |at: i32| if at < inside.x + filled { palette::HOVER } else { base };
        // Glyph by glyph, so each takes the shades of what's under it as
        // the fill passes through the text.
        let y = self.baseline(bar.y, bar.h as f32, BODY.bold());
        let mut x = bar.x + 20;
        for c in label.chars() {
            let g = c.to_string();
            let w = self.width(&g, BODY.bold());
            self.text_on(x, y, &g, BODY.bold(), palette::FG, ground(x + w / 2));
            x += w;
        }
        let dw = self.width(detail, META);
        let mut x = bar.right() - 20 - dw;
        let yd = self.baseline(bar.y, bar.h as f32, META);
        for c in detail.chars() {
            let g = c.to_string();
            let w = self.width(&g, META);
            self.text_on(x, yd, &g, META, palette::FG_MUTED, ground(x + w / 2));
            x += w;
        }
    }

    /// A button glyph from a hint line: the font has ×, < and >; the app
    /// draws ○, △, □ and the arrows.
    pub(super) fn glyph(&mut self, x: i32, y: i32, g: &str) -> i32 {
        match g {
            "○" => {
                self.ring(x + 5, y - 6, 5);
                x + 11
            }
            "△" => {
                self.triangle(x, y, 11);
                x + 12
            }
            "□" => {
                for r in [Rect::new(x, y - 10, 10, 1), Rect::new(x, y - 1, 10, 1), Rect::new(x, y - 10, 1, 10), Rect::new(x + 9, y - 10, 1, 10)] {
                    self.fill(r, palette::FG);
                }
                x + 11
            }
            "↑" | "↓" => {
                let up = g == "↑";
                self.fill(Rect::new(x + 4, y - 10, 2, 11), palette::FG);
                for k in 0..4 {
                    let row = if up { y - 10 + k } else { y - k };
                    self.fill(Rect::new(x + 4 - k, row, 2 + 2 * k, 1), palette::FG);
                }
                x + 11
            }
            _ => self.text(x, y, g, META.bold(), palette::FG),
        }
    }

    /// A line of button hints such as "× Open  ○ Up", from `x` on `y`.
    /// Returns where each hint starts and ends.
    pub(super) fn hints(&mut self, x: i32, y: i32, hints: &[(&str, &str)]) -> Vec<(i32, i32)> {
        let mut x = x;
        let mut spans = Vec::with_capacity(hints.len());
        for &(glyphs, label) in hints {
            let start = x;
            if glyphs.is_empty() {
                x = self.text(x, y, label, META, palette::FG_MUTED);
                spans.push((start, x));
                x += 16;
                continue;
            }
            for (k, g) in glyphs.split(' ').enumerate() {
                if k > 0 {
                    x += 4;
                }
                x = self.glyph(x, y, g);
            }
            x = self.text(x + 6, y, label, META, palette::FG_MUTED);
            spans.push((start, x));
            x += 16;
        }
        spans
    }
}

/// "1.2 GB of 3.4 GB", for a progress line.
pub(super) fn of(done: u64, total: u64) -> String {
    format!("{} of {}", format::size(done), format::size(total))
}

pub(super) fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use vitdirstat_core::Tree;

    fn hold(focused: bool, share: f32) -> (App, Rect) {
        let mut app = App::new(&Tree::new("ux0:", 0), Box::new(crate::font::NoFont));
        let rects = app.modal(&[
            Block::Heading { title: "Uninstall".into(), line: None },
            Block::Hold { label: "Hold × to uninstall".into(), detail: "1 GB".into(), share, focused },
            Block::Footer(vec![("○".into(), "Cancel".into())]),
        ]);
        (app, rects[1])
    }

    fn at(app: &App, x: i32, y: i32) -> u8 {
        app.pixels[y as usize * SCREEN_W + x as usize]
    }

    #[test]
    fn the_hold_bar_has_a_border_on_every_side_inside_the_padding() {
        // Device round of the archive modals: the bar had rules above and
        // below only.
        let (app, r) = hold(true, 0.0);
        let (left, right, mid) = (r.x + PAD, r.right() - PAD - 1, r.y + r.h / 2);
        assert_eq!(at(&app, left, mid), palette::BORDER, "left side");
        assert_eq!(at(&app, right, mid), palette::BORDER, "right side");
        assert_eq!(at(&app, r.x + r.w / 2, r.y), palette::BORDER, "top");
        assert_eq!(at(&app, r.x + r.w / 2, r.bottom() - 1), palette::BORDER, "bottom");
        assert_eq!(at(&app, left - 4, mid), palette::BG, "the padding stays the panel's");
    }

    #[test]
    fn a_focused_hold_bar_is_tinted_and_fills_with_hover() {
        let (app, r) = hold(true, 0.0);
        let mid = r.y + r.h / 2;
        assert_eq!(at(&app, r.right() - PAD - 4, mid), palette::TINT, "focused tint");
        let (app, r) = hold(false, 0.0);
        assert_eq!(at(&app, r.right() - PAD - 4, mid), palette::BG, "no tint without focus");
        let (app, r) = hold(true, 0.5);
        assert_eq!(at(&app, r.x + PAD + 4, mid), palette::HOVER, "filled part");
        assert_eq!(at(&app, r.right() - PAD - 4, mid), palette::TINT, "the rest");
    }
}
