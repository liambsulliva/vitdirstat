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

Only non-destructive flows run here. Nothing on the card is marked for
deletion or deleted, except the stress-test folder this suite uploads to
uma0 and removes again.

Every step also checks for ghost inputs (the app must have acted on
exactly as many inputs as were sent) and input lag (each input must be
handled within LAG_LIMIT_MS). Later sections spam inputs from a seed, kill
the app mid-export to check crash recovery, and load folders of thousands
of tiny files and of a few large ones.

Usage: python3 test/e2e.py [--seed N] [--skip-install] [--vpk PATH] [--out DIR] [--usb]
"""

import argparse
import os
import random
import re
import subprocess
import sys
import tempfile
import time

import traceflag

VITA = os.path.expanduser("~/.dotagents/bin/vita")
TITLE = "VDST00001"
LOG = "ux0:data/VitDirStat/log.txt"
FLAG = "ux0:data/VitDirStat/trace"
REPORTS = "ux0:data/VitDirStat/reports"
VPK = "target/armv7-sony-vita-newlibeabihf/release/vitdirstat.vpk"
LAG_LIMIT_MS = 250
STRESS = "uma0:VitDirStat-stress"
LAUNCH = re.compile(r"VitDirStat \S+ starting$")
FIELD = re.compile(r'(\w+)=("(?:[^"\\]|\\.)*"|\S+)')

# Screen positions, in the app's 960×544 pixels (app.rs).
MAP_LEFT_TILE = (100, 200)
MAP_RIGHT_TILE = (520, 200)
LEGEND_ROW_TOP = 240 + 4
SIDEBAR_X = 820


# Reads that are safe to repeat. A Vita busy with heavy card work can stop
# answering for a minute or two, which shouldn't end a run. Presses, installs
# and launches are never repeated: a repeat could act twice.
RETRIED = {"get", "ls", "screenshot", "status"}
# A folder that isn't there is an answer, not a dropped link, so `ls` gives
# up at once. `get` keeps retrying, since the log is briefly gone mid-rotation.
MISSING = re.compile(r"^vita: 550 Invalid directory\.$", re.M)


def vita(*args, check=True):
    deadline = time.monotonic() + (180 if args and args[0] in RETRIED else 0)
    while True:
        run = subprocess.run([VITA, *args], capture_output=True, text=True)
        if run.returncode == 0 or time.monotonic() >= deadline or MISSING.search(run.stdout + run.stderr):
            break
        time.sleep(5)
    if check and run.returncode != 0:
        raise SystemExit(f"vita {' '.join(args)} failed: {run.stderr.strip() or run.stdout.strip()}")
    # VitaCompanion refuses a whole chain it can't run (more than 32 commands,
    # say) but still exits 0, so a refused press must not pass for a sent one.
    if check and args and args[0] == "cmd" and "Error" in run.stdout:
        raise SystemExit(f"vita {' '.join(args)[:80]} was refused: {run.stdout.strip()}")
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
        # Set by expect_launch: the log's launch count and length just before
        # a launch, so the previous session isn't read as the new one.
        self.before = None

    def _read(self):
        local = os.path.join(self.dir, "log.txt")
        vita("get", LOG, local)
        with open(local, encoding="utf-8", errors="replace") as f:
            return f.read().splitlines()

    def expect_launch(self):
        """Call just before quitting and launching the app. Until the new
        process writes its launch line, the newest session in the log is still
        the old one, with its own "frontend up" and interface lines."""
        text = self._read()
        self.before = (sum(1 for l in text if LAUNCH.search(l)), len(text))
        self.seen = 0

    def lines(self):
        text = self._read()
        if self.before is not None:
            launches = sum(1 for l in text if LAUNCH.search(l))
            # More launch lines, or a shorter file because the app moved a big
            # log to log.1.txt at launch, means the new session has begun.
            if launches > self.before[0] or len(text) < self.before[1]:
                self.before = None
            else:
                return []
        # Only the launch line itself; trace values such as "ftp=starting" must not count.
        start = max((i for i, l in enumerate(text) if LAUNCH.search(l)), default=0)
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
            # Each poll is a new FTP session to VitaCompanion; keep them to one a second.
            time.sleep(1)
        raise AssertionError("the app logged no interface state after the input")


class Suite:
    def __init__(self, human, log, out):
        self.human, self.log, self.out = human, log, out
        self.passed, self.failed = 0, []
        self.state = {}
        self.max_lag = 0
        self.silent = 0

    def step(self, name, gesture, **expect):
        """Runs `gesture`, then checks the interface state against
        `expect`: a value must match exactly, a callable must return True."""
        before = self.human.sent
        gesture()
        try:
            self.state = self.log.next_state(self.human.sent - before)
        except AssertionError as e:
            self.fail(name, str(e))
            self.silent += 1
            if self.silent >= 3:
                # Every later check would fail on the input count, so stop here.
                self.shot("stopped-answering")
                raise SystemExit("the app stopped answering presses; the Vita may be locked, asleep or on another app (see stopped-answering.png)")
            return
        self.silent = 0
        wrong = []
        if self.state.get("inputs") != str(self.human.sent):
            wrong.append(f"ghost or lost input: the app acted on {self.state.get('inputs')} of {self.human.sent} inputs")
            # Count from the app's number from here on, so one lost press fails
            # one check and not every check after it.
            if (self.state.get("inputs") or "").isdigit():
                self.human.sent = int(self.state["inputs"])
        lag = int(self.state.get("lag", "0ms").rstrip("ms") or 0)
        self.max_lag = max(self.max_lag, lag)
        if lag > LAG_LIMIT_MS:
            wrong.append(f"input lag {lag} ms")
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

    def check(self, name, ok, why=""):
        if ok:
            self.passed += 1
            print(f"  pass  {name}")
        else:
            self.fail(name, why)

    def fail(self, name, why):
        self.failed.append(name)
        print(f"  FAIL  {name}: {why}")

    def shot(self, name):
        path = os.path.join(self.out, f"{name}.png")
        vita("screenshot", "--system", path, check=False)


def press_to_row(h, log, item, limit=20):
    """START, then ↓ until the menu is on `item` (such as "Export"), read
    from the app's state line rather than counted, since the Start menu's
    rows change with what's installed and running. True when it got there."""
    h.press("start")
    for _ in range(limit):
        state = log.next_state(1)
        if state.get("menu", "").startswith(f"{item}:"):
            return True
        h.press("down")
    log.next_state(1)
    return False


