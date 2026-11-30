//! Ownership after a scan. A scan classifies each path from its name
//! alone, which can't tell who owns a folder: whether an `app/<TID>` is an
//! Adrenaline bubble or a port, or which title a `ux0:data/<folder>`
//! belongs to. This pass reads each installed title's `param.sfo` through
//! a callback (so this crate still does no I/O), builds the title table,
//! and works out the classes that follow from ownership.

use crate::owner::{AppSignals, Title, TitleTable, attribute, kind_of};
use crate::owner::OwnerKind;
use crate::rules::{Category, Classification, Rules, Subject};
use crate::sfo::Sfo;
use crate::tree::{Metric, NodeId, NodeKind, Tree};

/// A data folder this big, and bigger than its title's app folder, makes
/// a homebrew title a port: ports ship a small eboot and load gigabytes of
/// game data from `ux0:data`.
const PORT_DATA_BYTES: u64 = 64 << 20;
/// Name matches below this confidence don't move data to a title.
const MIN_CONFIDENCE: u8 = 50;
/// The rule for `ux0:data` folders nothing else claims. Data under it
/// that turns out to belong to a title takes the title's class instead.
const UNOWNED_DATA_RULE: &str = "data-unowned";

/// The device roots of `tree`: the root itself, or each device under the
/// combined tree's nameless root.
fn device_roots(tree: &Tree) -> Vec<NodeId> {
    if tree.name(tree.root()).is_empty() { tree.children(tree.root()).collect() } else { vec![tree.root()] }
}

fn child(tree: &Tree, id: NodeId, name: &str) -> Option<NodeId> {
    tree.children(id).find(|&c| tree.name(c).eq_ignore_ascii_case(name))
}

/// Whether a file named `name` lies within `depth` levels below `id`.
fn holds(tree: &Tree, id: NodeId, name: &str, depth: u8) -> bool {
    tree.children(id).any(|c| {
        tree.name(c).eq_ignore_ascii_case(name) || (depth > 1 && tree.node(c).is_dir() && holds(tree, c, name, depth - 1))
    })
}

/// Every title installed under `<device>:app`, from its `param.sfo` and
/// what the tree shows: menucolor.bin for a bubble, `sce_pfs` or a licence
/// for retail, an all-zero `work.bin` for homebrew. `read` returns a
/// file's bytes, or `None` when it can't be read.
pub fn read_titles(tree: &Tree, read: &mut dyn FnMut(&str) -> Option<Vec<u8>>) -> TitleTable {
    let mut table = TitleTable::default();
    for dev in device_roots(tree) {
        let Some(app) = child(tree, dev, "app") else { continue };
        let licences = child(tree, dev, "license").and_then(|l| child(tree, l, "app"));
        for folder in tree.children(app).filter(|&c| tree.node(c).is_dir()).collect::<Vec<_>>() {
            let id = tree.name(folder).to_string();
            let path = tree.path(folder);
            let signals = AppSignals {
                has_menucolor: holds(tree, folder, "menucolor.bin", 3),
                has_sce_pfs: child(tree, folder, "sce_pfs").is_some(),
                has_licence: licences.is_some_and(|l| child(tree, l, &id).is_some()),
                zero_work_bin: read(&format!("{path}/sce_sys/package/work.bin"))
                    .is_some_and(|b| !b.is_empty() && b.iter().all(|&x| x == 0)),
            };
            let sfo = read(&format!("{path}/sce_sys/param.sfo")).and_then(|b| Sfo::parse(&b).ok());
            let mut title = match sfo.as_ref().and_then(|s| Title::from_sfo(s, signals)) {
                Some(t) => t,
                None => Title {
                    id: id.clone(),
                    name: id.clone(),
                    kind: kind_of(&id, None, signals),
                    sfo_category: None,
                    save_dirs: vec![id.clone()],
                },
            };
            // Paths name the folder, so the folder's name is the key, even
            // when a homebrew param.sfo says something else.
            title.id = id;
            table.insert(title);
        }
    }
    table
}

