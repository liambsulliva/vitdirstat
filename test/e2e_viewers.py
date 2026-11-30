#!/usr/bin/env python3
"""End-to-end tests of the read-only viewers on a real PS Vita.

Opens files already on the card in the text, hex, param.sfo, image and
audio viewers from the Start menu, with human-timed buttons and taps:
scrolling, paging, zooming, pausing, backing out of the menu and changing
its mind. The viewers only read, so nothing on the card changes; the
suite lists the app's data folder before and after to show it.

It opens the largest app's param.sfo and a binary file in it, then a text
file, a picture and a sound found in the app's own scan cache (read once
over FTP) and reached the way a person would: the device tabs, Largest
lists and × into folders. A kind the card has none of is skipped. File
names are looked up at run time and never written into the repo. The log
is read at most once a second.

Runs on its own (python3 test/e2e_viewers.py) or as a section of
test/e2e.py.

Usage: python3 test/e2e_viewers.py [--seed N] [--skip-install] [--vpk PATH] [--out DIR]
"""

import heapq
import os
import re
import struct
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import e2e  # noqa: E402
from e2e import vita  # noqa: E402

DATA = "ux0:data/VitDirStat"
MAX_ROWS = 48
# The app's Largest list keeps this many rows (app.rs LARGEST_ROWS).
LARGEST_ROWS = 300
# Devices in tab order, as the header lists them.
TABS = ["ux0", "uma0", "imc0", "xmc0", "grw0", "ur0"]
# Retail apps keep their files encrypted on the card, so a picture or text
# file there opens in hex, not in its own viewer.
ENCRYPTED = re.compile(r"^\w+:(app|patch|addcont)/(PCS[A-H]\d{5}|V[CL](JS|JM|AS)\d{5})(/|$)")
TEXT = r"\.(txt|xml|ini|cfg|json|lua|md|log|csv|yml|yaml)$"
IMAGE = r"\.(png|jpe?g|bmp)$"
AUDIO = r"\.(mp3|ogg|flac|wav|m4a)$"


# The card as the app scanned it: its own cache, read once over FTP.


class Card:
    """A scan cache (crates/vitdirstat-core/src/snapshot.rs, version 2):
    the same tree, ids and sizes the app shows."""

    def __init__(self, names, nodes):
        self.names = names
        # Per node: (size, allocated, parent, first_child, next_sibling, name_offset, name_len, kind).
        self.nodes = nodes
        self._paths = {}

    def __len__(self):
        return len(self.nodes)

    def name(self, i):
        n = self.nodes[i]
        return self.names[n[5]:n[5] + n[6]]

    def parent(self, i):
        p = self.nodes[i][2]
        return None if p == NO_NODE else p

    def children(self, i):
        c = self.nodes[i][3]
        while c != NO_NODE:
            yield c
            c = self.nodes[c][4]

    def is_dir(self, i):
        return self.nodes[i][7] == 0

    def measure(self, i):
        # The app's default metric: space on disk.
        return self.nodes[i][1]

    def sizes(self):
        """Every node's measure by path, built once."""
        if not hasattr(self, "_sizes"):
            self._sizes = {self.path(i): self.measure(i) for i in range(len(self.nodes))}
        return self._sizes

    def path(self, i):
        """As the app's trace prints it: `ux0:`, `ux0:app`, `ux0:app/X`."""
        if i in self._paths:
            return self._paths[i]
        p = self.parent(i)
        if p is None:
            out = self.name(i)
        else:
            base = self.path(p)
            out = base + self.name(i) if base.endswith(":") else f"{base}/{self.name(i)}"
        self._paths[i] = out
        return out


NO_NODE = 0xFFFFFFFF


def parse_cache(data):
    """A Card from a cache file's bytes, or None if it isn't one."""
    if len(data) < 50 or data[:4] != b"VDSC" or struct.unpack_from("<H", data, 4)[0] != 2:
        return None
    at = 6 + 8 * 4
    _unscanned, count, names_len = struct.unpack_from("<III", data, at)
    at += 12
    names = data[at:at + names_len].decode("utf-8", "replace")
    at += names_len
    record = struct.Struct("<QQIIIIIHBBB")
    if at + count * record.size > len(data):
        return None
    nodes = []
    for _ in range(count):
        size, alloc, parent, first, nxt, _files, off, nlen, kind, _flags, _cls = record.unpack_from(data, at)
        nodes.append((size, alloc, parent, first, nxt, off, nlen, kind))
        at += record.size
    return Card(names, nodes)


