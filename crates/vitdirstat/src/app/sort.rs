//! How the Largest and Marked lists are ordered: by size, name or date
//! modified, either way round. L steps to the next key and R reverses the
//! order while a list is open; the Start menu's Sort row and a tap on the
//! list's header do the same. The choice is the `list_sort` setting, so it
//! outlives the app.

use vitdirstat_core::{Metric, NodeId, Tree};

use super::{Action, App, Mode};
use crate::settings::{Choice, Event, Row, Section, Settings};

pub const KEY: &str = "list_sort";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Size,
    Name,
    Date,
}

impl Key {
    pub const ALL: [Key; 3] = [Key::Size, Key::Name, Key::Date];

    pub fn label(self) -> &'static str {
        match self {
            Key::Size => "Size",
            Key::Name => "Name",
            Key::Date => "Date",
        }
    }
}

/// A key and whether its order is the reverse of its first one: largest
/// first, A to Z and newest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sort {
    pub key: Key,
    pub is_reversed: bool,
}

/// The setting's values, in the order [`Sort::value`] indexes them.
const CHOICES: &[Choice] = &[
    Choice::new("size", "Size, largest first"),
    Choice::new("size-asc", "Size, smallest first"),
    Choice::new("name", "Name, A to Z"),
    Choice::new("name-desc", "Name, Z to A"),
    Choice::new("date", "Date, newest first"),
    Choice::new("date-asc", "Date, oldest first"),
];

const ROW: Row = Row { key: KEY, section: Section::Display, label: "Sort lists", hint: None, choices: CHOICES, confirm: false };

pub fn register(settings: &mut Settings) {
    settings.register(ROW);
}

impl Sort {
    fn index(self) -> usize {
        Key::ALL.iter().position(|&k| k == self.key).unwrap_or(0) * 2 + self.is_reversed as usize
    }

    pub fn value(self) -> &'static str {
        CHOICES[self.index()].value
    }

    fn from_value(value: &str) -> Sort {
        let i = CHOICES.iter().position(|c| c.value == value).unwrap_or(0);
        Sort { key: Key::ALL[i / 2], is_reversed: i % 2 == 1 }
    }

    /// The order in words, such as "A to Z".
    pub fn order(self) -> &'static str {
        CHOICES[self.index()].label.split_once(", ").map_or("", |(_, order)| order)
    }

    /// What the list's header shows, such as "Name, A to Z".
    pub fn caption(self) -> &'static str {
        CHOICES[self.index()].label
    }

    #[cfg_attr(not(target_os = "vita"), allow(dead_code))]
    /// The next key in its first order, after Date back to Size.
    pub fn next_key(self) -> Sort {
        let i = Key::ALL.iter().position(|&k| k == self.key).unwrap_or(0);
        Sort { key: Key::ALL[(i + 1) % Key::ALL.len()], is_reversed: false }
    }

    pub fn reversed(self) -> Sort {
        Sort { is_reversed: !self.is_reversed, ..self }
    }

    /// Puts `rows` in this order. Ties go by name, then by id, so the
    /// order never depends on where a row started.
    pub fn apply(self, tree: &Tree, metric: Metric, rows: &mut [NodeId]) {
        let by_name = |a: NodeId, b: NodeId| {
            let (x, y) = (tree.name(a).chars().flat_map(char::to_lowercase), tree.name(b).chars().flat_map(char::to_lowercase));
            x.cmp(y)
        };
        rows.sort_by(|&a, &b| {
            let (x, y) = (tree.node(a), tree.node(b));
            let first = match self.key {
                Key::Size => y.measure(metric).cmp(&x.measure(metric)),
                Key::Name => by_name(a, b),
                Key::Date => y.mtime.cmp(&x.mtime),
            };
            let first = if self.is_reversed { first.reverse() } else { first };
            first.then_with(|| by_name(a, b)).then(a.cmp(&b))
        });
    }
}

impl App {
    pub(super) fn sort(&self) -> Sort {
        Sort::from_value(self.settings.get(KEY))
    }

    /// Changes the list's order, keeping the selected row on its item, and
    /// asks the frontend to save it.
    pub(super) fn set_sort(&mut self, sort: Sort) {
        if !self.settings.set(KEY, sort.value()) {
            return;
        }
        self.actions.push(Action::Settings(Event::Changed { key: KEY, value: sort.value() }));
    }

    #[cfg_attr(not(target_os = "vita"), allow(dead_code))]
    /// Whether L and R sort the open list instead of switching tabs: a list
    /// is open and nothing covers it.
    pub fn sorts_on_shoulders(&self) -> bool {
        self.mode != Mode::Map
            && !self.has_panel()
            && !self.viewers.is_open()
            && !self.tailnet.is_open()
            && !self.settings.is_open
            && !self.connect.is_open()
            && self.usb.panel.is_none()
    }

