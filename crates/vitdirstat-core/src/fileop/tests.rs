//! The engine against an in-memory card: every operation, conflicts,
//! stops, a full card, damage to the journal and a power cut at every
//! step, followed by the launch screen's Finish or Stop.

use std::collections::BTreeMap;

use super::memfs::{MemFs, Node, TestHooks, content};
use super::*;
use crate::Rules;

const DEVICES: &[&str] = &["ux0:", "uma0:", "ur0:"];

/// A card with a game folder of 3 levels, loose files, a locked plugin
/// folder and a save, all with made-up names.
fn card() -> MemFs {
    let mut fs = MemFs::new(DEVICES);
    for d in 0..3 {
        for f in 0..4 {
            fs.file(&format!("ux0:data/gamex/level{d}/part{f}.bin"), 100 + d * 10 + f);
        }
    }
    fs.dir("ux0:data/gamex/empty");
    fs.file("ux0:data/gamex/odd, \"name\" 🎮.dat", 33);
    fs.file("ux0:video/clip.mp4", 500);
    fs.file("ux0:video/clip2.mp4", 250);
    fs.file("ux0:tai/config.txt", 40);
    fs.file("ux0:data/VitDirStat/cache-ux0.bin", 64);
    fs.dir("uma0:backup");
    fs.file("ur0:temp/x.txt", 5);
    fs
}

fn rules() -> Rules {
    Rules::builtin()
}

fn sources(paths: &[&str]) -> Vec<String> {
    paths.iter().map(|p| p.to_string()).collect()
}

fn run_job(job: &mut Job, fs: &mut MemFs, hooks: &mut TestHooks, expert: bool) -> Run {
    let rules = rules();
    let access = Access::new(&rules, expert);
    job.expert = expert;
    job.run(fs, &access, hooks, None)
}

/// Every file and folder below `root`, relative, with content.
fn snapshot(fs: &MemFs, root: &str) -> BTreeMap<String, Node> {
    fs.below(root)
}

#[test]
fn copies_folders_and_files_to_another_device() {
    let mut fs = card();
    let before = snapshot(&fs, "ux0:data/gamex");
    let mut job = Job::new(1, Op::Copy, Some("uma0:backup".into()), &sources(&["ux0:data/gamex", "ux0:video/clip.mp4"]), 0);
    let mut hooks = TestHooks::default();
    assert_eq!(run_job(&mut job, &mut fs, &mut hooks, false), Run::Finished);
    assert_eq!(snapshot(&fs, "uma0:backup/gamex"), before);
    assert_eq!(fs.get("uma0:backup/clip.mp4"), Some(&Node::File(content("ux0:video/clip.mp4", 500))));
    // The originals stay.
    assert_eq!(snapshot(&fs, "ux0:data/gamex"), before);
    assert!(hooks.journal.is_none(), "the journal is removed at the end");
    assert!(hooks.saves >= 3);
    assert_eq!(job.progress.total_files, 14);
    assert_eq!(job.progress.done_bytes, job.progress.total_bytes);
    assert!(hooks.shares.windows(2).all(|w| w[1].0 >= w[0].0), "progress went backwards");
    assert!(!fs.paths().iter().any(|p| p.ends_with(TEMP_SUFFIX)));
    let s = job.summary();
    assert_eq!(s.title, "Copied 2 items");
    assert_eq!(s.lead, "In uma0:backup.");
    assert_eq!(s.sections[0].rows[0].detail, "Copied to uma0:backup");
    assert!(!s.keeps_open);
    assert_eq!(s.toast, "Copied 2 items to uma0:backup.");
}

#[test]
fn moves_within_a_device_by_renaming() {
    let mut fs = card();
    let before = snapshot(&fs, "ux0:data/gamex");
    let mut job = Job::new(2, Op::Move, Some("ux0:video".into()), &sources(&["ux0:data/gamex"]), 0);
    let mut hooks = TestHooks::default();
    assert_eq!(run_job(&mut job, &mut fs, &mut hooks, false), Run::Finished);
    assert_eq!(snapshot(&fs, "ux0:video/gamex"), before);
    assert!(!fs.exists("ux0:data/gamex"));
    assert_eq!(job.freed(), 0, "a move within a device frees nothing");
    assert_eq!(job.summary().title, "Moved gamex");
}

#[test]
fn moves_between_devices_then_removes_the_original() {
    let mut fs = card();
    let before = snapshot(&fs, "ux0:data/gamex");
    let mut job = Job::new(3, Op::Move, Some("uma0:".into()), &sources(&["ux0:data/gamex", "ux0:video/clip.mp4"]), 0);
    let mut hooks = TestHooks::default();
    assert_eq!(run_job(&mut job, &mut fs, &mut hooks, false), Run::Finished);
    assert_eq!(snapshot(&fs, "uma0:gamex"), before);
    assert!(fs.exists("uma0:clip.mp4"));
    assert!(!fs.exists("ux0:data/gamex"));
    assert!(!fs.exists("ux0:video/clip.mp4"));
    assert!(fs.exists("ux0:data"), "only the moved items go");
    assert_eq!(job.freed(), job.items.iter().map(|i| i.bytes).sum::<u64>());
    assert_eq!(job.summary().lead, "In uma0:");
}

#[test]
fn deletes_folders_and_files() {
    let mut fs = card();
    let mut job = Job::new(4, Op::Delete, None, &sources(&["ux0:data/gamex", "ux0:video/clip2.mp4"]), 0);
    let mut hooks = TestHooks::default();
    assert_eq!(run_job(&mut job, &mut fs, &mut hooks, false), Run::Finished);
    assert!(!fs.exists("ux0:data/gamex"));
    assert!(!fs.exists("ux0:video/clip2.mp4"));
    assert!(fs.exists("ux0:video/clip.mp4"));
    assert_eq!(job.progress.done_files, 14);
    let s = job.summary();
    assert_eq!(s.title, "Deleted 2 items");
    assert!(s.lead.starts_with("Freed "), "{}", s.lead);
    assert_eq!(s.sections[0].rows[1].detail, "ux0:video/clip2.mp4");
    assert!(s.toast.starts_with("Deleted 2 items and freed "), "{}", s.toast);
}

#[test]
fn refuses_locked_items_and_what_holds_them() {
    let mut fs = card();
    fs.file("ux0:data/stuff/exploit/bootstrap.self", 3);
    let mut job = Job::new(5, Op::Delete, None, &sources(&["ux0:tai", "ux0:data/VitDirStat", "ux0:data", "ux0:video"]), 0);
    let mut hooks = TestHooks::default();
    assert_eq!(run_job(&mut job, &mut fs, &mut hooks, false), Run::Finished);
    let reasons: Vec<_> = job.items.iter().map(|i| (i.phase, i.failure.as_ref().map(|f| f.reason.clone()))).collect();
    assert_eq!(reasons[0].0, Phase::Failed);
    assert!(reasons[0].1.as_ref().unwrap().starts_with("Locked because"), "{reasons:?}");
    assert_eq!(reasons[1].1.as_deref(), Some("VitDirStat keeps its journal and cache here."));
    assert!(reasons[2].1.as_ref().unwrap().starts_with("It holds ux0:data/VitDirStat,"), "{reasons:?}");
    assert_eq!(reasons[3].0, Phase::Done);
    assert!(fs.exists("ux0:tai/config.txt"));
    assert!(fs.exists("ux0:data/VitDirStat/cache-ux0.bin"));
    assert!(!fs.exists("ux0:video"));

    // A folder holding a locked item can't be moved either.
    let mut job = Job::new(6, Op::Move, Some("uma0:".into()), &sources(&["ux0:data/stuff"]), 0);
    assert_eq!(run_job(&mut job, &mut fs, &mut TestHooks::default(), false), Run::Finished);
    assert_eq!(job.items[0].phase, Phase::Failed);
    assert!(job.items[0].failure.as_ref().unwrap().reason.starts_with("It holds ux0:data/stuff/exploit/bootstrap.self, which is locked"));
    assert!(!fs.exists("uma0:stuff"));
}

