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

    def lines(self):
        # No log lines: no scan running, nothing in the trace.
        return []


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


# A made-up card, written in the scan cache's own format.

import struct  # noqa: E402

FILE, DIR, UNSCANNED = 1, 0, 2


def cache_bytes(entries):
    """A version 2 scan cache for `entries`: (path, size) pairs, where a
    path ending in "/" is a folder. Folders get the sum of what's below."""
    names = ""
    nodes = []  # [size, parent, first_child, next_sibling, name_off, name_len, kind]
    index = {}

    def add(path, parent, name, kind, size):
        nonlocal names
        i = len(nodes)
        nodes.append([size, parent, ev.NO_NODE, ev.NO_NODE, len(names), len(name.encode()), kind])
        names += name
        if parent != ev.NO_NODE:
            # Append as the last child, keeping scan order.
            c = nodes[parent][2]
            if c == ev.NO_NODE:
                nodes[parent][2] = i
            else:
                while nodes[c][3] != ev.NO_NODE:
                    c = nodes[c][3]
                nodes[c][3] = i
        index[path] = i
        return i

    root_name = entries[0][0].split(":")[0] + ":"
    add(root_name, ev.NO_NODE, root_name, DIR, 0)
    for path, size in entries:
        is_dir = path.endswith("/")
        rest = path.rstrip("/").split(":", 1)[1]
        parts = rest.split("/")
        parent = index[root_name]
        built = root_name
        for k, part in enumerate(parts):
            built = built + part if built.endswith(":") else f"{built}/{part}"
            last = k == len(parts) - 1
            if built not in index:
                add(built, parent, part, DIR if (is_dir or not last) else FILE, 0 if (is_dir or not last) else size)
            parent = index[built]
    # Folder sizes: the sum below them, as the app keeps them.
    for i in reversed(range(len(nodes))):
        if nodes[i][1] != ev.NO_NODE:
            nodes[nodes[i][1]][0] += nodes[i][0]
    out = b"VDSC" + struct.pack("<H", 2) + struct.pack("<QQQQ", 1 << 30, 1 << 29, 0, 32768)
    out += struct.pack("<III", ev.NO_NODE, len(nodes), len(names.encode())) + names.encode()
    for size, parent, first, nxt, off, nlen, kind in nodes:
        out += struct.pack("<QQIIIIIHBBB", size, size, parent, first, nxt, 0, off, nlen, kind, 0, 0)
    return out + b"\0" * 8


def card(entries):
    return ev.parse_cache(cache_bytes(entries))


UX0 = [
    ("ux0:app/BIGG00001/game.dat", 900),
    ("ux0:app/BIGG00001/more.dat", 800),
    ("ux0:app/PCSE00001/sce_sys/notes.txt", 5),
    ("ux0:data/port/assets.pak", 700),
    ("ux0:data/port/readme.txt", 3),
    ("ux0:data/port/theme.ogg", 40),
    ("ux0:music/tiny.mp3", 2),
    ("ux0:vpk/tool.vpk", 60),
    ("ux0:empty.txt", 0),
]


class CacheTests(unittest.TestCase):
    def test_parse_reads_paths_sizes_and_kinds(self):
        c = card(UX0)
        paths = {c.path(i): i for i in range(len(c))}
        self.assertIn("ux0:app/BIGG00001/game.dat", paths)
        self.assertEqual(c.measure(paths["ux0:data/port/readme.txt"]), 3)
        self.assertTrue(c.is_dir(paths["ux0:data"]))
        self.assertEqual(c.measure(0), sum(size for _, size in UX0))
        self.assertEqual(c.path(0), "ux0:")
        self.assertIsNone(ev.parse_cache(b"VDSC\x01\x00" + b"\0" * 60), "another version is refused")
        self.assertIsNone(ev.parse_cache(b"junk"))

    def test_largest_matches_the_app_order(self):
        c = card(UX0)
        rows = [c.path(i) for i in ev.largest(c, 0)]
        self.assertEqual(rows[:4], ["ux0:app", "ux0:app/BIGG00001", "ux0:app/BIGG00001/game.dat", "ux0:app/BIGG00001/more.dat"])
        self.assertNotIn("ux0:empty.txt", rows, "size 0 is left out")
        self.assertEqual(len(ev.largest(c, 0, limit=3)), 3)
        sizes = [c.measure(i) for i in ev.largest(c, 0)]
        self.assertEqual(sizes, sorted(sizes, reverse=True))


