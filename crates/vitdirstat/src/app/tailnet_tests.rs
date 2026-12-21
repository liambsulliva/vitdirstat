use super::*;
use crate::app::copy_tests::{POPUP_LINE_W, TOAST_W, one_sentence, width};
use crate::app::{Status, Usage};
use crate::font::NoFont;
use crate::tailnet::flow::{CONFIG_MISSING, FILES_MISSING};
use crate::tailnet::release::Installed;
use vitdirstat_core::Tree;

const LOGIN: &str = "https://login.tailscale.com/a/1a2b3c4d5e6f";
const PAGE: &str = "http://192.168.4.37:8080";

struct Rig {
    app: App,
    tree: Tree,
    /// The screens read the USB lock, which tests elsewhere take.
    _serial: std::sync::MutexGuard<'static, ()>,
}

fn release(version: &str) -> Release {
    Release { version: version.into(), url: "https://github.com/x".into(), size: 2_000_000, sha256: "0".repeat(64) }
}

fn rig(installed: Option<(&str, u32)>) -> Rig {
    let tree = Tree::new("ux0:", 4096);
    let mut app = App::new(&tree, Box::new(NoFont));
    app.connect.wifi = true;
    app.tailnet.seen.firmware = 0x0365;
    app.tailnet.seen.installed = installed.map(|(v, api)| Installed::Release { version: v.into(), api });
    let _serial = crate::usb::lock::TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let mut r = Rig { app, tree, _serial };
    r.draw();
    r
}

impl Rig {
    fn draw(&mut self) {
        self.app.relayout(&self.tree, Status { usage: Usage { total: 1 << 30, free: 1 << 29 }, ..Status::default() });
    }

    fn press(&mut self, b: Button) -> &mut Rig {
        self.app.press(b, &self.tree);
        self.draw();
        self
    }

    /// × on a Settings row.
    fn settings(&mut self, key: &str) -> &mut Rig {
        self.app.settings.open();
        while !self.app.settings.trace().starts_with(&format!("settings={key}:")) {
            self.app.press(Button::Down, &self.tree);
        }
        self.press(Button::Open)
    }

    fn asked(&mut self) -> Vec<Request> {
        self.app.take_actions().into_iter().filter_map(|a| if let Action::Tailnet(r) = a { Some(r) } else { None }).collect()
    }

    /// The jobs the screens asked for since the last look.
    fn jobs(&mut self) -> Vec<Job> {
        self.asked().into_iter().filter_map(|r| if let Request::Run { job, .. } = r { Some(job) } else { None }).collect()
    }

    /// An event from the job the screen waits for.
    fn say(&mut self, e: Event) -> &mut Rig {
        let id = self.app.tailnet.job;
        self.app.tailnet_event(id, e);
        self.draw();
        self
    }

    fn flow(&self) -> String {
        let t = self.app.tailnet.trace();
        t.strip_prefix("flow=").unwrap().split(' ').next().unwrap().into()
    }

    fn value(&self, key: &str) -> String {
        row_value(&self.app, key).unwrap().0
    }
}

#[test]
fn a_first_install_from_the_menu_ends_in_ftp() {
    let mut r = rig(None);
    connect::run(&mut r.app, crate::app::MenuItem::Tailnet);
    assert_eq!((r.flow(), r.jobs()), ("looking".into(), vec![Job::Look]));
    r.say(Event::Found(release("1.0.0")));
    assert_eq!(r.flow(), "confirm:1.0.0");
    r.press(Button::Open);
    assert_eq!(r.jobs(), [Job::Install { release: release("1.0.0"), open: true }]);
    r.say(Event::Downloading(1_000_000)).say(Event::Installing);
    r.press(Button::Back);
    assert_eq!(r.flow(), "installing", "the promoter can't be stopped");
    r.say(Event::Installed).say(Event::Starting).say(Event::SignIn(LOGIN.into()));
    assert_eq!(r.flow(), "code");
    assert!(!r.app.trace(&r.tree).contains("login.tailscale"), "the link stays out of the log");
    r.say(Event::Ready);
    assert_eq!(r.flow(), "none");
    let actions = r.app.take_actions();
    assert!(actions.contains(&Action::Connect(connect::Request::StartTailnet)), "{actions:?}");
    assert!(actions.contains(&Action::Tailnet(Request::Run { id: BACKGROUND, job: Job::Leave })));
}

