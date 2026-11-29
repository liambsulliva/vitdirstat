//! What the file operations need from the settings: Expert mode and the
//! hold-to-confirm length. Settings itself (its screen and
//! `settings.toml`) belongs to another module; it registers these rows
//! and saves them when the app sends `Request::SaveSettings`.

/// The hold-to-confirm lengths, in milliseconds.
#[allow(dead_code)]
pub const HOLD_STEPS: [u32; 5] = [1000, 1500, 2000, 3000, 4000];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpSettings {
    /// Locked and Uninstall only become Caution, except on ur0.
    pub expert: bool,
    /// How long × is held to confirm a delete.
    pub hold_ms: u32,
}

impl Default for OpSettings {
    fn default() -> OpSettings {
        OpSettings { expert: false, hold_ms: 1500 }
    }
}

impl OpSettings {
    /// Expert mode takes twice the usual hold, and never less than 3 s.
    pub fn expert_hold_ms(&self) -> u32 {
        (self.hold_ms * 2).max(3000)
    }

    /// The next or previous hold length.
    #[allow(dead_code)]
    pub fn step_hold(&mut self, dir: i32) {
        let i = HOLD_STEPS.iter().position(|&ms| ms == self.hold_ms).unwrap_or(1) as i32;
        self.hold_ms = HOLD_STEPS[(i + dir).clamp(0, HOLD_STEPS.len() as i32 - 1) as usize];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hold_lengths() {
        let mut s = OpSettings::default();
        s.step_hold(1);
        assert_eq!(s.hold_ms, 2000);
        s.step_hold(9);
        assert_eq!(s.hold_ms, 4000);
        assert_eq!(s.expert_hold_ms(), 8000);
        assert_eq!(OpSettings::default().expert_hold_ms(), 3000);
    }
}