#[test]
fn expert_mode_unlocks_everything_but_ur0() {
    let mut fs = card();
    let mut job = Job::new(7, Op::Move, Some("ux0:data".into()), &sources(&["ux0:tai/config.txt"]), 0);
    assert_eq!(run_job(&mut job, &mut fs, &mut TestHooks::default(), true), Run::Finished);
    assert!(fs.exists("ux0:data/config.txt"));
    let mut job = Job::new(8, Op::Delete, None, &sources(&["ur0:temp/x.txt"]), 0);
    assert_eq!(run_job(&mut job, &mut fs, &mut TestHooks::default(), true), Run::Finished);
    assert_eq!(job.items[0].failure.as_ref().unwrap().reason, "ur0 is read-only, even in Expert mode.");
    assert!(fs.exists("ur0:temp/x.txt"));
    let mut job = Job::new(9, Op::Copy, Some("ur0:temp".into()), &sources(&["ux0:video/clip.mp4"]), 0);
    assert_eq!(run_job(&mut job, &mut fs, &mut TestHooks::default(), true), Run::Finished);
    assert_eq!(job.items[0].phase, Phase::Failed);
    assert!(!fs.exists("ur0:temp/clip.mp4"));
    // Copying from ur0 changes nothing there, so it's allowed.
    let mut job = Job::new(10, Op::Copy, Some("ux0:data".into()), &sources(&["ur0:temp/x.txt"]), 0);
    assert_eq!(run_job(&mut job, &mut fs, &mut TestHooks::default(), false), Run::Finished);
    assert!(fs.exists("ux0:data/x.txt"));
}

#[test]
fn refuses_impossible_destinations() {
    let mut fs = card();
    let mut job = Job::new(11, Op::Move, Some("ux0:data/gamex/level0".into()), &sources(&["ux0:data/gamex"]), 0);
    run_job(&mut job, &mut fs, &mut TestHooks::default(), false);
    assert_eq!(job.items[0].failure.as_ref().unwrap().reason, "A folder can't go inside itself.");
    let mut job = Job::new(12, Op::Move, Some("ux0:DATA".into()), &sources(&["ux0:data/gamex"]), 0);
    run_job(&mut job, &mut fs, &mut TestHooks::default(), false);
    assert_eq!(job.items[0].failure.as_ref().unwrap().reason, "It is already here.");
    let mut job = Job::new(13, Op::Copy, Some("ux0:data".into()), &sources(&["ux0:data/gamex", "ux0:data/gamex/level0"]), 0);
    run_job(&mut job, &mut fs, &mut TestHooks::default(), false);
    assert_eq!(job.items[1].failure.as_ref().unwrap().reason, "Its folder is in this job already.");
    let mut job = Job::new(14, Op::Copy, Some("uma0:".into()), &sources(&["ux0:nothing"]), 0);
    run_job(&mut job, &mut fs, &mut TestHooks::default(), false);
    assert_eq!(job.items[0].failure.as_ref().unwrap().reason, "It isn't there any more.");
}

#[test]
fn conflicts_ask_and_follow_the_choice() {
    let mut fs = card();
    fs.file("uma0:backup/clip.mp4", 7);
    fs.file("uma0:backup/clip2.mp4", 8);
    fs.file("uma0:backup/gamex/old.txt", 9);
    let srcs = sources(&["ux0:video/clip.mp4", "ux0:video/clip2.mp4", "ux0:data/gamex"]);
    let mut job = Job::new(15, Op::Copy, Some("uma0:backup".into()), &srcs, 0);
    let mut hooks = TestHooks::default();
    assert_eq!(run_job(&mut job, &mut fs, &mut hooks, false), Run::Conflict(0));
    assert_eq!(job.conflicts_after(0), 2);
    assert!(hooks.journal.is_some(), "the journal is down before the first change");
    // Nothing changed while waiting.
    assert_eq!(fs.get("uma0:backup/clip.mp4"), Some(&Node::File(content("uma0:backup/clip.mp4", 7))));
    job.resolve(0, Choice::Replace, false);
    assert_eq!(run_job(&mut job, &mut fs, &mut hooks, false), Run::Conflict(1));
    assert_eq!(fs.get("uma0:backup/clip.mp4"), Some(&Node::File(content("ux0:video/clip.mp4", 500))));
    job.resolve(1, Choice::KeepBoth, true);
    assert_eq!(run_job(&mut job, &mut fs, &mut hooks, false), Run::Finished);
    assert!(fs.exists("uma0:backup/clip2 (2).mp4"));
    assert!(fs.exists("uma0:backup/clip2.mp4"));
    assert!(fs.exists("uma0:backup/gamex (2)/level0/part0.bin"));
    assert!(fs.exists("uma0:backup/gamex/old.txt"));
    let s = job.summary();
    assert_eq!(s.sections[0].rows[0].detail, "Copied to uma0:backup, over the old one");
    assert_eq!(s.sections[0].rows[2].name, "gamex (2)");

    // Skip for all.
    let mut job = Job::new(16, Op::Move, Some("uma0:backup".into()), &srcs, 0);
    assert_eq!(run_job(&mut job, &mut fs, &mut hooks, false), Run::Conflict(0));
    job.resolve(0, Choice::Skip, true);
    assert_eq!(run_job(&mut job, &mut fs, &mut hooks, false), Run::Finished);
    assert!(job.items.iter().all(|i| i.phase == Phase::Skipped));
    assert!(fs.exists("ux0:video/clip.mp4"));
    let s = job.summary();
    assert_eq!(s.title, "Moved 0 of 3 items");
    assert_eq!(s.counts, "3 skipped");
}