#[test]
fn cancel_stops_the_job_and_its_late_events() {
    let mut r = rig(Some(("1.0.0", 2)));
    open(&mut r.app, Goal::Settings);
    r.say(Event::SignIn(LOGIN.into()));
    let id = r.app.tailnet.job;
    r.press(Button::Back);
    assert!(r.asked().contains(&Request::Cancel));
    assert!(!r.app.tailnet_event(id, Event::Ready));
    assert_eq!(r.flow(), "none");
}

#[test]
fn try_again_continues_from_the_step_that_failed() {
    let mut r = rig(None);
    let failed = || Event::Failed { title: "Tailvita MCP didn't start", reason: "Restart the Vita, then try again.".into() };
    install(&mut r.app, Goal::Settings, release("1.0.0"));
    let first = r.jobs();
    r.say(failed()).press(Button::Open);
    assert_eq!(r.jobs(), first, "nothing is installed yet");
    r.say(Event::Installed).say(failed()).press(Button::Open);
    assert_eq!(r.jobs(), [Job::Open], "installed, so only the start is left");
    assert_eq!(marks(&r), [Mark::Done, Mark::Done, Mark::Running(r.app.tailnet.spin), Mark::Waiting], "the steps already done stay listed");
}

/// The muted lines under the steps of the VitaCompanion screen on top.
fn details(r: &Rig) -> Vec<Option<String>> {
    let Some(Overlay::Companion(install)) = r.app.tailnet.overlays.last() else { return Vec::new() };
    let (blocks, _) = companion_screen(0, install);
    blocks.into_iter().filter_map(|b| if let Block::Step { detail, .. } = b { Some(detail) } else { None }).collect()
}

/// The marks of the steps screen on top.
fn marks(r: &Rig) -> Vec<Mark> {
    let Some(Overlay::Setup { stage, steps, .. }) = r.app.tailnet.overlays.last() else { return Vec::new() };
    let (blocks, _) = steps_screen(r.app.tailnet.spin, stage, steps);
    blocks.into_iter().filter_map(|b| if let Block::Step { mark, .. } = b { Some(mark) } else { None }).collect()
}

#[test]
fn each_step_spins_while_it_runs_and_a_failure_stops_on_its_step() {
    use Mark::{Done, Failed, Running, Waiting};
    let mut r = rig(None);
    install(&mut r.app, Goal::Settings, release("1.0.0"));
    assert_eq!(marks(&r), [Running(0), Waiting, Waiting, Waiting]);
    assert!(r.app.tailnet_spin());
    r.say(Event::Downloading(2_000_000)).say(Event::Installing).say(Event::Installed).say(Event::Starting);
    assert_eq!(marks(&r), [Done, Done, Running(1), Waiting]);
    r.say(Event::Connecting);
    assert_eq!(marks(&r), [Done, Done, Done, Running(1)]);
    r.say(Event::Failed { title: "Tailscale didn't connect", reason: "Tailscale didn't answer.".into() });
    assert_eq!(marks(&r), [Done, Done, Done, Failed]);
    assert!(!r.app.tailnet_spin(), "nothing runs");
}

#[test]
fn settings_rows_show_the_state() {
    let mut r = rig(None);
    assert_eq!((r.value(MCP_KEY), r.value(COMPANION_KEY)), ("Set up".into(), "Set up".into()));
    r.app.tailnet.seen.installed = Some(Installed::Early);
    assert_eq!(r.value(MCP_KEY), "Update");
    r.app.tailnet.seen.installed = Some(Installed::Release { version: "2.0.0".into(), api: 3 });
    assert_eq!(r.value(MCP_KEY), "Update VitDirStat first");
    r.app.tailnet.seen.installed = Some(Installed::Release { version: "1.0.0".into(), api: 2 });
    assert_eq!(r.value(MCP_KEY), "Installed");
    r.app.tailnet.seen.signed_in = Some(true);
    r.app.tailnet.seen.companion_running = true;
    assert_eq!((r.value(MCP_KEY), r.value(COMPANION_KEY)), ("Signed in".into(), "Off".into()));
    r.app.tailnet.seen.shared = true;
    assert_eq!(r.value(COMPANION_KEY), "Not running");
    r.app.tailnet.seen.link = Some(Link::Up);
    assert_eq!(r.value(COMPANION_KEY), "On");
    r.app.set_firmware(0x0374);
    assert_eq!(r.value(MCP_KEY), "Not on 3.74");
    assert!(!r.app.settings.rows().iter().any(|row| row.key == COMPANION_KEY));
    r.settings(MCP_KEY);
    assert!(!r.app.tailnet.is_open());
}

