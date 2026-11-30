//! Which file operations the protection rules allow. The same checks back
//! the menus, the engine and, later, FTP and USB.
//!
//! - Copying from anything is allowed: it changes nothing.
//! - Removing, moving, renaming or replacing an item needs its protection
//!   to be Safe or Caution. Expert mode turns Locked and Uninstall only
//!   into Caution.
//! - Making something new inside a folder is allowed anywhere writable, so
//!   a plugin can still go into `ux0:tai`; replacing what is there is a
//!   change and follows the rule above.
//! - ur0 is read-only, even in Expert mode.
//! - VitDirStat's own folder holds the journal, so no operation touches
//!   it, apart from the engine's staging inside it.

use crate::rules::{Protection, Rules, Subject, note};

use super::paths::{device, is_inside, parent};

/// The device no operation writes to.
pub const READ_ONLY_DEVICE: &str = "ur0";
/// VitDirStat's data folder: the journal, the cache and the staging.
pub const OWN_DATA: &str = "ux0:data/VitDirStat";

/// Why an operation isn't allowed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Denied {
    /// On ur0.
    ReadOnly,
    /// VitDirStat's own folder or something in it.
    OwnData,
    /// A device root such as `ux0:`.
    DeviceRoot,
    /// Locked, with the rule's explanation, a clause that may be empty.
    Locked(String),
    /// Uninstall only, with the rule's explanation, a clause that may be
    /// empty.
    Managed(String),
    /// The device is out of reach for now, with the reason, such as
    /// "ux0 is connected over USB."
    Unavailable(String),
    /// A folder holding an item that can't change. Carries that item's
    /// path and why.
    Holds(String, Box<Denied>),
}

impl Denied {
    /// One sentence for a menu note, a toast or the summary.
    pub fn sentence(&self) -> String {
        let explained = |p: Protection, explain: &str| note(p, Some(explain), false).map(|n| n.sentence()).unwrap_or_default();
        match self {
            Denied::ReadOnly => "ur0 is read-only, even in Expert mode.".into(),
            Denied::OwnData => "VitDirStat keeps its journal and cache here.".into(),
            Denied::DeviceRoot => "A whole device can't be changed.".into(),
            Denied::Locked(explain) => explained(Protection::Never, explain),
            Denied::Managed(explain) => explained(Protection::Managed, explain),
            Denied::Unavailable(reason) => reason.clone(),
            Denied::Holds(path, why) => match why.as_ref() {
                Denied::OwnData => format!("It holds {path}, where VitDirStat keeps its journal and cache."),
                Denied::Locked(explain) if !explain.trim().is_empty() => {
                    format!("It holds {path}, which is locked because {}.", explain.trim())
                }
                Denied::Locked(_) => format!("It holds {path}, which is locked."),
                Denied::Managed(_) => format!("It holds {path}, which only Uninstall can remove."),
                _ => format!("It holds {path}, which can't change."),
            },
        }
    }
}

/// A warning to show before a change that is allowed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Warning {
    /// The bold start of the sentence, such as "Deleting it is permanent."
    /// for a Caution item or "Expert mode" for one only Expert mode
    /// unlocks. With `text` after a space, it reads as one sentence.
    pub lead: &'static str,
    pub text: String,
}

pub struct Access<'a> {
    pub rules: &'a Rules,
    pub expert: bool,
    /// Devices that are out of reach for now, such as one the computer
    /// holds over USB, with the reason to show.
    pub unavailable: Vec<(String, String)>,
}

