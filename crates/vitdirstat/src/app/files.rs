//! Start menu rows for viewers, archives and installs, and the two confirm
//! panels they open: Extract here (the mockup's `ExtractHere.svelte`) and
//! Install (`InstallConfirm.svelte`). Extract to… goes through the file
//! operations' destination picker. Every job runs on the file operation
//! worker, which unpacks into staging and renames into place.

use vitdirstat_core::fileop::{Job, Op, file_name, parent, stem};
use vitdirstat_core::text::{HEADING, META, SMALL};
use vitdirstat_core::viewer::Kind;
use vitdirstat_core::{NodeId, Rect, Tree, archive, format, palette};

use vitdirstat_core::layout::{SCREEN_H, SCREEN_W};
use super::menu::{MenuItem, Row};
use super::viewer::{self, Request};
use super::{Action, App, Button, find_path};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    Open,
    ShowSfo,
    ExtractHere,
    ExtractTo,
    Install,
}

/// What the install confirm shows, read from the package's param.sfo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstallInfo {
    pub title: String,
    pub title_id: String,
    pub version: String,
    pub package_bytes: u64,
    pub installed_bytes: u64,
    pub destination: String,
    /// The installed version this replaces, if the title is installed.
    pub replaces: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Confirm {
    /// Extract `src` into `<parent>/<stem>`; `unpacked` arrives once the
    /// frontend has read the archive's index.
    ExtractHere { src: String, unpacked: Option<Result<u64, String>>, free: u64, taken: bool },
    Install { src: String, info: Option<Result<InstallInfo, String>>, free: u64 },
}

impl Confirm {
    pub fn trace(&self) -> String {
        match self {
            Confirm::ExtractHere { unpacked, .. } => format!(
                "ExtractHere:{}",
                match unpacked {
                    None => "reading".into(),
                    Some(Ok(b)) => b.to_string(),
                    Some(Err(e)) => e.clone(),
                }
            ),
            Confirm::Install { info, .. } => format!(
                "Install:{}",
                match info {
                    None => "reading".into(),
                    Some(Ok(i)) => i.title_id.clone(),
                    Some(Err(e)) => e.clone(),
                }
            ),
        }
    }
}

const ARCHIVE_W: i32 = 560;
const INSTALL_W: i32 = 640;
const PAD: i32 = 24;
const LABEL_W: i32 = 136;

/// Why nothing may read `path` right now, as the row's note.
fn read_block(path: &str) -> Option<String> {
    crate::usb::lock::check(path).err().map(|e| e.to_string())
}

/// `<folder>/sce_sys/param.sfo` and its size, when the scan saw one.
fn sfo_below(tree: &Tree, id: NodeId) -> Option<(String, u64)> {
    let path = format!("{}/sce_sys/param.sfo", tree.path(id));
    find_path(tree, &path).map(|s| (path, tree.node(s).size))
}

fn is_vpk(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".vpk")
}

/// An app folder ready to install: it has sce_sys/param.sfo and isn't
/// already in an app folder the system manages.
fn is_app_folder(tree: &Tree, id: NodeId) -> bool {
    let path = tree.path(id).to_ascii_lowercase();
    let installed = ["ux0:app/", "ur0:app/", "uma0:app/", "imc0:app/", "xmc0:app/", "grw0:app/", "ux0:patch/"]
        .iter()
        .any(|p| path.starts_with(p));
    !installed && sfo_below(tree, id).is_some()
}

fn row(item: Item, label: impl Into<String>, why: Option<String>) -> Row {
    Row { item: MenuItem::Files(item), label: label.into(), disabled: why.is_some(), note: why }
}

