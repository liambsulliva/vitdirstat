//! The file operation screens driven by buttons, as a person would, with
//! real files in a temporary folder standing in for the card.

use std::path::PathBuf;

use vitdirstat_core::fileop::{Access, Choice, Fs, FsError, Hooks, Job, Op, Progress, Run};
use vitdirstat_core::{Rules, Tree};

use super::{Action, App, Button, Request, Status, Usage, find_path};
use crate::card::HostCard;
use crate::font::NoFont;

struct Card {
    dir: PathBuf,
    // The USB lock tests claim ux0 for the whole process; while one runs,
    // every file operation here would be refused, so they take turns.
    _serial: std::sync::MutexGuard<'static, ()>,
}

impl Drop for Card {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Made-up files on ux0 and an empty uma0, and the scan tree of ux0.
fn setup(name: &str) -> (Card, Tree, App) {
    let serial = crate::usb::lock::TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("vitdirstat-ops-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let files: &[(&str, usize)] = &[
        ("data/gamex/level0/a.bin", 3000),
        ("data/gamex/level0/b.bin", 2000),
        ("data/gamex/c.dat", 500),
        ("video/clip.mp4", 900),
        ("tai/config.txt", 40),
    ];
    let mut tree = Tree::new("ux0:", 512);
    for (path, size) in files {
        let real = dir.join("ux0").join(path);
        std::fs::create_dir_all(real.parent().unwrap()).unwrap();
        std::fs::write(&real, vec![b'x'; *size]).unwrap();
        let mut at = tree.root();
        let parts: Vec<&str> = path.split('/').collect();
        for (i, part) in parts.iter().enumerate() {
            let found = tree.children(at).find(|&c| tree.name(c) == *part);
            at = match found {
                Some(c) => c,
                None if i + 1 == parts.len() => tree.add_file(at, part, *size as u64),
                None => tree.add_dir(at, part),
            };
        }
    }
    std::fs::create_dir_all(dir.join("uma0")).unwrap();
    tree.sort_children(vitdirstat_core::Metric::Allocated);
    // Every folder read, as a finished scan leaves them.
    for id in 0..tree.len() as vitdirstat_core::NodeId {
        if tree.node(id).is_dir() {
            tree.node_mut(id).flags |= vitdirstat_core::tree::flags::SCANNED;
        }
    }
    let mut app = App::new(&tree, Box::new(NoFont));
    app.set_tabs(vec!["ux0".into(), "uma0".into(), "All".into()], 0);
    app.set_card(Box::new(HostCard::new(&dir, &["ux0", "uma0"])));
    app.relayout(&tree, status());
    (Card { dir, _serial: serial }, tree, app)
}

fn status() -> Status {
    Status { usage: Usage { total: 1 << 30, free: 1 << 29 }, progress: None, scanned_at: 0, utc_offset: 0 }
}

fn select(app: &mut App, tree: &Tree, path: &str) {
    let id = find_path(tree, path).unwrap();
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

fn field<'a>(trace: &'a str, key: &str) -> &'a str {
    let at = trace.find(&format!(" {key}=")).map(|i| i + key.len() + 2).or_else(|| trace.starts_with(&format!("{key}=")).then_some(key.len() + 1)).unwrap();
    let rest = &trace[at..];
    if let Some(quoted) = rest.strip_prefix('"') {
        &quoted[..quoted.find('"').unwrap()]
    } else {
        rest.split(' ').next().unwrap()
    }
}

/// Moves the menu to `item` with ↓ and returns.
fn menu_to(app: &mut App, tree: &Tree, item: &str) {
    press(app, tree, &[Button::Start]);
    for _ in 0..20 {
        let t = app.trace(tree);
        if field(&t, "menu").starts_with(&format!("{item}:")) {
            return;
        }
        press(app, tree, &[Button::Down]);
    }
    panic!("no {item} in the menu: {}", app.trace(tree));
}

struct Quiet;

impl Hooks for Quiet {
    fn save(&mut self, _: Option<&[u8]>) -> Result<(), FsError> {
        Ok(())
    }
    fn progress(&mut self, _: &Progress) {}
    fn keep_going(&mut self) -> bool {
        true
    }
}

/// Runs the job the app asked for, on the real files, as the worker does.
fn run_requested(app: &mut App, card: &Card) -> Job {
    let mut job = app
        .take_requests()
        .into_iter()
        .find_map(|r| if let Request::Start(j) = r { Some(j) } else { None })
        .expect("no job requested");
    let rules = Rules::builtin();
    let access = Access::new(&rules, job.expert);
    let mut fs = HostCard::new(&card.dir, &["ux0", "uma0"]);
    assert_eq!(job.run(&mut fs, &access, &mut Quiet, None), Run::Finished);
    job
}

