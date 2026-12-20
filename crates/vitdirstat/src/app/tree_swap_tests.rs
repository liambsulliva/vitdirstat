//! The tree under the app changing while the Start menu or Details is
//! open: a tab change, a rescan, the All tree rebuilt. Run 8 on the Vita
//! died when a press in the frame after R read ux0's node ids in uma0's
//! three-node tree.

use vitdirstat_core::{Metric, Tree};

use super::{App, Button, Status, Usage, find_path};
use crate::font::NoFont;

fn status() -> Status {
    Status { usage: Usage { total: 1 << 30, free: 1 << 29 }, progress: None, scanned_at: 0, utc_offset: 0 }
}

/// A ux0 with enough nodes that its ids run past uma0's.
fn ux0() -> Tree {
    let mut tree = Tree::new("ux0:", 512);
    let app = tree.add_dir(tree.root(), "app");
    for t in 0..4 {
        let title = tree.add_dir(app, &format!("PCSE0000{t}"));
        for f in 0..4 {
            tree.add_file(title, &format!("part{f}.bin"), 4096 * (t + f + 1) as u64);
        }
    }
    let data = tree.add_dir(tree.root(), "data");
    tree.add_file(data, "notes.txt", 2048);
    tree.sort_children(Metric::Allocated);
    tree
}

/// uma0 as the run had it: three nodes.
fn uma0() -> Tree {
    let mut tree = Tree::new("uma0:", 512);
    let trash = tree.add_dir(tree.root(), "SceIoTrash");
    tree.add_file(trash, "old.bin", 4096);
    tree.sort_children(Metric::Allocated);
    tree
}

fn app_on(tree: &Tree, tab: usize) -> App {
    let mut app = App::new(tree, Box::new(NoFont));
    app.set_tabs(vec!["ux0".into(), "uma0".into(), "All".into()], tab);
    app.relayout(tree, status());
    app
}

/// Selects `path` the way the map does, past uma0's ids.
fn select(app: &mut App, tree: &Tree, path: &str) {
    let id = find_path(tree, path).unwrap();
    assert!(id as usize >= 3, "{path} is id {id}, inside uma0's tree");
    app.view = tree.parent(id).unwrap();
    app.selected_node = Some(id);
    app.relayout(tree, status());
    assert!(app.trace(tree).contains(&format!("selected={path:?}")), "{}", app.trace(tree));
}

fn press(app: &mut App, tree: &Tree, buttons: &[Button]) {
    for &b in buttons {
        if app.press(b, tree) {
            app.relayout(tree, status());
        }
    }
}

/// The frontend's tab change: forget at once, then lay out the new tree
/// at the end of the frame.
fn switch(app: &mut App, tree: &Tree, tab: usize) {
    app.forget_tree();
    app.reset(tree);
    app.set_tabs(vec!["ux0".into(), "uma0".into(), "All".into()], tab);
    app.relayout(tree, status());
}

#[test]
fn press_after_r_in_the_same_frame_reads_the_new_tree() {
    let (ux0, uma0) = (ux0(), uma0());
    let mut app = app_on(&ux0, 0);
    select(&mut app, &ux0, "ux0:app/PCSE00003");
    press(&mut app, &ux0, &[Button::Start]);
    assert!(app.trace(&ux0).contains("menu=Details:ux0"), "{}", app.trace(&ux0));
    // R: the frontend forgets the ids, and the next press in the frame
    // meets uma0 before the frame's layout.
    app.forget_tree();
    for b in [Button::Down, Button::Up, Button::Open, Button::Start, Button::Back, Button::Open, Button::View] {
        app.press(b, &uma0);
    }
    app.reset(&uma0);
    app.set_tabs(vec!["ux0".into(), "uma0".into(), "All".into()], 1);
    app.relayout(&uma0, status());
    let line = app.trace(&uma0);
    assert!(line.starts_with("tab=uma0 view=\"uma0:\""), "{line}");
}

#[test]
fn stale_ids_fail_soft_without_forget() {
    // The old crash, with nothing told about the swap: the app drops the
    // ids it holds instead of panicking.
    let (ux0, uma0) = (ux0(), uma0());
    let mut app = app_on(&ux0, 0);
    select(&mut app, &ux0, "ux0:app/PCSE00003");
    press(&mut app, &ux0, &[Button::Start]);
    app.press(Button::Down, &uma0);
    assert!(app.trace(&uma0).contains("menu=closed"), "{}", app.trace(&uma0));
    press(&mut app, &uma0, &[Button::Start, Button::Down, Button::Open]);
    app.relayout(&uma0, status());
    app.tap(400, 200, &uma0);
    let line = app.trace(&uma0);
    assert!(line.starts_with("tab=ux0 view=\"uma0:"), "{line}");
}

