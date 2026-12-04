// File operations on a real PS Vita, driven like a person. Run by
// test/e2e.mts after its own sections, or alone:
//
//     node test/e2e_fileops.mts [--seed N] [--skip-install]
//
// Nothing on the card may change. The suite checks that the app runs in dry
// run (the trace flag holds "dry", so every write is only logged) before any
// step that would write, and it never presses △ in the destination picker or
// holds × on a confirm unless that log line is there. It lists the card
// before and after and fails on any difference.
//
// Covered: the Start menu's file rows, Copy to and Move to with the
// destination picker (devices, folders, New folder here), Rename and New
// folder with the system keyboard, the delete confirm and its hold, and the
// Marked view's Delete row. Expert mode joins once Settings registers its
// row. Each new screen is captured.
import {
  Fatal,
  Human,
  LOADED,
  LOG,
  Log,
  Rng,
  Suite,
  TITLE,
  UP,
  report,
  runMain,
  say,
  sleep,
  splitLines,
  vita,
  type Hands,
} from "./device.mts";
import { suiteArgs } from "./e2e_viewers.mts";
import { protect, setTrace } from "./traceflag.mts";

// Listed before and after; none of them may change.
const WATCHED = ["ux0:", "ux0:data", "ux0:video", "ux0:music", "ux0:pictures", "uma0:", "ux0:data/VitDirStat"];
// The app's own files that change on any run.
const OWN = /(log(\.1)?\.txt|cache-\w+\.bin|trace)\s*$/;
// Files other apps rewrite on their own during a run (VitaDB's updater
// refreshes its list from the home screen), so a change there isn't ours.
export const OTHER_APPS = new Set(["ux0:data/vitadb.json"]);

/** The full path of the entry an `ls -l` style line names. */
export function entryPath(folder: string, line: string) {
  const parts = line.trim().split(/\s+/);
  // The name is everything after the eighth field, spaces and all.
  const name = parts.length >= 9 ? line.trim().replace(/^(\S+\s+){8}/, "") : parts.at(-1)!;
  return folder.endsWith(":") ? folder + name : `${folder}/${name}`;
}

/** The listing lines to compare: not the app's own files, not ones other
 * apps rewrite, not the tool's own notes. */
export function kept(folder: string, lines: string[]) {
  return lines
    .filter(l => l.trim() && !OWN.test(l) && !l.startsWith("vita:") && !OTHER_APPS.has(entryPath(folder, l.trim())))
    .map(l => l.trim())
    .sort();
}

/** The app's "dry run:" lines that name any of `paths`: a write the app would
 * have made there, which a skipped file must never hide. */
export function writesTo(logLines: string[], paths: Set<string>) {
  return logLines.filter(l => l.includes("dry run:") && [...paths].some(p => l.includes(p)));
}

async function listing() {
  const out = new Map<string, string>();
  for (const folder of WATCHED) out.set(folder, kept(folder, splitLines(await vita(["ls", folder], false))).join("\n"));
  return out;
}

/** Holds × for `ms`, one input. */
async function hold(h: Hands, ms: number) {
  await vita(["cmd", `press cross;wait ${ms}ms;release cross`]);
  h.sent += 1;
  await h.pause();
}

/** START, then ↓ until the menu sits on `item`. True when it got there. */
async function menuTo(s: Suite, h: Hands, item: string, tab = "ux0") {
  // START on an open menu closes it, so a menu an earlier step left open (a
  // refused row keeps it) closes first.
  if ((s.state.menu ?? "closed") !== "closed") {
    await s.step("○ closes the menu left open", () => h.press("circle"), { menu: "closed" });
  }
  await s.step("START opens the menu", () => h.press("start"), {
    menu: v => (v ?? "").endsWith(`:${tab}`) || (v ?? "").startsWith("Device:"),
  });
  for (let i = 0; i < 14; i++) {
    if ((s.state.menu ?? "").startsWith(`${item}:`)) return true;
    await s.step(`↓ toward ${item}`, () => h.press("down"), { menu: v => v !== "closed" });
  }
  return (s.state.menu ?? "").startsWith(`${item}:`);
}

/** After × on a menu row that didn't open its screen, a toast says why. A
 * greyed row refuses with the menu still open on it, and ○ closes it.
 * Rename's deeper check of a folder runs once the menu has closed, so its
 * refusal leaves the menu closed. */
