#!/usr/bin/env python3
"""End-to-end tests of Extract here, Extract to… and Install on a real Vita.

Every flow runs up to its confirm or destination screen, is checked and
captured, then cancelled with ○. Nothing is extracted or installed: the
real effects are proven by host tests in a temporary folder
(`cargo test -p vitdirstat-core archive`). The suite lists the archive's
folder and the app's staging folder before and after to show nothing
changed.

The archives and the VPK are files already on the card, found at run time
in a few usual folders. Their names are never written into the repo.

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
PLACES = ["ux0:vpk", "ux0:downloads", "ux0:data", "ux0:"]


def ls(folder):
    return [l for l in vita("ls", folder, check=False).splitlines() if l.strip() and not l.startswith("vita:")]


def find(pattern):
    """The largest file in the usual folders whose name matches `pattern`:
    a bigger file sits in a bigger tile, which the map walk reaches."""
    best = None
    for folder in PLACES:
        for line in ls(folder):
            parts = line.split()
            if line.startswith("d") or len(parts) < 5 or not re.search(pattern, parts[-1], re.I):
                continue
            size = int(parts[4]) if parts[4].isdigit() else 0
            path = f"{folder}{parts[-1]}" if folder.endswith(":") else f"{folder}/{parts[-1]}"
            if best is None or size > best[0]:
                best = (size, path)
    return best[1] if best else None


def to_row(s, h, log, row):
    """START, then ↓ until the menu's highlighted row is `row`."""
    s.step("START opens the menu", lambda: h.press("start"), menu=lambda v: v.startswith("Details:"))
    for _ in range(12):
        if s.state.get("menu", "").startswith(f"Files({row}):"):
            return True
        h.press("down")
        ev.state(s, h, log)
    return False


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


def _section(s, h, log):
    archive = find(r"\.(zip|7z|rar|tar|tgz|tar\.gz|tar\.bz2)$")
    vpk = find(r"\.vpk$")
    if not archive and not vpk:
        print("  skip  no archive or VPK in the usual folders")
        return
    watched = sorted({p.rsplit("/", 1)[0] if "/" in p else p.split(":")[0] + ":" for p in (archive, vpk) if p})
    before = {f: ls(f) for f in watched + [STAGING]}

    if archive and ev.goto(s, h, log, archive):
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
            s.step("○ backs out", lambda: h.press("circle"), ops="none")
        else:
            s.fail("the menu offers Extract to", s.state.get("menu"))
    elif archive:
        print("  skip  skipped: no archive in Largest or on the map")
        ev.home(s, h, log)

    if vpk and ev.goto(s, h, log, vpk):
        if to_row(s, h, log, "Install"):
            s.step("× opens the Install confirm", lambda: h.press("cross"), menu="closed",
                   confirm=lambda v: (v or "").startswith("Install:"))
            s.shot("install-confirm")
            s.step("a tap outside the panel cancels it", lambda: h.tap(20, 20), confirm=None)
        else:
            s.fail("the menu offers Install", s.state.get("menu"))
    elif vpk:
        print("  skip  skipped: no VPK in Largest or on the map")

    after = {f: ls(f) for f in watched + [STAGING]}
    s.check("nothing on the card changed", after == before, "a listing changed")
    lines = log.lines()
    s.check("no job started", not any(re.search(r"(Extract|Install) job \d+ ended", l) for l in lines), "a job ran")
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