def start_app():
    """Quits the app if it runs and starts it. Without the pause, a launch that
    follows a quit can leave the app running behind the home screen."""
    vita("cmd", f"quit {TITLE}", check=False)
    time.sleep(3)
    vita("launch", TITLE)


def bring_to_front(h, log):
    """Presses ↑ until the app logs it, launching it again when it doesn't,
    since an app behind the home screen gets no presses. ↑ is harmless on the
    map's top-left tile and on the home screen."""
    for _ in range(3):
        h.press("up")
        try:
            state = log.next_state(1, timeout=6)
            h.sent = int(state.get("inputs", "0"))
            return
        except AssertionError:
            vita("launch", TITLE)
            time.sleep(3)
    raise SystemExit("VitDirStat never came to the front; check the Vita's screen")


def relaunch(h, log):
    """Quits and starts the app again; inputs count from zero after."""
    log.expect_launch()
    start_app()
    h.sent = 0
    if not log.wait_for(r"frontend up", 60) or not log.wait_for(r"loaded .*cache-ux0|ux0: scan done", 600):
        raise SystemExit("the app didn't come back after a relaunch")
    time.sleep(2)
    bring_to_front(h, log)


def data_listing():
    """Every file under the app's data folder, as `vita ls` lines."""
    out = vita("ls", "ux0:data/VitDirStat", check=False) + "\n" + vita("ls", REPORTS, check=False)
    return [l for l in out.splitlines() if l.strip() and not l.startswith("vita:")]