/// The classes that change once owners are known, as (node, class) pairs:
/// everything under each `app/<TID>`, classified with the title's kind and
/// SFO category, and data under `ux0:data` that belongs to an installed
/// title, which takes that title's class.
pub fn reclassify(tree: &Tree, rules: &Rules, titles: &TitleTable, metric: Metric) -> Vec<(NodeId, u8)> {
    let mut out = Vec::new();
    // The class the scan gives data nothing more specific claims.
    let unowned_class = rules.rules().iter().find(|r| r.id == UNOWNED_DATA_RULE).and_then(|r| {
        let category = r.category?;
        Some(
            Classification {
                category,
                subtype: r.subtype,
                protection: crate::rules::Protection::Caution,
                category_rule: None,
                protection_rule: None,
            }
            .pack(),
        )
    });
    for dev in device_roots(tree) {
        let dev_name = tree.name(dev).to_string();
        // Which data folder each title owns, to tell ports apart.
        let mut owned: Vec<(NodeId, String)> = Vec::new();
        if let Some(data) = child(tree, dev, "data") {
            for folder in tree.children(data).filter(|&c| tree.node(c).is_dir()) {
                let Some(a) = attribute(&tree.path(folder), titles, rules.data_table()) else { continue };
                // A data-table row already names the category.
                if a.name.is_some() || a.confidence < MIN_CONFIDENCE {
                    continue;
                }
                if let Some(id) = a.title_id.filter(|id| titles.get(id).is_some()) {
                    owned.push((folder, id));
                }
            }
        }
        let app = child(tree, dev, "app");
        let is_port = |id: &str| -> bool {
            let Some(t) = titles.get(id) else { return false };
            if t.kind != OwnerKind::Homebrew {
                return false;
            }
            let app_bytes = app.and_then(|a| child(tree, a, id)).map_or(0, |n| tree.node(n).measure(metric));
            owned.iter().any(|(folder, owner)| {
                let bytes = tree.node(*folder).measure(metric);
                owner.eq_ignore_ascii_case(id) && bytes >= PORT_DATA_BYTES && bytes > app_bytes
            })
        };
        let title_class = |t: &Title| -> u8 {
            let path = format!("{dev_name}app/{}", t.id);
            let subject = Subject {
                path: &path,
                is_dir: true,
                title_id: Some(&t.id),
                sfo_category: t.sfo_category.as_deref(),
                owner_kind: Some(t.kind),
                has: None,
            };
            let c = rules.classify(&subject);
            if c.category == Category::Apps && is_port(&t.id) {
                return port_class();
            }
            c.pack()
        };

        if let Some(app) = app {
            for folder in tree.children(app).filter(|&c| tree.node(c).is_dir()) {
                let id = tree.name(folder).to_string();
                let title = titles.get(&id);
                let port = title.is_some_and(|t| t.kind == OwnerKind::Homebrew) && is_port(&id);
                // The scan already classified this title by its path. Only a
                // title whose own class changes once its owner is known (a
                // bubble, retail found by its signals, a port) needs its
                // files classified again; the rest is most of the card.
                let by_path = tree.node(folder).class;
                if !port && title.map_or(by_path, |t| title_class(t)) == by_path {
                    continue;
                }
                for node in subtree(tree, folder) {
                    let path = tree.path(node);
                    let base = if tree.node(node).is_dir() { node } else { tree.parent(node).unwrap_or(node) };
                    let has = |rel: &str| lookup(tree, base, rel);
                    let subject = Subject {
                        path: &path,
                        is_dir: tree.node(node).is_dir(),
                        title_id: Some(&id),
                        sfo_category: title.and_then(|t| t.sfo_category.as_deref()),
                        owner_kind: title.map(|t| t.kind),
                        has: Some(&has),
                    };
                    let c = rules.classify(&subject);
                    let class = if port && c.category == Category::Apps { port_class() } else { c.pack() };
                    if class != tree.node(node).class {
                        out.push((node, class));
                    }
                }
            }
        }

        let Some(unowned) = unowned_class else { continue };
        for (folder, id) in &owned {
            let Some(t) = titles.get(id) else { continue };
            let class = title_class(t);
            if class == unowned {
                continue;
            }
            for node in subtree(tree, *folder) {
                // Only data nothing more specific claimed, which the scan
                // gave the unowned-data class: a ROM folder or savestates
                // inside keep their own class.
                if tree.node(node).class == unowned {
                    out.push((node, class));
                }
            }
        }
    }
    out
}

