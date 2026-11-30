"""File operations on a real PS Vita, driven like a person.

Run by test/e2e.py after its own sections, or alone:

    python3 test/e2e_fileops.py [--seed N] [--skip-install]

Nothing on the card may change. The suite checks that the app runs in dry
run (the trace flag holds "dry", so every write is only logged) before any
step that would write, and it never presses △ in the destination picker or
holds × on a confirm unless that log line is there. It lists the card
before and after and fails on any difference.

Covered: the Start menu's file rows, Copy to and Move to with the
destination picker (devices, folders, New folder here), Rename and New
folder with the system keyboard, the delete confirm and its hold, and the
Marked view's Delete row. Expert mode joins once Settings registers its row. Each new
screen is captured.
"""

import argparse
import os
import random
import re
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import e2e  # noqa: E402
import traceflag  # noqa: E402
from e2e import Human, Log, Suite, vita  # noqa: E402

# Listed before and after; none of them may change.
WATCHED = ["ux0:", "ux0:data", "ux0:video", "ux0:music", "ux0:pictures", "uma0:", "ux0:data/VitDirStat"]
# The app's own files that change on any run.
OWN = re.compile(r"(log(\.1)?\.txt|cache-\w+\.bin|trace)\s*$")
# Files other apps rewrite on their own during a run (VitaDB's updater
# refreshes its list from the home screen), so a change there isn't ours.
OTHER_APPS = {"ux0:data/vitadb.json"}


def entry_path(folder, line):
    """The full path of the entry an `ls -l` style line names."""
    name = line.split(None, 8)[-1] if len(line.split(None, 8)) == 9 else line.split()[-1]
    return folder + name if folder.endswith(":") else f"{folder}/{name}"


def kept(folder, lines):
    """The listing lines to compare: not the app's own files, not ones
    other apps rewrite, not the tool's own notes."""
    return sorted(
        l.strip()
        for l in lines
        if l.strip() and not OWN.search(l) and not l.startswith("vita:") and entry_path(folder, l.strip()) not in OTHER_APPS
    )


def writes_to(log_lines, paths):
    """The app's "dry run:" lines that name any of `paths`: a write the app
    would have made there, which a skipped file must never hide."""
    return [l for l in log_lines if "dry run:" in l and any(p in l for p in paths)]


def listing():
    return {folder: kept(folder, vita("ls", folder, check=False).splitlines()) for folder in WATCHED}


def hold(h, ms):
    """Holds × for `ms`, one input."""
    vita("cmd", f"press cross;wait {ms}ms;release cross")
    h.sent += 1
    h.pause()


def start(args):
    """Installs and launches the app with the trace flag set to dry run."""
    traceflag.set_to("dry\n")
    vita("cmd", f"quit {e2e.TITLE}", check=False)
    if not args.skip_install:
        vita("install", args.vpk)
    vita("launch", e2e.TITLE)


def wait_until_up(log):
    if not log.wait_for(r"frontend up", 60) or not log.wait_for(r"loaded .*cache-ux0|ux0: scan done", 600):
        raise SystemExit("the app didn't come up; see " + e2e.LOG)
    time.sleep(2)


def menu_to(s, h, item, tab="ux0"):
    """START, then ↓ until the menu sits on `item`. True when it got there."""
    # START on an open menu closes it, so a menu an earlier step left open
    # (a refused row keeps it) closes first.
    if s.state.get("menu", "closed") != "closed":
        s.step("○ closes the menu left open", lambda: h.press("circle"), menu="closed")
    s.step("START opens the menu", lambda: h.press("start"), menu=lambda v: v.endswith(f":{tab}") or v.startswith("Device:"))
    for _ in range(14):
        if s.state.get("menu", "").startswith(f"{item}:"):
            return True
        s.step(f"↓ toward {item}", lambda: h.press("down"), menu=lambda v: v != "closed")
    return s.state.get("menu", "").startswith(f"{item}:")


