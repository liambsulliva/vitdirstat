//! ← and → in the Largest and Marked lists move the selection a page, the
//! rows the list shows, and stop at the first and last rows.

use vitdirstat_core::{Metric, Tree};

use super::{App, Button, Mode, Status, Usage, VISIBLE_ROWS};
use crate::font::NoFont;

fn status() -> Status {
    Status { usage: Usage { total: 1 << 30, free: 1 << 29 }, progress: None, scanned_at: 0, utc_offset: 0 }
}

/// 20 files of falling size, so the Largest list keeps their order.
fn ux0() -> Tree {
    let mut tree = Tree::new("ux0:", 512);
    for f in 0..20u64 {
        tree.add_file(tree.root(), &format!("file{f:02}.bin"), 4096 * (40 - f));
    }
    tree.sort_children(Metric::Allocated);
    tree
}

fn press(app: &mut App, tree: &Tree, buttons: &[Button]) {
    for &b in buttons {
        if app.press(b, tree) {
            app.relayout(tree, status());
        }
    }
}

/// Presses `button` and checks the row it lands on is selected and shown.
fn step(app: &mut App, tree: &Tree, button: Button, row: usize) {
    press(app, tree, &[button]);
    assert_eq!(app.row, row, "{button:?}: {}", app.trace(tree));
    assert!(app.scroll <= row && row < app.scroll + VISIBLE_ROWS, "row {row} is off screen at scroll {}", app.scroll);
}

fn largest(tree: &Tree) -> App {
    let mut app = App::new(tree, Box::new(NoFont));
    app.set_tabs(vec!["ux0".into()], 0);
    app.relayout(tree, status());
    press(&mut app, tree, &[Button::View]);
    assert_eq!(app.mode, Mode::Largest);
    assert_eq!(app.rows.len(), 20);
    app
}

#[test]
fn a_page_is_the_rows_the_list_shows() {
    assert_eq!(VISIBLE_ROWS, 8);
}

#[test]
fn left_and_right_page_through_the_largest_list() {
    let tree = ux0();
    let mut app = largest(&tree);
    step(&mut app, &tree, Button::Right, 8);
    assert!(app.trace(&tree).contains("selected=\"ux0:file08.bin\""), "{}", app.trace(&tree));
    step(&mut app, &tree, Button::Right, 16);
    step(&mut app, &tree, Button::Right, 19);
    step(&mut app, &tree, Button::Right, 19);
    step(&mut app, &tree, Button::Left, 11);
    step(&mut app, &tree, Button::Left, 3);
    step(&mut app, &tree, Button::Left, 0);
    step(&mut app, &tree, Button::Left, 0);
}

#[test]
fn right_in_the_marked_list_stops_on_the_delete_row() {
    let tree = ux0();
    let mut app = largest(&tree);
    for _ in 0..10 {
        press(&mut app, &tree, &[Button::Mark, Button::Down]);
    }
    press(&mut app, &tree, &[Button::View]);
    assert_eq!(app.mode, Mode::Marked);
    assert_eq!(app.rows.len(), 10);
    step(&mut app, &tree, Button::Right, 8);
    step(&mut app, &tree, Button::Right, 10);
    step(&mut app, &tree, Button::Left, 2);
    step(&mut app, &tree, Button::Left, 0);
}
