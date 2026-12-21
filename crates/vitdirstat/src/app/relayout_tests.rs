//! The map's caches: an unchanged view never works out its colour classes
//! or layout again, and an input during a scan reuses them.

use vitdirstat_core::{Metric, Tree};

use super::{App, Button, Recomputed, Status, Usage};
use crate::font::NoFont;

fn card() -> Tree {
    let mut tree = Tree::new("ux0:", 4096);
    for d in 0..6 {
        let dir = tree.add_dir(tree.root(), &format!("folder{d}"));
        for f in 0..20 {
            tree.add_file(dir, &format!("file{f}.bin"), (d * 20 + f + 1) as u64 * 65536);
        }
    }
    tree.sort_children(Metric::Allocated);
    tree
}

fn status() -> Status {
    Status { usage: Usage { total: 1 << 34, free: 1 << 33 }, ..Status::default() }
}

fn counts(classes: u32, layouts: u32) -> Recomputed {
    Recomputed { classes, layouts }
}

#[test]
fn an_unchanged_view_never_recomputes() {
    let tree = card();
    let mut app = App::new(&tree, Box::new(NoFont));
    app.relayout(&tree, status());
    assert_eq!(app.recomputed, counts(1, 1));
    for _ in 0..10 {
        app.press(Button::Right, &tree);
        app.press(Button::Down, &tree);
        app.relayout(&tree, status());
    }
    app.press(Button::Start, &tree);
    app.press(Button::Back, &tree);
    app.relayout(&tree, status());
    assert_eq!(app.recomputed, counts(1, 1), "frames over an unchanged view recomputed");
}

#[test]
fn going_in_and_back_reuses_the_cached_layout() {
    let tree = card();
    let mut app = App::new(&tree, Box::new(NoFont));
    app.relayout(&tree, status());
    assert!(app.press(Button::Open, &tree));
    app.relayout(&tree, status());
    assert_eq!(app.recomputed, counts(1, 2));
    assert!(app.press(Button::Back, &tree));
    app.relayout(&tree, status());
    assert_eq!(app.recomputed, counts(1, 2), "the root's layout came back from the cache");
}

#[test]
fn an_input_during_a_scan_reuses_the_last_live_update() {
    let mut tree = card();
    let mut app = App::new(&tree, Box::new(NoFont));
    app.relayout(&tree, status());
    // The scan adds files between frames.
    for n in 0..5 {
        let dir = tree.children(tree.root()).next().unwrap();
        tree.add_file(dir, &format!("new{n}.bin"), 1 << 20);
        app.press(Button::Right, &tree);
        app.relayout_held(&tree, status());
    }
    assert_eq!(app.recomputed, counts(1, 1), "a press during the scan rebuilt the map");
    // The paced live update takes the scan's progress in.
    app.relayout(&tree, status());
    assert_eq!(app.recomputed, counts(2, 2));
    // And the next held relayout holds that one.
    app.relayout_held(&tree, status());
    assert_eq!(app.recomputed, counts(2, 2));
}

#[test]
fn a_held_relayout_still_lays_out_a_new_folder() {
    let mut tree = card();
    let mut app = App::new(&tree, Box::new(NoFont));
    app.relayout(&tree, status());
    let dir = tree.children(tree.root()).next().unwrap();
    tree.add_file(dir, "late.bin", 1 << 20);
    assert!(app.press(Button::Open, &tree));
    app.relayout_held(&tree, status());
    assert_eq!(app.recomputed.layouts, 2, "the new view needs its own layout");
}