#[test]
fn start_menu_lists_file_operations() {
    let (_card, tree, mut app) = setup("menu");
    select(&mut app, &tree, "ux0:data/gamex");
    press(&mut app, &tree, &[Button::Start]);
    let items: Vec<String> = app.menu_items(&tree).iter().map(|i| format!("{i:?}")).collect();
    assert_eq!(items, ["Details", "Mark", "Copy", "Move", "Rename", "NewFolder", "Delete", "Device", "Rescan", "Export", "Ftp", "Tailnet", "Settings"]);
    // → jumps to the right column, → again picks the next device there.
    press(&mut app, &tree, &[Button::Right]);
    assert_eq!(field(&app.trace(&tree), "menu"), "Device:ux0");
    press(&mut app, &tree, &[Button::Right]);
    assert_eq!(field(&app.trace(&tree), "menu"), "Device:uma0");
    press(&mut app, &tree, &[Button::Left, Button::Down, Button::Left]);
    assert_eq!(field(&app.trace(&tree), "menu"), "Mark:ux0");
    press(&mut app, &tree, &[Button::Back]);
    assert_eq!(field(&app.trace(&tree), "menu"), "closed");

    // A locked item: Move, Rename and Delete stay listed, greyed.
    select(&mut app, &tree, "ux0:tai");
    let (context, _) = app.menu_rows(&tree);
    let delete = context.iter().find(|r| r.item == super::menu::MenuItem::Delete).unwrap();
    assert!(delete.disabled);
    assert!(delete.note.as_ref().unwrap().starts_with("Locked because"));
}

#[test]
fn copy_to_another_device_through_the_picker() {
    let (card, tree, mut app) = setup("copy");
    select(&mut app, &tree, "ux0:data/gamex");
    menu_to(&mut app, &tree, "Copy");
    press(&mut app, &tree, &[Button::Open]);
    assert_eq!(field(&app.trace(&tree), "ops"), "Dest:Copy:ux0:data:0");
    // The picker starts in the item's folder; → goes to uma0's root.
    press(&mut app, &tree, &[Button::Right]);
    assert_eq!(field(&app.trace(&tree), "ops"), "Dest:Copy:uma0::0");
    // New folder here, through the keyboard.
    press(&mut app, &tree, &[Button::Open]);
    assert!(field(&app.trace(&tree), "ops").starts_with("Name:Pick:0:-"));
    press(&mut app, &tree, &[Button::Open]);
    assert!(app.take_requests().iter().any(|r| matches!(r, Request::Keyboard { text, .. } if text == "New folder")));
    app.keyboard_done(Some("Backups".into()));
    press(&mut app, &tree, &[Button::Open]);
    assert_eq!(field(&app.trace(&tree), "ops"), "Dest:Copy:uma0:Backups:1");
    press(&mut app, &tree, &[Button::View]);
    assert_eq!(field(&app.trace(&tree), "ops"), "Progress:0");
    let job = run_requested(&mut app, &card);
    assert!(card.dir.join("uma0/Backups/gamex/level0/a.bin").exists());
    assert!(card.dir.join("ux0/data/gamex/level0/a.bin").exists());
    app.job_done(job.op, job.summary());
    // It worked: the modal closes and one line says so.
    assert_eq!(field(&app.trace(&tree), "ops"), "none");
    assert_eq!(field(&app.trace(&tree), "toast"), "Copied gamex to uma0:Backups.");
}

#[test]
fn picker_refuses_what_cant_work() {
    let (_card, tree, mut app) = setup("refuse");
    select(&mut app, &tree, "ux0:data/gamex");
    menu_to(&mut app, &tree, "Move");
    press(&mut app, &tree, &[Button::Open, Button::View]);
    assert_eq!(field(&app.trace(&tree), "toast"), "It is already here.");
    assert!(field(&app.trace(&tree), "ops").starts_with("Dest:Move:ux0:data"));
    // Into its own folder.
    press(&mut app, &tree, &[Button::Down]);
    assert!(field(&app.trace(&tree), "ops").ends_with(":1"));
    press(&mut app, &tree, &[Button::Open]);
    assert!(field(&app.trace(&tree), "ops").starts_with("Dest:Move:ux0:data:1"), "a source folder can't be opened");
    // Up to the root, then ○ closes from there.
    press(&mut app, &tree, &[Button::Back]);
    assert_eq!(field(&app.trace(&tree), "ops"), "Dest:Move:ux0::1");
    press(&mut app, &tree, &[Button::Back]);
    assert_eq!(field(&app.trace(&tree), "ops"), "none");
}

#[test]
fn delete_needs_the_full_hold() {
    let (card, tree, mut app) = setup("delete");
    app.ops.settings.hold_ms = 1000;
    select(&mut app, &tree, "ux0:video/clip.mp4");
    press(&mut app, &tree, &[Button::Mark]);
    assert_eq!(field(&app.trace(&tree), "marked"), "1");
    select(&mut app, &tree, "ux0:data/gamex/c.dat");
    menu_to(&mut app, &tree, "Delete");
    press(&mut app, &tree, &[Button::Open]);
    assert_eq!(field(&app.trace(&tree), "ops"), "Confirm:2");
    // A short press and let go does nothing.
    press(&mut app, &tree, &[Button::Open]);
    assert!(!app.tick(&tree));
    assert_eq!(field(&app.trace(&tree), "ops"), "Confirm:2:held");
    app.release(Button::Open);
    std::thread::sleep(std::time::Duration::from_millis(1100));
    assert!(!app.tick(&tree));
    assert!(app.take_requests().is_empty());
    // Holding the whole second deletes.
    press(&mut app, &tree, &[Button::Open]);
    std::thread::sleep(std::time::Duration::from_millis(1050));
    assert!(app.tick(&tree));
    let job = run_requested(&mut app, &card);
    assert_eq!(job.op, Op::Delete);
    assert!(!card.dir.join("ux0/video/clip.mp4").exists());
    assert!(!card.dir.join("ux0/data/gamex/c.dat").exists());
    assert!(card.dir.join("ux0/data/gamex/level0/a.bin").exists());
    app.job_done(job.op, job.summary());
    assert_eq!(field(&app.trace(&tree), "marked"), "0");
}