class PlannerTests(unittest.TestCase):
    def test_a_route_jumps_to_the_deepest_node_a_list_shows(self):
        c = card(UX0)
        p = ev.Planner(c)
        target = next(i for i in range(len(c)) if c.path(i) == "ux0:data/port/readme.txt")
        steps = p.route(target)
        # The whole card fits in one list, so the file is one jump away.
        self.assertEqual([c.path(n) for n, _ in steps], ["ux0:data/port/readme.txt"])

    def test_a_short_list_takes_folders_one_at_a_time(self):
        c = card(UX0)
        # ux0:'s top five end at ux0:data; the file is only in ux0:data's own list.
        p = ev.Planner(c, limit=5)
        target = next(i for i in range(len(c)) if c.path(i) == "ux0:data/port/readme.txt")
        steps = p.route(target)
        self.assertEqual([c.path(n) for n, _ in steps], ["ux0:data", "ux0:data/port/readme.txt"])
        for node, rank in steps:
            self.assertLess(rank, 5)

    def test_a_file_past_every_list_has_no_route(self):
        c = card(UX0)
        p = ev.Planner(c, limit=1)
        target = next(i for i in range(len(c)) if c.path(i) == "ux0:music/tiny.mp3")
        self.assertIsNone(p.route(target))

    def test_plan_skips_encrypted_retail_files_and_picks_the_cheapest(self):
        cards = {"ux0": card(UX0)}
        dev, p, target, steps = ev.plan(cards, ev.TEXT)
        self.assertEqual(p.card.path(target), "ux0:data/port/readme.txt", "PCSE00001's file is encrypted")
        self.assertIsNone(ev.plan(cards, r"\.flac$"))
        self.assertFalse(ev.has_file(cards, r"\.flac$"))
        self.assertTrue(ev.has_file(cards, ev.AUDIO))

    def test_plan_looks_at_every_device(self):
        cards = {"ux0": card(UX0), "ur0": card([("ur0:tai/config.txt", 1), ("ur0:temp/x.bin", 9)])}
        found = ev.plan({"ux0": card(UX0[:2]), "ur0": cards["ur0"]}, ev.TEXT)
        self.assertEqual(found[0], "ur0")


class CardApp:
    """A fake VitDirStat over made-up cards: tabs, the map, Largest lists
    and × into folders, with the trace lines the real app writes."""

    def __init__(self, cards):
        self.cards = cards
        self.tabs = [d for d in ev.TABS if d in cards]
        self.tab = self.tabs[0]
        self.view = 0
        self.mode = "Map"
        self.selected = None
        self.row = 0
        self.rows = []
        self.lines = []

    @property
    def card(self):
        return self.cards[self.tab]

    def state(self):
        c = self.card
        sel = self.rows[self.row] if self.mode == "Largest" and self.rows else self.selected
        return {
            "tab": self.tab, "view": c.path(self.view), "mode": self.mode,
            "selected": c.path(sel) if sel is not None else "", "menu": "closed", "focus": "Main", "ops": "none",
        }

    def press(self, b):
        c = self.card
        if b in ("r", "l") and self.mode == "Map":
            k = self.tabs.index(self.tab) + (1 if b == "r" else -1)
            self.tab = self.tabs[max(0, min(len(self.tabs) - 1, k))]
            self.view, self.selected = 0, None
        elif b == "triangle":
            if self.mode == "Map":
                self.mode = "Largest"
                self.rows = ev.largest(c, self.view)
                keep = self.selected
                self.row = self.rows.index(keep) if keep in self.rows else 0
            else:
                self.mode = "Map"
        elif self.mode == "Largest" and b in ("down", "up"):
            self.row = max(0, min(len(self.rows) - 1, self.row + (1 if b == "down" else -1)))
        elif self.mode == "Largest" and b == "cross":
            n = self.rows[self.row]
            if c.is_dir(n):
                self.view, self.mode, self.selected = n, "Map", None
        elif b == "circle" and self.mode == "Map" and self.view != 0:
            self.selected, self.view = self.view, c.parent(self.view)
        st = self.state()
        self.lines.append("[ 0.000] ui: " + " ".join(f'{k}="{v}"' for k, v in st.items()))