#[test]
fn replace_is_refused_for_locked_items_and_the_item_itself() {
    let mut fs = card();
    fs.file("ux0:data/config.txt", 3);
    let rules = rules();
    let access = Access::new(&rules, false);
    // Copying a file into its own folder conflicts with itself.
    let mut job = Job::new(17, Op::Copy, Some("ux0:video".into()), &sources(&["ux0:video/clip.mp4"]), 0);
    let mut hooks = TestHooks::default();
    assert_eq!(job.run(&mut fs, &access, &mut hooks, None), Run::Conflict(0));
    assert_eq!(job.replace_block(&mut fs, &access, 0).as_deref(), Some("It is the same item."));
    job.resolve(0, Choice::Replace, false);
    assert_eq!(job.run(&mut fs, &access, &mut hooks, None), Run::Finished);
    assert!(fs.exists("ux0:video/clip (2).mp4"), "a Replace that isn't allowed keeps both");
    // A locked file in the way.
    let mut job = Job::new(18, Op::Copy, Some("ux0:tai".into()), &sources(&["ux0:data/config.txt"]), 0);
    assert_eq!(job.run(&mut fs, &access, &mut hooks, None), Run::Conflict(0));
    assert!(job.replace_block(&mut fs, &access, 0).unwrap().starts_with("Locked because"));
    let expert = Access::new(&rules, true);
    assert_eq!(job.replace_block(&mut fs, &expert, 0), None);
    job.resolve(0, Choice::Replace, false);
    job.run(&mut fs, &access, &mut hooks, None);
    assert_eq!(fs.get("ux0:tai/config.txt"), Some(&Node::File(content("ux0:tai/config.txt", 40))));
    assert!(fs.exists("ux0:tai/config (2).txt"), "a plugin can still go into ux0:tai");
}

#[test]
fn stopping_mid_copy_removes_the_partial_copy() {
    let mut fs = card();
    let srcs = sources(&["ux0:video/clip.mp4", "ux0:data/gamex", "ux0:video/clip2.mp4"]);
    let mut job = Job::new(19, Op::Copy, Some("uma0:".into()), &srcs, 0);
    // Through the first item and a few files of the second.
    let mut hooks = TestHooks { stop_after: Some(5), ..TestHooks::default() };
    assert_eq!(run_job(&mut job, &mut fs, &mut hooks, false), Run::Finished);
    assert!(fs.exists("uma0:clip.mp4"));
    assert!(!fs.exists("uma0:gamex"), "the partial copy is gone");
    assert!(!fs.exists("uma0:clip2.mp4"));
    assert!(hooks.journal.is_none());
    let s = job.summary();
    assert_eq!(s.title, "Copy stopped");
    assert_eq!(s.lead, "Stopped after 1 of 3 items.");
    assert!(!s.keeps_open, "a stop closes the modal with a line");
    assert!(s.stopped);
    assert_eq!(s.toast, "Copy stopped after 1 of 3 items.");
    assert_eq!(s.sections[1].heading, "Not done");
    assert_eq!(s.sections[1].rows[0].detail, "The part already written was removed.");
    assert_eq!(s.sections[1].rows[1].detail, "Not started.");

    // A delete stops between files and says what's gone.
    let mut job = Job::new(20, Op::Delete, None, &sources(&["ux0:data/gamex"]), 0);
    let mut hooks = TestHooks { stop_after: Some(4), ..TestHooks::default() };
    run_job(&mut job, &mut fs, &mut hooks, false);
    assert!(fs.exists("ux0:data/gamex"));
    assert!(snapshot(&fs, "ux0:data/gamex").len() < 17);
    let s = job.summary();
    assert_eq!(s.sections[0].rows[0].detail, "Some files inside it are already gone.");
    // A folder left half gone keeps the modal open to say so.
    assert!(s.keeps_open && s.stopped);
}

#[test]
fn a_read_error_fails_the_item_and_the_rest_go_on() {
    let mut fs = card();
    fs.broken.insert("ux0:data/gamex/level1/part2.bin".into());
    let mut job = Job::new(21, Op::Move, Some("uma0:".into()), &sources(&["ux0:data/gamex", "ux0:video/clip.mp4"]), 0);
    assert_eq!(run_job(&mut job, &mut fs, &mut TestHooks::default(), false), Run::Finished);
    assert_eq!(job.items[0].phase, Phase::Failed);
    assert_eq!(job.items[1].phase, Phase::Done);
    assert!(fs.exists("ux0:data/gamex/level1/part2.bin"), "the original stays whole");
    assert!(!fs.exists("uma0:gamex"), "no half copy is left");
    let s = job.summary();
    assert_eq!(s.title, "Moved 1 of 2 items");
    assert!(s.sections[1].rows[0].detail.starts_with("The card couldn't read or write it"), "{}", s.sections[1].rows[0].detail);
    assert!(s.keeps_open, "a failure keeps the modal open");
    // The row names the file inside the folder that failed.
    assert_eq!(s.sections[1].rows[0].name, "gamex/level1/part2.bin");
}

#[test]
fn a_full_card_stops_the_job_and_frees_the_partial_copy() {
    let mut fs = card();
    fs.capacity = Some(fs.below("ux0:").values().chain(fs.below("ur0:").values()).map(|n| if let Node::File(b) = n { b.len() as u64 } else { 0 }).sum::<u64>() + 600);
    let srcs = sources(&["ux0:video/clip.mp4", "ux0:data/gamex", "ux0:video/clip2.mp4"]);
    let mut job = Job::new(22, Op::Copy, Some("uma0:".into()), &srcs, 0);
    let mut hooks = TestHooks::default();
    assert_eq!(run_job(&mut job, &mut fs, &mut hooks, false), Run::Finished);
    assert_eq!(job.items[0].phase, Phase::Done);
    assert_eq!(job.items[1].phase, Phase::Failed);
    assert_eq!(job.items[2].phase, Phase::Pending);
    assert!(!fs.exists("uma0:gamex"));
    assert!(hooks.journal.is_none());
    let s = job.summary();
    assert_eq!(s.title, "Copy stopped");
    assert!(s.lead.starts_with("The memory card is full."), "{}", s.lead);
}

#[test]
fn new_destination_folder_is_made_first() {
    let mut fs = card();
    let mut job = Job::new(23, Op::Copy, Some("uma0:backup/new one".into()), &sources(&["ux0:video/clip.mp4"]), 0);
    job.make_dest = true;
    assert_eq!(run_job(&mut job, &mut fs, &mut TestHooks::default(), false), Run::Finished);
    assert!(fs.exists("uma0:backup/new one/clip.mp4"));
}

#[test]
fn journal_round_trips_and_refuses_damage() {
    let mut job = Job::new(u64::MAX - 1, Op::Move, Some("uma0:a, \"b\"\n🎮".into()), &sources(&["ux0:x", "ux0:日本語"]), 1_700_000_000);
    job.expert = true;
    job.make_dest = true;
    job.for_all = Some(Choice::KeepBoth);
    job.items[0].phase = Phase::Removing;
    job.items[0].bytes = 1 << 40;
    job.items[0].replaced = true;
    job.items[1].phase = Phase::Failed;
    job.items[1].failure = Some(Failure::new("ux0:日本語/a", "Another app has it open."));
    job.items[1].choice = Some(Choice::Skip);
    let bytes = job.encode();
    let back = Job::decode(&bytes).unwrap();
    assert_eq!(back.encode(), bytes);
    assert_eq!(back.items, job.items);
    assert_eq!((back.expert, back.make_dest, back.for_all, back.started_at), (true, true, Some(Choice::KeepBoth), 1_700_000_000));
    for len in 0..bytes.len() {
        assert!(Job::decode(&bytes[..len]).is_err(), "accepted {len} bytes");
    }
    for i in 0..bytes.len() {
        for bit in 0..8 {
            let mut b = bytes.clone();
            b[i] ^= 1 << bit;
            assert!(Job::decode(&b).is_err(), "bit {bit} of byte {i}");
        }
    }
    // The delete journal's file isn't a job.
    let delete = crate::journal::Journal::plan(1, &["ux0:a"], vec!["ux0:a".into()]).unwrap().encode();
    assert_eq!(Job::decode(&delete).err(), Some(crate::journal::DecodeError::Format));
}