#[test]
fn rename_and_new_folder_through_the_keyboard() {
    let (card, tree, mut app) = setup("rename");
    select(&mut app, &tree, "ux0:video/clip.mp4");
    press(&mut app, &tree, &[Button::Mark]);
    menu_to(&mut app, &tree, "Rename");
    press(&mut app, &tree, &[Button::Open]);
    assert_eq!(field(&app.trace(&tree), "ops"), "Name:Rename:0:-:clip.mp4");
    // Unchanged, the name can't be used yet.
    press(&mut app, &tree, &[Button::Down, Button::Open]);
    assert_eq!(field(&app.trace(&tree), "toast"), "Type a new name first.");
    press(&mut app, &tree, &[Button::Up, Button::Open]);
    assert_eq!(field(&app.trace(&tree), "ops"), "Name:Rename:0:kb:clip.mp4");
    // Buttons wait while the keyboard is up.
    press(&mut app, &tree, &[Button::Back]);
    assert_eq!(field(&app.trace(&tree), "ops"), "Name:Rename:0:kb:clip.mp4");
    app.keyboard_done(Some("bad:name".into()));
    press(&mut app, &tree, &[Button::Open]);
    assert!(field(&app.trace(&tree), "toast").contains("can't contain"));
    press(&mut app, &tree, &[Button::Up, Button::Open]);
    app.keyboard_done(None);
    assert_eq!(field(&app.trace(&tree), "ops"), "Name:Rename:0:-:bad:name");
    press(&mut app, &tree, &[Button::Open]);
    app.keyboard_done(Some("Holiday clip.mp4".into()));
    press(&mut app, &tree, &[Button::Open]);
    // The rename runs on the worker, which checks it in full.
    assert!(field(&app.trace(&tree), "ops").starts_with("Progress"));
    assert!(app.take_actions().contains(&Action::Ops));
    let job = run_requested(&mut app, &card);
    assert_eq!(job.op, Op::Rename);
    app.job_done(job.op, job.summary());
    assert_eq!(field(&app.trace(&tree), "ops"), "none");
    assert_eq!(field(&app.trace(&tree), "toast"), "Renamed clip.mp4 to Holiday clip.mp4.");
    assert!(card.dir.join("ux0/video/Holiday clip.mp4").exists());
    assert!(!card.dir.join("ux0/video/clip.mp4").exists());
    assert!(app.marks.contains("ux0:video/Holiday clip.mp4"), "the mark follows the rename");

    // A case-only rename works on a card that ignores case.
    app.marks.clear();
    let tree2 = tree.clone();
    select(&mut app, &tree2, "ux0:data/gamex");
    menu_to(&mut app, &tree2, "Rename");
    press(&mut app, &tree2, &[Button::Open, Button::Open]);
    app.keyboard_done(Some("GameX".into()));
    press(&mut app, &tree2, &[Button::Open]);
    let job = run_requested(&mut app, &card);
    app.job_done(job.op, job.summary());
    let names: Vec<String> = std::fs::read_dir(card.dir.join("ux0/data")).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(names, ["GameX"]);

    // New folder in the open folder.
    menu_to(&mut app, &tree2, "NewFolder");
    press(&mut app, &tree2, &[Button::Open, Button::Open]);
    app.keyboard_done(Some("Saves".into()));
    press(&mut app, &tree2, &[Button::Open]);
    assert!(card.dir.join("ux0/data/Saves").is_dir());
    assert_eq!(field(&app.trace(&tree2), "toast"), "Made ux0:data/Saves.");
}

#[test]
fn expert_mode_unlocks_after_a_long_hold() {
    let (_card, tree, mut app) = setup("expert");
    select(&mut app, &tree, "ux0:tai");
    press(&mut app, &tree, &[Button::Mark]);
    assert_eq!(field(&app.trace(&tree), "marked"), "0");
    assert_eq!(field(&app.trace(&tree), "details"), "ux0:tai");
    press(&mut app, &tree, &[Button::Back]);
    // Settings' Expert mode row asks first.
    menu_to(&mut app, &tree, "Settings");
    press(&mut app, &tree, &[Button::Open]);
    for _ in 0..20 {
        if field(&app.trace(&tree), "settings").starts_with("expert_mode:") {
            break;
        }
        press(&mut app, &tree, &[Button::Down]);
    }
    assert_eq!(field(&app.trace(&tree), "settings"), "expert_mode:off");
    press(&mut app, &tree, &[Button::Open]);
    assert_eq!(field(&app.trace(&tree), "ops"), "Expert:0");
    // × on Keep it off closes it.
    press(&mut app, &tree, &[Button::Open]);
    assert_eq!(field(&app.trace(&tree), "expert"), "false");
    press(&mut app, &tree, &[Button::Open]);
    assert_eq!(field(&app.trace(&tree), "ops"), "Expert:0");
    press(&mut app, &tree, &[Button::Down, Button::Open]);
    assert_eq!(field(&app.trace(&tree), "ops"), "Expert:1:held");
    std::thread::sleep(std::time::Duration::from_millis(1600));
    assert!(!app.tick(&tree), "1.5 s isn't long enough for Expert mode");
    std::thread::sleep(std::time::Duration::from_millis(1500));
    assert!(app.tick(&tree));
    assert_eq!(field(&app.trace(&tree), "expert"), "true");
    assert_eq!(field(&app.trace(&tree), "ops"), "none");
    assert_eq!(field(&app.trace(&tree), "settings"), "expert_mode:on");
    press(&mut app, &tree, &[Button::Back]);
    assert_eq!(field(&app.trace(&tree), "settings"), "closed");
    // ux0:tai now takes a mark, with a caution line.
    press(&mut app, &tree, &[Button::Mark]);
    assert_eq!(field(&app.trace(&tree), "marked"), "1");
}

