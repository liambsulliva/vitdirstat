#!/usr/bin/env python3
"""Host tests for the device suites' navigation helpers, against a fake app
that answers presses the way VitDirStat's trace line does. No Vita needed.

Usage: python3 test/test_e2e_nav.py
"""

import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import e2e_archives as ea  # noqa: E402
import e2e_viewers as ev  # noqa: E402


class FakeApp:
    """The parts of the app's state the helpers read, moved by buttons."""

    def __init__(self, **state):
        self.st = {"view": "ux0:", "mode": "Map", "menu": "closed", "focus": "Main", "ops": "none", "selected": "ux0:app"}
        self.st.update(state)
        self.lines = []

    def press(self, b):
        st = self.st
        if st.get("viewer") or st.get("confirm"):
            if b == "circle":
                st.pop("viewer", None)
                st.pop("confirm", None)
        elif st["ops"] != "none":
            if b == "circle":
                st["ops"] = "none"
        elif st["menu"] != "closed":
            if b in ("circle", "start"):
                st["menu"] = "closed"
        elif b == "select":
            st["focus"] = "Sidebar" if st["focus"] == "Main" else "Main"
        elif st["focus"] == "Sidebar":
            pass
        elif b == "triangle":
            st["mode"] = {"Map": "Largest", "Largest": "Marked", "Marked": "Map"}[st["mode"]]
        elif b == "circle":
            if st["mode"] == "Marked":
                st["mode"] = "Map"
            elif st["view"] != "ux0:":
                st["view"] = st["view"].rsplit("/", 1)[0] if "/" in st["view"] else "ux0:"
        self.lines.append(dict(st))


class FakeHuman:
    def __init__(self, app):
        self.app, self.sent = app, 0

    def press(self, b):
        self.app.press(b)
        self.sent += 1

    def tap(self, x, y):
        self.sent += 1


class FakeLog:
    def __init__(self, app):
        self.app, self.seen = app, 0

    def next_state(self, n=1):
        self.seen = len(self.app.lines)
        return dict(self.app.lines[-1])


class FakeSuite:
    def __init__(self):
        self.state, self.failed, self.passed = {}, [], 0

    def fail(self, name, why):
        self.failed.append(name)

    def check(self, name, ok, why=""):
        if ok:
            self.passed += 1
        else:
            self.failed.append(name)


def rig(**state):
    app = FakeApp(**state)
    s = FakeSuite()
    s.state = dict(app.st)
    return app, s, FakeHuman(app), FakeLog(app)


class HomeTests(unittest.TestCase):
    def test_home_from_every_screen(self):
        cases = [
            {"mode": "Largest"},
            {"mode": "Marked"},
            {"menu": "Details:ux0"},
            {"viewer": "Hex:x top=0"},
            {"confirm": "Install:reading"},
            {"ops": "Dest:Extract:ux0:"},
            {"focus": "Sidebar", "mode": "Largest"},
            {"view": "ux0:app/ABCD00001/sce_sys", "mode": "Largest", "menu": "Open:ux0"},
        ]
        for case in cases:
            with self.subTest(case=case):
                app, s, h, log = rig(**case)
                self.assertTrue(ev.home(s, h, log))
                self.assertEqual((app.st["view"], app.st["mode"], app.st["menu"]), ("ux0:", "Map", "closed"))

    def test_home_when_already_there_presses_nothing(self):
        app, s, h, log = rig()
        self.assertTrue(ev.home(s, h, log))
        self.assertEqual(h.sent, 0)


class ArchiveSectionTests(unittest.TestCase):
    def setUp(self):
        self.saved = (ea.find, ea.ls, ev.goto)

    def tearDown(self):
        ea.find, ea.ls, ev.goto = self.saved

    def test_an_unreachable_vpk_is_a_skip_and_the_app_ends_on_the_map(self):
        app, s, h, log = rig()
        ea.find = lambda pattern: "ux0:vpk/made-up.vpk" if "vpk" in pattern else None
        ea.ls = lambda folder: ["-rw-r--r-- 1 vita vita 10 Nov 29 09:00 made-up.vpk"]

        def lost(s2, h2, log2, path):
            # The walk gave up deep in a list, the way the combined run did.
            for b in ("triangle",):
                h2.press(b)
            s2.state = log2.next_state()
            return False

        ev.goto = lost
        log.lines = lambda: []
        ea.section(s, h, log)
        self.assertEqual(s.failed, [])
        self.assertEqual((app.st["view"], app.st["mode"]), ("ux0:", "Map"))

    def test_the_app_ends_on_the_map_even_when_the_section_raises(self):
        app, s, h, log = rig(mode="Largest")
        ea.find = lambda pattern: (_ for _ in ()).throw(RuntimeError("the card went away"))
        with self.assertRaises(RuntimeError):
            ea.section(s, h, log)
        self.assertEqual((app.st["view"], app.st["mode"]), ("ux0:", "Map"))

    def test_nothing_to_test_is_a_skip(self):
        app, s, h, log = rig()
        ea.find = lambda pattern: None
        ea.section(s, h, log)
        self.assertEqual(s.failed, [])
        self.assertEqual(h.sent, 0)


if __name__ == "__main__":
    unittest.main()