/// Where a crash test looks at the card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Then {
    /// Right after the power cut.
    Cut,
    /// The run that had power enough to finish.
    Clean,
    /// After Finish at relaunch.
    Finish,
    /// After Stop at relaunch.
    Stop,
}

/// Runs `make()`'s job with the power cut after every possible number of
/// operations, relaunches from the last journal written and finishes or
/// stops it. `check` sees the card after the cut and after the relaunch.
fn crash_everywhere(
    name: &str,
    fs0: &MemFs,
    make: impl Fn() -> Job,
    tear: bool,
    check: impl Fn(&MemFs, Then),
) -> usize {
    let mut steps = 0;
    for cut in 0.. {
        let mut fs = fs0.clone();
        fs.tear = tear;
        let mut hooks = TestHooks { power: fs.power.clone(), ..TestHooks::default() };
        fs.power.limit(Some(cut));
        let mut job = make();
        let result = run_job(&mut job, &mut fs, &mut hooks, false);
        if !fs.power.is_out() {
            assert_eq!(result, Run::Finished, "{name}: cut {cut}");
            check(&fs, Then::Clean);
            steps = cut;
            break;
        }
        fs.power.limit(None);
        check(&fs, Then::Cut);
        for then in [Then::Finish, Then::Stop] {
            let mut fs = fs.clone();
            let Some(bytes) = hooks.journal.clone() else {
                // The cut came before the first journal write: nothing
                // changed, or only what the journal names.
                continue;
            };
            let mut job = Job::decode(&bytes).unwrap_or_else(|e| panic!("{name}: cut {cut}: {e:?}"));
            job.settle(&mut fs);
            let _ = job.recovery("1 Dec, 10:00");
            let mut hooks = TestHooks::default();
            let rules = rules();
            let access = Access::new(&rules, false);
            let result = match then {
                Then::Stop => job.stop(&mut fs, &access, &mut hooks),
                _ => job.run(&mut fs, &access, &mut hooks, None),
            };
            assert_eq!(result, Run::Finished, "{name}: cut {cut}, {then:?}");
            assert!(hooks.journal.is_none());
            assert!(!fs.paths().iter().any(|p| p.ends_with(TEMP_SUFFIX)), "{name}: cut {cut}, {then:?}: temp file left");
            check(&fs, then);
        }
    }
    steps
}

/// Every original file is complete in at least one place.
fn never_neither(fs: &MemFs, originals: &BTreeMap<String, Vec<u8>>, dests: &[String]) {
    for (path, bytes) in originals {
        let at_src = fs.get(path) == Some(&Node::File(bytes.clone()));
        let name_rest = path.split_once("gamex").map(|(_, r)| r).unwrap_or("");
        let at_dst = dests.iter().any(|d| {
            let candidate = if path.contains("gamex") { format!("{d}/gamex{name_rest}") } else { format!("{d}/{}", file_name(path)) };
            fs.get(&candidate) == Some(&Node::File(bytes.clone()))
        });
        assert!(at_src || at_dst, "{path} is in neither place");
    }
}

fn originals(fs: &MemFs, paths: &[&str]) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    for root in paths {
        if let Some(Node::File(b)) = fs.get(root) {
            out.insert(root.to_string(), b.clone());
        }
        for (rel, n) in fs.below(root) {
            if let Node::File(b) = n {
                out.insert(format!("{root}/{rel}"), b);
            }
        }
    }
    out
}

#[test]
fn a_move_between_devices_survives_a_cut_at_every_step() {
    for tear in [false, true] {
        let fs0 = card();
        let roots = ["ux0:data/gamex", "ux0:video/clip.mp4", "ux0:video/clip2.mp4"];
        let orig = originals(&fs0, &roots);
        let make = || Job::new(30, Op::Move, Some("uma0:backup".into()), &sources(&roots), 0);
        let steps = crash_everywhere("move", &fs0, make, tear, |fs, then| {
            never_neither(fs, &orig, &["uma0:backup".into()]);
            match then {
                Then::Cut => {}
                Then::Clean | Then::Finish => {
                    for path in orig.keys() {
                        assert!(fs.get(path).is_none(), "{path} still at the source after {then:?}");
                    }
                    assert_eq!(snapshot(fs, "uma0:backup/gamex"), snapshot(&card(), "ux0:data/gamex"));
                }
                // Each file is in exactly one place, complete.
                Then::Stop => {
                    for (path, bytes) in &orig {
                        let at_src = fs.get(path) == Some(&Node::File(bytes.clone()));
                        let rest = path.split_once("gamex").map_or(file_name(path).to_string(), |(_, r)| format!("gamex{r}"));
                        let dst = format!("uma0:backup/{}", rest.trim_start_matches('/'));
                        let at_dst = fs.get(&dst).is_some();
                        assert!(at_src != at_dst, "{path}: at source {at_src}, at destination {at_dst}");
                    }
                }
            }
        });
        assert!(steps > 20, "{steps}");
    }
}

#[test]
fn a_copy_survives_a_cut_at_every_step() {
    let fs0 = card();
    let roots = ["ux0:data/gamex", "ux0:video/clip.mp4"];
    let make = || Job::new(31, Op::Copy, Some("uma0:".into()), &sources(&roots), 0);
    let want = snapshot(&fs0, "ux0:data/gamex");
    crash_everywhere("copy", &fs0, make, true, |fs, then| {
        assert_eq!(snapshot(fs, "ux0:data/gamex"), want, "the original changed");
        match then {
            Then::Cut => {}
            Then::Clean | Then::Finish => {
                assert_eq!(snapshot(fs, "uma0:gamex"), want);
                assert!(fs.exists("uma0:clip.mp4"));
            }
            // What was copied whole stays; nothing half done remains.
            Then::Stop => {
                if fs.exists("uma0:gamex") {
                    assert_eq!(snapshot(fs, "uma0:gamex"), want);
                }
                if let Some(n) = fs.get("uma0:clip.mp4") {
                    assert_eq!(n, &Node::File(content("ux0:video/clip.mp4", 500)));
                }
            }
        }
    });
}

#[test]
fn a_delete_survives_a_cut_at_every_step() {
    let fs0 = card();
    let make = || Job::new(32, Op::Delete, None, &sources(&["ux0:data/gamex", "ux0:video/clip.mp4"]), 0);
    crash_everywhere("delete", &fs0, make, false, |fs, then| {
        assert!(fs.exists("ux0:video/clip2.mp4"));
        assert!(fs.exists("ux0:tai/config.txt"));
        if matches!(then, Then::Clean | Then::Finish) {
            assert!(!fs.exists("ux0:data/gamex"));
            assert!(!fs.exists("ux0:video/clip.mp4"));
        }
    });
}

