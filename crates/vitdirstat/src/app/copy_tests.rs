//! Secondary lines are one sentence and fit their box: the Start menu's
//! lock reasons, toasts and the USB popup's reason line. Widths come
//! from [`NoFont`], whose letters run a little wider than the Vita's font.

use vitdirstat_core::Rules;
use vitdirstat_core::fileop::Denied;
use vitdirstat_core::rules::{Protection, note};
use vitdirstat_core::text::{self, META, SMALL};

use super::connect;
use crate::font::NoFont;
use crate::usb::session::{Ending, Failure};

/// The toast's widest message, as `draw_toast` truncates it.
pub(super) const TOAST_W: i32 = 640 - 34;
/// A note in the Start menu's left column, as `draw_menu_row` truncates it.
const MENU_NOTE_W: i32 = 760 - 2 - 320 - 1 - 40;
/// The USB popup's line, inside its padding.
pub(super) const POPUP_LINE_W: i32 = 520 - 2 - 2 * 24;

pub(super) fn width(s: &str, style: text::Style) -> i32 {
    text::width(&mut NoFont, s, style)
}

pub(super) fn one_sentence(s: &str) {
    let inner = s.trim_end_matches(['.', '?', '!']);
    assert!(!inner.contains(". ") && !inner.contains("; "), "{s:?} is more than one sentence");
}

#[test]
fn every_built_in_lock_reason_fits_its_menu_row() {
    for rule in Rules::builtin().rules() {
        let Some(explain) = rule.explain.as_deref() else { continue };
        let s = Denied::Locked(explain.into()).sentence();
        assert!(width(&s, SMALL) <= MENU_NOTE_W, "{}: {s:?} is {} px of {MENU_NOTE_W}", rule.id, width(&s, SMALL));
    }
}

#[test]
fn the_delete_warning_is_in_the_confirm_and_nowhere_else() {
    assert_eq!(note(Protection::Caution, None, false), None);
    let n = note(Protection::Caution, Some("a game reads it"), false).unwrap();
    assert_eq!(n.sentence(), "Careful because a game reads it.");
}

#[test]
fn every_built_in_refusal_fits_a_toast() {
    for rule in Rules::builtin().rules() {
        let Some(explain) = rule.explain.as_deref() else { continue };
        let s = Denied::Locked(explain.into()).sentence();
        one_sentence(&s);
        assert!(width(&s, META) <= TOAST_W, "{}: {s:?} is {} px", rule.id, width(&s, META));
    }
    for d in [Denied::ReadOnly, Denied::OwnData, Denied::DeviceRoot, Denied::Managed(String::new())] {
        let s = d.sentence();
        one_sentence(&s);
        assert!(width(&s, META) <= TOAST_W, "{s:?}");
    }
}

#[test]
fn usb_and_ftp_toasts_fit() {
    let endings = [
        Ending::Stopped { device: "grw0".into() },
        Ending::Unplugged { device: "grw0".into() },
        Ending::Stranded { device: "grw0".into() },
        Ending::Slept { device: "grw0".into() },
    ];
    let mut lines: Vec<String> = endings.iter().map(Ending::message).collect();
    lines.push(connect::stop_note(12, 34));
    lines.push("FTP stopped, so rescan to see the files it changed.".into());
    lines.push(crate::usb::stub::NOTE.into());
    for s in &lines {
        one_sentence(s);
        assert!(width(s, META) <= TOAST_W, "{s:?} is {} px", width(s, META));
    }
}

#[test]
fn every_usb_failure_fits_the_popup_line() {
    let all = [
        Failure::Running,
        Failure::ScanStuck,
        Failure::TailnetStuck,
        Failure::ModuleMissing,
        Failure::DriverMissing,
        Failure::ModuleRefused,
        Failure::Mtp,
        Failure::AppFileOpen,
        Failure::FileOpen,
        Failure::Driver,
        Failure::NoComputer,
        Failure::UnknownCard,
        Failure::CardShared,
        Failure::Crashed,
        Failure::Remount,
    ];
    for f in all {
        let s = f.reason();
        one_sentence(s);
        assert!(width(s, META) <= POPUP_LINE_W, "{f:?}: {s:?} is {} px", width(s, META));
    }
    assert!(width(crate::usb::stub::NOTE, META) <= POPUP_LINE_W);
}

#[test]
fn a_locked_item_inside_reads_on_one_line_at_any_depth() {
    let path = "ux0:data/some/deep/folder/with/more/folders/inside/it/app/PCSE00120";
    for why in [Denied::OwnData, Denied::Locked("the home screen keeps your icon order here".into()), Denied::Managed(String::new()), Denied::ReadOnly] {
        let s = Denied::Holds(path.into(), Box::new(why)).sentence();
        one_sentence(&s);
        assert!(width(&s, SMALL) <= MENU_NOTE_W, "{s:?} is {} px", width(&s, SMALL));
        assert!(width(&s, META) <= POPUP_LINE_W, "{s:?} is {} px", width(&s, META));
    }
}

#[test]
fn the_unfinished_jobs_choices_fit_at_full_size() {
    use vitdirstat_core::fileop::{Job, Op, Phase};
    let items: Vec<String> = (0..12).map(|i| format!("ux0:video/clip{i}.mp4")).collect();
    for op in [Op::Copy, Op::Move, Op::Delete, Op::Extract, Op::Install] {
        for phase in [Phase::Copied, Phase::Removing, Phase::Copying] {
            let mut job = Job::new(1, op, Some("uma0:downloads".into()), &items, 0);
            job.items[0].phase = phase;
            let r = job.recovery("28 Nov, 14:05");
            let details = r.sections.iter().flat_map(|s| &s.rows).map(|r| &r.detail);
            for s in details.chain([&r.finish, &r.stop]) {
                one_sentence(s);
                assert!(width(s, SMALL) <= POPUP_LINE_W, "{s:?} is {} px", width(s, SMALL));
            }
        }
    }
}