#[test]
fn progress_conflict_and_recovery_answer_the_worker() {
    let (_card, tree, mut app) = setup("progress");
    let job = Job::new(1, Op::Copy, Some("uma0:".into()), &["ux0:video/clip.mp4".to_string()], 0);
    let mut view = super::JobView::new(&job);
    app.update_job(view.clone());
    assert_eq!(field(&app.trace(&tree), "ops"), "Progress:0");
    view.conflict = Some(super::ConflictView {
        item: 0,
        name: "clip.mp4".into(),
        dest: "uma0:".into(),
        there: Default::default(),
        this: Default::default(),
        replace_block: Some("Locked.".into()),
        both: "clip (2).mp4".into(),
        left: 2,
    });
    app.update_job(view.clone());
    assert_eq!(field(&app.trace(&tree), "ops"), "Conflict:1:one");
    // Replace is off, so ↑ stays on Keep both.
    press(&mut app, &tree, &[Button::Up, Button::Mark, Button::Open]);
    let reqs = app.take_requests();
    assert!(matches!(reqs.as_slice(), [Request::Resolve(Choice::KeepBoth, true)]), "{reqs:?}");
    view.conflict = None;
    app.update_job(view.clone());
    press(&mut app, &tree, &[Button::Back]);
    assert_eq!(field(&app.trace(&tree), "ops"), "Progress:0:stopping");
    press(&mut app, &tree, &[Button::Back]);
    let reqs = app.take_requests();
    assert!(matches!(reqs.as_slice(), [Request::Cancel]), "one cancel only: {reqs:?}");

    let mut job = Job::new(2, Op::Move, Some("uma0:".into()), &["ux0:video/clip.mp4".to_string()], 0);
    job.settle(&mut HostCard::new(&_card.dir, &["ux0", "uma0"]));
    app.open_recovery(job.recovery("1 Dec, 10:00"));
    assert_eq!(field(&app.trace(&tree), "ops"), "Recovery:0");
    press(&mut app, &tree, &[Button::Right, Button::Left, Button::Open]);
    assert!(matches!(app.take_requests().as_slice(), [Request::Recover(true)]));
}

/// The host card refuses to rename onto an existing file, like the
/// engine's tests expect of every card.
#[test]
fn host_card_never_replaces() {
    let (card, _tree, _app) = setup("strict");
    let mut fs = HostCard::new(&card.dir, &["ux0", "uma0"]);
    assert_eq!(fs.rename("ux0:video/clip.mp4", "ux0:tai/config.txt"), Err(FsError::EXISTS));
    assert!(fs.stat("ux0:nothing").unwrap_err().is_not_found());
}

/// Renaming a folder moves everything in it, so a folder holding apps
/// can't be renamed without Expert mode.
#[test]
fn rename_checks_what_a_folder_holds() {
    let (card, tree, mut app) = setup("rename-holds");
    let app_dir = card.dir.join("ux0/app/ABCD00001");
    std::fs::create_dir_all(&app_dir).unwrap();
    std::fs::write(app_dir.join("eboot.bin"), b"x").unwrap();
    app.open_rename("ux0:app", &tree);
    assert_eq!(field(&app.trace(&tree), "ops"), "none");
    assert!(field(&app.trace(&tree), "toast").starts_with("Use Uninstall for ABCD00001 inside it."), "{}", app.trace(&tree));
    // A folder of plain files still renames.
    app.open_rename("ux0:data/gamex", &tree);
    assert!(field(&app.trace(&tree), "ops").starts_with("Name:Rename"));
    press(&mut app, &tree, &[Button::Back]);
    // With Expert mode on, it asks with a caution line.
    app.settings.set("expert_mode", "on");
    app.open_rename("ux0:app", &tree);
    assert!(field(&app.trace(&tree), "ops").starts_with("Name:Rename"), "{}", app.trace(&tree));
    match app.ops.screens.last() {
        Some(super::ops::Screen::Name { caution, .. }) => assert!(caution.as_deref().is_some_and(|c| c.starts_with("Use Uninstall")), "{caution:?}"),
        _ => panic!("no name dialog"),
    }
}

