#!/usr/bin/env python3
"""USB mode on a real PS Vita, against the stub backend.

Build the VPK with the stub first:

    cargo vita build vpk --release -p vitdirstat --features usb-stub

The stub loads no kernel module, never touches Sony's USB driver and
unmounts nothing. It shows the real steps and failures, and its starts
cycle through the outcomes in a fixed order from each launch: the first
start connects, the second fails at the module, the third at the unmount,
the fourth finds no computer, and the fifth connects again.

The suite drives the app with human timing, as test/e2e.py does, and checks
the popup's heading and line, background running, the footer item, the
blocked Start menu actions and the stop confirm. Every press must be
handled within 250 ms, with no ghost or lost inputs.

Usage: python3 test/e2e.py --usb [--seed N] [--skip-install] [--vpk PATH]
"""

import atexit
import os
import re
import time

import traceflag
from e2e import LOG, TITLE, Human, Log, Suite, bring_to_front, press_to_row, relaunch, start_app, vita
from e2e_usb_real import release_buttons

CONNECTED = "USB connected!"
# A stub build says on the menu row and in the popup that nothing reaches
# a computer (usb/stub.rs NOTE).
NOTE = "In this test build, the computer won't see the card."
CONNECTING = "USB connecting…"
FAILED = "USB mode didn't start"
# The popup's step lines, in order; the first two show only when they apply.
STEPS = [
    "Stopping scan…",
    "Closing Tailnet…",
    "Loading kernel module…",
    "Stopping MTP driver…",
    "Unmounting ux0…",
    "Waiting for the computer…",
]


def usb_lines(log):
    """The popup's changes since launch, as logged: `heading | line` or `off`."""
    return [l.split("] usb: ", 1)[1] for l in log.lines() if "] usb: " in l and ("|" in l or l.endswith("usb: off"))]


def wait_usb(log, pattern, timeout):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if any(re.search(pattern, l) for l in usb_lines(log)[-3:]):
            return True
        time.sleep(0.5)
    return False


def open_row(h, log, item):
    """START, then ↓ to the row named `item`, found from the state lines
    rather than counted, since the menu's rows change with what's installed
    and running. press_to_row reads each press's line; the step around this
    reads them again, so every press still gets its lag and ghost checks."""
    seen = log.seen
    # A missing row fails the step on its `menu=` check.
    press_to_row(h, log, item)
    log.seen = seen