def refused(s, h, item):
    """After × on a menu row that didn't open its screen, a toast says why.
    A greyed row refuses with the menu still open on it, and ○ closes it.
    Rename's deeper check of a folder runs once the menu has closed, so
    its refusal leaves the menu closed."""
    menu = s.state.get("menu", "")
    s.check(f"{item} says why it's refused", (menu.startswith(f"{item}:") or menu == "closed") and bool(s.state.get("toast")), f"menu={menu} toast={s.state.get('toast')!r}")
    if menu != "closed":
        s.step("○ closes the menu", lambda: h.press("circle"), menu="closed")


def fileops_section(s, h, log, seed):
    rng = random.Random(seed ^ 0xF11E)
    dry = log.wait_for(r"file operations: dry run", 15)
    s.check("the app runs file operations in dry run", dry, "no dry run line; the destructive steps are skipped")
    before = listing()

    print("back to the map at ux0's root")
    # An earlier section may have left a list view, a folder or another
    # tab open; this one starts from the map at ux0's root.
    s.step("○ settles whatever is open", lambda: h.press("circle"), menu="closed")
    for _ in range(3):
        if s.state.get("mode") == "Map":
            break
        s.step("△ steps toward the map", lambda: h.press("triangle"))
    s.step("tapping the ux0 tab opens it", lambda: h.tap(730, 24), tab="ux0")
    for _ in range(10):
        if s.state.get("view") == "ux0:":
            break
        s.step("○ goes up a level", lambda: h.press("circle"), tab="ux0")
    s.check("the map is at ux0's root", s.state.get("mode") == "Map" and s.state.get("view") == "ux0:", f"mode={s.state.get('mode')} view={s.state.get('view')}")

    print("Start menu with file operations")
    s.step("↑ settles on a tile", lambda: h.press("up"), ops="none", mode="Map")
    s.step("START opens the two-column menu on Details", lambda: h.press("start"), menu="Details:ux0", ops="none")
    s.shot("fileops-menu")
    s.step("→ jumps to Device", lambda: h.press("right"), menu="Device:ux0")
    s.step("→ on Device picks the next device", lambda: h.press("right"), menu=lambda v: v.startswith("Device:") and v != "Device:ux0")
    s.step("↑ ↓ wraps round to Details", lambda: [h.press("up") for _ in range(4)], menu=lambda v: v != "closed")
    s.step("○ changes its mind", lambda: h.press("circle"), menu="closed")

    print("Copy to: the destination picker")
    # Into a folder so Copy is offered for a real item.
    if not menu_to(s, h, "Copy"):
        s.fail("the menu offers Copy", s.state.get("menu"))
        return
    s.step("× opens the picker", lambda: h.press("cross"), menu="closed", ops=lambda v: v.startswith("Dest:Copy:"))
    s.shot("fileops-dest")
    start = s.state.get("ops", "")
    s.step("→ shows the next device", lambda: h.press("right"), ops=lambda v: v.startswith("Dest:Copy:") and v != start)
    s.shot("fileops-dest-device")
    s.step("← comes back", lambda: h.press("left"), ops=lambda v: v.startswith("Dest:Copy:"))
    s.step("↓ moves to the first folder", lambda: h.press("down"), ops=lambda v: v.endswith(":1"))
    s.step("× opens it", lambda: h.press("cross"), ops=lambda v: v.startswith("Dest:Copy:") and v.endswith(":0"))
    inside = s.state.get("ops", "")
    s.step("○ goes back up to the folder above", lambda: h.press("circle"), ops=lambda v: v.startswith("Dest:Copy:") and v != inside)
    s.step("× on New folder here opens the name dialog", lambda: [h.press("up"), h.press("up"), h.press("cross")], ops=lambda v: v.startswith("Name:Pick:0:"))
    s.shot("fileops-name-pick")
    s.step("○ cancels it", lambda: h.press("circle"), ops=lambda v: v.startswith("Dest:Copy:"))
    # A finger: tap the first folder row, which opens it.
    # The picker is a 520 px modal centred on the screen. With five folder
    # rows and no refusal line it is 426 px tall, so it starts at y 59 and
    # its first folder row (under the heading, the device line and New
    # folder here) runs from y 228 to 268.
    s.step("tapping a folder row opens it", lambda: h.tap(480, 248), ops=lambda v: v.startswith("Dest:Copy:") and v.endswith(":0"))
    for _ in range(8):
        if s.state.get("ops") == "none":
            break
        s.step("○ backs out of the picker", lambda: h.press("circle"), ops=lambda v: v == "none" or v.startswith("Dest:"))
    s.check("the picker closed without copying", s.state.get("ops") == "none", s.state.get("ops", ""))

    print("Move to on the selection")
    if menu_to(s, h, "Move"):
        s.step("× opens the picker for a move, or explains the lock", lambda: h.press("cross"), ops=lambda v: v.startswith("Dest:Move:") or v == "none")
        if s.state.get("ops", "").startswith("Dest:Move:"):
            s.shot("fileops-dest-move")
            s.step("○ ○ (a double tap) backs out", lambda: [h.press("circle"), h.press("circle")], ops=lambda v: v == "none" or v.startswith("Dest:"))
            while s.state.get("ops", "none") != "none":
                s.step("○ backs out", lambda: h.press("circle"))
        else:
            refused(s, h, "Move")
    else:
        s.step("○ closes the menu", lambda: h.press("circle"), menu="closed")

    print("Rename with the system keyboard")
    if menu_to(s, h, "Rename"):
        s.step("× opens the name dialog, or says why not", lambda: h.press("cross"), ops=lambda v: v.startswith("Name:Rename:0:-:") or v == "none")
        if s.state.get("ops", "").startswith("Name:Rename"):
            s.shot("fileops-rename")
            s.step("↓ × on Rename refuses an unchanged name", lambda: [h.press("down"), h.press("cross")], toast="Type a new name first.")
            s.step("↑ × opens the system keyboard", lambda: [h.press("up"), h.press("cross")], ops=lambda v: ":kb:" in v)
            time.sleep(1.5)
            s.shot("fileops-keyboard")
            # The keyboard takes START itself, so the app logs nothing for it.
            vita("cmd", "press start;wait 120ms;release start")
            time.sleep(1.5)
            s.step("the keyboard closed and the name is back, ↑ keeps it", lambda: h.press("up"), ops=lambda v: v.startswith("Name:Rename:0:-:"))
            s.step("○ cancels the rename", lambda: h.press("circle"), ops=lambda v: v == "none" or ":kb:" in v)
            if ":kb:" in s.state.get("ops", ""):
                s.fail("the keyboard answers START", "still open")
                s.shot("fileops-keyboard-stuck")
        else:
            refused(s, h, "Rename")
    else:
        s.step("○ closes the menu", lambda: h.press("circle"), menu="closed")

    print("New folder")
    if menu_to(s, h, "NewFolder"):
        s.step("× opens the name dialog", lambda: h.press("cross"), ops=lambda v: v.startswith("Name:Folder:0:-:New folder") or v == "none")
        s.shot("fileops-new-folder")
        if s.state.get("ops") != "none":
            s.step("○ cancels", lambda: h.press("circle"), ops="none")
        else:
            refused(s, h, "NewFolder")
    else:
        s.step("○ closes the menu", lambda: h.press("circle"), menu="closed")
    # The marking below works on the map, with nothing over it.
    if s.state.get("menu", "closed") != "closed":
        s.step("○ closes the menu left open", lambda: h.press("circle"), menu="closed")
    print("delete confirm from the Marked view")
    # The map's tiles move whenever the card's contents do, so the search
    # walks the Largest list at ux0: instead, top to bottom, reading each
    # row. ↓ stops counting as a move once the selection stays put. A file
    # comes first: one file deletes in one step whatever its size, where a
    # folder such as a 60,000-file game makes the check run long (run 12).
    for _ in range(3):
        if s.state.get("mode") == "Largest":
            break
        s.step("△ steps toward Largest", lambda: h.press("triangle"))
    s.check("the Largest list is open at ux0:", s.state.get("mode") == "Largest" and s.state.get("view") == "ux0:", f"mode={s.state.get('mode')} view={s.state.get('view')}")
    tried = []
    for take_folders in (False, True):
        if take_folders:
            for _ in range(80):
                row = s.state.get("selected", "")
                s.step("↑ goes back toward the top for a folder", lambda: h.press("up"), mode="Largest")
                if s.state.get("selected", "") == row:
                    break
        for _ in range(60):
            row = s.state.get("selected", "")
            if take_folders or s.state.get("kind") == "file":
                tried.append(row)
                s.step(f"□ tries to mark {row}", lambda: h.press("square"), mode="Largest")
                if s.state.get("details"):
                    s.step("○ closes the lock details", lambda: h.press("circle"), details="")
                if s.state.get("marked") == "1":
                    break
            s.step("↓ goes to the next row", lambda: h.press("down"), mode="Largest")
            if s.state.get("selected", "") == row:
                break
        if s.state.get("marked") == "1":
            break
    if s.state.get("marked") == "1":
        s.step("△ opens Marked", lambda: h.press("triangle"), mode="Marked")
        s.step("↓ × on the Delete row opens the confirm", lambda: [h.press("down"), h.press("cross")], ops="Confirm:1")
        s.shot("fileops-confirm")
        if dry:
            ms = rng.randint(300, 600)
            s.step(f"a {ms} ms hold isn't enough", lambda: hold(h, ms), ops=lambda v: v.startswith("Confirm:1"))
            time.sleep(1)
            s.step("the confirm is still up after letting go", lambda: h.press("up"), ops="Confirm:1")
            s.check("nothing was asked of the card", not any("dry run: Delete" in l for l in log.lines()))
            s.step("holding × through the bar deletes (dry run)", lambda: hold(h, 2200), ops=lambda v: v.startswith(("Confirm", "Progress")))
            # The bar runs inside the same modal; the dry run holds it up for
            # 1.5 s, long enough to capture.
            s.shot("fileops-progress")
            # A big folder's check takes a while even from the scan; nothing
            # is pressed until it ends, since a press here would be Stop.
            s.check("the delete reached the worker", log.wait_for(r"dry run: Delete ", 180), "no dry run line")
            s.check("the job ended", log.wait_for(r"job done: Delete stopped", 30), "no job done line")
            # A stop without a failure closes the modal with one line. The
            # toast lasts 4 s, less than the wait above, so the log line
            # that ends the job carries it.
            ended = [l for l in log.lines() if "job done: Delete stopped" in l]
            s.check("the modal closes with a line", bool(ended) and 'toast="Delete stopped after ' in ended[-1], ended[-1] if ended else "no job done line")
            s.step("the modal is closed", lambda: h.press("up"), ops="none", mode="Marked")
            s.shot("fileops-closed")
        else:
            s.step("○ cancels", lambda: h.press("circle"), ops="none", mode="Marked")
        if s.state.get("marked") == "1":
            s.step("↑ □ unmarks", lambda: [h.press("up"), h.press("square")], marked="0")
        s.step("○ goes back to the map", lambda: h.press("circle"), mode="Map")
    else:
        s.fail("□ marks an item", f"no row of the Largest list at ux0: could be marked; tried {', '.join(tried)}")

    after = listing()
    changed = [f for f in WATCHED if before[f] != after[f]]
    s.check("nothing on the card changed", not changed, "; ".join(f"{f}: {sorted(set(after[f]) ^ set(before[f]))}" for f in changed))
    ours = writes_to(log.lines(), OTHER_APPS)
    s.check("the app wrote none of the files other apps change", not ours, "; ".join(ours[:3]))


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--seed", type=int, default=random.randrange(1 << 30))
    ap.add_argument("--skip-install", action="store_true")
    ap.add_argument("--vpk", default=e2e.VPK)
    ap.add_argument("--out", default=os.path.join(tempfile.gettempdir(), "vitdirstat-e2e"))
    args = ap.parse_args()
    os.makedirs(args.out, exist_ok=True)
    print(f"seed {args.seed}; screens in {args.out}")
    traceflag.protect()
    start(args)
    log = Log()
    h = Human(args.seed)
    s = Suite(h, log, args.out)
    wait_until_up(log)
    fileops_section(s, h, log, args.seed)
    print(f"\nlongest input lag {s.max_lag} ms")
    print(f"{s.passed} passed, {len(s.failed)} failed (seed {args.seed})")
    for name in s.failed:
        print(f"  failed: {name}")
    sys.exit(1 if s.failed else 0)


if __name__ == "__main__":
    main()