#[test]
fn jobs_carry_the_scan_of_their_sources() {
    // Run 12: the worker read all 62,215 files of a folder before the bar
    // moved. A job now takes the scan's copy of each source along.
    let (card, tree, mut app) = setup("scanned");
    app.ops.settings.hold_ms = 200;
    select(&mut app, &tree, "ux0:data/gamex");
    menu_to(&mut app, &tree, "Delete");
    press(&mut app, &tree, &[Button::Open, Button::Open]);
    std::thread::sleep(std::time::Duration::from_millis(250));
    assert!(app.tick(&tree));
    let requests = app.take_requests();
    let job = requests.iter().find_map(|r| if let Request::Start(j) = r { Some(j) } else { None }).expect("no job requested");
    let sub = job.items[0].scanned.as_ref().expect("no scan copy on the delete");
    assert_eq!(sub.name(sub.root()), "ux0:data/gamex");
    assert_eq!(sub.node(sub.root()).files, 3);
    // The worker's check then needs nothing from the card but the source
    // itself, and the delete still runs on the real files.
    let mut job = job.clone();
    let rules = Rules::builtin();
    let access = Access::new(&rules, false);
    let mut fs = HostCard::new(&card.dir, &["ux0", "uma0"]);
    assert_eq!(job.run(&mut fs, &access, &mut Quiet, None), Run::Finished);
    assert_eq!((job.items[0].files, job.items[0].bytes), (3, 5500));
    assert!(!card.dir.join("ux0/data/gamex").exists());
    app.job_done(job.op, job.summary());
    press(&mut app, &tree, &[Button::Open]);

    // A copy through the picker carries it too.
    select(&mut app, &tree, "ux0:video/clip.mp4");
    menu_to(&mut app, &tree, "Copy");
    press(&mut app, &tree, &[Button::Open, Button::Right, Button::View]);
    let job = app.take_requests().into_iter().find_map(|r| if let Request::Start(j) = r { Some(j) } else { None }).expect("no copy requested");
    assert_eq!(job.items[0].scanned.as_ref().map(|t| t.node(0).size), Some(900));
}

// The 520 px modals: each state draws one centred panel of the mockup's
// width, and its trace says which state it is.

fn assert_modal(app: &App, what: &str) {
    let p = app.panel.unwrap_or_else(|| panic!("{what}: no panel"));
    assert_eq!(p.w, super::modal::MODAL_W, "{what}: {p:?}");
    assert_eq!(p.x, (super::SCREEN_W as i32 - p.w) / 2, "{what}: not centred, {p:?}");
    assert!(p.h <= super::modal::MODAL_MAX_H, "{what}: {} px tall", p.h);
}

fn view(app: &App, title: &str, op: Op, dest: Option<&str>, done: u64, total: u64) -> super::ops::JobView {
    let mut job = Job::new(1, op, dest.map(str::to_string), &["ux0:data/gamex".to_string()], 0);
    job.progress = Progress { done_bytes: done, total_bytes: total, current: "level0/a.bin".into(), ..Progress::default() };
    let mut v = super::ops::JobView::new(&job);
    v.title = title.into();
    let _ = app;
    v
}

