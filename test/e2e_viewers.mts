// End-to-end tests of the read-only viewers on a real PS Vita.
//
// Opens files already on the card in the text, hex, param.sfo, image and
// audio viewers from the Start menu, with human-timed buttons and taps:
// scrolling, paging, zooming, pausing, backing out of the menu and changing
// its mind. The viewers only read, so nothing on the card changes; the suite
// lists the app's data folder before and after to show it.
//
// It opens the largest app's param.sfo and a binary file in it, then a text
// file, a picture and a sound found in the app's own scan cache (read once
// over FTP) and reached the way a person would: the device tabs, Largest
// lists and × into folders. A kind the card has none of is skipped. File
// names are looked up at run time and never written into the repo. The log
// is read at most once a second.
//
// Runs on its own or as a section of test/e2e.mts.
//
// Usage: node test/e2e_viewers.mts [--seed N] [--skip-install] [--vpk PATH] [--out DIR]
import { existsSync, mkdirSync, mkdtempSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { parseArgs } from "node:util";
import {
  Fatal,
  Human,
  LOADED,
  Log,
  Suite,
  TITLE,
  UP,
  VPK,
  fields,
  now,
  randomSeed,
  runMain,
  say,
  sleep,
  splitLines,
  vita,
  type Checker,
  type Hands,
  type LogReader,
  type State,
} from "./device.mts";
import { protect, setTrace } from "./traceflag.mts";

const DATA = "ux0:data/VitDirStat";
const MAX_ROWS = 48;
// The app's Largest list keeps this many rows (app.rs LARGEST_ROWS).
const LARGEST_ROWS = 300;
// Devices in tab order, as the header lists them.
export const TABS = ["ux0", "uma0", "imc0", "xmc0", "grw0", "ur0"];
// Retail apps keep their files encrypted on the card, so a picture or text
// file there opens in hex, not in its own viewer.
export const ENCRYPTED = /^\w+:(app|patch|addcont)\/(PCS[A-H]\d{5}|V[CL](JS|JM|AS)\d{5})(\/|$)/;
export const TEXT = /\.(txt|xml|ini|cfg|json|lua|md|log|csv|yml|yaml)$/i;
export const IMAGE = /\.(png|jpe?g|bmp)$/i;
export const AUDIO = /\.(mp3|ogg|flac|wav|m4a)$/i;

export const NO_NODE = 0xffffffff;

interface Node {
  size: number;
  allocated: number;
  parent: number;
  first: number;
  next: number;
  nameAt: number;
  nameLen: number;
  kind: number;
}

/** A scan cache (crates/vitdirstat-core/src/snapshot.rs, version 2): the
 * same tree, ids and sizes the app shows. */
export class Card {
  private names: Buffer;
  nodes: Node[];
  private paths = new Map<number, string>();
  private bySize: Map<string, number> | null = null;

  constructor(names: Buffer, nodes: Node[]) {
    this.names = names;
    this.nodes = nodes;
  }

  get length() {
    return this.nodes.length;
  }

  name(i: number) {
    const n = this.nodes[i];
    return this.names.toString("utf8", n.nameAt, n.nameAt + n.nameLen);
  }

  parent(i: number) {
    const p = this.nodes[i].parent;
    return p === NO_NODE ? null : p;
  }

  *children(i: number) {
    for (let c = this.nodes[i].first; c !== NO_NODE; c = this.nodes[c].next) yield c;
  }

  isDir(i: number) {
    return this.nodes[i].kind === 0;
  }

  /** The app's default metric: space on disk. */
  measure(i: number) {
    return this.nodes[i].allocated;
  }

  /** Every node's measure by path, built once. */
  sizes() {
    this.bySize ??= new Map(this.nodes.map((_, i) => [this.path(i), this.measure(i)]));
    return this.bySize;
  }

  /** As the app's trace prints it: `ux0:`, `ux0:app`, `ux0:app/X`. */
  path(i: number): string {
    const known = this.paths.get(i);
    if (known !== undefined) return known;
    const p = this.parent(i);
    let out = this.name(i);
    if (p !== null) {
      const base = this.path(p);
      out = base.endsWith(":") ? base + out : `${base}/${out}`;
    }
    this.paths.set(i, out);
    return out;
  }
}

const RECORD = 41;

/** A Card from a cache file's bytes, or null if it isn't one. */
export function parseCache(data: Buffer) {
  if (data.length < 50 || data.toString("latin1", 0, 4) !== "VDSC" || data.readUInt16LE(4) !== 2) return null;
  let at = 6 + 8 * 4;
  const count = data.readUInt32LE(at + 4);
  const namesLen = data.readUInt32LE(at + 8);
  at += 12;
  const names = data.subarray(at, at + namesLen);
  at += namesLen;
  if (at + count * RECORD > data.length) return null;
  const nodes: Node[] = [];
  for (let k = 0; k < count; k++, at += RECORD) {
    nodes.push({
      size: Number(data.readBigUInt64LE(at)),
      allocated: Number(data.readBigUInt64LE(at + 8)),
      parent: data.readUInt32LE(at + 16),
      first: data.readUInt32LE(at + 20),
      next: data.readUInt32LE(at + 24),
      nameAt: data.readUInt32LE(at + 32),
      nameLen: data.readUInt16LE(at + 36),
      kind: data.readUInt8(at + 38),
    });
  }
  return new Card(names, nodes);
}

export type Cards = { [device: string]: Card };

/** Each device's cache, one FTP get per file, read-only. */
async function fetchCardsFromVita() {
  const cards: Cards = {};
  const folder = mkdtempSync(join(tmpdir(), "vitdirstat-cards-"));
  // `get` retries a missing file for minutes, so only ask for caches that exist.
  const there = await vita(["ls", DATA]);
  for (const dev of TABS) {
    if (!there.includes(`cache-${dev}.bin`)) continue;
    const local = join(folder, `${dev}.bin`);
    await vita(["get", `${DATA}/cache-${dev}.bin`, local], false);
    if (!existsSync(local)) continue;
    const card = parseCache(readFileSync(local));
    if (card) cards[dev] = card;
  }
  return cards;
}

/** What the host tests swap out. */
export const env = {
  fetchCards: fetchCardsFromVita,
  lineTimeout: 30,
};

/** The app's Largest rows for `view`: every node below it, biggest first,
 * ties to the lower id, nothing of size 0 (app.rs largest). */
export function largest(card: Card, view: number, limit = LARGEST_ROWS) {
  const found: number[] = [];
  const stack = [...card.children(view)];
  while (stack.length) {
    const i = stack.pop()!;
    if (card.nodes[i].kind === 2 || card.measure(i) === 0) continue;
    found.push(i);
    stack.push(...card.children(i));
  }
  found.sort((a, b) => card.measure(b) - card.measure(a) || a - b);
  return found.slice(0, limit);
}

type Steps = [node: number, rank: number][];

/** Finds files the app can reach from a device's root with Largest lists
 * alone: at each step, the deepest folder on the way (or the file itself)
 * that a view's list shows, then × into it. */
export class Planner {
  card: Card;
  private limit: number;
  // The device's root folder is the tree's first node.
  root = 0;
  private cache = new Map<number, [number[], Map<number, number>]>();

  constructor(card: Card, limit = LARGEST_ROWS) {
    this.card = card;
    this.limit = limit;
  }

  rows(view: number) {
    let rows = this.cache.get(view);
    if (!rows) {
      const ranks = largest(this.card, view, this.limit);
      rows = [ranks, new Map(ranks.map((n, r) => [n, r]))];
      this.cache.set(view, rows);
    }
    return rows;
  }

  /** [[node, rank in its view's list], ...] ending at `target`, or null when
   * some step is past the list's last row. */
  route(target: number): Steps | null {
    const chain: number[] = [];
    for (let i: number | null = target; i !== null; i = this.card.parent(i)) chain.push(i);
    chain.reverse();
    const steps: Steps = [];
    let view = chain[0];
    let at = 0;
    while (view !== target) {
      const [, rank] = this.rows(view);
      const k = chain.findLastIndex((n, j) => j > at && rank.has(n));
      if (k < 0) return null;
      steps.push([chain[k], rank.get(chain[k])!]);
      view = chain[k];
      at = k;
    }
    return steps;
  }

  /** The reachable file matching `pattern`, at least `minSize` bytes on
   * disk, with the fewest presses. */
  best(pattern: RegExp, skip: RegExp | null = ENCRYPTED, minSize = 1) {
    let found: [cost: number, target: number, steps: Steps] | null = null;
    for (let i = 0; i < this.card.length; i++) {
      if (this.card.isDir(i) || this.card.measure(i) < minSize || !pattern.test(this.card.name(i))) continue;
      if (skip?.test(this.card.path(i))) continue;
      const steps = this.route(i);
      if (steps === null) continue;
      const cost = steps.reduce((sum, [, r]) => sum + r, 0) + 4 * steps.length;
      if (found === null || cost < found[0]) found = [cost, i, steps];
    }
    return found;
  }
}

/** [device, planner, target, steps] for the cheapest reachable file on any
 * device, or null when no device has one. */
export function plan(cards: Cards, pattern: RegExp, skip: RegExp | null = ENCRYPTED, minSize = 1) {
  let best: [number, string, Planner, number, Steps] | null = null;
  for (const [dev, card] of Object.entries(cards)) {
    const p = new Planner(card);
    const found = p.best(pattern, skip, minSize);
    if (found && (best === null || found[0] < best[0])) best = [found[0], dev, p, found[1], found[2]];
  }
  return best && ([best[1], best[2], best[3], best[4]] as const);
}

/** Whether any device has a file matching `pattern` at all. */
export function hasFile(cards: Cards, pattern: RegExp) {
  return Object.values(cards).some(c => c.nodes.some((_, i) => !c.isDir(i) && pattern.test(c.name(i))));
}

// VitaCompanion runs at most 32 commands per line and rejects a longer chain
// whole, answering "Error: Too many chained commands." with a zero exit. A
// press is four commands, so a chain holds eight.
const CHAIN_PRESSES = 32 / 4;

/** `n` presses of `button` in quick runs, the way a person taps through a
 * list, then their state lines read with one log pull a second. */
export async function burst(s: Checker, h: Hands, log: LogReader, button: string, n: number) {
  const seen: State[] = [];
  while (n > 0) {
    const k = Math.min(n, CHAIN_PRESSES);
    const chain = Array.from(
      { length: k },
      () => `press ${button};wait ${h.rng.int(45, 70)}ms;release ${button};wait ${h.rng.int(70, 110)}ms`,
    ).join(";");
    const reply = await vita(["cmd", chain]);
    if (reply.includes("Error")) throw new Fatal(`VitaCompanion refused ${k} presses of ${button}: ${reply.trim()}`);
    h.sent += k;
    n -= k;
    const got = await waitLines(s, log, k, env.lineTimeout);
    if (got.length < k) say(`  note  the app answered ${got.length} of ${k} presses of ${button} within ${env.lineTimeout} s`);
    seen.push(...got);
  }
  return seen;
}

/** Reads `n` new state lines, polling the log once a second. */
async function waitLines(s: Checker, log: LogReader, n: number, timeout = env.lineTimeout) {
  const deadline = now() + timeout;
  let lines: string[] = [];
  while (now() < deadline) {
    lines = await uiLines(log);
    if (lines.length >= log.seen + n) break;
    await sleep(1);
  }
  const fresh = lines.slice(log.seen, log.seen + n).map(fields);
  log.seen += fresh.length;
  if (fresh.length) s.state = fresh.at(-1)!;
  return fresh;
}

/** `top`, `zoom`, `playing` and the like from the trace's viewer value,
 * such as "Text:a.log top=1 rows=6806"; null if absent. */
export function viewerField(viewer: string | undefined, key: string) {
  return new RegExp(`\\b${key}=(\\S+)`).exec(viewer ?? "")?.[1] ?? null;
}

/** A skip when the card has no such file; a failure when it has one the walk
 * didn't reach. */
export function skipOrFail(s: Checker, path: string | null | false, what: string) {
  if (path === null) say(`  skip  the card has no ${what}`);
  else {
    const article = "aeiou".includes(what[0].toLowerCase()) ? "an" : "a";
    s.fail(`reach ${article} ${what}`, "the card has one, but the walk didn't get to it");
  }
}

/** R or L until the header's device tab is `dev`. */
async function toTab(s: Checker, h: Hands, log: LogReader, dev: string) {
  for (let i = 0; i < TABS.length + 2; i++) {
    const tab = s.state.tab;
    if (tab === dev) return true;
    const here = tab !== undefined && TABS.includes(tab) ? TABS.indexOf(tab) : 0;
    await h.press(TABS.indexOf(dev) > here ? "r" : "l");
    await state(s, log);
  }
  return s.state.tab === dev;
}

const other = (direction: string) => (direction === "down" ? "up" : "down");

/** Finds `target` in the open Largest list from where the app really is.
 * The list is biggest first, so the cached size of the row on screen says
 * which way to go; rows the cache doesn't know, such as files a rescan just
 * added, count as bigger. Reads the rows passed from the trace, a few
 * presses at a time. */
async function seek(s: Checker, h: Hands, log: LogReader, card: Card, target: string, presses = 60) {
  const sizes = card.sizes();
  const want = sizes.get(target) ?? 0;
  let used = 0;
  let flipped = false;
  let direction: string | null = null;
  while (used < presses) {
    const here = s.state.selected;
    if (here === target) return true;
    const size = here === undefined ? undefined : sizes.get(here);
    const guess = size === undefined || size >= want ? "down" : "up";
    if (direction === null || !flipped) direction = guess;
    const passed = (await burst(s, h, log, direction, 5)).map(f => f.selected);
    used += 5;
    if (passed.includes(target)) {
      for (let i = 0; i < 6; i++) {
        if (s.state.selected === target) return true;
        await h.press(other(direction));
        await state(s, log);
      }
      return s.state.selected === target;
    }
    if (new Set(passed).size <= 1 && passed.length && passed.at(-1) === here) {
      // The end of the list: the target is the other way.
      if (flipped) return false;
      direction = other(direction);
      flipped = true;
    }
  }
  return false;
}

/** Drives the app along a planned route: △ into Largest, ↓ or ↑ to the row,
 * × into a folder; the last step leaves the file selected. The planned row
 * is a first guess; where the app really is decides the rest (see seek). */
async function follow(s: Checker, h: Hands, log: LogReader, card: Card, planner: Planner, steps: Steps) {
  let view = planner.root;
  for (const [k, [node, rank]] of steps.entries()) {
    if (s.state.mode !== "Largest") {
      await h.press("triangle");
      await state(s, log);
    }
    const [rows] = planner.rows(view);
    const here = Math.max(0, rows.findIndex(n => card.path(n) === s.state.selected));
    const delta = rank - here;
    if (delta) await burst(s, h, log, delta > 0 ? "down" : "up", Math.abs(delta));
    const target = card.path(node);
    if (s.state.selected !== target && !(await seek(s, h, log, card, target))) return false;
    if (k < steps.length - 1) {
      await h.press("cross");
      if ((await state(s, log)).view !== target) return false;
    }
    view = node;
  }
  return true;
}

/** Waits, reading the log once a second, until no scan or rescan is
 * running, so the caches match the tree the app shows. */
export async function waitForScans(log: Pick<LogReader, "lines">, timeout = 300) {
  const start = /\] (rescan \S+$|rescan .* after a file operation|\S+ is still scanning)/;
  const end = /\] (rescanned |\S+ scan done|\S+ changed during the rescan|\S+ scan stopped)/;
  const deadline = now() + timeout;
  while (now() < deadline) {
    const lines = await log.lines();
    if (lines.findLastIndex(l => start.test(l)) <= lines.findLastIndex(l => end.test(l))) return true;
    await sleep(1);
  }
  return false;
}

