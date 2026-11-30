#!/usr/bin/env python3
"""End-to-end tests of the FTP server and its screens on a real PS Vita.

Drives the Start menu, the FTP dialog, the stop confirm, the footer item
and Settings (changing a value and changing it back, so nothing is saved) with human-timed buttons and touches, and signs in from this
machine with the PIN the app shows. Only reads go over FTP: PWD, CWD,
LIST, NLST, SIZE and RETR. Tailnet mode is checked only up to "the daemon
isn't running", since the Vita's daemon has no local API until Liam
approves the new build; the rest runs against a mock on the host
(`cargo test -p vitdirstat tailnet`). Writes, deletes and renames are tested on the
host (`cargo test -p vitdirstat ftp`), never on the card.

Runs on its own (python3 test/e2e_ftp.py) or as a section of test/e2e.py.

Usage: python3 test/e2e_ftp.py [--seed N] [--skip-install] [--vpk PATH] [--out DIR]
"""

import ftplib
import hashlib
import io
import os
import re
import signal
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import e2e  # noqa: E402
from e2e import vita  # noqa: E402

CACHE = "ux0:data/VitDirStat/cache-ux0.bin"


def address(state):
    m = re.match(r"ftp://([\d.]+):(\d+)$", state.get("ftp", ""))
    return (m.group(1), int(m.group(2))) if m else None


_tool = None


def sign_in(host, port, pin):
    """Signs in through the vita tool's route, which may run through the
    Mac when this machine isn't on the Vita's network."""
    global _tool
    if _tool is None:
        from importlib.machinery import SourceFileLoader
        _tool = SourceFileLoader("vita_tool", e2e.VITA).load_module()
    _tool.route(autolaunch=False)
    ftp = _tool.ProxiedFTP()
    ftp.connect(host, port, timeout=20)
    ftp.login("anyone", pin)
    return ftp


def listing():
    """What the app's data folder holds, to show nothing changed."""
    return sorted(l for l in vita("ls", "ux0:data/VitDirStat", check=False).splitlines() if not re.search(r"log(\.1)?\.txt\s*$", l))


def to_row(s, h, row, name):
    """With the menu open, ↑ until the highlighted row is `row`, one checked
    press at a time. ↑ from the first row wraps to the last."""
    for _ in range(8):
        if s.state.get("menu", "").startswith(row + ":"):
            return True
        s.step(f"↑ looks for {name}", lambda: h.press("up"), menu=lambda v: v != "closed")
    s.fail(f"the menu has {name}", s.state.get("menu"))
    return False


def open_row(s, h, row, name, **expect):
    """START, ↑ to `row`, ×, then checks `expect`."""
    s.step("START opens the menu", lambda: h.press("start"), menu=lambda v: v != "closed")
    if to_row(s, h, row, name):
        s.step(f"× runs {name}", lambda: h.press("cross"), **expect)


def tailnet_section(s, h, log):
    """The Tailnet row on a Vita whose daemon doesn't serve the local API
    (not installed, not running, or a build from before it)."""
    print("Tailnet")
    state = s.state.get("tailnet")
    if state == "absent":
        s.step("START opens the menu", lambda: h.press("start"), menu=lambda v: v != "closed")
        seen = set()
        for _ in range(8):
            seen.add(s.state.get("menu", "").split(":")[0])
            s.step("↑ walks the menu", lambda: h.press("up"))
        s.check("no Tailnet row without the daemon", "Tailnet" not in seen, repr(seen))
        s.step("○ closes the menu", lambda: h.press("circle"), menu="closed")
        return
    s.check("the daemon reads as not running", state == "NotRunning", f"tailnet={state}")
    open_row(s, h, "Tailnet", "Start FTP over Tailnet", menu=lambda v: v.startswith("Tailnet:"), connect="none",
             ftp="off", toast="Open the Tailnet Daemon bubble first.")
    s.shot("tailnet-not-running")
    s.step("○ closes the menu", lambda: h.press("circle"), menu="closed")


