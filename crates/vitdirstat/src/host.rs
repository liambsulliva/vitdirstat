//! The host runner: scans a folder with `std::fs`, lays it out as the Vita
//! would, and writes the screen to `treemap.ppm`.

use std::io::Write;

use vitdirstat_core::layout::{SCREEN_H, SCREEN_W};
use vitdirstat_core::{DirSource, Entry, Metric, Rules, Tree, Walker};

use crate::app::{App, Status, Usage};
use crate::font::NoFont;
use crate::log::log;

struct StdSource;

impl DirSource for StdSource {
    type Error = std::io::Error;

    fn read_dir(&mut self, path: &str, out: &mut Vec<Entry>) -> std::io::Result<()> {
        for entry in std::fs::read_dir(path)? {
            let entry = entry?;
            let meta = entry.metadata()?;
            let mtime = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| u32::try_from(d.as_secs()).unwrap_or(0));
            out.push(Entry::new(&entry.file_name().to_string_lossy(), meta.len(), meta.is_dir()).with_mtime(mtime));
        }
        Ok(())
    }
}

pub fn run() {
    crate::log::init(".", "vitdirstat.log", false);
    let root = std::env::args().nth(1).unwrap_or_else(|| ".".into());
    // A Vita cache file stands in for a scan, so a real card's tree can be
    // laid out and timed on the host.
    let tree = if root.ends_with(".bin") {
        let bytes = std::fs::read(&root).unwrap_or_else(|e| panic!("can't read {root}: {e}"));
        let (tree, _) = vitdirstat_core::snapshot::decode(&bytes).unwrap_or_else(|e| panic!("{root} isn't a cache: {e:?}"));
        tree
    } else {
        let mut tree = Tree::new(&root, 4096);
        let rules = Rules::builtin();
        let mut walker = Walker::new(&tree);
        walker.run(&mut StdSource, &mut tree, Some(&rules));
        tree.sort_children(Metric::Allocated);
        log!("scanned {root}: {} nodes, {} dirs, {} errors", tree.len(), walker.dirs_read(), walker.errors());
        let titles = vitdirstat_core::ownership::read_titles(&tree, &mut |p| std::fs::read(p).ok());
        for (id, class) in vitdirstat_core::ownership::reclassify(&tree, &rules, &titles, Metric::Allocated) {
            tree.node_mut(id).class = class;
        }
        tree
    };
    if std::env::args().any(|a| a == "--bench") {
        bench(&tree);
        return;
    }

    let mut app = App::new(&tree, Box::new(NoFont));
    let total = tree.node(tree.root()).allocated;
    let usage = Usage { total: total + total / 4, free: total / 4 };
    app.relayout(&tree, Status { usage, progress: None, scanned_at: 0, utc_offset: 0 });
    let mut rgba = vec![0u8; SCREEN_W * SCREEN_H * 4];
    app.expand(&mut rgba, SCREEN_W * 4);
    if let Err(e) = write_ppm("treemap.ppm", &rgba) {
        eprintln!("can't write treemap.ppm: {e}");
        std::process::exit(1);
    }
    println!("{} tiles from {} nodes; wrote treemap.ppm", app.layout.tiles.len(), tree.len());
}

/// Times what an input costs: the layout alone, then the whole relayout
/// and redraw the app does after a press, averaged over 20 runs.
fn bench(tree: &Tree) {
    use std::time::Instant;
    use vitdirstat_core::layout::Options;
    use vitdirstat_core::Layout;
    let runs = 20;
    let map = crate::app::MAP;
    let t = Instant::now();
    let mut tiles = 0;
    for _ in 0..runs {
        tiles = Layout::new(tree, tree.root(), map, &Options::default()).tiles.len();
    }
    println!("layout of the root: {:.1} ms, {tiles} tiles", t.elapsed().as_secs_f64() * 1000.0 / runs as f64);
    let mut app = App::new(tree, Box::new(NoFont));
    let status = Status { usage: Usage { total: 1 << 40, free: 1 << 39 }, progress: None, scanned_at: 0, utc_offset: 0 };
    let t = Instant::now();
    for _ in 0..runs {
        app.relayout(tree, status);
    }
    println!("whole relayout: {:.1} ms", t.elapsed().as_secs_f64() * 1000.0 / runs as f64);
    for (name, ms) in app.timings() {
        println!("  {name}: {ms:.1} ms");
    }
}

fn write_ppm(path: &str, argb: &[u8]) -> std::io::Result<()> {
    let mut f = std::io::BufWriter::new(std::fs::File::create(path)?);
    write!(f, "P6\n{SCREEN_W} {SCREEN_H}\n255\n")?;
    for px in argb.chunks_exact(4) {
        // Little-endian ARGB: bytes are B, G, R, A.
        f.write_all(&[px[2], px[1], px[0]])?;
    }
    f.flush()
}
