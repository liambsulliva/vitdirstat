//! Settings: the rows the Settings screen lists, their values, and
//! `ux0:data/VitDirStat/settings.toml`.
//!
//! A feature adds its own rows with [`Settings::register`], from its own
//! module, and reads them back with [`Settings::get`]:
//!
//! ```ignore
//! const EXPERT: Row = Row {
//!     key: "expert_mode",
//!     section: Section::FileOperations,
//!     label: "Expert mode",
//!     hint: Some("Lets you change locked items, but ur0 stays read-only."),
//!     choices: &[Choice::new("off", "Off"), Choice::new("on", "On")],
//!     confirm: true,
//! };
//! app.settings.register(EXPERT);
//! let on = app.settings.get("expert_mode") == "on";
//! ```
//!
//! The first choice is the default. ← and → step through the choices and
//! × steps forward. A change applies at once and the app reports it as
//! [`Event::Changed`]; a row with `confirm` set doesn't change, and the
//! app reports [`Event::Confirm`] so its owner can ask first and then call
//! [`Settings::set`]. Closing the screen reports [`Event::Close`], and the
//! frontend saves with [`save`] if anything changed.
//!
//! Register rows in `App::new`, next to `connect::register`, so they
//! exist before the frontend loads the file.
//!
//! The file holds one `key = "value"` line per setting. Lines this
//! version doesn't know stay as they are.

use std::collections::BTreeMap;
use std::io;

use crate::store::{self, Fs};

#[cfg_attr(not(target_os = "vita"), allow(dead_code))]
pub const PATH: &str = "ux0:data/VitDirStat/settings.toml";

/// The screen's sections, in the order it lists them.
// Other features fill the sections FTP doesn't use.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Section {
    Display,
    FileOperations,
    Connections,
    Categories,
    Rules,
}