#[test]
fn a_move_within_a_device_survives_a_cut_at_every_step() {
    let mut fs0 = card();
    fs0.file("ux0:music/gamex", 3);
    let make = || {
        let mut j = Job::new(33, Op::Move, Some("ux0:music".into()), &sources(&["ux0:data/gamex"]), 0);
        j.items[0].choice = Some(Choice::Replace);
        j
    };
    let want = snapshot(&fs0, "ux0:data/gamex");
    crash_everywhere("rename", &fs0, make, false, |fs, then| {
        let at_src = fs.exists("ux0:data/gamex");
        let whole_at_dst = snapshot(fs, "ux0:music/gamex") == want;
        assert!(at_src || whole_at_dst);
        if matches!(then, Then::Clean | Then::Finish) {
            assert!(!at_src && whole_at_dst);
        }
    });
}

#[test]
fn recovery_screen_says_what_happened() {
    let mut fs = card();
    let mut job = Job::new(34, Op::Move, Some("uma0:backup".into()), &sources(&["ux0:video/clip.mp4", "ux0:video/clip2.mp4", "ux0:data/gamex"]), 0);
    let rules = rules();
    let access = Access::new(&rules, false);
    job.prepare(&mut fs, &access, &mut TestHooks::default());
    job.items[0].phase = Phase::Done;
    job.items[1].phase = Phase::Copied;
    let mut job = Job::decode(&job.encode()).unwrap();
    assert!(job.settle(&mut fs));
    let r = job.recovery("28 Nov, 14:05");
    assert_eq!(r.title, "A move didn't finish");
    assert_eq!(r.lead, "VitDirStat closed during a move on 28 Nov, 14:05.");
    let headings: Vec<_> = r.sections.iter().map(|s| s.heading.as_str()).collect();
    assert_eq!(headings, ["Moved", "Copied, but still on ux0 too", "Not started"]);
    assert_eq!(r.finish, "Removes the original of clip2.mp4, then moves the 1 not started.");
    assert_eq!(r.stop, "Removes the extra copy in uma0:backup and keeps what already moved.");
    assert_eq!(job.title(), "Finishing the move");
}

/// A stand-in for the archive code: writes two files per item.
struct FakeUnpacker {
    fail: bool,
}

impl Producer for FakeUnpacker {
    fn produce(&mut self, fs: &mut dyn Fs, item: &Item, into: &str, progress: &mut dyn FnMut(u64, &str)) -> Result<(), Failure> {
        fs.make_dir(&join(into, "sce_sys")).map_err(|e| Failure::fs(into, e))?;
        for (i, name) in ["eboot.bin", "sce_sys/param.sfo"].iter().enumerate() {
            if self.fail && i == 1 {
                return Err(Failure::new(&item.src, "The archive is damaged (CRC mismatch)."));
            }
            let from = item.src.clone();
            fs.copy_file(&from, &join(into, name), &mut |_| {}).map_err(|e| Failure::fs(&from, e))?;
            progress((i as u64 + 1) * 10, name);
        }
        Ok(())
    }
}

#[test]
fn extract_stages_then_places_and_clears_staging() {
    for dest in ["ux0:data", "uma0:"] {
        let mut fs = card();
        fs.file("ux0:downloads/pack.zip", 20);
        let mut job = Job::new(40, Op::Extract, Some(dest.into()), &sources(&["ux0:downloads/pack.zip"]), 0);
        assert_eq!(job.items[0].name, "pack");
        job.items[0].bytes = 20;
        let rules = rules();
        let access = Access::new(&rules, false);
        let mut hooks = TestHooks::default();
        assert_eq!(job.run(&mut fs, &access, &mut hooks, Some(&mut FakeUnpacker { fail: false })), Run::Finished);
        assert!(fs.exists(&format!("{}/sce_sys/param.sfo", join(dest, "pack"))), "{dest}");
        assert!(fs.exists(STAGING), "the staging root stays");
        assert!(!fs.exists(&job.staging()), "the job's staging is cleared");
        assert_eq!(job.summary().title, "Extracted pack");

        // A damaged archive leaves nothing behind.
        let mut job = Job::new(41, Op::Extract, Some(dest.into()), &sources(&["ux0:downloads/pack.zip"]), 0);
        job.items[0].name = "pack two".into();
        assert_eq!(job.run(&mut fs, &access, &mut hooks, Some(&mut FakeUnpacker { fail: true })), Run::Finished);
        assert_eq!(job.items[0].phase, Phase::Failed);
        assert!(!fs.exists(&join(dest, "pack two")));
        assert!(!fs.exists(&job.staging()));
    }
}

#[test]
fn extract_survives_a_cut_at_every_step() {
    let mut fs0 = card();
    fs0.file("ux0:downloads/pack.zip", 20);
    fs0.dir("uma0:pack");
    for cut in 0..60 {
        let mut fs = fs0.clone();
        let mut hooks = TestHooks { power: fs.power.clone(), ..TestHooks::default() };
        fs.power.limit(Some(cut));
        let mut job = Job::new(42, Op::Extract, Some("uma0:".into()), &sources(&["ux0:downloads/pack.zip"]), 0);
        job.items[0].name = "pack".into();
        job.items[0].choice = Some(Choice::Replace);
        let rules = rules();
        let access = Access::new(&rules, false);
        job.run(&mut fs, &access, &mut hooks, Some(&mut FakeUnpacker { fail: false }));
        let out = fs.power.is_out();
        fs.power.limit(None);
        if !out {
            assert!(fs.exists("uma0:pack/eboot.bin"));
            break;
        }
        let Some(bytes) = hooks.journal else { continue };
        for finish in [true, false] {
            let mut fs = fs.clone();
            let mut job = Job::decode(&bytes).unwrap();
            job.settle(&mut fs);
            let mut hooks = TestHooks::default();
            if finish {
                assert_eq!(job.run(&mut fs, &access, &mut hooks, Some(&mut FakeUnpacker { fail: false })), Run::Finished);
                assert!(fs.exists("uma0:pack/sce_sys/param.sfo"), "cut {cut}");
            } else {
                job.stop(&mut fs, &access, &mut hooks);
            }
            assert!(!fs.exists(&job.staging()), "cut {cut}: staging left");
        }
    }
}

/// A journal written by something else, read back as the app reads it at
/// launch.
fn forged(job: Job, fs: &mut MemFs) -> Job {
    let mut job = Job::decode(&job.encode()).unwrap();
    job.settle(fs);
    job
}

/// Finish and Stop on `job`, each on its own copy of `fs`, without Expert
/// mode. Returns both cards and summaries.
fn finish_and_stop(job: &Job, fs: &MemFs) -> Vec<(MemFs, Summary, TestHooks)> {
    let rules = rules();
    let access = Access::new(&rules, false);
    let mut out = Vec::new();
    for stop in [false, true] {
        let (mut fs, mut job) = (fs.clone(), job.clone());
        let mut hooks = TestHooks { journal: Some(job.encode()), ..TestHooks::default() };
        let r = if stop { job.stop(&mut fs, &access, &mut hooks) } else { job.run(&mut fs, &access, &mut hooks, None) };
        assert_eq!(r, Run::Finished);
        out.push((fs, job.summary(), hooks));
    }
    out
}