#[test]
fn a_newer_tailnet_mcp_only_offers_remove() {
    let mut r = rig(Some(("2.0.0", 3)));
    r.settings(COMPANION_KEY);
    assert_eq!(r.app.toast.as_deref(), Some(TOO_NEW));
    r.settings(MCP_KEY);
    assert_eq!(r.app.tailnet.picks(), [(Pick::Remove, "Remove".into())]);
    r.press(Button::Open).press(Button::Open);
    assert_eq!((r.flow(), r.jobs()), ("busy".into(), vec![Job::Remove]));
    r.press(Button::Back);
    assert_eq!(r.flow(), "busy");
    r.say(Event::Removed);
    assert_eq!((r.flow(), r.app.toast.as_deref()), ("none".into(), Some("Tailvita MCP removed.")));
}

#[test]
fn signing_out_asks_and_returns_to_the_menu() {
    let mut r = rig(Some(("1.0.0", 2)));
    r.app.tailnet.seen.signed_in = Some(true);
    r.settings(MCP_KEY).press(Button::Open);
    assert_eq!(r.flow(), "ask:signout");
    r.press(Button::Open);
    assert_eq!(r.jobs(), [Job::SignOut]);
    r.say(Event::Say("Signed out of Tailscale."));
    r.app.tailnet.seen.signed_in = Some(false);
    assert_eq!(r.flow(), "manage:SignIn");
    r.press(Button::Open);
    assert_eq!(r.jobs(), [Job::Open]);
}

#[test]
fn sharing_asks_first_and_turns_off_at_once() {
    let mut r = rig(Some(("1.0.0", 2)));
    r.app.tailnet.seen.companion_running = true;
    r.settings(COMPANION_KEY);
    assert_eq!(r.jobs(), [Job::Open]);
    r.say(Event::Ready);
    assert_eq!(r.flow(), "ask:share");
    r.press(Button::Open).say(Event::Ready);
    assert_eq!(r.jobs(), [Job::Open, Job::Share(true)]);
    r.say(Event::Shared(true));
    assert_eq!((r.flow(), r.app.tailnet.seen.shared), ("none".into(), true));
    r.app.tailnet.seen.link = Some(Link::Up);
    r.settings(COMPANION_KEY);
    assert_eq!(r.jobs(), [Job::Share(false)]);
}

#[test]
fn companion_setup_warns_first_then_follows_the_steps_to_a_restart() {
    let mut r = rig(Some(("1.0.0", 2)));
    r.settings(COMPANION_KEY).say(Event::Ready);
    assert_eq!(r.jobs(), [Job::Open, Job::Setup]);
    r.say(Event::AskInstall);
    assert_eq!(r.flow(), "ask:install");
    r.press(Button::Open);
    assert_eq!((r.flow(), r.jobs()), ("companion:running:download".into(), vec![Job::InstallCompanion]));
    assert!(r.app.tailnet_spin());
    r.press(Button::Back);
    assert_eq!(r.flow(), "companion:running:download", "the steps can't be stopped");
    r.say(Event::Companion(Install::ready("1.08")));
    assert_eq!(r.flow(), "companion:ready:");
    assert!(!r.app.tailnet_spin(), "the restart waits for a press");
    r.press(Button::Open).say(Event::Say(FILES_MISSING));
    assert_eq!(r.app.toast.as_deref(), Some(FILES_MISSING));
    assert_eq!(r.flow(), "companion:ready:", "the steps stay up");
    r.press(Button::Open).say(Event::AskRestart).press(Button::Open);
    assert_eq!(r.jobs(), [Job::CheckRestart, Job::CheckRestart, Job::Restart]);
    r.say(Event::RestartNow);
    assert_eq!(r.asked(), [Request::RestartVita]);
}

