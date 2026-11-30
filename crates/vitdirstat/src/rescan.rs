//! Rescanning after a file operation: which folders a finished job
//! touched, and folding a fresh scan of each into the device's tree, so a
//! copy into one folder doesn't scan the whole card again.

use vitdirstat_core::fileop::{Job, Op, Phase, STAGING, device, is_inside, parent};
use vitdirstat_core::{DirSource, Metric, NodeId, Rules, Tree, Walker};

/// Whether a job changed anything on the card. A dry run never does, nor
/// does a job whose items all failed their checks or were skipped before
/// any byte moved, such as a Delete refused by a lock.
pub fn changed(job: &Job, dry: bool) -> bool {
    if dry {
        return false;
    }
    job.items.iter().any(|it| it.phase == Phase::Done || it.replaced || it.partial)
        || job.progress.done_files > 0
        || job.progress.done_bytes > 0
}

/// The folders a job changed, to scan again: the destination, the parents
/// of sources it removes or renames, and the staging area for extract and
/// install. Empty when it changed nothing.
pub fn folders(job: &Job, dry: bool) -> Vec<String> {
    if !changed(job, dry) {
        return Vec::new();
    }
    let mut out = Vec::new();
    if job.op.changes_source() {
        out.extend(job.items.iter().filter_map(|it| parent(&it.src)).map(str::to_string));
    }
    if job.op.has_dest() {
        out.extend(job.dest.clone());
    }
    match job.op {
        Op::Extract => out.extend(parent(STAGING).map(str::to_string)),
        Op::Install => {
            out.push("ux0:app".into());
            out.extend(parent(STAGING).map(str::to_string));
        }
        _ => {}
    }
    tidy(out)
}

/// One entry per folder, leaving out any inside another on the list.
pub fn tidy(mut folders: Vec<String>) -> Vec<String> {
    folders.sort_by_key(|f| f.len());
    let mut out: Vec<String> = Vec::new();
    for f in folders {
        if !out.iter().any(|o| is_inside(&f, o)) {
            out.push(f);
        }
    }
    out
}

/// The devices of `folders`, such as `ux0`, once each.
pub fn devices(folders: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for f in folders {
        let d = device(f).to_string();
        if !out.iter().any(|o| o.eq_ignore_ascii_case(&d)) {
            out.push(d);
        }
    }
    out
}

/// Scans `folder` again through `src` and folds the result into `tree`.
/// A folder the tree doesn't have yet, such as one an extract made, is
/// scanned from its nearest ancestor that it does have. Returns the new
/// tree and the old-to-new id map from [`Tree::graft`], or `None` when the
/// folder isn't on this tree's device.
pub fn rescan<S: DirSource>(tree: &Tree, folder: &str, src: &mut S, rules: &Rules) -> Option<(Tree, Vec<NodeId>)> {
    let mut at = folder.to_string();
    let dir = loop {
        if let Some(id) = tree.find(&at) {
            break id;
        }
        at = parent(&at)?.to_string();
    };
    let path = tree.path(dir);
    let mut sub = Tree::new(&path, tree.cluster());
    Walker::new(&sub).run(src, &mut sub, Some(rules));
    sub.sort_children(Metric::Allocated);
    Some(tree.graft(dir, &sub))
}

#[cfg(test)]
mod tests {
    use super::*;
    use vitdirstat_core::source::MemSource;

    fn sources(paths: &[&str]) -> Vec<String> {
        paths.iter().map(|p| p.to_string()).collect()
    }

    fn ended(op: Op, dest: Option<&str>, src: &[&str], phase: Phase) -> Job {
        let mut job = Job::new(1, op, dest.map(String::from), &sources(src), 0);
        for it in &mut job.items {
            it.phase = phase;
        }
        job
    }

    #[test]
    fn a_job_that_changed_nothing_rescans_nothing() {
        // The run that started a 233 s rescan: a Delete of ux0:app refused.
        let refused = ended(Op::Delete, None, &["ux0:app"], Phase::Failed);
        assert!(folders(&refused, false).is_empty());
        let stopped = ended(Op::Copy, Some("uma0:backup"), &["ux0:data/gamex"], Phase::Pending);
        assert!(folders(&stopped, false).is_empty());
        let skipped = ended(Op::Move, Some("uma0:"), &["ux0:data/gamex"], Phase::Skipped);
        assert!(folders(&skipped, false).is_empty());
        let rehearsed = ended(Op::Delete, None, &["ux0:data/gamex"], Phase::Done);
        assert!(folders(&rehearsed, true).is_empty(), "a dry run rescanned");
    }

    #[test]
    fn a_failed_item_that_moved_bytes_still_counts() {
        let mut job = ended(Op::Delete, None, &["ux0:data/gamex"], Phase::Failed);
        job.progress.done_files = 3;
        assert_eq!(folders(&job, false), vec!["ux0:data".to_string()]);
    }