class CardHuman:
    def __init__(self, app):
        import random
        self.app, self.sent, self.rng = app, 0, random.Random(7)

    def press(self, b):
        self.app.press(b)
        self.sent += 1


class CardLog:
    def __init__(self, app):
        self.app, self.seen = app, 0

    def lines(self):
        return list(self.app.lines)

    def next_state(self, n=1):
        self.seen = len(self.app.lines)
        return ev.fields(self.app.lines[-1])


def companion(app, sent=None):
    """VitaCompanion's command port: a line of more than 32 commands is
    refused whole, with an error reply and a zero exit."""

    def vita(*args, check=True):
        if args[0] != "cmd":
            return ""
        parts = [p for p in args[1].split(";") if p.strip()]
        if sent is not None:
            sent.append(len(parts))
        if len(parts) > 32:
            return "Error: Too many chained commands."
        for part in parts:
            if part.startswith("press "):
                app.press(part.split()[1])
        return "Input pressed."

    return vita


class ReachTests(unittest.TestCase):
    def setUp(self):
        self.saved = ev.vita

    def tearDown(self):
        ev.vita = self.saved

    def rig(self, cards):
        app = CardApp(cards)
        h, log, s = CardHuman(app), CardLog(app), FakeSuite()
        s.state = app.state()

        ev.vita = companion(app)
        return app, s, h, log

    def test_reach_drives_to_a_deep_file_through_largest_lists(self):
        cards = {"ux0": card(UX0)}
        app, s, h, log = self.rig(cards)
        path = ev.reach(s, h, log, cards, ev.AUDIO)
        self.assertEqual(path, s.state["selected"])
        self.assertRegex(path, r"\.(ogg|mp3)$")
        self.assertEqual(app.mode, "Largest")

    def test_reach_switches_device_tabs(self):
        cards = {"ux0": card(UX0[:2]), "ur0": card([("ur0:tai/config.txt", 1), ("ur0:temp/x.bin", 9)])}
        app, s, h, log = self.rig(cards)
        path = ev.reach(s, h, log, cards, ev.TEXT)
        self.assertEqual(path, "ur0:tai/config.txt")
        self.assertEqual(app.tab, "ur0")
        self.assertTrue(ev.home(s, h, log), "and home goes back to ux0")
        self.assertEqual(app.tab, "ux0")

    def test_a_long_run_goes_in_chains_the_companion_takes(self):
        # Run 9: follow's first run down a Largest list went as one chain of
        # up to 20 presses, which VitaCompanion refused whole while the suite
        # counted every press.
        cards = {"ux0": card([(f"ux0:data/f{i:02}.bin", 1000 - i) for i in range(30)])}
        app, s, h, log = self.rig(cards)
        lengths = []
        ev.vita = companion(app, lengths)
        h.press("triangle")
        log.next_state()
        ev.burst(s, h, log, "down", 20)
        self.assertTrue(lengths and max(lengths) <= 32, lengths)
        self.assertEqual(h.sent, len(app.lines), "every press counted reached the app")
        self.assertEqual(s.state["selected"], app.card.path(app.rows[20]))

    def test_reach_far_down_a_list(self):
        files = [(f"ux0:data/f{i:02}.bin", 1000 - i) for i in range(30)] + [("ux0:data/z.zip", 900)]
        cards = {"ux0": card(files)}
        app, s, h, log = self.rig(cards)
        self.assertEqual(ev.reach(s, h, log, cards, r"\.zip$"), "ux0:data/z.zip")
        self.assertEqual(h.sent, len(app.lines))

    def test_a_refused_chain_stops_the_run(self):
        cards = {"ux0": card(UX0)}
        app, s, h, log = self.rig(cards)
        ev.vita = lambda *a, check=True: "Error: Too many chained commands."
        with self.assertRaises(SystemExit):
            ev.burst(s, h, log, "down", 3)
        self.assertEqual(h.sent, 0, "nothing counted for presses that never ran")

    def test_a_short_answer_is_noted(self):
        import contextlib
        import io
        cards = {"ux0": card(UX0)}
        app, s, h, log = self.rig(cards)
        # The app sees only the first press of each chain.
        ev.vita = lambda *a, check=True: app.press("down") or "Input pressed."
        saved, ev.LINE_TIMEOUT = ev.LINE_TIMEOUT, 1
        out = io.StringIO()
        try:
            with contextlib.redirect_stdout(out):
                got = ev.burst(s, h, log, "down", 3)
        finally:
            ev.LINE_TIMEOUT = saved
        self.assertEqual(len(got), 1)
        self.assertIn("the app answered 1 of 3 presses of down", out.getvalue())

    def test_reach_an_archive_reads_right(self):
        s = FakeSuite()
        ev.skip_or_fail(s, False, "archive")
        ev.skip_or_fail(s, False, "VPK")
        self.assertIn("reach an archive", str(s.failed[0]))
        self.assertIn("reach a VPK", str(s.failed[1]))

    def test_no_such_file_is_none_and_skips(self):
        cards = {"ux0": card(UX0)}
        app, s, h, log = self.rig(cards)
        self.assertIsNone(ev.reach(s, h, log, cards, r"\.flac$"))
        self.assertEqual(h.sent, 0, "nothing pressed for a file the card lacks")
        ev.skip_or_fail(s, None, "FLAC file")
        self.assertEqual(s.failed, [])
        ev.skip_or_fail(s, False, "FLAC file")
        self.assertEqual(len(s.failed), 1)


