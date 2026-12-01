//! Bounded retries for USB driver calls that answer "busy" while the USB
//! device controller (udcd) is still switching drivers.
//!
//! On the Vita, sceUsbstorVStorStart ran 52 ms after sceMtpIfStopDriver
//! returned 0 and answered SCE_UDCD_ERROR_DRIVER_IN_PROGRESS: MTP's driver
//! was still going off the controller. Restarting MTP right after USB
//! storage stopped answered 0x80543602 the same way. Neither is documented
//! as final, so both calls try again for a while before they give up.

/// `SCE_UDCD_ERROR_DRIVER_IN_PROGRESS` (psp2kern/udcd.h): another driver
/// is still starting or stopping on the controller.
pub const DRIVER_IN_PROGRESS: i32 = 0x8024_3006_u32 as i32;
/// What `sceMtpIfStartDriver` answered right after USB storage stopped,
/// twice on the device. VitaSDK doesn't document it; it's retried like
/// [`DRIVER_IN_PROGRESS`] and the log says whether it cleared.
pub const MTP_NOT_READY: i32 = 0x8054_3602_u32 as i32;
/// A quarter second apart for 5 s.
pub const TRIES: u32 = 20;

/// Runs `attempt` (given the try's number, from 1) until it returns 0 or
/// more, returns an error `retryable` rejects, or `tries` run out, calling
/// `wait` between tries. Returns the last result and how many tries ran.
pub fn retry(tries: u32, mut attempt: impl FnMut(u32) -> i32, retryable: impl Fn(i32) -> bool, mut wait: impl FnMut()) -> (i32, u32) {
    let mut n = 0;
    loop {
        n += 1;
        let r = attempt(n);
        if r >= 0 || !retryable(r) || n >= tries.max(1) {
            return (r, n);
        }
        wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(answers: &[i32], retryable: impl Fn(i32) -> bool) -> (i32, u32, u32) {
        let mut waits = 0;
        let (r, n) = retry(TRIES, |n| answers[(n as usize - 1).min(answers.len() - 1)], retryable, || waits += 1);
        (r, n, waits)
    }

    #[test]
    fn a_call_that_works_at_once_is_made_once() {
        assert_eq!(run(&[0], |r| r == DRIVER_IN_PROGRESS), (0, 1, 0));
    }

    #[test]
    fn in_progress_is_tried_again_until_the_controller_is_free() {
        assert_eq!(run(&[DRIVER_IN_PROGRESS, DRIVER_IN_PROGRESS, 0], |r| r == DRIVER_IN_PROGRESS), (0, 3, 2));
    }

    #[test]
    fn a_controller_that_stays_busy_gives_up_after_five_seconds_of_tries() {
        assert_eq!(run(&[DRIVER_IN_PROGRESS], |r| r == DRIVER_IN_PROGRESS), (DRIVER_IN_PROGRESS, TRIES, TRIES - 1));
    }

    #[test]
    fn any_other_error_ends_it_at_once() {
        let other = 0x8024_3005_u32 as i32;
        assert_eq!(run(&[other, 0], |r| r == DRIVER_IN_PROGRESS), (other, 1, 0));
    }

    #[test]
    fn mtp_retries_both_busy_answers() {
        let mtp = |r| r == DRIVER_IN_PROGRESS || r == MTP_NOT_READY;
        assert_eq!(run(&[MTP_NOT_READY, DRIVER_IN_PROGRESS, 0], mtp), (0, 3, 2));
        assert_eq!(run(&[MTP_NOT_READY], mtp), (MTP_NOT_READY, TRIES, TRIES - 1));
    }

    #[test]
    fn the_codes_are_the_ones_the_vita_logged() {
        assert_eq!(DRIVER_IN_PROGRESS as u32, 0x80243006);
        assert_eq!(MTP_NOT_READY as u32, 0x80543602);
    }
}