impl App {
    pub(super) fn file_rows(&self, tree: &Tree, id: NodeId) -> Vec<Row> {
        let n = tree.node(id);
        let path = tree.path(id);
        let name = tree.name(id);
        let block = read_block(&path);
        let mut rows = Vec::new();
        if !n.is_dir() {
            rows.push(row(Item::Open, "Open", block.clone()));
        } else if sfo_below(tree, id).is_some() {
            rows.push(row(Item::ShowSfo, "Show param.sfo", block.clone()));
        }
        if !n.is_dir() && archive::is_archive_name(name) {
            let here = block.clone().or_else(|| {
                vitdirstat_core::fileop::device(&path)
                    .eq_ignore_ascii_case(vitdirstat_core::fileop::READ_ONLY_DEVICE)
                    .then(|| "ur0 is read-only, even in Expert mode.".to_string())
            });
            rows.push(row(Item::ExtractHere, "Extract here…", here));
            rows.push(row(Item::ExtractTo, "Extract to…", block.clone()));
        }
        if (!n.is_dir() && is_vpk(name)) || (n.is_dir() && is_app_folder(tree, id)) {
            rows.push(row(Item::Install, "Install", block));
        }
        rows
    }

    pub(super) fn run_file_item(&mut self, item: Item, tree: &Tree) {
        let Some(id) = self.target() else { return };
        let path = tree.path(id);
        if let Err(why) = crate::usb::lock::check(&path) {
            self.say(&why.to_string());
            return;
        }
        match item {
            Item::Open => {
                let kind = viewer::guess(tree.name(id));
                viewer::open(self, path, tree.node(id).size, kind);
            }
            Item::ShowSfo => {
                if let Some((sfo, size)) = sfo_below(tree, id) {
                    viewer::open(self, sfo, size, Kind::Sfo);
                }
            }
            Item::ExtractHere => {
                let folder = parent(&path).unwrap_or(&path).to_string();
                let into = vitdirstat_core::fileop::join(&folder, stem(file_name(&path)));
                let taken = find_path(tree, &into).is_some();
                let free = self.free_on(&path);
                self.viewers.confirm = Some(Confirm::ExtractHere { src: path.clone(), unpacked: None, free, taken });
                self.actions.push(Action::View(Request::Measure { path }));
                draw_confirm(self);
            }
            Item::ExtractTo => self.open_dest(Op::Extract, tree),
            Item::Install => {
                let free = self.free_on("ux0:");
                let size = tree.node(id).size;
                self.viewers.confirm = Some(Confirm::Install { src: path.clone(), info: None, free });
                self.actions.push(Action::View(Request::InstallInfo { path, size }));
                draw_confirm(self);
            }
        }
    }

    /// Free bytes on the device of `path`, from the card.
    fn free_on(&mut self, path: &str) -> u64 {
        let dev = vitdirstat_core::fileop::device(path).to_ascii_lowercase();
        self.ops.card.as_mut().map_or(0, |c| c.devices().into_iter().find(|d| d.device == dev).map_or(0, |d| d.free))
    }
}

/// The frontend read the archive's index.
pub fn set_unpacked(app: &mut App, result: Result<u64, String>) {
    if let Some(Confirm::ExtractHere { unpacked, .. }) = app.viewers.confirm.as_mut() {
        *unpacked = Some(result);
        draw_confirm(app);
    }
}

pub fn set_install_info(app: &mut App, result: Result<InstallInfo, String>) {
    if let Some(Confirm::Install { info, .. }) = app.viewers.confirm.as_mut() {
        *info = Some(result);
        draw_confirm(app);
    }
}

/// Whether × may start the job: the size is known and fits.
fn ready(c: &Confirm) -> bool {
    match c {
        Confirm::ExtractHere { unpacked: Some(Ok(b)), free, .. } => b <= free,
        Confirm::Install { info: Some(Ok(i)), free, .. } => i.installed_bytes <= *free,
        _ => false,
    }
}

/// × starts the job, ○ cancels. Returns true when the map needs drawing.
pub fn press_confirm(app: &mut App, button: Button) -> bool {
    let Some(c) = app.viewers.confirm.clone() else { return false };
    match button {
        Button::Back | Button::Start => {
            app.viewers.confirm = None;
            app.panel = None;
            // Reading a big compressed tar can take minutes; ○ ends it.
            app.actions.push(Action::View(Request::StopMeasure));
            true
        }
        Button::Open if ready(&c) => {
            app.viewers.confirm = None;
            app.panel = None;
            let job = match c {
                Confirm::ExtractHere { src, unpacked: Some(Ok(bytes)), .. } => {
                    let dest = parent(&src).unwrap_or(&src).to_string();
                    let mut job = Job::new(app.job_id(), Op::Extract, Some(dest), std::slice::from_ref(&src), app.now());
                    job.items[0].bytes = bytes;
                    job
                }
                Confirm::Install { src, info: Some(Ok(info)), .. } => {
                    let mut job = Job::new(app.job_id(), Op::Install, None, std::slice::from_ref(&src), app.now());
                    job.items[0].bytes = info.installed_bytes;
                    job
                }
                _ => return true,
            };
            app.start_job(job);
            true
        }
        _ => false,
    }
}

