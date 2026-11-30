#!/usr/bin/env python3
"""End-to-end tests of Extract here, Extract to…, Install and Uninstall on a
real Vita.

Every flow runs up to its modal or destination screen, is checked and
captured, then cancelled with ○. Nothing is extracted, installed or
uninstalled: Uninstall's × never reaches its hold bar, and the suite runs
the app dry besides. The real effects are proven by host tests in a
temporary folder (`cargo test -p vitdirstat-core archive`). The suite lists the archive's
folder and the app's staging folder before and after to show nothing
changed.

The archive, the VPK and the installed app are already on the card, found in the app's
own scan cache (read once over FTP) and reached through the device tabs
and Largest lists. A kind the card has none of is skipped. Their names are
never written into the repo.

Runs on its own (python3 test/e2e_archives.py) or as a section of
test/e2e.py.

Usage: python3 test/e2e_archives.py [--seed N] [--skip-install] [--vpk PATH] [--out DIR]
"""

import os
import re
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import e2e  # noqa: E402
import e2e_viewers as ev  # noqa: E402
from e2e import vita  # noqa: E402

STAGING = "ux0:data/VitDirStat/staging"


def ls(folder):
    return [l for l in vita("ls", folder, check=False).splitlines() if l.strip() and not l.startswith("vita:")]


def to_row(s, h, log, row):
    """START, then ↓ until the menu's highlighted row is `row`."""
    s.step("START opens the menu", lambda: h.press("start"), menu=lambda v: v.startswith("Details:"))
    for _ in range(12):
        if s.state.get("menu", "").startswith(f"Files({row}):"):
            return True
        h.press("down")
        ev.state(s, h, log)
    return False


def back_out(s, h, log):
    """○ until the Extract to picker closes. It opens in the archive's own
    folder, and its ○ goes up a level before it closes, as in Copy."""
    for _ in range(8):
        if s.state.get("ops") == "none":
            break
        s.step("○ backs out of the picker", lambda: h.press("circle"), ops=lambda v: v == "none" or (v or "").startswith("Dest:"))
    s.check("the picker closed without extracting",
            s.state.get("ops") == "none" and not any(re.search(r"Extract job \d+", l) for l in log.lines()),
            f"ops={s.state.get('ops')!r}")


def section(s, h, log):
    """Drives Extract and Install up to their screens on files the card
    already has. A file the walk can't reach is skipped, not failed, and the
    app always ends on the map at the device root, so the next section
    starts where it expects."""
    print("archives and installs")
    try:
        _section(s, h, log)
    finally:
        if not ev.home(s, h, log):
            s.fail("the app is back on the map at ux0:", f"view={s.state.get('view')} mode={s.state.get('mode')}")


ARCHIVE = r"\.(zip|7z|rar|tar|tgz|tar\.gz|tar\.bz2)$"
VPK = r"\.vpk$"
# An installed app's param.sfo: the walk reaches files, and Uninstall is
# offered on anything inside the app's folder.
APP_SFO = r"^param\.sfo$"
NOT_AN_APP = re.compile(r"^(?!ux0:app/[^/]+/sce_sys/param\.sfo$)", re.I)


def ticked(state):
    """The ticked rows in Uninstall's trace, "Uninstall:ABCD00001 index=2
    ticked=Base app,Update"."""
    m = re.search(r"ticked=(.*)$", state.get("confirm") or "")
    return m.group(1) if m else None


def index(state):
    m = re.search(r"index=(\d+)", state.get("confirm") or "")
    return int(m.group(1)) if m else None


def folder_of(path):
    return path.rsplit("/", 1)[0] if "/" in path else path.split(":")[0] + ":"


