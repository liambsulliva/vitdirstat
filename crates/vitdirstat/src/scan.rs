use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use vitdirstat_core::layout::Classes;
use vitdirstat_core::{DirSource, Entry, Metric, NodeId, Rules, Tree, Walker};

use crate::app::Usage;
use crate::log::log;
use crate::usb::lock as usb_lock;

pub struct Scan {
    pub revision: u64,
    pub tree: Arc<Tree>,
    pub owner_classes: Option<Classes>,
    pub walker: Walker,
    pub done: bool,
    //* seconds since the Unix epoch
    pub scanned_at: u64,
    pub usage: Usage,
    pub problem: Option<String>,
    pub reclassified: bool,
    //* maps old node ids after a file operation, missing entries map to NO_NODE
    pub remap: Option<Vec<NodeId>>,
}

impl Scan {
    pub fn new(tree: Tree, usage: Usage, cached_at: Option<u64>) -> Self {
        Self {
            revision: 0,
            walker: Walker::new(&tree),
            tree: Arc::new(tree),
            owner_classes: None,
            usage,
            done: cached_at.is_some(),
            scanned_at: cached_at.unwrap_or_default(),
            problem: None,
            reclassified: false,
            remap: None,
        }
    }

    pub fn restart(&mut self, device: &str) {
        self.revision = self.revision.wrapping_add(1);
        if Arc::strong_count(&self.tree) == 1 {
            Arc::make_mut(&mut self.tree).restart(device);
        } else {
            self.tree = Arc::new(Tree::new(device, self.tree.cluster()));
        }
        self.owner_classes = None;
        self.walker = Walker::new(&self.tree);
        self.done = false;
        self.scanned_at = 0;
        self.problem = None;
        self.reclassified = false;
        self.remap = None;
    }

    pub fn publish_owners(&mut self, revision: u64, tree: &Arc<Tree>, classes: Option<Classes>) -> bool {
        if !self.done || self.revision != revision {
            return false;
        }
        if let Some(classes) = classes {
            self.tree = Arc::clone(tree);
            self.owner_classes = Some(classes);
            self.reclassified = true;
        }
        true
    }
}

type Folder = (NodeId, String);
type Ready = (NodeId, String, Vec<Entry>, Result<(), i32>);

#[derive(Default)]
struct Work {
    pending: Vec<Folder>,
    ready: Vec<Ready>,
    active: usize,
    stopped: bool,
}

#[derive(Default)]
pub struct Queue {
    work: Mutex<Work>,
    available: Condvar,
}

#[derive(Default)]
pub struct Times {
    pub io: Duration,
    pub classify: Duration,
    pub lock: Duration,
    pub apply: Duration,
    pub sort: Duration,
    #[cfg(feature = "scan-profile")]
    pub intervals: Vec<(Instant, Instant)>,
}

#[cfg(feature = "scan-profile")]
impl Times {
    pub fn read_wall_time(&mut self) -> Duration {
        self.intervals.sort_unstable_by_key(|&(start, _)| start);
        let mut covered = Duration::ZERO;
        let mut last = None;
        for &(start, end) in &self.intervals {
            let since = start.max(last.unwrap_or(start));
            if end > since {
                covered += end - since;
                last = Some(end);
            }
        }
        covered
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

impl Queue {
    pub fn new(walker: &mut Walker) -> Self {
        let queue = Self::default();
        walker.drain_pending(&mut lock(&queue.work).pending);
        queue
    }

    pub fn stopped(&self) -> bool {
        lock(&self.work).stopped
    }

    pub fn finish<'a>(&self, shared: &'a Mutex<Scan>, times: &mut Times) -> MutexGuard<'a, Scan> {
        let mut next = 0;
        let mut s = loop {
            let t = Instant::now();
            let mut s = lock(shared);
            times.lock += t.elapsed();
            let t = Instant::now();
            next = Arc::make_mut(&mut s.tree).sort_children_batch(Metric::Allocated, next, 2048);
            times.sort += t.elapsed();
            if next == s.tree.len() {
                break s;
            }
            drop(s);
            std::thread::yield_now();
        };
        Arc::make_mut(&mut s.tree).set_unscanned(0);
        s.done = true;
        s
    }

