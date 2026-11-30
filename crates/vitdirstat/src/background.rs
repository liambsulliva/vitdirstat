//! One piece of slow work off the frame loop, with a Stop: reading an
//! archive's index for the Extract here confirm, or a package's size for
//! the Install confirm. A compressed tar decodes all of its data to reach
//! its last header, which on the main thread froze the screen.

use std::sync::{Arc, Mutex};
use std::thread;

use vitdirstat_core::archive::Progress;

pub struct Background<T: Send + 'static> {
    progress: Progress,
    result: Arc<Mutex<Option<T>>>,
}

impl<T: Send + 'static> Background<T> {
    /// Runs `work` on its own thread. It should give up once its progress
    /// is cancelled.
    pub fn start(name: &str, work: impl FnOnce(&Progress) -> T + Send + 'static) -> std::io::Result<Self> {
        let progress = Progress::default();
        let result = Arc::new(Mutex::new(None));
        let (p, r) = (progress.clone(), Arc::clone(&result));
        thread::Builder::new().name(name.into()).stack_size(256 * 1024).spawn(move || {
            let out = work(&p);
            if !p.is_cancelled() {
                *r.lock().unwrap_or_else(|e| e.into_inner()) = Some(out);
            }
        })?;
        Ok(Background { progress, result })
    }

    /// The answer once the work is done, taken once.
    pub fn take(&self) -> Option<T> {
        self.result.lock().unwrap_or_else(|e| e.into_inner()).take()
    }

    /// Asks the work to stop; its answer is thrown away.
    pub fn cancel(&self) {
        self.progress.cancel();
    }
}

impl<T: Send + 'static> Drop for Background<T> {
    fn drop(&mut self) {
        self.progress.cancel();
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    fn wait_for<T: Send>(b: &Background<T>) -> Option<T> {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if let Some(v) = b.take() {
                return Some(v);
            }
            thread::sleep(Duration::from_millis(5));
        }
        None
    }

    #[test]
    fn the_answer_arrives_without_blocking_the_caller() {
        let b = Background::start("t", |_| {
            thread::sleep(Duration::from_millis(50));
            42
        })
        .unwrap();
        assert_eq!(b.take(), None, "the caller isn't made to wait");
        assert_eq!(wait_for(&b), Some(42));
        assert_eq!(b.take(), None, "taken once");
    }

    #[test]
    fn cancel_stops_the_work_and_drops_its_answer() {
        let stopped = Arc::new(Mutex::new(false));
        let s = Arc::clone(&stopped);
        let b = Background::start("t", move |p| {
            while !p.is_cancelled() {
                thread::sleep(Duration::from_millis(2));
            }
            *s.lock().unwrap() = true;
            1
        })
        .unwrap();
        b.cancel();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !*stopped.lock().unwrap() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        assert!(*stopped.lock().unwrap(), "the work saw the Stop");
        assert_eq!(b.take(), None);
    }

    #[test]
    fn dropping_it_stops_the_work() {
        let stopped = Arc::new(Mutex::new(false));
        let s = Arc::clone(&stopped);
        let b = Background::start("t", move |p| {
            while !p.is_cancelled() {
                thread::sleep(Duration::from_millis(2));
            }
            *s.lock().unwrap() = true;
        })
        .unwrap();
        drop(b);
        let deadline = Instant::now() + Duration::from_secs(5);
        while !*stopped.lock().unwrap() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        assert!(*stopped.lock().unwrap());
    }
}
