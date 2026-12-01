#!/usr/bin/env python3
"""Host tests for test/e2e_usb_real.py: the gate, the stage logic and the
log checks, against a fake Vita that writes the real backend's log lines.
No Vita needed.

Usage: python3 test/test_e2e_usb_real.py
"""

import os
import sys
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import e2e_usb_real as r  # noqa: E402

ROOT = os.path.dirname(HERE)
OK = r.OK
CARD = "sdstor0:gcd-lp-ign-entire"


def stamp(lines):
    return [f"[{i:>6}.000] {l}" for i, l in enumerate(lines)]


def setup(begin=OK, unmount=OK, start=OK):
    return [
        "usb: start on ux0",
        f"usb: lock the PS button and menus: {OK}",
        f"usb: close other apps: {OK}",
        "usb: load ux0:data/VitDirStat/module/vdsusb.skprx: 0x400101db",
        "usb: load the bridge ux0:data/VitDirStat/module/vdsbridge.suprx: 0x400a0123 (start 0x0), ready true",
        "usb: the loaded vdsusb: Matches (bridge ready, app ABI 2)",
        f"usb: begin the module's session: {begin}",
        f'usb: mount 0x800 ux0: on "{CARD}" / ""',
        'usb: mount 0xf00 uma0: on "sdstor0:xmc-lp-ign-userext" / ""',
        f"usb: ux0 is on {CARD}",
        f"usb: stop MTP: {OK}",
        "ui: menu=closed usb=connecting",
        f"usb: unmount ux0: {unmount}",
        f"usb: expose ux0 as {CARD}: info {OK}, path {OK}, start {start}",
        "usb: USB connected! | ",
    ]


def until_unmount():
    """What reaches the log before the unmount; the rest is held in memory
    and lost if the app dies."""
    log = setup()
    return log[: next(i for i, l in enumerate(log) if l.startswith("usb: unmount"))]


def undo(mount=OK, ending='Stopped { device: "ux0" }'):
    return [
        f"usb: stop USB storage: {OK}",
        f"usb: mount ux0: {mount}",
        f"usb: start MTP: {OK}",
        f"usb: end the module's session: {OK}",
        f"usb: unload module: {OK} (0x0)",
        f"usb: unlock the PS button and menus: {OK}",
        "usb: session over: None",
        f"usb: {ending}",
    ]


PROBE_LOG = [
    "usb: start on ux0",
    "usb: load ux0:data/VitDirStat/module/vdsusb.skprx: 0x400101db",
    "usb: load the bridge ux0:data/VitDirStat/module/vdsbridge.suprx: 0x400a0123 (start 0x0), ready true",
    "usb: the loaded vdsusb: Matches (bridge ready, app ABI 2)",
    f"usb: begin the module's session: {OK}",
    f'usb: mount 0x800 ux0: on "{CARD}" / ""',
    f"usb: ux0 is on {CARD}",
    f"usb: end the module's session: {OK}",
    f"usb: unload module: {OK} (0x0)",
    "usb: USB mode didn't start | The probe found the card, and the log has the details.",
    'usb: session over: Some(View { device: "ux0", phase: Failed("The probe found the card, and the log has the details.") })',
]

ROOT_LS = "drwxrwxrwx 1 vita vita 0 Nov 27 05:21 app\n-rw-r--r-- 1 vita vita 13 Nov 27 05:21 id.dat\n"
UMA_LS = "drwxrwxrwx 1 vita vita 0 Nov 27 05:21 music\n"