/** Selects a reachable file matching `pattern` in a Largest list. Returns
 * its path, null when the card has no such file, or false when one exists
 * but the app couldn't be driven to it. Prints the target and, on a miss,
 * where the walk stopped. */
export async function reach(
  s: Checker,
  h: Hands,
  log: LogReader,
  cards: Cards,
  pattern: RegExp,
  skip: RegExp | null = ENCRYPTED,
  minSize = 1,
) {
  const found = plan(cards, pattern, skip, minSize);
  if (!found) return hasFile(cards, pattern) ? false : null;
  const [dev, planner, target, steps] = found;
  const path = planner.card.path(target);
  say(`  walk  to ${path} on ${dev}: ` + steps.map(([n, r]) => `${planner.card.path(n)} at row ${r}`).join(", "));
  if ((await home(s, h, log)) && (await toTab(s, h, log, dev)) && (await follow(s, h, log, planner.card, planner, steps))) {
    return path;
  }
  const st = s.state;
  say(
    `  walk  stopped at tab=${st.tab} view=${JSON.stringify(st.view)} mode=${st.mode} selected=${JSON.stringify(st.selected)}`,
  );
  return false;
}

// Files the app rewrites on its own: its log and the last session's, the
// scan caches a rescan saves, and the reports and trace folders.
const OWN_FILES = /^(log(\.1)?\.txt|cache-\w+\.bin|reports|trace)$/;
// An FTP LIST entry: permissions, then the rest, ending in the name.
const LS_ENTRY = /^[-dl][-rwxsStT]{9}\s+\S.*\s(\S+)$/;