/// VitaCompanion setup on 1.0.0, up to the question about the update.
fn asked_to_update() -> Rig {
    let mut r = rig(Some(("1.0.0", 2)));
    r.settings(COMPANION_KEY).say(Event::Ready).say(Event::UpdateForCompanion);
    assert_eq!((r.flow(), r.jobs()), ("looking".into(), vec![Job::Open, Job::Setup, Job::Look]));
    r.say(Event::Found(release("1.0.1")));
    assert_eq!(r.flow(), "confirm:1.0.1");
    r
}

#[test]
fn companion_setup_on_an_old_version_continues_after_the_update() {
    let mut r = asked_to_update();
    r.press(Button::Open);
    assert_eq!(r.jobs(), [Job::Install { release: release("1.0.1"), open: true }]);
    r.say(Event::Installing).say(Event::Installed).say(Event::Starting).say(Event::Ready);
    assert_eq!(r.jobs(), [Job::Setup]);
    r.say(Event::AskInstall);
    assert_eq!(r.flow(), "ask:install");
}

#[test]
fn companion_setup_on_an_old_version_ends_without_the_update() {
    let mut r = asked_to_update();
    r.press(Button::Back);
    assert_eq!((r.flow(), r.asked()), ("none".into(), vec![Request::Cancel]));
    drop(r);
    let mut r = asked_to_update();
    r.press(Button::Open).say(Event::Failed { title: "Tailvita MCP didn't download", reason: "GitHub didn't answer.".into() });
    assert_eq!(r.flow(), "failed:GitHub_didn't_answer.");
    r.press(Button::Back);
    assert_eq!((r.flow(), r.jobs()), ("none".into(), vec![Job::Install { release: release("1.0.1"), open: true }]));
    drop(r);
    // no newer release is out
    let mut r = rig(Some(("1.0.0", 2)));
    r.settings(COMPANION_KEY).say(Event::Ready).say(Event::UpdateForCompanion).say(Event::Found(release("1.0.0")));
    assert_eq!(r.flow(), "failed:It_needs_a_newer_Tailvita_MCP.");
}

#[test]
fn try_again_on_an_old_version_asks_for_the_update() {
    let mut r = rig(Some(("1.0.0", 2)));
    install_companion(&mut r.app);
    r.say(Event::UpdateForCompanion);
    assert_eq!((r.flow(), r.jobs()), ("looking".into(), vec![Job::InstallCompanion, Job::Look]));
    r.press(Button::Back);
    assert_eq!(r.flow(), "none", "the steps don't stay behind it");
}

#[test]
fn later_keeps_the_restart_and_try_again_starts_over() {
    let mut r = rig(Some(("1.0.0", 2)));
    r.app.tailnet_event(BACKGROUND, Event::Companion(Install::ready("1.08")));
    assert!(r.app.tailnet_tick(), "a launch finds the restart still to do");
    r.draw();
    r.press(Button::Back);
    assert_eq!((r.flow(), r.jobs()), ("none".into(), vec![Job::Leave]), "the step stays on the card");
    let mut failed = Install::ready("1.08");
    failed.state = "failed".into();
    failed.steps[2] = crate::tailnet::InstallStep { id: "config".into(), state: "failed".into(), detail: None, error: Some("No taiHEN config.".into()) };
    r.say(Event::Companion(failed));
    assert_eq!(r.flow(), "companion:failed:config");
    assert_eq!(details(&r), [None, None, Some("No taiHEN config.".into()), None], "the reason sits under its step");
    r.press(Button::Open);
    assert_eq!((r.flow(), r.jobs()), ("companion:running:download".into(), vec![Job::InstallCompanion]));
}

