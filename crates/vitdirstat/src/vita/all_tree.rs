//! The All tab's combined tree, built ahead of time. Combining every
//! device and working out its colours takes the Vita over 500 ms, too
//! long for the frame that opens the tab. Once every scan is done, a
//! background thread builds both, and the tab takes them when it opens,
//! if the devices haven't changed since.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::thread;

use vitdirstat_core::layout::Classes;
use vitdirstat_core::{Metric, Tree};

use super::{Combined, Device, lock};
use crate::log::log;

pub struct Ready {
    pub combined: Combined,
    pub classes: Classes,
    sources: Vec<Weak<Tree>>,
}

impl Ready {
    fn matches(&self, trees: &[&Tree]) -> bool {
        self.sources.len() == trees.len() && self.sources.iter().zip(trees).all(|(old, &tree)| std::ptr::eq(old.as_ptr(), tree))
    }
}

#[derive(Default)]
pub struct AllTree {
    ready: Arc<Mutex<Option<Ready>>>,
    building: Arc<AtomicBool>,
}

impl AllTree {
    /// Starts a build when every device is done and nothing current is
    /// built or building. Cheap to call every frame.
    pub fn poke(&self, devices: &[Arc<Device>]) {
        if devices.len() < 2 || self.building.load(Ordering::Acquire) {
            return;
        }
        let trees: Vec<Arc<Tree>> = {
            let scans: Vec<_> = devices.iter().map(|d| lock(&d.scan)).collect();
            if scans.iter().any(|s| !s.done) {
                return;
            }
            let refs: Vec<_> = scans.iter().map(|s| s.tree.as_ref()).collect();
            if lock(&self.ready).as_ref().is_some_and(|r| r.matches(&refs)) {
                return;
            }
            scans.iter().map(|s| Arc::clone(&s.tree)).collect()
        };
        self.building.store(true, Ordering::Release);
        let (ready, building) = (Arc::clone(&self.ready), Arc::clone(&self.building));
        let spawned = thread::Builder::new().name("all-tree".into()).stack_size(super::SCAN_STACK).spawn(move || {
            super::below_the_frame();
            let started = std::time::Instant::now();
            let refs: Vec<_> = trees.iter().map(AsRef::as_ref).collect();
            let (tree, offsets) = Tree::combine(&refs);
            let classes = Classes::new(&tree, Metric::Allocated);
            let built = Ready { combined: Combined { tree, offsets }, classes, sources: trees.iter().map(Arc::downgrade).collect() };
            log!("built the All tree ahead in {} ms", started.elapsed().as_millis());
            *lock(&ready) = Some(built);
            building.store(false, Ordering::Release);
        });
        if let Err(e) = spawned {
            log!("can't build the All tree ahead: {e}");
            self.building.store(false, Ordering::Release);
        }
    }

    //* two scans with the same totals can have different files or owners
    pub fn take(&self, trees: &[&Tree]) -> Option<Ready> {
        let mut slot = lock(&self.ready);
        if slot.as_ref().is_some_and(|r| r.matches(trees)) { slot.take() } else { None }
    }

    /// Classes changed without the trees' sizes changing, such as after
    /// the owner pass: what was built is out of date.
    pub fn forget(&self) {
        *lock(&self.ready) = None;
    }
}