    pub fn walk(&self, shared: &Mutex<Scan>, rules: &Rules, source: &mut impl DirSource<Error = i32>) -> Times {
        let mut times = Times::default();
        let mut batch = Vec::new();
        let mut new_pending = Vec::new();
        let mut spare = Vec::new();
        let mut work = lock(&self.work);
        loop {
            if !work.ready.is_empty() {
                let scan = shared.try_lock().ok();
                if scan.is_some() || work.pending.is_empty() || work.stopped {
                    std::mem::swap(&mut batch, &mut work.ready);
                    //* keep workers waiting until this batch publishes its folders
                    work.active += 1;
                    drop(work);
                    let t = Instant::now();
                    let mut state = scan.unwrap_or_else(|| lock(shared));
                    times.lock += t.elapsed();
                    let t = Instant::now();
                    let Scan { tree, walker, .. } = &mut *state;
                    let tree = Arc::make_mut(tree);
                    for (dir, path, entries, result) in &batch {
                        walker.apply(tree, *dir, path, entries, None);
                        if result.is_err() {
                            walker.fail(tree, *dir);
                        }
                    }
                    walker.drain_pending(&mut new_pending);
                    drop(state);
                    for (_, path, _, result) in &batch {
                        if let Err(e) = result {
                            log!("can't read {path}: {:#010x}", *e as u32);
                        }
                    }
                    if let Some((_, _, entries, _)) = batch.pop() {
                        spare = entries;
                        spare.clear();
                    }
                    batch.clear();
                    times.apply += t.elapsed();
                    work = lock(&self.work);
                    work.active -= 1;
                    work.pending.append(&mut new_pending);
                    self.available.notify_all();
                    continue;
                }
            }
            if work.stopped {
                break;
            }
            let Some((dir, path)) = work.pending.pop() else {
                if work.active == 0 {
                    self.available.notify_all();
                    break;
                }
                work = self.available.wait(work).unwrap_or_else(|e| e.into_inner());
                continue;
            };
            work.active += 1;
            drop(work);
            let Ok(held) = usb_lock::hold(&path) else {
                work = lock(&self.work);
                work.active -= 1;
                work.stopped = true;
                self.available.notify_all();
                continue;
            };
            let mut entries = std::mem::take(&mut spare);
            let t = Instant::now();
            let result = source.read_dir(&path, &mut entries);
            let end = Instant::now();
            times.io += end - t;
            #[cfg(feature = "scan-profile")]
            times.intervals.push((t, end));
            drop(held);
            let t = Instant::now();
            Walker::classify(&path, &mut entries, rules);
            times.classify += t.elapsed();
            work = lock(&self.work);
            work.active -= 1;
            work.ready.push((dir, path, entries, result));
        }
        times
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::thread;
    use vitdirstat_core::tree::flags;

    fn start() -> (Queue, Mutex<Scan>) {
        let mut scan = Scan::new(Tree::new("test:", 4096), Usage::default(), None);
        (Queue::new(&mut scan.walker), Mutex::new(scan))
    }

    struct Folders;

    impl DirSource for Folders {
        type Error = i32;

        fn read_dir(&mut self, path: &str, out: &mut Vec<Entry>) -> Result<(), i32> {
            if path == "test:" {
                out.extend((0..48).map(|i| Entry::dir(&format!("dir{i}"))));
            } else if path.ends_with("/child") {
                out.push(Entry::file("game.vpk", 3 << 30).with_mtime(123));
                if path == "test:dir2/child" {
                    return Err(-1);
                }
            } else {
                out.push(Entry::dir("child"));
                out.push(Entry::file("empty", 0));
            }
            Ok(())
        }
    }

    #[cfg(feature = "scan-profile")]
    #[test]
    fn overlapping_directory_reads_count_once_on_the_wall_clock() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut times = Times::default();
        assert_eq!(times.read_wall_time(), Duration::ZERO);
        times.intervals = vec![(at(8), at(11)), (at(0), at(7)), (at(2), at(3)), (at(4), at(8)), (at(12), at(14))];
        assert_eq!(times.read_wall_time(), Duration::from_millis(13));
    }

    #[test]
    fn a_second_scan_ignores_owners_from_a_tree_of_the_same_size() {
        let mut tree = Tree::new("test:", 4096);
        let file = tree.add_file(0, "before", 42);
        let mut state = Scan::new(tree, Usage { total: 8192, free: 4096 }, Some(123));
        let revision = state.revision;
        let mut copy = Arc::clone(&state.tree);
        Arc::make_mut(&mut copy).node_mut(file).class = 0x51;
        let classes = Classes::new(&copy, Metric::Allocated);
        assert!(state.publish_owners(revision, &copy, Some(classes.clone())));
        state.restart("test:");
        assert_eq!(state.usage.used(), 4096);
        assert!(!state.done);
        assert!(!state.reclassified);
        assert!(state.owner_classes.is_none());
        assert_eq!(state.scanned_at, 0);
        assert_eq!(Arc::make_mut(&mut state.tree).add_file(0, "after", 42), file);
        state.done = true;
        assert!(!state.publish_owners(revision, &copy, Some(classes)));
        assert_eq!(state.tree.node(file).class, 0);
        assert_eq!(copy.name(file), "before");
        assert_eq!(state.tree.name(file), "after");
    }

    #[test]
    fn a_rescan_invalidates_the_all_tab_even_if_the_sizes_match() {
        let mut tree = Tree::new("test:", 4096);
        tree.add_file(0, "old", 42);
        let mut state = Scan::new(tree, Usage::default(), Some(123));
        let previous = Arc::downgrade(&state.tree);
        state.restart("test:");
        Arc::make_mut(&mut state.tree).add_file(0, "new", 42);
        assert!(previous.upgrade().is_none());
        assert!(!std::ptr::eq(previous.as_ptr(), state.tree.as_ref()));
    }