def run(s, h, log):
    print("menu row")
    s.step("START, down to the USB row", lambda: open_row(h, log, "Usb"), menu="Usb:ux0", usb="off", usbnote=NOTE)
    s.shot("usb-menu")
    s.step("○ backs out without starting", lambda: h.press("circle"), menu="closed", usb="off", usbpanel="none")

    print("a start that connects")
    seen_before = len(usb_lines(log))
    s.step("START, USB row, × starts USB mode", lambda: [open_row(h, log, "Usb"), h.press("cross")],
           menu="closed", usbpanel="popup", usbheading=CONNECTING, usbnote=NOTE)
    time.sleep(0.5)
    s.shot("usb-connecting")
    s.check("the popup connects", wait_usb(log, re.escape(CONNECTED), 30), "no 'USB connected!' in the log")
    seq = [l.split(" | ", 1) for l in usb_lines(log)[seen_before:]]
    lines = [line for heading, line in seq if heading == CONNECTING and line]
    s.check("each step's line replaces the last, in order", lines == [x for x in STEPS if x in lines] and lines[-3:] == STEPS[-3:],
            f"lines were {lines}")
    s.check("the heading stays on connecting until the end",
            all(head == CONNECTING for head, _ in seq[:-1]) and seq[-1] == [CONNECTED, ""], f"saw {seq}")
    s.step("the popup reads connected", lambda: h.press("up"), usb="connected", usbpanel="popup",
           usbheading=CONNECTED, usbline="", usbnote=NOTE)
    s.shot("usb-connected")
    s.step("× closes the popup and the mode keeps running", lambda: h.press("cross"),
           usbpanel="none", usb="connected", usbfooter=lambda v: v not in ("none", None))
    s.shot("usb-footer")

    print("the map stays browsable")
    s.step("→ moves on the map", lambda: h.press("right"), usb="connected", mode="Map")
    s.step("← and → again, changing its mind", lambda: [h.press("left"), h.press("right")], usb="connected")
    s.step("△ opens Largest from memory", lambda: h.press("triangle"), mode="Largest", usb="connected")
    s.step("△ △ back to the map", lambda: [h.press("triangle"), h.press("triangle")], mode="Map")

    print("blocked actions")
    s.step("START, down to Export report", lambda: open_row(h, log, "Export"), menu="Export:ux0")
    s.shot("usb-menu-blocked")
    # A blocked row stays in the open menu, greyed with its note, and × on
    # it repeats the note as a toast.
    s.step("× on Export says ux0 is on USB", lambda: h.press("cross"), menu="Export:ux0", toast="ux0 is connected over USB.")
    s.shot("usb-blocked-toast")
    s.step("↑, × on Rescan says the same", lambda: [h.press("up"), h.press("cross")],
           menu="Rescan:ux0", toast="ux0 is connected over USB.")
    s.step("○ closes the menu", lambda: h.press("circle"), menu="closed", usb="connected")
    time.sleep(4.5)

    print("footer item")
    footer = s.state.get("usbfooter", "none")
    if footer != "none":
        x, y = (int(v) for v in footer.split(","))
        s.step("tapping USB ux0 in the footer reopens the popup", lambda: h.tap(x, y), usbpanel="popup", usbheading=CONNECTED)
        s.step("○ closes it again", lambda: h.press("circle"), usbpanel="none", usb="connected")
        s.step("tapping it again opens it", lambda: h.tap(x, y), usbpanel="popup")
        s.step("tapping outside the popup closes it", lambda: h.tap(120, 120), usbpanel="none", usb="connected")
    else:
        s.fail("the footer shows USB ux0", "no footer item")

    print("stop confirm")
    s.step("START, the USB row shows Stop USB mode", lambda: open_row(h, log, "Usb"), menu="Usb:ux0")
    s.step("× asks before stopping", lambda: h.press("cross"), usbpanel="stop", menu="closed")
    s.shot("usb-stop-confirm")
    s.step("○ keeps it running", lambda: h.press("circle"), usbpanel="none", usb="connected")
    s.step("START, USB row, × asks again", lambda: [open_row(h, log, "Usb"), h.press("cross")], usbpanel="stop")
    s.step("× stops it", lambda: h.press("cross"), usbpanel="none")
    s.check("the mode stops and the device comes back", wait_usb(log, r"^off$", 15), "no 'usb: off' in the log")
    s.check("the stop toast went up", log.wait_for(r"usb: Stopped", 5), "no stop in the log")
    s.step("the footer item is gone", lambda: h.press("up"), usb="off", usbfooter="none")
    s.shot("usb-stopped")

    failures = [
        ("the module", "The USB module is missing, so reinstall VitDirStat.", 15, "cross"),
        ("the unmount", "Another app has a file open.", 15, "circle"),
        ("no computer", "No computer answered, so check the cable.", 60, "tap"),
    ]
    for name, reason, timeout, close in failures:
        print(f"a start that fails at {name}")
        s.step("START, USB row, × starts USB mode", lambda: [open_row(h, log, "Usb"), h.press("cross")], usbpanel="popup", usbheading=CONNECTING)
        s.check(f"it fails with '{reason}'", wait_usb(log, re.escape(f"{FAILED} | {reason}"), timeout), f"last lines {usb_lines(log)[-3:]}")
        s.step("the popup shows the reason", lambda: h.press("up"), usb="failed", usbheading=FAILED, usbline=reason, usbnote=NOTE, usbfooter="none")
        s.shot("usb-failed-" + name.replace(" ", "-"))
        if close == "tap":
            s.step("tapping outside closes it", lambda: h.tap(120, 120), usbpanel="none", usb="off")
        else:
            s.step(f"{'×' if close == 'cross' else '○'} closes it", lambda: h.press(close), usbpanel="none", usb="off")
        s.step("the menu offers Start USB mode again", lambda: open_row(h, log, "Usb"), menu="Usb:ux0")
        s.step("○ closes the menu", lambda: h.press("circle"), menu="closed")

    print("background start")
    s.step("START, USB row, × starts USB mode again", lambda: [open_row(h, log, "Usb"), h.press("cross")], usbpanel="popup")
    # The stub's steps take about 2.4 s, so a human × can land either side
    # of the connect; either way the mode carries on behind the closed popup.
    s.step("× right away leaves it running in the background", lambda: h.press("cross"),
           usbpanel="none", usb=lambda v: v in ("connecting", "connected"), usbfooter=lambda v: v != "none")
    s.shot("usb-footer-starting")
    s.check("it connects in the background", wait_usb(log, re.escape(CONNECTED), 30), "no 'USB connected!'")
    s.step("the footer reads USB ux0 once connected", lambda: h.press("left"), usb="connected", usbpanel="none")
    s.step("START, USB row, ×, × stops it", lambda: [open_row(h, log, "Usb"), h.press("cross"), h.press("cross")], usbpanel="none")
    s.check("it stops", wait_usb(log, r"^off$", 15), "no 'usb: off'")

    # A fresh launch starts the stub's outcomes over, so the next start connects.
    relaunch(h, log)

    print("stopping a scan first")
    s.step("START, down to Rescan, × rescans ux0", lambda: [open_row(h, log, "Rescan"), h.press("cross")], menu="closed", toast="")
    seen_before = len(usb_lines(log))
    s.step("START, USB row, × starts USB mode mid-scan", lambda: [open_row(h, log, "Usb"), h.press("cross")], usbpanel="popup")
    wait_usb(log, re.escape(CONNECTED) + "|" + re.escape(FAILED), 30)
    since = usb_lines(log)[seen_before:]
    s.check("the first line is Stopping scan…", since[:1] == [f"{CONNECTING} | Stopping scan…"], f"saw {since}")
    s.check("the scan stops for USB mode", log.wait_for(r"ux0: scan stopped for USB mode", 15), "no 'scan stopped' line")
    s.check("then it connects", wait_usb(log, re.escape(CONNECTED), 30), "no 'USB connected!'")
    s.step("× closes the popup", lambda: h.press("cross"), usbpanel="none")
    s.step("START, USB row, ×, × stops it", lambda: [open_row(h, log, "Usb"), h.press("cross"), h.press("cross")], usbpanel="none")
    s.check("it stops", wait_usb(log, r"^off$", 15), "no 'usb: off'")
    # The stopped scan was never saved, so a relaunch brings back the full
    # cache without a long rescan.
    s.check("the stopped scan left the cache alone", not log.wait_for(r"saved .*cache-ux0", 1), "a partial scan was saved")
    relaunch(h, log)
    s.check("ux0's cache loads whole after the stopped scan", log.wait_for(r"loaded .*cache-ux0", 5), "no 'loaded cache-ux0'")

    lines = log.lines()
    s.check("the stub loaded no module and touched no driver",
            not any(re.search(r"usb: (load|unload|unmount|mount|expose|stop USB storage|stop MTP|start MTP|close)", l) for l in lines),
            "a real backend line is in the log")
    s.check("the log says the stub ran", any("stub backend" in l for l in lines), "no 'stub backend' at startup")
    s.check("nothing panicked", not any("panic" in l for l in lines), "a panic is in the log")


