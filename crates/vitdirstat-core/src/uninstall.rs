//! The Uninstall checklist: every folder a title owns, grouped the way the
//! mockup's `openUninstall` groups them. The base app always goes; data
//! folders start ticked only on a sure match, and saves start unticked.

use crate::fileop::{Access, Denied, Fs, FsError, parent};
use crate::owner::{Attribution, Part, SURE, TitleTable, attribute};
use crate::rules::DataEntry;
use crate::tree::{Metric, NodeId, Tree};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub label: String,
    /// The folder's path, or "2 folders" for a group.
    pub detail: String,
    pub size: u64,
    pub paths: Vec<String>,
    pub checked: bool,
    /// The base app, which always goes.
    pub locked: bool,
    /// How sure a data folder's match is, out of 100.
    pub confidence: Option<u8>,
}

impl Row {
    /// The muted line under the label, as the mockup writes it.
    pub fn line(&self) -> String {
        match self.confidence {
            None => self.detail.clone(),
            Some(c) if c >= 100 => format!("{}, sure match", self.detail),
            Some(c) => format!("{}, likely match, {c}%", self.detail),
        }
    }
}

/// Whether Uninstall may remove `path`. A title's own folders are
/// Managed, which is what Uninstall is for; everything else the rules
/// refuse stays refused, such as a locked folder, read-only ur0,
/// VitDirStat's own data or a device USB mode has.
pub fn removable(access: &Access, path: &str) -> Result<(), Denied> {
    match access.change(path, true) {
        Ok(_) | Err(Denied::Managed(_)) => Ok(()),
        Err(d) => Err(d),
    }
}

/// The uninstall's last check before it removes anything, with the
/// person's Expert setting and the devices out of reach, such as one USB
/// mode has: every path must still be removable. `Err` is the modal's line.
pub fn recheck(rules: &crate::Rules, expert: bool, unavailable: Vec<(String, String)>, paths: &[String]) -> Result<(), String> {
    let mut access = Access::new(rules, expert);
    access.unavailable = unavailable;
    paths.iter().try_for_each(|p| removable(&access, p).map_err(|d| d.sentence()))
}

/// What a kept folder is called while the promoter runs.
const ASIDE: &str = ".vdst-kept";

/// The folders to set aside while the promoter runs, which removes a
/// title's saves, update and DLC along with the app: every unticked
/// folder, and any of the usual ones on the card that the last scan didn't
/// know. The promoter leaves `ux0:data` and other devices alone.
pub fn kept(fs: &mut dyn Fs, title_id: &str, ticked: &[String], unticked: &[String]) -> Vec<String> {
    let mut out: Vec<String> = unticked.to_vec();
    out.extend(["patch", "addcont", "rePatch", "reAddcont"].iter().map(|d| format!("ux0:{d}/{title_id}")));
    let mut users = Vec::new();
    let _ = fs.list("ux0:user", &mut users);
    out.extend(users.iter().map(|u| format!("ux0:user/{}/savedata/{title_id}", u.name)));
    let mut seen: Vec<String> = ticked.iter().map(|p| p.to_ascii_lowercase()).collect();
    out.retain(|p| {
        let key = p.to_ascii_lowercase();
        if !key.starts_with("ux0:") || key.starts_with("ux0:data/") || seen.contains(&key) || fs.stat(p).is_err() {
            return false;
        }
        seen.push(key);
        true
    });
    out
}

/// Renames each of `paths` so the promoter doesn't find it. On an error
/// the ones already renamed go back, and the error names the folder.
pub fn set_aside(fs: &mut dyn Fs, paths: &[String]) -> Result<(), (String, FsError)> {
    for (i, p) in paths.iter().enumerate() {
        if let Err(e) = fs.rename(p, &format!("{p}{ASIDE}")) {
            put_back(fs, &paths[..i]);
            return Err((p.clone(), e));
        }
    }
    Ok(())
}

/// Puts folders from [`set_aside`] back, after the uninstall or after a
/// crash in the middle of one. Returns those still aside.
pub fn put_back(fs: &mut dyn Fs, paths: &[String]) -> Vec<String> {
    let mut left = Vec::new();
    for p in paths {
        let aside = format!("{p}{ASIDE}");
        match fs.stat(&aside) {
            Err(e) if e.is_not_found() => continue,
            _ => {}
        }
        // Something new at the old name is never overwritten.
        if fs.stat(p).is_err() {
            if let Some(up) = parent(p) {
                if fs.stat(up).is_err() {
                    let _ = fs.make_dir(up);
                }
            }
            if fs.rename(&aside, p).is_ok() {
                continue;
            }
        }
        left.push(p.clone());
    }
    left
}

