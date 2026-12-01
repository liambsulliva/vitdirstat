#!/usr/bin/env python3
"""USB mode on a real PS Vita with the real kernel module. Run only with
Liam's OK: it loads vdsusb, unmounts ux0 and hands the card to a computer.
The runbook is in kmod/README.md.

Each stage is its own flag, and stages run in this order:

  --probe    the usb-probe build: load the module, log the mount table and
             its decision, unload it. Nothing is unmounted.
  --start    a real start with the cable in; the computer sees the card,
             Liam ejects it, the script stops USB mode.
  --unplug   as --start, but Liam pulls the cable instead of a stop.
  --suspend  as --start, but Liam puts the Vita to sleep and wakes it.
  --quit     as --start, but the script quits the app mid-session, so the
             module's exit handler has to give ux0 back.

Every stage lists ux0: and uma0: before and after, checks the log for each
step and its undo, takes screenshots, and stops at the first surprise,
leaving ux0 mounted where it can.

Liam's steps by hand are questions. On a terminal they're asked there;
otherwise the script waits for a file `<confirm-dir>/<key>.yes` (or `.no`),
which whoever relays Liam's answer creates.

Usage: python3 test/e2e_usb_real.py --i-have-liams-ok [--probe] [--start]
         [--unplug] [--suspend] [--quit] [--vpk PATH] [--probe-vpk PATH]
         [--skip-install] [--out DIR] [--confirm-dir DIR]
"""

import argparse
import os
import re
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

STAGES = ["probe", "start", "unplug", "suspend", "quit"]
DEVICE = "ux0"
LISTED = ["ux0:", "uma0:"]
# What a computer adds to a FAT or exFAT card it mounts. Listed, not a surprise.
COMPUTER_LEFTOVERS = re.compile(r"^(\.fseventsd|\.Spotlight-V100|\.Trashes|\.TemporaryItems|\._.*|System Volume Information|\$RECYCLE\.BIN)$")
MOUNT_WAIT = 90
OK = "0x00000000"

# The log lines each stage expects, in order, as (anchor, pattern). The
# anchor is the format string's text as it stands in the Rust source, so a
# host test catches a log line that changed; the pattern matches the line.
L = {
    "start": ("usb: start on {device}", rf"usb: start on {DEVICE}$"),
    "lock": ("usb: lock the PS button and menus: ", rf"usb: lock the PS button and menus: {OK}"),
    "apps": ("usb: close other apps: ", r"usb: close other apps: "),
    "load": ("usb: load {MODULE_PATH}: ", r"usb: (load \S+: 0x[0-9a-f]{8}|vdsusb is still loaded from an earlier session)"),
    "bridge": ("usb: load the bridge {BRIDGE_PATH}: ", r"usb: load the bridge \S+: 0x[0-9a-f]{8} \(start 0x0\), ready true$"),
    "module": ("usb: the loaded {MODULE_NAME}: ", r"usb: the loaded vdsusb: Matches "),
    "begin": ("usb: begin the module's session: ", rf"usb: begin the module's session: {OK}"),
    "table": ("usb: mount {:#x} {} on ", r"usb: mount 0x[0-9a-f]+ \S*:? on "),
    "card": ("usb: {device} is on {block}", rf"usb: {DEVICE} is on sdstor0:\S+$"),
    "mtp_off": ("usb: stop MTP: ", r"usb: stop MTP: "),
    "unmount": ("usb: unmount {device}: ", rf"usb: unmount {DEVICE}: {OK}"),
    "expose": ("usb: expose {device} as {card}: ", rf"usb: expose {DEVICE} as sdstor0:\S+: info {OK}, path {OK}, start {OK}"),
    "connected": ("format!(\"{} | {}\", v.heading(), v.line())", r"usb: USB connected! \| $"),
    "vstor_off": ("usb: stop USB storage: ", r"usb: stop USB storage: "),
    "remount": ("usb: mount {device}: ", rf"usb: mount {DEVICE}: {OK}"),
    "mtp_on": ("usb: start MTP: ", r"usb: start MTP: "),
    "end": ("usb: end the module's session: ", r"usb: end the module's session: "),
    "unlock": ("usb: unlock the PS button and menus: ", r"usb: unlock the PS button and menus: "),
    "over": ("usb: session over: ", r"usb: session over: "),
    "slept": ("usb: the module took the card back for a suspend", r"usb: the module took the card back for a suspend"),
    "probe_line": ("The probe found the card, and the log has the details.", r"usb: USB mode didn't start \| The probe found the card, and the log has the details\."),
}
ENDINGS = {
    "start": r"usb: Stopped \{ device: \"ux0\" \}",
    "unplug": r"usb: Unplugged \{ device: \"ux0\" \}",
    "suspend": r"usb: Slept \{ device: \"ux0\" \}",
}
SETUP = ["start", "lock", "apps", "load", "bridge", "module", "begin", "table", "card", "mtp_off", "unmount", "expose"]
UNDO = ["vstor_off", "remount", "mtp_on", "end", "unlock", "over"]
# The popup's line comes from the frame loop and "session over" from the
# session thread, so neither is held to an order against the other.
PROBE = ["start", "load", "bridge", "module", "begin", "table", "card", "end"]
# A probe must load vdsusb itself, after the app's launch: with a copy left
# loaded from earlier, the bridge's imports would resolve either way and the
# probe couldn't tell a fixed build from a broken one.
REUSED = r"usb: vdsusb is still loaded from an earlier session"
# Lines a probe must never log: it changes nothing.
PROBE_NEVER = [r"usb: unmount ", r"usb: expose ", r"usb: stop MTP", r"usb: lock the PS", r"usb: close other apps"]