/// The part of `path` that decides its owner: the device and as many names
/// as [`crate::owner::attribute`] reads for that kind of folder, such as
/// `ux0:data/<folder>`. Two paths with the same key always have the same
/// owner, so the CSV looks each key up once.
pub fn owner_key(path: &str) -> &str {
    let Some(colon) = path.find(':') else { return path };
    let (device, rest) = (&path[..colon], &path[colon + 1..]);
    let first = rest.split('/').find(|s| !s.is_empty()).unwrap_or("").to_ascii_lowercase();
    let names = if device.eq_ignore_ascii_case("grw0") {
        1
    } else {
        match first.as_str() {
            "app" | "psm" | "patch" | "addcont" | "appmeta" | "repatch" | "readdcont" | "cache" | "data" => 2,
            "license" => 3,
            "nonpdrm" | "user" | "pspemu" => 4,
            _ => 1,
        }
    };
    let mut seen = 0;
    for (i, c) in rest.char_indices() {
        if c == '/' {
            seen += 1;
            if seen == names {
                return &path[..colon + 1 + i];
            }
        }
    }
    path
}

/// `owner` with each [`owner_key`] looked up once. A card holds a hundred
/// thousand files in a few hundred folders, and a `ux0:data` folder's
/// owner is a fuzzy match against every title, so the CSV asks this.
pub fn cached_owner<'a>(owner: impl Fn(&str) -> String + 'a) -> impl FnMut(&str) -> String + 'a {
    let mut cache: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    move |path: &str| {
        let key = owner_key(path);
        if let Some(hit) = cache.get(key) {
            return hit.clone();
        }
        let name = owner(path);
        cache.insert(key.to_string(), name.clone());
        name
    }
}

/// The owner as the CSV's owner column shows it: the title's name, a
/// data-table owner, or an ISO's file name; empty when nobody owns it.
pub fn owner_name(path: &str, titles: &TitleTable, rules: &Rules) -> String {
    let Some(a) = attribute(path, titles, rules.data_table()) else { return String::new() };
    if a.confidence < MIN_CONFIDENCE {
        return String::new();
    }
    match (&a.name, &a.title_id) {
        (Some(name), _) => name.clone(),
        (None, Some(id)) => titles.get(id).map_or_else(|| id.clone(), |t| t.name.clone()),
        (None, None) => String::new(),
    }
}

fn port_class() -> u8 {
    let port = Category::Games.subtypes().iter().position(|s| *s == "port").map(|i| i as u8);
    Classification {
        category: Category::Games,
        subtype: port,
        protection: crate::rules::Protection::Caution,
        category_rule: None,
        protection_rule: None,
    }
    .pack()
}

/// `id` and everything below it.
fn subtree(tree: &Tree, id: NodeId) -> Vec<NodeId> {
    let mut out = Vec::new();
    let mut stack = vec![id];
    while let Some(n) = stack.pop() {
        if tree.node(n).kind == NodeKind::Unscanned {
            continue;
        }
        out.push(n);
        stack.extend(tree.children(n));
    }
    out
}