#[test]
fn trace_on_a_stale_tree_says_so() {
    let (ux0, uma0) = (ux0(), uma0());
    let mut app = app_on(&ux0, 0);
    select(&mut app, &ux0, "ux0:app/PCSE00003");
    assert_eq!(app.trace(&uma0), "tab=ux0 stale");
}

#[test]
fn tab_change_closes_the_menu() {
    let (ux0, uma0) = (ux0(), uma0());
    let mut app = app_on(&ux0, 0);
    select(&mut app, &ux0, "ux0:app/PCSE00003");
    press(&mut app, &ux0, &[Button::Start]);
    switch(&mut app, &uma0, 1);
    let line = app.trace(&uma0);
    assert!(line.contains("menu=closed"), "{line}");
    assert!(!app.has_panel(), "the menu's panel stayed");
}

#[test]
fn tab_change_closes_details() {
    let (ux0, uma0) = (ux0(), uma0());
    let mut app = app_on(&ux0, 0);
    select(&mut app, &ux0, "ux0:app/PCSE00003");
    press(&mut app, &ux0, &[Button::Start, Button::Open]);
    assert!(app.trace(&ux0).contains("details=\"ux0:app/PCSE00003\""), "{}", app.trace(&ux0));
    switch(&mut app, &uma0, 1);
    assert!(app.trace(&uma0).contains("details=\"\""), "{}", app.trace(&uma0));
    press(&mut app, &uma0, &[Button::Back, Button::Start, Button::Open]);
}

#[test]
fn all_to_a_device_with_the_menu_open() {
    // Run 8's own order: the menu open on All, then R to ux0, then uma0.
    let (ux0, uma0) = (ux0(), uma0());
    let (all, _) = Tree::combine(&[&ux0, &uma0]);
    let mut app = app_on(&all, 2);
    press(&mut app, &all, &[Button::Open, Button::Start]);
    assert!(app.trace(&all).contains("menu=Details:All"), "{}", app.trace(&all));
    switch(&mut app, &ux0, 0);
    press(&mut app, &ux0, &[Button::Start]);
    app.forget_tree();
    press(&mut app, &uma0, &[Button::Down, Button::Open]);
    switch(&mut app, &uma0, 1);
    assert!(app.trace(&uma0).starts_with("tab=uma0"), "{}", app.trace(&uma0));
}

#[test]
fn rescan_swaps_in_an_empty_tree() {
    let ux0 = ux0();
    let fresh = Tree::new("ux0:", 512);
    let mut app = app_on(&ux0, 0);
    select(&mut app, &ux0, "ux0:app/PCSE00003");
    press(&mut app, &ux0, &[Button::Start]);
    app.forget_tree();
    press(&mut app, &fresh, &[Button::Down, Button::Open, Button::Start, Button::Open]);
    app.reset(&fresh);
    app.relayout(&fresh, status());
    assert!(app.trace(&fresh).contains("view=\"ux0:\""), "{}", app.trace(&fresh));
}

#[test]
fn remap_carries_details() {
    let (ux0, uma0) = (ux0(), uma0());
    let (all, offsets) = Tree::combine(&[&uma0, &ux0]);
    let mut app = app_on(&all, 2);
    let id = find_path(&all, "ux0:app/PCSE00003").unwrap();
    app.view = all.parent(id).unwrap();
    app.selected_node = Some(id);
    app.relayout(&all, status());
    press(&mut app, &all, &[Button::Start, Button::Open]);
    // uma0 grows by a node during its scan: ux0's ids in All move up one.
    let mut grown = uma0.clone();
    grown.add_file(grown.root(), "new.bin", 512);
    let (all2, offsets2) = Tree::combine(&[&grown, &ux0]);
    app.remap(|id| if id >= offsets[1] { id - offsets[1] + offsets2[1] } else { id });
    app.relayout(&all2, status());
    assert!(app.trace(&all2).contains("details=\"ux0:app/PCSE00003\""), "{}", app.trace(&all2));
}

/// ux0 after a targeted rescan of `app` that found `gone` deleted, with
/// the old-to-new id map such a rescan hands over.
fn rescanned(old: &Tree, gone: &str) -> (Tree, Vec<vitdirstat_core::NodeId>) {
    let mut tree = Tree::new("ux0:", 512);
    let mut map = vec![vitdirstat_core::tree::NO_NODE; old.len()];
    // A new file first, so every kept id moves.
    tree.add_file(tree.root(), "first.bin", 512);
    fn copy(old: &Tree, from: vitdirstat_core::NodeId, tree: &mut Tree, to: vitdirstat_core::NodeId, gone: &str, map: &mut [vitdirstat_core::NodeId]) {
        for c in old.children(from).collect::<Vec<_>>() {
            if old.path(c) == gone {
                continue;
            }
            let n = if old.node(c).is_dir() { tree.add_dir(to, old.name(c)) } else { tree.add_file(to, old.name(c), old.node(c).size) };
            map[c as usize] = n;
            copy(old, c, tree, n, gone, map);
        }
    }
    map[0] = 0;
    copy(old, old.root(), &mut tree, 0, gone, &mut map);
    tree.sort_children(Metric::Allocated);
    // Sorting moves no ids; check the map still names the same paths.
    for (o, &n) in map.iter().enumerate() {
        if n != vitdirstat_core::tree::NO_NODE {
            assert_eq!(old.path(o as _), tree.path(n));
        }
    }
    (tree, map)
}

