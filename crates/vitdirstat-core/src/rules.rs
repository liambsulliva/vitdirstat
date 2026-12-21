//! Classification rules. Rules are ordered: the first match decides the
//! category, while the strictest protection among every match wins, so
//! reordering or adding rules can't remove a lock by accident.
//!
//! The built-in set is `rules/default.toml`. A user's `rules.toml` goes in
//! front of it with [`Rules::with_user`].

use serde::Deserialize;

use crate::owner::OwnerKind;
use crate::pattern::{Glob, IdPattern, PathParts, USER_DEVICES, is_title_id};

pub const DEFAULT_RULES: &str = include_str!("../rules/default.toml");

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u8)]
pub enum Category {
    Games = 0,
    Apps,
    Media,
    Saves,
    System,
    Cruft,
    Other,
}

impl Category {
    pub const ALL: [Category; 7] = [
        Category::Games,
        Category::Apps,
        Category::Media,
        Category::Saves,
        Category::System,
        Category::Cruft,
        Category::Other,
    ];

    pub fn name(self) -> &'static str {
        ["Games", "Apps", "Media", "Saves", "System", "Cruft", "Other"][self as usize]
    }

    /// Subtype keys as rules files spell them. A subtype's index here is its
    /// palette step.
    pub fn subtypes(self) -> &'static [&'static str] {
        match self {
            Category::Games => &["vita", "homebrew", "psp", "ps1", "rom", "port", "psm"],
            Category::Apps => &["homebrew", "emulator", "bubble", "plugin", "theme", "data"],
            Category::Media => &["video", "music", "pictures"],
            Category::Saves => &["vita", "psp", "savestate"],
            Category::System => &["licence", "plugins", "database", "files"],
            Category::Cruft => &["temp", "dump", "partial", "installer", "orphan"],
            Category::Other => &[],
        }
    }

    pub fn subtype_name(self, index: u8) -> &'static str {
        let names: &[&str] = match self {
            Category::Games => &["Vita retail", "Homebrew games", "PSP", "PS1", "ROMs", "Ports", "PSM"],
            Category::Apps => &["Homebrew apps", "Emulators", "Adrenaline bubbles", "Plugins", "Themes", "Unowned data"],
            Category::Media => &["Videos", "Music", "Pictures"],
            Category::Saves => &["Vita saves", "PSP saves", "Savestates"],
            Category::System => &["Licences", "Plugins", "Databases", "System files"],
            Category::Cruft => &["Temp", "Crash dumps", "Partial downloads", "Installers", "Orphans"],
            Category::Other => &[],
        };
        names.get(index as usize).copied().unwrap_or("")
    }

    fn from_key(key: &str) -> Option<Category> {
        Category::ALL.into_iter().find(|c| c.name().eq_ignore_ascii_case(key))
    }

    fn subtype_from_key(self, key: &str) -> Option<u8> {
        self.subtypes().iter().position(|s| s.eq_ignore_ascii_case(key)).map(|i| i as u8)
    }
}

/// Ordered from least to most protected, so `max` picks the strictest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Protection {
    Safe,
    Caution,
    Managed,
    Never,
}

/// What a protection level means for one item, as one sentence: a bold
/// lead, then the rest after a space, such as "Locked" and "because
/// HENkaku loads your plugins from here."
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub lead: &'static str,
    pub text: String,
}

impl Note {
    pub fn sentence(&self) -> String {
        format!("{} {}", self.lead, self.text).trim_end().to_string()
    }
}

const SYNC: &str = "so LiveArea stays in sync.";

/// The note for an item at `protection`, from its rule's `explain`, a
/// clause such as "HENkaku loads your plugins from here". `unlocked` is
/// true when Expert mode lets a Locked or Uninstall only item change.
/// Safe items have none, nor does a Caution item whose rule gives no reason:
/// the delete confirm says that deleting is permanent.
pub fn note(protection: Protection, explain: Option<&str>, unlocked: bool) -> Option<Note> {
    let explain = explain.map(str::trim).filter(|e| !e.is_empty());
    Some(match (protection, explain) {
        (Protection::Safe, _) | (Protection::Caution, None) => return None,
        (Protection::Managed | Protection::Never, Some(e)) if unlocked => {
            Note { lead: "Expert mode", text: format!("unlocks this, but {e}.") }
        }
        (Protection::Managed | Protection::Never, None) if unlocked => {
            Note { lead: "Expert mode", text: "unlocks this, but use Uninstall so LiveArea stays in sync.".into() }
        }
        (Protection::Caution, Some(e)) => Note { lead: "Careful", text: format!("because {e}.") },
        (Protection::Managed, Some(e)) => Note { lead: "Use Uninstall", text: format!("because {e}.") },
        (Protection::Managed, None) => Note { lead: "Use Uninstall", text: SYNC.into() },
        (Protection::Never, Some(e)) => Note { lead: "Locked", text: format!("because {e}.") },
        (Protection::Never, None) => Note { lead: "Locked.", text: String::new() },
    })
}