def section(s, h, log):
    print("FTP")
    before = listing()
    s.step("START opens the menu", lambda: h.press("start"), menu=lambda v: v != "closed")
    s.step("↑ lands on Settings", lambda: h.press("up"), menu=lambda v: v.startswith("Settings:"))
    to_row(s, h, "Ftp", "Start FTP server")
    s.shot("ftp-menu")
    s.step("○ changes their mind", lambda: h.press("circle"), menu="closed", connect="none", ftp="off")
    open_row(s, h, "Ftp", "Start FTP server", menu="closed", connect="Dialog", via="Wifi",
             ftp=lambda v: v == "pending" or v.startswith("ftp://"))
    # The server starts on its own thread; the dialog fills in when it's up.
    s.check("the server starts", log.wait_for(r"ftp listening on port", 10), "no 'ftp listening' line")
    s.step("△ does nothing in the dialog", lambda: h.press("triangle"), connect="Dialog",
           ftp=lambda v: v.startswith("ftp://"), pin=lambda v: re.fullmatch(r"\d{6}", v or ""))
    s.shot("ftp-dialog")
    state = dict(s.state)
    where, pin = address(state), state.get("pin")
    if not where:
        s.fail("the dialog shows an address", state.get("ftp"))
        return
    host, port = where

    try:
        wrong = "000000" if pin != "000000" else "111111"
        try:
            sign_in(host, port, wrong).quit()
            s.fail("a wrong PIN is refused", "signed in")
        except ftplib.error_perm as e:
            s.check("a wrong PIN is refused", str(e).startswith("530"), str(e))
        ftp = sign_in(host, port, pin)
        s.check("the PIN signs in with any username", True)
        s.check("PWD starts at the root", ftp.pwd() == "/", ftp.pwd())
        roots = ftp.nlst()
        s.check("the root lists the devices", "ux0:" in roots, repr(roots))
        s.check("ur0 is hidden", "ur0:" not in roots, repr(roots))
        ftp.cwd("/ux0:/data/VitDirStat")
        s.check("CWD into a folder", ftp.pwd() == "/ux0:/data/VitDirStat", ftp.pwd())
        lines = []
        ftp.retrlines("LIST", lines.append)
        s.check("LIST shows the app's cache", any(l.endswith("cache-ux0.bin") for l in lines), "\n".join(lines))
        size = ftp.size("cache-ux0.bin")
        local = os.path.join(tempfile.mkdtemp(), "cache.bin")
        vita("get", CACHE, local)
        want = open(local, "rb").read()
        s.check("SIZE matches the file", size == len(want), f"{size} vs {len(want)}")
        got = io.BytesIO()
        started = time.monotonic()
        ftp.retrbinary("RETR cache-ux0.bin", got.write, blocksize=64 * 1024)
        took = time.monotonic() - started
        s.check("RETR streams the whole file", hashlib.sha1(got.getvalue()).digest() == hashlib.sha1(want).digest(),
                f"{len(got.getvalue())} bytes")
        print(f"        {len(want) / max(took, 0.001) / 1024:.0f} KiB/s")
        try:
            ftp.cwd("/ur0:")
            s.fail("CWD into ur0 is refused", "allowed")
        except ftplib.error_perm:
            s.check("CWD into ur0 is refused", True)
    except (OSError, ftplib.Error) as e:
        s.fail("FTP from this machine", f"{type(e).__name__}: {e}")
        ftp = None

    s.step("× closes the dialog and the server keeps running", lambda: h.press("cross"), connect="none", ftp=state["ftp"])
    s.shot("ftp-footer")
    item = s.state.get("ftpitem", "")
    if re.fullmatch(r"\d+,\d+", item):
        x, y = map(int, item.split(","))
        s.step("tapping the footer item reopens the dialog", lambda: h.tap(x, y), connect="Dialog")
        s.step("○ closes it", lambda: h.press("circle"), connect="none", ftp=state["ftp"])
        s.step("tapping it twice opens it, then outside closes it",
               lambda: [h.tap(x, y), h.tap(480, 70)], connect="none", ftp=state["ftp"])
    else:
        s.fail("the footer shows FTP and the address", item)

    open_row(s, h, "Ftp", "Stop FTP server", connect="StopConfirm")
    s.shot("ftp-stop")
    s.step("○ keeps it running", lambda: h.press("circle"), connect="none", ftp=state["ftp"])
    if ftp:
        try:
            ftp.voidcmd("NOOP")
            s.check("the client stays connected", True)
        except (OSError, ftplib.Error) as e:
            s.fail("the client stays connected", str(e))
    s.check("the Vita stays awake while FTP runs", log.wait_for(r"power: .*busy=true", 40), "no busy power line")
    if s.state.get("tailnet") not in (None, "absent"):
        open_row(s, h, "Tailnet", "Start FTP over Tailnet", connect="none", toast="FTP is running on Wi-Fi.")
        s.step("○ closes the menu", lambda: h.press("circle"), menu="closed")
    open_row(s, h, "Ftp", "Stop FTP server", connect="StopConfirm")
    s.step("× stops it", lambda: h.press("cross"), connect="none", ftp="off", toast=lambda v: v.startswith("FTP stopped."))
    s.shot("ftp-stopped")
    if ftp:
        try:
            ftp.voidcmd("NOOP")
            s.fail("the stop disconnects the client", "still answering")
        except (OSError, EOFError, ftplib.Error):
            s.check("the stop disconnects the client", True)
    try:
        sign_in(host, port, pin).quit()
        s.fail("nothing listens after the stop", "signed in")
    except (OSError, ftplib.Error):
        s.check("nothing listens after the stop", True)

    print("Settings")
    open_row(s, h, "Settings", "Settings", settings=lambda v: v != "closed")
    s.shot("settings")
    # Other features' rows come first; walk down to the FTP port by name.
    for _ in range(12):
        if s.state.get("settings", "").startswith("ftp_port:"):
            break
        s.step("↓ looks for FTP port", lambda: h.press("down"), settings=lambda v: v != "closed")
    s.step("→ changes the port", lambda: h.press("right"), settings="ftp_port:2122")
    s.step("← puts it back", lambda: h.press("left"), settings="ftp_port:2121")
    s.step("○ closes Settings", lambda: h.press("circle"), settings="closed", menu="closed")
    tailnet_section(s, h, log)
    s.check("nothing on the card changed", listing() == before, "the app's data folder changed")


