//! Client paths and what a client may do with them.
//!
//! The root `/` lists the devices. `/ux0:/data/a.txt` is `ux0:data/a.txt`
//! on the Vita. `..` can't climb above the root.

use vitdirstat_core::Rules;
use vitdirstat_core::fileop::{OWN_DATA, is_inside};
use vitdirstat_core::rules::{Protection, Subject};

use crate::usb::lock;

/// How ur0 shows over FTP. It's never writable.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Ur0Access {
    #[default]
    Hidden,
    ReadOnly,
}

/// Why a command was refused, as the `550` reply says it.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Denied {
    NotFound,
    Usb(String),
    ReadOnly(String),
    Locked,
    /// VitDirStat's own folder, or a folder that holds it.
    OwnData,
}

impl Denied {
    pub(crate) fn text(&self) -> String {
        match self {
            Denied::NotFound => "No such file or folder.".into(),
            Denied::Usb(dev) => format!("{dev} is connected over USB."),
            Denied::ReadOnly(dev) => format!("{dev} is read-only."),
            Denied::Locked => "Locked. VitDirStat protects this item.".into(),
            Denied::OwnData => "VitDirStat keeps its journal and settings here.".into(),
        }
    }
}

/// Resolves `arg` against the virtual `cwd` to a clean absolute virtual
/// path, or `None` when it would climb above the root.
pub(crate) fn resolve(cwd: &str, arg: &str) -> Option<String> {
    let base = if arg.starts_with('/') { "" } else { cwd };
    let mut segs: Vec<&str> = Vec::new();
    for seg in base.split('/').chain(arg.split('/')) {
        match seg {
            "" | "." => {}
            ".." => {
                segs.pop()?;
            }
            s => segs.push(s),
        }
    }
    Some(format!("/{}", segs.join("/")))
}

/// The Vita path for a virtual path: `/ux0:/a/b` is `ux0:a/b` and `/ux0:`
/// is `ux0:`. `None` for the root, or when the first segment isn't a
/// device.
pub(crate) fn to_real(vpath: &str) -> Option<String> {
    let rest = vpath.strip_prefix('/')?;
    let (dev, tail) = rest.split_once('/').unwrap_or((rest, ""));
    if !is_device(dev) {
        return None;
    }
    Some(format!("{dev}{tail}"))
}

/// `ux0:`, `uma0:`: one trailing colon and no other.
pub(crate) fn is_device(seg: &str) -> bool {
    seg.len() >= 2 && seg.ends_with(':') && !seg[..seg.len() - 1].contains(':')
}

/// The device part of a Vita path, with its colon.
pub(crate) fn device_of(real: &str) -> &str {
    real.find(':').map_or(real, |i| &real[..=i])
}

/// The rules for one session's paths.
pub(crate) struct Policy<'a> {
    pub(crate) devices: &'a [String],
    pub(crate) ur0: Ur0Access,
    pub(crate) rules: &'a Rules,
}