/** The app's data folder without the files it rewrites itself, to show
 * nothing else changed. A failed read stops the run (vita retries reads for
 * a few minutes first), and anything that isn't an entry, such as a stray
 * status line, is left out rather than compared. */
export async function listing(lines?: string[]) {
  lines ??= splitLines(await vita(["ls", DATA]));
  return lines
    .map(l => LS_ENTRY.exec(l.trimEnd()))
    .filter(m => m !== null && !OWN_FILES.test(m[1]))
    .map(m => m![0])
    .sort();
}

/** The lines that differ between two listings, as "- gone" and "+ new". */
export function listingChange(before: string[], after: string[]) {
  const gone = before.filter(l => !after.includes(l)).map(l => `- ${l}`);
  const added = after.filter(l => !before.includes(l)).map(l => `+ ${l}`);
  return [...gone, ...added].join("; ") || "the same lines in another order";
}

export async function state(s: Checker, log: LogReader, n = 1) {
  s.state = await log.nextState(n);
  return s.state;
}

/** Puts the app back at the device root on the map, from wherever a section
 * left it: closes a menu, viewer, confirm or file operation screen with ○,
 * hands focus back from the sidebar, leaves Largest and Marked with △, then
 * goes up with ○. */
export async function home(s: Checker, h: Hands, log: LogReader, tries = 16) {
  for (let i = 0; i < tries; i++) {
    const st = s.state;
    const view = st.view ?? "";
    if ((st.menu ?? "closed") !== "closed" || st.viewer || st.confirm || !["none", ""].includes(st.ops ?? "none")) {
      await h.press("circle");
    } else if ((st.focus ?? "Main") !== "Main") await h.press("select");
    else if ((st.mode ?? "Map") !== "Map") await h.press("triangle");
    else if (view.includes(":") && !view.endsWith(":")) await h.press("circle");
    else if ((st.tab ?? "ux0") !== "ux0") await h.press("l");
    else if (st.view !== "ux0:") await h.press("circle");
    else return true;
    await state(s, log);
  }
  return s.state.view === "ux0:" && s.state.mode === "Map";
}