class ListingTests(unittest.TestCase):
    """Run 10: a rotated log and rescanned caches read as a changed data folder."""

    def row(self, name, size=10, when="Nov 30 10:00"):
        return f"-rw-rw-rw- 1 root root {size} {when} {name}"

    def test_the_apps_own_files_are_left_out(self):
        before = [self.row(n) for n in ("log.txt", "cache-ux0.bin", "reports", "trace", "settings.toml")]
        after = [self.row(n, 99, "Nov 30 11:00") for n in ("log.txt", "log.1.txt", "cache-ux0.bin", "cache-uma0.bin", "reports", "trace")]
        after.append(self.row("settings.toml"))
        self.assertEqual(ev.listing(after + ["vita: via lan"]), ev.listing(before))

    def test_a_change_names_the_lines(self):
        before = [self.row("settings.toml", 18), self.row("module")]
        after = [self.row("settings.toml", 30), self.row("module"), self.row("staging")]
        why = ev.listing_change(ev.listing(before), ev.listing(after))
        self.assertIn("- " + self.row("settings.toml", 18), why)
        self.assertIn("+ " + self.row("settings.toml", 30), why)
        self.assertIn("+ " + self.row("staging"), why)
        self.assertNotIn("module", why)

    def test_a_junk_read_is_not_a_listing(self):
        # Run 12: the listing before the section came back as the one line
        # "1", so two old, unchanged files read as new.
        rows = [self.row("settings.toml", 18, "Nov 29 08:04"), self.row("module", 0, "Nov 29 16:39")]
        self.assertEqual(ev.listing(["1"] + rows), ev.listing(rows))
        self.assertEqual(ev.listing(["1", "", "vita: via lan", "total 3"]), [])

    def test_the_read_fails_loudly(self):
        calls = []
        saved = ev.vita
        ev.vita = lambda *a, **k: calls.append(k) or self.row("settings.toml")
        try:
            self.assertEqual(ev.listing(), [self.row("settings.toml")])
        finally:
            ev.vita = saved
        self.assertNotIn(False, [k.get("check", True) for k in calls], "the read is checked")

    def test_any_other_change_shows(self):
        before = [self.row("settings.toml")]
        self.assertNotEqual(ev.listing(before + [self.row("staging")]), ev.listing(before))
        self.assertNotEqual(ev.listing([self.row("settings.toml", 11)]), ev.listing(before))
        self.assertNotEqual(ev.listing(before + [self.row("cache-ux0.bin.tmp")]), ev.listing(before))