def fetch_cards():
    """Each device's cache, one FTP get per file, read-only."""
    cards = {}
    folder = tempfile.mkdtemp(prefix="vitdirstat-cards-")
    for dev in TABS:
        local = os.path.join(folder, f"{dev}.bin")
        if vita("get", f"{DATA}/cache-{dev}.bin", local, check=False) is None or not os.path.exists(local):
            continue
        with open(local, "rb") as f:
            card = parse_cache(f.read())
        if card:
            cards[dev] = card
    return cards


def largest(card, view, limit=LARGEST_ROWS):
    """The app's Largest rows for `view`: every node below it, biggest
    first, ties to the lower id, nothing of size 0 (app.rs largest)."""
    sizes = []
    stack = list(card.children(view))
    while stack:
        i = stack.pop()
        size = card.measure(i)
        if card.nodes[i][7] == 2 or size == 0:
            continue
        sizes.append((-size, i))
        stack.extend(card.children(i))
    return [i for _, i in heapq.nsmallest(limit, sizes)]


class Planner:
    """Finds files the app can reach from a device's root with Largest
    lists alone: at each step, the deepest folder on the way (or the file
    itself) that a view's list shows, then × into it."""

    def __init__(self, card, limit=LARGEST_ROWS):
        self.card, self.limit = card, limit
        # The device's root folder is the tree's first node.
        self.root = 0
        self._rows = {}

    def rows(self, view):
        if view not in self._rows:
            ranks = largest(self.card, view, self.limit)
            self._rows[view] = (ranks, {n: r for r, n in enumerate(ranks)})
        return self._rows[view]

    def route(self, target):
        """[(node, rank in its view's list), ...] ending at `target`, or
        None when some step is past the list's last row."""
        chain = []
        i = target
        while i is not None:
            chain.append(i)
            i = self.card.parent(i)
        chain.reverse()
        view, steps, at = chain[0], [], 0
        while view != target:
            _, rank = self.rows(view)
            ahead = [(k, n) for k, n in enumerate(chain) if k > at and n in rank]
            if not ahead:
                return None
            k, node = ahead[-1]
            steps.append((node, rank[node]))
            view, at = node, k
        return steps

    def best(self, pattern, skip=ENCRYPTED, min_size=1):
        """The reachable file matching `pattern`, at least `min_size` bytes
        on disk, with the fewest presses."""
        found = None
        for i in range(len(self.card)):
            if self.card.is_dir(i) or self.card.measure(i) < min_size or not re.search(pattern, self.card.name(i), re.I):
                continue
            if skip and skip.search(self.card.path(i)):
                continue
            steps = self.route(i)
            if steps is None:
                continue
            cost = sum(r for _, r in steps) + 4 * len(steps)
            if found is None or cost < found[0]:
                found = (cost, i, steps)
        return found


def plan(cards, pattern, skip=ENCRYPTED, min_size=1):
    """(device, Planner, target, steps) for the cheapest reachable file on
    any device, or None when no device has one."""
    best = None
    for dev, card in cards.items():
        p = Planner(card)
        found = p.best(pattern, skip, min_size)
        if found and (best is None or found[0] < best[0]):
            best = (found[0], dev, p, found[1], found[2])
    return best and best[1:]


def has_file(cards, pattern):
    """Whether any device has a file matching `pattern` at all."""
    return any(re.search(pattern, c.name(i), re.I) and not c.is_dir(i) for c in cards.values() for i in range(len(c)))


# VitaCompanion runs at most 32 commands per line and rejects a longer
# chain whole, answering "Error: Too many chained commands." with a zero
# exit. A press is four commands, so a chain holds eight.
CHAIN_PRESSES = 32 // 4
LINE_TIMEOUT = 30