/** ○ until the map shows ux0:, from any screen. */
async function toRoot(s: Checker, h: Hands, log: LogReader) {
  if (!Object.keys(s.state).length) {
    await h.press("circle");
    await state(s, log);
  }
  return home(s, h, log);
}

async function uiLines(log: LogReader) {
  return (await log.lines()).filter(l => l.includes("] ui: "));
}

const INVERSE: { [direction: string]: string } = { left: "right", right: "left", up: "down", down: "up" };

/** Presses `moves` with human timing, then reads all their state lines with
 * one log pull. */
async function runAndRead(s: Checker, h: Hands, log: LogReader, moves: string[]) {
  await h.press(...moves);
  return (await waitLines(s, log, moves.length)).map(f => f.selected);
}

/** Walks the map's tiles in a snake, a row at a time, until `target` is
 * selected. If it went by inside a run, steps back along the run. */
async function sweepMap(s: Checker, h: Hands, log: LogReader, target: string, width = 10, rows = 10) {
  if (s.state.mode !== "Map") return false;
  await h.press("up");
  await state(s, log);
  for (let i = 0; i < width; i++) {
    await h.press("left");
    await state(s, log);
    if (s.state.selected === target) return true;
  }
  for (let row = 0; row < rows; row++) {
    // Both ways along the row: a step down can land mid-row.
    for (const [direction, count] of [
      ["right", width],
      ["left", 2 * width],
    ] as const) {
      const seen = await runAndRead(s, h, log, Array(count).fill(direction));
      if (seen.includes(target)) {
        // A press at the edge doesn't move, so step back one at a time until
        // the target is selected again.
        for (let i = 0; i < count; i++) {
          if (s.state.selected === target) break;
          await h.press(INVERSE[direction]);
          await state(s, log);
        }
        return s.state.selected === target;
      }
    }
    const before = s.state.selected;
    await h.press("down");
    if ((await state(s, log)).selected === target) return true;
    if (s.state.selected === before) return false;
  }
  return false;
}