#[test]
fn launch_popups_wait_for_the_open_screen() {
    let mut r = rig(Some(("1.0.0", 2)));
    r.press(Button::Start);
    r.app.tailnet_event(BACKGROUND, Event::Newer(release("1.0.1")));
    assert!(!r.app.tailnet_tick());
    r.press(Button::Back);
    assert!(r.app.tailnet_tick());
    assert_eq!(r.flow(), "ask:update:1.0.1");
    r.draw();
    r.press(Button::Back);
    assert_eq!(r.asked(), [Request::Skip("1.0.1".into())]);
    r.app.tailnet_event(BACKGROUND, Event::Newer(release("1.0.1")));
    assert!(!r.app.tailnet_tick(), "not again for the same version");
    assert_eq!(r.value(MCP_KEY), "Update", "but Settings still offers it");
    r.app.tailnet_event(BACKGROUND, Event::Newer(release("1.0.2")));
    assert!(r.app.tailnet_tick());
    r.press(Button::Open);
    assert_eq!(r.jobs(), [Job::Install { release: release("1.0.2"), open: false }]);
    r.app.tailnet.seen.installed = Some(Installed::Release { version: "1.0.2".into(), api: 2 });
    r.say(Event::Updated);
    assert_eq!((r.flow(), r.value(MCP_KEY)), ("none".into(), "Installed".into()));
}

#[test]
fn touch_presses_the_hints_and_rows() {
    let mut r = rig(Some(("1.0.0", 2)));
    r.app.tailnet.overlays.push(Overlay::Code { url: PAGE.into() });
    r.draw();
    let panel = r.app.panel.unwrap();
    assert_eq!(panel.w, panel.h, "the code's box is square");
    let (close, _) = r.app.tailnet.hits[0];
    r.app.tap(close.x + 4, close.y + 4, &r.tree);
    assert_eq!((r.flow(), r.jobs()), ("none".into(), vec![Job::EndSetup]));
    r.app.settings.is_open = true;
    press_row(&mut r.app, MCP_KEY);
    r.draw();
    let last = *r.app.tailnet.rows.last().unwrap();
    r.app.tap(last.x + 40, last.y + 10, &r.tree);
    assert_eq!(r.flow(), "ask:remove");
}

/// The drawn code, read back from the pixels, holds the link.
#[test]
fn the_code_on_screen_is_the_link() {
    let mut r = rig(Some(("1.0.0", 2)));
    open(&mut r.app, Goal::Settings);
    r.say(Event::SignIn(LOGIN.into()));
    let code = QrCode::encode_text(LOGIN, QrCodeEcc::Medium).unwrap();
    let panel = r.app.panel.unwrap();
    let side = (code.size() + 2 * QUIET) * MODULE_PX;
    assert_eq!(panel.w, side + CODE_CHROME);
    let at = |x: i32, y: i32| r.app.pixels[y as usize * crate::app::SCREEN_W + x as usize];
    let left = panel.x + (panel.w - side) / 2;
    let top = (panel.y..panel.bottom()).find(|&y| (left..left + side).all(|x| at(x, y) == palette::FG)).unwrap();
    for row in 0..code.size() {
        for col in 0..code.size() {
            let ink = at(left + (col + QUIET) * MODULE_PX + 3, top + (row + QUIET) * MODULE_PX + 3);
            assert_eq!(ink == palette::BG, code.get_module(col, row), "module {col},{row}");
        }
    }
}

#[test]
fn every_line_fits() {
    let mut r = rig(Some(("1.0.0", 2)));
    for line in [FILES_MISSING, CONFIG_MISSING, "Tailscale didn't confirm it, so the Vita may still be signed in."] {
        one_sentence(line);
        assert!(width(line, META) <= TOAST_W.min(POPUP_LINE_W + 200), "{line}");
    }
    for line in WARNING {
        one_sentence(line);
    }
    for ask in [Ask::Install, Ask::Share, Ask::SetupAgain(Some(CONFIG_MISSING)), Ask::Restart, Ask::Update(release("1.10.10")), Ask::SignOut, Ask::Remove] {
        r.app.tailnet.overlays = vec![Overlay::Ask(ask)];
        r.draw();
        assert_eq!(r.app.tailnet.hits.len(), 2);
    }
    let notes = [FOR_COMPANION, "Your tailnet can then control this Vita without a password.", "If it gets stuck starting, turn it off and hold L as it starts.", FILES_MISSING];
    for line in notes {
        assert!(width(line, META) <= POPUP_LINE_W, "{line} is {} px of {POPUP_LINE_W}", width(line, META));
    }
}
