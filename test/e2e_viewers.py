#!/usr/bin/env python3
"""End-to-end tests of the read-only viewers on a real PS Vita.

Opens files already on the card in the text, hex, param.sfo, image and
audio viewers from the Start menu, with human-timed buttons and taps:
scrolling, paging, zooming, pausing, backing out of the menu and changing
its mind. The viewers only read, so nothing on the card changes; the
suite lists the app's data folder before and after to show it.

The files it opens are VitDirStat's own log and cache, the param.sfo of
the first installed app, and, when the card has them, the first
screenshot under ux0:picture and the first track under ux0:music. Their
names are looked up at run time and never written into the repo.

Runs on its own (python3 test/e2e_viewers.py) or as a section of
test/e2e.py.

Usage: python3 test/e2e_viewers.py [--seed N] [--skip-install] [--vpk PATH] [--out DIR]
"""

import os
import re
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import e2e  # noqa: E402
from e2e import vita  # noqa: E402

DATA = "ux0:data/VitDirStat"
MAX_ROWS = 48


def listing():
    """The app's data folder without its log, to show nothing changed."""
    return sorted(l for l in vita("ls", DATA, check=False).splitlines() if "log.txt" not in l and not l.startswith("vita:"))


def first_file(folder, pattern):
    """The first file under `folder` (one level of subfolders) whose name
    matches `pattern`, or None."""
    names = [l.split()[-1] for l in vita("ls", folder, check=False).splitlines() if l.strip() and not l.startswith("vita:")]
    for name in sorted(names):
        if re.search(pattern, name, re.I):
            return f"{folder}/{name}"
    for name in sorted(names):
        sub = [l.split()[-1] for l in vita("ls", f"{folder}/{name}", check=False).splitlines() if l.strip() and not l.startswith("vita:")]
        for leaf in sorted(sub):
            if re.search(pattern, leaf, re.I):
                return f"{folder}/{name}/{leaf}"
    return None


def state(s, h, log, n=1):
    s.state = log.next_state(n)
    return s.state


def to_root(s, h, log):
    """○ until the map shows ux0:."""
    for _ in range(8):
        h.press("circle")
        if state(s, h, log).get("view") == "ux0:" and s.state.get("mode") == "Map":
            return True
    return False


def ui_lines(log):
    return [l for l in log.lines() if "] ui: " in l]


def fields(line):
    raw = dict(e2e.FIELD.findall(line.split("] ui: ", 1)[1]))
    return {k: v[1:-1].replace('\\"', '"') if v.startswith('"') else v for k, v in raw.items()}