class LiveStateTests(unittest.TestCase):
    """The run-9 failures: a page round trip that doesn't come back to 0,
    and a walk planned from a cache that a rescan had outgrown."""

    def setUp(self):
        self.saved = ev.vita

    def tearDown(self):
        ev.vita = self.saved

    def test_viewer_fields(self):
        v = "Text:a.log top=1 rows=6806 search="
        self.assertEqual(ev.viewer_field(v, "top"), "1")
        self.assertEqual(ev.viewer_field(v, "rows"), "6806")
        self.assertIsNone(ev.viewer_field(v, "zoom"))
        self.assertIsNone(ev.viewer_field(None, "top"))
        self.assertEqual(ev.viewer_field("Audio:x.ogg playing=false at=3", "playing"), "false")

    def test_a_short_sound_is_passed_over(self):
        cards = {"ux0": card([("ux0:sfx/beep.ogg", 4 << 10), ("ux0:music/song.ogg", 3 << 20)])}
        dev, p, target, _ = ev.plan(cards, ev.AUDIO, min_size=256 << 10)
        self.assertEqual(p.card.path(target), "ux0:music/song.ogg")

    def test_the_walk_finds_its_file_when_a_rescan_moved_the_rows(self):
        # The cache the planner reads is older than the app's tree: the app
        # has since gained big files that push every row down.
        stale = {"ux0": card(UX0)}
        grown = UX0 + [(f"ux0:data/newgame/part{i}.dat", 500 + i) for i in range(12)]
        live = {"ux0": card(grown)}
        app = CardApp(live)
        h, log, s = CardHuman(app), CardLog(app), FakeSuite()
        s.state = app.state()
        ev.vita = companion(app)
        path = ev.reach(s, h, log, stale, r"theme\.ogg$")
        self.assertEqual(path, "ux0:data/port/theme.ogg")
        self.assertEqual(s.state["selected"], path)

    def test_a_miss_says_where_the_walk_stopped(self):
        import contextlib
        import io
        cards = {"ux0": card(UX0)}
        # The app's tree lacks the file the cache has: the walk can't end on it.
        app = CardApp({"ux0": card([p for p in UX0 if "theme" not in p[0]])})
        h, log, s = CardHuman(app), CardLog(app), FakeSuite()
        s.state = app.state()
        ev.vita = companion(app)
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            self.assertFalse(ev.reach(s, h, log, cards, r"theme\.ogg$"))
        text = out.getvalue()
        self.assertIn("walk  to ux0:data/port/theme.ogg on ux0", text)
        self.assertIn("walk  stopped at tab=ux0", text)

    def test_wait_for_scans_reads_the_log(self):
        class Lines:
            def __init__(self, rounds):
                self.rounds = rounds
            def lines(self):
                return self.rounds.pop(0) if len(self.rounds) > 1 else self.rounds[0]
        idle = Lines([["[ 1.0] loaded ux0:data/VitDirStat/cache-ux0.bin in 9 ms"]])
        self.assertTrue(ev.wait_for_scans(idle, timeout=5))
        done = Lines([["[ 1.0] rescan ux0", "[ 9.0] rescanned ux0:app in 8000 ms: 9 nodes"]])
        self.assertTrue(ev.wait_for_scans(done, timeout=5))
        busy = Lines([["[ 1.0] rescan ux0"]])
        self.assertFalse(ev.wait_for_scans(busy, timeout=1.5))


