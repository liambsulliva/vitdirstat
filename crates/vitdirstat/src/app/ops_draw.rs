//! Drawing for the file operation screens, laid out as the mockup's
//! `Destination`, `NameDialog`, `ConfirmDelete`, `Progress`, `Conflict`
//! and `Summary` components: each is one 520 px modal over the map (see
//! `modal.rs`). The Expert mode confirm stays a full screen, as the
//! mockup's `ExpertConfirm`.

use vitdirstat_core::fileop::{Op, Section, file_name, join, same_name};
use vitdirstat_core::text::{self, BODY, META, Span, Style};
use vitdirstat_core::{Rect, Tree, format, palette};

use super::modal::{Block, Check, Icon, RowSpec, of, thousands};
use super::ops::{Hit, JobView, NameMode, Screen};
use super::{App, SCREEN_H, SCREEN_W};
use crate::font;

const TITLE: Style = Style::new(28);
const W: i32 = SCREEN_W as i32;
const H: i32 = SCREEN_H as i32;
const PAD: i32 = 24;
const TITLE_H: i32 = 48;
/// Folder rows the picker shows at once, as the mockup's 200 px list.
const DEST_ROWS: usize = 5;
/// Rows the delete confirm and the summary show before they scroll.
pub(super) const LIST_ROWS: usize = 4;

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn footer(hints: &[(&str, &str)]) -> Block {
    Block::Footer(hints.iter().map(|(g, l)| (g.to_string(), l.to_string())).collect())
}

/// The first row of a window of `visible` rows that keeps `index` in it.
fn window(index: usize, rows: usize, visible: usize) -> usize {
    if rows <= visible { 0 } else { index.saturating_sub(visible - 1).min(rows - visible) }
}

impl App {
    /// Draws the open file operation screen over everything else.
    pub(super) fn draw_ops(&mut self, tree: &Tree) {
        if self.ops.screens.is_empty() {
            return;
        }
        // A press redraws only the modal; give back what the last one
        // covered first, so a smaller modal leaves nothing behind.
        if let (Some(old), Some(under)) = (self.panel, self.ops.backdrop.as_ref()) {
            let w = SCREEN_W as usize;
            for y in old.y.max(0)..old.bottom().min(H) {
                let a = y as usize * w + old.x.max(0) as usize;
                let b = y as usize * w + old.right().min(W) as usize;
                self.pixels[a..b].copy_from_slice(&under[a..b]);
            }
        }
        self.ops.hits.clear();
        match self.ops.screens.last() {
            Some(Screen::Dest(_)) => self.draw_dest(),
            Some(Screen::Name { .. }) => self.draw_name(),
            Some(Screen::Confirm { .. }) => self.draw_confirm(),
            Some(Screen::Progress) => self.draw_progress(),
            Some(Screen::Summary { .. } | Screen::Recovery { .. }) => self.draw_summary(),
            Some(Screen::Expert { .. }) => self.draw_expert(),
            None => {}
        }
        // A press redraws the modal alone; its line stays on top.
        self.draw_toast();
        let _ = tree;
        self.dirty = true;
    }