    #[test]
    fn workers_visit_each_folder_once_and_keep_partial_reads() {
        let _serial = lock(&usb_lock::TEST_SERIAL);
        let rules = Rules::builtin();
        for workers in [1, 2, 4] {
            let (queue, scan) = start();
            thread::scope(|scope| {
                for _ in 0..workers {
                    scope.spawn(|| queue.walk(&scan, &rules, &mut Folders));
                }
            });
            assert!(!queue.stopped());
            let mut times = Times::default();
            let finished = queue.finish(&scan, &mut times);
            let Scan { tree, walker, .. } = &*finished;
            assert_eq!(walker.dirs_read(), 97);
            assert_eq!(walker.errors(), 1);
            assert_eq!(tree.len(), 193);
            assert_eq!(tree.node(0).size, 48 * (3u64 << 30));
            for i in 0..48 {
                let path = format!("test:dir{i}/child");
                let id = tree.find(&path).unwrap();
                assert_eq!(tree.node(id).flags & flags::UNREADABLE != 0, i == 2);
                let game = tree.find(&format!("{path}/game.vpk")).unwrap();
                assert_eq!(tree.node(game).mtime, 123);
                assert_eq!(tree.node(game).class, rules.classify_pack(&vitdirstat_core::rules::Subject::new(&tree.path(game), false)));
            }
        }
    }

    struct Reader(mpsc::Sender<()>, mpsc::Receiver<()>);

    impl DirSource for Reader {
        type Error = i32;

        fn read_dir(&mut self, path: &str, out: &mut Vec<Entry>) -> Result<(), i32> {
            if path == "test:" {
                out.extend([Entry::dir("first"), Entry::dir("second")]);
            } else {
                self.0.send(()).unwrap();
                self.1.recv_timeout(Duration::from_secs(5)).unwrap();
                out.push(Entry::file("file", 42));
            }
            Ok(())
        }
    }

    #[test]
    fn readers_share_the_siblings_below_a_single_root() {
        let _serial = lock(&usb_lock::TEST_SERIAL);
        let (queue, scan) = start();
        let (read, next) = mpsc::channel();
        let rules = Rules::builtin();
        thread::scope(|scope| {
            let mut resume = Vec::new();
            for _ in 0..2 {
                let (send, wait) = mpsc::channel();
                resume.push(send);
                let mut reader = Reader(read.clone(), wait);
                let (queue, scan, rules) = (&queue, &scan, &rules);
                scope.spawn(move || queue.walk(scan, rules, &mut reader));
            }
            for _ in 0..2 {
                next.recv_timeout(Duration::from_secs(5)).unwrap();
            }
            for worker in resume {
                worker.send(()).unwrap();
            }
        });
        assert_eq!(lock(&scan).walker.dirs_read(), 3);
    }

    #[test]
    fn a_busy_frame_leaves_the_reader_free_to_read_siblings() {
        let _serial = lock(&usb_lock::TEST_SERIAL);
        let (queue, scan) = start();
        let (read, next) = mpsc::channel();
        let (resume, wait) = mpsc::channel();
        let mut reader = Reader(read, wait);
        thread::scope(|scope| {
            scope.spawn(|| queue.walk(&scan, &Rules::builtin(), &mut reader));
            next.recv_timeout(Duration::from_secs(5)).unwrap();
            let frame = lock(&scan);
            resume.send(()).unwrap();
            next.recv_timeout(Duration::from_secs(5)).unwrap();
            assert_eq!(frame.walker.dirs_read(), 1);
            resume.send(()).unwrap();
        });
        assert_eq!(lock(&scan).tree.node(0).size, 84);
    }

    #[test]
    fn usb_keeps_the_folder_that_finished_during_a_busy_frame() {
        let _serial = lock(&usb_lock::TEST_SERIAL);
        let (queue, scan) = start();
        let (read, next) = mpsc::channel();
        let (resume, wait) = mpsc::channel();
        let mut reader = Reader(read, wait);
        thread::scope(|scope| {
            scope.spawn(|| queue.walk(&scan, &Rules::builtin(), &mut reader));
            next.recv_timeout(Duration::from_secs(5)).unwrap();
            let frame = lock(&scan);
            let claim = usb_lock::claim("test").unwrap();
            resume.send(()).unwrap();
            let (work, _) = queue.available.wait_timeout_while(lock(&queue.work), Duration::from_secs(5), |w| !w.stopped).unwrap();
            assert!(work.stopped);
            drop(work);
            assert!(claim.drain(Duration::ZERO).is_ok());
            drop(frame);
        });
        let scan = lock(&scan);
        assert_eq!(scan.walker.dirs_read(), 2);
        assert_eq!(scan.tree.node(0).size, 42);
    }

    #[test]
    fn usb_stops_all_workers_before_the_first_read() {
        let _serial = lock(&usb_lock::TEST_SERIAL);
        let claim = usb_lock::claim("test").unwrap();
        let (queue, scan) = start();
        let rules = Rules::builtin();
        thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| queue.walk(&scan, &rules, &mut Folders));
            }
        });
        assert!(queue.stopped());
        assert_eq!(lock(&scan).walker.dirs_read(), 0);
        assert!(claim.drain(Duration::ZERO).is_ok());
    }
}