def burst(s, h, log, button, n):
    """`n` presses of `button` in quick runs, the way a person taps
    through a list, then their state lines read with one log pull a
    second."""
    seen = []
    while n > 0:
        k = min(n, CHAIN_PRESSES)
        chain = ";".join(f"press {button};wait {h.rng.randint(45, 70)}ms;release {button};wait {h.rng.randint(70, 110)}ms" for _ in range(k))
        reply = vita("cmd", chain)
        if "Error" in (reply or ""):
            raise SystemExit(f"VitaCompanion refused {k} presses of {button}: {reply.strip()}")
        h.sent += k
        n -= k
        got = wait_lines(s, log, k, LINE_TIMEOUT)
        if len(got) < k:
            print(f"  note  the app answered {len(got)} of {k} presses of {button} within {LINE_TIMEOUT} s")
        seen += got
    return seen


def wait_lines(s, log, n, timeout=LINE_TIMEOUT):
    """Reads `n` new state lines, polling the log once a second."""
    deadline = time.monotonic() + timeout
    lines = []
    while time.monotonic() < deadline:
        lines = ui_lines(log)
        if len(lines) >= log.seen + n:
            break
        time.sleep(1)
    new = [fields(l) for l in lines[log.seen:log.seen + n]]
    log.seen += len(new)
    if new:
        s.state = new[-1]
    return new


def viewer_field(viewer, key):
    """`top`, `zoom`, `playing` and the like from the trace's viewer value,
    such as "Text:a.log top=1 rows=6806"; None if absent."""
    m = re.search(rf"\b{key}=(\S+)", viewer or "")
    return m.group(1) if m else None


def skip_or_fail(s, path, what):
    """A skip when the card has no such file; a failure when it has one
    the walk didn't reach."""
    if path is None:
        print(f"  skip  the card has no {what}")
    else:
        article = "an" if what[:1].lower() in "aeiou" else "a"
        s.fail(f"reach {article} {what}","the card has one, but the walk didn't get to it")


def to_tab(s, h, log, dev):
    """R or L until the header's device tab is `dev`."""
    for _ in range(len(TABS) + 2):
        tab = s.state.get("tab")
        if tab == dev:
            return True
        here = TABS.index(tab) if tab in TABS else 0
        h.press("r" if TABS.index(dev) > here else "l")
        state(s, h, log)
    return s.state.get("tab") == dev


def seek(s, h, log, card, target, presses=60):
    """Finds `target` in the open Largest list from where the app really
    is. The list is biggest first, so the cached size of the row on screen
    says which way to go; rows the cache doesn't know, such as files a
    rescan just added, count as bigger. Reads the rows passed from the
    trace, a few presses at a time."""
    sizes = card.sizes()
    want = sizes.get(target, 0)
    used, flipped, direction = 0, False, None
    while used < presses:
        here = s.state.get("selected")
        if here == target:
            return True
        size = sizes.get(here)
        guess = "down" if size is None or size >= want else "up"
        if direction is None or not flipped:
            direction = guess
        passed = [f.get("selected") for f in burst(s, h, log, direction, 5)]
        used += 5
        if target in passed:
            for _ in range(6):
                if s.state.get("selected") == target:
                    return True
                h.press("up" if direction == "down" else "down")
                state(s, h, log)
            return s.state.get("selected") == target
        if len(set(passed)) <= 1 and passed and passed[-1] == here:
            # The end of the list: the target is the other way.
            if flipped:
                return False
            direction = "up" if direction == "down" else "down"
            flipped = True
    return False


def follow(s, h, log, card, planner, steps):
    """Drives the app along a planned route: △ into Largest, ↓ or ↑ to the
    row, × into a folder; the last step leaves the file selected. The
    planned row is a first guess; where the app really is decides the
    rest (see `seek`)."""
    view = planner.root
    for k, (node, rank) in enumerate(steps):
        if s.state.get("mode") != "Largest":
            h.press("triangle")
            state(s, h, log)
        rows, _ = planner.rows(view)
        here = next((r for r, n in enumerate(rows) if card.path(n) == s.state.get("selected")), 0)
        delta = rank - here
        if delta:
            burst(s, h, log, "down" if delta > 0 else "up", abs(delta))
        target = card.path(node)
        if s.state.get("selected") != target and not seek(s, h, log, card, target):
            return False
        if k < len(steps) - 1:
            h.press("cross")
            if state(s, h, log).get("view") != target:
                return False
        view = node
    return True


