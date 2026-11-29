//! Drawing for the file operation screens, laid out as the mockup's
//! `Destination`, `NameDialog`, `ConfirmDelete`, `Progress`, `Conflict`,
//! `Summary`, `ExpertConfirm` and `Settings` components. Full screens get
//! a 64 px title bar and a hint line at the bottom; dialogs are centred
//! panels with a 1 px border.

use vitdirstat_core::fileop::{Op, Section};
use vitdirstat_core::text::{self, BODY, HEADING, META, SMALL, Span, Style};
use vitdirstat_core::{Rect, Tree, format, palette};

use super::ops::{Hit, NameMode, Screen};
use super::{App, SCREEN_H, SCREEN_W};
use crate::font;

const TITLE: Style = Style::new(28);
const DISPLAY: Style = Style::new(40);
const W: i32 = SCREEN_W as i32;
const H: i32 = SCREEN_H as i32;
const PAD: i32 = 24;
const TITLE_H: i32 = 64;
/// The hint line at the bottom of a full screen, with its border.
const HINTS_H: i32 = 46;

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

impl App {
    /// Draws the open file operation screen over everything else.
    pub(super) fn draw_ops(&mut self, tree: &Tree) {
        if self.ops.screens.is_empty() {
            return;
        }
        self.ops.hits.clear();
        let n = self.ops.screens.len();
        // The name dialog for a new destination folder sits over the picker.
        if n >= 2 && matches!(self.ops.screens[n - 1], Screen::Name { .. }) && matches!(self.ops.screens[n - 2], Screen::Dest(_)) {
            self.draw_dest();
            self.ops.hits.clear();
        }
        match self.ops.screens.last() {
            Some(Screen::Dest(_)) => self.draw_dest(),
            Some(Screen::Name { .. }) => self.draw_name(),
            Some(Screen::Confirm { .. }) => self.draw_confirm(),
            Some(Screen::Progress) => self.draw_progress(),
            Some(Screen::Summary { .. }) => self.draw_summary(),
            Some(Screen::Recovery { .. }) => self.draw_summary(),
            Some(Screen::Expert { .. }) => self.draw_expert(),
            Some(Screen::Settings { .. }) => self.draw_settings(),
            None => {}
        }
        let _ = tree;
        self.dirty = true;
    }

    // Shared pieces

    /// Clears the screen for a full panel and draws its title bar.
    fn full_title(&mut self, title: &str, caption: &str) {
        let full = Rect::new(0, 0, W, H);
        self.panel = Some(full);
        self.fill(full, palette::BG);
        let cap_w = self.width(caption, META).min(W / 2);
        let caption = self.truncate(caption, META, cap_w);
        let y = TITLE_H - 14;
        self.text(W - PAD - cap_w, y, &caption, META, palette::FG_MUTED);
        let title = self.truncate(title, TITLE.bold(), W - 2 * PAD - cap_w - 24);
        self.text(PAD, y, &title, TITLE.bold(), palette::FG);
        self.fill(Rect::new(0, TITLE_H - 1, W, 1), palette::BORDER);
    }

    /// A centred dialog `w` wide and `h` tall with a 1 px border.
    fn dialog(&mut self, w: i32, h: i32) -> Rect {
        let r = Rect::new((W - w) / 2, (H - h) / 2, w, h);
        self.panel = Some(r);
        self.fill(r, palette::BORDER);
        self.fill(Rect::new(r.x + 1, r.y + 1, w - 2, h - 2), palette::BG);
        r
    }