/// `rows` with every path Uninstall may not remove left out, and rows left
/// with no path dropped.
pub fn reachable(rows: Vec<Row>, access: &Access) -> Vec<Row> {
    rows.into_iter()
        .filter_map(|mut r| {
            let before = r.paths.len();
            r.paths.retain(|p| removable(access, p).is_ok());
            if r.paths.is_empty() {
                return None;
            }
            if r.paths.len() != before {
                r.detail = if r.paths.len() == 1 { r.paths[0].clone() } else { format!("{} folders", r.paths.len()) };
            }
            Some(r)
        })
        .collect()
}

const ORDER: [&str; 7] = ["Base app", "Update", "DLC", "rePatch", "reAddcont", "Data folder", "Saves"];

fn label(part: Part, path: &str) -> Option<&'static str> {
    Some(match part {
        Part::Base => "Base app",
        Part::Update => "Update",
        Part::Dlc => "DLC",
        Part::Mod if path.to_ascii_lowercase().contains("readdcont") => "reAddcont",
        Part::Mod => "rePatch",
        Part::Data => "Data folder",
        Part::Saves => "Saves",
        Part::Meta | Part::Licence | Part::Cache => return None,
    })
}

/// The checklist for `title_id`. Ownership is decided by path, so only
/// the first few levels below each device are looked at.
pub fn checklist(tree: &Tree, titles: &TitleTable, data: &[DataEntry], title_id: &str, metric: Metric) -> Vec<Row> {
    let mut found: Vec<(NodeId, Attribution)> = Vec::new();
    let roots: Vec<NodeId> =
        if tree.name(tree.root()).is_empty() { tree.children(tree.root()).collect() } else { vec![tree.root()] };
    let mut stack: Vec<(NodeId, u8)> = roots.into_iter().map(|r| (r, 0)).collect();
    while let Some((id, depth)) = stack.pop() {
        if depth > 0 {
            if let Some(a) = attribute(&tree.path(id), titles, data) {
                if a.title_id.as_deref().is_some_and(|t| t.eq_ignore_ascii_case(title_id)) {
                    found.push((id, a));
                    continue;
                }
            }
        }
        if depth < 4 && tree.node(id).is_dir() {
            stack.extend(tree.children(id).filter(|&c| tree.node(c).is_dir()).map(|c| (c, depth + 1)));
        }
    }
    let mut rows: Vec<(String, Row)> = Vec::new();
    for (id, a) in found {
        let path = tree.path(id);
        let Some(label) = label(a.part, &path) else { continue };
        let key = if a.part == Part::Data { format!("data:{path}") } else { label.to_string() };
        let size = tree.node(id).measure(metric);
        match rows.iter_mut().find(|(k, _)| *k == key) {
            Some((_, row)) => {
                row.paths.push(path);
                row.detail = format!("{} folders", row.paths.len());
                row.size += size;
            }
            None => rows.push((
                key,
                Row {
                    label: label.to_string(),
                    detail: path.clone(),
                    size,
                    paths: vec![path],
                    checked: a.part != Part::Saves && (a.part != Part::Data || a.confidence >= SURE),
                    locked: a.part == Part::Base,
                    confidence: (a.part == Part::Data).then_some(a.confidence),
                },
            )),
        }
    }
    let mut rows: Vec<Row> = rows.into_iter().map(|(_, r)| r).collect();
    rows.sort_by_key(|r| ORDER.iter().position(|l| *l == r.label));
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fileop::memfs::MemFs;
    use crate::owner::{OwnerKind, Title};

    fn tree() -> Tree {
        let mut t = Tree::new("ux0:", 0);
        let ux0 = t.root();
        let app = t.add_dir(ux0, "app");
        let base = t.add_dir(app, "PCSE00120");
        t.add_file(base, "eboot.bin", 3000);
        let other = t.add_dir(app, "VITASHELL");
        t.add_file(other, "eboot.bin", 5);
        let patch = t.add_dir(ux0, "patch");
        let up = t.add_dir(patch, "PCSE00120");
        t.add_file(up, "eboot.bin", 200);
        let rep = t.add_dir(ux0, "rePatch");
        let rp = t.add_dir(rep, "PCSE00120");
        t.add_file(rp, "mod.bin", 40);
        let user = t.add_dir(ux0, "user");
        let u0 = t.add_dir(user, "00");
        let sd = t.add_dir(u0, "savedata");
        let save = t.add_dir(sd, "PCSE00120");
        t.add_file(save, "sce_sys.bin", 7);
        t
    }

    fn table() -> TitleTable {
        let mut t = TitleTable::default();
        t.insert(Title {
            id: "PCSE00120".into(),
            name: "Persona 4 Golden".into(),
            kind: OwnerKind::Retail,
            sfo_category: Some("gd".into()),
            save_dirs: vec!["PCSE00120".into()],
        });
        t
    }

    #[test]
    fn rows_come_in_the_mockups_order_with_their_defaults() {
        let rows = checklist(&tree(), &table(), &[], "PCSE00120", Metric::Logical);
        let labels: Vec<&str> = rows.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(labels, ["Base app", "Update", "rePatch", "Saves"]);
        assert!(rows[0].locked && rows[0].checked, "the base app always goes");
        assert_eq!(rows[0].paths, ["ux0:app/PCSE00120"]);
        assert_eq!(rows[0].size, 3000);
        assert!(rows[1].checked && !rows[1].locked);
        assert!(!rows[3].checked, "saves start unticked");
        assert_eq!(rows[3].detail, "ux0:user/00/savedata/PCSE00120");
    }

    #[test]
    fn another_titles_folders_stay_out() {
        let rows = checklist(&tree(), &table(), &[], "VITASHELL", Metric::Logical);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].paths, ["ux0:app/VITASHELL"]);
    }

    #[test]
    fn paths_the_rules_refuse_stay_out_of_the_checklist() {
        let rules = crate::Rules::builtin();
        let mut access = Access::new(&rules, false);
        access.unavailable.push(("uma0".into(), "The computer has uma0.".into()));
        assert_eq!(removable(&access, "ux0:app/PCSE00120"), Ok(()), "Managed is what Uninstall is for");
        assert_eq!(removable(&access, "ux0:patch/PCSE00120"), Ok(()));
        assert_eq!(removable(&access, "ur0:user/00/savedata/PCSE00120"), Err(Denied::ReadOnly));
        assert!(removable(&access, "uma0:rePatch/PCSE00120").is_err(), "USB mode has uma0");
        assert!(removable(&access, "ux0:data/VitDirStat").is_err());
        let row = |label: &str, paths: &[&str]| Row {
            label: label.into(),
            detail: paths[0].into(),
            size: 1,
            paths: paths.iter().map(|p| p.to_string()).collect(),
            checked: true,
            locked: false,
            confidence: None,
        };
        let rows = reachable(
            vec![
                row("Base app", &["ux0:app/PCSE00120"]),
                row("rePatch", &["ux0:rePatch/PCSE00120", "uma0:rePatch/PCSE00120"]),
                row("Saves", &["ur0:user/00/savedata/PCSE00120"]),
            ],
            &access,
        );
        let labels: Vec<&str> = rows.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(labels, ["Base app", "rePatch"]);
        assert_eq!(rows[1].paths, ["ux0:rePatch/PCSE00120"]);
        assert_eq!(rows[1].detail, "ux0:rePatch/PCSE00120");
    }

    #[test]
    fn the_last_check_refuses_locked_paths_unless_expert_and_devices_out_of_reach() {
        let rules = crate::Rules::builtin();
        let paths = |p: &[&str]| p.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(recheck(&rules, false, vec![], &paths(&["ux0:patch/PCSE00120", "ux0:tai"])).is_err(), "ux0:tai is locked");
        assert!(recheck(&rules, false, vec![], &paths(&["ux0:id.dat"])).is_err());
        assert!(recheck(&rules, false, vec![], &paths(&["ux0:app/PCSE00120", "ux0:patch/PCSE00120"])).is_ok());
        assert!(recheck(&rules, true, vec![], &paths(&["ux0:tai"])).is_ok(), "Expert mode turns Locked into Caution");
        assert!(recheck(&rules, true, vec![], &paths(&["ur0:user/00/savedata/PCSE00120"])).is_err(), "ur0 stays read-only");
        let usb = vec![("uma0".to_string(), "uma0 is connected over USB.".to_string())];
        assert_eq!(recheck(&rules, true, usb, &paths(&["uma0:rePatch/PCSE00120"])), Err("uma0 is connected over USB.".into()));
    }

    #[test]
    fn a_data_folders_line_says_how_sure_the_match_is() {
        let mut r = Row {
            label: "Data folder".into(),
            detail: "ux0:data/p4g".into(),
            size: 1,
            paths: vec![],
            checked: true,
            locked: false,
            confidence: Some(100),
        };
        assert_eq!(r.line(), "ux0:data/p4g, sure match");
        r.confidence = Some(62);
        assert_eq!(r.line(), "ux0:data/p4g, likely match, 62%");
        r.confidence = None;
        assert_eq!(r.line(), "ux0:data/p4g");
    }

    fn titled() -> MemFs {
        let mut fs = MemFs::new(&["ux0:", "uma0:"]);
        fs.file("ux0:app/PCSE00120/eboot.bin", 10);
        fs.file("ux0:patch/PCSE00120/eboot.bin", 10);
        fs.file("ux0:addcont/PCSE00120/a/dlc.bin", 10);
        fs.file("ux0:user/00/savedata/PCSE00120/slot.dat", 10);
        fs.file("ux0:user/01/savedata/PCSE00120/slot.dat", 10);
        fs.file("ux0:user/00/savedata/PCSE00999/slot.dat", 10);
        fs.file("ux0:data/PCSE00120/mod.bin", 10);
        fs
    }

    fn strings(paths: &[&str]) -> Vec<String> {
        paths.iter().map(|p| p.to_string()).collect()
    }

    #[test]
    fn saves_the_scan_missed_are_kept_too() {
        let mut fs = titled();
        let kept = kept(
            &mut fs,
            "PCSE00120",
            &strings(&["ux0:patch/PCSE00120"]),
            &strings(&["ux0:user/00/savedata/PCSE00120", "ux0:data/PCSE00120", "uma0:rePatch/PCSE00120"]),
        );
        assert_eq!(kept, ["ux0:user/00/savedata/PCSE00120", "ux0:addcont/PCSE00120", "ux0:user/01/savedata/PCSE00120"]);
    }

    /// The promoter takes everything under the title's name; the kept
    /// folders come back whole, and a cut at any step loses nothing.
    #[test]
    fn kept_folders_survive_the_promoter_and_a_cut_at_any_step() {
        let keep = strings(&["ux0:user/00/savedata/PCSE00120", "ux0:addcont/PCSE00120"]);
        for cut in 0..=2 {
            let mut fs = titled();
            let before: Vec<_> = keep.iter().map(|p| fs.below(p)).collect();
            if cut == 2 {
                set_aside(&mut fs, &keep).unwrap();
                fs.nodes.retain(|k, _| !k.contains("/pcse00120/") && !k.ends_with("/pcse00120"));
            } else {
                set_aside(&mut fs, &keep[..cut]).unwrap();
            }
            assert!(put_back(&mut fs, &keep).is_empty());
            assert!(put_back(&mut fs, &keep).is_empty(), "a second try changes nothing");
            let after: Vec<_> = keep.iter().map(|p| fs.below(p)).collect();
            assert_eq!(before, after, "cut {cut}");
            assert!(!fs.paths().iter().any(|p| p.contains(ASIDE)));
        }
    }

    #[test]
    fn a_failed_set_aside_puts_the_rest_back_and_new_files_are_never_overwritten() {
        let mut fs = titled();
        let before = fs.paths();
        assert!(set_aside(&mut fs, &strings(&["ux0:patch/PCSE00120", "ux0:patch/MISSING00"])).is_err());
        assert_eq!(fs.paths(), before);
        let keep = strings(&["ux0:patch/PCSE00120"]);
        set_aside(&mut fs, &keep).unwrap();
        fs.file("ux0:patch/PCSE00120/new.bin", 5);
        assert_eq!(put_back(&mut fs, &keep), keep);
        assert!(fs.exists("ux0:patch/PCSE00120/new.bin") && fs.exists("ux0:patch/PCSE00120.vdst-kept/eboot.bin"));
    }
}