def _section(s, h, log):
    if not ev.wait_for_scans(log):
        print("  note  a scan was still running after 5 minutes; the caches may lag the app")
    cards = ev.fetch_cards()
    watched = [STAGING]
    before = {f: ls(f) for f in watched}

    archive = ev.reach(s, h, log, cards, ARCHIVE, skip=None)
    if archive:
        watched.append(folder_of(archive))
        before[folder_of(archive)] = ls(folder_of(archive))
        s.step("START then ○ changes its mind", lambda: [h.press("start"), h.press("circle")], menu="closed", confirm=None)
        if to_row(s, h, log, "ExtractHere"):
            s.step("× opens the Extract here confirm", lambda: h.press("cross"), menu="closed",
                   confirm=lambda v: (v or "").startswith("ExtractHere:"))
            s.shot("extract-here")
            s.step("○ cancels it", lambda: h.press("circle"), confirm=None)
        else:
            s.fail("the menu offers Extract here", s.state.get("menu"))
        if to_row(s, h, log, "ExtractTo"):
            s.step("× opens the destination picker", lambda: h.press("cross"), menu="closed",
                   ops=lambda v: (v or "").startswith("Dest:Extract"))
            s.shot("extract-to")
            s.step("↓ moves in the picker", lambda: h.press("down"), ops=lambda v: (v or "").startswith("Dest:Extract"))
            back_out(s, h, log)
        else:
            s.fail("the menu offers Extract to", s.state.get("menu"))
    else:
        ev.skip_or_fail(s, archive, "archive")

    vpk = ev.reach(s, h, log, cards, VPK, skip=None)
    if vpk:
        watched.append(folder_of(vpk))
        before.setdefault(folder_of(vpk), ls(folder_of(vpk)))
        if to_row(s, h, log, "Install"):
            s.step("× opens the Install confirm", lambda: h.press("cross"), menu="closed",
                   confirm=lambda v: (v or "").startswith("Install:"))
            s.shot("install-confirm")
            s.step("a tap outside the panel cancels it", lambda: h.tap(20, 20), confirm=None)
        else:
            s.fail("the menu offers Install", s.state.get("menu"))
    else:
        ev.skip_or_fail(s, vpk, "VPK")

    app = ev.reach(s, h, log, cards, APP_SFO, skip=NOT_AN_APP)
    if app:
        if to_row(s, h, log, "Uninstall"):
            s.step("× opens the Uninstall checklist", lambda: h.press("cross"), menu="closed",
                   confirm=lambda v: (v or "").startswith("Uninstall:"))
            s.shot("uninstall-confirm")
            bar = index(s.state)
            s.check("the hold bar has the focus first", bar is not None and bar > 0, s.state.get("confirm", ""))
            if bar:
                # ↑ before any ×: × on the hold bar would start the hold.
                s.step("↑ moves to the last row", lambda: h.press("up"), confirm=lambda v: index({"confirm": v}) == bar - 1)
                if index(s.state) == bar - 1:
                    was = ticked(s.state)
                    locked = bar == 1
                    s.step("× ticks or unticks it" if not locked else "× leaves the base app ticked",
                           lambda: h.press("cross"),
                           confirm=lambda v: (ticked({"confirm": v}) == was) == locked)
            s.step("○ cancels it", lambda: h.press("circle"), confirm=None)
        else:
            s.fail("the menu offers Uninstall", s.state.get("menu"))
    else:
        ev.skip_or_fail(s, app, "installed app")

    after = {f: ls(f) for f in before}
    s.check("nothing on the card changed", after == before, "a listing changed")
    lines = log.lines()
    s.check("no job started", not any(re.search(r"(Extract|Install) job \d+ ended|\] uninstall", l) for l in lines), "a job ran")
    s.check("nothing panicked", not any("panic" in l for l in lines), "a panic is in the log")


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
    ap.add_argument("--out", default=os.path.join(tempfile.gettempdir(), "vitdirstat-e2e-archives"))
    args = ap.parse_args()
    os.makedirs(args.out, exist_ok=True)
    print(f"seed {args.seed}; screens in {args.out}", flush=True)
    # The flag goes back to how it was found when the run ends, however it ends.
    traceflag.protect()
    traceflag.set_to("dry\n")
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
