#!/usr/bin/env python3
"""Battery drain of VitDirStat on a real PS Vita: idle, during a full ux0
scan, and during repeated exports.

The app logs a battery line every 30 seconds while
ux0:data/VitDirStat/trace exists: charge left in mAh, voltage,
temperature, whether it's charging or on mains power, and whether a scan
or export is running. This script runs each phase for the same length of
time, reads the log once at the end of each phase so its own Wi-Fi use
stays even across phases, and prints the drain in mAh per hour.

The Vita must run on battery: the script stops if a sample says it's
charging or on mains power. Keep brightness and Wi-Fi the same for every
run.

Usage: python3 test/power.py [--minutes N] [--skip-install]
"""

import argparse
import atexit
import os
import re
import subprocess
import tempfile
import time

import traceflag

VITA = os.path.expanduser("~/.dotagents/bin/vita")
TITLE = "VDST00001"
LOG = "ux0:data/VitDirStat/log.txt"
FLAG = "ux0:data/VitDirStat/trace"
VPK = "target/armv7-sony-vita-newlibeabihf/release/vitdirstat.vpk"
SAMPLE = re.compile(r"\[\s*([\d.]+)\] power: pct=(\d+) mah=(\d+) mv=(\d+) temp=([\d.]+) charging=(\w+) online=(\w+) busy=(\w+)")


def vita(*args, check=True):
    run = subprocess.run([VITA, *args], capture_output=True, text=True)
    if check and run.returncode != 0:
        raise SystemExit(f"vita {' '.join(args)} failed: {run.stderr.strip() or run.stdout.strip()}")
    return run.stdout.strip()


def samples():
    """The battery samples since the app last started."""
    local = os.path.join(tempfile.mkdtemp(), "log.txt")
    vita("get", LOG, local)
    with open(local, encoding="utf-8", errors="replace") as f:
        lines = f.read().splitlines()
    start = max((i for i, l in enumerate(lines) if "starting" in l), default=0)
    out = []
    for l in lines[start:]:
        m = SAMPLE.search(l)
        if m:
            t, pct, mah, mv, temp, charging, online, busy = m.groups()
            out.append({"t": float(t), "mah": int(mah), "mv": int(mv), "charging": charging == "true",
                        "online": online == "true", "busy": busy == "true"})
    return out


def press(*buttons):
    for b in buttons:
        vita("cmd", f"press {b};wait 100ms;release {b}")
        time.sleep(0.4)


def drain(phase):
    """mAh per hour between the first and last sample of a phase."""
    if len(phase) < 2:
        return None
    hours = (phase[-1]["t"] - phase[0]["t"]) / 3600
    return (phase[0]["mah"] - phase[-1]["mah"]) / hours if hours > 0 else None


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--minutes", type=float, default=10)
    ap.add_argument("--skip-install", action="store_true")
    args = ap.parse_args()
    span = args.minutes * 60

    # The flag goes back to how it was found when the run ends, however it ends.
    atexit.register(traceflag.restore, traceflag.save())
    traceflag.set_to("")
    vita("cmd", f"quit {TITLE}", check=False)
    if not args.skip_install:
        vita("install", VPK)
    vita("launch", TITLE)
    time.sleep(45)
    first = samples()
    if not first:
        raise SystemExit("no battery samples in the log; is the trace flag set?")
    if first[-1]["charging"] or first[-1]["online"]:
        raise SystemExit("the Vita is charging or on mains power; unplug it and run again")

    results = {}
    # Idle: the map on screen, no input.
    t0 = time.time()
    time.sleep(span)
    results["idle"] = [s for s in samples() if s["t"] >= first[-1]["t"]]

    # Scan: rescan ux0 from the Start menu (Details, Device, Rescan).
    mark = results["idle"][-1]["t"] if results["idle"] else 0
    press("start", "down", "down", "cross")
    time.sleep(span)
    results["scan"] = [s for s in samples() if s["t"] >= mark and s["busy"]]

    # Export: Export report, again whenever the last one has finished.
    mark = time.time()
    while time.time() - mark < span:
        press("start", "down", "down", "down", "cross")
        time.sleep(20)
    all_samples = samples()
    last_scan = results["scan"][-1]["t"] if results["scan"] else 0
    results["export"] = [s for s in all_samples if s["t"] > last_scan]

    print(f"phases of {args.minutes:g} minutes; drain from the battery's remaining capacity")
    for name, phase in results.items():
        rate = drain(phase)
        volts = f"{phase[0]['mv']}→{phase[-1]['mv']} mV" if phase else "no samples"
        print(f"  {name:6}  {len(phase):3} samples  {volts:20}  " + (f"{rate:6.0f} mAh/h" if rate is not None else "too few samples"))
    print(f"(took {(time.time() - t0) / 60:.0f} minutes)")


if __name__ == "__main__":
    main()