#[test]
fn every_state_is_one_520_px_modal() {
    let (_card, tree, mut app) = setup("modals");
    // Select: the picker.
    select(&mut app, &tree, "ux0:data/gamex");
    menu_to(&mut app, &tree, "Copy");
    press(&mut app, &tree, &[Button::Open]);
    assert!(field(&app.trace(&tree), "ops").starts_with("Dest:Copy:"));
    assert_modal(&app, "picker");
    // The device line: → shows the next device, and a tap on its right
    // half does the same.
    press(&mut app, &tree, &[Button::Right]);
    assert_eq!(field(&app.trace(&tree), "ops"), "Dest:Copy:uma0::0");
    press(&mut app, &tree, &[Button::Left]);
    // New folder here opens the name dialog in its own modal.
    press(&mut app, &tree, &[Button::Up, Button::Up, Button::Up, Button::Open]);
    assert!(field(&app.trace(&tree), "ops").starts_with("Name:Pick:0:"), "{}", app.trace(&tree));
    assert_modal(&app, "name");
    press(&mut app, &tree, &[Button::Back]);
    assert!(field(&app.trace(&tree), "ops").starts_with("Dest:Copy:"));
    assert_modal(&app, "picker again");
    press(&mut app, &tree, &[Button::Back, Button::Back, Button::Back]);
    assert_eq!(field(&app.trace(&tree), "ops"), "none");

    // Confirm: the delete hold bar.
    select(&mut app, &tree, "ux0:data/gamex");
    menu_to(&mut app, &tree, "Delete");
    press(&mut app, &tree, &[Button::Open]);
    assert_eq!(field(&app.trace(&tree), "ops"), "Confirm:1");
    assert_modal(&app, "delete confirm");
    // One rect per footer hint, inside the panel.
    assert_eq!(app.ops.hint_rects.len(), 1);
    assert!(app.panel.unwrap().contains(app.ops.hint_rects[0].x + 10, app.ops.hint_rects[0].y + 10));
    press(&mut app, &tree, &[Button::Back]);

    // Progress, then a conflict inside the same modal, then progress again.
    app.ops.screens = vec![super::ops::Screen::Progress];
    app.update_job(view(&app, "Copying gamex", Op::Copy, Some("uma0:"), 500, 1000));
    app.relayout(&tree, status());
    assert_eq!(field(&app.trace(&tree), "ops"), "Progress:50");
    assert_modal(&app, "progress");
    let progress = app.panel.unwrap();
    let mut v = view(&app, "Copying gamex", Op::Copy, Some("uma0:"), 500, 1000);
    v.conflict = Some(super::ops::ConflictView {
        item: 0,
        name: "gamex".into(),
        dest: "uma0:".into(),
        there: super::ops::Side { bytes: 100, files: 3, is_dir: true },
        this: super::ops::Side { bytes: 5500, files: 3, is_dir: true },
        replace_block: None,
        both: "gamex (2)".into(),
        left: 0,
    });
    app.update_job(v);
    app.relayout(&tree, status());
    assert_eq!(field(&app.trace(&tree), "ops"), "Conflict:1:one");
    assert_modal(&app, "conflict");
    let conflict = app.panel.unwrap();
    assert!(conflict.h > progress.h);
    // □ ticks "Do this for the rest"; ○ skips, and the bar comes back.
    press(&mut app, &tree, &[Button::Mark]);
    assert_eq!(field(&app.trace(&tree), "ops"), "Conflict:1:all");
    press(&mut app, &tree, &[Button::Back]);
    assert!(app.take_requests().iter().any(|r| matches!(r, Request::Resolve(Choice::Skip, true))));
    // The press redraws the smaller modal alone; what the conflict covered
    // comes back from the map under it.
    let under = app.ops.backdrop.clone().expect("a backdrop under the modal");
    app.draw_ops(&tree);
    let now = app.panel.unwrap();
    assert!(now.h < conflict.h);
    let (x, y) = (conflict.x + 4, conflict.y + 2);
    assert!(!now.contains(x, y));
    assert_eq!(app.pixels[y as usize * super::SCREEN_W as usize + x as usize], under[y as usize * super::SCREEN_W as usize + x as usize]);
    // ○ on the bar asks to stop, and the footer says so.
    press(&mut app, &tree, &[Button::Back]);
    assert!(app.take_requests().iter().any(|r| matches!(r, Request::Cancel)));
    assert_eq!(field(&app.trace(&tree), "ops"), "Progress:50:stopping");
}

#[test]
fn a_failure_keeps_the_modal_and_a_stop_closes_it() {
    let (card, tree, mut app) = setup("failure");
    // A copy whose item fails: the modal stays on the summary.
    std::fs::remove_file(card.dir.join("ux0/data/gamex/c.dat")).unwrap();
    let mut job = Job::new(2, Op::Copy, Some("uma0:".into()), &["ux0:data/gamex/c.dat".to_string()], 0);
    let rules = Rules::builtin();
    let access = Access::new(&rules, false);
    let mut fs = HostCard::new(&card.dir, &["ux0", "uma0"]);
    assert_eq!(job.run(&mut fs, &access, &mut Quiet, None), Run::Finished);
    app.ops.screens = vec![super::ops::Screen::Progress];
    app.ops.job = Some(super::ops::JobView::new(&job));
    app.job_done(job.op, job.summary());
    app.relayout(&tree, status());
    assert_eq!(field(&app.trace(&tree), "ops"), "Summary:Copied 0 of 1 item");
    assert_modal(&app, "failure");
    press(&mut app, &tree, &[Button::Open]);
    assert_eq!(field(&app.trace(&tree), "ops"), "none");

    // A stopped copy closes with one line.
    let mut job = Job::new(3, Op::Copy, Some("uma0:".into()), &["ux0:video/clip.mp4".to_string()], 0);
    job.stopped = true;
    app.ops.screens = vec![super::ops::Screen::Progress];
    app.ops.job = Some(super::ops::JobView::new(&job));
    app.job_done(job.op, job.summary());
    assert_eq!(field(&app.trace(&tree), "ops"), "none");
    assert_eq!(field(&app.trace(&tree), "toast"), "Copy stopped after 0 of 1 item.");
}

#[test]
fn the_unfinished_move_asks_in_the_same_modal() {
    let (_card, tree, mut app) = setup("recovery");
    let recovery = vitdirstat_core::fileop::Recovery {
        title: "A move didn't finish".into(),
        lead: "VitDirStat closed during a move on 30 Nov, 08:38.".into(),
        sections: vec![vitdirstat_core::fileop::Section {
            heading: "Copied, but still on ux0 too".into(),
            rows: vec![vitdirstat_core::fileop::Row { name: "pack.vpk".into(), detail: "The copy in uma0:downloads is complete.".into(), bytes: 9 }],
        }],
        finish: "Removes the original of pack.vpk.".into(),
        stop: "Removes the extra copy and keeps what already moved.".into(),
    };
    app.open_recovery(recovery);
    app.relayout(&tree, status());
    assert_eq!(field(&app.trace(&tree), "ops"), "Recovery:0");
    assert_modal(&app, "recovery");
    press(&mut app, &tree, &[Button::Down]);
    assert_eq!(field(&app.trace(&tree), "ops"), "Recovery:1");
    press(&mut app, &tree, &[Button::Open]);
    assert!(app.take_requests().iter().any(|r| matches!(r, Request::Recover(false))));
    assert!(field(&app.trace(&tree), "ops").starts_with("Progress"));
}

