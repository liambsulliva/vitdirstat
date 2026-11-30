//! What the app does with the file operation journal it finds at launch.
//! Kept apart from the Vita frontend so host tests can cover it.
#![cfg_attr(not(target_os = "vita"), allow(dead_code))]

use vitdirstat_core::fileop::{Fs, Job};

pub const JOURNAL: &str = "ux0:data/VitDirStat/journal.bin";

#[derive(Debug)]
pub enum AtLaunch {
    /// A job left half done: offer Finish or Stop.
    Offer(Job),
    /// Finished or damaged: remove it.
    Remove,
    /// Nothing to do, or a dry run, which changes nothing.
    Leave,
}

/// Decides from the journal's bytes, if any. `fs` is only read.
pub fn at_launch(bytes: Option<&[u8]>, fs: &mut dyn Fs, dry: bool) -> AtLaunch {
    let Some(bytes) = bytes else { return AtLaunch::Leave };
    let unfinished = Job::decode(bytes).ok().and_then(|mut job| job.settle(fs).then_some(job));
    match unfinished {
        Some(job) => AtLaunch::Offer(job),
        None if dry => AtLaunch::Leave,
        None => AtLaunch::Remove,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::card::HostCard;
    use vitdirstat_core::fileop::{Op, Phase};

    fn card(name: &str) -> (std::path::PathBuf, HostCard) {
        let dir = std::env::temp_dir().join(format!("vitdirstat-recovery-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let card = HostCard::new(&dir, &["ux0"]);
        (dir, card)
    }

    #[test]
    fn dry_runs_leave_finished_and_damaged_journals_alone() {
        let (dir, mut fs) = card("dry");
        let mut done = Job::new(1, Op::Delete, None, &["ux0:x".to_string()], 0);
        done.items[0].phase = Phase::Done;
        let done = done.encode();
        let damaged = b"VDSF nonsense".to_vec();
        assert!(matches!(at_launch(Some(&done), &mut fs, true), AtLaunch::Leave));
        assert!(matches!(at_launch(Some(&damaged), &mut fs, true), AtLaunch::Leave));
        assert!(matches!(at_launch(Some(&done), &mut fs, false), AtLaunch::Remove));
        assert!(matches!(at_launch(Some(&damaged), &mut fs, false), AtLaunch::Remove));
        assert!(matches!(at_launch(None, &mut fs, false), AtLaunch::Leave));
        // A half-done job is offered either way; Finish then rehearses.
        let half = Job::new(2, Op::Delete, None, &["ux0:x".to_string()], 0).encode();
        assert!(matches!(at_launch(Some(&half), &mut fs, true), AtLaunch::Offer(_)));
        let _ = std::fs::remove_dir_all(dir);
    }
}