    fn draw_dest(&mut self) {
        let Some(Screen::Dest(d)) = self.ops.screens.last() else { return };
        let verb = match d.op {
            Op::Copy => "Copy",
            Op::Move => "Move",
            _ => "Extract",
        };
        let what = match d.sources.as_slice() {
            [(one, _)] => file_name(one).to_string(),
            many => plural(many.len(), "item", "items"),
        };
        let need = Self::dest_need(d);
        let block = self.dest_block(d);
        let path = Self::dest_path(d);
        let space = d.devices[d.device].clone();
        let (device, devices, index, folders, op) = (d.device, d.devices.len(), d.index, d.folders.clone(), d.op);
        let sources: Vec<String> = d.sources.iter().map(|(s, _)| s.clone()).collect();
        let locked = space.device == "ur0";
        let room = if locked {
            "read-only".to_string()
        } else if need > 0 {
            format!("{} free, needs {}", format::size(space.free), format::size(need))
        } else {
            format!("{} free", format::size(space.free))
        };

        let mut blocks = vec![
            Block::Heading { title: format!("{verb} {what} to"), line: Some(path.clone()) },
            Block::Rule,
            Block::Device { device: space.device.clone(), muted: locked, room },
            Block::Rule,
        ];
        let device_block = 2;
        let rows = folders.len() + 1;
        let first = window(index.min(rows - 1), rows, DEST_ROWS);
        let mut row_blocks = Vec::new();
        for r in first..rows.min(first + DEST_ROWS) {
            let spec = if r == 0 {
                RowSpec { icon: Some(Icon::Plus), focused: index == 0, muted: locked, ..RowSpec::new("New folder here") }
            } else {
                let name = &folders[r - 1];
                let is_source = sources.iter().any(|s| same_name(s, &join(&path, name)));
                RowSpec {
                    icon: Some(Icon::Folder),
                    small_label: true,
                    focused: index == r,
                    muted: is_source,
                    rule: true,
                    right: is_source.then(|| if op == Op::Move { "Being moved" } else { "Being copied" }.to_string()),
                    ..RowSpec::new(format!("{name}/"))
                }
            };
            row_blocks.push((blocks.len(), r));
            blocks.push(Block::Row(spec));
        }
        let action = rows;
        let action_block = blocks.len();
        blocks.push(Block::Row(RowSpec { strong: true, tall: true, rule: true, focused: index == action, muted: block.is_some(), ..RowSpec::new(format!("{verb} here")) }));
        if let Some(why) = &block {
            blocks.push(Block::Note { text: why.clone(), bold: false, muted: false });
        }
        blocks.push(footer(&[("×", "Open"), ("○", "Up"), ("< >", "Device"), ("△", &format!("{verb} here"))]));
        let rects = self.modal(&blocks);
        for (b, r) in row_blocks {
            self.ops.hits.push((rects[b], Hit::Row(r)));
        }
        self.ops.hits.push((rects[action_block], Hit::Row(action)));
        let dev = rects[device_block];
        let (prev, next) = ((device + devices - 1) % devices, (device + 1) % devices);
        self.ops.hits.push((Rect::new(dev.x, dev.y, dev.w / 2, dev.h), Hit::Device(prev)));
        self.ops.hits.push((Rect::new(dev.x + dev.w / 2, dev.y, dev.w - dev.w / 2, dev.h), Hit::Device(next)));
    }

    fn draw_name(&mut self) {
        let Some(Screen::Name { mode, value, index, caution, .. }) = self.ops.screens.last() else { return };
        let (mode, value, index, caution) = (mode.clone(), value.clone(), *index, caution.clone());
        let problem = self.name_problem();
        let (title, where_) = Self::name_title(&mode);
        let untouched = matches!(mode, NameMode::Rename(_)) && problem.as_deref() == Some("Type a new name first.");
        let label = match mode {
            NameMode::Rename(_) => "Rename",
            NameMode::Pick(_) => "Use this name",
            NameMode::Folder(_) => "Make folder",
        };
        let mut blocks = vec![
            Block::Heading { title, line: Some(where_) },
            Block::Row(RowSpec { tall: true, rule: true, focused: index == 0, right: Some("× Edit".into()), ..RowSpec::new(value) }),
            Block::Rule,
        ];
        if let Some(p) = problem.as_ref().filter(|_| !untouched) {
            blocks.push(Block::Note { text: p.clone(), bold: false, muted: false });
        }
        if let Some(c) = caution {
            blocks.push(Block::Note { text: c, bold: false, muted: true });
        }
        blocks.push(Block::Gap(12));
        let action = blocks.len();
        blocks.push(Block::Row(RowSpec { strong: true, tall: true, rule: true, focused: index == 1, muted: problem.is_some(), ..RowSpec::new(label) }));
        blocks.push(footer(&[("↑ ↓", "Choose"), ("×", "OK"), ("○", "Cancel")]));
        let rects = self.modal(&blocks);
        self.ops.hits.push((rects[1], Hit::Row(0)));
        self.ops.hits.push((rects[action], Hit::Row(1)));
    }