def main():
    import argparse
    import random
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--seed", type=int, default=random.randrange(1 << 30))
    ap.add_argument("--skip-install", action="store_true")
    ap.add_argument("--vpk", default=e2e.VPK)
    ap.add_argument("--out", default=os.path.join(tempfile.gettempdir(), "vitdirstat-e2e-ftp"))
    args = ap.parse_args()
    os.makedirs(args.out, exist_ok=True)
    print(f"seed {args.seed}; screens in {args.out}")
    # A `timeout` kill or a closed terminal sends SIGTERM or SIGHUP, which
    # Python doesn't turn into an exception, so the finally below would be
    # skipped and the flag left behind.
    def stop(signum, _frame):
        raise SystemExit(128 + signum)
    for sig in (signal.SIGTERM, signal.SIGHUP):
        signal.signal(sig, stop)
    found = flag_as_found()
    flag = os.path.join(tempfile.mkdtemp(), "trace")
    open(flag, "w").close()
    vita("put", flag, e2e.FLAG)
    try:
        run(args, found)
    finally:
        restore_flag(found)


def flag_as_found():
    """The trace flag's content before this run, or None if it didn't exist."""
    # Ask the listing, not a failed download, so a dropped connection can't
    # pass for "no flag" and get a real flag removed at the end.
    names = [l.split()[-1] for l in vita("ls", "ux0:data/VitDirStat").splitlines() if l.strip()]
    if "trace" not in names:
        return None
    local = os.path.join(tempfile.mkdtemp(), "trace-before")
    vita("get", e2e.FLAG, local)
    with open(local, "rb") as f:
        return f.read()


def restore_flag(found):
    """Puts the flag back as this run found it. With "dry" in it the app's
    file operations do nothing, and plain trace mode logs every frame, so a
    flag left behind changes how the app behaves for Liam."""
    if found is None:
        vita("rm", e2e.FLAG, check=False)
        return
    local = os.path.join(tempfile.mkdtemp(), "trace")
    with open(local, "wb") as f:
        f.write(found)
    vita("put", local, e2e.FLAG)


def run(args, found):
    vita("cmd", f"quit {e2e.TITLE}", check=False)
    if not args.skip_install:
        vita("install", args.vpk)
    vita("launch", e2e.TITLE)
    log = e2e.Log()
    if not log.wait_for(r"frontend up", 60) or not log.wait_for(r"loaded .*cache-ux0|ux0: scan done", 600):
        raise SystemExit("the app didn't come up; see " + e2e.LOG)
    # The font cache fills a few glyphs a frame for about four seconds
    # after launch; a person reaching for START takes about as long.
    log.wait_for(r"glyphs ready", 30)
    time.sleep(1)
    h = e2e.Human(args.seed)
    s = e2e.Suite(h, log, args.out)
    section(s, h, log)
    print(f"\nlongest input lag {s.max_lag} ms")
    print(f"{s.passed} passed, {len(s.failed)} failed (seed {args.seed})")
    for name in s.failed:
        print(f"  failed: {name}")
    sys.exit(1 if s.failed else 0)


if __name__ == "__main__":
    main()