impl<'a> Access<'a> {
    pub fn new(rules: &'a Rules, expert: bool) -> Access<'a> {
        Access { rules, expert, unavailable: Vec::new() }
    }

    fn reachable(&self, path: &str) -> Result<(), Denied> {
        let dev = device(path);
        match self.unavailable.iter().find(|(d, _)| d.eq_ignore_ascii_case(dev)) {
            Some((_, reason)) => Err(Denied::Unavailable(reason.clone())),
            None => Ok(()),
        }
    }

    fn writable(&self, path: &str) -> Result<(), Denied> {
        self.reachable(path)?;
        if device(path).eq_ignore_ascii_case(READ_ONLY_DEVICE) {
            return Err(Denied::ReadOnly);
        }
        if is_inside(path, OWN_DATA) {
            return Err(Denied::OwnData);
        }
        Ok(())
    }

    /// Whether `path` may be read, as the source of a copy.
    pub fn read(&self, path: &str) -> Result<(), Denied> {
        self.reachable(path)
    }

    /// Whether `path` may be removed, moved, renamed or replaced. `Ok`
    /// carries the warning to show first, if any. This looks at the item
    /// alone; [`super::Job`] also checks everything inside a folder.
    pub fn change(&self, path: &str, is_dir: bool) -> Result<Option<Warning>, Denied> {
        if parent(path).is_none() {
            return Err(Denied::DeviceRoot);
        }
        // Nor can a folder that holds VitDirStat's.
        if is_inside(OWN_DATA, path) && !is_inside(path, OWN_DATA) {
            return Err(Denied::Holds(OWN_DATA.into(), Box::new(Denied::OwnData)));
        }
        self.writable(path)?;
        let c = self.rules.classify(&Subject::new(path, is_dir));
        let explain = c.protection_rule.and_then(|r| self.rules.rules()[r].explain.clone());
        let warning = |p| note(p, explain.as_deref(), self.expert).map(|n| Warning { lead: n.lead, text: n.text });
        match c.protection {
            Protection::Safe => Ok(None),
            Protection::Caution => Ok(warning(Protection::Caution)),
            Protection::Managed | Protection::Never if self.expert => Ok(warning(c.protection)),
            Protection::Managed => Err(Denied::Managed(explain.unwrap_or_default())),
            Protection::Never => Err(Denied::Locked(explain.unwrap_or_default())),
        }
    }

    /// Whether a new file or folder may be made inside `folder`.
    pub fn create_in(&self, folder: &str) -> Result<(), Denied> {
        self.writable(folder)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_and_expert_mode() {
        let rules = Rules::builtin();
        let normal = Access::new(&rules, false);
        let expert = Access::new(&rules, true);
        assert!(matches!(normal.change("ux0:tai/config.txt", false), Err(Denied::Locked(_))));
        assert!(matches!(normal.change("ux0:tai", true), Err(Denied::Locked(_))));
        assert_eq!(expert.change("ux0:tai/config.txt", false).unwrap().unwrap().lead, "Expert mode");
        assert!(matches!(normal.change("ux0:app/ABCD00001", true), Err(Denied::Managed(_))));
        assert_eq!(expert.change("ux0:app/ABCD00001", true).unwrap().unwrap().lead, "Expert mode");
        assert_eq!(expert.change("ur0:tai/config.txt", false), Err(Denied::ReadOnly));
        assert_eq!(expert.change("ur0:temp/x", false), Err(Denied::ReadOnly));
        assert_eq!(expert.create_in("ur0:temp"), Err(Denied::ReadOnly));
        assert_eq!(normal.change("ux0:", true), Err(Denied::DeviceRoot));
        assert_eq!(expert.change("ux0:data/VitDirStat/cache-ux0.bin", false), Err(Denied::OwnData));
        assert_eq!(expert.change("ux0:data/vitdirstat", true), Err(Denied::OwnData));
        assert_eq!(expert.change("ux0:data", true), Err(Denied::Holds(OWN_DATA.into(), Box::new(Denied::OwnData))));
        assert_eq!(normal.create_in("ux0:data/VitDirStat"), Err(Denied::OwnData));
        // A plugin can go into ux0:tai, even without Expert mode.
        assert_eq!(normal.create_in("ux0:tai"), Ok(()));
        assert_eq!(normal.read("ur0:tai/config.txt"), Ok(()));
        assert!(normal.change("ux0:data/somegame/save.bin", false).is_ok());
        assert!(normal.change("uma0:data", true).is_ok());
    }

    #[test]
    fn unavailable_devices() {
        let rules = Rules::builtin();
        let mut a = Access::new(&rules, false);
        a.unavailable.push(("ux0".into(), "ux0 is connected over USB.".into()));
        let usb = Err(Denied::Unavailable("ux0 is connected over USB.".into()));
        assert_eq!(a.read("ux0:music/a.mp3"), usb);
        assert_eq!(a.create_in("ux0:music"), usb);
        assert_eq!(a.change("ux0:music/a.mp3", false).map(|_| ()), usb);
        assert_eq!(a.read("uma0:music/a.mp3"), Ok(()));
        assert_eq!(usb.unwrap_err().sentence(), "ux0 is connected over USB.");
    }

    #[test]
    fn sentences() {
        assert_eq!(Denied::ReadOnly.sentence(), "ur0 is read-only, even in Expert mode.");
        let held = Denied::Holds("ux0:x/tai".into(), Box::new(Denied::Locked("it matters".into())));
        assert_eq!(held.sentence(), "It holds ux0:x/tai, which is locked because it matters.");
    }
}
