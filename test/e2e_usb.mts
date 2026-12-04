// USB mode on a real PS Vita, against the stub backend. Build the VPK with
// the stub first:
//
//     cargo vita build vpk --release -p vitdirstat --features usb-stub
//
// The stub loads no kernel module, never touches Sony's USB driver and
// unmounts nothing. It shows the real steps and failures, and its starts
// cycle through the outcomes in a fixed order from each launch: the first
// start connects, the second fails at the module, the third at the unmount,
// the fourth finds no computer, and the fifth connects again.
//
// The suite drives the app with human timing, as test/e2e.mts does, and
// checks the popup's heading and line, background running, the footer item,
// the blocked Start menu actions and the stop confirm. Every press must be
// handled within 250 ms, with no ghost or lost inputs.
//
// Usage: node test/e2e.mts --usb [--seed N] [--skip-install] [--vpk PATH]
import { mkdirSync } from "node:fs";
import {
  Fatal,
  Human,
  LOADED,
  LOG,
  Log,
  Suite,
  TITLE,
  UP,
  bringToFront,
  now,
  pressToRow,
  relaunch,
  report,
  say,
  sleep,
  startApp,
  vita,
  type Hands,
} from "./device.mts";
import { protect, setTrace } from "./traceflag.mts";

const CONNECTED = "USB connected!";
// A stub build says on the menu row and in the popup that nothing reaches a
// computer (usb/stub.rs NOTE).
const NOTE = "In this test build, the computer won't see the card.";
const CONNECTING = "USB connecting…";
const FAILED = "USB mode didn't start";
// The popup's step lines, in order; the first two show only when they apply.
const STEPS = [
  "Stopping scan…",
  "Closing Tailnet…",
  "Loading kernel module…",
  "Stopping MTP driver…",
  "Unmounting ux0…",
  "Waiting for the computer…",
];

const escape = (text: string) => text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

/** The popup's changes since launch, as logged: `heading | line` or `off`. */
async function usbLines(log: Log) {
  return (await log.lines())
    .filter(l => l.includes("] usb: ") && (l.includes("|") || l.endsWith("usb: off")))
    .map(l => l.slice(l.indexOf("] usb: ") + 7));
}

async function waitUsb(log: Log, pattern: RegExp, timeout: number) {
  const deadline = now() + timeout;
  while (now() < deadline) {
    if ((await usbLines(log)).slice(-3).some(l => pattern.test(l))) return true;
    await sleep(0.5);
  }
  return false;
}

/** START, then ↓ to the row named `item`, found from the state lines rather
 * than counted, since the menu's rows change with what's installed and
 * running. pressToRow reads each press's line; the step around this reads
 * them again, so every press still gets its lag and ghost checks. */
async function openRow(h: Hands, log: Log, item: string) {
  const seen = log.seen;
  // A missing row fails the step on its `menu=` check.
  await pressToRow(h, log, item);
  log.seen = seen;
}

const notNone = (v: string | undefined) => v !== "none" && v !== undefined;