fn hint(app: &mut App, x: i32, y: i32, glyph: &str, label: &str) -> i32 {
    let end = if glyph == "○" {
        app.ring(x + 5, y - 6, 5);
        x + 11
    } else {
        app.text(x, y, glyph, META.bold(), palette::FG)
    };
    app.text(end + 6, y, label, META, palette::FG_MUTED) + 16
}

/// Draws the open confirm over the map, which the expand step dims.
pub fn draw_confirm(app: &mut App) {
    let Some(c) = app.viewers.confirm.clone() else { return };
    let can_go = ready(&c);
    let (w, title, sub, rows, notes, go) = match &c {
        Confirm::ExtractHere { src, unpacked, free, taken } => {
            let name = file_name(src).to_string();
            let folder = stem(&name).to_string();
            let into = vitdirstat_core::fileop::join(parent(src).unwrap_or(src), &folder);
            let dev = vitdirstat_core::fileop::device(src).to_string();
            let (size, mut notes) = match unpacked {
                None => ("Reading the archive…".to_string(), Vec::new()),
                Some(Ok(b)) => (format!("About {}", format::size(*b)), Vec::new()),
                Some(Err(e)) => ("Unknown".to_string(), vec![e.clone()]),
            };
            notes.insert(0, "A folder named after the archive keeps its files together.".to_string());
            if *taken {
                notes.push(format!("{folder} is already here. You choose what happens to it before anything is written."));
            }
            if let Some(Ok(b)) = unpacked {
                if b > free {
                    notes.push(format!("Not enough room. It needs about {}, and {dev} has {} free.", format::size(*b), format::size(*free)));
                }
            }
            let rows = vec![
                ("Into".to_string(), format!("{into}/")),
                ("Unpacked".to_string(), size),
                (format!("Free on {dev}"), format::size(*free)),
            ];
            (ARCHIVE_W, format!("Extract {name} here"), None, rows, notes, "Extract")
        }
        Confirm::Install { src, info, free } => match info {
            Some(Ok(i)) => {
                let mut notes = Vec::new();
                if let Some(v) = &i.replaces {
                    notes.push(format!("Replaces the installed version {v}. Saves and data folders stay."));
                }
                if i.installed_bytes > *free {
                    notes.push(format!("Not enough room. It needs about {} on ux0.", format::size(i.installed_bytes)));
                }
                let rows = vec![
                    ("Title".to_string(), i.title.clone()),
                    ("Title ID".to_string(), i.title_id.clone()),
                    ("Version".to_string(), i.version.clone()),
                    ("Package".to_string(), format::size(i.package_bytes)),
                    ("Installed".to_string(), format!("About {}", format::size(i.installed_bytes))),
                    ("Free on ux0".to_string(), format::size(*free)),
                    ("Installs to".to_string(), i.destination.clone()),
                ];
                (INSTALL_W, format!("Install {}", i.title), Some(src.clone()), rows, notes, "Install")
            }
            Some(Err(e)) => (INSTALL_W, format!("Install {}", file_name(src)), Some(src.clone()), Vec::new(), vec![e.clone()], "Install"),
            None => (INSTALL_W, format!("Install {}", file_name(src)), Some(src.clone()), Vec::new(), vec!["Reading the package…".into()], "Install"),
        },
    };
    let inner = w - 2 - 2 * PAD;
    let head_h = if sub.is_some() { 76 } else { 60 };
    let body_h = 16 + rows.len() as i32 * 31 + 8;
    let notes_h = notes.len() as i32 * 23 + if notes.is_empty() { 0 } else { 12 };
    let h = (2 + head_h + 1 + body_h + notes_h + 1 + 47).min(SCREEN_H as i32 - 32);
    let panel = Rect::new((SCREEN_W as i32 - w) / 2, (SCREEN_H as i32 - h) / 2, w, h);
    app.panel = Some(panel);
    app.fill(panel, palette::BORDER);
    app.fill(Rect::new(panel.x + 1, panel.y + 1, panel.w - 2, panel.h - 2), palette::BG);
    let x = panel.x + 1 + PAD;
    let y = app.baseline(panel.y + 1 + 16, 28.0, HEADING.bold());
    let title = app.truncate(&title, HEADING.bold(), inner);
    app.text(x, y, &title, HEADING.bold(), palette::FG);
    if let Some(sub) = &sub {
        let y = app.baseline(panel.y + 1 + 46, 18.0, SMALL);
        let sub = app.truncate(sub, SMALL, inner);
        app.text(x, y, &sub, SMALL, palette::FG_MUTED);
    }
    app.fill(Rect::new(panel.x + 1, panel.y + 1 + head_h, panel.w - 2, 1), palette::BORDER);
    let mut top = panel.y + 2 + head_h + 16;
    for (label, value) in &rows {
        let y = app.baseline(top, 23.0, META);
        app.text(x, y, label, META, palette::FG_MUTED);
        let value = app.truncate(value, META, inner - LABEL_W - 16);
        app.text(x + LABEL_W + 16, y, &value, META, palette::FG);
        top += 31;
    }
    for note in &notes {
        let y = app.baseline(top, 23.0, META);
        let note = app.truncate(note, META, inner);
        app.text(x, y, &note, META, palette::FG_MUTED);
        top += 23;
    }
    let footer = panel.bottom() - 1 - 47;
    app.fill(Rect::new(panel.x + 1, footer, panel.w - 2, 1), palette::BORDER);
    let y = app.baseline(footer + 1 + 12, 22.5, META);
    let mut hx = x;
    if can_go {
        hx = hint(app, hx, y, "×", go);
    }
    hint(app, hx, y, "○", "Cancel");
    app.dirty = true;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(bytes: u64) -> InstallInfo {
        InstallInfo {
            title: "Made Up".into(),
            title_id: "ABCD00001".into(),
            version: "01.00".into(),
            package_bytes: 10,
            installed_bytes: bytes,
            destination: "ux0:app/ABCD00001".into(),
            replaces: None,
        }
    }

    #[test]
    fn cancelling_a_confirm_stops_its_reading() {
        let tree = Tree::new("ux0:", 0);
        let mut app = App::new(&tree, Box::new(crate::font::NoFont));
        app.viewers.confirm = Some(Confirm::ExtractHere { src: "ux0:dl/a.tar.gz".into(), unpacked: None, free: 1, taken: false });
        assert!(press_confirm(&mut app, Button::Back));
        assert!(app.viewers.confirm.is_none());
        assert!(app.take_actions().contains(&Action::View(Request::StopMeasure)));
    }

    #[test]
    fn confirms_are_ready_only_once_the_size_is_known_and_fits() {
        let mut c = Confirm::ExtractHere { src: "ux0:dl/pack.zip".into(), unpacked: None, free: 100, taken: false };
        assert!(!ready(&c));
        assert_eq!(c.trace(), "ExtractHere:reading");
        if let Confirm::ExtractHere { unpacked, .. } = &mut c {
            *unpacked = Some(Ok(100));
        }
        assert!(ready(&c));
        if let Confirm::ExtractHere { unpacked, .. } = &mut c {
            *unpacked = Some(Ok(101));
        }
        assert!(!ready(&c));
        let i = Confirm::Install { src: "ux0:dl/a.vpk".into(), info: Some(Ok(info(50))), free: 49 };
        assert!(!ready(&i));
        assert_eq!(i.trace(), "Install:ABCD00001");
        let i = Confirm::Install { src: "ux0:dl/a.vpk".into(), info: Some(Err("It has no sce_sys/param.sfo.".into())), free: 49 };
        assert!(!ready(&i));
    }
}

impl App {
    /// A job started from an Extract, Install or Uninstall confirm ended.
    /// `failed` holds the reason when it failed. T3 fills this in; until
    /// then the confirm closes.
    pub(super) fn modal_job_ended(&mut self, failed: Option<String>, stopped: bool) {
        let _ = (failed, stopped);
        self.viewers.confirm = None;
        self.close_overlay();
    }
}