    #[cfg_attr(not(target_os = "vita"), allow(dead_code))]
    /// L (`is_right` false) steps to the next key, R reverses the order.
    /// Returns whether the screen needs a relayout.
    pub fn shoulder(&mut self, is_right: bool, tree: &Tree) -> bool {
        self.fit_to(tree);
        if !self.sorts_on_shoulders() {
            return false;
        }
        let sort = self.sort();
        self.set_sort(if is_right { sort.reversed() } else { sort.next_key() });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{Button, Status, Usage};
    use crate::font::NoFont;
    use crate::settings::Event;

    /// Three files in two folders, with sizes, names and dates that each
    /// order differently.
    fn card() -> Tree {
        let mut tree = Tree::new("ux0:", 0);
        let data = tree.add_dir(tree.root(), "data");
        for (name, size, mtime) in [("b.bin", 300, 1_700_000_000), ("A.bin", 100, 1_800_000_000), ("c.bin", 200, 1_600_000_000)] {
            let id = tree.add_file(data, name, size);
            tree.node_mut(id).mtime = mtime;
        }
        tree.node_mut(data).mtime = 1_650_000_000;
        tree.sort_children(Metric::Logical);
        tree
    }

    fn names(tree: &Tree, sort: Sort) -> Vec<String> {
        let data = tree.find("ux0:data").unwrap();
        let mut rows: Vec<NodeId> = tree.children(data).collect();
        sort.apply(tree, Metric::Logical, &mut rows);
        rows.iter().map(|&id| tree.name(id).to_string()).collect()
    }

    #[test]
    fn each_key_orders_both_ways() {
        let tree = card();
        let s = |key, is_reversed| Sort { key, is_reversed };
        assert_eq!(names(&tree, s(Key::Size, false)), ["b.bin", "c.bin", "A.bin"]);
        assert_eq!(names(&tree, s(Key::Size, true)), ["A.bin", "c.bin", "b.bin"]);
        assert_eq!(names(&tree, s(Key::Name, false)), ["A.bin", "b.bin", "c.bin"]);
        assert_eq!(names(&tree, s(Key::Name, true)), ["c.bin", "b.bin", "A.bin"]);
        assert_eq!(names(&tree, s(Key::Date, false)), ["A.bin", "b.bin", "c.bin"]);
        assert_eq!(names(&tree, s(Key::Date, true)), ["c.bin", "b.bin", "A.bin"]);
    }

    #[test]
    fn ties_go_by_name() {
        let mut tree = Tree::new("ux0:", 0);
        for name in ["zeta", "Alpha", "mid"] {
            tree.add_file(tree.root(), name, 5);
        }
        let mut rows: Vec<NodeId> = tree.children(tree.root()).collect();
        Sort { key: Key::Size, is_reversed: true }.apply(&tree, Metric::Logical, &mut rows);
        let got: Vec<&str> = rows.iter().map(|&id| tree.name(id)).collect();
        assert_eq!(got, ["Alpha", "mid", "zeta"]);
    }

    #[test]
    fn values_and_words_round_trip() {
        for key in Key::ALL {
            for is_reversed in [false, true] {
                let sort = Sort { key, is_reversed };
                assert_eq!(Sort::from_value(sort.value()), sort);
            }
        }
        assert_eq!(Sort::from_value("nonsense"), Sort { key: Key::Size, is_reversed: false });
        let name = Sort { key: Key::Name, is_reversed: false };
        assert_eq!((name.caption(), name.order()), ("Name, A to Z", "A to Z"));
        assert_eq!(Sort { key: Key::Date, is_reversed: true }.next_key(), Sort { key: Key::Size, is_reversed: false });
    }

    fn rows(app: &App, tree: &Tree) -> Vec<String> {
        app.rows.iter().map(|&id| tree.name(id).to_string()).collect()
    }

    #[test]
    fn l_and_r_sort_an_open_list_and_keep_the_selection() {
        let tree = card();
        let status = Status { usage: Usage { total: 1 << 30, free: 1 << 29 }, ..Status::default() };
        let mut app = App::new(&tree, Box::new(NoFont));
        app.relayout(&tree, status);
        assert!(!app.sorts_on_shoulders(), "the map keeps L and R for tabs");
        app.press(Button::View, &tree);
        app.relayout(&tree, status);
        assert!(app.sorts_on_shoulders());
        assert_eq!(rows(&app, &tree), ["data", "b.bin", "c.bin", "A.bin"]);
        app.press(Button::Down, &tree);
        app.press(Button::Down, &tree);
        app.take_actions();

        assert!(app.shoulder(false, &tree));
        app.relayout(&tree, status);
        assert_eq!(rows(&app, &tree), ["A.bin", "b.bin", "c.bin", "data"]);
        assert_eq!(tree.name(app.rows[app.row]), "c.bin", "the selection followed its item");
        assert_eq!(app.take_actions(), [Action::Settings(Event::Changed { key: KEY, value: "name" })]);

        assert!(app.shoulder(true, &tree));
        app.relayout(&tree, status);
        assert_eq!(rows(&app, &tree), ["data", "c.bin", "b.bin", "A.bin"]);
        assert_eq!(app.settings.get(KEY), "name-desc");

        app.press(Button::Start, &tree);
        assert!(!app.sorts_on_shoulders(), "an open menu keeps L and R");
    }

    #[test]
    fn the_menu_sort_row_picks_a_key_and_reverses_in_place() {
        use crate::app::menu::MenuItem;
        let tree = card();
        let mut app = App::new(&tree, Box::new(NoFont));
        app.relayout(&tree, Status::default());
        app.press(Button::Start, &tree);
        assert!(!app.menu_items(&tree).contains(&MenuItem::Sort), "no Sort row over the map");
        app.press(Button::Back, &tree);
        app.press(Button::View, &tree);
        app.press(Button::Start, &tree);
        let at = app.menu_items(&tree).iter().position(|&i| i == MenuItem::Sort).unwrap();
        while app.menu.unwrap().index != at {
            app.press(Button::Down, &tree);
        }
        app.press(Button::Right, &tree);
        assert_eq!(app.sort(), Sort { key: Key::Name, is_reversed: false });
        app.press(Button::Open, &tree);
        assert_eq!(app.sort(), Sort { key: Key::Name, is_reversed: true });
        assert!(app.menu.is_some(), "× on Sort leaves the menu open");
        app.press(Button::Left, &tree);
        assert_eq!(app.sort(), Sort { key: Key::Size, is_reversed: false });
    }
}
