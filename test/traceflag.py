"""Saves the app's trace flag before a suite and puts it back afterwards.

A suite writes ux0:data/VitDirStat/trace to turn on tracing (and "dry" to make
file operations only log their writes). Left behind, that flag would keep the
app tracing, or quietly turn Liam's real file operations into dry runs. So each
suite records the flag as it found it and restores exactly that: the old
content if it existed, or no flag if this run created it.
"""
import atexit
import os
import signal
import subprocess
import sys
import tempfile

VITA = os.path.expanduser("~/.dotagents/bin/vita")
FOLDER = "ux0:data/VitDirStat"
FLAG = f"{FOLDER}/trace"


def _vita(*args):
    return subprocess.run([VITA, *args], capture_output=True, text=True)


def save():
    """The flag's content before the run, or None if it wasn't there.

    Existence comes from the folder listing, so a failed download raises
    instead of being taken for a missing flag.
    """
    listing = _vita("ls", FOLDER)
    if listing.returncode != 0:
        raise SystemExit(f"can't list {FOLDER}: {listing.stderr.strip() or listing.stdout.strip()}")
    names = {line.split()[-1] for line in listing.stdout.splitlines() if line.split()}
    if "trace" not in names:
        return None
    local = os.path.join(tempfile.mkdtemp(), "trace")
    got = _vita("get", FLAG, local)
    if got.returncode != 0:
        raise SystemExit(f"can't read {FLAG}: {got.stderr.strip() or got.stdout.strip()}")
    with open(local) as f:
        return f.read()


def set_to(content):
    """Writes the flag with this content."""
    local = os.path.join(tempfile.mkdtemp(), "trace")
    with open(local, "w") as f:
        f.write(content)
    put = _vita("put", local, FLAG)
    if put.returncode != 0:
        raise SystemExit(f"can't write {FLAG}: {put.stderr.strip() or put.stdout.strip()}")


def restore(before):
    """Puts the flag back as save() found it."""
    if before is None:
        _vita("rm", FLAG)
    else:
        set_to(before)


# Every button a suite or `vita screenshot --system` (PS + START) can hold.
BUTTONS = ["ps", "start", "select", "cross", "circle", "triangle", "square",
           "up", "down", "left", "right", "l", "r"]


def release_buttons():
    """Lets go of every button VitaCompanion may still hold. A run stopped in
    the middle of a press chain can leave one held, and a held PS makes the
    real PS button do nothing."""
    _vita("cmd", ";".join(f"release {b}" for b in BUTTONS))


def protect():
    """Saves the flag and restores it however the run ends, after letting go
    of any button the run may have left held.

    Python skips atexit handlers on SIGTERM and SIGHUP, which is how `timeout`
    and a closed terminal stop a run, so those become a normal exit first.
    """
    before = save()
    atexit.register(restore, before)
    # Registered last, so it runs first.
    atexit.register(release_buttons)
    for sig in (signal.SIGTERM, signal.SIGHUP):
        signal.signal(sig, lambda signum, frame: sys.exit(128 + signum))
    return before
