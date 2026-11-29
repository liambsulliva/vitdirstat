//! Button presses from samples of the pad's state.
//!
//! SDL reads the buttons once per frame. A press and release that both
//! fall inside one slow frame, such as a 50 ms tap while a 120 ms redraw
//! runs, never shows up. The Vita frontend samples the buttons every few
//! milliseconds on a thread of its own and turns each change into an
//! [`Edge`] here, so every press reaches the app in order.

/// The buttons the app reads, as `SceCtrlButtons` bits, in the order a
/// sample's simultaneous changes are reported.
pub const TRACKED: [u32; 14] = [
    0x0010, // up
    0x0040, // down
    0x0080, // left
    0x0020, // right
    0x4000, // cross
    0x2000, // circle
    0x1000, // triangle
    0x8000, // square
    0x0008, // start
    0x0001, // select
    0x0100, // L (handheld L, PS TV L2)
    0x0200, // R (handheld R, PS TV R2)
    0x0400, // PS TV L1
    0x0800, // PS TV R1
];

/// One button going down or up, at `at` (the frontend's clock, in ms).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Edge {
    pub bit: u32,
    pub down: bool,
    pub at: u32,
}

/// Turns successive samples into edges.
#[derive(Default)]
pub struct Sampler {
    held: u32,
}

impl Sampler {
    /// The tracked buttons down at the last sample.
    pub fn held(&self) -> u32 {
        self.held
    }

    /// The edges between the last sample and `buttons`, taken at `at`.
    pub fn sample(&mut self, buttons: u32, at: u32, out: &mut Vec<Edge>) {
        let changed = (self.held ^ buttons) & TRACKED.iter().fold(0, |m, b| m | b);
        if changed == 0 {
            return;
        }
        for &bit in &TRACKED {
            if changed & bit != 0 {
                out.push(Edge { bit, down: buttons & bit != 0, at });
            }
        }
        self.held = buttons;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CROSS: u32 = 0x4000;
    const UP: u32 = 0x0010;

    /// A 4 ms sampler over a timeline of (time, buttons) changes.
    fn run(timeline: &[(u32, u32)], until: u32) -> Vec<Edge> {
        run_every(timeline, until, 4)
    }

    fn run_every(timeline: &[(u32, u32)], until: u32, every: usize) -> Vec<Edge> {
        let mut s = Sampler::default();
        let mut out = Vec::new();
        let mut state = 0;
        let mut next = timeline.iter().peekable();
        for t in (0..=until).step_by(every) {
            while let Some(&&(at, b)) = next.peek() {
                if at > t {
                    break;
                }
                state = b;
                next.next();
            }
            s.sample(state, t, &mut out);
        }
        out
    }

    #[test]
    fn a_tap_shorter_than_a_slow_frame_is_kept() {
        // 35 ms down: a 120 ms frame would see neither end.
        let edges = run(&[(10, CROSS), (45, 0)], 200);
        assert_eq!(edges.iter().filter(|e| e.down).count(), 1);
        assert_eq!(edges.len(), 2);
    }

    /// The idle rate the pad thread backs off to still sees a quick tap.
    #[test]
    fn a_tap_is_kept_at_the_idle_rate_too() {
        for start in 0..16 {
            let edges = run_every(&[(start, CROSS), (start + 35, 0)], 200, 16);
            assert_eq!(edges.iter().filter(|e| e.down).count(), 1, "tap at {start} ms");
        }
    }

    #[test]
    fn the_same_button_twice_in_one_frame_is_two_presses() {
        let edges = run(&[(0, UP), (35, 0), (70, UP), (105, 0)], 150);
        let downs: Vec<u32> = edges.iter().filter(|e| e.down).map(|e| e.at).collect();
        assert_eq!(downs.len(), 2, "{edges:?}");
        assert!(downs[0] < downs[1]);
    }

    #[test]
    fn two_buttons_at_once_are_each_reported() {
        let edges = run(&[(0, UP | CROSS), (40, CROSS), (80, 0)], 120);
        assert_eq!(edges.iter().filter(|e| e.down).count(), 2);
        assert_eq!(edges.iter().filter(|e| !e.down).count(), 2);
    }

    #[test]
    fn untracked_bits_are_ignored() {
        let edges = run(&[(0, 0x10000), (40, 0)], 80);
        assert!(edges.is_empty());
    }

    /// The spam section's bursts: holds of 35 to 60 ms and gaps of 30 to
    /// 50 ms, every press seen exactly once.
    #[test]
    fn fast_bursts_lose_and_double_nothing() {
        let mut timeline = Vec::new();
        let mut t = 0;
        let buttons = [UP, CROSS, 0x0040, 0x2000, 0x0008, 0x0100];
        for i in 0..120u32 {
            let hold = 35 + (i * 7) % 26;
            let gap = 30 + (i * 11) % 21;
            timeline.push((t, buttons[(i % 6) as usize]));
            timeline.push((t + hold, 0));
            t += hold + gap;
        }
        let edges = run(&timeline, t + 10);
        assert_eq!(edges.iter().filter(|e| e.down).count(), 120);
    }
}
