//! Settings, as the mockup's `Settings.svelte` lists them. So far only the
//! Connections rows: FTP sign-in, FTP port and ur0 over FTP. They're kept
//! in `settings.toml` as `key = value` lines; other keys in the file stay
//! as they are.

use vitdirstat_core::text::{BODY, HEADING, SMALL};
use vitdirstat_core::{Rect, palette};

use super::App;
use super::connect::{hints, panel};
use crate::ftp::{DEFAULT_PORT, PORTS, Ur0Access};

pub(super) const ROWS: usize = 3;
const W: i32 = 560;
const ROW_H: i32 = 48;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FtpSettings {
    pub port: u16,
    /// Open mode: no PIN, like VitaShell.
    pub open: bool,
    pub ur0: Ur0Access,
}

impl Default for FtpSettings {
    fn default() -> FtpSettings {
        FtpSettings { port: DEFAULT_PORT, open: false, ur0: Ur0Access::Hidden }
    }
}

impl FtpSettings {
    /// ← or → on `row`.
    pub(super) fn step(&mut self, row: usize, dir: i32) {
        match row {
            0 => self.open = !self.open,
            1 => {
                let n = PORTS.len() as i32;
                let i = PORTS.iter().position(|&p| p == self.port).map_or(0, |i| i as i32);
                self.port = PORTS[((i + dir).rem_euclid(n)) as usize];
            }
            _ => {
                self.ur0 = match self.ur0 {
                    Ur0Access::Hidden => Ur0Access::ReadOnly,
                    Ur0Access::ReadOnly => Ur0Access::Hidden,
                }
            }
        }
    }

    fn row(&self, row: usize) -> (&'static str, String) {
        match row {
            0 => ("FTP sign-in", if self.open { "Open, no PIN" } else { "PIN" }.into()),
            1 => ("FTP port", self.port.to_string()),
            _ => ("ur0 over FTP", if self.ur0 == Ur0Access::Hidden { "Hidden" } else { "Read-only" }.into()),
        }
    }

    /// Reads the FTP keys from `settings.toml`; anything missing or
    /// unreadable keeps its default.
    pub fn parse(text: &str) -> FtpSettings {
        let mut s = FtpSettings::default();
        for (key, value) in text.lines().filter_map(|l| l.split_once('=')) {
            let value = value.trim().trim_matches('"');
            match key.trim() {
                "ftp_port" => {
                    if let Ok(p) = value.parse() {
                        if PORTS.contains(&p) {
                            s.port = p;
                        }
                    }
                }
                "ftp_open" => s.open = value == "true",
                "ftp_ur0" => s.ur0 = if value == "read-only" { Ur0Access::ReadOnly } else { Ur0Access::Hidden },
                _ => {}
            }
        }
        s
    }

    /// `existing` with the FTP keys set to these values.
    pub fn merge(&self, existing: &str) -> String {
        let ours = ["ftp_port", "ftp_open", "ftp_ur0"];
        let mut out: String = existing
            .lines()
            .filter(|l| !l.split_once('=').is_some_and(|(k, _)| ours.contains(&k.trim())))
            .map(|l| format!("{l}\n"))
            .collect();
        let ur0 = if self.ur0 == Ur0Access::ReadOnly { "read-only" } else { "hidden" };
        out.push_str(&format!("ftp_port = {}\nftp_open = {}\nftp_ur0 = \"{ur0}\"\n", self.port, self.open));
        out
    }
}

pub(super) fn draw(app: &mut App) {
    let running = app.connect.ftp.is_some();
    let note_h = if running { 8 + 18 } else { 0 };
    let inside = panel(app, W, 2 + 60 + 1 + 32 + ROWS as i32 * ROW_H + note_h + 16 + 1 + 12 + 23 + 12);
    let (x, right) = (inside.x + 24, inside.right() - 24);
    let y = app.baseline(inside.y + 16, 28.0, HEADING.bold());
    app.text(x, y, "Settings", HEADING.bold(), palette::FG);
    app.fill(Rect::new(inside.x, inside.y + 60, inside.w, 1), palette::BORDER);
    let mut top = inside.y + 61;
    let y = app.baseline(top + 12, 18.0, SMALL);
    app.text(x, y, "Connections", SMALL, palette::FG_MUTED);
    top += 32;
    let settings = app.connect.settings;
    for row in 0..ROWS {
        let ground = if row == app.connect.settings_row { palette::HOVER } else { palette::BG };
        app.fill(Rect::new(inside.x, top, inside.w, ROW_H), ground);
        let (label, value) = settings.row(row);
        let y = app.baseline(top, ROW_H as f32, BODY);
        app.text_on(x, y, label, BODY, palette::FG, ground);
        let w = app.width(&value, BODY);
        app.text_on(right - w, y, &value, BODY, palette::FG, ground);
        top += ROW_H;
    }
    if running {
        let y = app.baseline(top + 8, 18.0, SMALL);
        app.text(x, y, "Changes apply the next time FTP starts.", SMALL, palette::FG_MUTED);
    }
    hints(app, inside, &[("×", "Change"), ("○", "Close")]);
    app.dirty = true;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_round_trip() {
        assert_eq!(FtpSettings::parse(""), FtpSettings::default());
        let s = FtpSettings { port: 2122, open: true, ur0: Ur0Access::ReadOnly };
        assert_eq!(FtpSettings::parse(&s.merge("")), s);
    }

    #[test]
    fn merge_keeps_other_keys_and_replaces_ours() {
        let text = "theme = \"light\"\nftp_port = 21\n";
        let merged = FtpSettings::default().merge(text);
        assert!(merged.starts_with("theme = \"light\"\n"));
        assert_eq!(merged.matches("ftp_port").count(), 1);
        assert!(merged.contains("ftp_port = 2121"));
    }

    #[test]
    fn unknown_ports_fall_back() {
        assert_eq!(FtpSettings::parse("ftp_port = 1337").port, DEFAULT_PORT);
    }

    #[test]
    fn steps_cycle() {
        let mut s = FtpSettings::default();
        s.step(1, -1);
        assert_eq!(s.port, 21);
        s.step(1, 1);
        assert_eq!(s.port, 2121);
        s.step(0, 1);
        assert!(s.open);
        s.step(2, 1);
        assert_eq!(s.ur0, Ur0Access::ReadOnly);
    }
}