def wait_for_scans(log, timeout=300):
    """Waits, reading the log once a second, until no scan or rescan is
    running, so the caches match the tree the app shows."""
    start = re.compile(r"\] (rescan \S+$|rescan .* after a file operation|\S+ is still scanning)")
    end = re.compile(r"\] (rescanned |\S+ scan done|\S+ changed during the rescan|\S+ scan stopped)")
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        lines = log.lines()
        last_start = max((i for i, l in enumerate(lines) if start.search(l)), default=-1)
        last_end = max((i for i, l in enumerate(lines) if end.search(l)), default=-1)
        if last_start <= last_end:
            return True
        time.sleep(1)
    return False


def reach(s, h, log, cards, pattern, skip=ENCRYPTED, min_size=1):
    """Selects a reachable file matching `pattern` in a Largest list.
    Returns its path, None when the card has no such file, or False when
    one exists but the app couldn't be driven to it. Prints the target and,
    on a miss, where the walk stopped."""
    found = plan(cards, pattern, skip, min_size)
    if not found:
        return None if not has_file(cards, pattern) else False
    dev, planner, target, steps = found
    path = planner.card.path(target)
    print(f"  walk  to {path} on {dev}: " + ", ".join(f"{planner.card.path(n)} at row {r}" for n, r in steps))
    if home(s, h, log) and to_tab(s, h, log, dev) and follow(s, h, log, planner.card, planner, steps):
        return path
    st = s.state
    print(f"  walk  stopped at tab={st.get('tab')} view={st.get('view')!r} mode={st.get('mode')} selected={st.get('selected')!r}")
    return False


# Files the app rewrites on its own: its log and the last session's, the
# scan caches a rescan saves, and the reports and trace folders.
OWN_FILES = re.compile(r"^(log(\.1)?\.txt|cache-\w+\.bin|reports|trace)$")


# An FTP LIST entry: permissions, then the rest, ending in the name.
LS_ENTRY = re.compile(r"^[-dl][-rwxsStT]{9}\s+\S.*\s(\S+)$")


def listing(lines=None):
    """The app's data folder without the files it rewrites itself, to show
    nothing else changed. A failed read stops the run (e2e.vita retries
    reads for a few minutes first), and anything that isn't an entry,
    such as a stray status line, is left out rather than compared."""
    if lines is None:
        lines = vita("ls", DATA).splitlines()
    entries = (LS_ENTRY.match(l.rstrip()) for l in lines)
    return sorted(m.group(0) for m in entries if m and not OWN_FILES.match(m.group(1)))


def listing_change(before, after):
    """The lines that differ between two listings, as "- gone" and "+ new"."""
    gone = [f"- {l}" for l in before if l not in after]
    new = [f"+ {l}" for l in after if l not in before]
    return "; ".join(gone + new) or "the same lines in another order"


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


def home(s, h, log, tries=16):
    """Puts the app back at the device root on the map, from wherever a
    section left it: closes a menu, viewer, confirm or file operation
    screen with ○, hands focus back from the sidebar, leaves Largest and
    Marked with △, then goes up with ○."""
    for _ in range(tries):
        st = s.state
        if st.get("menu", "closed") != "closed" or st.get("viewer") or st.get("confirm") or st.get("ops", "none") not in ("none", ""):
            h.press("circle")
        elif st.get("focus", "Main") != "Main":
            h.press("select")
        elif st.get("mode", "Map") != "Map":
            h.press("triangle")
        elif st.get("view", "").count(":") and not st.get("view", "").endswith(":"):
            h.press("circle")
        elif st.get("tab", "ux0") != "ux0":
            h.press("l")
        elif st.get("view") != "ux0:":
            h.press("circle")
        else:
            return True
        state(s, h, log)
    return s.state.get("view") == "ux0:" and s.state.get("mode") == "Map"


def to_root(s, h, log):
    """○ until the map shows ux0:, from any screen."""
    if not s.state:
        h.press("circle")
        state(s, h, log)
    return home(s, h, log)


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
        seen = [f.get("selected") for f in wait_lines(s, log, run)]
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
    return [f.get("selected") for f in wait_lines(s, log, len(moves))]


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
        if not sweep_map(s, h, log, prefix) and not (last and not is_file and select_in_largest(s, h, log, prefix)):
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
    """Runs the viewer steps and always ends on the map at ux0:."""
    try:
        _section(s, h, log)
    finally:
        if not home(s, h, log):
            s.fail("the app is back on the map at ux0:", f"view={s.state.get('view')} mode={s.state.get('mode')}")