    #[test]
    fn a_copy_rescans_only_its_destination() {
        let job = ended(Op::Copy, Some("uma0:backup"), &["ux0:data/gamex", "ux0:video/clip.mp4"], Phase::Done);
        assert_eq!(folders(&job, false), vec!["uma0:backup".to_string()]);
        assert_eq!(devices(&folders(&job, false)), vec!["uma0".to_string()]);
    }

    #[test]
    fn a_move_rescans_its_destination_and_its_sources_parents() {
        let job = ended(Op::Move, Some("uma0:backup"), &["ux0:data/gamex", "ux0:data/gamey", "ux0:video/clip.mp4"], Phase::Done);
        assert_eq!(folders(&job, false), vec!["ux0:data".to_string(), "ux0:video".to_string(), "uma0:backup".to_string()]);
        let delete = ended(Op::Delete, None, &["ux0:data/gamex/a.bin", "ux0:data/gamex/sub/b.bin"], Phase::Done);
        assert_eq!(folders(&delete, false), vec!["ux0:data/gamex".to_string()], "the inner folder is covered by the outer");
        let rename = ended(Op::Rename, Some("ux0:data"), &["ux0:data/gamex"], Phase::Done);
        assert_eq!(folders(&rename, false), vec!["ux0:data".to_string()]);
    }

    #[test]
    fn extract_and_install_include_staging() {
        let extract = ended(Op::Extract, Some("ux0:data/stuff"), &["ux0:downloads/pack.zip"], Phase::Done);
        assert_eq!(folders(&extract, false), vec!["ux0:data/stuff".to_string(), "ux0:data/VitDirStat".to_string()]);
        let install = ended(Op::Install, None, &["ux0:downloads/app.vpk"], Phase::Done);
        assert_eq!(folders(&install, false), vec!["ux0:app".to_string(), "ux0:data/VitDirStat".to_string()]);
    }

    /// Counts the folders a rescan reads.
    struct Counting<'a>(&'a mut MemSource, Vec<String>);

    impl DirSource for Counting<'_> {
        type Error = <MemSource as DirSource>::Error;
        fn read_dir(&mut self, path: &str, out: &mut Vec<vitdirstat_core::Entry>) -> Result<(), Self::Error> {
            self.1.push(path.to_string());
            self.0.read_dir(path, out)
        }
    }

    fn scanned(src: &mut MemSource) -> Tree {
        let mut tree = Tree::new("ux0:", 4096);
        Walker::new(&tree).run(src, &mut tree, Some(&Rules::builtin()));
        tree.sort_children(Metric::Allocated);
        tree
    }

    #[test]
    fn a_copy_into_one_folder_reads_only_that_folder() {
        let mut card = MemSource::default();
        card.file("ux0:data/gamex/a.bin", 10_000).file("ux0:video/clip.mp4", 50_000).dir("ux0:data/backup");
        for n in 0..50 {
            card.file(&format!("ux0:music/album/track{n}.mp3"), 4_000_000);
        }
        let tree = scanned(&mut card);
        let before_total = tree.node(tree.root()).size;
        // The copy lands.
        card.file("ux0:data/backup/a.bin", 10_000);
        let job = ended(Op::Copy, Some("ux0:data/backup"), &["ux0:data/gamex/a.bin"], Phase::Done);
        let folders = folders(&job, false);
        let mut counting = Counting(&mut card, Vec::new());
        let mut tree = tree;
        for f in &folders {
            let (next, _) = rescan(&tree, f, &mut counting, &Rules::builtin()).unwrap();
            tree = next;
        }
        assert_eq!(counting.1, vec!["ux0:data/backup".to_string()], "read more than the destination");
        assert!(tree.find("ux0:data/backup/a.bin").is_some());
        assert_eq!(tree.node(tree.root()).size, before_total + 10_000);
        assert_eq!(tree.find("ux0:music/album").map(|a| tree.node(a).files), Some(50));
    }

    #[test]
    fn a_new_folder_is_scanned_from_its_nearest_known_parent() {
        let mut card = MemSource::default();
        card.file("ux0:data/gamex/a.bin", 1);
        let tree = scanned(&mut card);
        card.file("ux0:data/fresh/inner/b.bin", 7);
        let mut counting = Counting(&mut card, Vec::new());
        let (tree, map) = rescan(&tree, "ux0:data/fresh/inner", &mut counting, &Rules::builtin()).unwrap();
        assert_eq!(counting.1[0], "ux0:data");
        assert!(tree.find("ux0:data/fresh/inner/b.bin").is_some());
        assert!(map.iter().any(|&n| n != vitdirstat_core::tree::NO_NODE));
        assert!(rescan(&tree, "uma0:x", &mut Counting(&mut card, Vec::new()), &Rules::builtin()).is_none());
    }
}