#[test]
fn selection_rect_stays_visible_on_thin_tiles() {
    let mut tree = Tree::new("ux0:", 4096);
    tree.add_file(tree.root(), "huge.bin", 100 << 20);
    tree.add_file(tree.root(), "sliver.bin", 500_000);
    tree.sort_children(Metric::Allocated);
    let mut app = App::new(&tree, Box::new(NoFont));
    app.relayout(&tree, status());
    let thin: Vec<usize> = app
        .layout
        .selectable()
        .filter(|&i| {
            let r = app.layout.tiles[i].rect;
            r.w < 8 || r.h < 8
        })
        .collect();
    assert!(!thin.is_empty(), "expected at least one thin tile");
    for i in thin {
        app.selected = Some(i);
        let r = app.selection_rect().expect("thin tile still has a selection rect");
        assert!(r.w >= 2 && r.h >= 2, "{r:?}");
    }
}

#[test]
fn toast_only_hides_selection_when_it_overlaps() {
    let tree = card();
    let mut app = App::new(&tree, Box::new(NoFont));
    app.toast = Some("Saved.".into());
    app.relayout(&tree, status());
    assert!(!app.has_overlay(), "a toast doesn't hide the whole map's cursor");
    let top_rect = vitdirstat_core::Rect::new(24, 92, 50, 50);
    assert!(!app.toast_covers(&top_rect));
}

#[test]
fn a_live_scan_never_caches_a_partial_map() {
    let mut tree = card();
    let mut app = App::new(&tree, Box::new(NoFont));
    let live = Status { progress: Some(0.5), ..status() };
    for i in 0..4 {
        let file = tree.add_file(0, "new", 1 << 20);
        tree.node_mut(file).class = i << 4;
        app.relayout(&tree, live);
        assert!(app.class_cache.is_empty());
        assert!(app.layout_cache.is_empty());
        let held = app.recomputed;
        app.relayout_held(&tree, live);
        assert_eq!(app.recomputed, held);
    }
    let last = tree.add_file(0, "last", 100_000_000);
    tree.node_mut(last).class = 0x50;
    tree.sort_children(Metric::Allocated);
    app.relayout(&tree, status());
    assert_eq!(app.class_cache.len(), 1);
    assert_eq!(app.layout_cache.len(), 1);
    let mut fresh = App::new(&tree, Box::new(NoFont));
    fresh.relayout(&tree, status());
    assert_eq!(app.totals, fresh.totals);
    assert_eq!(app.layout.tiles, fresh.layout.tiles);
}

#[test]
fn owners_can_change_before_the_last_live_map() {
    let mut tree = card();
    let mut app = App::new(&tree, Box::new(NoFont));
    app.relayout(&tree, Status { progress: Some(0.99), ..status() });
    let files = app.totals.iter().sum::<u64>();
    for id in 0..tree.len() as u32 {
        tree.node_mut(id).class = 0x20;
    }
    app.forget_classes();
    app.prime_classes(&tree, super::Classes::new(&tree, Metric::Allocated));
    let updates = app.recomputed.classes;
    app.relayout(&tree, status());
    assert_eq!(app.recomputed.classes, updates);
    assert_eq!(app.totals[0], 0);
    assert_eq!(app.totals[2], files);
}

#[test]
fn logical_sizes_ignore_totals_prepared_for_allocated_space() {
    let mut tree = Tree::new("ux0:", 4096);
    tree.add_file(0, "small", 42);
    let mut app = App::new(&tree, Box::new(NoFont));
    app.options.metric = Metric::Logical;
    app.prime_classes(&tree, super::Classes::new(&tree, Metric::Allocated));
    app.relayout(&tree, status());
    assert_eq!(app.totals.iter().sum::<u64>(), 42);
}

#[test]
fn a_tab_change_starts_new_live_totals() {
    let tree = card();
    let mut app = App::new(&tree, Box::new(NoFont));
    let live = Status { progress: Some(0.5), ..status() };
    app.relayout(&tree, live);
    let mut other = tree.clone();
    for id in 0..other.len() as u32 {
        other.node_mut(id).class = 3 << 4;
    }
    app.reset(&other);
    app.relayout(&other, live);
    assert_eq!(app.totals[0], 0);
    assert!(app.totals[3] > 0);
}