async function refused(s: Suite, h: Hands, item: string) {
  const menu = s.state.menu ?? "";
  s.check(
    `${item} says why it's refused`,
    (menu.startsWith(`${item}:`) || menu === "closed") && Boolean(s.state.toast),
    `menu=${menu} toast=${JSON.stringify(s.state.toast)}`,
  );
  if (menu !== "closed") await s.step("○ closes the menu", () => h.press("circle"), { menu: "closed" });
}

const starts = (prefix: string) => (v: string | undefined) => (v ?? "").startsWith(prefix);
const ops = (s: Suite) => s.state.ops ?? "";

export async function fileopsSection(s: Suite, h: Hands, log: Log, seed: number) {
  const rng = new Rng(seed ^ 0xf11e);
  const dry = await log.waitFor(/file operations: dry run/, 15);
  s.check("the app runs file operations in dry run", dry, "no dry run line; the destructive steps are skipped");
  const before = await listing();

  say("back to the map at ux0's root");
  // An earlier section may have left a list view, a folder or another tab
  // open; this one starts from the map at ux0's root.
  await s.step("○ settles whatever is open", () => h.press("circle"), { menu: "closed" });
  for (let i = 0; i < 3 && s.state.mode !== "Map"; i++) await s.step("△ steps toward the map", () => h.press("triangle"));
  await s.step("tapping the ux0 tab opens it", () => h.tap(730, 24), { tab: "ux0" });
  for (let i = 0; i < 10 && s.state.view !== "ux0:"; i++) {
    await s.step("○ goes up a level", () => h.press("circle"), { tab: "ux0" });
  }
  s.check(
    "the map is at ux0's root",
    s.state.mode === "Map" && s.state.view === "ux0:",
    `mode=${s.state.mode} view=${s.state.view}`,
  );

  say("Start menu with file operations");
  await s.step("↑ settles on a tile", () => h.press("up"), { ops: "none", mode: "Map" });
  await s.step("START opens the two-column menu on Details", () => h.press("start"), { menu: "Details:ux0", ops: "none" });
  await s.shot("fileops-menu");
  await s.step("→ jumps to Device", () => h.press("right"), { menu: "Device:ux0" });
  await s.step("→ on Device picks the next device", () => h.press("right"), {
    menu: v => (v ?? "").startsWith("Device:") && v !== "Device:ux0",
  });
  await s.step("↑ ↓ wraps round to Details", () => h.press("up", "up", "up", "up"), { menu: v => v !== "closed" });
  await s.step("○ changes its mind", () => h.press("circle"), { menu: "closed" });

  say("Copy to: the destination picker");
  // Into a folder so Copy is offered for a real item.
  if (!(await menuTo(s, h, "Copy"))) {
    s.fail("the menu offers Copy", s.state.menu ?? "");
    return;
  }
  await s.step("× opens the picker", () => h.press("cross"), { menu: "closed", ops: starts("Dest:Copy:") });
  await s.shot("fileops-dest");
  const start = ops(s);
  await s.step("→ shows the next device", () => h.press("right"), { ops: v => starts("Dest:Copy:")(v) && v !== start });
  await s.shot("fileops-dest-device");
  await s.step("← comes back", () => h.press("left"), { ops: starts("Dest:Copy:") });
  await s.step("↓ moves to the first folder", () => h.press("down"), { ops: v => (v ?? "").endsWith(":1") });
  await s.step("× opens it", () => h.press("cross"), { ops: v => starts("Dest:Copy:")(v) && (v ?? "").endsWith(":0") });
  const inside = ops(s);
  await s.step("○ goes back up to the folder above", () => h.press("circle"), {
    ops: v => starts("Dest:Copy:")(v) && v !== inside,
  });
  await s.step("× on New folder here opens the name dialog", () => h.press("up", "up", "cross"), {
    ops: starts("Name:Pick:0:"),
  });
  await s.shot("fileops-name-pick");
  await s.step("○ cancels it", () => h.press("circle"), { ops: starts("Dest:Copy:") });
  // A finger: tap the first folder row, which opens it. The picker is a
  // 520 px modal centred on the screen. With five folder rows and no refusal
  // line it is 426 px tall, so it starts at y 59 and its first folder row
  // (under the heading, the device line and New folder here) runs from y 228
  // to 268.
  await s.step("tapping a folder row opens it", () => h.tap(480, 248), {
    ops: v => starts("Dest:Copy:")(v) && (v ?? "").endsWith(":0"),
  });
  for (let i = 0; i < 8 && s.state.ops !== "none"; i++) {
    await s.step("○ backs out of the picker", () => h.press("circle"), { ops: v => v === "none" || starts("Dest:")(v) });
  }
  s.check("the picker closed without copying", s.state.ops === "none", ops(s));

  say("Move to on the selection");
  if (await menuTo(s, h, "Move")) {
    await s.step("× opens the picker for a move, or explains the lock", () => h.press("cross"), {
      ops: v => starts("Dest:Move:")(v) || v === "none",
    });
    if (ops(s).startsWith("Dest:Move:")) {
      await s.shot("fileops-dest-move");
      await s.step("○ ○ (a double tap) backs out", () => h.press("circle", "circle"), {
        ops: v => v === "none" || starts("Dest:")(v),
      });
      while ((s.state.ops ?? "none") !== "none") await s.step("○ backs out", () => h.press("circle"));
    } else await refused(s, h, "Move");
  } else await s.step("○ closes the menu", () => h.press("circle"), { menu: "closed" });

  say("Rename with the system keyboard");
  if (await menuTo(s, h, "Rename")) {
    await s.step("× opens the name dialog, or says why not", () => h.press("cross"), {
      ops: v => starts("Name:Rename:0:-:")(v) || v === "none",
    });
    if (ops(s).startsWith("Name:Rename")) {
      await s.shot("fileops-rename");
      await s.step("↓ × on Rename refuses an unchanged name", () => h.press("down", "cross"), {
        toast: "Type a new name first.",
      });
      await s.step("↑ × opens the system keyboard", () => h.press("up", "cross"), { ops: v => (v ?? "").includes(":kb:") });
      await sleep(1.5);
      await s.shot("fileops-keyboard");
      // The keyboard takes START itself, so the app logs nothing for it.
      await vita(["cmd", "press start;wait 120ms;release start"]);
      await sleep(1.5);
      await s.step("the keyboard closed and the name is back, ↑ keeps it", () => h.press("up"), {
        ops: starts("Name:Rename:0:-:"),
      });
      await s.step("○ cancels the rename", () => h.press("circle"), { ops: v => v === "none" || (v ?? "").includes(":kb:") });
      if (ops(s).includes(":kb:")) {
        s.fail("the keyboard answers START", "still open");
        await s.shot("fileops-keyboard-stuck");
      }
    } else await refused(s, h, "Rename");
  } else await s.step("○ closes the menu", () => h.press("circle"), { menu: "closed" });

  say("New folder");
  if (await menuTo(s, h, "NewFolder")) {
    await s.step("× opens the name dialog", () => h.press("cross"), {
      ops: v => starts("Name:Folder:0:-:New folder")(v) || v === "none",
    });
    await s.shot("fileops-new-folder");
    if (s.state.ops !== "none") await s.step("○ cancels", () => h.press("circle"), { ops: "none" });
    else await refused(s, h, "NewFolder");
  } else await s.step("○ closes the menu", () => h.press("circle"), { menu: "closed" });
  // The marking below works on the map, with nothing over it.
  if ((s.state.menu ?? "closed") !== "closed") {
    await s.step("○ closes the menu left open", () => h.press("circle"), { menu: "closed" });
  }

  say("delete confirm from the Marked view");
  // The map's tiles move whenever the card's contents do, so the search walks
  // the Largest list at ux0: instead, top to bottom, reading each row. ↓ stops
  // counting as a move once the selection stays put. A file comes first: one
  // file deletes in one step whatever its size, where a folder such as a
  // 60,000-file game makes the check run long (run 12).
  for (let i = 0; i < 3 && s.state.mode !== "Largest"; i++) await s.step("△ steps toward Largest", () => h.press("triangle"));
  s.check(
    "the Largest list is open at ux0:",
    s.state.mode === "Largest" && s.state.view === "ux0:",
    `mode=${s.state.mode} view=${s.state.view}`,
  );
  const tried: string[] = [];
  for (const takeFolders of [false, true]) {
    if (takeFolders) {
      for (let i = 0; i < 80; i++) {
        const row = s.state.selected ?? "";
        await s.step("↑ goes back toward the top for a folder", () => h.press("up"), { mode: "Largest" });
        if ((s.state.selected ?? "") === row) break;
      }
    }
    for (let i = 0; i < 60; i++) {
      const row = s.state.selected ?? "";
      if (takeFolders || s.state.kind === "file") {
        tried.push(row);
        await s.step(`□ tries to mark ${row}`, () => h.press("square"), { mode: "Largest" });
        if (s.state.details) await s.step("○ closes the lock details", () => h.press("circle"), { details: "" });
        if (s.state.marked === "1") break;
      }
      await s.step("↓ goes to the next row", () => h.press("down"), { mode: "Largest" });
      if ((s.state.selected ?? "") === row) break;
    }
    if (s.state.marked === "1") break;
  }
  if (s.state.marked === "1") {
    await s.step("△ opens Marked", () => h.press("triangle"), { mode: "Marked" });
    await s.step("↓ × on the Delete row opens the confirm", () => h.press("down", "cross"), { ops: "Confirm:1" });
    await s.shot("fileops-confirm");
    if (dry) {
      const ms = rng.int(300, 600);
      await s.step(`a ${ms} ms hold isn't enough`, () => hold(h, ms), { ops: starts("Confirm:1") });
      await sleep(1);
      await s.step("the confirm is still up after letting go", () => h.press("up"), { ops: "Confirm:1" });
      s.check("nothing was asked of the card", !(await log.lines()).some(l => l.includes("dry run: Delete")));
      await s.step("holding × through the bar deletes (dry run)", () => hold(h, 2200), {
        ops: v => starts("Confirm")(v) || starts("Progress")(v),
      });
      // The bar runs inside the same modal; the dry run holds it up for 1.5 s,
      // long enough to capture.
      await s.shot("fileops-progress");
      // A big folder's check takes a while even from the scan; nothing is
      // pressed until it ends, since a press here would be Stop.
      s.check("the delete reached the worker", await log.waitFor(/dry run: Delete /, 180), "no dry run line");
      s.check("the job ended", await log.waitFor(/job done: Delete stopped/, 30), "no job done line");
      // A stop without a failure closes the modal with one line. The toast
      // lasts 4 s, less than the wait above, so the log line that ends the job
      // carries it.
      const ended = (await log.lines()).filter(l => l.includes("job done: Delete stopped"));
      s.check(
        "the modal closes with a line",
        ended.length > 0 && ended.at(-1)!.includes('toast="Delete stopped after '),
        ended.at(-1) ?? "no job done line",
      );
      await s.step("the modal is closed", () => h.press("up"), { ops: "none", mode: "Marked" });
      await s.shot("fileops-closed");
    } else await s.step("○ cancels", () => h.press("circle"), { ops: "none", mode: "Marked" });
    if (s.state.marked === "1") await s.step("↑ □ unmarks", () => h.press("up", "square"), { marked: "0" });
    await s.step("○ goes back to the map", () => h.press("circle"), { mode: "Map" });
  } else s.fail("□ marks an item", `no row of the Largest list at ux0: could be marked; tried ${tried.join(", ")}`);

  const after = await listing();
  const changed = WATCHED.filter(f => before.get(f) !== after.get(f));
  const difference = (f: string) => {
    const a = new Set(splitLines(after.get(f) ?? ""));
    const b = new Set(splitLines(before.get(f) ?? ""));
    return [...a.symmetricDifference(b)].sort();
  };
  s.check(
    "nothing on the card changed",
    !changed.length,
    changed.map(f => `${f}: ${JSON.stringify(difference(f))}`).join("; "),
  );
  const ours = writesTo(await log.lines(), OTHER_APPS);
  s.check("the app wrote none of the files other apps change", !ours.length, ours.slice(0, 3).join("; "));
}

if (import.meta.main) {
  await runMain(async () => {
    const args = suiteArgs("vitdirstat-e2e");
    protect();
    // Installs and launches the app with the trace flag set to dry run.
    setTrace("dry\n");
    await vita(["cmd", `quit ${TITLE}`], false);
    if (!args.skipInstall) await vita(["install", args.vpk]);
    await vita(["launch", TITLE]);
    const log = new Log();
    const h = new Human(args.seed);
    const s = new Suite(h, log, args.out);
    if (!(await log.waitFor(UP, 60)) || !(await log.waitFor(LOADED, 600))) throw new Fatal("the app didn't come up; see " + LOG);
    await sleep(2);
    await fileopsSection(s, h, log, args.seed);
    return report(s, args.seed);
  });
}