/** START, ↓ to the row, ×. The row comes right after Details. */
async function openFromMenu(s: Checker, h: Hands, name: string, viewerKind: string, row = "Open") {
  await s.step(`START opens the menu on ${name}`, () => h.press("start"), { menu: v => (v ?? "").startsWith("Details:") });
  await s.step(`↓ moves to ${row}`, () => h.press("down"), { menu: v => (v ?? "").startsWith(`Files(${row}):`) });
  await s.step(`× opens ${name}`, () => h.press("cross"), { menu: "closed", viewer: v => Boolean(v) });
  // The file loads on the next frame; SELECT, which the viewers ignore,
  // reads the settled state.
  await s.step(`${name} shows in its viewer`, () => h.press("select"), {
    viewer: v => (v ?? "").startsWith(viewerKind ? `${viewerKind}:` : "") && !(v ?? "").includes("loading"),
  });
}

/** ↓ through the open folder's Largest list until the selected row's path
 * matches `pattern`; returns that path or null. */
async function findInLargest(s: Checker, h: Hands, log: LogReader, pattern: RegExp, run = 8) {
  if (s.state.mode !== "Largest") {
    await h.press("triangle");
    await state(s, log);
  }
  for (let i = 0; i < MAX_ROWS / run; i++) {
    if (pattern.test(s.state.selected ?? "")) return s.state.selected!;
    const seen = await runAndRead(s, h, log, Array(run).fill("down"));
    const hits = seen.filter(p => pattern.test(p ?? ""));
    if (hits.length) {
      for (let j = 0; j < run; j++) {
        if (s.state.selected === hits[0]) break;
        await h.press("up");
        await state(s, log);
      }
      return s.state.selected === hits[0] ? hits[0]! : null;
    }
    if (new Set(seen).size === 1) return null;
  }
  return null;
}