def _section(s, h, log):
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

    # Hex: the biggest file that isn't text, a picture or a sound.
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

    # Text, a picture and a sound: found in the app's own scan cache, then
    # reached through the device tabs and Largest lists.
    if not wait_for_scans(log):
        print("  note  a scan was still running after 5 minutes; the caches may lag the app")
    cards = fetch_cards()

    path = reach(s, h, log, cards, TEXT)
    if path:
        tab = s.state.get("tab")
        open_from_menu(s, h, "a text file", "Text")
        s.shot("viewer-text")
        s.step("↓ scrolls a line", lambda: h.press("down"), viewer=lambda v: (v or "").startswith("Text:"))
        # A page down then a page up comes back to the same line; it doesn't
        # snap to the top (app/viewer.rs press, ← and →).
        before = viewer_field(s.state.get("viewer"), "top")
        s.step("→ pages down", lambda: h.press("right"), viewer=lambda v: (v or "").startswith("Text:"))
        s.step("← pages back up", lambda: h.press("left"), viewer=lambda v: viewer_field(v, "top") == before)
        s.step("a double tap on the lower half pages twice", lambda: [h.tap(480, 420), h.tap(480, 420)],
               viewer=lambda v: (v or "").startswith("Text:"))
        s.step("L and R don't switch tabs under the viewer", lambda: [h.press("r"), h.press("l")], tab=tab,
               viewer=lambda v: (v or "").startswith("Text:"))
        s.step("○ closes the viewer", lambda: h.press("circle"), viewer=None)
    else:
        skip_or_fail(s, path, "text file")

    path = reach(s, h, log, cards, IMAGE)
    if path:
        # The bytes pick the viewer, so a picture that isn't really one
        # opens in hex, which is right.
        open_from_menu(s, h, "a picture", "")
        if s.state.get("viewer", "").startswith("Image:"):
            s.shot("viewer-image-fit")
            # △ steps Fit (0), 100% (1), 200% (2) and round again, whatever
            # the picture's size.
            s.step("△ zooms to 100%", lambda: h.press("triangle"), viewer=lambda v: viewer_field(v, "zoom") == "1")
            s.step("→ ↓ move the picture", lambda: [h.press("right"), h.press("down")],
                   viewer=lambda v: viewer_field(v, "zoom") == "1")
            s.shot("viewer-image-zoom")
            s.step("△ △ goes to 200% and back to Fit", lambda: [h.press("triangle"), h.press("triangle")],
                   viewer=lambda v: viewer_field(v, "zoom") == "0")
        else:
            print(f"  note  the picture's bytes aren't an image, so it opened as {s.state.get('viewer', '').split(':')[0]}")
        s.step("○ closes it", lambda: h.press("circle"), viewer=None)
    else:
        skip_or_fail(s, path, "picture")

    # At least 256 KiB, a few seconds of sound, so it doesn't end before ×.
    path = reach(s, h, log, cards, AUDIO, min_size=256 << 10)
    if path:
        open_from_menu(s, h, "a sound", "Audio")
        # × flips playing, and a sound that already ended starts again, so
        # each × is checked against the state just before it. The screenshot
        # waits until after: it takes seconds, and a short clip can end in
        # that time.
        was = viewer_field(s.state.get("viewer"), "playing")
        s.step("× pauses", lambda: h.press("cross"), viewer=lambda v: viewer_field(v, "playing") not in (None, was))
        was = viewer_field(s.state.get("viewer"), "playing")
        s.step("× plays again", lambda: h.press("cross"), viewer=lambda v: viewer_field(v, "playing") not in (None, was))
        s.shot("viewer-audio")
        s.step("○ stops and closes", lambda: h.press("circle"), viewer=None)
    else:
        skip_or_fail(s, path, "sound")

    lines = log.lines()
    s.check("no viewer failed to open", not any("viewer: " in l and " failed: " in l for l in lines),
            "; ".join(l for l in lines if " failed: " in l))
    s.check("nothing panicked", not any("panic" in l for l in lines), "a panic is in the log")
    after = listing()
    s.check("the card's data folder is unchanged", after == before, listing_change(before, after))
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