impl Section {
    pub fn title(self) -> &'static str {
        match self {
            Section::Display => "Display and behaviour",
            Section::FileOperations => "File operations",
            Section::Connections => "Connections",
            Section::Categories => "Categories",
            Section::Rules => "Built-in rules",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Choice {
    /// What the file stores.
    pub value: &'static str,
    /// What the screen shows.
    pub label: &'static str,
    /// Muted text after the row's label while this choice is on; replaces
    /// the row's own hint.
    pub hint: Option<&'static str>,
    /// Shows the value in muted text, as for Off.
    pub is_muted: bool,
}

impl Choice {
    pub const fn new(value: &'static str, label: &'static str) -> Choice {
        Choice { value, label, hint: None, is_muted: false }
    }

    pub const fn hint(self, hint: &'static str) -> Choice {
        Choice { hint: Some(hint), ..self }
    }

    #[allow(dead_code)]
    pub const fn muted(self) -> Choice {
        Choice { is_muted: true, ..self }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Row {
    pub key: &'static str,
    pub section: Section,
    pub label: &'static str,
    pub hint: Option<&'static str>,
    /// At least one; the first is the default.
    pub choices: &'static [Choice],
    /// Changes go to the row's owner as [`Event::Confirm`] instead of
    /// applying.
    pub confirm: bool,
}

/// What the Settings screen tells the frontend and the rows' owners.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Changed { key: &'static str, value: &'static str },
    Confirm { key: &'static str, value: &'static str },
    Close,
}

#[derive(Clone, Debug, Default)]
pub struct Settings {
    rows: Vec<Row>,
    /// Values as the file or a change left them, by key.
    values: BTreeMap<String, String>,
    /// The values as the file has them, after the last load or save.
    saved: BTreeMap<String, String>,
}

impl Settings {
    pub fn parse(text: &str) -> Settings {
        let mut values = BTreeMap::new();
        for line in text.lines() {
            if let Some((k, v)) = line.split_once('=') {
                let k = k.trim();
                if !k.is_empty() && !k.starts_with('#') {
                    values.insert(k.to_string(), unquote(v.trim()));
                }
            }
        }
        Settings { rows: Vec::new(), saved: values.clone(), values }
    }

    /// Adds `row`, or replaces the row with its key. Rows list by section,
    /// then in the order they were registered.
    pub fn register(&mut self, row: Row) {
        assert!(!row.choices.is_empty(), "setting {} has no choices", row.key);
        match self.rows.iter().position(|r| r.key == row.key) {
            Some(i) => self.rows[i] = row,
            None => {
                let at = self.rows.iter().position(|r| r.section > row.section).unwrap_or(self.rows.len());
                self.rows.insert(at, row);
            }
        }
    }

    /// Takes a row away that this Vita has no use for.
    pub fn unregister(&mut self, key: &str) {
        self.rows.retain(|r| r.key != key);
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// The value of `key`: the stored one if it's one of the row's
    /// choices, else the row's default. "" for a key no row has.
    pub fn get(&self, key: &str) -> &str {
        let Some(row) = self.rows.iter().find(|r| r.key == key) else { return "" };
        self.choice(row).value
    }

    /// The row's current choice.
    pub fn choice(&self, row: &Row) -> Choice {
        let stored = self.values.get(row.key);
        row.choices.iter().copied().find(|c| Some(c.value) == stored.map(String::as_str)).unwrap_or(row.choices[0])
    }

    /// Sets `key` to `value` if it's one of its row's choices. Returns
    /// whether the value changed.
    pub fn set(&mut self, key: &str, value: &str) -> bool {
        let Some(row) = self.rows.iter().find(|r| r.key == key) else { return false };
        if !row.choices.iter().any(|c| c.value == value) || self.get(key) == value {
            return false;
        }
        // Back to how the file had it: a key the file lacked goes again.
        if !self.saved.contains_key(key) && value == row.choices[0].value {
            self.values.remove(key);
        } else {
            self.values.insert(key.to_string(), value.to_string());
        }
        true
    }

    /// ← (`-1`) or → (`1`) on row `index`: the event it causes, if any.
    pub fn step(&mut self, index: usize, dir: i32) -> Option<Event> {
        let row = *self.rows.get(index)?;
        let n = row.choices.len() as i32;
        let at = row.choices.iter().position(|c| c.value == self.get(row.key)).unwrap_or(0) as i32;
        let next = row.choices[(at + dir).rem_euclid(n) as usize].value;
        if next == self.get(row.key) {
            return None;
        }
        if row.confirm {
            return Some(Event::Confirm { key: row.key, value: next });
        }
        self.set(row.key, next);
        Some(Event::Changed { key: row.key, value: next })
    }

    /// `existing` with every stored value written in: known keys replaced
    /// in place, new ones added at the end, other lines kept.
    pub fn merge(&self, existing: &str) -> String {
        let mut written = std::collections::BTreeSet::new();
        let mut out = String::new();
        for line in existing.lines() {
            let key = line.split_once('=').map(|(k, _)| k.trim()).filter(|k| self.values.contains_key(*k));
            match key {
                Some(k) if written.insert(k.to_string()) => out.push_str(&format!("{k} = {}\n", quote(&self.values[k]))),
                Some(_) => {}
                None => {
                    out.push_str(line);
                    out.push('\n');
                }
            }
        }
        for (k, v) in &self.values {
            if !written.contains(k) {
                out.push_str(&format!("{k} = {}\n", quote(v)));
            }
        }
        out
    }
}

fn quote(v: &str) -> String {
    format!("\"{}\"", v.replace('\\', "\\\\").replace('"', "\\\""))
}

fn unquote(v: &str) -> String {
    match v.strip_prefix('"').and_then(|v| v.strip_suffix('"')) {
        Some(inner) => inner.replace("\\\"", "\"").replace("\\\\", "\\"),
        None => v.to_string(),
    }
}

/// Reads the settings file into `into`, keeping its rows, and finishing
/// or rolling back a save a crash cut off. A missing or unreadable file
/// gives the defaults.
#[cfg_attr(not(target_os = "vita"), allow(dead_code))]
pub fn load(fs: &mut dyn Fs, path: &str, into: &mut Settings) {
    store::recover(fs, path);
    let text = fs.read(path).ok().and_then(|b| String::from_utf8(b).ok()).unwrap_or_default();
    let loaded = Settings::parse(&text);
    (into.values, into.saved) = (loaded.values, loaded.saved);
}

/// Writes the settings through the crash-safe store if anything changed,
/// keeping lines other versions wrote.
#[cfg_attr(not(target_os = "vita"), allow(dead_code))]
pub fn save(fs: &mut dyn Fs, path: &str, settings: &mut Settings) -> io::Result<()> {
    // Changing a value and changing it back leaves nothing to write.
    if settings.values == settings.saved {
        return Ok(());
    }
    let existing = fs.read(path).ok().and_then(|b| String::from_utf8(b).ok()).unwrap_or_default();
    store::write(fs, path, settings.merge(&existing).as_bytes())?;
    settings.saved = settings.values.clone();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ON_OFF: &[Choice] = &[Choice::new("off", "Off").muted(), Choice::new("on", "On")];
    const PORT: Row = Row {
        key: "ftp_port",
        section: Section::Connections,
        label: "FTP port",
        hint: None,
        choices: &[Choice::new("2121", "2121"), Choice::new("2122", "2122"), Choice::new("21", "21")],
        confirm: false,
    };
    const EXPERT: Row =
        Row { key: "expert_mode", section: Section::FileOperations, label: "Expert mode", hint: None, choices: ON_OFF, confirm: true };
    const MOTION: Row = Row { key: "motion", section: Section::Display, label: "Motion", hint: None, choices: ON_OFF, confirm: false };

    #[test]
    fn rows_list_by_section_then_registration() {
        let mut s = Settings::default();
        s.register(PORT);
        s.register(EXPERT);
        s.register(MOTION);
        s.register(Row { key: "ftp_open", ..PORT });
        let keys: Vec<&str> = s.rows().iter().map(|r| r.key).collect();
        assert_eq!(keys, ["motion", "expert_mode", "ftp_port", "ftp_open"]);
        s.register(Row { label: "Port", ..PORT });
        assert_eq!(s.rows().len(), 4);
        assert_eq!(s.rows()[2].label, "Port");
    }

    #[test]
    fn values_default_to_the_first_choice_and_ignore_junk() {
        let mut s = Settings::parse("ftp_port = \"1337\"\nmotion = on\n");
        s.register(PORT);
        s.register(MOTION);
        assert_eq!(s.get("ftp_port"), "2121");
        assert_eq!(s.get("motion"), "on");
        assert_eq!(s.get("nobody"), "");
    }

    #[test]
    fn step_changes_or_asks_first() {
        let mut s = Settings::default();
        s.register(PORT);
        s.register(EXPERT);
        assert_eq!(s.step(1, -1), Some(Event::Changed { key: "ftp_port", value: "21" }));
        assert_eq!(s.get("ftp_port"), "21");
        assert_eq!(s.step(0, 1), Some(Event::Confirm { key: "expert_mode", value: "on" }));
        assert_eq!(s.get("expert_mode"), "off");
        assert!(s.set("expert_mode", "on"));
        assert!(!s.set("expert_mode", "maybe"));
        assert_eq!(s.step(9, 1), None);
    }

    #[test]
    fn merge_keeps_other_lines_and_replaces_ours() {
        let mut s = Settings::parse("");
        s.register(PORT);
        s.set("ftp_port", "2122");
        let text = "# by hand\ntheme = \"light\"\nftp_port = \"21\"\nftp_port = \"21\"\n";
        let merged = s.merge(text);
        assert_eq!(merged, "# by hand\ntheme = \"light\"\nftp_port = \"2122\"\n");
        let mut back = Settings::parse(&merged);
        back.register(PORT);
        assert_eq!(back.get("ftp_port"), "2122");
    }

    #[test]
    fn quotes_round_trip() {
        let mut s = Settings::parse("");
        s.values.insert("name".into(), "a \"b\" \\c".into());
        let t = s.merge("");
        assert_eq!(Settings::parse(&t).values["name"], "a \"b\" \\c");
    }

    #[test]
    fn save_writes_only_after_a_change_and_survives_a_reload() {
        let dir = std::env::temp_dir().join(format!("vdst-settings-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.toml").to_string_lossy().into_owned();
        let mut fs = store::Disk;
        let mut s = Settings::default();
        s.register(MOTION);
        load(&mut fs, &path, &mut s);
        save(&mut fs, &path, &mut s).unwrap();
        assert!(!std::path::Path::new(&path).exists());
        s.set("motion", "on");
        s.set("motion", "off");
        save(&mut fs, &path, &mut s).unwrap();
        assert!(!std::path::Path::new(&path).exists(), "saved a change that was undone");
        s.set("motion", "on");
        save(&mut fs, &path, &mut s).unwrap();
        let mut again = Settings::default();
        again.register(MOTION);
        load(&mut fs, &path, &mut again);
        assert_eq!(again.get("motion"), "on");
        // A torn save leaves a .tmp; the next load drops it and keeps the file.
        std::fs::write(format!("{path}.tmp"), "motion = \"of").unwrap();
        let mut after = Settings::default();
        after.register(MOTION);
        load(&mut fs, &path, &mut after);
        assert_eq!(after.get("motion"), "on");
        assert!(!std::path::Path::new(&format!("{path}.tmp")).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