    fn draw_confirm(&mut self) {
        let Some(Screen::Confirm { rows, total }) = self.ops.screens.last() else { return };
        let rows: Vec<_> = rows.iter().map(|r| (r.name.clone(), r.bytes, r.warning.as_ref().map(|w| format!("{} {}", w.0, w.1).trim().to_string()))).collect();
        let total = *total;
        let warnings = rows.iter().filter(|r| r.2.is_some()).count();
        let line = format!(
            "{}{}",
            format::size(total),
            if warnings > 0 { format!(" with {}", plural(warnings, "warning", "warnings")) } else { String::new() }
        );
        let mut blocks = vec![Block::Heading { title: format!("Delete {}", plural(rows.len(), "item", "items")), line: Some(line) }];
        for (name, bytes, warning) in rows.iter().take(LIST_ROWS) {
            blocks.push(Block::Row(RowSpec { small_label: true, rule: true, right: Some(format::size(*bytes)), detail: warning.clone(), ..RowSpec::new(name.clone()) }));
        }
        if rows.len() > LIST_ROWS {
            let rest: u64 = rows.iter().skip(LIST_ROWS).map(|r| r.1).sum();
            blocks.push(Block::Row(RowSpec { small_label: true, rule: true, muted: true, right: Some(format::size(rest)), ..RowSpec::new(format!("And {} more", rows.len() - LIST_ROWS)) }));
        }
        blocks.push(Block::Rule);
        blocks.push(Block::Gap(8));
        let them = if rows.len() == 1 { "it" } else { "them" };
        blocks.push(Block::Note { text: format!("Deleting {them} is permanent."), bold: true, muted: false });
        blocks.push(Block::Gap(4));
        let hold = blocks.len();
        let seconds = format!("{:.1} s", self.ops.settings.hold_ms as f32 / 1000.0);
        blocks.push(Block::Hold { label: "Hold × to delete".into(), detail: seconds, share: self.hold_share(), focused: true });
        blocks.push(Block::Gap(12));
        blocks.push(footer(&[("○", "Cancel")]));
        let rects = self.modal(&blocks);
        self.ops.hits.push((rects[hold], Hit::Hold));
        self.ops.hits.push((rects[hold + 2], Hit::Back));
    }

    fn draw_progress(&mut self) {
        let Some(job) = self.ops.job.clone() else {
            self.modal(&[Block::Heading { title: "Working…".into(), line: None }]);
            return;
        };
        if job.conflict.is_some() {
            self.draw_conflict();
            return;
        }
        let share = job.progress.share(job.op);
        let p = &job.progress;
        let line = if p.current.is_empty() { "Finishing".to_string() } else { p.current.clone() };
        let to = match (&job.dest, job.op) {
            (Some(d), Op::Copy | Op::Move | Op::Extract | Op::Install) => Some(format!("To {d}")),
            _ => None,
        };
        let stop = if job.stopping { ("", "Stopping after this file.") } else { ("○", "Stop") };
        let mut blocks = vec![Block::Heading { title: format!("{}…", job.title), line: to }, Block::Progress { share, line }];
        blocks.extend(readings(&job));
        blocks.push(footer(&[stop]));
        let rects = self.modal(&blocks);
        if !job.stopping {
            self.ops.hits.push((rects[blocks.len() - 1], Hit::Back));
        }
    }

    fn draw_conflict(&mut self) {
        let Some(c) = self.ops.job.as_ref().and_then(|j| j.conflict.clone()) else { return };
        let index = self.ops.conflict_index;
        let for_all = self.ops.conflict_for_all;
        let replace = c.replace_block.clone().or_else(|| c.there.is_dir.then(|| "Deletes the folder there and everything in it first.".into()));
        let options = [("Replace", replace), ("Keep both", Some(format!("Saves this one as {}.", c.both))), ("Skip", None)];
        let mut blocks = vec![
            Block::Heading { title: format!("{} is already there", c.name), line: Some(format!("In {}", c.dest)) },
            Block::Info { label: "Already there".into(), value: format::size(c.there.bytes) },
            Block::Info { label: "This one".into(), value: format::size(c.this.bytes) },
            Block::Gap(12),
        ];
        let first = blocks.len();
        for (i, (label, detail)) in options.iter().enumerate() {
            let off = i == 0 && c.replace_block.is_some();
            blocks.push(Block::Row(RowSpec { rule: true, focused: i == index, muted: off, detail: detail.clone(), ..RowSpec::new(*label) }));
        }
        let all = blocks.len();
        blocks.push(Block::Row(RowSpec {
            small_label: true,
            tall: true,
            rule: true,
            check: Some(if for_all { Check::On } else { Check::Off }),
            ..RowSpec::new("Do this for the rest")
        }));
        blocks.push(footer(&[("×", "Choose"), ("□", "For all"), ("○", "Skip")]));
        let rects = self.modal(&blocks);
        for i in 0..3 {
            if !(i == 0 && c.replace_block.is_some()) {
                self.ops.hits.push((rects[first + i], Hit::Row(i)));
            }
        }
        self.ops.hits.push((rects[all], Hit::ForAll));
    }