def select_in_largest(s, h, log, target, run=8):
    """△ into Largest if needed, then ↓ in runs of `run` presses, reading
    every state line of a run with one log pull. If the target went by,
    ↑ steps back to it."""
    if s.state.get("mode") != "Largest":
        h.press("triangle")
        state(s, h, log)
    if s.state.get("selected") == target:
        return True
    for _ in range(MAX_ROWS // run):
        for _ in range(run):
            h.press("down")
        lines = []
        for _ in range(20):
            lines = ui_lines(log)
            if len(lines) >= log.seen + run:
                break
        new = [fields(l) for l in lines[log.seen:log.seen + run]]
        log.seen += len(new)
        if new:
            s.state = new[-1]
        seen = [f.get("selected") for f in new]
        if target in seen:
            for _ in range(len(seen) - 1 - seen.index(target)):
                h.press("up")
                state(s, h, log)
            return s.state.get("selected") == target
        if len(set(seen)) == 1:
            return False
    return False


INVERSE = {"left": "right", "right": "left", "up": "down", "down": "up"}


def run_and_read(s, h, log, moves):
    """Presses `moves` with human timing, then reads all their state lines
    with one log pull."""
    for m in moves:
        h.press(m)
    lines = []
    for _ in range(20):
        lines = ui_lines(log)
        if len(lines) >= log.seen + len(moves):
            break
    new = [fields(l) for l in lines[log.seen:log.seen + len(moves)]]
    log.seen += len(new)
    if new:
        s.state = new[-1]
    return [f.get("selected") for f in new]


def sweep_map(s, h, log, target, width=10, rows=10):
    """Walks the map's tiles in a snake, a row at a time, until `target`
    is selected. If it went by inside a run, steps back along the run."""
    if s.state.get("mode") != "Map":
        return False
    h.press("up")
    state(s, h, log)
    for _ in range(width):
        h.press("left")
        state(s, h, log)
        if s.state.get("selected") == target:
            return True
    for _ in range(rows):
        # Both ways along the row: a step down can land mid-row.
        for direction, count in (("right", width), ("left", 2 * width)):
            seen = run_and_read(s, h, log, [direction] * count)
            if target in seen:
                # A press at the edge doesn't move, so step back one at a
                # time until the target is selected again.
                for _ in range(count):
                    if s.state.get("selected") == target:
                        break
                    h.press(INVERSE[direction])
                    state(s, h, log)
                return s.state.get("selected") == target
        before = s.state.get("selected")
        h.press("down")
        if state(s, h, log).get("selected") == target:
            return True
        if s.state.get("selected") == before:
            return False
    return False


# The map area in screen pixels (app.rs MAP).
MAP_X0, MAP_Y0, MAP_X1, MAP_Y1 = 24, 92, 676, 496


def tap_scan(s, h, log, target, step=14):
    """Taps a grid over the map, a row at a time from the bottom (where the
    small tiles are), until `target` is selected. A second tap on the
    selected tile would open it; ○ undoes that."""
    view = s.state.get("view")
    for y in range(MAP_Y1 - step // 2, MAP_Y0, -step):
        xs = list(range(MAP_X0 + step // 2, MAP_X1, step))
        for x in xs:
            h.tap(x, y)
        lines = []
        for _ in range(20):
            lines = ui_lines(log)
            if len(lines) >= log.seen + len(xs):
                break
        new = [fields(l) for l in lines[log.seen:log.seen + len(xs)]]
        log.seen += len(new)
        if new:
            s.state = new[-1]
        if s.state.get("view") != view:
            h.press("circle")
            state(s, h, log)
        for i, f in enumerate(new):
            if f.get("selected") == target and f.get("view") == view:
                if s.state.get("selected") != target:
                    h.tap(xs[i], y)
                    state(s, h, log)
                return s.state.get("selected") == target
    return False


def goto(s, h, log, path):
    """Opens each folder on the way to `path` from the map, then selects
    the file in the folder's Largest list (or on its map)."""
    if not to_root(s, h, log):
        return False
    device, rest = path.split(":", 1)
    parts = [p for p in rest.split("/") if p]
    prefix = f"{device}:"
    for i, part in enumerate(parts):
        prefix = f"{prefix}{part}" if prefix.endswith(":") else f"{prefix}/{part}"
        last = i == len(parts) - 1
        # A file is easiest from its folder's Largest list; a folder is a
        # tile on the map.
        is_file = last and "." in part
        if is_file and select_in_largest(s, h, log, prefix):
            return True
        if s.state.get("mode") != "Map":
            h.press("triangle")
            h.press("triangle")
            state(s, h, log, 2)
        if not sweep_map(s, h, log, prefix) and not tap_scan(s, h, log, prefix) and not (last and not is_file and select_in_largest(s, h, log, prefix)):
            return False
        if not last:
            h.press("cross")
            if state(s, h, log).get("view") != prefix:
                return False
    return True


def open_from_menu(s, h, name, viewer_kind, row="Open"):
    """START, ↓ to the row, ×. The row comes right after Details."""
    s.step(f"START opens the menu on {name}", lambda: h.press("start"), menu=lambda v: v.startswith("Details:"))
    s.step(f"↓ moves to {row}", lambda: h.press("down"), menu=lambda v: v.startswith(f"Files({row}):"))
    s.step(f"× opens {name}", lambda: h.press("cross"), menu="closed", viewer=lambda v: bool(v))
    # The file loads on the next frame; SELECT, which the viewers ignore,
    # reads the settled state.
    s.step(f"{name} shows in its viewer", lambda: h.press("select"),
           viewer=lambda v: (v or "").startswith(f"{viewer_kind}:" if viewer_kind else "") and "loading" not in (v or ""))


TEXT = r"\.(txt|xml|ini|cfg|json|lua|md|log|csv|yml|yaml)$"
IMAGE = r"\.(png|jpe?g|bmp)$"
AUDIO = r"\.(mp3|ogg|flac|wav|m4a)$"


def find_in_largest(s, h, log, pattern, run=8):
    """↓ through the open folder's Largest list until the selected row's
    path matches `pattern`; returns that path or None."""
    if s.state.get("mode") != "Largest":
        h.press("triangle")
        state(s, h, log)
    for _ in range(MAX_ROWS // run):
        if re.search(pattern, s.state.get("selected", ""), re.I):
            return s.state["selected"]
        seen = run_and_read(s, h, log, ["down"] * run)
        hits = [p for p in seen if re.search(pattern, p or "", re.I)]
        if hits:
            for _ in range(run):
                if s.state.get("selected") == hits[0]:
                    break
                h.press("up")
                state(s, h, log)
            return hits[0] if s.state.get("selected") == hits[0] else None
        if len(set(seen)) == 1:
            return None
    return None


def to_top(s, h, log):
    """△ back to the map and ↑ to the top of the list, for the next search."""
    while s.state.get("mode") != "Map":
        h.press("triangle")
        state(s, h, log)


def section(s, h, log):
    """Opens files the card has, found at run time: the largest app's
    param.sfo, then a text file, a picture, a sound and a binary file from
    that app's Largest list. Their names come from the trace, never the
    repo."""
    print("viewers")
    before = listing()
    if not to_root(s, h, log):
        s.fail("go back to ux0:", "○ didn't reach the device")
        return
    if not sweep_map(s, h, log, "ux0:app"):
        s.fail("find ux0:app on the map", s.state.get("selected"))
        return
    s.step("× opens ux0:app", lambda: h.press("cross"), view="ux0:app")
    s.step("↑ selects the largest app", lambda: h.press("up"), selected=lambda v: (v or "").startswith("ux0:app/"))
    app = s.state.get("selected")

    # param.sfo, from the app folder's menu.
    s.step("START then ○ changes its mind", lambda: [h.press("start"), h.press("circle")], menu="closed", viewer=None)
    open_from_menu(s, h, "the app's param.sfo", "Sfo", row="ShowSfo")
    s.shot("viewer-sfo")
    s.step("↓ moves down the keys", lambda: h.press("down"), viewer=lambda v: "index=1" in (v or ""))
    s.step("↑ comes back", lambda: h.press("up"), viewer=lambda v: "index=0" in (v or ""))
    s.step("○ closes it", lambda: h.press("circle"), viewer=None)

    s.step("× opens the app folder", lambda: h.press("cross"), view=app)

    path = find_in_largest(s, h, log, TEXT)
    if path:
        open_from_menu(s, h, "a text file", "Text")
        s.shot("viewer-text")
        s.step("↓ scrolls a line", lambda: h.press("down"), viewer=lambda v: (v or "").startswith("Text:"))
        s.step("→ pages down", lambda: h.press("right"), viewer=lambda v: (v or "").startswith("Text:"))
        s.step("← pages back up", lambda: h.press("left"), viewer=lambda v: "top=0" in (v or ""))
        s.step("a double tap on the lower half pages twice", lambda: [h.tap(480, 420), h.tap(480, 420)],
               viewer=lambda v: (v or "").startswith("Text:"))
        s.step("L and R don't switch tabs under the viewer", lambda: [h.press("r"), h.press("l")], tab="ux0",
               viewer=lambda v: (v or "").startswith("Text:"))
        s.step("○ closes the viewer", lambda: h.press("circle"), viewer=None)
    else:
        print("  skip  no text file in the app's Largest rows")

    to_top(s, h, log)
    path = find_in_largest(s, h, log, IMAGE)
    if path:
        # The bytes pick the viewer: a picture a retail app keeps encrypted
        # on the card opens in hex, which is right.
        open_from_menu(s, h, "a picture", "")
        if s.state.get("viewer", "").startswith("Image:"):
            s.shot("viewer-image-fit")
            s.step("△ zooms to 100%", lambda: h.press("triangle"), viewer=lambda v: "zoom=1" in (v or ""))
            s.step("→ ↓ move the picture", lambda: [h.press("right"), h.press("down")], viewer=lambda v: "zoom=1" in (v or ""))
            s.shot("viewer-image-zoom")
            s.step("△ △ goes to 200% and back to Fit", lambda: [h.press("triangle"), h.press("triangle")],
                   viewer=lambda v: "zoom=0" in (v or ""))
        else:
            print(f"  note  the picture's bytes aren't an image, so it opened as {s.state.get('viewer', '').split(':')[0]}")
        s.step("○ closes it", lambda: h.press("circle"), viewer=None)
    else:
        print("  skip  no picture in the app's Largest rows")

    to_top(s, h, log)
    path = find_in_largest(s, h, log, AUDIO)
    if path:
        open_from_menu(s, h, "a sound", "Audio")
        s.shot("viewer-audio")
        s.step("× pauses", lambda: h.press("cross"), viewer=lambda v: "playing=false" in (v or ""))
        s.step("× plays again", lambda: h.press("cross"), viewer=lambda v: "playing=true" in (v or ""))
        s.step("○ stops and closes", lambda: h.press("circle"), viewer=None)
    else:
        print("  skip  no sound in the app's Largest rows")

    # Hex: the biggest file that isn't text, a picture or a sound.
    to_top(s, h, log)
    path = find_in_largest(s, h, log, r"[^/]\.(bin|dat|self|suprx|cpk|psarc|pak|arc|obb)$")
    if path:
        open_from_menu(s, h, "a binary file", "Hex")
        s.shot("viewer-hex")
        s.step("↓ moves the cursor", lambda: h.press("down"), viewer=lambda v: "cursor=1" in (v or ""))
        s.step("→ pages down", lambda: h.press("right"), viewer=lambda v: re.search(r"cursor=\d{2}", v or "") is not None)
        s.step("← and ↑ come back", lambda: [h.press("left"), h.press("up")], viewer=lambda v: "cursor=0" in (v or ""))
        s.step("○ closes it", lambda: h.press("circle"), viewer=None)
    else:
        print("  skip  no binary file in the app's Largest rows")

    lines = log.lines()
    s.check("no viewer failed to open", not any("viewer: " in l and " failed: " in l for l in lines),
            "; ".join(l for l in lines if " failed: " in l))
    s.check("nothing panicked", not any("panic" in l for l in lines), "a panic is in the log")
    s.check("the card's data folder is unchanged", listing() == before, "the listing changed")
    to_root(s, h, log)


def main():
    import argparse
    import traceflag
    import random
    import tempfile
    import time
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--seed", type=int, default=random.randrange(1 << 30))
    ap.add_argument("--skip-install", action="store_true")
    ap.add_argument("--vpk", default=e2e.VPK)
    ap.add_argument("--out", default=os.path.join(tempfile.gettempdir(), "vitdirstat-e2e-viewers"))
    args = ap.parse_args()
    os.makedirs(args.out, exist_ok=True)
    print(f"seed {args.seed}; screens in {args.out}")
    # The flag goes back to how it was found when the run ends, however it ends.
    traceflag.protect()
    traceflag.set_to("trace\n")
    vita("cmd", f"quit {e2e.TITLE}", check=False)
    if not args.skip_install:
        vita("install", args.vpk)
    vita("launch", e2e.TITLE)
    # Until the new run writes its first line, the log still ends with the
    # last run's "frontend up".
    time.sleep(8)
    log = e2e.Log()
    if not log.wait_for(r"frontend up", 60) or not log.wait_for(r"loaded .*cache-ux0|ux0: scan done", 600):
        raise SystemExit("the app didn't come up")
    time.sleep(2)
    h = e2e.Human(args.seed)
    s = e2e.Suite(h, log, args.out)
    section(s, h, log)
    print(f"{s.passed} passed, {len(s.failed)} failed, max lag {s.max_lag} ms")
    sys.exit(1 if s.failed else 0)


if __name__ == "__main__":
    main()