/// Whether `rel`, such as `sce_sys/package`, exists below `base`.
fn lookup(tree: &Tree, base: NodeId, rel: &str) -> bool {
    let mut at = base;
    for part in rel.split('/').filter(|p| !p.is_empty()) {
        match child(tree, at, part) {
            Some(c) => at = c,
            None => return false,
        }
    }
    true
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::source::{MemSource, Walker};
    use crate::sfo::{Value, build};
    use std::collections::HashMap;

    fn sfo(id: &str, name: &str, category: &str, content: &str) -> Vec<u8> {
        build(&[
            ("TITLE_ID", Value::Str(id.into())),
            ("STITLE", Value::Str(name.into())),
            ("CATEGORY", Value::Str(category.into())),
            ("CONTENT_ID", Value::Str(content.into())),
        ])
    }

    /// A card with a retail game, a homebrew tool, a homebrew port with
    /// gigabytes of data, an Adrenaline bubble and some unowned data.
    fn card() -> (Tree, HashMap<String, Vec<u8>>, Rules) {
        let mut src = MemSource::default();
        src.file("ux0:app/PCSE99901/eboot.bin", 40 << 20)
            .file("ux0:app/PCSE99901/sce_sys/param.sfo", 1024)
            .dir("ux0:app/PCSE99901/sce_pfs")
            .file("ux0:app/VITASHELL/eboot.bin", 2 << 20)
            .file("ux0:app/VITASHELL/sce_sys/param.sfo", 1024)
            .file("ux0:app/STRR00001/eboot.bin", 6 << 20)
            .file("ux0:app/STRR00001/sce_sys/param.sfo", 1024)
            .file("ux0:app/PSPEMU001/eboot.bin", 1 << 20)
            .file("ux0:app/PSPEMU001/data/menucolor.bin", 4)
            .file("ux0:data/starracer/assets/stage01.bin", 900 << 20)
            .file("ux0:data/starracer/assets/stage02.bin", 700 << 20)
            .file("ux0:data/VITASHELL/settings.txt", 2048)
            .file("ux0:data/somethingelse/blob.bin", 300 << 20);
        let mut tree = Tree::new("ux0:", 32 * 1024);
        let rules = Rules::builtin();
        Walker::new(&tree).run(&mut src, &mut tree, Some(&rules));
        let mut files = HashMap::new();
        files.insert("ux0:app/PCSE99901/sce_sys/param.sfo".to_string(), sfo("PCSE99901", "Example Retail Game", "gd", "UP0001-PCSE99901_00-0000000000000000"));
        files.insert("ux0:app/VITASHELL/sce_sys/param.sfo".to_string(), sfo("VITASHELL", "VitaShell", "gd", "HB0001-VITASHELL_00-0000000000000000"));
        files.insert("ux0:app/STRR00001/sce_sys/param.sfo".to_string(), sfo("STRR00001", "Star Racer", "gd", "HB0001-STRR00001_00-0000000000000000"));
        (tree, files, rules)
    }

    fn class_of(tree: &Tree, path: &str) -> (Category, Option<u8>) {
        let id = (0..tree.len() as NodeId).find(|&i| tree.path(i) == path).unwrap_or_else(|| panic!("no {path}"));
        Classification::unpack(tree.node(id).class)
    }

    fn apply(tree: &mut Tree, changes: &[(NodeId, u8)]) {
        for &(id, class) in changes {
            tree.node_mut(id).class = class;
        }
    }

    #[test]
    fn titles_come_from_param_sfo_and_the_tree() {
        let (tree, files, _) = card();
        let titles = read_titles(&tree, &mut |p| files.get(p).cloned());
        assert_eq!(titles.titles().len(), 4);
        assert_eq!(titles.get("PCSE99901").map(|t| t.kind), Some(OwnerKind::Retail));
        assert_eq!(titles.get("VITASHELL").map(|t| t.kind), Some(OwnerKind::Homebrew));
        assert_eq!(titles.get("PSPEMU001").map(|t| t.kind), Some(OwnerKind::Bubble));
        assert_eq!(titles.get("STRR00001").map(|t| t.name.as_str()), Some("Star Racer"));
    }

    #[test]
    fn port_data_moves_to_games_and_the_rest_stays() {
        let (mut tree, files, rules) = card();
        assert_eq!(class_of(&tree, "ux0:data/starracer/assets/stage01.bin").0, Category::Apps, "before: unowned data");
        let titles = read_titles(&tree, &mut |p| files.get(p).cloned());
        let changes = reclassify(&tree, &rules, &titles, Metric::Allocated);
        apply(&mut tree, &changes);
        let port = Category::Games.subtypes().iter().position(|s| *s == "port").map(|i| i as u8);
        // The port's data, and the port itself, read as Games › Ports.
        assert_eq!(class_of(&tree, "ux0:data/starracer/assets/stage01.bin"), (Category::Games, port));
        assert_eq!(class_of(&tree, "ux0:data/starracer"), (Category::Games, port));
        assert_eq!(class_of(&tree, "ux0:app/STRR00001/eboot.bin"), (Category::Games, port));
        // A tool with a small settings folder stays an app.
        assert_eq!(class_of(&tree, "ux0:app/VITASHELL/eboot.bin").0, Category::Apps);
        // The retail game stays a game, the bubble becomes a bubble.
        assert_eq!(class_of(&tree, "ux0:app/PCSE99901/eboot.bin").0, Category::Games);
        let bubble = Category::Apps.subtypes().iter().position(|s| *s == "bubble").map(|i| i as u8);
        assert_eq!(class_of(&tree, "ux0:app/PSPEMU001/eboot.bin"), (Category::Apps, bubble));
        // Data nobody owns stays unowned.
        let unowned = Category::Apps.subtypes().iter().position(|s| *s == "data").map(|i| i as u8);
        assert_eq!(class_of(&tree, "ux0:data/somethingelse/blob.bin"), (Category::Apps, unowned));
        // Running it again changes nothing.
        assert!(reclassify(&tree, &rules, &titles, Metric::Allocated).is_empty());
    }

    #[test]
    fn the_containers_are_mixed_not_claimed() {
        let rules = Rules::builtin();
        for path in ["ux0:app", "ux0:data"] {
            let c = rules.classify(&Subject::new(path, true));
            assert_eq!(c.category_rule, None, "{path} is claimed by a rule");
        }
        let c = rules.classify(&Subject::new("ux0:app/PCSE99901", true));
        assert!(c.category_rule.is_some());
    }

    #[test]
    fn owner_names_for_the_csv() {
        let (tree, files, rules) = card();
        let titles = read_titles(&tree, &mut |p| files.get(p).cloned());
        assert_eq!(owner_name("ux0:app/PCSE99901/eboot.bin", &titles, &rules), "Example Retail Game");
        assert_eq!(owner_name("ux0:data/starracer/assets/stage01.bin", &titles, &rules), "Star Racer");
        assert_eq!(owner_name("ux0:data/somethingelse/blob.bin", &titles, &rules), "");
        assert_eq!(owner_name("ux0:music/a.mp3", &titles, &rules), "");
    }

    /// Folder names the way ports name them, against their titles.
    #[test]
    fn ports_are_matched_by_name_or_title_id_letters() {
        let mut table = TitleTable::default();
        for (id, name) in [
            ("STRR00001", "Star Racer"),
            ("ABCD00001", "Some Other Name"),
            ("WXYZ00001", "Quiet Night"),
            ("RPGTOWN01", "Rpg Town"),
            ("PUZL00001", "Puzzle Land"),
            ("PCSE99901", "Example Retail Game"),
        ] {
            table.insert(Title {
                id: id.into(),
                name: name.into(),
                kind: OwnerKind::Homebrew,
                sfo_category: Some("gd".into()),
                save_dirs: vec![id.into()],
            });
        }
        let owner = |folder: &str| {
            crate::owner::attribute(&format!("ux0:data/{folder}"), &table, &[])
                .filter(|a| a.confidence >= MIN_CONFIDENCE)
                .and_then(|a| a.title_id)
        };
        // The name, and the name with a suffix.
        assert_eq!(owner("starracer").as_deref(), Some("STRR00001"));
        assert_eq!(owner("starracer_old_20260101").as_deref(), Some("STRR00001"));
        // A folder that starts with the title ID's letters, and one the
        // letters start with.
        assert_eq!(owner("abcd_vita").as_deref(), Some("ABCD00001"));
        assert_eq!(owner("wxy").as_deref(), Some("WXYZ00001"));
        assert_eq!(owner("rpgtown").as_deref(), Some("RPGTOWN01"));
        assert_eq!(owner("puzzleland").as_deref(), Some("PUZL00001"));
        // Retail ID letters say nothing, and unrelated folders stay unowned.
        assert_eq!(owner("pcsettings"), None);
        assert_eq!(owner("retroarch"), None);
    }

    #[test]
    fn missing_or_broken_param_sfo_still_gives_a_title() {
        let (tree, _, _) = card();
        let titles = read_titles(&tree, &mut |p| p.ends_with("param.sfo").then(|| b"not an sfo".to_vec()));
        assert_eq!(titles.get("PCSE99901").map(|t| t.kind), Some(OwnerKind::Retail), "the title ID and sce_pfs still say retail");
        assert_eq!(titles.get("VITASHELL").map(|t| t.name.as_str()), Some("VITASHELL"));
    }

    /// A made-up card shaped like a real one: many titles, and folders
    /// under ux0:data that each hold many files.
    pub(crate) fn big_card() -> (Tree, TitleTable) {
        let mut titles = TitleTable::default();
        for t in 0..300 {
            titles.insert(Title {
                id: format!("ABCD{t:05}"),
                name: format!("Made Up Game Number {t}"),
                kind: crate::owner::OwnerKind::Homebrew,
                sfo_category: None,
                save_dirs: vec![format!("ABCD{t:05}")],
            });
        }
        let mut tree = Tree::new("ux0:", 32768);
        let root = tree.root();
        let data = tree.add_dir(root, "data");
        let app = tree.add_dir(root, "app");
        for d in 0..200 {
            let folder = tree.add_dir(data, &format!("madeupgamenumber{d}"));
            let sub = tree.add_dir(folder, "assets");
            for f in 0..600 {
                tree.add_file(if f % 2 == 0 { folder } else { sub }, &format!("f{f}.bin"), f as u64);
            }
        }
        for t in 0..100 {
            let a = tree.add_dir(app, &format!("ABCD{t:05}"));
            for f in 0..60 {
                tree.add_file(a, &format!("e{f}.bin"), f as u64);
            }
        }
        (tree, titles)
    }

    #[test]
    fn owner_keys_cover_what_attribution_reads() {
        assert_eq!(owner_key("ux0:data/game/a/b/c.bin"), "ux0:data/game");
        assert_eq!(owner_key("ux0:data/game/c.bin"), "ux0:data/game");
        assert_eq!(owner_key("ux0:app/ABCD00001/eboot.bin"), "ux0:app/ABCD00001");
        assert_eq!(owner_key("ux0:license/app/ABCD00001/x.rif"), "ux0:license/app/ABCD00001");
        assert_eq!(owner_key("grw0:ABCD00001/x"), "grw0:ABCD00001");
        assert_eq!(owner_key("ux0:music/a/b.mp3"), "ux0:music");
        assert_eq!(owner_key("ux0:user/00/savedata/ABCD00001"), "ux0:user/00/savedata/ABCD00001");
        assert_eq!(owner_key("ux0:user/00/savedata/ABCD00001/x.bin"), "ux0:user/00/savedata/ABCD00001");
        assert_eq!(owner_key("ux0:pspemu/ISO/game.iso"), "ux0:pspemu/ISO/game.iso");
        assert_eq!(owner_key("ux0:x"), "ux0:x");
        assert_eq!(owner_key("nodevice"), "nodevice");
    }

    /// The cache gives every path the same owner as asking each time, and
    /// asks once per key.
    #[test]
    fn cached_owners_match_and_ask_once_per_folder() {
        let (tree, titles) = big_card();
        let rules = Rules::builtin();
        let asked = std::cell::Cell::new(0usize);
        let mut cached = cached_owner(|p: &str| {
            asked.set(asked.get() + 1);
            owner_name(p, &titles, &rules)
        });
        let mut keys = std::collections::HashSet::new();
        for id in 0..tree.len() as NodeId {
            if tree.node(id).kind != NodeKind::File {
                continue;
            }
            let path = tree.path(id);
            if id % 97 == 0 {
                assert_eq!(cached(&path), owner_name(&path, &titles, &rules), "{path}");
            } else {
                cached(&path);
            }
            keys.insert(owner_key(&path).to_string());
        }
        assert!(asked.get() <= keys.len(), "asked {} times for {} keys", asked.get(), keys.len());
        assert!(keys.len() < 1000, "{} keys for a 126k-file card", keys.len());
    }
}
