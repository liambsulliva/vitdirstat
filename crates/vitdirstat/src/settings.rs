//! The settings saved in `ux0:data/VitDirStat/settings.toml`: one
//! `key = value` per line. Unknown keys are kept, so settings other
//! features add survive a save from this version.

pub const SETTINGS_PATH: &str = "ux0:data/VitDirStat/settings.toml";

/// The hold-to-confirm lengths Settings steps through, in milliseconds.
pub const HOLD_STEPS: [u32; 5] = [1000, 1500, 2000, 3000, 4000];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    /// Locked and Uninstall only become Caution, except on ur0.
    pub expert: bool,
    /// How long × is held to confirm a delete.
    pub hold_ms: u32,
    /// Lines this version doesn't know, written back as they were.
    other: Vec<String>,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings { expert: false, hold_ms: 1500, other: Vec::new() }
    }
}

#[cfg_attr(not(target_os = "vita"), allow(dead_code))]
impl Settings {
    pub fn parse(text: &str) -> Settings {
        let mut s = Settings::default();
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                if !line.trim().is_empty() {
                    s.other.push(line.to_string());
                }
                continue;
            };
            match (key.trim(), value.trim()) {
                ("expert", v) => s.expert = v == "true",
                ("hold_ms", v) => {
                    if let Some(ms) = v.parse::<u32>().ok().filter(|ms| HOLD_STEPS.contains(ms)) {
                        s.hold_ms = ms;
                    }
                }
                _ => s.other.push(line.to_string()),
            }
        }
        s
    }

    pub fn to_text(&self) -> String {
        let mut out = format!("expert = {}\nhold_ms = {}\n", self.expert, self.hold_ms);
        for line in &self.other {
            out.push_str(line);
            out.push('\n');
        }
        out
    }

    /// Expert mode takes twice the usual hold, and never less than 3 s.
    pub fn expert_hold_ms(&self) -> u32 {
        (self.hold_ms * 2).max(3000)
    }

    /// The next or previous hold length.
    pub fn step_hold(&mut self, dir: i32) {
        let i = HOLD_STEPS.iter().position(|&ms| ms == self.hold_ms).unwrap_or(1) as i32;
        self.hold_ms = HOLD_STEPS[(i + dir).clamp(0, HOLD_STEPS.len() as i32 - 1) as usize];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_keeps_unknown_lines() {
        let s = Settings::parse("expert = true\nftp_port = 2121\n# note\nhold_ms = 3000\n");
        assert!(s.expert);
        assert_eq!(s.hold_ms, 3000);
        assert_eq!(Settings::parse(&s.to_text()), s);
        assert!(s.to_text().contains("ftp_port = 2121"));
        assert_eq!(Settings::parse("hold_ms = 7"), Settings::default());
        assert_eq!(Settings::parse("garbage\u{0}"), Settings { other: vec!["garbage\u{0}".into()], ..Settings::default() });
        let mut s = Settings::default();
        s.step_hold(1);
        assert_eq!(s.hold_ms, 2000);
        s.step_hold(9);
        assert_eq!(s.hold_ms, 4000);
        assert_eq!(s.expert_hold_ms(), 8000);
        assert_eq!(Settings::default().expert_hold_ms(), 3000);
    }
}