impl Protection {
    fn from_key(key: &str) -> Option<Protection> {
        match key.to_ascii_lowercase().as_str() {
            "safe" => Some(Protection::Safe),
            "caution" => Some(Protection::Caution),
            "managed" => Some(Protection::Managed),
            "never" => Some(Protection::Never),
            _ => None,
        }
    }
}

/// What a rule can look at for one file or folder.
#[derive(Clone, Copy, Default)]
pub struct Subject<'a> {
    /// Full path, such as `ux0:app/PCSE00001/eboot.bin`.
    pub path: &'a str,
    pub is_dir: bool,
    /// Taken from the path when not given.
    pub title_id: Option<&'a str>,
    /// `CATEGORY` from the owning title's `param.sfo`.
    pub sfo_category: Option<&'a str>,
    pub owner_kind: Option<OwnerKind>,
    /// Answers whether a relative path exists inside this folder, or inside
    /// a file's folder. Rules with `has` never match without it.
    pub has: Option<&'a dyn Fn(&str) -> bool>,
}

impl<'a> Subject<'a> {
    pub fn new(path: &'a str, is_dir: bool) -> Subject<'a> {
        Subject { path, is_dir, ..Subject::default() }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Classification {
    pub category: Category,
    pub subtype: Option<u8>,
    pub protection: Protection,
    /// Index of the rule that set the category.
    pub category_rule: Option<usize>,
    /// Index of the strictest rule that set the protection.
    pub protection_rule: Option<usize>,
}

impl Classification {
    /// Category in the high nibble, subtype + 1 in the low one (0 for none).
    pub fn pack(&self) -> u8 {
        ((self.category as u8) << 4) | self.subtype.map_or(0, |s| s + 1)
    }

    pub fn unpack(class: u8) -> (Category, Option<u8>) {
        let cat = Category::ALL.get((class >> 4) as usize).copied().unwrap_or(Category::Other);
        let sub = match class & 0x0f {
            0 => None,
            s => Some(s - 1),
        };
        (cat, sub)
    }
}

#[derive(Clone, Debug)]
pub struct Rule {
    pub id: String,
    pub enabled: bool,
    paths: Vec<Glob>,
    ext: Vec<String>,
    title_ids: Vec<IdPattern>,
    sfo_category: Vec<String>,
    owner: Vec<OwnerKind>,
    has: Vec<String>,
    is_dir: Option<bool>,
    data_table: bool,
    pub category: Option<Category>,
    pub subtype: Option<u8>,
    pub protection: Option<Protection>,
    pub explain: Option<String>,
}

/// A row of the `ux0:data` table: a port or emulator folder, who owns it and
/// how it counts.
#[derive(Clone, Debug)]
pub struct DataEntry {
    pub folder: String,
    pub owner: String,
    pub title_id: Option<String>,
    pub category: Category,
    pub subtype: Option<u8>,
}

#[derive(Clone, Debug)]
pub struct Rules {
    rules: Vec<Rule>,
    data: Vec<DataEntry>,
    category_off: [bool; 7],
}

impl Rules {
    /// The rules shipped in `rules/default.toml`.
    pub fn builtin() -> Rules {
        Rules::parse(DEFAULT_RULES).expect("rules/default.toml is checked by the tests")
    }

    pub fn parse(src: &str) -> Result<Rules, String> {
        let file: RawFile = toml::from_str(src).map_err(|e| e.to_string())?;
        let rules = file.rule.into_iter().map(Rule::from_raw).collect::<Result<Vec<_>, _>>()?;
        let data = file.data.into_iter().map(DataEntry::from_raw).collect::<Result<Vec<_>, _>>()?;
        Ok(Rules { rules, data, category_off: [false; 7] })
    }

    /// A user's rules ahead of the built-in ones. Their rules decide the
    /// category first; the built-in locks still apply.
    pub fn with_user(user_src: &str) -> Result<Rules, String> {
        let mut user = Rules::parse(user_src)?;
        let builtin = Rules::builtin();
        user.rules.extend(builtin.rules);
        user.data.extend(builtin.data);
        Ok(user)
    }

    pub fn rules(&self) -> &[Rule] {
        &self.rules
    }

    pub fn data_table(&self) -> &[DataEntry] {
        &self.data
    }

    /// Switches a rule on or off. A rule that locks files can't be switched
    /// off from the app; it has to be edited out of the file.
    pub fn set_enabled(&mut self, id: &str, on: bool) -> Result<(), String> {
        let rule = self.rules.iter_mut().find(|r| r.id == id).ok_or_else(|| format!("no rule `{id}`"))?;
        if !on && rule.protection == Some(Protection::Never) {
            return Err(format!("rule `{id}` locks files and stays on"));
        }
        rule.enabled = on;
        Ok(())
    }

    /// A category that's off sends its files to the next rule that matches.
    /// Other can't be switched off, because it catches everything else.
    pub fn set_category_enabled(&mut self, category: Category, on: bool) {
        if category != Category::Other {
            self.category_off[category as usize] = !on;
        }
    }

    pub fn classify(&self, s: &Subject) -> Classification {
        let (device, parts) = PathParts::split(s.path);
        let parts = parts.as_slice();
        let ext = if s.is_dir { None } else { extension(s.path) };
        let derived_tid = s.title_id.or_else(|| parts.iter().copied().find(|p| is_title_id(p)));
        let mut category = None;
        let mut protection: Option<(Protection, usize)> = None;
        for (i, rule) in self.rules.iter().enumerate() {
            if !rule.enabled || !rule.matches(s, device, parts, ext, derived_tid) {
                continue;
            }
            if category.is_none() {
                let decided = if rule.data_table {
                    self.data_entry_parts(device, parts).map(|e| (e.category, e.subtype))
                } else {
                    rule.category.map(|c| (c, rule.subtype))
                };
                if let Some((c, sub)) = decided {
                    if !self.category_off[c as usize] {
                        category = Some((c, sub, i));
                    }
                }
            }
            if let Some(p) = rule.protection {
                if protection.is_none_or(|(q, _)| p > q) {
                    protection = Some((p, i));
                }
            }
        }
        let (category, subtype, category_rule) = match category {
            Some((c, sub, i)) => (c, sub, Some(i)),
            None => (Category::Other, None, None),
        };
        Classification {
            category,
            subtype,
            protection: protection.map_or(Protection::Caution, |(p, _)| p),
            category_rule,
            protection_rule: protection.map(|(_, i)| i),
        }
    }

    /// Packed category and subtype only, stopping at the first rule that
    /// decides the category, for the scanner's per-entry pass.
    pub fn classify_pack(&self, s: &Subject) -> u8 {
        let (device, parts) = PathParts::split(s.path);
        self.classify_parts(s, device, parts.as_slice(), self.rules.iter())
    }

    pub(crate) fn in_folder<'a>(&self, path: &'a str, count: usize) -> impl FnMut(&'a str, bool) -> u8 {
        let mut child = String::with_capacity(path.len() + 64);
        child.push_str(path);
        //* filtering rules costs more than matching a few names
        let mut prepared = (count >= 4).then(|| {
            let (device, parent) = PathParts::split(path);
            let mut parts = Vec::with_capacity(parent.as_slice().len() + 1);
            parts.extend_from_slice(parent.as_slice());
            let candidates: Vec<_> = self.rules.iter().filter(|r| {
                r.enabled
                    && (r.category.is_some() || r.data_table)
                    && r.owner.is_empty()
                    && r.sfo_category.is_empty()
                    && r.has.is_empty()
                    && (r.paths.is_empty() || r.paths.iter().any(|g| g.matches_prefix(device, &parts)))
            }).collect();
            (device, parts, candidates)
        });
        move |name, is_dir| {
            child.truncate(path.len());
            crate::tree::join(&mut child, name);
            let subject = Subject::new(&child, is_dir);
            let Some((device, parts, candidates)) = &mut prepared else { return self.classify_pack(&subject) };
            if name.is_empty() || name.contains(['/', ':']) {
                return self.classify_pack(&subject);
            }
            parts.push(name);
            let class = self.classify_parts(&subject, device, parts, candidates.iter().copied());
            parts.pop();
            class
        }
    }

    fn classify_parts<'a>(&self, s: &Subject, device: &str, parts: &[&str], rules: impl Iterator<Item = &'a Rule>) -> u8 {
        let ext = if s.is_dir { None } else { extension(s.path) };
        let derived_tid = s.title_id.or_else(|| parts.iter().copied().find(|p| is_title_id(p)));
        for rule in rules {
            if !rule.enabled || (rule.category.is_none() && !rule.data_table) {
                continue;
            }
            if let Some(c) = rule.category {
                if !rule.data_table && self.category_off[c as usize] {
                    continue;
                }
            }
            if !rule.matches(s, device, parts, ext, derived_tid) {
                continue;
            }
            let decided = if rule.data_table {
                self.data_entry_parts(device, parts).map(|e| (e.category, e.subtype))
            } else {
                rule.category.map(|c| (c, rule.subtype))
            };
            if let Some((c, sub)) = decided {
                if !self.category_off[c as usize] {
                    return ((c as u8) << 4) | sub.map_or(0, |x| x + 1);
                }
            }
        }
        (Category::Other as u8) << 4
    }

    /// The lock text for a Never item, naming the category, the rule and the
    /// consequence.
    pub fn lock_reason(&self, c: &Classification) -> Option<String> {
        if c.protection != Protection::Never {
            return None;
        }
        let rule = &self.rules[c.protection_rule?];
        let kind = match c.subtype {
            Some(s) => format!("{} › {}", c.category.name(), c.category.subtype_name(s)),
            None => c.category.name().to_string(),
        };
        Some(match rule.explain.as_deref() {
            Some(e) => format!("{kind} is locked by rule `{}` because {e}.", rule.id),
            None => format!("{kind} is locked by rule `{}`.", rule.id),
        })
    }

    /// The table row for `{dev}:data/<folder>/...`, matched without case.
    pub fn data_entry(&self, path: &str) -> Option<&DataEntry> {
        let (device, parts) = PathParts::split(path);
        self.data_entry_parts(device, parts.as_slice())
    }

    fn data_entry_parts(&self, device: &str, parts: &[&str]) -> Option<&DataEntry> {
        if !USER_DEVICES.iter().any(|d| d.eq_ignore_ascii_case(device)) {
            return None;
        }
        if !parts.first()?.eq_ignore_ascii_case("data") {
            return None;
        }
        let folder = *parts.get(1)?;
        self.data.iter().find(|e| e.folder.eq_ignore_ascii_case(folder))
    }
}

impl Rule {
    fn matches(&self, s: &Subject, device: &str, parts: &[&str], ext: Option<&str>, title_id: Option<&str>) -> bool {
        if let Some(d) = self.is_dir {
            if d != s.is_dir {
                return false;
            }
        }
        if !self.owner.is_empty() && !s.owner_kind.is_some_and(|k| self.owner.contains(&k)) {
            return false;
        }
        if !self.sfo_category.is_empty()
            && !s.sfo_category.is_some_and(|c| self.sfo_category.iter().any(|x| x.eq_ignore_ascii_case(c)))
        {
            return false;
        }
        if !self.has.is_empty() && s.has.is_none() {
            return false;
        }
        if !self.title_ids.is_empty() && !title_id.is_some_and(|t| self.title_ids.iter().any(|p| p.matches(t))) {
            return false;
        }
        if !self.ext.is_empty() && !ext.is_some_and(|e| self.ext.iter().any(|x| x.eq_ignore_ascii_case(e))) {
            return false;
        }
        if !self.paths.is_empty() && !self.paths.iter().any(|g| g.matches_parts(device, parts)) {
            return false;
        }
        if !self.has.is_empty() {
            let has = s.has.unwrap();
            if !self.has.iter().any(|h| has(h)) {
                return false;
            }
        }
        true
    }

