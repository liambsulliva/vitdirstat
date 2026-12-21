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

/// The D-pad, which repeats while held so a list or the map can be scrubbed.
const DIRECTIONS: u32 = 0x0010 | 0x0040 | 0x0080 | 0x0020;
/// How long a direction is held before it repeats, in ms.
pub const REPEAT_AFTER: u32 = 300;
/// The time between repeats, in ms.
pub const REPEAT_EVERY: u32 = 50;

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
    /// The direction pressed last, while it's held, and when it next repeats.
    repeat: Option<(u32, u32)>,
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
                let down = buttons & bit != 0;
                out.push(Edge { bit, down, at });
                if down && bit & DIRECTIONS != 0 {
                    self.repeat = Some((bit, at + REPEAT_AFTER));
                } else if !down && self.repeat.is_some_and(|(held, _)| held == bit) {
                    self.repeat = None;
                }
            }
        }
        self.held = buttons;
    }

    /// Another press of the held direction, once it's due at `at`. The
    /// caller asks only after the last press was taken, so a slow frame
    /// can't stack repeats that run on after the button is let go.
    pub fn repeat(&mut self, at: u32) -> Option<Edge> {
        let (bit, due) = self.repeat?;
        if at < due {
            return None;
        }
        self.repeat = Some((bit, at + REPEAT_EVERY));
        Some(Edge { bit, down: true, at })
    }
}

/// Whether an input `age_ms` old when the frame loop takes it is stale:
/// one that sat through a stall the app didn't cause, such as the system
/// menu, and would act long after the person pressed. Time spent in the
/// app's own last frame (`gap_ms`, since the loop last took inputs)
/// doesn't count against it, so a slow frame never loses a press.
pub fn is_stale(age_ms: u32, gap_ms: u32, limit_ms: u32) -> bool {
    age_ms > gap_ms.saturating_add(limit_ms)
}

/// When the map follows a running scan. A live update recomputes the
/// colour classes and the layout of a growing tree, which takes hundreds
/// of milliseconds on a big card, so it waits for a pause in the input and
/// runs at most a seventh of the time.
#[cfg_attr(not(target_os = "vita"), allow(dead_code))]
pub struct LivePacer {
    last: Option<std::time::Instant>,
    cost: std::time::Duration,
}

pub const LIVE_MIN_GAP: std::time::Duration = std::time::Duration::from_millis(700);
/// Quiet time after an input before a live update may run.
pub const LIVE_QUIET: std::time::Duration = std::time::Duration::from_secs(1);
/// A live update may take this share of the frame thread's time, at most:
/// the gap after it is this many times its cost.
const LIVE_COST_FACTOR: u32 = 6;

#[cfg_attr(not(target_os = "vita"), allow(dead_code))]
impl LivePacer {
    pub fn new() -> LivePacer {
        LivePacer { last: None, cost: std::time::Duration::ZERO }
    }

    pub fn due(&self, now: std::time::Instant, last_input: std::time::Instant) -> bool {
        if now.saturating_duration_since(last_input) < LIVE_QUIET {
            return false;
        }
        let gap = LIVE_MIN_GAP.max(self.cost * LIVE_COST_FACTOR);
        self.last.is_none_or(|t| now.saturating_duration_since(t) >= gap)
    }

    /// A live update finished at `now` after `cost`.
    pub fn ran(&mut self, now: std::time::Instant, cost: std::time::Duration) {
        self.last = Some(now);
        self.cost = cost;
    }
}

/// The pad thread's priority: one step above the thread that starts it (a
/// lower number is a higher priority; 64 is the highest a user thread may
/// have). That's enough to preempt the frame thread, which the Vita doesn't
/// share a core with at equal priority, without ranking the pad thread far
/// above anything else on the system.
pub fn pad_priority(start: i32) -> i32 {
    (start - 1).max(64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pad_thread_sits_just_above_the_frame_thread() {
        // Run 5 logged 159 for the frame thread's priority.
        assert_eq!(pad_priority(159), 158);
        assert_eq!(pad_priority(64), 64);
        assert_eq!(pad_priority(10), 64);
    }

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

    /// The downs a held button gives, sampled every 4 ms until `until`.
    fn repeats(timeline: &[(u32, u32)], until: u32) -> Vec<(u32, u32)> {
        let mut s = Sampler::default();
        let mut out = Vec::new();
        let mut state = 0;
        for t in (0..=until).step_by(4) {
            if let Some(&(_, b)) = timeline.iter().rev().find(|(at, _)| *at <= t) {
                state = b;
            }
            s.sample(state, t, &mut out);
            out.extend(s.repeat(t));
        }
        out.iter().filter(|e| e.down).map(|e| (e.bit, e.at)).collect()
    }

    #[test]
    fn a_held_direction_repeats_until_let_go() {
        let downs = repeats(&[(0, UP), (500, 0)], 700);
        let at: Vec<u32> = downs.iter().map(|d| d.1).collect();
        assert_eq!(at, [0, 300, 352, 404, 456], "a press, then one every 50 ms after 300 ms");
        assert_eq!(repeats(&[(0, UP), (150, 0)], 700).len(), 1, "a tap never repeats");
    }

    #[test]
    fn only_directions_repeat_and_only_the_last_one_pressed() {
        assert_eq!(repeats(&[(0, CROSS), (800, 0)], 900).len(), 1, "× stays one press");
        let downs = repeats(&[(0, UP), (100, UP | 0x0040), (600, UP), (700, 0)], 800);
        assert!(downs.iter().filter(|d| d.1 > 100).all(|d| d.0 == 0x0040), "{downs:?}");
        assert_eq!(downs.iter().filter(|d| d.1 >= 600).count(), 0, "letting go of ↓ stops it, even with ↑ held");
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

    #[test]
    fn a_slow_frame_never_makes_a_press_stale() {
        // A press queued 450 ms ago, while the last frame took 500 ms.
        assert!(!is_stale(450, 500, 400));
        // The same press after a 16 ms frame sat somewhere else: stale.
        assert!(is_stale(450, 16, 400));
        assert!(!is_stale(400, 0, 400));
    }

    #[test]
    fn live_updates_wait_for_quiet_and_scale_with_their_cost() {
        use std::time::{Duration, Instant};
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);
        let mut p = LivePacer::new();
        let input = t0;
        assert!(!p.due(ms(500), input), "ran during input");
        assert!(p.due(ms(1000), input));
        // An update that cost 350 ms waits 2.1 s for the next.
        p.ran(ms(1350), Duration::from_millis(350));
        assert!(!p.due(ms(2000), input));
        assert!(!p.due(ms(3400), input));
        assert!(p.due(ms(3450), input));
        // A cheap one waits the minimum.
        p.ran(ms(3500), Duration::from_millis(10));
        assert!(!p.due(ms(4199), input));
        assert!(p.due(ms(4200), input));
        // A press holds them off again.
        assert!(!p.due(ms(4300), ms(4000)));
    }
}