#[test]
fn opening_a_modal_from_a_list_asks_for_a_compose() {
    // Device run 1: × on the Marked view's Delete row opened the confirm,
    // but only the list was redrawn, so the modal never appeared.
    let (_card, tree, mut app) = setup("compose");
    select(&mut app, &tree, "ux0:video/clip.mp4");
    press(&mut app, &tree, &[Button::Mark, Button::View, Button::View]);
    assert_eq!(field(&app.trace(&tree), "mode"), "Marked");
    press(&mut app, &tree, &[Button::Down]);
    assert!(app.press(Button::Open, &tree), "the press that opens the confirm must ask for a relayout");
    assert_eq!(field(&app.trace(&tree), "ops"), "Confirm:1");
}

#[test]
fn text_draws_the_button_shapes_the_font_lacks() {
    // Device run 1: "Press □ on a tile…" showed "_" where the square goes.
    let (_card, _tree, mut app) = setup("shapes");
    let w = super::SCREEN_W as usize;
    let (x, y) = (100, 200);
    let at = |app: &App, px: i32, py: i32| app.pixels[py as usize * w + px as usize];
    for px in 90..140 {
        for py in 180..210 {
            app.pixels[py * w + px] = vitdirstat_core::palette::BG;
        }
    }
    let end = app.text(x, y, "□", vitdirstat_core::text::META, vitdirstat_core::palette::FG_MUTED);
    // NoFont draws nothing, so the square starts one pixel in.
    assert_eq!(at(&app, x + 1, y - 10), vitdirstat_core::palette::FG_MUTED, "top edge");
    assert_eq!(at(&app, x + 10, y - 5), vitdirstat_core::palette::FG_MUTED, "right edge");
    assert_eq!(at(&app, x + 5, y - 5), vitdirstat_core::palette::BG, "hollow inside");
    assert_eq!(end, x + 13);
}

// T2's review of the modal port.

#[test]
fn a_ring_at_the_screen_edge_is_clipped() {
    // #5: ○ within 11 px of the top indexed past the buffer and panicked.
    let (_card, _tree, mut app) = setup("edge");
    let meta = vitdirstat_core::text::META;
    app.text(10, 3, "○ top", meta, vitdirstat_core::palette::FG);
    app.text(super::SCREEN_W as i32 - 4, 300, "○", meta, vitdirstat_core::palette::FG);
    app.text(-6, 300, "△ □", meta, vitdirstat_core::palette::FG);
    app.text(10, super::SCREEN_H as i32 + 4, "○", meta, vitdirstat_core::palette::FG);
}

#[test]
fn shapes_measure_at_the_width_they_draw() {
    // #4: width, truncate and wrap measured ○ △ □ at the font's advance.
    let (_card, _tree, mut app) = setup("measure");
    let meta = vitdirstat_core::text::META;
    let line = "Mark something with □ first.";
    let w = app.width(line, meta);
    let drawn = app.text(0, 300, line, meta, vitdirstat_core::palette::FG);
    assert_eq!(w, drawn, "measured and drawn widths differ");
    assert_eq!(app.width("□", meta), 13);
    assert_eq!(app.truncate(line, meta, w), line, "it fits its own width");
    assert!(app.truncate(line, meta, w - 1).ends_with('…'));
}

#[test]
fn a_modal_job_stopped_on_its_last_item_still_says_so() {
    // #3: Stop during the last item that then finished read as not stopped.
    let (_card, tree, mut app) = setup("laststop");
    app.viewers.confirm = Some(super::files::Confirm::Install { src: "ux0:dl/pack.vpk".into(), info: None, free: 1 << 30 });
    let mut job = Job::new(4, Op::Install, None, &["ux0:dl/pack.vpk".to_string()], 0);
    app.start_modal_job(job.clone());
    let _ = app.take_requests();
    job.items[0].phase = vitdirstat_core::fileop::Phase::Done;
    job.stopped = true;
    let summary = job.summary();
    assert!(summary.stopped && !summary.sections.iter().any(|s| s.heading == "Not done"));
    app.job_done(job.op, summary);
    assert!(app.trace(&tree).contains(" failed:Stopped"), "{}", app.trace(&tree));
}

#[test]
fn summary_scroll_counts_only_the_rows_it_draws() {
    // #6: ↓ counted Done rows and headings the summary never draws.
    let (_card, tree, mut app) = setup("scroll");
    let row = |n: &str| vitdirstat_core::fileop::Row { name: n.into(), detail: "x".into(), bytes: 1 };
    let summary = vitdirstat_core::fileop::Summary {
        title: "Copied 6 of 8 items".into(),
        lead: String::new(),
        counts: String::new(),
        sections: vec![
            vitdirstat_core::fileop::Section { heading: "Done".into(), rows: (0..6).map(|i| row(&format!("d{i}"))).collect() },
            vitdirstat_core::fileop::Section { heading: "Failed".into(), rows: vec![row("f1"), row("f2")] },
        ],
        keeps_open: true,
        stopped: false,
        toast: String::new(),
    };
    app.job_done(Op::Copy, summary);
    press(&mut app, &tree, &[Button::Down, Button::Down, Button::Down]);
    match app.ops.screens.last() {
        Some(super::ops::Screen::Summary { scroll, .. }) => assert_eq!(*scroll, 0, "two rows fit without scrolling"),
        _ => panic!("no summary"),
    }
}