async function run(s: Suite, h: Hands, log: Log) {
  say("menu row");
  await s.step("START, down to the USB row", () => openRow(h, log, "Usb"), { menu: "Usb:ux0", usb: "off", usbnote: NOTE });
  await s.shot("usb-menu");
  await s.step("○ backs out without starting", () => h.press("circle"), { menu: "closed", usb: "off", usbpanel: "none" });

  const start = async () => {
    await openRow(h, log, "Usb");
    await h.press("cross");
  };
  const stop = async () => {
    await openRow(h, log, "Usb");
    await h.press("cross", "cross");
  };

  say("a start that connects");
  let seenBefore = (await usbLines(log)).length;
  await s.step("START, USB row, × starts USB mode", start, {
    menu: "closed",
    usbpanel: "popup",
    usbheading: CONNECTING,
    usbnote: NOTE,
  });
  await sleep(0.5);
  await s.shot("usb-connecting");
  s.check("the popup connects", await waitUsb(log, new RegExp(escape(CONNECTED)), 30), "no 'USB connected!' in the log");
  const seq = (await usbLines(log)).slice(seenBefore).map(l => {
    const at = l.indexOf(" | ");
    return at < 0 ? [l] : [l.slice(0, at), l.slice(at + 3)];
  });
  const lines = seq.filter(([heading, line]) => heading === CONNECTING && line).map(([, line]) => line);
  s.check(
    "each step's line replaces the last, in order",
    lines.join("\n") === STEPS.filter(x => lines.includes(x)).join("\n") && lines.slice(-3).join("\n") === STEPS.slice(-3).join("\n"),
    `lines were ${JSON.stringify(lines)}`,
  );
  s.check(
    "the heading stays on connecting until the end",
    seq.slice(0, -1).every(([head]) => head === CONNECTING) && JSON.stringify(seq.at(-1)) === JSON.stringify([CONNECTED, ""]),
    `saw ${JSON.stringify(seq)}`,
  );
  await s.step("the popup reads connected", () => h.press("up"), {
    usb: "connected",
    usbpanel: "popup",
    usbheading: CONNECTED,
    usbline: "",
    usbnote: NOTE,
  });
  await s.shot("usb-connected");
  await s.step("× closes the popup and the mode keeps running", () => h.press("cross"), {
    usbpanel: "none",
    usb: "connected",
    usbfooter: notNone,
  });
  await s.shot("usb-footer");

  say("the map stays browsable");
  await s.step("→ moves on the map", () => h.press("right"), { usb: "connected", mode: "Map" });
  await s.step("← and → again, changing its mind", () => h.press("left", "right"), { usb: "connected" });
  await s.step("△ opens Largest from memory", () => h.press("triangle"), { mode: "Largest", usb: "connected" });
  await s.step("△ △ back to the map", () => h.press("triangle", "triangle"), { mode: "Map" });

  say("blocked actions");
  await s.step("START, down to Export report", () => openRow(h, log, "Export"), { menu: "Export:ux0" });
  await s.shot("usb-menu-blocked");
  // A blocked row stays in the open menu, greyed with its note, and × on it
  // repeats the note as a toast.
  await s.step("× on Export says ux0 is on USB", () => h.press("cross"), { menu: "Export:ux0", toast: "ux0 is connected over USB." });
  await s.shot("usb-blocked-toast");
  await s.step("↑, × on Rescan says the same", () => h.press("up", "cross"), {
    menu: "Rescan:ux0",
    toast: "ux0 is connected over USB.",
  });
  await s.step("○ closes the menu", () => h.press("circle"), { menu: "closed", usb: "connected" });
  await sleep(4.5);

  say("footer item");
  const footer = s.state.usbfooter ?? "none";
  if (footer !== "none") {
    const [x, y] = footer.split(",").map(Number);
    await s.step("tapping USB ux0 in the footer reopens the popup", () => h.tap(x, y), { usbpanel: "popup", usbheading: CONNECTED });
    await s.step("○ closes it again", () => h.press("circle"), { usbpanel: "none", usb: "connected" });
    await s.step("tapping it again opens it", () => h.tap(x, y), { usbpanel: "popup" });
    await s.step("tapping outside the popup closes it", () => h.tap(120, 120), { usbpanel: "none", usb: "connected" });
  } else s.fail("the footer shows USB ux0", "no footer item");

  say("stop confirm");
  await s.step("START, the USB row shows Stop USB mode", () => openRow(h, log, "Usb"), { menu: "Usb:ux0" });
  await s.step("× asks before stopping", () => h.press("cross"), { usbpanel: "stop", menu: "closed" });
  await s.shot("usb-stop-confirm");
  await s.step("○ keeps it running", () => h.press("circle"), { usbpanel: "none", usb: "connected" });
  await s.step("START, USB row, × asks again", start, { usbpanel: "stop" });
  await s.step("× stops it", () => h.press("cross"), { usbpanel: "none" });
  s.check("the mode stops and the device comes back", await waitUsb(log, /^off$/, 15), "no 'usb: off' in the log");
  s.check("the stop toast went up", await log.waitFor(/usb: Stopped/, 5), "no stop in the log");
  await s.step("the footer item is gone", () => h.press("up"), { usb: "off", usbfooter: "none" });
  await s.shot("usb-stopped");

  const failures = [
    ["the module", "The USB module is missing, so reinstall VitDirStat.", 15, "cross"],
    ["the unmount", "Another app has a file open.", 15, "circle"],
    ["no computer", "No computer answered, so check the cable.", 60, "tap"],
  ] as const;
  for (const [name, reason, timeout, close] of failures) {
    say(`a start that fails at ${name}`);
    await s.step("START, USB row, × starts USB mode", start, { usbpanel: "popup", usbheading: CONNECTING });
    s.check(
      `it fails with '${reason}'`,
      await waitUsb(log, new RegExp(escape(`${FAILED} | ${reason}`)), timeout),
      `last lines ${JSON.stringify((await usbLines(log)).slice(-3))}`,
    );
    await s.step("the popup shows the reason", () => h.press("up"), {
      usb: "failed",
      usbheading: FAILED,
      usbline: reason,
      usbnote: NOTE,
      usbfooter: "none",
    });
    await s.shot("usb-failed-" + name.replaceAll(" ", "-"));
    if (close === "tap") await s.step("tapping outside closes it", () => h.tap(120, 120), { usbpanel: "none", usb: "off" });
    else await s.step(`${close === "cross" ? "×" : "○"} closes it`, () => h.press(close), { usbpanel: "none", usb: "off" });
    await s.step("the menu offers Start USB mode again", () => openRow(h, log, "Usb"), { menu: "Usb:ux0" });
    await s.step("○ closes the menu", () => h.press("circle"), { menu: "closed" });
  }

  say("background start");
  await s.step("START, USB row, × starts USB mode again", start, { usbpanel: "popup" });
  // The stub's steps take about 2.4 s, so a human × can land either side of
  // the connect; either way the mode carries on behind the closed popup.
  await s.step("× right away leaves it running in the background", () => h.press("cross"), {
    usbpanel: "none",
    usb: v => v === "connecting" || v === "connected",
    usbfooter: v => v !== "none",
  });
  await s.shot("usb-footer-starting");
  s.check("it connects in the background", await waitUsb(log, new RegExp(escape(CONNECTED)), 30), "no 'USB connected!'");
  await s.step("the footer reads USB ux0 once connected", () => h.press("left"), { usb: "connected", usbpanel: "none" });
  await s.step("START, USB row, ×, × stops it", stop, { usbpanel: "none" });
  s.check("it stops", await waitUsb(log, /^off$/, 15), "no 'usb: off'");

  // A fresh launch starts the stub's outcomes over, so the next start connects.
  await relaunch(h, log);

  say("stopping a scan first");
  await s.step(
    "START, down to Rescan, × rescans ux0",
    async () => {
      await openRow(h, log, "Rescan");
      await h.press("cross");
    },
    { menu: "closed", toast: "" },
  );
  seenBefore = (await usbLines(log)).length;
  await s.step("START, USB row, × starts USB mode mid-scan", start, { usbpanel: "popup" });
  await waitUsb(log, new RegExp(escape(CONNECTED) + "|" + escape(FAILED)), 30);
  const since = (await usbLines(log)).slice(seenBefore);
  s.check("the first line is Stopping scan…", since[0] === `${CONNECTING} | Stopping scan…`, `saw ${JSON.stringify(since)}`);
  s.check("the scan stops for USB mode", await log.waitFor(/ux0: scan stopped for USB mode/, 15), "no 'scan stopped' line");
  s.check("then it connects", await waitUsb(log, new RegExp(escape(CONNECTED)), 30), "no 'USB connected!'");
  await s.step("× closes the popup", () => h.press("cross"), { usbpanel: "none" });
  await s.step("START, USB row, ×, × stops it", stop, { usbpanel: "none" });
  s.check("it stops", await waitUsb(log, /^off$/, 15), "no 'usb: off'");
  // The stopped scan was never saved, so a relaunch brings back the full
  // cache without a long rescan.
  s.check("the stopped scan left the cache alone", !(await log.waitFor(/saved .*cache-ux0/, 1)), "a partial scan was saved");
  await relaunch(h, log);
  s.check("ux0's cache loads whole after the stopped scan", await log.waitFor(/loaded .*cache-ux0/, 5), "no 'loaded cache-ux0'");

  const all = await log.lines();
  s.check(
    "the stub loaded no module and touched no driver",
    !all.some(l => /usb: (load|unload|unmount|mount|expose|stop USB storage|stop MTP|start MTP|close)/.test(l)),
    "a real backend line is in the log",
  );
  s.check("the log says the stub ran", all.some(l => l.includes("stub backend")), "no 'stub backend' at startup");
  s.check("nothing panicked", !all.some(l => l.includes("panic")), "a panic is in the log");
}

export async function main(args: { seed: number; skipInstall: boolean; vpk: string; out: string }) {
  mkdirSync(args.out, { recursive: true });
  say(`USB suite, seed ${args.seed}; screens in ${args.out}`);
  // "dry", as in the main suite. The flag goes back to how it was found when
  // the run ends, however it ends, after every button is let go, so a suite
  // cut off mid-press or mid-screenshot leaves none held.
  protect();
  setTrace("dry\n");
  await vita(["cmd", `quit ${TITLE}`], false);
  if (!args.skipInstall) await vita(["install", args.vpk]);
  const log = new Log();
  await log.expectLaunch();
  await startApp();
  if (!(await log.waitFor(UP, 60)) || !(await log.waitFor(LOADED, 600))) throw new Fatal("the app didn't come up; see " + LOG);
  if (!(await log.waitFor(/usb: real firmware .*supported, stub backend/, 5))) {
    throw new Fatal("this build hides USB mode or isn't a usb-stub build; check the log's 'usb:' line");
  }
  await sleep(2);
  const h = new Human(args.seed);
  await bringToFront(h, log);
  const s = new Suite(h, log, args.out);
  await run(s, h, log);
  return report(s, args.seed);
}