def spam_section(s, h, log, seed):
    """Hundreds of presses from a seed: human-paced runs, fast bursts that
    land several inputs in one frame, and two senders at once so commands
    overlap. No input may be lost or doubled, the app must keep answering,
    and nothing may be left half-written."""
    import threading
    print("input spam")
    rng = random.Random(seed ^ 0x5EED)
    buttons = ["up", "down", "left", "right", "cross", "circle", "triangle", "square", "select", "start", "l", "r"]
    before = data_listing()

    def burst(seq, hold, gap):
        chain = ";".join(f"press {b};wait {hold}ms;release {b};wait {gap}ms" for b in seq)
        vita("cmd", chain)

    # h.press counts its own inputs; bursts are added to h.sent by hand.
    for _ in range(60):
        h.press(rng.choice(buttons))
    for _ in range(25):
        seq = [rng.choice(buttons) for _ in range(rng.randint(2, 6))]
        burst(seq, rng.randint(35, 60), rng.randint(30, 50))
        h.sent += len(seq)
    lock = threading.Lock()
    counter = [0]

    # The two senders use separate buttons: the same button held by both
    # at once is one press to the Vita, which would read as a lost input.
    def sender(seed2, own):
        r = random.Random(seed2)
        for _ in range(10):
            seq = [r.choice(own) for _ in range(r.randint(2, 4))]
            burst(seq, r.randint(35, 60), r.randint(30, 50))
            with lock:
                counter[0] += len(seq)

    halves = (["up", "down", "left", "right", "cross", "select"], ["circle", "triangle", "square", "l", "r", "start"])
    threads = [threading.Thread(target=sender, args=(seed + i, halves[i])) for i in (0, 1)]
    for t in threads:
        t.start()
    for t in threads:
        t.join()
    h.sent += counter[0]

    # Two senders can interleave their presses, so two buttons may be down
    # at once; each still counts once. Wait for the app to catch up.
    deadline = time.monotonic() + 30
    acted = dropped = None
    while time.monotonic() < deadline:
        lines = log.lines()
        ui = [l for l in lines if "] ui: " in l]
        dropped = sum(1 for l in lines if "dropped an input" in l)
        acted = int(dict(FIELD.findall(ui[-1].split("] ui: ", 1)[1])).get("inputs", "0")) if ui else 0
        if acted + dropped >= h.sent:
            break
        time.sleep(1)
    lines = log.lines()
    s.check("no input was lost or doubled", acted + dropped == h.sent, f"acted on {acted}, dropped {dropped} as stale, sent {h.sent}")
    s.check("nothing panicked", not any("panic" in l for l in lines), "a panic is in the log")
    h.press("circle")
    s.check("the app still answers", log.next_state(1) is not None)
    leftovers = [l for l in data_listing() if l.rstrip().endswith((".tmp", ".bak"))]
    s.check("no half-written files are left", not leftovers, "; ".join(leftovers))
    new = [l for l in data_listing() if l not in before and not re.search(r"(log(\.1)?\.txt|\.md|\.csv|cache-\w+\.bin)$", l.rstrip())]
    s.check("spam created nothing unexpected", not new, "; ".join(new))
    relaunch(h, log)
    lines = log.lines()
    s.check("every cache still loads after the spam", not any("ignoring" in l for l in lines), "a cache was ignored")