#[test]
fn a_forged_journal_cant_delete_or_move_a_locked_item() {
    let mut fs = card();
    fs.file("ux0:data/stuff/exploit/bootstrap.self", 3);
    let cases = [
        (Op::Delete, None, "ux0:tai", Phase::Pending),
        (Op::Delete, None, "ux0:tai", Phase::Removing),
        (Op::Delete, None, "ux0:data/VitDirStat", Phase::Removing),
        // A folder holding a locked file.
        (Op::Delete, None, "ux0:data/stuff", Phase::Pending),
        (Op::Move, Some("uma0:"), "ux0:tai", Phase::Removing),
        (Op::Move, Some("uma0:"), "ux0:tai", Phase::Copied),
        (Op::Move, Some("ux0:data"), "ux0:tai/config.txt", Phase::Renaming),
        (Op::Delete, None, "ur0:temp/x.txt", Phase::Removing),
    ];
    for (op, dest, src, phase) in cases {
        let mut job = Job::new(50, op, dest.map(str::to_string), &sources(&[src]), 0);
        job.items[0].phase = phase;
        // The journal even claims Expert mode; only Settings decides that.
        job.expert = true;
        let job = forged(job, &mut fs);
        for (after, summary, hooks) in finish_and_stop(&job, &fs) {
            assert_eq!(after.paths(), fs.paths(), "{op:?} {src} {phase:?} changed the card");
            assert!(summary.lead.starts_with("VitDirStat won't act on this journal"), "{src}: {}", summary.lead);
            assert!(hooks.journal.is_none(), "the refused journal stays");
        }
    }
}

#[test]
fn a_forged_journal_cant_reach_outside_through_a_name_or_destination() {
    let fs = card();
    let cases: [(Op, &str, &str, Phase); 5] = [
        // Stop removes a partial copy at dest/name: here that would be ux0:tai.
        (Op::Copy, "ux0:", "tai", Phase::Copying),
        (Op::Copy, "ux0:data", "../tai", Phase::Copying),
        (Op::Move, "ux0:", "tai", Phase::Clearing),
        (Op::Copy, "ux0:data/../tai", "x", Phase::Copying),
        (Op::Copy, "ur0:temp", "x.txt", Phase::Pending),
    ];
    for (op, dest, name, phase) in cases {
        let mut fs = fs.clone();
        let mut job = Job::new(51, op, Some(dest.into()), &sources(&["ux0:video/clip.mp4"]), 0);
        job.items[0].name = name.into();
        job.items[0].phase = phase;
        let job = forged(job, &mut fs);
        for (after, summary, _) in finish_and_stop(&job, &fs) {
            assert_eq!(after.paths(), fs.paths(), "{op:?} to {dest}/{name} changed the card");
            assert!(summary.lead.starts_with("VitDirStat won't act on this journal"), "{dest}/{name}: {}", summary.lead);
        }
    }
}

#[test]
fn verify_passes_a_real_interrupted_job_and_expert_mode_from_settings() {
    let mut fs = card();
    // A real move cut off after its copy, as the crash tests make them.
    let mut job = Job::new(52, Op::Move, Some("uma0:backup".into()), &sources(&["ux0:video/clip.mp4"]), 0);
    let rules = rules();
    let normal = Access::new(&rules, false);
    job.prepare(&mut fs, &normal, &mut TestHooks::default());
    fs.file("uma0:backup/clip.mp4", 500);
    job.items[0].phase = Phase::Copied;
    let mut job = forged(job, &mut fs);
    assert_eq!(job.verify(&mut fs, &normal), Ok(()));
    assert_eq!(job.run(&mut fs, &normal, &mut TestHooks::default(), None), Run::Finished);
    assert!(!fs.exists("ux0:video/clip.mp4"));

    // A locked item a person unlocked in Settings may finish.
    let mut job = Job::new(53, Op::Delete, None, &sources(&["ux0:tai/config.txt"]), 0);
    job.items[0].phase = Phase::Removing;
    let mut job = forged(job, &mut fs);
    let expert = Access::new(&rules, true);
    assert!(job.verify(&mut fs, &normal).is_err());
    assert_eq!(job.run(&mut fs, &expert, &mut TestHooks::default(), None), Run::Finished);
    assert!(!fs.exists("ux0:tai/config.txt"));
}

/// Unpacks like [`FakeUnpacker`], then the installer refuses the package.
struct RefusedInstall;

impl Producer for RefusedInstall {
    fn produce(&mut self, fs: &mut dyn Fs, item: &Item, into: &str, progress: &mut dyn FnMut(u64, &str)) -> Result<(), Failure> {
        FakeUnpacker { fail: false }.produce(fs, item, into, progress)
    }

    fn install(&mut self, _: &mut dyn Fs, item: &Item, _: &str) -> Result<(), Failure> {
        Err(Failure::new(&item.src, "The promoter refused it."))
    }
}

#[test]
fn a_failed_install_removes_only_its_staging() {
    let mut fs = card();
    fs.file("ux0:downloads/pack.vpk", 20);
    // Things named like the item, where a bare relative path could land.
    fs.file("pack", 3);
    fs.file("pack.vpk", 3);
    let before: Vec<String> = fs.paths().into_iter().filter(|p| !p.starts_with(STAGING) && *p != STAGING).collect();
    let mut job = Job::new(60, Op::Install, None, &sources(&["ux0:downloads/pack.vpk"]), 0);
    job.items[0].name = "pack".into();
    let rules = rules();
    let access = Access::new(&rules, false);
    assert_eq!(job.run(&mut fs, &access, &mut TestHooks::default(), Some(&mut RefusedInstall)), Run::Finished);
    assert_eq!(job.items[0].phase, Phase::Failed);
    assert!(!fs.exists(&job.staging()), "staging is cleared");
    let after: Vec<String> = fs.paths().into_iter().filter(|p| !p.starts_with(STAGING) && *p != STAGING).collect();
    assert_eq!(after, before, "a failed install removed something outside staging");
}

#[test]
fn removal_refuses_a_path_without_a_device() {
    let mut fs = MemFs::new(DEVICES);
    fs.file("pack", 3);
    for bad in ["pack", "", "ux0:", "ux0:data/../tai"] {
        assert!(remove_all(&mut fs, bad).is_err(), "{bad:?}");
    }
    assert!(fs.exists("pack"));
}

