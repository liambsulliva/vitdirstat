#!/usr/bin/env python3
"""End-to-end tests of VitDirStat on a real PS Vita, driven like a person.

Every input goes through VitaCompanion's synthetic input, which feeds the
same controller and touch path as physical buttons and fingers, so SDL sees
what it would see from a player. Each gesture is one command line run on
the Vita, so its timing is the device's own: buttons are held 80 to 150 ms,
taps rest a finger 60 to 120 ms, and gestures are 250 to 600 ms apart. The
timings are random from a seed, printed at the start, so a failing run can
be repeated with --seed.

The app writes a line of interface state to its log after every input
while ux0:data/VitDirStat/trace exists. Each step checks that line. Key
screens are also captured for review.

Only non-destructive flows run here. Nothing is marked or deleted.

Usage: python3 test/e2e.py [--seed N] [--skip-install] [--vpk PATH] [--out DIR]
"""

import argparse
import os
import random
import re
import subprocess
import sys
import tempfile
import time

VITA = os.path.expanduser("~/.dotagents/bin/vita")
TITLE = "VDST00001"
LOG = "ux0:data/VitDirStat/log.txt"
FLAG = "ux0:data/VitDirStat/trace"
REPORTS = "ux0:data/VitDirStat/reports"
VPK = "target/armv7-sony-vita-newlibeabihf/release/vitdirstat.vpk"
FIELD = re.compile(r'(\w+)=("(?:[^"\\]|\\.)*"|\S+)')

# Screen positions, in the app's 960×544 pixels (app.rs).
MAP_LEFT_TILE = (100, 200)
MAP_RIGHT_TILE = (520, 200)
LEGEND_ROW_TOP = 240 + 4
SIDEBAR_X = 820


def vita(*args, check=True):
    run = subprocess.run([VITA, *args], capture_output=True, text=True)
    if check and run.returncode != 0:
        raise SystemExit(f"vita {' '.join(args)} failed: {run.stderr.strip() or run.stdout.strip()}")
    return run.stdout.strip()


class Human:
    """Gestures with human timing, each sent as one chained command."""

    def __init__(self, seed):
        self.rng = random.Random(seed)
        # Gestures sent so far; the app logs one state line for each.
        self.sent = 0

    def pause(self):
        time.sleep(self.rng.uniform(0.25, 0.6))

    def press(self, button):
        hold = self.rng.randint(80, 150)
        vita("cmd", f"press {button};wait {hold}ms;release {button}")
        self.sent += 1
        self.pause()

    def tap(self, x, y):
        # The front panel's coordinates are twice the screen's.
        rest = self.rng.randint(60, 120)
        jitter = lambda v: v + self.rng.randint(-2, 2)
        tx, ty = jitter(x) * 2, jitter(y) * 2
        vita("cmd", f"press front-touch 0 {tx} {ty};wait {rest}ms;release front-touch 0")
        self.sent += 1
        self.pause()


class Log:
    """The app's log since this run's launch, and its interface lines."""

    def __init__(self):
        self.dir = tempfile.mkdtemp(prefix="vitdirstat-e2e-")
        self.seen = 0

    def lines(self):
        local = os.path.join(self.dir, "log.txt")
        vita("get", LOG, local)
        with open(local, encoding="utf-8", errors="replace") as f:
            text = f.read().splitlines()
        start = max((i for i, l in enumerate(text) if "starting" in l), default=0)
        return text[start:]

    def wait_for(self, pattern, timeout):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            if any(re.search(pattern, l) for l in self.lines()):
                return True
            time.sleep(1)
        return False

    def next_state(self, inputs, timeout=20):
        """The interface state once the app has logged a line for each of
        the last `inputs` inputs. Some inputs, such as an export, take
        seconds before their line comes."""
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            ui = [l for l in self.lines() if "] ui: " in l]
            if len(ui) >= self.seen + inputs:
                self.seen = len(ui)
                fields = dict(FIELD.findall(ui[-1].split("] ui: ", 1)[1]))
                return {k: v[1:-1].replace('\\"', '"') if v.startswith('"') else v for k, v in fields.items()}
            time.sleep(0.5)
        raise AssertionError("the app logged no interface state after the input")