    /// A button glyph from the hint line: the font has ×, the app draws
    /// ○, △, □ and the arrows.
    fn glyph(&mut self, x: i32, y: i32, g: &str) -> i32 {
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
                // A stem and a head, 11 px tall.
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
    fn hints(&mut self, x: i32, y: i32, hints: &[(&str, &str)]) {
        let mut x = x;
        for &(glyphs, label) in hints {
            for (k, g) in glyphs.split(' ').enumerate() {
                if k > 0 {
                    x += 4;
                }
                x = self.glyph(x, y, g);
            }
            x = self.text(x + 6, y, label, META, palette::FG_MUTED) + 16;
        }
    }

    /// The hint line at the foot of a full screen.
    fn foot(&mut self, hints: &[(&str, &str)]) {
        let top = H - HINTS_H;
        self.fill(Rect::new(0, top, W, 1), palette::BORDER);
        let y = self.baseline(top + 12, 22.5, META);
        self.hints(PAD, y, hints);
    }

    /// Wrapped text: an optional bold lead in the foreground colour, then
    /// the rest in `colour`. Returns the y below the last line.
    #[allow(clippy::too_many_arguments)]
    fn para(&mut self, x: i32, top: i32, w: i32, lead: Option<&str>, rest: &str, style: Style, colour: u8, line_h: i32, ground: u8, max_lines: usize) -> i32 {
        let mut spans = Vec::new();
        if let Some(lead) = lead {
            spans.push(Span { text: lead.to_string(), style: style.bold() });
        }
        spans.push(Span { text: rest.to_string(), style });
        let lines = text::wrap(self.font.as_mut(), &spans, w);
        let mut y = top;
        for line in lines.iter().take(max_lines) {
            let base = self.baseline(y, line_h as f32, style);
            let coloured: Vec<(Span, u8)> = line
                .iter()
                .map(|s| (s.clone(), if s.style.bold && lead.is_some() { palette::FG } else { colour }))
                .collect();
            font::draw_spans(&mut self.pixels, SCREEN_W, self.font.as_mut(), font::Pen { x, y: base, colour, ground }, &coloured);
            y += line_h;
        }
        y
    }

    /// A 2 px framed button, white-framed when focused.
    fn button(&mut self, r: Rect, label: &str, detail: &str, focused: bool, muted: bool) {
        self.fill(r, if focused { palette::FG } else { palette::BORDER });
        self.fill(Rect::new(r.x + 2, r.y + 2, r.w - 4, r.h - 4), palette::BG);
        let y = self.baseline(r.y, r.h as f32, BODY.bold());
        let detail_w = self.width(detail, META).min(r.w / 2);
        let detail = self.truncate(detail, META, detail_w);
        let y_ = self.baseline(r.y, r.h as f32, META);
        self.text(r.right() - 20 - detail_w, y_, &detail, META, palette::FG_MUTED);
        let label = self.truncate(label, BODY.bold(), r.w - 60 - detail_w);
        self.text(r.x + 20, y, &label, BODY.bold(), if muted { palette::FG_MUTED } else { palette::FG });
    }

    /// The hold-to-confirm bar: it fills from the left while × is held.
    fn hold_bar(&mut self, r: Rect, label: &str, detail: &str, focused: bool) {
        self.fill(r, if focused { palette::FG } else { palette::BORDER });
        self.fill(Rect::new(r.x + 2, r.y + 2, r.w - 4, r.h - 4), palette::BG);
        let share = if focused { self.hold_share() } else { 0.0 };
        let filled = ((r.w - 4) as f32 * share) as i32;
        self.fill(Rect::new(r.x + 2, r.y + 2, filled, r.h - 4), palette::HOVER);
        // Text over the fill takes the hover ramp; past it, the plain one.
        let ground = |x: i32| if x < r.x + 2 + filled { palette::HOVER } else { palette::BG };
        let y = self.baseline(r.y, r.h as f32, BODY.bold());
        self.text_on(r.x + 20, y, label, BODY.bold(), palette::FG, ground(r.x + 20));
        let dw = self.width(detail, META);
        let dx = r.right() - 20 - dw;
        let y_ = self.baseline(r.y, r.h as f32, META);
        self.text_on(dx, y_, detail, META, palette::FG_MUTED, ground(dx));
        self.ops.hits.push((r, Hit::Hold));
    }

    // The screens

    fn draw_dest(&mut self) {
        let Some(Screen::Dest(d)) = self.ops.screens.iter().rev().find(|s| matches!(s, Screen::Dest(_))) else { return };
        let verb = match d.op {
            Op::Copy => "Copy",
            Op::Move => "Move",
            _ => "Extract",
        };
        let what = match d.sources.as_slice() {
            [(one, _)] => vitdirstat_core::fileop::file_name(one).to_string(),
            many => plural(many.len(), "item", "items"),
        };
        let need = Self::dest_need(d);
        let block = self.dest_block(d);
        let path = Self::dest_path(d);
        let devices = d.devices.clone();
        let (device, index, folders, new_folder) = (d.device, d.index, d.folders.clone(), d.new_folder.clone());
        let sources: Vec<String> = d.sources.iter().map(|(s, _)| s.clone()).collect();
        let op = d.op;
        let caption = if need > 0 { format!("Needs {}", format::size(need)) } else { "Needs no extra space".into() };
        self.full_title(&format!("{verb} {what} to"), &caption);

        // Device tabs.
        let mut x = PAD;
        for (i, s) in devices.iter().enumerate() {
            let on = i == device;
            let locked = s.device == "ur0";
            let name_style = if on { META.bold() } else { META };
            let y = self.baseline(TITLE_H, 43.0, META);
            let start = x;
            x = self.text(x, y, &s.device, name_style, if on && !locked { palette::FG } else { palette::FG_MUTED });
            let detail = if locked { "read-only".to_string() } else { format!("{} free", format::size(s.free)) };
            x = self.text(x + 8, y, &detail, SMALL, palette::FG_MUTED);
            if on {
                self.fill(Rect::new(start, TITLE_H + 41, x - start, 2), palette::FG);
            }
            self.ops.hits.push((Rect::new(start - 8, TITLE_H, x - start + 16, 43), Hit::Device(i)));
            x += 24;
        }
        self.fill(Rect::new(0, TITLE_H + 43, W, 1), palette::BORDER);

        // The folder the picker shows.
        let y = self.baseline(TITLE_H + 44 + 8, 22.5, META);
        let shown = self.truncate(&path, META, W - 2 * PAD - 60);
        let end = self.text(PAD, y, &shown, META, palette::FG);
        if new_folder.is_some() {
            self.text(end + 8, y, "New", SMALL, palette::FG_MUTED);
        }
        let list_top = TITLE_H + 44 + 40;
        self.fill(Rect::new(0, list_top - 1, W, 1), palette::BORDER);

        // The bottom block, laid out from the foot up.
        let hints_y = H - 14;
        let mut bottom = H - 12 - 22 - 8;
        let block_y = block.as_ref().map(|_| {
            bottom -= 22;
            bottom + 16
        });
        let button = Rect::new(PAD, bottom - 56, W - 2 * PAD, 56);
        bottom = button.y - 8;
        let space = &devices[device];
        let bar_top = if space.device == "ur0" { bottom } else { bottom - 18 - 4 - 6 };
        let list_bottom = bar_top - 12;
        self.fill(Rect::new(0, list_bottom, W, 1), palette::BORDER);

        // Rows: New folder here, then the folders.
        const ROW: i32 = 44;
        let visible = ((list_bottom - list_top) / ROW).max(1) as usize;
        let rows = folders.len() + 1;
        let first = if index >= visible && index <= rows - 1 { index + 1 - visible } else { 0 };
        for r in first..rows.min(first + visible) {
            let top = list_top + (r - first) as i32 * ROW;
            let ground = if r == index { palette::HOVER } else { palette::BG };
            let rect = Rect::new(0, top, W, ROW);
            self.fill(rect, ground);
            if r > first {
                self.fill(Rect::new(0, top, W, 1), palette::BORDER);
            }
            if r == 0 {
                let y = self.baseline(top, ROW as f32, BODY);
                let ink = if space.device == "ur0" { palette::FG_MUTED } else { palette::FG };
                self.text_on(PAD, y, "+", BODY.bold(), ink, ground);
                self.text_on(PAD + 24, y, "New folder here", BODY, ink, ground);
            } else {
                let name = &folders[r - 1];
                let full = vitdirstat_core::fileop::join(&path, name);
                let is_source = sources.iter().any(|s| vitdirstat_core::fileop::same_name(s, &full));
                let sq = Rect::new(PAD, top + (ROW - 12) / 2, 12, 12);
                self.fill(sq, palette::FG_MUTED);
                self.fill(Rect::new(sq.x + 1, sq.y + 1, 10, 10), ground);
                let y = self.baseline(top, ROW as f32, META);
                let label = self.truncate(&format!("{name}/"), META, W - 2 * PAD - 200);
                let end = self.text_on(PAD + 24, y, &label, META, if is_source { palette::FG_MUTED } else { palette::FG }, ground);
                if is_source {
                    let mark = if op == Op::Move { "Being moved" } else { "Being copied" };
                    self.text_on(end + 12, y, mark, SMALL, palette::FG_MUTED, ground);
                }
            }
            self.ops.hits.push((rect, Hit::Row(r)));
        }
        if folders.is_empty() {
            let top = list_top + ROW;
            let y = self.baseline(top + 10, 22.5, META);
            let text = if new_folder.is_some() {
                format!("Empty. VitDirStat makes this folder when the {} starts.", verb.to_lowercase())
            } else {
                "No folders here.".to_string()
            };
            self.fill(Rect::new(0, top, W, 1), palette::BORDER);
            self.text(PAD, y, &text, META, palette::FG_MUTED);
        }

        // Space on the device, with what the job adds.
        if space.device != "ur0" && space.total > 0 {
            let bar = Rect::new(PAD, bar_top, W - 2 * PAD, 6);
            self.fill(bar, palette::BORDER);
            let used = space.total.saturating_sub(space.free);
            let used_w = (bar.w as f64 * used as f64 / space.total as f64) as i32;
            let need_w = ((bar.w as f64 * need as f64 / space.total as f64) as i32).min(bar.w - used_w);
            self.fill(Rect::new(bar.x, bar.y, used_w, 6), palette::FG_MUTED);
            self.fill(Rect::new(bar.x + used_w, bar.y, need_w, 6), palette::FG);
            let y = self.baseline(bar_top + 10, 18.0, SMALL);
            let left = format!("{}: {} used, {} free", space.device, format::size(used), format::size(space.free));
            self.text(PAD, y, &left, SMALL, palette::FG_MUTED);
            let right = format!("After: {} free", format::size(space.free.saturating_sub(need)));
            let rw = self.width(&right, SMALL);
            self.text(W - PAD - rw, y, &right, SMALL, palette::FG_MUTED);
        }
        let action = folders.len() + 1;
        self.button(button, &format!("{verb} here"), &path, index == action, block.is_some());
        self.ops.hits.push((button, Hit::Row(action)));
        if let (Some(why), Some(y)) = (&block, block_y) {
            let bottom = self.para(PAD, y - 16, W - 2 * PAD, Some("Can't use this folder."), &format!(" {why}"), META, palette::FG, 22, palette::BG, 1);
            let _ = bottom;
        }
        self.hints(PAD, hints_y, &[("×", "Open"), ("○", "Up"), ("< >", "Device"), ("△", &format!("{verb} here"))]);
    }

    fn draw_name(&mut self) {
        let Some(Screen::Name { mode, value, index, keyboard, caution, .. }) = self.ops.screens.last() else { return };
        let (mode, value, index, keyboard, caution) = (mode.clone(), value.clone(), *index, *keyboard, caution.clone());
        let problem = self.name_problem();
        let (title, where_) = Self::name_title(&mode);
        let untouched = matches!(mode, NameMode::Rename(_)) && problem.as_deref() == Some("Type a new name first.");
        let h = 66 + 16 + 48 + 12 + 22 + 12 + if caution.is_some() { 40 } else { 0 } + 48 + 16 + 46;
        let p = self.dialog(560, h);
        let x = p.x + 1 + PAD;
        let inner = p.w - 2 - 2 * PAD;
        let t = self.truncate(&title, HEADING.bold(), inner);
        let y_ = self.baseline(p.y + 14, 27.5, HEADING.bold());
        self.text(x, y_, &t, HEADING.bold(), palette::FG);
        let w = self.truncate(&where_, SMALL, inner);
        let y_ = self.baseline(p.y + 14 + 28 + 2, 18.0, SMALL);
        self.text(x, y_, &w, SMALL, palette::FG_MUTED);
        let mut top = p.y + 66;
        self.fill(Rect::new(p.x + 1, top - 1, p.w - 2, 1), palette::BORDER);
        top += 16;

        let field = Rect::new(x, top, inner, 48);
        let focused = index == 0;
        let frame = if focused { 2 } else { 1 };
        self.fill(field, if focused { palette::FG } else { palette::BORDER });
        self.fill(Rect::new(field.x + frame, field.y + frame, field.w - 2 * frame, field.h - 2 * frame), palette::BG);
        let edit_w = 60;
        let shown = self.truncate(&value, BODY, inner - 24 - edit_w);
        let y_ = self.baseline(top, 48.0, BODY);
        self.text(x + 12, y_, &shown, BODY, palette::FG);
        let ey = self.baseline(top, 48.0, META);
        let gx = self.glyph(field.right() - 12 - edit_w + 10, ey, "×");
        self.text(gx + 6, ey, "Edit", META, palette::FG_MUTED);
        self.ops.hits.push((field, Hit::Row(0)));
        top += 48 + 12;

        if keyboard {
            let y_ = self.baseline(top, 22.0, META);
            self.text(x, y_, "Type the name on the system keyboard.", META, palette::FG_MUTED);
        } else if let Some(problem) = problem.filter(|_| !untouched) {
            self.para(x, top, inner, Some("Can't use this name."), &format!(" {problem}"), META, palette::FG, 22, palette::BG, 1);
        } else {
            let y_ = self.baseline(top, 22.0, META);
            self.text(x, y_, "× opens the system keyboard.", META, palette::FG_MUTED);
        }
        top += 22 + 12;
        if let Some(c) = &caution {
            self.para(x, top, inner, Some("Expert mode."), &format!(" {c}"), SMALL, palette::FG, 18, palette::BG, 2);
            top += 40;
        }
        let action = Rect::new(x, top, inner, 48);
        let label = if matches!(mode, NameMode::Rename(_)) { "Rename" } else { "Make folder" };
        self.button(action, label, "", index == 1, self.name_problem().is_some());
        self.ops.hits.push((action, Hit::Row(1)));
        let foot = p.bottom() - 46;
        self.fill(Rect::new(p.x + 1, foot, p.w - 2, 1), palette::BORDER);
        let y = self.baseline(foot + 12, 22.5, META);
        self.hints(x, y, &[("↑ ↓", "Choose"), ("×", "OK"), ("○", "Cancel")]);
    }

    fn draw_confirm(&mut self) {
        let Some(Screen::Confirm { rows, total }) = self.ops.screens.last() else { return };
        let rows: Vec<_> = rows.iter().map(|r| (r.name.clone(), r.path.clone(), r.bytes, r.warning.clone())).collect();
        let total = *total;
        let warnings = rows.iter().filter(|r| r.3.is_some()).count();
        let caption = format!(
            "{}There is no undo. The Vita has no trash.",
            if warnings > 0 { format!("{}. ", plural(warnings, "warning", "warnings")) } else { String::new() }
        );
        self.full_title(&format!("Delete {}", plural(rows.len(), "item", "items")), &caption);
        let bar = Rect::new(PAD, H - 12 - 22 - 8 - 56, W - 2 * PAD, 56);
        let list_bottom = bar.y - 12;
        let mut top = TITLE_H;
        for (name, path, bytes, warning) in &rows {
            let h = if warning.is_some() { 84 } else { 66 };
            if top + h > list_bottom {
                let more = format!("And more, {} in all.", format::size(total));
                let y_ = self.baseline(top + 8, 22.5, META);
                self.text(PAD, y_, &more, META, palette::FG_MUTED);
                break;
            }
            let size = format::size(*bytes);
            let sw = self.width(&size, META);
            let y_ = self.baseline(top + 12, 24.75, META);
            self.text(W - PAD - sw, y_, &size, META, palette::FG);
            let n = self.truncate(name, BODY, W - 3 * PAD - sw);
            let y_ = self.baseline(top + 12, 24.75, BODY);
            self.text(PAD, y_, &n, BODY, palette::FG);
            let p = self.truncate(path, SMALL, W - 3 * PAD - sw);
            let y_ = self.baseline(top + 12 + 25, 18.0, SMALL);
            self.text(PAD, y_, &p, SMALL, palette::FG_MUTED);
            if let Some((lead, text)) = warning {
                self.para(PAD, top + 12 + 25 + 18, W - 3 * PAD - sw, Some(lead), &format!(" {text}"), SMALL, palette::FG, 18, palette::BG, 1);
            }
            top += h;
            self.fill(Rect::new(0, top - 1, W, 1), palette::BORDER);
        }
        self.fill(Rect::new(0, list_bottom, W, 1), palette::BORDER);
        let detail = format!("{}, {:.1} s", format::size(total), self.ops.settings.hold_ms as f32 / 1000.0);
        self.hold_bar(bar, "Hold × to delete", &detail, true);
        self.hints(PAD, H - 14, &[("○", "Cancel")]);
        self.ops.hits.push((Rect::new(PAD, H - 34, 120, 34), Hit::Back));
    }

    fn draw_progress(&mut self) {
        let Some(job) = self.ops.job.clone() else {
            self.full_title("Working", "");
            return;
        };
        let caption = match (&job.dest, job.op) {
            (Some(d), Op::Install) => d.clone(),
            (Some(d), _) => format!("to {d}"),
            _ => String::new(),
        };
        self.full_title(&job.title, &caption);
        let share = job.progress.share(job.op);
        let pct = format!("{}%", (share * 100.0).floor() as u32);
        let mut top = TITLE_H + 32;
        let y_ = self.baseline(top, 40.0, DISPLAY.bold());
        self.text(PAD, y_, &pct, DISPLAY.bold(), palette::FG);
        top += 40 + 12;
        let bar = Rect::new(PAD, top, W - 2 * PAD, 8);
        self.fill(bar, palette::BORDER);
        self.fill(Rect::new(bar.x, bar.y, (bar.w as f64 * share) as i32, 8), palette::FG);
        top += 8 + 24;

        let p = &job.progress;
        let elapsed = job.started.elapsed().as_secs_f64();
        let left = if share > 0.04 && share < 1.0 { duration(elapsed * (1.0 - share) / share) } else { "Working it out".into() };
        let mut stats = vec![("Item", format!("{} of {}", (p.item + 1).min(job.items), plural(job.items, "item", "items")))];
        if job.op == Op::Delete {
            stats.push(("Files", format!("{} of {}", p.done_files, p.total_files)));
        } else {
            stats.push(("Data", format!("{} of {}", format::size(p.done_bytes), format::size(p.total_bytes))));
            let speed = if elapsed > 0.5 { format!("{}/s", format::size((p.done_bytes as f64 / elapsed) as u64)) } else { String::new() };
            stats.push(("Speed", speed));
        }
        stats.push(("Time left", left));
        let col = (W - 2 * PAD) / 4;
        for (i, (label, value)) in stats.iter().enumerate() {
            let x = PAD + i as i32 * col;
            let y_ = self.baseline(top, 18.0, SMALL);
            self.text(x, y_, label, SMALL, palette::FG_MUTED);
            let v = self.truncate(value, META, col - 16);
            let y_ = self.baseline(top + 20, 22.5, META);
            self.text(x, y_, &v, META, palette::FG);
        }
        top += 20 + 23 + 24;
        self.fill(Rect::new(PAD, top, W - 2 * PAD, 1), palette::BORDER);
        top += 12;
        let now_label = if job.op == Op::Install { "Step" } else { "Now" };
        let y_ = self.baseline(top, 18.0, SMALL);
        self.text(PAD, y_, now_label, SMALL, palette::FG_MUTED);
        let current = if p.current.is_empty() { "Finishing".to_string() } else { p.current.clone() };
        let current = self.truncate(&current, META, W - 2 * PAD);
        let y_ = self.baseline(top + 20, 22.5, META);
        self.text(PAD, y_, &current, META, palette::FG);
        let noun = match job.op {
            Op::Copy => "copy",
            Op::Move => "move",
            Op::Delete => "delete",
            Op::Extract => "extract",
            Op::Install => "install",
        };
        let keep_on = format!(
            "Keep the Vita on. If it switches off, VitDirStat finds the unfinished {noun} in its journal at the next launch and offers to finish it."
        );
        self.para(PAD, H - HINTS_H - 16 - 36, W - 2 * PAD, None, &keep_on, SMALL, palette::FG_MUTED, 18, palette::BG, 2);
        if job.stopping {
            let top = H - HINTS_H;
            self.fill(Rect::new(0, top, W, 1), palette::BORDER);
            let y_ = self.baseline(top + 12, 22.5, META);
            self.text(PAD, y_, "Stopping after the file in hand.", META, palette::FG_MUTED);
        } else {
            self.foot(&[("○", "Cancel")]);
            self.ops.hits.push((Rect::new(0, H - HINTS_H, 200, HINTS_H), Hit::Back));
        }
        if job.conflict.is_some() {
            self.draw_conflict();
        }
    }

    fn draw_conflict(&mut self) {
        let Some(c) = self.ops.job.as_ref().and_then(|j| j.conflict.clone()) else { return };
        let op = self.ops.job.as_ref().map_or(Op::Copy, |j| j.op);
        let index = self.ops.conflict_index;
        let for_all = self.ops.conflict_for_all;
        let both = c.both.clone();
        let options: [(&str, String); 3] = [
            (
                "Replace",
                c.replace_block.clone().unwrap_or_else(|| {
                    if c.there.is_dir {
                        "Deletes the folder that is there, and everything in it, first.".into()
                    } else {
                        "Deletes the file that is there, then writes this one.".into()
                    }
                }),
            ),
            ("Keep both", format!("Saves this one as {both}.")),
            ("Skip", "Leaves the one that is there and moves on.".into()),
        ];
        let side_rows = if c.there.is_dir || c.this.is_dir { 2 } else { 1 };
        let h = 70 + (12 + 22 + side_rows * 20 + 12) + 3 * 58 + 48 + 46;
        let p = self.dialog(640, h);
        let x = p.x + 1 + PAD;
        let inner = p.w - 2 - 2 * PAD;
        let title = self.truncate(&format!("{} is already there", c.name), HEADING.bold(), inner);
        let y_ = self.baseline(p.y + 16, 27.5, HEADING.bold());
        self.text(x, y_, &title, HEADING.bold(), palette::FG);
        let dest = self.truncate(&format!("In {}", c.dest), SMALL, inner);
        let y_ = self.baseline(p.y + 16 + 30, 18.0, SMALL);
        self.text(x, y_, &dest, SMALL, palette::FG_MUTED);
        let mut top = p.y + 70;
        self.fill(Rect::new(p.x + 1, top - 1, p.w - 2, 1), palette::BORDER);
        let half = (p.w - 2) / 2;
        self.fill(Rect::new(p.x + 1 + half, top, 1, 12 + 22 + side_rows * 20 + 12), palette::BORDER);
        for (k, (heading, side)) in [("Already there", &c.there), ("This one", &c.this)].into_iter().enumerate() {
            let sx = p.x + 1 + k as i32 * half + PAD;
            let y_ = self.baseline(top + 12, 22.5, META.bold());
            self.text(sx, y_, heading, META.bold(), palette::FG);
            let mut rows = vec![("Size", format::size(side.bytes))];
            if side_rows == 2 {
                rows.push(("Holds", if side.is_dir { plural(side.files as usize, "file", "files") } else { "One file".into() }));
            }
            for (r, (label, value)) in rows.iter().enumerate() {
                let y = self.baseline(top + 12 + 22 + r as i32 * 20, 20.0, META);
                self.text(sx, y, label, SMALL, palette::FG_MUTED);
                self.text(sx + 80, y, value, META, palette::FG);
            }
        }
        top += 12 + 22 + side_rows * 20 + 12;
        self.fill(Rect::new(p.x + 1, top - 1, p.w - 2, 1), palette::BORDER);
        for (i, (label, detail)) in options.iter().enumerate() {
            let off = i == 0 && c.replace_block.is_some();
            let r = Rect::new(p.x + 1, top, p.w - 2, 58);
            let ground = if i == index { palette::HOVER } else { palette::BG };
            self.fill(r, ground);
            let y_ = self.baseline(top + 6, 24.75, BODY);
            self.text_on(x, y_, label, BODY, if off { palette::FG_MUTED } else { palette::FG }, ground);
            let d = self.truncate(detail, SMALL, inner);
            let y_ = self.baseline(top + 6 + 25, 20.0, SMALL);
            self.text_on(x, y_, &d, SMALL, palette::FG_MUTED, ground);
            if !off {
                self.ops.hits.push((r, Hit::Row(i)));
            }
            top += 58;
        }
        self.fill(Rect::new(p.x + 1, top, p.w - 2, 1), palette::BORDER);
        let check = Rect::new(x, top + 15, 18, 18);
        self.fill(check, if for_all { palette::FG } else { palette::FG_MUTED });
        self.fill(Rect::new(check.x + 2, check.y + 2, 14, 14), if for_all { palette::FG } else { palette::BG });
        if for_all {
            self.fill(Rect::new(check.x + 6, check.y + 6, 6, 6), palette::BG);
        }
        let y = self.baseline(top + 1, 47.0, META);
        let end = self.text(x + 30, y, "Do this for all conflicts", META, palette::FG);
        let noun = match op {
            Op::Move => "move",
            Op::Extract => "extract",
            _ => "copy",
        };
        let more = if c.left > 0 { format!("{} more in this {noun}", c.left) } else { "No more found so far".into() };
        self.text(end + 10, y, &more, SMALL, palette::FG_MUTED);
        self.ops.hits.push((Rect::new(p.x + 1, top, p.w - 2, 48), Hit::ForAll));
        let foot = top + 48;
        self.fill(Rect::new(p.x + 1, foot, p.w - 2, 1), palette::BORDER);
        let y = self.baseline(foot + 12, 22.5, META);
        self.hints(x, y, &[("×", "Choose"), ("□", "For all"), ("○", "Skip")]);
    }

    fn draw_summary(&mut self) {
        let (title, caption, lead, sections, scroll, choices) = match self.ops.screens.last() {
            Some(Screen::Summary { summary, scroll }) => {
                (summary.title.clone(), summary.counts.clone(), summary.lead.clone(), summary.sections.clone(), *scroll, None)
            }
            Some(Screen::Recovery { recovery, index }) => (
                recovery.title.clone(),
                String::new(),
                recovery.lead.clone(),
                recovery.sections.clone(),
                0,
                Some((recovery.finish.clone(), recovery.stop.clone(), *index)),
            ),
            _ => return,
        };
        self.full_title(&title, &caption);
        let mut top = TITLE_H;
        if !lead.is_empty() {
            let bottom = self.para(PAD, top + 12, W - 2 * PAD, None, &lead, BODY, palette::FG, 25, palette::BG, 2);
            top = bottom + 12;
            self.fill(Rect::new(0, top - 1, W, 1), palette::BORDER);
        }
        let list_bottom = if choices.is_some() { H - 46 - 12 - 76 - 12 } else { H - HINTS_H };
        self.draw_sections(&sections, top, list_bottom, scroll);
        match choices {
            Some((finish, stop, index)) => {
                let w = (W - 2 * PAD - 12) / 2;
                for (i, (label, detail)) in [("Finish", finish), ("Stop", stop)].iter().enumerate() {
                    let r = Rect::new(PAD + i as i32 * (w + 12), list_bottom + 12, w, 76);
                    self.fill(r, if i == index { palette::FG } else { palette::BORDER });
                    self.fill(Rect::new(r.x + 2, r.y + 2, r.w - 4, r.h - 4), palette::BG);
                    let y_ = self.baseline(r.y + 8, 24.75, BODY.bold());
                    self.text(r.x + 16, y_, label, BODY.bold(), palette::FG);
                    self.para(r.x + 16, r.y + 8 + 25, r.w - 32, None, detail, SMALL, palette::FG_MUTED, 18, palette::BG, 2);
                    self.ops.hits.push((r, Hit::Row(i)));
                }
                self.fill(Rect::new(0, list_bottom, W, 1), palette::BORDER);
                self.hints(PAD, H - 14, &[("< >", "Choose"), ("×", "OK")]);
            }
            None => {
                self.foot(&[("×", "Close")]);
                self.ops.hits.push((Rect::new(0, H - HINTS_H, W, HINTS_H), Hit::Back));
            }
        }
    }

    /// Section headings with their rows: name, detail and size.
    fn draw_sections(&mut self, sections: &[Section], top: i32, bottom: i32, scroll: usize) {
        let mut lines: Vec<(Option<(String, usize)>, Option<(String, String, u64)>)> = Vec::new();
        for s in sections {
            lines.push((Some((s.heading.clone(), s.rows.len())), None));
            for r in &s.rows {
                lines.push((None, Some((r.name.clone(), r.detail.clone(), r.bytes))));
            }
        }
        let mut y = top;
        for line in lines.iter().skip(scroll) {
            match line {
                (Some((heading, n)), _) => {
                    if y + 40 > bottom {
                        break;
                    }
                    let base = self.baseline(y + 14, 22.5, META.bold());
                    let end = self.text(PAD, base, heading, META.bold(), palette::FG);
                    self.text(end + 6, base, &n.to_string(), META, palette::FG_MUTED);
                    y += 40;
                }
                (_, Some((name, detail, bytes))) => {
                    if y + 50 > bottom {
                        break;
                    }
                    let size = format::size(*bytes);
                    let sw = self.width(&size, META);
                    let y_ = self.baseline(y + 6, 22.5, META);
                    self.text(W - PAD - sw, y_, &size, META, palette::FG);
                    let n = self.truncate(name, META, W - 3 * PAD - sw);
                    let y_ = self.baseline(y + 6, 22.5, META);
                    self.text(PAD, y_, &n, META, palette::FG);
                    let d = self.truncate(detail, SMALL, W - 3 * PAD - sw);
                    let y_ = self.baseline(y + 6 + 22, 18.0, SMALL);
                    self.text(PAD, y_, &d, SMALL, palette::FG_MUTED);
                    y += 50;
                    self.fill(Rect::new(0, y - 1, W, 1), palette::BORDER);
                }
                _ => {}
            }
        }
    }

    fn draw_expert(&mut self) {
        let Some(Screen::Expert { index }) = self.ops.screens.last() else { return };
        let index = *index;
        self.full_title("Turn on Expert mode", "ur0 stays read-only");
        let w = 720.min(W - 2 * PAD);
        let mut top = TITLE_H + 20;
        top = self.para(
            PAD,
            top,
            w,
            None,
            "Expert mode lets you move, rename, delete and replace what VitDirStat locks, such as ux0:tai, id.dat, licence files and app folders.",
            BODY,
            palette::FG,
            25,
            palette::BG,
            4,
        ) + 12;
        top = self.para(
            PAD,
            top,
            w,
            None,
            "Those items then show a caution line instead of a lock. A wrong change can stop your plugins from loading, make games ask for a licence, or leave bubbles on the home screen that don't open. There is no undo.",
            BODY,
            palette::FG_MUTED,
            25,
            palette::BG,
            5,
        ) + 12;
        let y_ = self.baseline(top, 22.5, META);
        self.text(PAD, y_, "Turn it off again in Settings.", META, palette::FG_MUTED);
        let bar = Rect::new(PAD, H - 12 - 22 - 8 - 56, W - 2 * PAD, 56);
        let keep = Rect::new(PAD, bar.y - 8 - 48, W - 2 * PAD, 48);
        self.fill(Rect::new(0, keep.y - 12, W, 1), palette::BORDER);
        self.button(keep, "Keep it off", "", index == 0, false);
        self.ops.hits.push((keep, Hit::Row(0)));
        let seconds = format!("{:.1} s", self.ops.settings.expert_hold_ms() as f32 / 1000.0);
        self.hold_bar(bar, "Hold × to turn on", &seconds, index == 1);
        self.hints(PAD, H - 14, &[("↓", "Go to the hold bar"), ("×", "OK"), ("○", "Cancel")]);
    }

    fn draw_settings(&mut self) {
        let Some(Screen::Settings { index }) = self.ops.screens.last() else { return };
        let index = *index;
        self.full_title("Settings", &format!("Saved to {}", crate::settings::SETTINGS_PATH));
        let s = self.ops.settings.clone();
        let rows: [(&str, &str, Option<&str>, String, bool); 2] = [
            ("Display and behaviour", "Hold to confirm", None, format!("{:.1} s", s.hold_ms as f32 / 1000.0), true),
            (
                "File operations",
                "Expert mode",
                Some("Lets you change locked items. ur0 stays read-only."),
                if s.expert { "On".into() } else { "Off".into() },
                s.expert,
            ),
        ];
        let mut top = TITLE_H;
        for (i, (heading, label, hint, value, on)) in rows.iter().enumerate() {
            top += 20;
            let y_ = self.baseline(top, 22.5, META.bold());
            self.text(PAD, y_, heading, META.bold(), palette::FG);
            top += 22 + 4;
            let r = Rect::new(0, top, W, 44);
            let ground = if i == index { palette::HOVER } else { palette::BG };
            self.fill(r, ground);
            let y = self.baseline(top, 44.0, BODY);
            let end = self.text_on(PAD, y, label, BODY, palette::FG, ground);
            if let Some(hint) = hint {
                self.text_on(end + 10, y, hint, SMALL, palette::FG_MUTED, ground);
            }
            let style = if *on { META.bold() } else { META };
            let vw = self.width(value, style);
            let y_ = self.baseline(top, 44.0, META);
            self.text_on(W - PAD - vw, y_, value, style, if *on { palette::FG } else { palette::FG_MUTED }, ground);
            self.ops.hits.push((r, Hit::Row(i)));
            top += 44;
        }
        self.foot(&[("< >", "Change"), ("×", "Toggle"), ("○", "Close")]);
    }
}

/// "12 s" or "3 min 4 s".
fn duration(secs: f64) -> String {
    let s = secs.round().max(1.0) as u64;
    if s < 60 { format!("{s} s") } else { format!("{} min {} s", s / 60, s % 60) }
}
