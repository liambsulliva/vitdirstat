// End-to-end tests of VitDirStat on a real PS Vita, driven like a person.
//
// Every input goes through VitaCompanion's synthetic input, which feeds the
// same controller and touch path as physical buttons and fingers, so SDL sees
// what it would see from a player. Each gesture is one command line run on
// the Vita, so its timing is the device's own: buttons are held 80 to 150 ms,
// taps rest a finger 60 to 120 ms, and gestures are 250 to 600 ms apart. The
// timings are random from a seed, printed at the start, so a failing run can
// be repeated with --seed.
//
// The app writes a line of interface state to its log after every input
// while ux0:data/VitDirStat/trace exists. Each step checks that line. Key
// screens are also captured for review.
//
// Only non-destructive flows run here. Nothing on the card is marked for
// deletion or deleted, except the stress-test folder this suite uploads to
// uma0 and removes again with --stress.
//
// Every step also checks for ghost inputs (the app must have acted on exactly
// as many inputs as were sent) and input lag (each input must be handled
// within LAG_LIMIT_MS). Later sections spam inputs from a seed, kill the app
// mid-export to check crash recovery, and load folders of thousands of tiny
// files and of a few large ones.
//
// Usage: node test/e2e.mts [--seed N] [--skip-install] [--vpk PATH] [--out DIR] [--usb] [--stress]
import { mkdirSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { parseArgs } from "node:util";
import {
  Fatal,
  Human,
  LOADED,
  LOG,
  Log,
  NoState,
  REPORTS,
  Rng,
  Suite,
  TITLE,
  UP,
  VPK,
  bringToFront,
  fields,
  now,
  pressToRow,
  randomSeed,
  relaunch,
  report,
  runMain,
  say,
  sleep,
  splitLines,
  startApp,
  tailnetState,
  vita,
} from "./device.mts";
import * as archives from "./e2e_archives.mts";
import { fileopsSection } from "./e2e_fileops.mts";
import * as ftpSuite from "./e2e_ftp.mts";
import * as usb from "./e2e_usb.mts";
import * as viewers from "./e2e_viewers.mts";
import { companion, openRoute, remote } from "./ftp.mts";
import { protect, setTrace } from "./traceflag.mts";

const STRESS = "uma0:VitDirStat-stress";

// Screen positions, in the app's 960×544 pixels (app.rs).
const MAP_RIGHT_TILE = [520, 200] as const;
const LEGEND_ROW_TOP = 240 + 4;
const SIDEBAR_X = 820;

/** Every file under the app's data folder, as `vita ls` lines. */
async function dataListing() {
  const out = (await vita(["ls", "ux0:data/VitDirStat"], false)) + "\n" + (await vita(["ls", REPORTS], false));
  return splitLines(out).filter(l => l.trim() && !l.startsWith("vita:"));
}

/** settings.toml without the list sort, which L and R save as they change it. */
async function settingsButSort(log: Log) {
  const local = join(log.dir, "settings.toml");
  await vita(["get", "ux0:data/VitDirStat/settings.toml", local]);
  return splitLines(readFileSync(local, "utf8")).filter(l => !l.startsWith("list_sort")).join("\n");
}

const halfWritten = (l: string) => /\.(tmp|bak)$/.test(l.trimEnd());

/** Hundreds of presses from a seed: human-paced runs, fast bursts that land
 * several inputs in one frame, and two senders at once so commands overlap.
 * No input may be lost or doubled, the app must keep answering, and nothing
 * may be left half-written. */
export async function spamSection(s: Suite, h: Human, log: Log, seed: number) {
  say("input spam");
  const rng = new Rng(seed ^ 0x5eed);
  const buttons = ["up", "down", "left", "right", "cross", "circle", "triangle", "square", "select", "start", "l", "r"];
  const before = await dataListing();
  const settingsBefore = await settingsButSort(log);

  const burst = (seq: string[], hold: number, gap: number) =>
    vita(["cmd", seq.map(b => `press ${b};wait ${hold}ms;release ${b};wait ${gap}ms`).join(";")]);

  // h.press counts its own inputs; bursts are added to h.sent by hand.
  for (let i = 0; i < 60; i++) await h.press(rng.choice(buttons));
  for (let i = 0; i < 25; i++) {
    const seq = Array.from({ length: rng.int(2, 6) }, () => rng.choice(buttons));
    await burst(seq, rng.int(35, 60), rng.int(30, 50));
    h.sent += seq.length;
  }

  // The two senders use separate buttons: the same button held by both at
  // once is one press to the Vita, which would read as a lost input. A sender
  // whose command fails stops there, and only what it sent counts.
  const sender = async (senderSeed: number, own: string[]) => {
    const r = new Rng(senderSeed);
    let sent = 0;
    try {
      for (let i = 0; i < 10; i++) {
        const seq = Array.from({ length: r.int(2, 4) }, () => r.choice(own));
        await burst(seq, r.int(35, 60), r.int(30, 50));
        sent += seq.length;
      }
    } catch (e) {
      if (!(e instanceof Fatal)) throw e;
      say(`  note  a sender stopped: ${e.message}`);
    }
    return sent;
  };
  const counts = await Promise.all([
    sender(seed, ["up", "down", "left", "right", "cross", "select"]),
    sender(seed + 1, ["circle", "triangle", "square", "l", "r", "start"]),
  ]);
  h.sent += counts[0] + counts[1];

  // Two senders can interleave their presses, so two buttons may be down at
  // once; each still counts once. Wait for the app to catch up.
  const deadline = now() + 30;
  let acted = 0;
  let dropped = 0;
  while (now() < deadline) {
    const lines = await log.lines();
    const ui = lines.filter(l => l.includes("] ui: "));
    dropped = lines.filter(l => l.includes("dropped an input")).length;
    acted = ui.length ? Number(fields(ui.at(-1)!).inputs ?? "0") : 0;
    if (acted + dropped >= h.sent) break;
    await sleep(1);
  }
  let lines = await log.lines();
  s.check("no input was lost or doubled", acted + dropped === h.sent, `acted on ${acted}, dropped ${dropped} as stale, sent ${h.sent}`);
  s.check("nothing panicked", !lines.some(l => l.includes("panic")), "a panic is in the log");
  await h.press("circle");
  const answers = await log.nextState(1).then(
    () => true,
    (e: unknown) => {
      if (e instanceof NoState) return false;
      throw e;
    },
  );
  s.check("the app still answers", answers, "no state line after ○");
  const leftovers = (await dataListing()).filter(halfWritten);
  s.check("no half-written files are left", !leftovers.length, leftovers.join("; "));
  const added = (await dataListing()).filter(
    l => !before.includes(l) && !/(log(\.1)?\.txt|\.md|\.csv|cache-\w+\.bin|settings\.toml)$/.test(l.trimEnd()),
  );
  s.check("spam created nothing unexpected", !added.length, added.join("; "));
  const settingsAfter = await settingsButSort(log);
  s.check("spam changed no setting but the list sort", settingsAfter === settingsBefore, settingsAfter);
  await relaunch(h, log);
  lines = await log.lines();
  s.check("every cache still loads after the spam", !lines.some(l => l.includes("ignoring")), "a cache was ignored");
  await s.step("△ opens Largest", () => h.press("triangle"), { mode: "Largest" });
  for (let i = 0; i < 3 && s.state.sort !== "size"; i++) await s.step("L steps the sort back to size", () => h.press("l"), { mode: "Largest" });
  await s.step("△ △ goes back to the map", () => h.press("triangle", "triangle"), { mode: "Map", sort: "size" });
}

/** Kills the app at a random moment while an export writes its 15 MB report,
 * then checks the next launch: recovery runs, no partial report sits under
 * its real name, and no .tmp or .bak is left behind. */
async function crashSection(s: Suite, h: Human, log: Log, seed: number) {
  say("crash during export");
  const rng = new Rng(seed ^ 0xc4a5);
  for (let round = 1; round <= 4; round++) {
    if (!(await pressToRow(h, log, "Export"))) {
      s.fail(`round ${round}: the menu has Export report`, "not found");
      return;
    }
    await h.press("cross");
    await sleep(rng.uniform(0.2, 6.0));
    await log.expectLaunch();
    await vita(["cmd", `quit ${TITLE}`], false);
    await sleep(3);
    await vita(["launch", TITLE]);
    h.sent = 0;
    if (!(await log.waitFor(UP, 60))) {
      s.fail(`round ${round}: the app comes back after the kill`, "no frontend up");
      return;
    }
    await log.waitFor(LOADED, 600);
    await bringToFront(h, log);
    const listing = await vita(["ls", REPORTS], false);
    const stray = splitLines(listing).filter(halfWritten);
    s.check(`round ${round}: nothing half-written is left`, !stray.length, stray.join("; "));
    const names = [...new Set([...listing.matchAll(/(\d{4}-\d{2}-\d{2}\.(?:md|csv))/g)].map(m => m[1]))].sort();
    for (const name of names) {
      const local = join(log.dir, name);
      await vita(["get", `${REPORTS}/${name}`, local]);
      const text = readFileSync(local, "utf8");
      const ok = name.endsWith(".md")
        ? text.startsWith("# VitDirStat report") && text.endsWith("\n")
        : text.endsWith("\n") && text.split("\n")[0] === "path,size,category,subtype,owner";
      s.check(`round ${round}: ${name} is complete`, ok, "the file is cut short");
    }
    if (!(await log.waitFor(/loaded .*cache-ux0/, 60))) s.fail(`round ${round}: the caches still load`, "ux0's cache didn't load");
    await sleep(2);
  }
}

const MANY = 600;

/** Removes the stress folder this suite uploaded, and nothing else: only the
 * names it created. */
async function removeStress() {
  const route = await openRoute();
  try {
    const conn = await companion(route);
    const base = remote(STRESS);
    const names = [
      ...Array.from({ length: MANY }, (_, i) => `${base}/many/f${String(i).padStart(4, "0")}.bin`),
      ...[0, 1, 2].map(i => `${base}/few/big${i}.bin`),
    ];
    try {
      for (const name of names) await conn.dele(name).catch(() => {});
      for (const dir of [`${base}/many`, `${base}/few`, base]) await conn.rmd(dir).catch(() => {});
    } finally {
      await conn.quit().catch(() => {});
    }
  } finally {
    route.close();
  }
}

const rescan = (h: Human) => h.press("start", "right", "down", "cross");

/** A folder of 600 tiny files beside one of three large files, on uma0, which
 * rescans in moments. Opening each must stay within the lag limit. The folder
 * is removed afterwards; it's the only thing this suite deletes. */
async function stressSection(s: Suite, h: Human, log: Log) {
  say("stress loading");
  const route = await openRoute();
  try {
    const conn = await companion(route);
    const base = remote(STRESS);
    try {
      for (const dir of [base, `${base}/many`, `${base}/few`]) await conn.mkd(dir).catch(() => {});
      for (let i = 0; i < MANY; i++) await conn.stor(`${base}/many/f${String(i).padStart(4, "0")}.bin`, Buffer.alloc(512, "x"));
      for (let i = 0; i < 3; i++) await conn.stor(`${base}/few/big${i}.bin`, Buffer.alloc(8 << 20));
    } finally {
      await conn.quit().catch(() => {});
    }
  } catch (e) {
    if (e instanceof Fatal) throw e;
    s.fail("the stress folder uploads", e instanceof Error ? `${e.constructor.name}: ${e.message}` : String(e));
    route.close();
    await removeStress();
    return;
  }
  route.close();
  await relaunch(h, log);
  await s.step("R opens uma0", () => h.press("r"), { tab: "uma0" });
  await s.step("START, →↓, × rescans it", () => rescan(h), { menu: "closed" });
  if (!(await log.waitFor(/uma0: scan done/, 120))) {
    s.fail("uma0 rescans with the stress folder", "no scan done");
    return;
  }
  await sleep(2);
  try {
    await stressSteps(s, h, log);
  } finally {
    await removeStress();
  }
  await relaunch(h, log);
  await s.step("R opens uma0", () => h.press("r"), { tab: "uma0" });
  await s.step("a rescan drops the removed folder", () => rescan(h), { menu: "closed" });
  await log.waitFor(/uma0: scan done/, 120);
  await s.step("L comes back to ux0", () => h.press("l"), { tab: "ux0" });
}

/** Opens each stress folder and its Largest list; only frames from here on
 * count against the slow-frame check. */
async function stressSteps(s: Suite, h: Human, log: Log) {
  const started = (await log.lines()).length;
  for (let i = 0; i < 4 && !(s.state.selected ?? "").endsWith("VitDirStat-stress"); i++) {
    await s.step("→ looks for the stress folder", () => h.press("right"), { tab: "uma0" });
  }
  await s.step("× opens the stress folder", () => h.press("cross"), { view: "uma0:VitDirStat-stress" });
  for (let i = 0; i < 2; i++) {
    const child = s.state.selected ?? "";
    const name = child.slice(child.lastIndexOf("/") + 1);
    await s.step(`× opens ${name}`, () => h.press("cross"), { view: child });
    await s.shot(`stress-${name}`);
    await s.step("△ lists it in Largest", () => h.press("triangle"), { mode: "Largest" });
    await s.step("△ △ back to its map", () => h.press("triangle", "triangle"), { mode: "Map" });
    await s.step("○ goes back up", () => h.press("circle"), { view: "uma0:VitDirStat-stress" });
    await s.step("→ moves to the other folder", () => h.press("right"), { view: "uma0:VitDirStat-stress" });
  }
  const slow = (await log.lines()).slice(started).filter(l => l.includes("slow frame")).map(l => l.slice(0, 120));
  s.check("no slow frames while loading", !slow.length, slow.slice(0, 3).join("; "));
}

const starts = (prefix: string) => (v: string | undefined) => (v ?? "").startsWith(prefix);

async function main() {
  const { values } = parseArgs({
    options: {
      seed: { type: "string" },
      "skip-install": { type: "boolean", default: false },
      vpk: { type: "string", default: VPK },
      out: { type: "string", default: join(tmpdir(), "vitdirstat-e2e") },
      // The USB mode suite (test/e2e_usb.mts), against a usb-stub build.
      usb: { type: "boolean", default: false },
      // Off by default: it uploads a folder to uma0 and deletes it afterwards,
      // and deletes on the Vita need Liam's OK.
      stress: { type: "boolean", default: false },
    },
  });
  const seed = values.seed === undefined ? randomSeed() : Number(values.seed);
  const out = values.out;
  if (values.usb) return usb.main({ seed, skipInstall: values["skip-install"], vpk: values.vpk, out });
  mkdirSync(out, { recursive: true });
  say(`seed ${seed}; screens in ${out}`);

  // "dry": file operations only log their writes, so no press changes the
  // card. The flag goes back to how it was found when the run ends, however
  // it ends.
  protect();
  setTrace("dry\n");
  await vita(["cmd", `quit ${TITLE}`], false);
  if (!values["skip-install"]) await vita(["install", values.vpk]);
  const log = new Log();
  await log.expectLaunch();
  await startApp();
  if (!(await log.waitFor(UP, 60))) throw new Fatal("the app didn't come up; see " + LOG);
  if (!(await log.waitFor(LOADED, 600))) throw new Fatal("ux0 never finished loading or scanning");
  await sleep(2);

  const h = new Human(seed);
  await bringToFront(h, log);
  const s = new Suite(h, log, out);
  const isUx0Child = (v: string | undefined) => v !== undefined && v.startsWith("ux0:") && !v.includes("/") && v !== "ux0:";

  say("map and D-pad");
  await s.step("↑ settles on the top-left tile", () => h.press("up"), { tab: "ux0", view: "ux0:", mode: "Map", selected: isUx0Child });
  const first = s.state.selected ?? "";
  await s.step("→ moves to the next tile", () => h.press("right"), { selected: v => v !== first && starts("ux0:")(v) });
  await s.step("← comes back", () => h.press("left"), { selected: first });
  await s.step("× opens the folder", () => h.press("cross"), { view: first, mode: "Map" });
  await s.shot("map-folder");
  await s.step("○ goes up and keeps the folder selected", () => h.press("circle"), { view: "ux0:", selected: first });

  say("Largest view");
  await s.step("△ opens Largest on the same item", () => h.press("triangle"), { mode: "Largest", selected: first });
  await s.step("↓ moves down the list", () => h.press("down"), { mode: "Largest", selected: v => v !== first });
  await s.shot("largest");
  await s.step("△ △ goes on to Marked and back to the map", () => h.press("triangle", "triangle"), { mode: "Map" });

  say("touch");
  await s.step("tap selects a tile", () => h.tap(...MAP_RIGHT_TILE), { view: "ux0:", selected: starts("ux0:") });
  const tapped = s.state.selected ?? "";
  await s.step("tap again opens it", () => h.tap(...MAP_RIGHT_TILE), { view: tapped });
  await s.step("○ goes back up", () => h.press("circle"), { view: "ux0:" });
  const media = [SIDEBAR_X, LEGEND_ROW_TOP + 2 * 36 + 18] as const;
  await s.step("tapping Media in the legend solos it", () => h.tap(...media), { highlight: "Media" });
  await s.shot("solo-media");
  await s.step("tapping it again clears it", () => h.tap(...media), { highlight: "none" });

  say("device tabs");
  await s.step("R opens the next device", () => h.press("r"), { tab: v => v !== "ux0" && v !== "" });
  await s.step("L comes back to ux0", () => h.press("l"), { tab: "ux0" });
  await s.step("L from the first tab wraps to All", () => h.press("l"), { tab: "All", view: "" });
  await s.shot("all");
  await s.step("tapping the ux0 tab opens it", () => h.tap(730, 24), { tab: "ux0", view: "ux0:" });

  say("sidebar focus");
  await s.step("SELECT focuses the legend", () => h.press("select"), { focus: "Sidebar" });
  await s.step("↓ moves down the legend", () => h.press("down"), { legend: "Apps" });
  await s.step("↓ again", () => h.press("down"), { legend: "Media" });
  await s.step("× solos the row", () => h.press("cross"), { highlight: "Media", focus: "Sidebar" });
  await s.step("○ clears it and hands focus back", () => h.press("circle"), { highlight: "none", focus: "Main" });

  say("Start menu");
  const selected = s.state.selected ?? "";
  await s.step("START opens the menu on Details", () => h.press("start"), { menu: "Details:ux0" });
  await s.shot("menu");
  await s.step("× opens the selection's details", () => h.press("cross"), { menu: "closed", details: selected });
  await s.shot("details");
  await s.step("○ closes them", () => h.press("circle"), { details: "" });
  await s.step("START, →, → points the Device row at the next device", () => h.press("start", "right", "right"), {
    menu: v => starts("Device:")(v) && v !== "Device:ux0",
  });
  await s.step("× switches to it", () => h.press("cross"), { menu: "closed", tab: v => v !== "ux0" });
  await s.step("START opens the menu", () => h.press("start"), { menu: v => v !== "closed" });
  for (let i = 0; i < 20 && !(s.state.menu ?? "").startsWith("Export:"); i++) {
    await s.step("↓ toward Export report", () => h.press("down"), { menu: v => v !== "closed" });
  }
  await s.step("× on Export report starts an export", () => h.press("cross"), { menu: "closed" });
  // The export runs on its own thread, so its toast comes frames later. Later
  // sections must not start while it writes: its files would show up as
  // changes, and its thread competes for the CPU. The 15 MB CSV takes several
  // seconds on the Vita; 180 s leaves room for a busy card.
  const finished = await log.waitFor(/exported .*\.md and \.csv|can't export|export refused/, 180);
  const why = (await log.lines()).filter(l => /export (started|refused)|can't export/.test(l));
  s.check(
    "the export finishes",
    finished && !why.some(l => l.includes("refused") || l.includes("can't")),
    why.slice(-3).join("; ") || `no export line; toast=${JSON.stringify(s.state.toast)}`,
  );
  await s.shot("export-toast");
  await s.step("START, →, ← to ux0, × switches back", () => h.press("start", "right", "left", "cross"), {
    tab: "ux0",
    menu: "closed",
  });
  await s.step("START then ○ closes the menu", () => h.press("start", "circle"), { menu: "closed" });

  say("details of a file");
  await s.step("△ opens Largest", () => h.press("triangle"), { mode: "Largest" });
  for (let i = 0; i < 40 && s.state.kind !== "file"; i++) {
    await s.step("↓ looks for a file", () => h.press("down"), { mode: "Largest" });
  }
  if (s.state.kind === "file") {
    const path = s.state.selected ?? "";
    await s.step("× on a file opens its details", () => h.press("cross"), { details: path, mode: "Largest" });
    await s.shot("file-details");
    await s.step("○ closes them", () => h.press("circle"), { details: "", mode: "Largest" });
  } else s.fail("× on a file opens its details", "no file in the first 40 rows");
  await s.step("△ △ goes back to the map", () => h.press("triangle", "triangle"), { mode: "Map" });

  say("sorting");
  await s.step("△ opens Largest, sorted by size", () => h.press("triangle"), { mode: "Largest", sort: "size" });
  const sorted = s.state.selected ?? "";
  await s.step("L sorts by name and keeps the row", () => h.press("l"), { tab: "ux0", sort: "name", selected: sorted });
  await s.shot("sort-name");
  await s.step("R reverses it", () => h.press("r"), { tab: "ux0", sort: "name-desc", selected: sorted });
  const settings = join(log.dir, "settings.toml");
  await vita(["get", "ux0:data/VitDirStat/settings.toml", settings]);
  s.check("the sort is saved", readFileSync(settings, "utf8").includes('list_sort = "name-desc"'), "settings.toml has no list_sort line");
  await s.step("L sorts by date", () => h.press("l"), { tab: "ux0", sort: "date", selected: sorted });
  await s.shot("sort-date");
  await s.step("START, →, ↓ reaches the Sort row", () => h.press("start", "right", "down"), { menu: starts("Sort:") });
  await s.step("→ on it picks size", () => h.press("right"), { sort: "size", menu: starts("Sort:") });
  await s.step("× reverses it and leaves the menu open", () => h.press("cross"), { sort: "size-asc", menu: starts("Sort:") });
  await s.shot("sort-menu");
  await s.step("× again, then ○ closes the menu", () => h.press("cross", "circle"), { sort: "size", menu: "closed" });
  await s.step("△ △ goes back to the map", () => h.press("triangle", "triangle"), { mode: "Map" });
  await s.step("L on the map still switches tabs", () => h.press("l"), { tab: "All", sort: "size" });
  await s.step("R comes back to ux0", () => h.press("r"), { tab: "ux0" });

  say("marking");
  await s.step("△ △ opens the empty Marked view", () => h.press("triangle", "triangle"), {
    mode: "Marked",
    marked: "0",
    selected: "",
  });
  await s.shot("marked-empty");
  await s.step("△ goes back to the map", () => h.press("triangle"), { mode: "Map" });
  // Locked and uninstall-only items refuse a mark, so try tiles until one
  // takes it.
  for (let i = 0; i < 8; i++) {
    await s.step("□ tries to mark the selection", () => h.press("square"), { mode: "Map" });
    if (s.state.marked === "1" || s.state.details) break;
    await s.step("→ moves on", () => h.press("right"), { mode: "Map" });
  }
  if (s.state.details) await s.step("○ closes the lock details", () => h.press("circle"), { details: "" });
  if (s.state.marked === "1") {
    const path = s.state.selected ?? "";
    await s.shot("marked-tile");
    await s.step("△ △ lists it in Marked", () => h.press("triangle", "triangle"), { mode: "Marked", selected: path });
    await s.step("↓ reaches the Delete row", () => h.press("down"), { mode: "Marked", selected: "" });
    await s.shot("marked-list");
    await s.step("↑ and □ unmark it", () => h.press("up", "square"), { marked: "0" });
    await s.step("○ goes back to the map", () => h.press("circle"), { mode: "Map" });
  } else s.fail("□ marks an item", "none of the first tiles could be marked");

  await viewers.section(s, h, log);
  await archives.section(s, h, log);
  await fileopsSection(s, h, log, seed);
  await ftpSuite.section(s, h, log);
  await spamSection(s, h, log, seed);
  await crashSection(s, h, log, seed);
  if (values.stress) await stressSection(s, h, log);

  const listing = await vita(["ls", REPORTS], false);
  const today = [...listing.matchAll(/(\d{4}-\d{2}-\d{2})\.md/g)].map(m => m[1]);
  if (today.length && listing.includes(`${today.at(-1)}.csv`)) {
    s.passed += 1;
    say(`  pass  the report files exist (${today.at(-1)}.md and .csv)`);
  } else s.fail("the report files exist", listing || "no listing");

  say(`VitaCompanion over Tailnet: shared=${tailnetState(await log.lines()).shared ?? "unknown"}`);
  return report(s, seed);
}

if (import.meta.main) await runMain(main);