    fn draw_summary(&mut self) {
        let (title, lead, sections, scroll, choices) = match self.ops.screens.last() {
            Some(Screen::Summary { summary, scroll }) => {
                // Only what didn't go to plan; the rest is in the title.
                let shown: Vec<Section> = summary.sections.iter().filter(|s| s.heading != "Done").cloned().collect();
                (summary.title.clone(), summary.lead.clone(), shown, *scroll, None)
            }
            Some(Screen::Recovery { recovery, index }) => {
                (recovery.title.clone(), recovery.lead.clone(), recovery.sections.clone(), 0, Some((recovery.finish.clone(), recovery.stop.clone(), *index)))
            }
            _ => return,
        };
        let rows: Vec<(String, String, String)> =
            sections.iter().flat_map(|s| s.rows.iter().map(|r| (r.name.clone(), r.detail.clone(), s.heading.clone()))).collect();
        let visible = if choices.is_some() { LIST_ROWS - 1 } else { LIST_ROWS };
        let first = scroll.min(rows.len().saturating_sub(visible));
        let mut blocks = vec![Block::Heading { title, line: (!lead.is_empty()).then_some(lead) }];
        for (name, detail, heading) in rows.iter().skip(first).take(visible) {
            blocks.push(Block::Row(RowSpec { small_label: true, rule: true, right: Some(heading.clone()), detail: Some(detail.clone()), ..RowSpec::new(name.clone()) }));
        }
        match choices {
            Some((finish, stop, index)) => {
                let at = blocks.len();
                for (i, (label, detail)) in [("Finish", finish), ("Stop", stop)].into_iter().enumerate() {
                    blocks.push(Block::Row(RowSpec { strong: true, rule: true, focused: i == index, detail: Some(detail), ..RowSpec::new(label) }));
                }
                blocks.push(footer(&[("↑ ↓", "Choose"), ("×", "OK")]));
                let rects = self.modal(&blocks);
                self.ops.hits.push((rects[at], Hit::Row(0)));
                self.ops.hits.push((rects[at + 1], Hit::Row(1)));
            }
            None => {
                blocks.push(footer(&[("×", "Done")]));
                let rects = self.modal(&blocks);
                self.ops.hits.push((rects[rects.len() - 1], Hit::Back));
            }
        }
    }

    // The Expert mode confirm, a full screen as in the mockup.