# Every button a suite or `vita screenshot --system` presses, PS first.
BUTTONS = ["ps", "start", "select", "cross", "circle", "square", "triangle", "up", "down", "left", "right", "l", "r"]


def release_buttons():
    """Lets go of every synthetic button. A suite stopped in the middle of a
    press, or of the screenshot combo that holds PS, could otherwise leave
    one held, and a held PS makes the real PS button do nothing."""
    import e2e

    e2e.vita("cmd", "; ".join(f"release {b}" for b in BUTTONS), check=False)


class Surprise(Exception):
    """Something the stage didn't expect; the run stops here."""


def expected(stage):
    """The keys of the log lines a stage must show, in order."""
    if stage == "probe":
        return PROBE
    if stage == "suspend":
        return SETUP + ["connected", "slept"] + UNDO
    if stage == "quit":
        # The app dies with its held lines; only what it wrote before the
        # unmount reaches the log.
        return SETUP[: SETUP.index("unmount")]
    return SETUP + ["connected"] + UNDO


def check_sequence(lines, keys):
    """Finds each key's line after the previous one's. Returns the first key
    that is missing, or None."""
    i = 0
    for key in keys:
        pattern = re.compile(L[key][1])
        while i < len(lines) and not pattern.search(lines[i]):
            i += 1
        if i == len(lines):
            return key
        i += 1
    return None


def session_lines(lines):
    """The lines from the last session's start on."""
    start = max((i for i, l in enumerate(lines) if re.search(L["start"][1], l)), default=None)
    return [] if start is None else lines[start:]


def parse_listing(text):
    """`vita ls` output as {name: (is_dir, size)}; dates are left out, since
    a mount or a read can touch them."""
    out = {}
    for line in text.splitlines():
        parts = line.split(None, 8)
        if len(parts) < 9 or line.startswith("vita:"):
            continue
        out[parts[8]] = (parts[0].startswith("d"), parts[4] if not parts[0].startswith("d") else "")
    return out


def diff_listing(before, after):
    """(added by the computer, other changes) between two listings."""
    leftovers, changes = [], []
    for name in sorted(set(before) | set(after)):
        if name not in before:
            (leftovers if COMPUTER_LEFTOVERS.match(name) else changes).append(f"new: {name}")
        elif name not in after:
            changes.append(f"gone: {name}")
        elif before[name] != after[name]:
            changes.append(f"changed: {name} {before[name]} -> {after[name]}")
    return leftovers, changes


