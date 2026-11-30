//! Secondary lines are one sentence and fit their box: the sidebar's
//! protection note, toasts and the USB popup's reason line. Widths come
//! from [`NoFont`], whose letters run a little wider than the Vita's font.

use vitdirstat_core::Rules;
use vitdirstat_core::fileop::Denied;
use vitdirstat_core::rules::{Protection, note};
use vitdirstat_core::text::{self, META, SMALL, Span};

use super::{DETAILS, connect};
use crate::font::NoFont;
use crate::usb::session::{Ending, Failure};

/// The toast's widest message, as `draw_toast` truncates it.
const TOAST_W: i32 = 640 - 34;
/// The USB popup's line, inside its padding.
const POPUP_LINE_W: i32 = 520 - 2 - 2 * 24;

fn width(s: &str, style: text::Style) -> i32 {
    text::width(&mut NoFont, s, style)
}

fn one_sentence(s: &str) {
    let inner = s.trim_end_matches(['.', '?', '!']);
    assert!(!inner.contains(". ") && !inner.contains("; "), "{s:?} is more than one sentence");
}

#[test]
fn every_built_in_lock_note_fits_the_sidebar() {
    // Under the name, size and category, as `draw_details` lays them out.
    let (w, top) = (DETAILS.w - 32, 12 + 32 + 29 + 27);
    let room = ((DETAILS.h - 1 - top - 8) as f32 / 17.875) as usize;
    for rule in Rules::builtin().rules() {
        let Some(explain) = rule.explain.as_deref() else { continue };
        for unlocked in [false, true] {
            let n = note(Protection::Never, Some(explain), unlocked).unwrap();
            one_sentence(&n.sentence());
            let spans = [Span { text: n.lead.into(), style: SMALL.bold() }, Span { text: n.text.clone(), style: SMALL }];
            let lines = text::wrap(&mut NoFont, &spans, w);
            assert!(lines.len() <= room, "{}: {:?} takes {} lines of {room}", rule.id, n.sentence(), lines.len());
        }
    }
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