    fn draw_expert(&mut self) {
        let Some(Screen::Expert { index }) = self.ops.screens.last() else { return };
        let index = *index;
        let full = Rect::new(0, 0, W, H);
        self.panel = Some(full);
        self.fill(full, palette::BG);
        let y = self.baseline(TITLE_H - 12 - 28, 28.0, TITLE.bold());
        self.text(PAD, y, "Turn on Expert mode", TITLE.bold(), palette::FG);
        self.fill(Rect::new(0, TITLE_H - 1, W, 1), palette::BORDER);
        let bar = Rect::new(PAD, H - 12 - 22 - 8 - 56, W - 2 * PAD, 56);
        let keep = Rect::new(PAD, bar.y - 8 - 48, W - 2 * PAD, 48);
        self.fill(Rect::new(0, keep.y - 12, W, 1), palette::BORDER);
        // Right above the choices, whatever its number of lines.
        let about = "Expert mode lets you move, rename and delete what VitDirStat locks, such as ux0:tai, id.dat, licences and app folders. A wrong change can stop plugins loading, make games ask for a licence or break bubbles on the home screen, and there's no undo.";
        let w = 720.min(W - 2 * PAD);
        let lines = text::wrap(&mut super::Shapes(self.font.as_mut()), &[Span { text: about.into(), style: BODY }], w).len().min(5) as i32;
        self.para(PAD, keep.y - 12 - 16 - lines * 25, w, about, palette::FG, 5);
        self.fill(keep, if index == 0 { palette::FG } else { palette::BORDER });
        self.fill(Rect::new(keep.x + 2, keep.y + 2, keep.w - 4, keep.h - 4), palette::BG);
        let ky = self.baseline(keep.y, keep.h as f32, BODY.bold());
        self.text(keep.x + 20, ky, "Keep it off", BODY.bold(), palette::FG);
        self.ops.hits.push((keep, Hit::Row(0)));
        self.fill(bar, if index == 1 { palette::FG } else { palette::BORDER });
        self.fill(Rect::new(bar.x + 2, bar.y + 2, bar.w - 4, bar.h - 4), palette::BG);
        let share = if index == 1 { self.hold_share() } else { 0.0 };
        let filled = ((bar.w - 4) as f32 * share) as i32;
        self.fill(Rect::new(bar.x + 2, bar.y + 2, filled, bar.h - 4), palette::HOVER);
        let ground = |x: i32| if x < bar.x + 2 + filled { palette::HOVER } else { palette::BG };
        let by = self.baseline(bar.y, bar.h as f32, BODY.bold());
        self.text_on(bar.x + 20, by, "Hold × to turn on", BODY.bold(), palette::FG, ground(bar.x + 20));
        let seconds = format!("{:.1} s", self.ops.settings.expert_hold_ms() as f32 / 1000.0);
        let sw = self.width(&seconds, META);
        let sy = self.baseline(bar.y, bar.h as f32, META);
        self.text_on(bar.right() - 20 - sw, sy, &seconds, META, palette::FG_MUTED, ground(bar.right() - 20 - sw));
        self.ops.hits.push((bar, Hit::Hold));
        let _ = self.hints(PAD, H - 14, &[("↑ ↓", "Choose"), ("×", "OK"), ("○", "Cancel")]);
    }

    /// Wrapped body text from `top`, at most `max_lines` lines. Returns
    /// the y below the last line.
    fn para(&mut self, x: i32, top: i32, w: i32, text: &str, colour: u8, max_lines: usize) -> i32 {
        let spans = vec![Span { text: text.to_string(), style: BODY }];
        let lines = text::wrap(&mut super::Shapes(self.font.as_mut()), &spans, w);
        let mut y = top;
        for line in lines.iter().take(max_lines) {
            let base = self.baseline(y, 25.0, BODY);
            let coloured: Vec<(Span, u8)> = line.iter().map(|s| (s.clone(), colour)).collect();
            font::draw_spans(&mut self.pixels, SCREEN_W, self.font.as_mut(), font::Pen { x, y: base, colour, ground: palette::BG }, &coloured);
            y += 25;
        }
        y
    }
}

/// A running job's numbers under its bar: the share done with its data or
/// files, then the time left on a line of its own. The lines stay put while it runs,
/// so the modal keeps its height.
pub(super) fn readings(job: &JobView) -> Vec<Block> {
    let p = &job.progress;
    let share = p.share(job.op);
    let row = |label: &str, value: String| Block::Info { label: label.into(), value };
    let percent = format!("{}%", (share * 100.0).floor() as u32);
    let mut out = vec![row("Done", match job.op {
        Op::Rename => percent,
        Op::Delete => format!("{percent}, {} of {} files", thousands(p.done_files), thousands(p.total_files)),
        _ => format!("{percent}, {}", of(p.done_bytes, p.total_bytes)),
    })];
    if job.op != Op::Rename {
        let elapsed = job.started.elapsed().as_secs_f64();
        let left = if share > 0.04 { duration(elapsed * (1.0 - share) / share) } else { "Estimating…".into() };
        out.push(row("Time left", left));
    }
    out.push(Block::Gap(16));
    out
}

/// "12 s" or "3 min 4 s".
fn duration(secs: f64) -> String {
    let s = secs.round().max(1.0) as u64;
    if s < 60 { format!("{s} s") } else { format!("{} min {} s", s / 60, s % 60) }
}