def crash_section(s, h, log, seed):
    """Kills the app at a random moment while an export writes its 15 MB
    report, then checks the next launch: recovery runs, no partial report
    sits under its real name, and no .tmp or .bak is left behind."""
    print("crash during export")
    rng = random.Random(seed ^ 0xC4A5)
    for round_ in range(4):
        if not press_to_row(h, log, "Export"):
            s.fail(f"round {round_ + 1}: the menu has Export report", "not found")
            return
        h.press("cross")
        time.sleep(rng.uniform(0.2, 6.0))
        log.expect_launch()
        vita("cmd", f"quit {TITLE}", check=False)
        time.sleep(3)
        vita("launch", TITLE)
        h.sent = 0
        if not log.wait_for(r"frontend up", 60):
            s.fail(f"round {round_ + 1}: the app comes back after the kill", "no frontend up")
            return
        log.wait_for(r"loaded .*cache-ux0|ux0: scan done", 600)
        bring_to_front(h, log)
        listing = vita("ls", REPORTS, check=False)
        stray = [l for l in listing.splitlines() if l.rstrip().endswith((".tmp", ".bak"))]
        s.check(f"round {round_ + 1}: nothing half-written is left", not stray, "; ".join(stray))
        names = re.findall(r"(\d{4}-\d{2}-\d{2}\.(?:md|csv))", listing)
        for name in sorted(set(names)):
            local = os.path.join(log.dir, name)
            vita("get", f"{REPORTS}/{name}", local)
            with open(local, encoding="utf-8", errors="replace") as f:
                text = f.read()
            if name.endswith(".md"):
                ok = text.startswith("# VitDirStat report") and text.endswith("\n")
            else:
                rows = text.split("\n")
                ok = text.endswith("\n") and rows[0] == "path,size,category,subtype,owner"
            s.check(f"round {round_ + 1}: {name} is complete", ok, "the file is cut short")
        if not log.wait_for(r"loaded .*cache-ux0", 60):
            s.fail(f"round {round_ + 1}: the caches still load", "ux0's cache didn't load")
        time.sleep(2)


def vita_ftp():
    """The vita tool's own FTP connection, for many files in one session,
    with a timeout so a reply that never comes fails instead of hanging."""
    from importlib.machinery import SourceFileLoader
    tool = SourceFileLoader("vita_tool", VITA).load_module()
    conn = tool.ftp()
    conn.sock.settimeout(20)
    return conn, tool.remote


MANY = 600


def remove_stress():
    """Removes the stress folder this suite uploaded, and nothing else:
    only the names it created."""
    conn, remote = vita_ftp()
    base = remote(STRESS)
    names = [f"{base}/many/f{i:04}.bin" for i in range(MANY)] + [f"{base}/few/big{i}.bin" for i in range(3)]
    try:
        for name in names:
            try:
                conn.delete(name)
            except Exception:
                pass
        for d in (f"{base}/many", f"{base}/few", base):
            try:
                conn.rmd(d)
            except Exception:
                pass
    finally:
        try:
            conn.quit()
        except Exception:
            pass


def stress_section(s, h, log):
    """A folder of 600 tiny files beside one of three large files, on uma0,
    which rescans in moments. Opening each must stay within the lag limit.
    The folder is removed afterwards; it's the only thing this suite deletes."""
    import io
    print("stress loading")
    conn, remote = vita_ftp()
    base = remote(STRESS)
    try:
        for d in (base, f"{base}/many", f"{base}/few"):
            try:
                conn.mkd(d)
            except Exception:
                pass
        for i in range(MANY):
            conn.storbinary(f"STOR {base}/many/f{i:04}.bin", io.BytesIO(b"x" * 512))
        for i in range(3):
            conn.storbinary(f"STOR {base}/few/big{i}.bin", io.BytesIO(bytes(8 << 20)))
    except Exception as e:
        s.fail("the stress folder uploads", f"{type(e).__name__}: {e}")
        remove_stress()
        return
    finally:
        try:
            conn.quit()
        except Exception:
            pass
    relaunch(h, log)
    s.step("R opens uma0", lambda: h.press("r"), tab="uma0")
    s.step("START, →↓, × rescans it", lambda: [h.press("start"), h.press("right"), h.press("down"), h.press("cross")], menu="closed")
    if not log.wait_for(r"uma0: scan done", 120):
        s.fail("uma0 rescans with the stress folder", "no scan done")
        return
    time.sleep(2)
    try:
        stress_steps(s, h, log)
    finally:
        remove_stress()
    relaunch(h, log)
    s.step("R opens uma0", lambda: h.press("r"), tab="uma0")
    s.step("a rescan drops the removed folder", lambda: [h.press("start"), h.press("right"), h.press("down"), h.press("cross")], menu="closed")
    log.wait_for(r"uma0: scan done", 120)
    s.step("L comes back to ux0", lambda: h.press("l"), tab="ux0")


