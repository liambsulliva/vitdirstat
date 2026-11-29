//! The hold-to-confirm length the delete and Expert mode confirms use.
//! Expert mode itself is a Settings row (see `ops::register`).

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpSettings {
    /// How long × is held to confirm a delete.
    pub hold_ms: u32,
}

impl Default for OpSettings {
    fn default() -> OpSettings {
        OpSettings { hold_ms: 1500 }
    }
}

impl OpSettings {
    /// Expert mode takes twice the usual hold, and never less than 3 s.
    pub fn expert_hold_ms(&self) -> u32 {
        (self.hold_ms * 2).max(3000)
    }
}