#[test]
fn replace_never_removes_the_source_it_holds() {
    // Copy uma0:p/x/x into uma0:p, where uma0:p/x is in the way.
    let mut fs = MemFs::new(DEVICES);
    fs.file("uma0:p/x/x", 40);
    let rules = rules();
    let access = Access::new(&rules, false);
    for op in [Op::Copy, Op::Move] {
        let mut fs = fs.clone();
        let mut job = Job::new(70, op, Some("uma0:p".into()), &sources(&["uma0:p/x/x"]), 0);
        let mut hooks = TestHooks::default();
        assert_eq!(job.run(&mut fs, &access, &mut hooks, None), Run::Conflict(0), "{op:?}");
        assert_eq!(job.replace_block(&mut fs, &access, 0).as_deref(), Some("It is inside the item there."), "{op:?}");
        // Replace for all can't apply here; it keeps both.
        job.resolve(0, Choice::Replace, true);
        assert_eq!(job.run(&mut fs, &access, &mut hooks, None), Run::Finished);
        assert!(fs.exists("uma0:p/x") && fs.exists("uma0:p/x (2)"), "{op:?}: {:?}", fs.paths());
        if op == Op::Copy {
            assert_eq!(fs.get("uma0:p/x/x"), Some(&Node::File(content("uma0:p/x/x", 40))));
        }
    }

    // An archive inside the folder its extract would replace.
    let mut fs = MemFs::new(DEVICES);
    fs.file("ux0:data/pack/pack.zip", 20);
    let mut job = Job::new(71, Op::Extract, Some("ux0:data".into()), &sources(&["ux0:data/pack/pack.zip"]), 0);
    assert_eq!(job.items[0].name, "pack");
    let mut hooks = TestHooks::default();
    assert_eq!(job.run(&mut fs, &access, &mut hooks, Some(&mut FakeUnpacker { fail: false })), Run::Conflict(0));
    assert!(job.replace_block(&mut fs, &access, 0).is_some());
    job.resolve(0, Choice::Replace, false);
    job.run(&mut fs, &access, &mut hooks, Some(&mut FakeUnpacker { fail: false }));
    assert!(fs.exists("ux0:data/pack/pack.zip"), "the archive went: {:?}", fs.paths());
}

#[test]
fn a_job_always_holds_ux0_for_its_journal() {
    let job = Job::new(72, Op::Copy, Some("uma0:b".into()), &sources(&["uma0:a", "UMA0:c"]), 0);
    assert_eq!(job.devices(), ["ux0", "uma0"]);
    let job = Job::new(73, Op::Delete, None, &sources(&["imc0:x"]), 0);
    assert_eq!(job.devices(), ["ux0", "imc0"]);
}

/// ux0:app with 300 installed titles of 500 files each, and a data folder
/// of 60,000 plain files: 210,000 entries, more than a real card.
fn big_card() -> MemFs {
    let mut fs = MemFs::new(DEVICES);
    for t in 0..300 {
        for f in 0..500 {
            fs.file(&format!("ux0:app/ABCD{t:05}/f{f:03}.bin"), 1);
        }
    }
    for d in 0..60 {
        for f in 0..1000 {
            fs.file(&format!("ux0:data/bigfolder/d{d:02}/f{f:04}.bin"), 1);
        }
    }
    fs
}

#[test]
fn a_locked_folder_is_settled_by_its_first_listing() {
    let mut fs = big_card();
    let rules = rules();
    let access = Access::new(&rules, false);
    fs.lists = 0;
    let d = blocked_within(&mut fs, &access, "ux0:app").expect("ux0:app holds apps");
    assert!(d.sentence().starts_with("It holds ux0:app/ABCD"), "{}", d.sentence());
    assert_eq!(fs.lists, 1, "listed {} folders to find the first app", fs.lists);

    // A big folder with nothing locked: the bounded check gives up after
    // its budget instead of reading 60,000 entries.
    fs.lists = 0;
    assert_eq!(blocked_within_quick(&mut fs, &access, "ux0:data/bigfolder", 256), Quick::Unsure);
    assert!(fs.lists <= 2, "listed {} folders for 256 entries", fs.lists);
    // A small one is cleared outright.
    fs.file("ux0:data/small/a.bin", 1);
    assert_eq!(blocked_within_quick(&mut fs, &access, "ux0:data/small", 256), Quick::Clear);
}

#[test]
fn rename_runs_as_a_job_with_the_full_check() {
    let mut fs = big_card();
    fs.file("ux0:data/bigfolder/deep/exploit/bootstrap.self", 3);
    fs.file("ux0:data/plain/a.bin", 1);
    fs.file("ux0:data/other", 1);
    let rules = rules();
    let access = Access::new(&rules, false);
    let rename = |fs: &mut MemFs, src: &str, name: &str| {
        let mut job = Job::new(80, Op::Rename, parent(src).map(str::to_string), &sources(&[src]), 0);
        job.items[0].name = name.into();
        assert_eq!(job.run(fs, &access, &mut TestHooks::default(), None), Run::Finished);
        job
    };
    // Locked inside, past what the frame's quick check looks at.
    assert_eq!(blocked_within_quick(&mut fs, &access, "ux0:data/bigfolder", 256), Quick::Unsure);
    let job = rename(&mut fs, "ux0:data/bigfolder", "renamed");
    assert_eq!(job.items[0].phase, Phase::Failed);
    assert!(job.items[0].failure.as_ref().unwrap().reason.starts_with("It holds ux0:data/bigfolder/deep/exploit/bootstrap.self"));
    assert!(fs.exists("ux0:data/bigfolder"));
    fs.lists = 0;
    let job = rename(&mut fs, "ux0:app", "apps");
    assert_eq!(job.items[0].phase, Phase::Failed);
    assert!(fs.lists <= 2, "the job's own check listed {} folders", fs.lists);
    assert!(fs.exists("ux0:app/ABCD00000/f000.bin"));
    // A plain folder renames; so does a change of case alone.
    let job = rename(&mut fs, "ux0:data/plain", "Plain Files");
    assert_eq!(job.items[0].phase, Phase::Done);
    assert!(fs.exists("ux0:data/Plain Files/a.bin") && !fs.exists("ux0:data/plain"));
    rename(&mut fs, "ux0:data/Plain Files", "PLAIN FILES");
    assert!(fs.paths().contains(&"ux0:data/PLAIN FILES/a.bin".to_string()), "{:?}", fs.paths().iter().filter(|p| p.contains("lain")).collect::<Vec<_>>());
    // A name taken since the dialog checked fails, and nothing moves.
    let job = rename(&mut fs, "ux0:data/PLAIN FILES", "other");
    assert_eq!(job.items[0].phase, Phase::Failed);
    assert!(fs.exists("ux0:data/other") && fs.exists("ux0:data/PLAIN FILES/a.bin"));
    // A name that isn't plain, or a folder other than its own, is refused.
    assert_eq!(rename(&mut fs, "ux0:data/other", "../tai").items[0].phase, Phase::Failed);
    let mut job = Job::new(81, Op::Rename, Some("ux0:video".into()), &sources(&["ux0:data/other"]), 0);
    job.items[0].name = "moved".into();
    job.run(&mut fs, &access, &mut TestHooks::default(), None);
    assert_eq!(job.items[0].phase, Phase::Failed);
    assert!(fs.exists("ux0:data/other"));
    assert_eq!(rename(&mut fs, "ux0:data/other", "named").summary().title, "Renamed named");
}