#[test]
fn new_folder_holds_the_usb_lock() {
    // #8: the folder was made without the lock USB mode takes.
    let (card, tree, mut app) = setup("usbfolder");
    app.open_new_folder("ux0:data");
    let claim = crate::usb::lock::claim("ux0").unwrap();
    press(&mut app, &tree, &[Button::Down, Button::Open]);
    assert!(!card.dir.join("ux0/data/New folder").exists(), "made a folder on a device USB mode has");
    assert!(!field(&app.trace(&tree), "toast").is_empty());
    drop(claim);
}

#[test]
fn a_toast_shows_over_an_open_modal() {
    // #9: the toast was drawn under the modal and dimmed with the map.
    let (_card, tree, mut app) = setup("toastover");
    select(&mut app, &tree, "ux0:data/gamex");
    menu_to(&mut app, &tree, "Copy");
    press(&mut app, &tree, &[Button::Open]);
    app.toast = Some("ux0 doesn't have room for it.".into());
    app.relayout(&tree, status());
    let w = super::SCREEN_W as usize;
    // The toast card's left border, 24 px in and 52 px up from the bottom.
    let (x, y) = (24, super::SCREEN_H as usize - 52 - 20);
    assert_eq!(app.pixels[y * w + x], vitdirstat_core::palette::BORDER);
    assert_eq!(app.pixels[y * w + x + 5], vitdirstat_core::palette::CARD);
    // A press redraws only the modal, and the toast stays on top.
    press(&mut app, &tree, &[Button::Down]);
    assert_eq!(app.pixels[y * w + x + 5], vitdirstat_core::palette::CARD);
    // The modal dims the screen around it, but not the toast.
    let mut out = vec![0u8; w * super::SCREEN_H as usize * 4];
    app.expand(&mut out, w * 4);
    let i = (y * w + x + 5) * 4;
    let rgb = u32::from_le_bytes([out[i], out[i + 1], out[i + 2], 0]);
    assert_eq!(rgb, app.palette[vitdirstat_core::palette::CARD as usize] & 0xffffff, "the toast was dimmed");
}

#[test]
fn a_running_jobs_readings_all_fit() {
    use super::modal::{Block, MODAL_W};
    let (_card, tree, mut app) = setup("readings");
    let labels = |v: &super::ops::JobView| -> Vec<(String, String)> {
        super::ops_draw::readings(v)
            .into_iter()
            .filter_map(|b| if let Block::Info { label, value } = b { Some((label, value)) } else { None })
            .collect()
    };
    let mut v = view(&app, "Copying gamex", Op::Copy, Some("uma0:"), 1 << 40, (1 << 41) - 1);
    v.progress.current = "a-file-with-a-name-long-enough-to-fill-the-whole-dialog-by-itself.bin".into();
    v.started = std::time::Instant::now().checked_sub(std::time::Duration::from_secs(59_999)).unwrap_or(v.started);
    let rows = labels(&v);
    assert_eq!(rows.iter().map(|r| r.0.as_str()).collect::<Vec<_>>(), ["Done", "Time left"]);
    assert_eq!(rows[0].1, "50%, 1.00 TB of 2.00 TB");
    for (label, value) in &rows {
        let w = app.width(value, vitdirstat_core::text::META);
        assert!(w <= MODAL_W - 2 - 48 - 120, "{label}: {value} is {w} px and gets cut off");
    }
    app.ops.screens = vec![super::ops::Screen::Progress];
    app.update_job(v);
    app.relayout(&tree, status());
    assert_modal(&app, "readings");
    let tall = app.panel.unwrap().h;
    // Before there's an estimate the line is already there, so the modal
    // doesn't grow once the job gets going.
    let early = view(&app, "Copying gamex", Op::Copy, Some("uma0:"), 1, 1000);
    assert_eq!(labels(&early)[1].1, "Estimating…");
    app.update_job(early);
    app.relayout(&tree, status());
    assert_eq!(app.panel.unwrap().h, tall);
    assert_eq!(labels(&view(&app, "Deleting gamex", Op::Delete, None, 0, 1000))[0].1, "0%, 0 of 0 files");
}

#[test]
fn metadata_shrinks_before_it_is_cut() {
    use vitdirstat_core::text::{FIT_MIN, META};
    let (_card, _tree, mut app) = setup("fit");
    let line = "uma0:VitDirStat/a/folder/with/a/long/path";
    let w = app.width(line, META);
    assert_eq!(app.fit(line, META, w), (line.to_string(), META), "what fits keeps its size");
    let (text, style) = app.fit(line, META, w * 4 / 5);
    assert_eq!(text, line, "nothing is cut while a smaller size fits");
    assert!(style.size < META.size && style.size >= FIT_MIN);
    assert!(app.width(&text, style) <= w * 4 / 5);
    let (text, style) = app.fit(line, META, w / 3);
    assert!(text.starts_with("uma0:") && text.contains('…') && text.ends_with("path"), "{text}");
    assert_eq!(style.size, FIT_MIN);
    assert!(app.width(&text, style) <= w / 3);
}
