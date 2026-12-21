//! Rescans after a file operation, on the Vita: each touched folder is read
//! again on a thread of its own and folded into its device's tree (see
//! `crate::rescan`), the owners are worked out again, the cache is saved
//! and free space is read. The frame then moves its view and selection to
//! the new tree's ids.

use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Instant;

use vitdirstat_core::snapshot::{self, Meta};
use vitdirstat_core::tree::NO_NODE;
use vitdirstat_core::{Metric, NodeId, Rules, ownership};

use super::io::{self, VitaSource};
use super::{Device, lock, read_unless_on_usb, save_cache};
use crate::app::Usage;
use crate::log::log;
use crate::rescan;

/// One rescan at a time, so two jobs ending close together don't each
/// fold their folders into a tree the other replaces.
static RUNNING: Mutex<()> = Mutex::new(());

pub fn start(devices: &[Arc<Device>], folders: Vec<String>) {
    let devices: Vec<Arc<Device>> = devices.to_vec();
    let spawned = thread::Builder::new().name("rescan".into()).stack_size(256 * 1024).spawn(move || {
        let _one = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
        for name in rescan::devices(&folders) {
            let Some(device) = devices.iter().find(|d| d.label().eq_ignore_ascii_case(&name)) else { continue };
            let mine: Vec<String> = folders.iter().filter(|f| rescan::devices(std::slice::from_ref(*f))[0].eq_ignore_ascii_case(&name)).cloned().collect();
            fold(device, &mine);
        }
    });
    if let Err(e) = spawned {
        log!("can't start the rescan: {e}");
    }
}

fn fold(device: &Device, folders: &[String]) {
    if crate::usb::lock::is_on_usb(device.name) {
        log!("{} is on USB; rescan skipped", device.name);
        return;
    }
    let started = Instant::now();
    let (mut tree, revision, scanned_at) = {
        let s = lock(&device.scan);
        if !s.done {
            log!("{} is still scanning; it reads {} as it goes", device.name, folders.join(", "));
            return;
        }
        (Arc::clone(&s.tree), s.revision, s.scanned_at)
    };
    let rules = Rules::builtin();
    // Old id to new id across every graft.
    let mut map: Vec<NodeId> = (0..tree.len() as NodeId).collect();
    let mut source = VitaSource::default();
    for folder in folders {
        let Some((next, step)) = rescan::rescan(&tree, folder, &mut source, &rules) else { continue };
        for m in &mut map {
            if *m != NO_NODE {
                *m = step[*m as usize];
            }
        }
        tree = Arc::new(next);
    }
    let titles = ownership::read_titles(&tree, &mut read_unless_on_usb);
    let changes = ownership::reclassify(&tree, &rules, &titles, Metric::Allocated);
    if !changes.is_empty() {
        let updated = Arc::make_mut(&mut tree);
        for (id, class) in changes {
            updated.node_mut(id).class = class;
        }
    }
    let usage = io::device_info(device.name).ok().map(|i| Usage { total: i.total, free: i.free });
    let (meta, revision) = {
        let mut s = lock(&device.scan);
        // A full scan started meanwhile has its own tree; leave it be.
        if !s.done || s.revision != revision {
            log!("{} changed during the rescan; dropped", device.name);
            return;
        }
        s.revision = s.revision.wrapping_add(1);
        s.tree = Arc::clone(&tree);
        s.owner_classes = None;
        if let Some(u) = usage {
            s.usage = u;
        }
        s.remap = Some(map);
        (Meta { total: s.usage.total, free: s.usage.free, scanned_at }, s.revision)
    };
    log!("rescanned {} in {} ms: {} nodes", folders.join(", "), started.elapsed().as_millis(), tree.len());
    let bytes = snapshot::encode(&tree, &meta);
    drop(tree);
    if let Some(message) = save_cache(device, revision, &bytes) {
        lock(&device.scan).problem = Some(message);
    }
}