#[test]
fn deleting_a_folder_of_apps_fails_on_its_first_listing() {
    // Run 8: a Delete of ux0:app walked every app before failing on the
    // lock, about 14 s on a full card.
    let mut fs = big_card();
    let rules = rules();
    let access = Access::new(&rules, false);
    let mut job = Job::new(82, Op::Delete, None, &sources(&["ux0:app"]), 0);
    fs.lists = 0;
    assert_eq!(job.run(&mut fs, &access, &mut TestHooks::default(), None), Run::Finished);
    assert_eq!(job.items[0].phase, Phase::Failed);
    assert!(fs.lists <= 2, "the job's check listed {} folders", fs.lists);
    assert_eq!(job.progress.done_files, 0);
    assert!(fs.exists("ux0:app/ABCD00000/f000.bin"));
}

/// The scan's tree of `fs`'s device `dev`, as the scanner leaves it: every
/// folder read, sizes and counts summed upward.
fn scan_of(fs: &MemFs, dev: &str) -> crate::Tree {
    let mut tree = crate::Tree::new(dev, 0);
    let mut ids: BTreeMap<String, crate::NodeId> = BTreeMap::new();
    for (rest, node) in fs.below(dev) {
        let (folder, name) = match rest.rsplit_once('/') {
            Some((f, n)) => (Some(f.to_string()), n.to_string()),
            None => (None, rest.clone()),
        };
        let at = folder.map_or(tree.root(), |f| ids[&f.to_lowercase()]);
        let id = match node {
            Node::Dir => tree.add_dir(at, &name),
            Node::File(b) => tree.add_file(at, &name, b.len() as u64),
        };
        ids.insert(rest.to_lowercase(), id);
    }
    for id in 0..tree.len() as crate::NodeId {
        if tree.node(id).is_dir() {
            tree.node_mut(id).flags |= crate::tree::flags::SCANNED;
        }
    }
    tree
}

fn delete_with_scan(fs: &MemFs, src: &str) -> Job {
    let mut job = Job::new(90, Op::Delete, None, &sources(&[src]), 0);
    let tree = scan_of(fs, &format!("{}:", device(src)));
    job.items[0].scanned = Some(tree.subtree(tree.find(src).unwrap()));
    job
}

#[test]
fn subtree_keeps_paths_sizes_and_order() {
    let fs = card();
    let tree = scan_of(&fs, "ux0:");
    let id = tree.find("ux0:data/gamex").unwrap();
    let sub = tree.subtree(id);
    assert_eq!(sub.name(sub.root()), "ux0:data/gamex");
    assert_eq!((sub.node(0).size, sub.node(0).files), (tree.node(id).size, tree.node(id).files));
    let names = |t: &crate::Tree, at: crate::NodeId| t.children(at).map(|c| t.name(c).to_string()).collect::<Vec<_>>();
    assert_eq!(names(&sub, 0), names(&tree, id));
    let level1 = sub.find("ux0:data/gamex/level1").unwrap();
    assert_eq!(sub.path(sub.children(level1).next().unwrap()), tree.path(tree.children(tree.find("ux0:data/gamex/level1").unwrap()).next().unwrap()));
    assert_eq!(sub.len(), fs.below("ux0:data/gamex").len() + 1);
}

#[test]
fn a_big_delete_prepares_from_the_scan_without_reading_the_card() {
    // Run 12: a 62,215-file folder sat at 0 for 50 s while the job's check
    // read every folder on the card.
    let mut fs = big_card();
    let rules = rules();
    let access = Access::new(&rules, false);
    let mut job = delete_with_scan(&fs, "ux0:data/bigfolder");
    let (bytes, files, _) = measure(&mut fs, "ux0:data/bigfolder").unwrap();
    assert!(files >= 60_000, "{files} files");
    fs.lists = 0;
    let started = std::time::Instant::now();
    let mut hooks = TestHooks::default();
    job.prepare(&mut fs, &access, &mut hooks);
    let took = started.elapsed();
    assert_eq!(fs.lists, 0, "the check listed {} folders on the card", fs.lists);
    assert_eq!((job.items[0].bytes, job.items[0].files), (bytes, files));
    assert_eq!((job.progress.total_bytes, job.progress.total_files), (bytes, files));
    assert_eq!(job.items[0].phase, Phase::Pending);
    assert!(job.items[0].scanned.is_none(), "the copy stays in memory after the check");
    // The work, not the clock: no folder listed on the card above, one
    // stat of the source, and one pass over the scan's copy, which reports
    // once every 1,024 entries.
    let entries = files + 61;
    assert!(hooks.shares.len() as u64 >= entries / 1024, "{} progress reports", hooks.shares.len());
    assert!(hooks.shares.len() as u64 <= entries / 1024 + 4, "{} progress reports for one pass", hooks.shares.len());
    // A release build is fast enough to time on any host.
    if !cfg!(debug_assertions) {
        assert!(took < std::time::Duration::from_secs(3), "the check took {took:?}");
    }
}

#[test]
fn a_lock_deep_inside_is_found_in_the_scan() {
    let mut fs = big_card();
    fs.file("ux0:data/bigfolder/deep/exploit/bootstrap.self", 3);
    let rules = rules();
    let access = Access::new(&rules, false);
    let mut job = delete_with_scan(&fs, "ux0:data/bigfolder");
    fs.lists = 0;
    assert_eq!(job.run(&mut fs, &access, &mut TestHooks::default(), None), Run::Finished);
    assert_eq!(job.items[0].phase, Phase::Failed);
    assert!(job.items[0].failure.as_ref().unwrap().reason.starts_with("It holds ux0:data/bigfolder/deep/exploit/bootstrap.self"), "{:?}", job.items[0].failure);
    assert_eq!(fs.lists, 0, "the check listed {} folders on the card", fs.lists);
    assert!(fs.exists("ux0:data/bigfolder/deep/exploit/bootstrap.self"));
}

#[test]
fn a_scan_with_an_unread_folder_falls_back_to_the_card() {
    let mut fs = card();
    let rules = rules();
    let access = Access::new(&rules, false);
    let mut job = delete_with_scan(&fs, "ux0:data/gamex");
    let sub = job.items[0].scanned.as_mut().unwrap();
    let level0 = sub.find("ux0:data/gamex/level0").unwrap();
    sub.node_mut(level0).flags |= crate::tree::flags::UNREADABLE;
    fs.lists = 0;
    let mut hooks = TestHooks::default();
    job.prepare(&mut fs, &access, &mut hooks);
    assert!(fs.lists > 0, "the card wasn't read");
    assert_eq!(job.items[0].files, 13);
    assert_eq!(job.items[0].phase, Phase::Pending);
}

#[test]
fn the_card_walk_says_how_far_it_has_got() {
    // Without a scan, the check reads the card and reports every 1,024
    // files, so the progress modal never sits at 0 with no word.
    let mut fs = big_card();
    let rules = rules();
    let access = Access::new(&rules, false);
    let mut job = Job::new(91, Op::Delete, None, &sources(&["ux0:data/bigfolder"]), 0);
    let mut hooks = TestHooks::default();
    job.prepare(&mut fs, &access, &mut hooks);
    assert!(hooks.shares.len() >= 58, "{} progress reports for 60,000 files", hooks.shares.len());
    assert!(hooks.last.current.is_empty() || hooks.last.current.starts_with("Checking"), "{:?}", hooks.last.current);
}