def main(args):
    os.makedirs(args.out, exist_ok=True)
    print(f"USB suite, seed {args.seed}; screens in {args.out}")
    # "dry", as in the main suite; the flag goes back to how it was found
    # when the run ends, however it ends.
    traceflag.protect()
    # protect() turns SIGTERM into an exit, so this runs on a stop too: a
    # suite cut off mid-press or mid-screenshot leaves no button held.
    atexit.register(release_buttons)
    traceflag.set_to("dry\n")
    vita("cmd", f"quit {TITLE}", check=False)
    if not args.skip_install:
        vita("install", args.vpk)
    log = Log()
    log.expect_launch()
    start_app()
    if not log.wait_for(r"frontend up", 60) or not log.wait_for(r"loaded .*cache-ux0|ux0: scan done", 600):
        raise SystemExit("the app didn't come up; see " + LOG)
    if not log.wait_for(r"usb: real firmware .*supported, stub backend", 5):
        raise SystemExit("this build hides USB mode or isn't a usb-stub build; check the log's 'usb:' line")
    time.sleep(2)
    h = Human(args.seed)
    bring_to_front(h, log)
    s = Suite(h, log, args.out)
    run(s, h, log)
    print(f"\nlongest input lag {s.max_lag} ms")
    print(f"{s.passed} passed, {len(s.failed)} failed (seed {args.seed})")
    for name in s.failed:
        print(f"  failed: {name}")
    return 1 if s.failed else 0