class Vita:
    """Everything the stages do on the Vita, so the host tests can stand in."""

    def __init__(self, out, seed=7):
        import e2e

        self.e2e, self.out = e2e, out
        self.human = e2e.Human(seed)
        self.log = e2e.Log()

    def run(self, *args):
        r = subprocess.run([self.e2e.VITA, *args], capture_output=True, text=True)
        return r.returncode, r.stdout

    def listing(self, path):
        code, text = self.run("ls", path)
        return parse_listing(text) if code == 0 else None

    def mounted(self):
        return self.run("ls", "ux0:data/VitDirStat")[0] == 0

    def lines(self):
        try:
            return self.log.lines()
        except SystemExit:
            return None

    def press(self, *buttons):
        for b in buttons:
            self.human.press(b)

    def usb_row_downs(self):
        """↓ presses from the menu's first row to the USB row, read from the
        state line while ux0 is still mounted, so the stop can be pressed
        blind once the log is out of reach. Closes the menu again."""
        self.press("start")
        for downs in range(20):
            if self.log.next_state(1).get("menu", "").startswith("Usb:"):
                self.press("circle")
                self.log.next_state(1)
                return downs
            self.press("down")
        raise Surprise("the Start menu has no USB row")

    def install(self, vpk):
        self.e2e.vita("cmd", f"quit {self.e2e.TITLE}", check=False)
        self.e2e.vita("install", vpk)

    def launch(self):
        self.e2e.start_app()
        self.log.seen = 0
        self.human.sent = 0
        if not self.log.wait_for(r"frontend up", 60):
            raise Surprise("VitDirStat didn't come up")
        time.sleep(2)
        self.e2e.bring_to_front(self.human, self.log)

    def quit_app(self):
        self.e2e.vita("cmd", f"quit {self.e2e.TITLE}", check=False)

    def shot(self, name):
        code, _ = self.run("screenshot", "--system", os.path.join(self.out, f"{name}.png"))
        return code == 0


class Asker:
    """Liam's steps: on a terminal, asked there; otherwise answered with a
    `<key>.yes` or `<key>.no` file in `folder`."""

    def __init__(self, folder, timeout=20 * 60):
        self.folder, self.timeout = folder, timeout

    def __call__(self, key, question):
        print(f"\n>>> LIAM: {question}")
        if sys.stdin.isatty():
            return input("    yes or no? ").strip().lower().startswith("y")
        os.makedirs(self.folder, exist_ok=True)
        yes, no = (os.path.join(self.folder, f"{key}.{a}") for a in ("yes", "no"))
        print(f"    answer with: touch {yes}   (or {no})")
        deadline = time.monotonic() + self.timeout
        while time.monotonic() < deadline:
            for path, answer in ((yes, True), (no, False)):
                if os.path.exists(path):
                    os.remove(path)
                    return answer
            time.sleep(2)
        return False