class ArchiveSectionTests(unittest.TestCase):
    def setUp(self):
        self.saved = (ev.fetch_cards, ea.ls, ev.vita)

    def tearDown(self):
        ev.fetch_cards, ea.ls, ev.vita = self.saved

    def test_a_card_without_archives_skips_and_ends_on_the_map(self):
        app, s, h, log = rig()
        ev.fetch_cards = lambda: {"ux0": card([("ux0:data/a.bin", 5)])}
        ea.ls = lambda folder: []
        log.lines = lambda: []
        ea.section(s, h, log)
        self.assertEqual(s.failed, [])
        self.assertEqual((app.st["view"], app.st["mode"]), ("ux0:", "Map"))

    def test_the_app_ends_on_the_map_even_when_the_section_raises(self):
        app, s, h, log = rig(mode="Largest")
        ev.fetch_cards = lambda: (_ for _ in ()).throw(RuntimeError("the card went away"))
        with self.assertRaises(RuntimeError):
            ea.section(s, h, log)
        self.assertEqual((app.st["view"], app.st["mode"]), ("ux0:", "Map"))

    def test_back_out_climbs_the_picker_to_closed(self):
        # Run 10: the picker opened three levels down, in the archive's own
        # folder, and one ○ only went up a level.
        class Picker:
            def __init__(self):
                self.depth, self.lines = 3, []

            def press(self, b):
                if b == "circle":
                    self.depth -= 1
                ops = f"Dest:Extract:ux0:data:{self.depth}" if self.depth > 0 else "none"
                self.lines.append({"ops": ops})

        class Suite(FakeSuite):
            def step(self, name, gesture, **expect):
                gesture()
                self.state = dict(picker.lines[-1])
                if not all(want(self.state.get(k)) for k, want in expect.items()):
                    self.failed.append(name)

        picker = Picker()
        s, h, log = Suite(), FakeHuman(picker), FakeLog(picker)
        log.lines = lambda: []
        s.state = {"ops": "Dest:Extract:ux0:data:3"}
        ea.back_out(s, h, log)
        self.assertEqual(s.failed, [])
        self.assertEqual(h.sent, 3)
        self.assertEqual(picker.depth, 0)

    def test_back_out_fails_when_a_job_started(self):
        app, s, h, log = rig(ops="Dest:Extract:ux0:")
        s.step = lambda name, gesture, **expect: (gesture(), s.state.update(app.lines[-1]))
        log.lines = lambda: ["[ 9.0] Extract job 1 ended in 5 ms: 1 done"]
        s.state = dict(app.st)
        ea.back_out(s, h, log)
        self.assertEqual(s.failed, ["the picker closed without extracting"])

    def test_uninstalls_trace_reads_back(self):
        st = {"confirm": "Uninstall:ABCD00001 index=3 ticked=Base app,Update"}
        self.assertEqual(ea.index(st), 3)
        self.assertEqual(ea.ticked(st), "Base app,Update")
        self.assertIsNone(ea.index({"confirm": None}))
        self.assertTrue(ea.NOT_AN_APP.search("ux0:data/x/sce_sys/param.sfo"))
        self.assertIsNone(ea.NOT_AN_APP.search("ux0:app/ABCD00001/sce_sys/param.sfo"))

    def test_a_vpk_is_reached_and_its_install_confirm_opens(self):
        cards = {"ux0": card(UX0)}
        app = CardApp(cards)
        h, log, s = CardHuman(app), CardLog(app), FakeSuite()
        s.state = app.state()
        ev.vita = companion(app)
        path = ev.reach(s, h, log, cards, ea.VPK, skip=None)
        self.assertEqual(path, "ux0:vpk/tool.vpk")


if __name__ == "__main__":
    unittest.main()