def stress_steps(s, h, log):
    """Opens each stress folder and its Largest list; only frames from here
    on count against the slow-frame check."""
    started = len(log.lines())
    for _ in range(4):
        if s.state.get("selected", "").endswith("VitDirStat-stress"):
            break
        s.step("→ looks for the stress folder", lambda: h.press("right"), tab="uma0")
    s.step("× opens the stress folder", lambda: h.press("cross"), view="uma0:VitDirStat-stress")
    for _ in range(2):
        child = s.state.get("selected", "")
        s.step(f"× opens {child.rsplit('/', 1)[-1]}", lambda: h.press("cross"), view=child)
        s.shot(f"stress-{child.rsplit('/', 1)[-1]}")
        s.step("△ lists it in Largest", lambda: h.press("triangle"), mode="Largest")
        s.step("△ △ back to its map", lambda: [h.press("triangle"), h.press("triangle")], mode="Map")
        s.step("○ goes back up", lambda: h.press("circle"), view="uma0:VitDirStat-stress")
        s.step("→ moves to the other folder", lambda: h.press("right"), view="uma0:VitDirStat-stress")
    slow = [l[:120] for l in log.lines()[started:] if "slow frame" in l]
    s.check("no slow frames while loading", not slow, "; ".join(slow[:3]))


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--seed", type=int, default=random.randrange(1 << 30))
    ap.add_argument("--skip-install", action="store_true", help="test the build already on the Vita")
    ap.add_argument("--vpk", default=VPK)
    ap.add_argument("--out", default=os.path.join(tempfile.gettempdir(), "vitdirstat-e2e"))
    ap.add_argument("--usb", action="store_true", help="run the USB mode suite (test/e2e_usb.py) against a usb-stub build")
    # Off by default: it uploads a folder to uma0 and deletes it afterwards, and
    # deletes on the Vita need Liam's OK.
    ap.add_argument("--stress", action="store_true", help="also run the stress section, which uploads and then deletes uma0:VitDirStat-stress")
    args = ap.parse_args()
    if args.usb:
        import e2e_usb
        sys.exit(e2e_usb.main(args))
    os.makedirs(args.out, exist_ok=True)
    print(f"seed {args.seed}; screens in {args.out}")

    # "dry": file operations only log their writes, so no press changes the card.
    # The flag goes back to how it was found when the run ends, however it ends.
    traceflag.protect()
    traceflag.set_to("dry\n")
    vita("cmd", f"quit {TITLE}", check=False)
    if not args.skip_install:
        vita("install", args.vpk)
    log = Log()
    log.expect_launch()
    start_app()
    if not log.wait_for(r"frontend up", 60):
        raise SystemExit("the app didn't come up; see " + LOG)
    if not log.wait_for(r"loaded .*cache-ux0|ux0: scan done", 600):
        raise SystemExit("ux0 never finished loading or scanning")
    time.sleep(2)

    h = Human(args.seed)
    bring_to_front(h, log)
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
    s.step("△ △ goes on to Marked and back to the map", lambda: [h.press("triangle"), h.press("triangle")], mode="Map")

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
    s.step("START, →, → points the Device row at the next device",
           lambda: [h.press("start"), h.press("right"), h.press("right")], menu=lambda v: v.startswith("Device:") and v != "Device:ux0")
    s.step("× switches to it", lambda: h.press("cross"), menu="closed", tab=lambda v: v != "ux0")
    s.step("START opens the menu", lambda: h.press("start"), menu=lambda v: v != "closed")
    for _ in range(20):
        if s.state.get("menu", "").startswith("Export:"):
            break
        s.step("↓ toward Export report", lambda: h.press("down"), menu=lambda v: v != "closed")
    s.step("× on Export report starts an export", lambda: h.press("cross"), menu="closed")
    # The export runs on its own thread, so its toast comes frames later.
    # Later sections must not start while it writes: its files would show
    # up as changes, and its thread competes for the CPU. The 15 MB CSV
    # takes several seconds on the Vita; 180 s leaves room for a busy card.
    finished = log.wait_for(r"exported .*\.md and \.csv|can't export|export refused", 180)
    why = [l for l in log.lines() if re.search(r"export (started|refused)|can't export", l)]
    s.check("the export finishes", finished and not any("refused" in l or "can't" in l for l in why), "; ".join(why[-3:]) or f"no export line; toast={s.state.get('toast')!r}")
    s.shot("export-toast")
    s.step("START, →, ← to ux0, × switches back",
           lambda: [h.press("start"), h.press("right"), h.press("left"), h.press("cross")], tab="ux0", menu="closed")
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
    s.step("△ △ goes back to the map", lambda: [h.press("triangle"), h.press("triangle")], mode="Map")

    print("marking")
    s.step("△ △ opens the empty Marked view", lambda: [h.press("triangle"), h.press("triangle")], mode="Marked", marked="0", selected="")
    s.shot("marked-empty")
    s.step("△ goes back to the map", lambda: h.press("triangle"), mode="Map")
    # Locked and uninstall-only items refuse a mark, so try tiles until one
    # takes it.
    for _ in range(8):
        s.step("□ tries to mark the selection", lambda: h.press("square"), mode="Map")
        if s.state.get("marked") == "1" or s.state.get("details"):
            break
        s.step("→ moves on", lambda: h.press("right"), mode="Map")
    if s.state.get("details"):
        s.step("○ closes the lock details", lambda: h.press("circle"), details="")
    if s.state.get("marked") == "1":
        path = s.state["selected"]
        s.shot("marked-tile")
        s.step("△ △ lists it in Marked", lambda: [h.press("triangle"), h.press("triangle")], mode="Marked", selected=path)
        s.step("↓ reaches the Delete row", lambda: h.press("down"), mode="Marked", selected="")
        s.shot("marked-list")
        s.step("↑ and □ unmark it", lambda: [h.press("up"), h.press("square")], marked="0")
        s.step("○ goes back to the map", lambda: h.press("circle"), mode="Map")
    else:
        s.fail("□ marks an item", "none of the first tiles could be marked")

    import e2e_viewers
    e2e_viewers.section(s, h, log)
    import e2e_archives
    e2e_archives.section(s, h, log)
    from e2e_fileops import fileops_section
    fileops_section(s, h, log, args.seed)
    import e2e_ftp
    e2e_ftp.section(s, h, log)
    spam_section(s, h, log, args.seed)
    crash_section(s, h, log, args.seed)
    if args.stress:
        stress_section(s, h, log)

    listing = vita("ls", REPORTS, check=False)
    today = re.findall(r"(\d{4}-\d{2}-\d{2})\.md", listing)
    if today and f"{today[-1]}.csv" in listing:
        s.passed += 1
        print(f"  pass  the report files exist ({today[-1]}.md and .csv)")
    else:
        s.fail("the report files exist", listing or "no listing")

    print(f"\nlongest input lag {s.max_lag} ms")
    print(f"{s.passed} passed, {len(s.failed)} failed (seed {args.seed})")
    for name in s.failed:
        print(f"  failed: {name}")
    sys.exit(1 if s.failed else 0)


if __name__ == "__main__":
    main()
