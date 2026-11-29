//! The All tab's combined tree, built ahead of time. Combining every
//! device and working out its colours takes the Vita over 500 ms, too
//! long for the frame that opens the tab. Once every scan is done, a
//! background thread builds both, and the tab takes them when it opens,
//! if the devices haven't changed since.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use vitdirstat_core::layout::Classes;
use vitdirstat_core::{Metric, Tree};

use super::{Combined, Device, lock};
use crate::log::log;

/// What a tree looked like when the build copied it: its size and totals.
type Shape = Vec<(usize, u64, u64)>;

fn shape(trees: &[&Tree]) -> Shape {
    trees.iter().map(|t| (t.len(), t.node(t.root()).size, t.node(t.root()).allocated)).collect()
}

pub struct Ready {
    pub combined: Combined,
    pub classes: Classes,
    shape: Shape,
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
        let current = {
            let scans: Vec<_> = devices.iter().map(|d| lock(&d.scan)).collect();
            if scans.iter().any(|s| !s.done) {
                return;
            }
            shape(&scans.iter().map(|s| &s.tree).collect::<Vec<_>>())
        };
        if lock(&self.ready).as_ref().is_some_and(|r| r.shape == current) {
            return;
        }
        self.building.store(true, Ordering::Release);
        let (ready, building) = (Arc::clone(&self.ready), Arc::clone(&self.building));
        let devices: Vec<Arc<Device>> = devices.to_vec();
        let spawned = thread::Builder::new().name("all-tree".into()).stack_size(super::SCAN_STACK).spawn(move || {
            super::below_the_frame();
            let started = std::time::Instant::now();
            // One device at a time, so the frame never waits on more than
            // one copy.
            let trees: Vec<Tree> = devices.iter().map(|d| lock(&d.scan).tree.clone()).collect();
            let refs: Vec<&Tree> = trees.iter().collect();
            let (tree, offsets) = Tree::combine(&refs);
            let classes = Classes::new(&tree, Metric::Allocated);
            let built = Ready { combined: Combined { tree, offsets }, classes, shape: shape(&refs) };
            log!("built the All tree ahead in {} ms", started.elapsed().as_millis());
            *lock(&ready) = Some(built);
            building.store(false, Ordering::Release);
        });
        if let Err(e) = spawned {
            log!("can't build the All tree ahead: {e}");
            self.building.store(false, Ordering::Release);
        }
    }

    /// The prebuilt tree, if it matches `trees` as they are now.
    pub fn take(&self, trees: &[&Tree]) -> Option<Ready> {
        let mut slot = lock(&self.ready);
        if slot.as_ref().is_some_and(|r| r.shape == shape(trees)) { slot.take() } else { None }
    }

    /// Classes changed without the trees' sizes changing, such as after
    /// the owner pass: what was built is out of date.
    pub fn forget(&self) {
        *lock(&self.ready) = None;
    }
}