    fn from_raw(raw: RawRule) -> Result<Rule, String> {
        let id = raw.id;
        let err = |what: String| format!("rule `{id}`: {what}");
        let category = raw
            .category
            .as_deref()
            .map(|c| Category::from_key(c).ok_or_else(|| err(format!("unknown category `{c}`"))))
            .transpose()?;
        let subtype = match (&raw.subtype, category) {
            (None, _) => None,
            (Some(s), Some(c)) => {
                Some(c.subtype_from_key(s).ok_or_else(|| err(format!("{} has no subtype `{s}`", c.name())))?)
            }
            (Some(_), None) => return Err(err("a subtype needs a category".into())),
        };
        let protection = raw
            .protection
            .as_deref()
            .map(|p| Protection::from_key(p).ok_or_else(|| err(format!("unknown protection `{p}`"))))
            .transpose()?;
        if protection == Some(Protection::Never) && raw.explain.as_deref().is_none_or(str::is_empty) {
            return Err(err("a `never` rule needs an `explain` line".into()));
        }
        if category.is_none() && protection.is_none() && !raw.data_table {
            return Err(err("sets neither a category nor a protection".into()));
        }
        let title_ids =
            raw.title_id.into_vec().iter().map(|p| IdPattern::new(p).map_err(&err)).collect::<Result<Vec<_>, _>>()?;
        let owner = raw
            .owner
            .into_vec()
            .iter()
            .map(|k| OwnerKind::from_key(k).ok_or_else(|| err(format!("unknown owner kind `{k}`"))))
            .collect::<Result<Vec<_>, _>>()?;
        let rule = Rule {
            paths: raw.path.into_vec().iter().map(|p| Glob::new(p)).collect(),
            ext: raw.ext.into_vec().into_iter().map(|e| e.trim_start_matches('.').to_string()).collect(),
            title_ids,
            sfo_category: raw.sfo_category.into_vec(),
            owner,
            has: raw.has.into_vec(),
            is_dir: raw.dir,
            data_table: raw.data_table,
            category,
            subtype,
            protection,
            explain: raw.explain,
            enabled: raw.enabled.unwrap_or(true),
            id,
        };
        let has_matcher = !rule.paths.is_empty()
            || !rule.ext.is_empty()
            || !rule.title_ids.is_empty()
            || !rule.sfo_category.is_empty()
            || !rule.owner.is_empty()
            || !rule.has.is_empty()
            || rule.data_table;
        if !has_matcher {
            return Err(format!("rule `{}`: matches nothing; give it a path, ext, title_id, sfo_category, owner or has", rule.id));
        }
        Ok(rule)
    }
}

impl DataEntry {
    fn from_raw(raw: RawData) -> Result<DataEntry, String> {
        let err = |what: String| format!("data folder `{}`: {what}", raw.folder);
        let category = Category::from_key(&raw.category).ok_or_else(|| err(format!("unknown category `{}`", raw.category)))?;
        let subtype = raw
            .subtype
            .as_deref()
            .map(|s| category.subtype_from_key(s).ok_or_else(|| err(format!("{} has no subtype `{s}`", category.name()))))
            .transpose()?;
        Ok(DataEntry { folder: raw.folder, owner: raw.owner, title_id: raw.title_id, category, subtype })
    }
}

/// The extension of the last path segment, without the dot.
pub fn extension(path: &str) -> Option<&str> {
    let name = path.rsplit(['/', ':']).next()?;
    let (stem, ext) = name.rsplit_once('.')?;
    (!stem.is_empty() && !ext.is_empty()).then_some(ext)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFile {
    #[serde(default)]
    rule: Vec<RawRule>,
    #[serde(default)]
    data: Vec<RawData>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRule {
    id: String,
    #[serde(default)]
    path: OneOrMany,
    #[serde(default)]
    ext: OneOrMany,
    #[serde(default)]
    title_id: OneOrMany,
    #[serde(default)]
    sfo_category: OneOrMany,
    #[serde(default)]
    owner: OneOrMany,
    #[serde(default)]
    has: OneOrMany,
    dir: Option<bool>,
    #[serde(default)]
    data_table: bool,
    category: Option<String>,
    subtype: Option<String>,
    protection: Option<String>,
    explain: Option<String>,
    enabled: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawData {
    folder: String,
    owner: String,
    title_id: Option<String>,
    category: String,
    subtype: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(untagged)]
enum OneOrMany {
    #[default]
    None,
    One(String),
    Many(Vec<String>),
}

impl OneOrMany {
    fn into_vec(self) -> Vec<String> {
        match self {
            OneOrMany::None => Vec::new(),
            OneOrMany::One(s) => vec![s],
            OneOrMany::Many(v) => v,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn classify(rules: &Rules, path: &str) -> Classification {
        rules.classify(&Subject::new(path, false))
    }

    fn kind(c: &Classification) -> (Category, &'static str) {
        (c.category, c.subtype.map_or("", |s| c.category.subtypes()[s as usize]))
    }

    #[test]
    fn builtin_rules_parse() {
        let rules = Rules::builtin();
        assert!(rules.rules().len() > 30);
        assert!(!rules.data_table().is_empty());
    }

    #[test]
    fn first_match_decides_the_category() {
        let rules = Rules::parse(
            r#"
            [[rule]]
            id = "a"
            ext = "bin"
            category = "games"
            subtype = "rom"
            [[rule]]
            id = "b"
            path = "**"
            category = "apps"
            "#,
        )
        .unwrap();
        let c = classify(&rules, "ux0:x.bin");
        assert_eq!(kind(&c), (Category::Games, "rom"));
        assert_eq!(c.category_rule, Some(0));
        assert_eq!(classify(&rules, "ux0:x.txt").category, Category::Apps);
    }

    #[test]
    fn the_strictest_protection_wins_whatever_the_order() {
        let rules = Rules::parse(
            r#"
            [[rule]]
            id = "loose"
            path = "{dev}:tai/**"
            category = "cruft"
            protection = "safe"
            [[rule]]
            id = "lock"
            path = "{dev}:tai/**"
            protection = "never"
            explain = "plugins load from here"
            [[rule]]
            id = "managed"
            path = "**"
            protection = "managed"
            "#,
        )
        .unwrap();
        let c = classify(&rules, "ux0:tai/config.txt");
        assert_eq!(c.category, Category::Cruft);
        assert_eq!(c.protection, Protection::Never);
        assert_eq!(c.protection_rule, Some(1));
        assert_eq!(rules.lock_reason(&c).unwrap(), "Cruft is locked by rule `lock` because plugins load from here.");
        assert_eq!(classify(&rules, "ux0:x").protection, Protection::Managed);
    }

    #[test]
    fn unmatched_files_are_other_and_caution() {
        let rules = Rules::parse("[[rule]]\nid = \"a\"\next = \"x\"\ncategory = \"media\"").unwrap();
        let c = classify(&rules, "ux0:file.txt");
        assert_eq!(c.category, Category::Other);
        assert_eq!(c.protection, Protection::Caution);
        assert_eq!(c.protection_rule, None);
    }

    #[test]
    fn user_rules_go_first_but_cannot_unlock() {
        let rules = Rules::with_user(
            r#"
            [[rule]]
            id = "mine"
            path = "{dev}:tai/**"
            category = "cruft"
            protection = "safe"
            "#,
        )
        .unwrap();
        let c = classify(&rules, "ux0:tai/config.txt");
        assert_eq!(c.category, Category::Cruft);
        assert_eq!(c.protection, Protection::Never);
    }

    #[test]
    fn never_rules_need_an_explanation_and_stay_on() {
        let err = Rules::parse("[[rule]]\nid = \"x\"\npath = \"**\"\nprotection = \"never\"").unwrap_err();
        assert!(err.contains("explain"), "{err}");
        let mut rules = Rules::builtin();
        assert!(rules.set_enabled("tai", false).is_err());
        assert!(rules.set_enabled("vpk", false).is_ok());
        assert_eq!(classify(&rules, "ux0:downloads/a.vpk").category, Category::Other);
    }

    #[test]
    fn bad_rules_are_reported() {
        assert!(Rules::parse("[[rule]]\nid = \"x\"\npath = \"**\"\ncategory = \"nope\"").is_err());
        assert!(Rules::parse("[[rule]]\nid = \"x\"\npath = \"**\"\ncategory = \"media\"\nsubtype = \"rom\"").is_err());
        assert!(Rules::parse("[[rule]]\nid = \"x\"\ncategory = \"media\"").is_err());
        assert!(Rules::parse("[[rule]]\nid = \"x\"\npath = \"**\"").is_err());
        assert!(Rules::parse("[[rule]]\nid = \"x\"\npath = \"**\"\ncategory = \"media\"\ncolour = 1").is_err());
    }

    #[test]
    fn a_category_switched_off_falls_through() {
        let mut rules = Rules::builtin();
        rules.set_category_enabled(Category::Cruft, false);
        let c = classify(&rules, "ux0:data/pkg/x.vpk");
        assert_ne!(c.category, Category::Cruft);
        assert_eq!(c.protection, Protection::Safe);
    }

    #[test]
    fn builtin_locks() {
        let rules = Rules::builtin();
        for path in [
            "ux0:tai/config.txt",
            "ur0:tai/henkaku.suprx",
            "ux0:license/app/PCSE00001/6488b73b912a753a492e2714e9b38bc7.rif",
            "ux0:nonpdrm/license/app/PCSE00001/x.rif",
            "ux0:id.dat",
            "ux0:iconlayout.ini",
            "ux0:mtp/x",
            "ux0:mms/photo/x",
            "ux0:SceIoTrash/x",
            "ur0:shell/db/app.db",
            "ur0:user/00/np/myprofile.dat",
            "ux0:app/PCSG90096/sce_sys/param.sfo",
            "ux0:app/PSPEMUCFW/flash0/kd/pspbtcnf.bin",
        ] {
            let c = classify(&rules, path);
            assert_eq!(c.protection, Protection::Never, "{path}");
            assert!(rules.lock_reason(&c).is_some_and(|r| r.len() > 40), "{path}");
        }
    }

    #[test]
    fn every_explain_is_one_clause_that_follows_because() {
        for rule in Rules::builtin().rules() {
            let Some(e) = rule.explain.as_deref() else { continue };
            assert!(!e.ends_with('.') && !e.contains(". "), "{}: {e:?} is more than one clause", rule.id);
            // A clause starts lowercase unless its first word is a name.
            let first = e.split(' ').next().unwrap();
            let is_name = first.chars().filter(char::is_ascii_uppercase).count() > 1
                || ["Adrenaline", "Content"].contains(&first)
                || first.starts_with(|c: char| c.is_ascii_lowercase());
            assert!(is_name, "{}: {e:?} starts like a sentence", rule.id);
        }
    }

    #[test]
    fn every_note_is_one_sentence() {
        let all = [Protection::Safe, Protection::Caution, Protection::Managed, Protection::Never];
        for p in all {
            for explain in [None, Some("plugins load from here")] {
                for unlocked in [false, true] {
                    let Some(n) = note(p, explain, unlocked) else {
                        assert!(p == Protection::Safe || (p == Protection::Caution && explain.is_none()));
                        continue;
                    };
                    let s = n.sentence();
                    assert!(s.ends_with('.') && !s.contains(". ") && !s.contains(" ."), "{p:?} {explain:?} {unlocked}: {s:?}");
                }
            }
        }
        let n = note(Protection::Never, Some("HENkaku loads your plugins from here"), false).unwrap();
        assert_eq!((n.lead, n.sentence().as_str()), ("Locked", "Locked because HENkaku loads your plugins from here."));
        assert_eq!(note(Protection::Managed, None, false).unwrap().sentence(), "Use Uninstall so LiveArea stays in sync.");
        assert_eq!(
            note(Protection::Never, Some("plugins load from here"), true).unwrap().sentence(),
            "Expert mode unlocks this, but plugins load from here."
        );
    }

    #[test]
    fn builtin_categories_follow_the_research_table() {
        let rules = Rules::builtin();
        let cases: &[(&str, Category, &str, Protection)] = &[
            ("ux0:app/PCSE00001/eboot.bin", Category::Games, "vita", Protection::Managed),
            ("ux0:app/VCJS10001/eboot.bin", Category::Games, "vita", Protection::Managed),
            ("ux0:app/PCSI00007/eboot.bin", Category::Apps, "", Protection::Managed),
            ("ux0:app/NPXS10027/eboot.bin", Category::System, "files", Protection::Managed),
            ("ux0:app/VITASHELL/eboot.bin", Category::Apps, "homebrew", Protection::Managed),
            ("ux0:patch/PCSE00001/eboot.bin", Category::Games, "vita", Protection::Caution),
            ("ux0:addcont/PCSE00001/DLC1/x.dat", Category::Games, "vita", Protection::Caution),
            ("ux0:rePatch/PCSE00001/eboot.bin", Category::Games, "vita", Protection::Caution),
            ("uma0:appmeta/PCSE00001/icon0.png", Category::Games, "vita", Protection::Managed),
            ("ux0:psm/NPNA00001/RO/app.exe", Category::Games, "psm", Protection::Managed),
            ("ux0:theme/PCSE00001-THEME/theme.xml", Category::Apps, "theme", Protection::Managed),
            ("ux0:user/00/savedata/PCSE00001/sdslot.dat", Category::Saves, "vita", Protection::Caution),
            ("ux0:pspemu/PSP/SAVEDATA/ULUS10041/DATA.BIN", Category::Saves, "psp", Protection::Caution),
            ("ux0:pspemu/PSP/SAVESTATE/x.bin", Category::Saves, "savestate", Protection::Caution),
            ("ux0:pspemu/ISO/game.cso", Category::Games, "psp", Protection::Caution),
            ("ux0:pspemu/PSP/GAME/SLUS00594/EBOOT.PBP", Category::Games, "ps1", Protection::Caution),
            ("ux0:pspemu/PSP/GAME/NPUZ00001/EBOOT.PBP", Category::Games, "psp", Protection::Caution),
            ("ux0:temp/x", Category::Cruft, "temp", Protection::Safe),
            ("ux0:data/psp2core-1-2-3.psp2dmp", Category::Cruft, "dump", Protection::Safe),
            ("ux0:data/pkg/sce_sys/param.sfo", Category::Cruft, "installer", Protection::Safe),
            ("ux0:downloads/VitaShell.vpk", Category::Cruft, "installer", Protection::Safe),
            ("ux0:pkgj/EP0001-PCSE00001_00-X/x", Category::Cruft, "partial", Protection::Safe),
            ("ux0:bgdl/t/00000001/x", Category::Cruft, "partial", Protection::Caution),
            ("ux0:data/gtasa/main.obb", Category::Games, "port", Protection::Caution),
            ("ux0:data/GTASA/main.obb", Category::Games, "port", Protection::Caution),
            ("ux0:data/retroarch/retroarch.cfg", Category::Apps, "emulator", Protection::Caution),
            ("ux0:data/RetroFlow/ROMS/Nintendo - GBA/zelda.gba", Category::Games, "rom", Protection::Caution),
            ("ux0:data/RetroFlow/ROMS/Sony - PlayStation/ff7.bin", Category::Games, "rom", Protection::Caution),
            ("ux0:roms/gba/x.gba", Category::Games, "rom", Protection::Caution),
            ("ux0:stuff/zelda.sfc", Category::Games, "rom", Protection::Caution),
            ("ux0:data/someapp/x.bin", Category::Apps, "data", Protection::Caution),
            ("ux0:data/someapp/cover.png", Category::Apps, "data", Protection::Caution),
            ("ux0:video/clip.mp4", Category::Media, "video", Protection::Caution),
            ("ux0:music/song.mp3", Category::Media, "music", Protection::Caution),
            ("ux0:picture/SCREENSHOT/x.jpg", Category::Media, "pictures", Protection::Caution),
            ("ux0:Movies/film.mkv", Category::Media, "video", Protection::Caution),
            ("ux0:tai/config.txt", Category::System, "plugins", Protection::Never),
            ("ux0:license/app/PCSE00001/x.rif", Category::System, "licence", Protection::Never),
            ("ux0:VitaShell/settings.txt", Category::Apps, "homebrew", Protection::Caution),
            ("ux0:random.txt", Category::Other, "", Protection::Caution),
        ];
        for &(path, cat, sub, prot) in cases {
            let c = classify(&rules, path);
            assert_eq!((kind(&c), c.protection), ((cat, sub), prot), "{path}");
            assert_eq!(rules.classify_pack(&Subject::new(path, false)), c.pack(), "{path}");
        }
    }

    #[test]
    fn owner_kind_and_sfo_signals() {
        let rules = Rules::builtin();
        let mut s = Subject::new("ux0:app/ABCD12345/eboot.bin", false);
        s.owner_kind = Some(OwnerKind::Bubble);
        assert_eq!(kind(&rules.classify(&s)), (Category::Apps, "bubble"));
        s.owner_kind = Some(OwnerKind::Retail);
        assert_eq!(kind(&rules.classify(&s)), (Category::Games, "vita"));
    }

    #[test]
    fn has_matches_only_with_a_lookup() {
        let rules = Rules::parse("[[rule]]\nid = \"b\"\nhas = \"menucolor.bin\"\ncategory = \"apps\"\nsubtype = \"bubble\"").unwrap();
        let mut s = Subject::new("ux0:app/ABCD12345", true);
        assert_eq!(rules.classify(&s).category, Category::Other);
        let lookup = |p: &str| p == "menucolor.bin";
        s.has = Some(&lookup);
        assert_eq!(rules.classify(&s).category, Category::Apps);
    }

    #[test]
    fn pack_round_trips() {
        let c = Classification {
            category: Category::Cruft,
            subtype: Some(4),
            protection: Protection::Safe,
            category_rule: None,
            protection_rule: None,
        };
        assert_eq!(Classification::unpack(c.pack()), (Category::Cruft, Some(4)));
        assert_eq!(Classification::unpack(0x60), (Category::Other, None));
    }

    #[test]
    fn extensions() {
        assert_eq!(extension("ux0:a/b.VPK"), Some("VPK"));
        assert_eq!(extension("ux0:a/.hidden"), None);
        assert_eq!(extension("ux0:a.b/c"), None);
        assert_eq!(extension("ux0:x.tar.gz"), Some("gz"));
    }
}