class FakeVita:
    """Answers the way the Vita would; `session` is what the next start logs,
    and ux0 stays unmounted for `out_polls` checks after a start."""

    def __init__(self, session=(), kind="real", out_polls=2, after_ls=None):
        self.kind, self.session, self.out_polls = kind, list(session), out_polls
        self.log, self.presses, self.events = [], [], []
        self.out = 0
        self.after_ls = after_ls

    def launch(self):
        fw = ", probe build" if self.kind == "probe" else ""
        self.log = ["VitDirStat 0.1.0 starting", f"usb: real firmware 0x03650000, PS TV false, supported{fw}", "frontend up"]
        self.events.append("launch")

    def install(self, vpk):
        self.events.append(f"install {vpk}")

    def lines(self):
        return None if self.out else stamp(self.log)

    def listing(self, path):
        if self.out and path == "ux0:":
            return None
        text = ROOT_LS if path == "ux0:" else UMA_LS
        if self.after_ls and self.log and "session over" in self.log[-2:][0] + self.log[-1]:
            text = self.after_ls.get(path, text)
        return r.parse_listing(text)

    def mounted(self):
        if self.out:
            self.out -= 1
            return False
        return True

    def usb_row_downs(self):
        return 9

    def press(self, *buttons):
        self.presses.append(" ".join(buttons))
        if buttons[-1:] == ("cross",) and buttons[0] == "start" and self.session:
            self.log += self.session
            self.session = []
            self.out = self.out_polls if self.kind == "real" else 0

    def quit_app(self):
        self.events.append("quit")

    def shot(self, name):
        self.events.append(f"shot {name}")
        return True


def answers(**given):
    asked = []

    def ask(key, question):
        asked.append(key)
        return given.get(key, True)

    ask.asked = asked
    return ask


def run(vita, stages, ask=None):
    rn = r.Run(vita, ask or answers(), "t5.vpk", "t5-probe.vpk", False, wait=1)
    rn.poll = 0
    rn.probe_wait = 0
    return rn, rn.go(stages)


class Gate(unittest.TestCase):
    def test_refuses_without_liams_ok_before_touching_the_vita(self):
        made = []
        self.assertEqual(r.main(["--probe", "--start"], make_vita=lambda out: made.append(out)), 2)
        self.assertEqual(made, [])

    def test_needs_a_stage(self):
        self.assertEqual(r.main(["--i-have-liams-ok"], make_vita=lambda out: self.fail("no Vita")), 2)

    def test_stages_run_in_their_fixed_order(self):
        args = r.parse(["--i-have-liams-ok", "--quit", "--probe", "--suspend"])
        self.assertEqual([s for s in r.STAGES if getattr(args, s)], ["probe", "suspend", "quit"])


class Buttons(unittest.TestCase):
    def test_every_button_is_let_go_in_one_command_ps_first(self):
        import e2e

        sent = []
        real = e2e.vita
        e2e.vita = lambda *a, **k: sent.append(a)
        try:
            r.release_buttons()
        finally:
            e2e.vita = real
        self.assertEqual(len(sent), 1)
        op, line = sent[0]
        self.assertEqual(op, "cmd")
        self.assertTrue(line.startswith("release ps; release start"), line)
        for b in ["cross", "circle", "triangle", "square", "up", "down", "left", "right", "l", "r", "select"]:
            self.assertIn(f"release {b}", line)


