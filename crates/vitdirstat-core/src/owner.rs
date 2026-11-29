//! Title ownership for the Library tab: which installed title a path
//! belongs to, and which part of it (base, update, DLC, saves and so on).

use crate::pattern::{IdPattern, is_title_id};
use crate::rules::DataEntry;
use crate::sfo::Sfo;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OwnerKind {
    Retail,
    Homebrew,
    Bubble,
    System,
    FirstParty,
    Psp,
    Ps1,
    /// Known from app.db or gro0 with no `ux0:app` folder.
    GameCard,
}

impl OwnerKind {
    pub fn from_key(key: &str) -> Option<OwnerKind> {
        Some(match key.to_ascii_lowercase().as_str() {
            "retail" => OwnerKind::Retail,
            "homebrew" => OwnerKind::Homebrew,
            "bubble" => OwnerKind::Bubble,
            "system" => OwnerKind::System,
            "first-party" => OwnerKind::FirstParty,
            "psp" => OwnerKind::Psp,
            "ps1" => OwnerKind::Ps1,
            "game-card" => OwnerKind::GameCard,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Part {
    Base,
    Update,
    Dlc,
    Meta,
    Mod,
    Licence,
    Saves,
    Data,
    Cache,
}

/// Facts about an `app/<TID>` folder, gathered by the scanner.
#[derive(Clone, Copy, Debug, Default)]
pub struct AppSignals {
    pub has_menucolor: bool,
    pub has_sce_pfs: bool,
    pub has_licence: bool,
    /// `sce_sys/package/work.bin` exists and is all zeros.
    pub zero_work_bin: bool,
}

/// Decides a title's kind from the most reliable signal down (research.md,
/// "Classification signals").
pub fn kind_of(title_id: &str, sfo: Option<&Sfo>, signals: AppSignals) -> OwnerKind {
    if signals.has_menucolor {
        return OwnerKind::Bubble;
    }
    if matches_any(title_id, &[r"NPXS\d{5}"]) {
        return OwnerKind::System;
    }
    if sfo.and_then(Sfo::content_id).is_some_and(|c| c.starts_with("HB0001-")) {
        return OwnerKind::Homebrew;
    }
    if signals.has_sce_pfs || signals.has_licence {
        return OwnerKind::Retail;
    }
    if signals.zero_work_bin {
        return OwnerKind::Homebrew;
    }
    if matches_any(title_id, &[r"PCSI\d{5}"]) {
        return OwnerKind::FirstParty;
    }
    if matches_any(title_id, &[r"PCS[A-H]\d{5}", r"V[CL](JS|JM|AS)\d{5}"]) {
        return OwnerKind::Retail;
    }
    if matches_any(title_id, &[r"S[CL][UEPJAK][SMDT]\d{5}", r"NP[A-Z][EFIJ]\d{5}"]) {
        return OwnerKind::Ps1;
    }
    if matches_any(title_id, &[r"U[CL][UEJAKH][SMDTB]\d{5}", r"NP[A-Z][GHXZ]\d{5}"]) {
        return OwnerKind::Psp;
    }
    OwnerKind::Homebrew
}

fn matches_any(id: &str, patterns: &[&str]) -> bool {
    patterns.iter().any(|p| IdPattern::new(p).is_ok_and(|p| p.matches(id)))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Title {
    pub id: String,
    pub name: String,
    pub kind: OwnerKind,
    pub sfo_category: Option<String>,
    /// Save folder names: `INSTALL_DIR_SAVEDATA`, its `_ADD_` variants, and
    /// the title ID.
    pub save_dirs: Vec<String>,
}

impl Title {
    pub fn from_sfo(sfo: &Sfo, signals: AppSignals) -> Option<Title> {
        let id = sfo.title_id()?.to_string();
        let mut save_dirs = vec![id.clone()];
        for (key, _) in sfo.entries() {
            if key == "INSTALL_DIR_SAVEDATA" || key.starts_with("INSTALL_DIR_SAVEDATA_ADD_") {
                if let Some(dir) = sfo.str(key).filter(|d| !d.is_empty() && !save_dirs.iter().any(|s| s == d)) {
                    save_dirs.push(dir.to_string());
                }
            }
        }
        Some(Title {
            name: sfo.title().unwrap_or(&id).to_string(),
            kind: kind_of(&id, Some(sfo), signals),
            sfo_category: sfo.category().map(str::to_string),
            save_dirs,
            id,
        })
    }
}

#[derive(Clone, Debug, Default)]
pub struct TitleTable {
    titles: Vec<Title>,
}

impl TitleTable {
    /// Adds a title, or fills in a known one. A title seen on several
    /// devices stays one entry.
    pub fn insert(&mut self, title: Title) {
        match self.titles.iter_mut().find(|t| t.id.eq_ignore_ascii_case(&title.id)) {
            Some(known) => {
                for dir in title.save_dirs {
                    if !known.save_dirs.contains(&dir) {
                        known.save_dirs.push(dir);
                    }
                }
                if known.name == known.id {
                    known.name = title.name;
                }
            }
            None => self.titles.push(title),
        }
    }

    pub fn get(&self, id: &str) -> Option<&Title> {
        self.titles.iter().find(|t| t.id.eq_ignore_ascii_case(id))
    }

    pub fn titles(&self) -> &[Title] {
        &self.titles
    }

    fn by_save_dir(&self, dir: &str) -> Option<&Title> {
        self.titles.iter().find(|t| t.save_dirs.iter().any(|d| d.eq_ignore_ascii_case(dir)))
    }
}

/// A data-folder match at or above this confidence starts ticked in the
/// uninstall checklist.
pub const SURE: u8 = 80;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attribution {
    /// The owning title's ID, when there is one.
    pub title_id: Option<String>,
    /// A display name when the owner has no title ID, such as a data-table
    /// owner or an ISO's file name.
    pub name: Option<String>,
    pub part: Part,
    /// 100 for a path or table match, lower for a name guess.
    pub confidence: u8,
    /// A save, update or DLC whose title isn't installed anywhere.
    pub orphan: bool,
}

impl Attribution {
    fn title(id: &str, part: Part, table: &TitleTable) -> Attribution {
        Attribution {
            title_id: Some(id.to_string()),
            name: None,
            part,
            confidence: 100,
            orphan: part != Part::Base && table.get(id).is_none(),
        }
    }

    fn unowned(part: Part) -> Attribution {
        Attribution { title_id: None, name: None, part, confidence: 0, orphan: false }
    }
}

/// Which title a path belongs to. `None` means the path isn't part of any
/// title's storage (media, cruft, plugins and so on).
pub fn attribute(path: &str, table: &TitleTable, data: &[DataEntry]) -> Option<Attribution> {
    let (device, rest) = path.split_once(':')?;
    let segs: Vec<&str> = rest.split('/').filter(|s| !s.is_empty()).collect();
    let seg = |i: usize| segs.get(i).copied();
    let is = |i: usize, name: &str| seg(i).is_some_and(|s| s.eq_ignore_ascii_case(name));

    if device.eq_ignore_ascii_case("grw0") && seg(0).is_some_and(is_title_id) {
        return Some(Attribution::title(seg(0)?, Part::Data, table));
    }
    let titled = |part: Part| seg(1).map(|id| Attribution::title(id, part, table));
    match seg(0)?.to_ascii_lowercase().as_str() {
        "app" => titled(Part::Base),
        "psm" => titled(Part::Base),
        "patch" => titled(Part::Update),
        "addcont" => titled(Part::Dlc),
        "appmeta" => titled(Part::Meta),
        "repatch" | "readdcont" => titled(Part::Mod),
        "cache" => titled(Part::Cache),
        "license" => seg(2).map(|id| Attribution::title(id, Part::Licence, table)),
        "nonpdrm" if is(1, "license") => seg(3).map(|id| Attribution::title(id, Part::Licence, table)),
        "user" if is(2, "savedata") => {
            let dir = seg(3)?;
            Some(match table.by_save_dir(dir) {
                Some(t) => Attribution::title(&t.id, Part::Saves, table),
                None => Attribution { orphan: true, ..Attribution::unowned(Part::Saves) },
            })
        }
        "pspemu" if is(1, "PSP") && is(2, "SAVEDATA") => {
            let dir = seg(3)?;
            let id = dir.get(..9).filter(|id| is_title_id(id));
            Some(match id {
                Some(id) => Attribution { orphan: table.get(id).is_none(), ..Attribution::title(id, Part::Saves, table) },
                None => Attribution { orphan: true, ..Attribution::unowned(Part::Saves) },
            })
        }
        "pspemu" if is(1, "PSP") && is(2, "GAME") => seg(3).map(|id| Attribution::title(id, Part::Base, table)),
        "pspemu" if is(1, "ISO") => {
            let file = seg(2)?;
            let stem = file.rsplit_once('.').map_or(file, |(s, _)| s);
            Some(Attribution { name: Some(stem.to_string()), confidence: 100, ..Attribution::unowned(Part::Base) })
        }
        "data" => Some(attribute_data(seg(1)?, table, data)),
        _ => None,
    }
}

/// `ux0:data/<folder>`: the editable table first, then a folder named after
/// an installed title ID, then a guess on title names.
fn attribute_data(folder: &str, table: &TitleTable, data: &[DataEntry]) -> Attribution {
    if let Some(e) = data.iter().find(|e| e.folder.eq_ignore_ascii_case(folder)) {
        return Attribution {
            title_id: e.title_id.clone(),
            name: Some(e.owner.clone()),
            part: Part::Data,
            confidence: 100,
            orphan: false,
        };
    }
    if let Some(t) = table.get(folder) {
        return Attribution::title(&t.id, Part::Data, table);
    }
    let f = normalise(folder);
    let best = table.titles().iter().filter_map(|t| Some((data_score(&f, t)?, t))).max_by_key(|(score, _)| *score);
    match best {
        Some((score, t)) => Attribution { confidence: score, ..Attribution::title(&t.id, Part::Data, table) },
        None => Attribution::unowned(Part::Data),
    }
}

/// How sure a match between a normalised `ux0:data` folder name and a title
/// is, or `None` for no match. Ports name their folders after the game
/// (`starfox`, `starfox_old_20260101`) or after their title ID's letters
/// (`abcd_vita` for ABCD00001), so both count.
fn data_score(f: &str, t: &Title) -> Option<u8> {
    let n = normalise(&t.name);
    let mut score = None;
    if n.len() >= 4 && f == n {
        score = Some(100);
    } else if n.len() >= 4 && f.starts_with(n.as_str()) {
        // The game's name with a suffix: a version, a date or "-iso".
        score = Some(90);
    } else {
        let (short, long) = if f.len() <= n.len() { (f, n.as_str()) } else { (n.as_str(), f) };
        if short.len() >= 3 && long.contains(short) {
            score = Some((short.len() * 95 / long.len()) as u8);
        }
    }
    // The letters a homebrew title ID starts with, such as "abcd".
    let letters: String = t.id.chars().take_while(|c| c.is_ascii_alphabetic()).flat_map(char::to_lowercase).collect();
    if letters.len() >= 3 && !is_retail_prefix(&letters) {
        let by_id = if f.starts_with(letters.as_str()) {
            Some(85)
        } else if f.len() >= 3 && letters.starts_with(f) {
            Some(70)
        } else {
            None
        };
        score = score.max(by_id);
    }
    score
}

/// Retail and system title ID letters, which say nothing about a folder.
fn is_retail_prefix(letters: &str) -> bool {
    ["pcs", "npx", "vcjs", "vljs", "vcas", "vlas"].iter().any(|p| letters.starts_with(p))
}

fn normalise(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::Rules;
    use crate::sfo::{Value, build};

    fn title(id: &str, name: &str, save: Option<&str>) -> Title {
        let mut entries = vec![("TITLE_ID", Value::Str(id.into())), ("STITLE", Value::Str(name.into()))];
        if let Some(s) = save {
            entries.push(("INSTALL_DIR_SAVEDATA", Value::Str(s.into())));
        }
        Title::from_sfo(&Sfo::parse(&build(&entries)).unwrap(), AppSignals::default()).unwrap()
    }

    fn table() -> TitleTable {
        let mut t = TitleTable::default();
        t.insert(title("PCSE00001", "Uncharted: Golden Abyss", None));
        t.insert(title("PCSB00245", "Persona 4 Golden", Some("PCSB00245")));
        t.insert(title("PCSE00002", "Gravity Rush DLC Pack", Some("PCSE00001")));
        t.insert(title("VITASHELL", "VitaShell", None));
        t
    }

    fn at(path: &str) -> Attribution {
        attribute(path, &table(), Rules::builtin().data_table()).unwrap()
    }

    #[test]
    fn title_folders_map_to_their_part() {
        let cases = [
            ("ux0:app/PCSE00001/eboot.bin", "PCSE00001", Part::Base),
            ("uma0:patch/PCSE00001/eboot.bin", "PCSE00001", Part::Update),
            ("ux0:addcont/PCSE00001/DLC1/x", "PCSE00001", Part::Dlc),
            ("ux0:appmeta/PCSE00001/icon0.png", "PCSE00001", Part::Meta),
            ("ux0:rePatch/PCSE00001/eboot.bin", "PCSE00001", Part::Mod),
            ("ux0:reAddcont/PCSE00001/x", "PCSE00001", Part::Mod),
            ("ux0:license/app/PCSE00001/x.rif", "PCSE00001", Part::Licence),
            ("ux0:nonpdrm/license/app/PCSE00001/x.rif", "PCSE00001", Part::Licence),
            ("grw0:PCSE00001/x", "PCSE00001", Part::Data),
            ("ux0:data/PCSB00245/x", "PCSB00245", Part::Data),
        ];
        for (path, id, part) in cases {
            let a = at(path);
            assert_eq!((a.title_id.as_deref(), a.part, a.orphan), (Some(id), part, false), "{path}");
        }
    }

    #[test]
    fn saves_follow_install_dir_savedata() {
        let a = at("ux0:user/00/savedata/PCSB00245/sdslot.dat");
        assert_eq!((a.title_id.as_deref(), a.part), (Some("PCSB00245"), Part::Saves));
        let a = at("ux0:user/00/savedata/PCSE00001/x");
        assert_eq!(a.title_id.as_deref(), Some("PCSE00001"));
        let a = at("ux0:user/00/savedata/PCSG00999/x");
        assert!(a.orphan && a.title_id.is_none());
    }

    #[test]
    fn save_dir_add_variants_count() {
        let sfo = build(&[
            ("TITLE_ID", Value::Str("PCSA00001".into())),
            ("INSTALL_DIR_SAVEDATA", Value::Str("PCSA00002".into())),
            ("INSTALL_DIR_SAVEDATA_ADD_1", Value::Str("PCSA00003".into())),
        ]);
        let t = Title::from_sfo(&Sfo::parse(&sfo).unwrap(), AppSignals::default()).unwrap();
        assert_eq!(t.save_dirs, ["PCSA00001", "PCSA00002", "PCSA00003"]);
    }

    #[test]
    fn updates_without_a_title_are_orphans() {
        assert!(at("ux0:patch/PCSG00999/eboot.bin").orphan);
        assert!(!at("ux0:app/PCSG00999/eboot.bin").orphan);
    }

    #[test]
    fn data_folders_use_the_table_then_ids_then_names() {
        let a = at("ux0:data/gtasa/main.obb");
        assert_eq!((a.name.as_deref(), a.confidence), (Some("Grand Theft Auto: San Andreas"), 100));
        let a = at("ux0:data/Persona4/x");
        assert_eq!(a.title_id.as_deref(), Some("PCSB00245"));
        assert!(a.confidence > 0 && a.confidence < SURE);
        let a = at("ux0:data/vitashell/x");
        assert_eq!((a.title_id.as_deref(), a.confidence), (Some("VITASHELL"), 100));
        let a = at("ux0:data/zz/x");
        assert_eq!((a.title_id, a.part, a.confidence), (None, Part::Data, 0));
    }

    #[test]
    fn psp_paths() {
        let a = at("ux0:pspemu/PSP/SAVEDATA/ULUS10041DATA00/DATA.BIN");
        assert_eq!((a.title_id.as_deref(), a.part, a.orphan), (Some("ULUS10041"), Part::Saves, true));
        let a = at("ux0:pspemu/ISO/Patapon.cso");
        assert_eq!((a.name.as_deref(), a.part), (Some("Patapon"), Part::Base));
    }

    #[test]
    fn paths_outside_titles_have_no_owner() {
        assert!(attribute("ux0:tai/config.txt", &table(), &[]).is_none());
        assert!(attribute("ux0:music/x.mp3", &table(), &[]).is_none());
    }

    #[test]
    fn kinds_from_signals() {
        let none = AppSignals::default();
        assert_eq!(kind_of("PCSE00001", None, none), OwnerKind::Retail);
        assert_eq!(kind_of("NPXS10027", None, none), OwnerKind::System);
        assert_eq!(kind_of("PCSI00007", None, none), OwnerKind::FirstParty);
        assert_eq!(kind_of("VCJS10001", None, none), OwnerKind::Retail);
        assert_eq!(kind_of("VITASHELL", None, none), OwnerKind::Homebrew);
        assert_eq!(kind_of("ABCD12345", None, AppSignals { has_menucolor: true, ..none }), OwnerKind::Bubble);
        assert_eq!(kind_of("ABCD12345", None, AppSignals { has_sce_pfs: true, ..none }), OwnerKind::Retail);
        assert_eq!(kind_of("PCSE00001", None, AppSignals { zero_work_bin: true, ..none }), OwnerKind::Homebrew);
        let hb = Sfo::parse(&build(&[("CONTENT_ID", Value::Str("HB0001-PCSE00001_00-0000000000000000".into()))])).unwrap();
        assert_eq!(kind_of("PCSE00001", Some(&hb), AppSignals { has_sce_pfs: true, ..none }), OwnerKind::Homebrew);
        assert_eq!(kind_of("SLUS00594", None, none), OwnerKind::Ps1);
        assert_eq!(kind_of("ULUS10041", None, none), OwnerKind::Psp);
    }
}