class Suite:
    def __init__(self, human, log, out):
        self.human, self.log, self.out = human, log, out
        self.passed, self.failed = 0, []
        self.state = {}

    def step(self, name, gesture, **expect):
        """Runs `gesture`, then checks the interface state against
        `expect`: a value must match exactly, a callable must return True."""
        before = self.human.sent
        gesture()
        try:
            self.state = self.log.next_state(self.human.sent - before)
        except AssertionError as e:
            self.fail(name, str(e))
            return
        wrong = []
        for key, want in expect.items():
            got = self.state.get(key)
            ok = want(got) if callable(want) else got == want
            if not ok:
                wrong.append(f"{key}={got!r}" + ("" if callable(want) else f", wanted {want!r}"))
        if wrong:
            self.fail(name, "; ".join(wrong))
        else:
            self.passed += 1
            print(f"  pass  {name}")

    def fail(self, name, why):
        self.failed.append(name)
        print(f"  FAIL  {name}: {why}")

    def shot(self, name):
        path = os.path.join(self.out, f"{name}.png")
        vita("screenshot", "--system", path, check=False)


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--seed", type=int, default=random.randrange(1 << 30))
    ap.add_argument("--skip-install", action="store_true", help="test the build already on the Vita")
    ap.add_argument("--vpk", default=VPK)
    ap.add_argument("--out", default=os.path.join(tempfile.gettempdir(), "vitdirstat-e2e"))
    args = ap.parse_args()
    os.makedirs(args.out, exist_ok=True)
    print(f"seed {args.seed}; screens in {args.out}")

    flag = os.path.join(tempfile.mkdtemp(), "trace")
    open(flag, "w").close()
    vita("put", flag, FLAG)
    vita("cmd", f"quit {TITLE}", check=False)
    if not args.skip_install:
        vita("install", args.vpk)
    vita("launch", TITLE)
    log = Log()
    if not log.wait_for(r"frontend up", 60):
        raise SystemExit("the app didn't come up; see " + LOG)
    if not log.wait_for(r"loaded .*cache-ux0|ux0: scan done", 600):
        raise SystemExit("ux0 never finished loading or scanning")
    time.sleep(2)

    h = Human(args.seed)
    s = Suite(h, log, args.out)
    is_ux0_child = lambda v: v.startswith("ux0:") and v.count("/") == 0 and v != "ux0:"

    print("map and D-pad")
    s.step("↑ settles on the top-left tile", lambda: h.press("up"), tab="ux0", view="ux0:", mode="Map", selected=is_ux0_child)
    first = s.state.get("selected")
    s.step("→ moves to the next tile", lambda: h.press("right"), selected=lambda v: v != first and v.startswith("ux0:"))
    s.step("← comes back", lambda: h.press("left"), selected=first)
    s.step("× opens the folder", lambda: h.press("cross"), view=first, mode="Map")
    s.shot("map-folder")
    s.step("○ goes up and keeps the folder selected", lambda: h.press("circle"), view="ux0:", selected=first)

    print("Largest view")
    s.step("△ opens Largest on the same item", lambda: h.press("triangle"), mode="Largest", selected=first)
    s.step("↓ moves down the list", lambda: h.press("down"), mode="Largest", selected=lambda v: v != first)
    s.shot("largest")
    s.step("△ goes back to the map", lambda: h.press("triangle"), mode="Map")

    print("touch")
    s.step("tap selects a tile", lambda: h.tap(*MAP_RIGHT_TILE), view="ux0:", selected=lambda v: v.startswith("ux0:"))
    tapped = s.state.get("selected")
    s.step("tap again opens it", lambda: h.tap(*MAP_RIGHT_TILE), view=tapped)
    s.step("○ goes back up", lambda: h.press("circle"), view="ux0:")
    media = (SIDEBAR_X, LEGEND_ROW_TOP + 2 * 36 + 18)
    s.step("tapping Media in the legend solos it", lambda: h.tap(*media), highlight="Media")
    s.shot("solo-media")
    s.step("tapping it again clears it", lambda: h.tap(*media), highlight="none")

    print("device tabs")
    s.step("R opens the next device", lambda: h.press("r"), tab=lambda v: v not in ("ux0", ""))
    s.step("L comes back to ux0", lambda: h.press("l"), tab="ux0")
    s.step("L from the first tab wraps to All", lambda: h.press("l"), tab="All", view="")
    s.shot("all")
    s.step("tapping the ux0 tab opens it", lambda: h.tap(730, 24), tab="ux0", view="ux0:")

    print("sidebar focus")
    s.step("SELECT focuses the legend", lambda: h.press("select"), focus="Sidebar")
    s.step("↓ moves down the legend", lambda: h.press("down"), legend="Apps")
    s.step("↓ again", lambda: h.press("down"), legend="Media")
    s.step("× solos the row", lambda: h.press("cross"), highlight="Media", focus="Sidebar")
    s.step("○ clears it and hands focus back", lambda: h.press("circle"), highlight="none", focus="Main")

    print("Start menu")
    selected = s.state.get("selected")
    s.step("START opens the menu on Details", lambda: h.press("start"), menu="Details:ux0")
    s.shot("menu")
    s.step("× opens the selection's details", lambda: h.press("cross"), menu="closed", details=selected)
    s.shot("details")
    s.step("○ closes them", lambda: h.press("circle"), details="")
    s.step("START, ↓, → points the Device row at the next device",
           lambda: [h.press("start"), h.press("down"), h.press("right")], menu=lambda v: v.startswith("Device:") and v != "Device:ux0")
    s.step("× switches to it", lambda: h.press("cross"), menu="closed", tab=lambda v: v != "ux0")
    export = lambda: [h.press("start"), h.press("down"), h.press("down"), h.press("down"), h.press("cross")]
    s.step("START, ↓↓↓, × exports the report", export, toast=lambda v: v.startswith("Saved " + REPORTS))
    s.shot("export-toast")
    s.step("START, ↓, ← to ux0, × switches back",
           lambda: [h.press("start"), h.press("down"), h.press("left"), h.press("cross")], tab="ux0", menu="closed")
    s.step("START then ○ closes the menu", lambda: [h.press("start"), h.press("circle")], menu="closed")

    print("details of a file")
    s.step("△ opens Largest", lambda: h.press("triangle"), mode="Largest")
    for _ in range(40):
        if s.state.get("kind") == "file":
            break
        s.step("↓ looks for a file", lambda: h.press("down"), mode="Largest")
    if s.state.get("kind") == "file":
        path = s.state["selected"]
        s.step("× on a file opens its details", lambda: h.press("cross"), details=path, mode="Largest")
        s.shot("file-details")
        s.step("○ closes them", lambda: h.press("circle"), details="", mode="Largest")
    else:
        s.fail("× on a file opens its details", "no file in the first 40 rows")
    s.step("△ goes back to the map", lambda: h.press("triangle"), mode="Map")

    listing = vita("ls", REPORTS, check=False)
    today = re.findall(r"(\d{4}-\d{2}-\d{2})\.md", listing)
    if today and f"{today[-1]}.csv" in listing:
        s.passed += 1
        print(f"  pass  the report files exist ({today[-1]}.md and .csv)")
    else:
        s.fail("the report files exist", listing or "no listing")

    vita("rm", FLAG, check=False)
    print(f"\n{s.passed} passed, {len(s.failed)} failed (seed {args.seed})")
    for name in s.failed:
        print(f"  failed: {name}")
    sys.exit(1 if s.failed else 0)


if __name__ == "__main__":
    main()