#[test]
fn targeted_rescan_keeps_the_menu_on_a_kept_target() {
    let old = ux0();
    let mut app = app_on(&old, 0);
    select(&mut app, &old, "ux0:app/PCSE00003");
    press(&mut app, &old, &[Button::Start, Button::Down]);
    let before = app.trace(&old);
    let (new, map) = rescanned(&old, "ux0:app/PCSE00001");
    app.remap_scan(&map);
    // An input before the frame's relayout reads the new tree.
    press(&mut app, &new, &[Button::Up]);
    app.relayout(&new, status());
    let line = app.trace(&new);
    assert!(line.contains("selected=\"ux0:app/PCSE00003\""), "{line}");
    assert!(line.contains("menu=Details:ux0"), "before {before}\nafter {line}");
}

#[test]
fn targeted_rescan_closes_the_menu_on_a_gone_target() {
    let old = ux0();
    let mut app = app_on(&old, 0);
    select(&mut app, &old, "ux0:app/PCSE00003");
    press(&mut app, &old, &[Button::Start]);
    let (new, map) = rescanned(&old, "ux0:app/PCSE00003");
    app.remap_scan(&map);
    press(&mut app, &new, &[Button::Open, Button::Down]);
    app.relayout(&new, status());
    let line = app.trace(&new);
    assert!(line.contains("menu=closed") && line.contains("view=\"ux0:\""), "{line}");
}

#[test]
fn targeted_rescan_closes_details_on_a_gone_node() {
    let old = ux0();
    let mut app = app_on(&old, 0);
    select(&mut app, &old, "ux0:app/PCSE00003");
    press(&mut app, &old, &[Button::Start, Button::Open]);
    assert!(app.trace(&old).contains("details=\"ux0:app/PCSE00003\""), "{}", app.trace(&old));
    let (new, map) = rescanned(&old, "ux0:app/PCSE00003");
    app.remap_scan(&map);
    app.relayout(&new, status());
    assert!(app.trace(&new).contains("details=\"\""), "{}", app.trace(&new));
}

#[test]
fn targeted_rescan_keeps_details_on_a_kept_node() {
    let old = ux0();
    let mut app = app_on(&old, 0);
    select(&mut app, &old, "ux0:app/PCSE00003");
    press(&mut app, &old, &[Button::Start, Button::Open]);
    let (new, map) = rescanned(&old, "ux0:data/notes.txt");
    app.remap_scan(&map);
    app.relayout(&new, status());
    assert!(app.trace(&new).contains("details=\"ux0:app/PCSE00003\""), "{}", app.trace(&new));
}

#[test]
fn targeted_rescan_in_the_largest_list_keeps_the_row() {
    let old = ux0();
    let mut app = app_on(&old, 0);
    press(&mut app, &old, &[Button::View, Button::Down, Button::Down]);
    let before = app.trace(&old);
    let picked = before.split("selected=\"").nth(1).unwrap().split('"').next().unwrap().to_string();
    let gone = if picked == "ux0:app/PCSE00003/part3.bin" { "ux0:app/PCSE00002/part3.bin" } else { "ux0:app/PCSE00003/part3.bin" };
    let (new, map) = rescanned(&old, gone);
    press(&mut app, &old, &[Button::Start]);
    app.remap_scan(&map);
    press(&mut app, &new, &[Button::Down]);
    app.relayout(&new, status());
    let line = app.trace(&new);
    assert!(line.contains(&format!("selected={picked:?}")), "before {before}\nafter {line}");
    assert!(!line.contains("menu=closed"), "{line}");
}

#[test]
fn a_folder_opened_from_the_list_stays_in_the_list() {
    let tree = ux0();
    let mut app = app_on(&tree, 0);
    press(&mut app, &tree, &[Button::View]);
    assert!(app.trace(&tree).contains("mode=Largest selected=\"ux0:app\""), "{}", app.trace(&tree));
    press(&mut app, &tree, &[Button::Open]);
    let line = app.trace(&tree);
    assert!(line.contains("view=\"ux0:app\" mode=Largest"), "{line}");
    assert!(line.contains("selected=\"ux0:app/PCSE00003\""), "the list starts at the top: {line}");
    press(&mut app, &tree, &[Button::Back]);
    assert!(app.trace(&tree).contains("view=\"ux0:\" mode=Largest"), "{}", app.trace(&tree));
}