/** Runs the viewer steps and always ends on the map at ux0:. */
export async function section(s: Checker, h: Hands, log: LogReader) {
  try {
    await viewers(s, h, log);
  } finally {
    if (!(await home(s, h, log))) s.fail("the app is back on the map at ux0:", `view=${s.state.view} mode=${s.state.mode}`);
  }
}

const starts = (prefix: string) => (v: string | undefined) => (v ?? "").startsWith(prefix);

/** Opens files the card has, found at run time: the largest app's
 * param.sfo, then a text file, a picture, a sound and a binary file from that
 * app's Largest list. Their names come from the trace, never the repo. */
async function viewers(s: Checker, h: Hands, log: LogReader) {
  say("viewers");
  const before = await listing();
  if (!(await toRoot(s, h, log))) {
    s.fail("go back to ux0:", "○ didn't reach the device");
    return;
  }
  if (!(await sweepMap(s, h, log, "ux0:app"))) {
    s.fail("find ux0:app on the map", s.state.selected ?? "");
    return;
  }
  await s.step("× opens ux0:app", () => h.press("cross"), { view: "ux0:app" });
  await s.step("↑ selects the largest app", () => h.press("up"), { selected: starts("ux0:app/") });
  const app = s.state.selected ?? "";

  // param.sfo, from the app folder's menu.
  await s.step("START then ○ changes its mind", () => h.press("start", "circle"), { menu: "closed", viewer: null });
  await openFromMenu(s, h, "the app's param.sfo", "Sfo", "ShowSfo");
  await s.shot("viewer-sfo");
  await s.step("↓ moves down the keys", () => h.press("down"), { viewer: v => (v ?? "").includes("index=1") });
  await s.step("↑ comes back", () => h.press("up"), { viewer: v => (v ?? "").includes("index=0") });
  await s.step("○ closes it", () => h.press("circle"), { viewer: null });

  await s.step("× opens the app folder", () => h.press("cross"), { view: app });

  // Hex: the biggest file that isn't text, a picture or a sound.
  let path = await findInLargest(s, h, log, /[^/]\.(bin|dat|self|suprx|cpk|psarc|pak|arc|obb)$/i);
  if (path) {
    await openFromMenu(s, h, "a binary file", "Hex");
    await s.shot("viewer-hex");
    await s.step("↓ moves the cursor", () => h.press("down"), { viewer: v => (v ?? "").includes("cursor=1") });
    await s.step("→ pages down", () => h.press("right"), { viewer: v => /cursor=\d{2}/.test(v ?? "") });
    await s.step("← and ↑ come back", () => h.press("left", "up"), { viewer: v => (v ?? "").includes("cursor=0") });
    await s.step("○ closes it", () => h.press("circle"), { viewer: null });
  } else say("  skip  no binary file in the app's Largest rows");

  // Text, a picture and a sound: found in the app's own scan cache, then
  // reached through the device tabs and Largest lists.
  if (!(await waitForScans(log))) say("  note  a scan was still running after 5 minutes; the caches may lag the app");
  const cards = await env.fetchCards();

  let reached = await reach(s, h, log, cards, TEXT);
  if (reached) {
    const tab = s.state.tab ?? "";
    await openFromMenu(s, h, "a text file", "Text");
    await s.shot("viewer-text");
    await s.step("↓ scrolls a line", () => h.press("down"), { viewer: starts("Text:") });
    // A page down then a page up comes back to the same line; it doesn't
    // snap to the top (app/viewer.rs press, ← and →).
    const top = viewerField(s.state.viewer, "top");
    await s.step("→ pages down", () => h.press("right"), { viewer: starts("Text:") });
    await s.step("← pages back up", () => h.press("left"), { viewer: v => viewerField(v, "top") === top });
    await s.step(
      "a double tap on the lower half pages twice",
      async () => {
        await h.tap(480, 420);
        await h.tap(480, 420);
      },
      { viewer: starts("Text:") },
    );
    await s.step("L and R don't switch tabs under the viewer", () => h.press("r", "l"), { tab, viewer: starts("Text:") });
    await s.step("○ closes the viewer", () => h.press("circle"), { viewer: null });
  } else skipOrFail(s, reached, "text file");

  reached = await reach(s, h, log, cards, IMAGE);
  if (reached) {
    // The bytes pick the viewer, so a picture that isn't really one opens in
    // hex, which is right.
    await openFromMenu(s, h, "a picture", "");
    if ((s.state.viewer ?? "").startsWith("Image:")) {
      await s.shot("viewer-image-fit");
      // △ steps Fit (0), 100% (1), 200% (2) and round again, whatever the
      // picture's size.
      await s.step("△ zooms to 100%", () => h.press("triangle"), { viewer: v => viewerField(v, "zoom") === "1" });
      await s.step("→ ↓ move the picture", () => h.press("right", "down"), { viewer: v => viewerField(v, "zoom") === "1" });
      await s.shot("viewer-image-zoom");
      await s.step("△ △ goes to 200% and back to Fit", () => h.press("triangle", "triangle"), {
        viewer: v => viewerField(v, "zoom") === "0",
      });
    } else {
      say(`  note  the picture's bytes aren't an image, so it opened as ${(s.state.viewer ?? "").split(":")[0]}`);
    }
    await s.step("○ closes it", () => h.press("circle"), { viewer: null });
  } else skipOrFail(s, reached, "picture");

  // At least 256 KiB, a few seconds of sound, so it doesn't end before ×.
  reached = await reach(s, h, log, cards, AUDIO, ENCRYPTED, 256 << 10);
  if (reached) {
    await openFromMenu(s, h, "a sound", "Audio");
    // × flips playing, and a sound that already ended starts again, so each
    // × is checked against the state just before it. The screenshot waits
    // until after: it takes seconds, and a short clip can end in that time.
    let was = viewerField(s.state.viewer, "playing");
    await s.step("× pauses", () => h.press("cross"), { viewer: v => ![null, was].includes(viewerField(v, "playing")) });
    was = viewerField(s.state.viewer, "playing");
    await s.step("× plays again", () => h.press("cross"), { viewer: v => ![null, was].includes(viewerField(v, "playing")) });
    await s.shot("viewer-audio");
    await s.step("○ stops and closes", () => h.press("circle"), { viewer: null });
  } else skipOrFail(s, reached, "sound");

  const lines = await log.lines();
  s.check(
    "no viewer failed to open",
    !lines.some(l => l.includes("viewer: ") && l.includes(" failed: ")),
    lines.filter(l => l.includes(" failed: ")).join("; "),
  );
  s.check("nothing panicked", !lines.some(l => l.includes("panic")), "a panic is in the log");
  const after = await listing();
  s.check("the card's data folder is unchanged", after.join("\n") === before.join("\n"), listingChange(before, after));
  await toRoot(s, h, log);
}