class Checks(unittest.TestCase):
    def test_lines_must_come_in_order(self):
        lines = stamp(setup() + undo())
        self.assertIsNone(r.check_sequence(lines, r.expected("start")))
        swapped = stamp(setup() + undo())
        i = next(n for n, l in enumerate(swapped) if "mount ux0:" in l and "unmount" not in l)
        j = next(n for n, l in enumerate(swapped) if "stop USB storage" in l)
        swapped[i], swapped[j] = swapped[j], swapped[i]
        self.assertEqual(r.check_sequence(swapped, r.expected("start")), "remount")
        self.assertEqual(r.check_sequence(stamp(setup(unmount="0x80010010") + undo()), r.expected("start")), "unmount")

    def test_only_the_last_session_counts(self):
        lines = stamp(setup() + undo() + ["usb: start on ux0", "usb: lock the PS button and menus: 0x80020001"])
        self.assertEqual(r.session_lines(lines)[0].split("] ")[1], "usb: start on ux0")
        self.assertEqual(r.check_sequence(r.session_lines(lines), r.expected("start")), "lock")

    def test_the_computers_leftovers_are_noted_and_anything_else_is_a_change(self):
        before = r.parse_listing(ROOT_LS)
        after = r.parse_listing(ROOT_LS + "drwxrwxrwx 1 vita vita 0 Nov 30 01:00 .fseventsd\n-rw-r--r-- 1 vita vita 4096 Nov 30 01:00 ._id.dat\n")
        self.assertEqual(r.diff_listing(before, after), (["new: ._id.dat", "new: .fseventsd"], []))
        changed = r.parse_listing(ROOT_LS.replace(" 13 ", " 14 ").replace("app", "apps"))
        _, changes = r.diff_listing(before, changed)
        self.assertEqual(changes, ["gone: app", "new: apps", "changed: id.dat (False, '13') -> (False, '14')"])

    def test_dates_alone_are_no_change(self):
        self.assertEqual(r.diff_listing(r.parse_listing(ROOT_LS), r.parse_listing(ROOT_LS.replace("Nov 27", "Dec 01"))), ([], []))

    def test_every_expected_line_still_exists_in_the_rust_source(self):
        src = ""
        for p in ["crates/vitdirstat/src/usb/vita.rs", "crates/vitdirstat/src/usb/session.rs", "crates/vitdirstat/src/vita/mod.rs"]:
            with open(os.path.join(ROOT, p), encoding="utf-8") as f:
                src += f.read()
        for key, (anchor, _) in r.L.items():
            self.assertIn(anchor, src, key)
        for ending in ["Stopped { device", "Unplugged { device", "Slept { device", "Stranded { device"]:
            self.assertIn(ending, src)