class Run:
    def __init__(self, vita, ask, real_vpk, probe_vpk, skip_install, wait=MOUNT_WAIT):
        self.vita, self.ask, self.wait = vita, ask, wait
        self.real_vpk, self.probe_vpk, self.skip_install = real_vpk, probe_vpk, skip_install
        self.installed = None
        self.passed = []
        # Seconds between looks at ux0 while waiting for it, and how long a
        # probe gets to report.
        self.poll = 2
        self.probe_wait = 30

    def ok(self, what):
        self.passed.append(what)
        print(f"  pass  {what}")

    def require(self, cond, what, why=""):
        if not cond:
            raise Surprise(f"{what}{': ' + why if why else ''}")
        self.ok(what)

    def listings(self, show=False):
        """ux0: and uma0: at the top level. `show` prints them, so the runbook's
        check after a restart has something to compare with."""
        out = {}
        for path in LISTED:
            got = self.vita.listing(path)
            if got is None and path == "ux0:":
                raise Surprise("ux0: can't be listed")
            out[path] = got or {}
            if show:
                print(f"  before  {path} " + ", ".join(f"{n}{'/' if d else ''}" for n, (d, _) in sorted(out[path].items())))
        return out

    def compare(self, before, after, allow_computer):
        for path in LISTED:
            leftovers, changes = diff_listing(before[path], after[path])
            if leftovers:
                print(f"  note  the computer left {', '.join(leftovers)} on {path}")
                if not allow_computer:
                    changes += leftovers
            self.require(not changes, f"{path} listing unchanged", "; ".join(changes))

    def build(self, kind):
        vpk = self.probe_vpk if kind == "probe" else self.real_vpk
        if self.installed != kind:
            if not self.skip_install:
                self.vita.install(vpk)
            self.installed = kind
        self.vita.launch()
        lines = self.vita.lines() or []
        want = ", probe build" if kind == "probe" else "supported$"
        fw = [l for l in lines if "usb: real firmware" in l]
        self.require(bool(fw) and "hidden" not in fw[-1] and re.search(want, fw[-1]) is not None and "stub" not in fw[-1],
                     f"the {kind} build runs with USB mode shown", fw[-1] if fw else "no firmware line")

    def wait_mounted(self):
        deadline = time.monotonic() + self.wait
        while time.monotonic() < deadline:
            if self.vita.mounted():
                return True
            time.sleep(self.poll)
        return False

    def check_log(self, stage):
        lines = self.vita.lines()
        self.require(lines is not None, "the log reads after the stage")
        since = session_lines(lines)
        missing = check_sequence(since, expected(stage))
        self.require(missing is None, f"the log shows every {stage} step in order", f"missing or out of order: {missing} ({L.get(missing, ('', ''))[1]})")
        if stage in ENDINGS:
            self.require(any(re.search(ENDINGS[stage], l) for l in since), f"the {stage} ending is logged", ENDINGS[stage])
        if any(re.search(r"usb: Stranded", l) for l in since):
            raise Surprise("ux0 is stranded: see the runbook")
        return since

    def start_session(self, stage):
        downs = self.downs = self.vita.usb_row_downs()
        self.vita.shot(f"{stage}-before")
        self.vita.press("start", *["down"] * downs, "cross")
        return downs

    def connected(self, stage):
        good = self.ask(f"{stage}-connected",
                        "Does the Vita show \"USB connected!\" and the computer a disk named \"PS Vita\"? "
                        "Press the PS button once too: VitDirStat must stay on screen.")
        self.require(good, "the computer sees the card and the PS button is locked")
        self.vita.shot(f"{stage}-connected")
        self.require(self.ask(f"{stage}-ejected", "Eject \"PS Vita\" on the computer, then answer yes."), "Liam ejected the card")

    def probe(self):
        print("stage: probe")
        self.build("probe")
        before = self.listings(show=True)
        downs = self.downs = self.vita.usb_row_downs()
        self.vita.press("start", *["down"] * downs, "cross")
        deadline = time.monotonic() + self.probe_wait
        while True:
            since = session_lines(self.vita.lines() or [])
            if any(re.search(L["probe_line"][1], l) for l in since) or time.monotonic() >= deadline:
                break
            time.sleep(2)
        self.vita.shot("probe-done")
        for line in since:
            if re.search(L["table"][1] + "|" + L["card"][1] + "|usb: won't expose", line):
                print(f"  log   {line}")
        self.require(not any(re.search(REUSED, l) for l in since), "the probe loaded vdsusb after the app's launch",
                     "vdsusb was already loaded: restart the Vita (Liam's OK) and run the probe again")
        self.require(check_sequence(since, PROBE) is None, "the probe loaded, read the table, chose a card and unloaded",
                     f"missing: {check_sequence(since, PROBE)}")
        self.require(any(re.search(L["probe_line"][1], l) for l in since), "the popup says the probe found the card")
        bad = [l for l in since if any(re.search(p, l) for p in PROBE_NEVER)]
        self.require(not bad, "the probe changed nothing", "; ".join(bad))
        self.vita.press("cross")
        self.compare(before, self.listings(), allow_computer=False)

    def real(self, stage):
        print(f"stage: {stage}")
        self.build("real")
        before = self.listings(show=True)
        downs = self.start_session(stage)
        self.connected(stage)
        if stage == "start":
            self.vita.press("start", *["down"] * downs, "cross", "cross")
        elif stage == "unplug":
            self.require(self.ask("unplug-pulled", "Pull the USB cable out of the Vita now, then answer yes."), "Liam pulled the cable")
        elif stage == "suspend":
            self.require(self.ask("suspend-woke", "Press the power button once so the Vita sleeps, wait ten seconds, "
                                                  "press it again and unlock the screen. Answer yes once it's awake."),
                         "Liam put the Vita to sleep and woke it")
        elif stage == "quit":
            self.vita.quit_app()
        self.require(self.wait_mounted(), "ux0 is mounted again", f"not within {self.wait} s")
        # Before any relaunch: the log reader starts at the newest launch.
        self.check_log(stage)
        if stage == "quit":
            self.vita.launch()
            self.ok("VitDirStat starts again after the module cleaned up")
        self.vita.shot(f"{stage}-after")
        self.compare(before, self.listings(), allow_computer=True)
        if stage == "unplug":
            self.ask("unplug-replugged", "Plug the USB cable back in for the next stage, then answer yes.")

    def make_safe(self):
        """After a surprise: stop USB mode if ux0 is out, and say what's left."""
        if self.vita.mounted():
            print("  ux0 is mounted.")
            return True
        print("  ux0 isn't mounted; stopping USB mode from the menu.")
        try:
            downs = getattr(self, "downs", None)
            if downs is None:
                print("  The USB row was never found, so USB mode can't be stopped from here. "
                      "Follow \"If ux0 stays unmounted\" in kmod/README.md.")
                return False
            self.vita.press("start", *["down"] * downs, "cross", "cross")
        except SystemExit:
            pass
        if self.wait_mounted():
            print("  ux0 is mounted again.")
            return True
        print("  ux0 is still not mounted. Follow \"If ux0 stays unmounted\" in kmod/README.md.")
        return False

    def go(self, stages):
        try:
            for stage in stages:
                self.probe() if stage == "probe" else self.real(stage)
        except Surprise as s:
            print(f"\nSURPRISE: {s}")
            self.make_safe()
            return 1
        print(f"\n{len(self.passed)} checks passed: {', '.join(stages)}")
        return 0