/** Installs and launches the app for a suite run on its own, with the trace
 * flag as `flag` until the run ends, however it ends. */
export async function launchAlone(flag: string, skipInstall: boolean, vpk: string) {
  protect();
  setTrace(flag);
  await vita(["cmd", `quit ${TITLE}`], false);
  if (!skipInstall) await vita(["install", vpk]);
  await vita(["launch", TITLE]);
  // Until the new run writes its first line, the log still ends with the last
  // run's "frontend up".
  await sleep(8);
  const log = new Log();
  if (!(await log.waitFor(UP, 60)) || !(await log.waitFor(LOADED, 600))) throw new Fatal("the app didn't come up");
  await sleep(2);
  return log;
}

export function suiteArgs(out: string) {
  const { values } = parseArgs({
    options: {
      seed: { type: "string" },
      "skip-install": { type: "boolean", default: false },
      vpk: { type: "string", default: VPK },
      out: { type: "string", default: join(tmpdir(), out) },
    },
  });
  const args = { seed: values.seed === undefined ? randomSeed() : Number(values.seed), skipInstall: values["skip-install"], vpk: values.vpk, out: values.out };
  mkdirSync(args.out, { recursive: true });
  say(`seed ${args.seed}; screens in ${args.out}`);
  return args;
}

if (import.meta.main) {
  await runMain(async () => {
    const args = suiteArgs("vitdirstat-e2e-viewers");
    const log = await launchAlone("trace\n", args.skipInstall, args.vpk);
    const h = new Human(args.seed);
    const s = new Suite(h, log, args.out);
    await section(s, h, log);
    say(`${s.passed} passed, ${s.failed.length} failed, max lag ${s.maxLag} ms`);
    return s.failed.length ? 1 : 0;
  });
}