impl Policy<'_> {
    /// The devices the root lists.
    pub(crate) fn listed(&self) -> Vec<String> {
        self.devices.iter().filter(|d| self.device_ok(d).is_ok()).cloned().collect()
    }

    fn device_ok(&self, dev: &str) -> Result<(), Denied> {
        if !self.devices.iter().any(|d| d == dev) {
            return Err(Denied::NotFound);
        }
        if dev == "ur0:" && self.ur0 == Ur0Access::Hidden {
            return Err(Denied::NotFound);
        }
        lock::check(dev).map_err(|b| Denied::Usb(b.device))?;
        Ok(())
    }

    /// Reading `real` (listing, downloading, changing into it).
    pub(crate) fn read(&self, real: &str) -> Result<(), Denied> {
        self.device_ok(device_of(real))
    }

    /// Creating something new at `real`.
    pub(crate) fn write(&self, real: &str) -> Result<(), Denied> {
        let dev = device_of(real);
        self.device_ok(dev)?;
        if dev == "ur0:" {
            return Err(Denied::ReadOnly("ur0".into()));
        }
        if real == dev {
            return Err(Denied::Locked);
        }
        // The journal, settings and trace flag live here; a forged journal
        // or settings file would get past every other rule.
        if is_inside(real, OWN_DATA) {
            return Err(Denied::OwnData);
        }
        Ok(())
    }

    /// Deleting, renaming or overwriting `real`.
    pub(crate) fn change(&self, real: &str, is_dir: bool) -> Result<(), Denied> {
        self.write(real)?;
        // Renaming or removing `ux0:data` would take VitDirStat's folder
        // with it.
        if is_inside(OWN_DATA, real) {
            return Err(Denied::OwnData);
        }
        if self.rules.classify(&Subject::new(real, is_dir)).protection == Protection::Never {
            return Err(Denied::Locked);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_relative_and_absolute_paths() {
        assert_eq!(resolve("/", "ux0:").as_deref(), Some("/ux0:"));
        assert_eq!(resolve("/ux0:", "data").as_deref(), Some("/ux0:/data"));
        assert_eq!(resolve("/ux0:/data", "/uma0:/x").as_deref(), Some("/uma0:/x"));
        assert_eq!(resolve("/ux0:/data", "..").as_deref(), Some("/ux0:"));
        assert_eq!(resolve("/ux0:/data", "./a//b/").as_deref(), Some("/ux0:/data/a/b"));
    }

    #[test]
    fn cannot_climb_above_the_root() {
        assert_eq!(resolve("/", ".."), None);
        assert_eq!(resolve("/ux0:", "../../x"), None);
    }

    #[test]
    fn maps_to_vita_paths() {
        assert_eq!(to_real("/ux0:").as_deref(), Some("ux0:"));
        assert_eq!(to_real("/ux0:/data/a.txt").as_deref(), Some("ux0:data/a.txt"));
        assert_eq!(to_real("/"), None);
        assert_eq!(to_real("/data"), None);
        assert_eq!(device_of("uma0:a/b"), "uma0:");
    }

    fn policy(rules: &Rules, ur0: Ur0Access) -> Vec<Result<(), Denied>> {
        let devices = vec!["ux0:".to_string(), "uma0:".to_string(), "ur0:".to_string()];
        let p = Policy { devices: &devices, ur0, rules };
        vec![p.read("ur0:temp"), p.write("ur0:temp/a"), p.read("ux0:data"), p.change("ux0:tai/config.txt", false)]
    }

    #[test]
    fn ur0_is_hidden_then_read_only() {
        let _serial = lock::TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let rules = Rules::builtin();
        let r = policy(&rules, Ur0Access::Hidden);
        assert_eq!(r[0], Err(Denied::NotFound));
        let r = policy(&rules, Ur0Access::ReadOnly);
        assert_eq!(r[0], Ok(()));
        assert_eq!(r[1], Err(Denied::ReadOnly("ur0".into())));
    }

    #[test]
    fn locked_items_cannot_change() {
        let _serial = lock::TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let rules = Rules::builtin();
        assert_eq!(policy(&rules, Ur0Access::Hidden)[3], Err(Denied::Locked));
    }

    #[test]
    fn own_folder_is_read_only_whatever_the_case() {
        let rules = Rules::builtin();
        let devices = vec!["ux0:".to_string()];
        let p = Policy { devices: &devices, ur0: Ur0Access::Hidden, rules: &rules };
        let _serial = lock::TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(p.read("ux0:data/VitDirStat/log.txt"), Ok(()));
        assert_eq!(p.write("ux0:data/VitDirStat/settings.toml"), Err(Denied::OwnData));
        assert_eq!(p.write("ux0:DATA/vitdirstat/journal.bin"), Err(Denied::OwnData));
        assert_eq!(p.change("ux0:data/VitDirStat", true), Err(Denied::OwnData));
        assert_eq!(p.change("ux0:data", true), Err(Denied::OwnData));
        assert_eq!(p.write("ux0:data/VitDirStatX/a"), Ok(()));
        assert_eq!(p.change("ux0:data/other", true), Ok(()));
    }

    #[test]
    fn usb_device_is_out_of_reach() {
        let _serial = lock::TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let rules = Rules::builtin();
        let devices = vec!["ux0:".to_string(), "uma0:".to_string()];
        let p = Policy { devices: &devices, ur0: Ur0Access::Hidden, rules: &rules };
        let claim = lock::claim("ux0").unwrap();
        assert_eq!(p.read("ux0:data"), Err(Denied::Usb("ux0".into())));
        assert_eq!(p.listed(), vec!["uma0:".to_string()]);
        drop(claim);
        assert_eq!(p.read("ux0:data"), Ok(()));
    }
}