def parse(argv):
    ap = argparse.ArgumentParser(description="Real USB mode on the Vita. Only with Liam's OK.")
    ap.add_argument("--i-have-liams-ok", action="store_true", dest="ok")
    for s in STAGES:
        ap.add_argument(f"--{s}", action="store_true")
    ap.add_argument("--vpk", default="t5.vpk", help="the real build")
    ap.add_argument("--probe-vpk", default="t5-probe.vpk", help="the usb-probe build")
    ap.add_argument("--skip-install", action="store_true")
    ap.add_argument("--out", default=os.path.join(tempfile.gettempdir(), "vitdirstat-usb-real"))
    ap.add_argument("--confirm-dir", default=os.path.join(tempfile.gettempdir(), "vitdirstat-usb-real-answers"))
    return ap.parse_args(argv)


def main(argv=None, make_vita=None, ask=None):
    args = parse(sys.argv[1:] if argv is None else argv)
    stages = [s for s in STAGES if getattr(args, s)]
    if not args.ok:
        print("Refusing to start: this loads the real kernel module and unmounts ux0. Run it only with Liam's OK, "
              "with --i-have-liams-ok. The runbook is in kmod/README.md.")
        return 2
    if not stages:
        print("Pick at least one stage: " + ", ".join(f"--{s}" for s in STAGES))
        return 2
    os.makedirs(args.out, exist_ok=True)
    vita = (make_vita or Vita)(args.out)
    if make_vita is None:
        import traceflag

        import atexit

        traceflag.protect()
        # Registered after protect(), so it runs first at exit, SIGTERM included.
        atexit.register(release_buttons)
        traceflag.set_to("dry\n")
    run = Run(vita, ask or Asker(args.confirm_dir), args.vpk, args.probe_vpk, args.skip_install)
    print(f"real USB stages: {', '.join(stages)}; screens in {args.out}")
    return run.go(stages)


if __name__ == "__main__":
    sys.exit(main())