class Stages(unittest.TestCase):
    def test_probe_passes_and_changes_nothing(self):
        v = FakeVita(PROBE_LOG, kind="probe")
        rn, code = run(v, ["probe"])
        self.assertEqual(code, 0, rn.passed)
        self.assertIn("install t5-probe.vpk", v.events)
        self.assertIn("the probe changed nothing", rn.passed)

    def test_a_probe_with_vdsusb_already_loaded_proves_nothing_and_stops(self):
        log = list(PROBE_LOG)
        log[1] = "usb: vdsusb is still loaded from an earlier session; checking it"
        rn, code = run(FakeVita(log, kind="probe"), ["probe"])
        self.assertEqual(code, 1)
        self.assertNotIn("the probe loaded vdsusb after the app's launch", rn.passed)

    def test_the_crash_seen_on_the_vita_is_caught_at_the_bridge(self):
        # 1d17b4b: the load worked, then nothing: the app died on its first
        # syscall. A bridge that didn't fill its table looks like this too.
        for log in (PROBE_LOG[:2], PROBE_LOG[:2] + ["usb: load the bridge x: 0x400a0123 (start 0x0), ready false"]):
            rn, code = run(FakeVita(log, kind="probe"), ["probe"])
            self.assertEqual(code, 1)

    def test_an_outdated_module_stops_the_start_before_anything_is_unmounted(self):
        log = setup()
        i = next(n for n, l in enumerate(log) if "the loaded vdsusb" in l)
        log = log[:i] + ["usb: the loaded vdsusb: Outdated (bridge not loaded, app ABI 2)", "usb: session over: None"]
        rn, code = run(FakeVita(log, out_polls=0), ["start"])
        self.assertEqual(code, 1)
        self.assertNotIn("the log shows every start step in order", rn.passed)

    def test_a_probe_that_unmounts_is_a_surprise(self):
        log = PROBE_LOG[:5] + [f"usb: unmount ux0: {OK}"] + PROBE_LOG[5:]
        rn, code = run(FakeVita(log, kind="probe"), ["probe"])
        self.assertEqual(code, 1)
        self.assertNotIn("the probe changed nothing", rn.passed)

    def test_a_probe_that_refuses_the_card_stops_the_run(self):
        log = PROBE_LOG[:4] + ["usb: won't expose ux0: sdstor0:gcd-lp-ign-entire is also used by grw0:"] + PROBE_LOG[5:]
        v = FakeVita(log, kind="probe")
        _, code = run(v, ["probe", "start"])
        self.assertEqual(code, 1)
        self.assertNotIn("install t5.vpk", v.events)

    def test_a_build_with_the_stub_is_refused(self):
        v = FakeVita(PROBE_LOG, kind="probe")
        v.launch = lambda: setattr(v, "log", ["usb: real firmware 0x03650000, PS TV false, supported, stub backend", "frontend up"])
        _, code = run(v, ["probe"])
        self.assertEqual(code, 1)

    def test_start_hands_over_stops_blind_and_checks_every_undo_step(self):
        v = FakeVita(setup() + undo())
        ask = answers()
        rn, code = run(v, ["start"], ask)
        self.assertEqual(code, 0, rn.passed)
        self.assertEqual(ask.asked, ["start-connected", "start-ejected"])
        # The stop goes in by count, since the log is out of reach.
        self.assertEqual(v.presses[-1], "start " + "down " * 9 + "cross cross")
        self.assertIn("the log shows every start step in order", rn.passed)

    def test_a_remount_that_failed_is_caught(self):
        v = FakeVita(setup() + undo(mount="0x80010013", ending='Stranded { device: "ux0" }'))
        rn, code = run(v, ["start"])
        self.assertEqual(code, 1)
        self.assertNotIn("the log shows every start step in order", rn.passed)

    def test_no_from_liam_stops_usb_mode_and_waits_for_ux0(self):
        v = FakeVita(setup() + undo(), out_polls=3)
        ask = answers(**{"start-connected": False})
        _, code = run(v, ["start", "suspend"], ask)
        self.assertEqual(code, 1)
        self.assertEqual(ask.asked, ["start-connected"])
        self.assertEqual(v.presses[-1], "start " + "down " * 9 + "cross cross")

    def test_unplug_suspend_and_quit_each_need_their_own_ending(self):
        v = FakeVita(setup() + undo(ending='Unplugged { device: "ux0" }'))
        self.assertEqual(run(v, ["unplug"])[1], 0)
        v = FakeVita(setup() + ["usb: the module took the card back for a suspend"] + undo(ending='Slept { device: "ux0" }'))
        self.assertEqual(run(v, ["suspend"])[1], 0)
        # A suspend without the module's mark is a surprise.
        v = FakeVita(setup() + undo(ending='Slept { device: "ux0" }'))
        self.assertEqual(run(v, ["suspend"])[1], 1)
        # An unplug that ended as a stop is one too.
        v = FakeVita(setup() + undo())
        self.assertEqual(run(v, ["unplug"])[1], 1)

    def test_quit_needs_the_module_to_give_ux0_back(self):
        # The app dies before its held lines reach the card.
        v = FakeVita(until_unmount())
        rn, code = run(v, ["quit"])
        self.assertEqual(code, 0, rn.passed)
        self.assertIn("quit", v.events)
        self.assertEqual(v.events.count("launch"), 2)
        v = FakeVita(until_unmount(), out_polls=10**12)
        self.assertEqual(run(v, ["quit"])[1], 1)

    def test_files_the_computer_changed_are_a_surprise(self):
        after = {"ux0:": ROOT_LS + "-rw-r--r-- 1 vita vita 9 Nov 30 01:00 notes.txt\n"}
        v = FakeVita(setup() + undo(), after_ls=after)
        rn, code = run(v, ["start"])
        self.assertEqual(code, 1)
        self.assertIn("the log shows every start step in order", rn.passed)


if __name__ == "__main__":
    unittest.main()
