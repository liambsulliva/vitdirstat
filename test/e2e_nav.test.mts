// Host tests for the device suites' navigation helpers, against a fake app
// that answers presses the way VitDirStat's trace line does. No Vita needed.
//
// Usage: node --test test/e2e_nav.test.mts
import assert from "node:assert/strict";
import { afterEach, beforeEach, describe, it } from "node:test";
import { Fatal, Rng, fields, io, type Checker, type Expect, type Hands, type LogReader, type State } from "./device.mts";
import * as ea from "./e2e_archives.mts";
import * as ev from "./e2e_viewers.mts";

type AppState = { [key: string]: string };

/** The parts of the app's state the helpers read, moved by buttons. */
class FakeApp {
  st: AppState;
  lines: AppState[] = [];

  constructor(state: AppState = {}) {
    this.st = { view: "ux0:", mode: "Map", menu: "closed", focus: "Main", ops: "none", selected: "ux0:app", ...state };
  }

  press(b: string) {
    const st = this.st;
    if (st.viewer || st.confirm) {
      if (b === "circle") {
        delete st.viewer;
        delete st.confirm;
      }
    } else if (st.ops !== "none") {
      if (b === "circle") st.ops = "none";
    } else if (st.menu !== "closed") {
      if (b === "circle" || b === "start") st.menu = "closed";
    } else if (b === "select") st.focus = st.focus === "Main" ? "Sidebar" : "Main";
    else if (st.focus === "Sidebar") {
      // The sidebar keeps every other press.
    } else if (b === "triangle") st.mode = ({ Map: "Largest", Largest: "Marked", Marked: "Map" } as AppState)[st.mode];
    else if (b === "circle") {
      if (st.mode === "Marked") st.mode = "Map";
      else if (st.view !== "ux0:") st.view = st.view.includes("/") ? st.view.slice(0, st.view.lastIndexOf("/")) : "ux0:";
    }
    this.lines.push({ ...st });
  }
}

interface Presses {
  press(b: string): void;
}

class FakeHuman implements Hands {
  sent = 0;
  rng = new Rng(7);
  private app: Presses;

  constructor(app: Presses) {
    this.app = app;
  }

  async press(...buttons: string[]) {
    for (const b of buttons) {
      this.app.press(b);
      this.sent += 1;
    }
  }

  async tap() {
    this.sent += 1;
  }

  async pause() {}
}

class FakeLog implements LogReader {
  seen = 0;
  private app: { lines: AppState[] };
  // No log lines: no scan running, nothing in the trace.
  lines = async (): Promise<string[]> => [];

  constructor(app: { lines: AppState[] }) {
    this.app = app;
  }

  async nextState() {
    this.seen = this.app.lines.length;
    return { ...this.app.lines.at(-1) } as State;
  }
}

class FakeSuite implements Checker {
  state: State = {};
  failed: string[] = [];
  passed = 0;

  async step(name: string, gesture: () => Promise<unknown>, expect: Expect = {}) {
    void name;
    void gesture;
    void expect;
    throw new Error("no steps in this fake");
  }

  fail(name: string) {
    this.failed.push(name);
  }

  check(name: string, ok: boolean) {
    if (ok) this.passed += 1;
    else this.failed.push(name);
  }

  async shot() {}
}

function rig(state: AppState = {}) {
  const app = new FakeApp(state);
  const s = new FakeSuite();
  s.state = { ...app.st };
  return { app, s, h: new FakeHuman(app), log: new FakeLog(app) };
}

const quiet = () => {
  const said: string[] = [];
  io.say = text => void said.push(text);
  return said;
};

const realIo = { ...io };
const realEv = { ...ev.env };
const realEa = { ...ea.env };
beforeEach(() => quiet());
afterEach(() => {
  Object.assign(io, realIo);
  Object.assign(ev.env, realEv);
  Object.assign(ea.env, realEa);
});

describe("home", () => {
  it("comes home from every screen", async () => {
    const cases: AppState[] = [
      { mode: "Largest" },
      { mode: "Marked" },
      { menu: "Details:ux0" },
      { viewer: "Hex:x top=0" },
      { confirm: "Install:reading" },
      { ops: "Dest:Extract:ux0:" },
      { focus: "Sidebar", mode: "Largest" },
      { view: "ux0:app/ABCD00001/sce_sys", mode: "Largest", menu: "Open:ux0" },
    ];
    for (const c of cases) {
      const { app, s, h, log } = rig(c);
      assert.ok(await ev.home(s, h, log), JSON.stringify(c));
      assert.deepEqual([app.st.view, app.st.mode, app.st.menu], ["ux0:", "Map", "closed"], JSON.stringify(c));
    }
  });

  it("presses nothing when it's already there", async () => {
    const { s, h, log } = rig();
    assert.ok(await ev.home(s, h, log));
    assert.equal(h.sent, 0);
  });
});

// A made-up card, written in the scan cache's own format.
const FILE = 1;
const DIR = 0;

/** A version 2 scan cache for `entries`: [path, size] pairs, where a path
 * ending in "/" is a folder. Folders get the sum of what's below. */
function cacheBytes(entries: [string, number][]) {
  let names = "";
  const nodes: { size: number; parent: number; first: number; next: number; at: number; len: number; kind: number }[] = [];
  const index = new Map<string, number>();
  const add = (path: string, parent: number, name: string, kind: number, size: number) => {
    const i = nodes.length;
    nodes.push({ size, parent, first: ev.NO_NODE, next: ev.NO_NODE, at: Buffer.byteLength(names), len: Buffer.byteLength(name), kind });
    names += name;
    if (parent !== ev.NO_NODE) {
      // Append as the last child, keeping scan order.
      let c = nodes[parent].first;
      if (c === ev.NO_NODE) nodes[parent].first = i;
      else {
        while (nodes[c].next !== ev.NO_NODE) c = nodes[c].next;
        nodes[c].next = i;
      }
    }
    index.set(path, i);
    return i;
  };
  const root = entries[0][0].split(":")[0] + ":";
  add(root, ev.NO_NODE, root, DIR, 0);
  for (const [path, size] of entries) {
    const isDir = path.endsWith("/");
    const parts = path.replace(/\/$/, "").split(":").slice(1).join(":").split("/");
    let parent = index.get(root)!;
    let built = root;
    for (const [k, part] of parts.entries()) {
      built = built.endsWith(":") ? built + part : `${built}/${part}`;
      const last = k === parts.length - 1;
      if (!index.has(built)) add(built, parent, part, isDir || !last ? DIR : FILE, isDir || !last ? 0 : size);
      parent = index.get(built)!;
    }
  }
  // Folder sizes: the sum below them, as the app keeps them.
  for (let i = nodes.length - 1; i >= 0; i--) if (nodes[i].parent !== ev.NO_NODE) nodes[nodes[i].parent].size += nodes[i].size;
  const head = Buffer.alloc(6 + 32 + 12);
  head.write("VDSC");
  head.writeUInt16LE(2, 4);
  head.writeBigUInt64LE(1n << 30n, 6);
  head.writeBigUInt64LE(1n << 29n, 14);
  head.writeBigUInt64LE(32768n, 30);
  head.writeUInt32LE(ev.NO_NODE, 38);
  head.writeUInt32LE(nodes.length, 42);
  head.writeUInt32LE(Buffer.byteLength(names), 46);
  const records = nodes.map(n => {
    const r = Buffer.alloc(41);
    r.writeBigUInt64LE(BigInt(n.size), 0);
    r.writeBigUInt64LE(BigInt(n.size), 8);
    r.writeUInt32LE(n.parent, 16);
    r.writeUInt32LE(n.first, 20);
    r.writeUInt32LE(n.next, 24);
    r.writeUInt32LE(n.at, 32);
    r.writeUInt16LE(n.len, 36);
    r.writeUInt8(n.kind, 38);
    return r;
  });
  return Buffer.concat([head, Buffer.from(names), ...records, Buffer.alloc(8)]);
}

const card = (entries: [string, number][]) => ev.parseCache(cacheBytes(entries))!;
const nodeAt = (c: ev.Card, path: string) => c.nodes.findIndex((_, i) => c.path(i) === path);

const UX0: [string, number][] = [
  ["ux0:app/BIGG00001/game.dat", 900],
  ["ux0:app/BIGG00001/more.dat", 800],
  ["ux0:app/PCSE00001/sce_sys/notes.txt", 5],
  ["ux0:data/port/assets.pak", 700],
  ["ux0:data/port/readme.txt", 3],
  ["ux0:data/port/theme.ogg", 40],
  ["ux0:music/tiny.mp3", 2],
  ["ux0:vpk/tool.vpk", 60],
  ["ux0:empty.txt", 0],
];

describe("the scan cache", () => {
  it("reads paths, sizes and kinds", () => {
    const c = card(UX0);
    assert.ok(nodeAt(c, "ux0:app/BIGG00001/game.dat") >= 0);
    assert.equal(c.measure(nodeAt(c, "ux0:data/port/readme.txt")), 3);
    assert.ok(c.isDir(nodeAt(c, "ux0:data")));
    assert.equal(c.measure(0), UX0.reduce((sum, [, size]) => sum + size, 0));
    assert.equal(c.path(0), "ux0:");
    assert.equal(ev.parseCache(Buffer.concat([Buffer.from("VDSC\x01\x00", "latin1"), Buffer.alloc(60)])), null, "another version is refused");
    assert.equal(ev.parseCache(Buffer.from("junk")), null);
  });

  it("lists Largest in the app's order", () => {
    const c = card(UX0);
    const rows = ev.largest(c, 0).map(i => c.path(i));
    assert.deepEqual(rows.slice(0, 4), ["ux0:app", "ux0:app/BIGG00001", "ux0:app/BIGG00001/game.dat", "ux0:app/BIGG00001/more.dat"]);
    assert.ok(!rows.includes("ux0:empty.txt"), "size 0 is left out");
    assert.equal(ev.largest(c, 0, 3).length, 3);
    const sizes = ev.largest(c, 0).map(i => c.measure(i));
    assert.deepEqual(sizes, [...sizes].sort((a, b) => b - a));
  });
});

describe("the planner", () => {
  it("jumps to the deepest node a list shows", () => {
    const c = card(UX0);
    const steps = new ev.Planner(c).route(nodeAt(c, "ux0:data/port/readme.txt"))!;
    // The whole card fits in one list, so the file is one jump away.
    assert.deepEqual(steps.map(([n]) => c.path(n)), ["ux0:data/port/readme.txt"]);
  });

  it("takes folders one at a time from a short list", () => {
    const c = card(UX0);
    // ux0:'s top five end at ux0:data; the file is only in ux0:data's own list.
    const steps = new ev.Planner(c, 5).route(nodeAt(c, "ux0:data/port/readme.txt"))!;
    assert.deepEqual(steps.map(([n]) => c.path(n)), ["ux0:data", "ux0:data/port/readme.txt"]);
    for (const [, rank] of steps) assert.ok(rank < 5);
  });

  it("has no route to a file past every list", () => {
    const c = card(UX0);
    assert.equal(new ev.Planner(c, 1).route(nodeAt(c, "ux0:music/tiny.mp3")), null);
  });

  it("skips encrypted retail files and picks the cheapest", () => {
    const cards = { ux0: card(UX0) };
    const [, p, target] = ev.plan(cards, ev.TEXT)!;
    assert.equal(p.card.path(target), "ux0:data/port/readme.txt", "PCSE00001's file is encrypted");
    assert.equal(ev.plan(cards, /\.flac$/i), null);
    assert.ok(!ev.hasFile(cards, /\.flac$/i));
    assert.ok(ev.hasFile(cards, ev.AUDIO));
  });

  it("looks at every device", () => {
    const ur0 = card([
      ["ur0:tai/config.txt", 1],
      ["ur0:temp/x.bin", 9],
    ]);
    assert.equal(ev.plan({ ux0: card(UX0.slice(0, 2)), ur0 }, ev.TEXT)![0], "ur0");
  });
});

/** A fake VitDirStat over made-up cards: tabs, the map, Largest lists and ×
 * into folders, with the trace lines the real app writes. */
class CardApp {
  cards: ev.Cards;
  tabs: string[];
  tab: string;
  view = 0;
  mode = "Map";
  selected: number | null = null;
  row = 0;
  rows: number[] = [];
  lines: string[] = [];

  constructor(cards: ev.Cards) {
    this.cards = cards;
    this.tabs = ev.TABS.filter(d => d in cards);
    this.tab = this.tabs[0];
  }

  get card() {
    return this.cards[this.tab];
  }

  state(): State {
    const c = this.card;
    const sel = this.mode === "Largest" && this.rows.length ? this.rows[this.row] : this.selected;
    return {
      tab: this.tab,
      view: c.path(this.view),
      mode: this.mode,
      selected: sel !== null ? c.path(sel) : "",
      menu: "closed",
      focus: "Main",
      ops: "none",
    };
  }

  press(b: string) {
    const c = this.card;
    if ((b === "r" || b === "l") && this.mode === "Map") {
      const k = this.tabs.indexOf(this.tab) + (b === "r" ? 1 : -1);
      this.tab = this.tabs[Math.max(0, Math.min(this.tabs.length - 1, k))];
      this.view = 0;
      this.selected = null;
    } else if (b === "triangle") {
      if (this.mode === "Map") {
        this.mode = "Largest";
        this.rows = ev.largest(c, this.view);
        const keep = this.selected;
        this.row = keep !== null && this.rows.includes(keep) ? this.rows.indexOf(keep) : 0;
      } else this.mode = "Map";
    } else if (this.mode === "Largest" && (b === "down" || b === "up")) {
      this.row = Math.max(0, Math.min(this.rows.length - 1, this.row + (b === "down" ? 1 : -1)));
    } else if (this.mode === "Largest" && b === "cross") {
      const n = this.rows[this.row];
      if (c.isDir(n)) {
        this.view = n;
        this.mode = "Map";
        this.selected = null;
      }
    } else if (b === "circle" && this.mode === "Map" && this.view !== 0) {
      this.selected = this.view;
      this.view = c.parent(this.view)!;
    }
    this.lines.push("[ 0.000] ui: " + Object.entries(this.state()).map(([k, v]) => `${k}="${v}"`).join(" "));
  }
}

class CardLog implements LogReader {
  seen = 0;
  private app: CardApp;

  constructor(app: CardApp) {
    this.app = app;
  }

  async lines() {
    return [...this.app.lines];
  }

  async nextState() {
    this.seen = this.app.lines.length;
    return fields(this.app.lines.at(-1)!);
  }
}

/** VitaCompanion's command port: a line of more than 32 commands is refused
 * whole, with an error reply and a zero exit. */
function companion(app: CardApp, sent?: number[]) {
  return async (args: string[]) => {
    if (args[0] !== "cmd") return "";
    const parts = args[1].split(";").filter(p => p.trim());
    sent?.push(parts.length);
    if (parts.length > 32) return "Error: Too many chained commands.";
    for (const part of parts) if (part.startsWith("press ")) app.press(part.split(" ")[1]);
    return "Input pressed.";
  };
}

function cardRig(cards: ev.Cards) {
  const app = new CardApp(cards);
  const h = new FakeHuman(app);
  const log = new CardLog(app);
  const s = new FakeSuite();
  s.state = app.state();
  io.vita = companion(app);
  return { app, s, h, log };
}

describe("reach", () => {
  it("drives to a deep file through Largest lists", async () => {
    const cards = { ux0: card(UX0) };
    const { app, s, h, log } = cardRig(cards);
    const path = await ev.reach(s, h, log, cards, ev.AUDIO);
    assert.equal(path, s.state.selected);
    assert.match(String(path), /\.(ogg|mp3)$/);
    assert.equal(app.mode, "Largest");
  });

  it("switches device tabs", async () => {
    const cards = {
      ux0: card(UX0.slice(0, 2)),
      ur0: card([
        ["ur0:tai/config.txt", 1],
        ["ur0:temp/x.bin", 9],
      ]),
    };
    const { app, s, h, log } = cardRig(cards);
    assert.equal(await ev.reach(s, h, log, cards, ev.TEXT), "ur0:tai/config.txt");
    assert.equal(app.tab, "ur0");
    assert.ok(await ev.home(s, h, log), "and home goes back to ux0");
    assert.equal(app.tab, "ux0");
  });

  it("sends a long run in chains the companion takes", async () => {
    // Run 9: follow's first run down a Largest list went as one chain of up to
    // 20 presses, which VitaCompanion refused whole while the suite counted
    // every press.
    const cards = { ux0: card(Array.from({ length: 30 }, (_, i): [string, number] => [`ux0:data/f${String(i).padStart(2, "0")}.bin`, 1000 - i])) };
    const { app, s, h, log } = cardRig(cards);
    const lengths: number[] = [];
    io.vita = companion(app, lengths);
    await h.press("triangle");
    await log.nextState();
    await ev.burst(s, h, log, "down", 20);
    assert.ok(lengths.length && Math.max(...lengths) <= 32, JSON.stringify(lengths));
    assert.equal(h.sent, app.lines.length, "every press counted reached the app");
    assert.equal(s.state.selected, app.card.path(app.rows[20]));
  });

  it("reaches far down a list", async () => {
    const files = Array.from({ length: 30 }, (_, i): [string, number] => [`ux0:data/f${String(i).padStart(2, "0")}.bin`, 1000 - i]);
    const cards = { ux0: card([...files, ["ux0:data/z.zip", 900]]) };
    const { app, s, h, log } = cardRig(cards);
    assert.equal(await ev.reach(s, h, log, cards, /\.zip$/i), "ux0:data/z.zip");
    assert.equal(h.sent, app.lines.length);
  });

  it("stops the run on a refused chain", async () => {
    const { s, h, log } = cardRig({ ux0: card(UX0) });
    io.vita = async () => "Error: Too many chained commands.";
    await assert.rejects(ev.burst(s, h, log, "down", 3), Fatal);
    assert.equal(h.sent, 0, "nothing counted for presses that never ran");
  });

  it("notes a short answer", async () => {
    const { app, s, h, log } = cardRig({ ux0: card(UX0) });
    // The app sees only the first press of each chain.
    io.vita = async () => {
      app.press("down");
      return "Input pressed.";
    };
    ev.env.lineTimeout = 1;
    const said = quiet();
    const got = await ev.burst(s, h, log, "down", 3);
    assert.equal(got.length, 1);
    assert.ok(said.some(l => l.includes("the app answered 1 of 3 presses of down")), said.join("\n"));
  });

  it("names an archive and a VPK with the right article", () => {
    const s = new FakeSuite();
    ev.skipOrFail(s, false, "archive");
    ev.skipOrFail(s, false, "VPK");
    assert.ok(s.failed[0].includes("reach an archive"));
    assert.ok(s.failed[1].includes("reach a VPK"));
  });

  it("skips a file the card lacks and presses nothing", async () => {
    const cards = { ux0: card(UX0) };
    const { s, h, log } = cardRig(cards);
    assert.equal(await ev.reach(s, h, log, cards, /\.flac$/i), null);
    assert.equal(h.sent, 0, "nothing pressed for a file the card lacks");
    ev.skipOrFail(s, null, "FLAC file");
    assert.deepEqual(s.failed, []);
    ev.skipOrFail(s, false, "FLAC file");
    assert.equal(s.failed.length, 1);
  });
});

describe("the data folder listing", () => {
  // Run 10: a rotated log and rescanned caches read as a changed data folder.
  const row = (name: string, size = 10, when = "Nov 30 10:00") => `-rw-rw-rw- 1 root root ${size} ${when} ${name}`;

  it("leaves out the app's own files", async () => {
    const before = ["log.txt", "cache-ux0.bin", "reports", "trace", "settings.toml"].map(n => row(n));
    const after = ["log.txt", "log.1.txt", "cache-ux0.bin", "cache-uma0.bin", "reports", "trace"].map(n => row(n, 99, "Nov 30 11:00"));
    after.push(row("settings.toml"));
    assert.deepEqual(await ev.listing([...after, "vita: via lan"]), await ev.listing(before));
  });

  it("names the lines that changed", async () => {
    const why = ev.listingChange(
      await ev.listing([row("settings.toml", 18), row("module")]),
      await ev.listing([row("settings.toml", 30), row("module"), row("staging")]),
    );
    assert.ok(why.includes("- " + row("settings.toml", 18)));
    assert.ok(why.includes("+ " + row("settings.toml", 30)));
    assert.ok(why.includes("+ " + row("staging")));
    assert.ok(!why.includes("module"));
  });

  it("doesn't take a junk read for a listing", async () => {
    // Run 12: the listing before the section came back as the one line "1",
    // so two old, unchanged files read as new.
    const rows = [row("settings.toml", 18, "Nov 29 08:04"), row("module", 0, "Nov 29 16:39")];
    assert.deepEqual(await ev.listing(["1", ...rows]), await ev.listing(rows));
    assert.deepEqual(await ev.listing(["1", "", "vita: via lan", "total 3"]), []);
  });

  it("checks the read", async () => {
    const checks: boolean[] = [];
    io.vita = async (_args, check = true) => {
      checks.push(check);
      return row("settings.toml");
    };
    assert.deepEqual(await ev.listing(), [row("settings.toml")]);
    assert.ok(!checks.includes(false), "the read is checked");
  });

  it("shows any other change", async () => {
    const before = [row("settings.toml")];
    assert.notDeepEqual(await ev.listing([...before, row("staging")]), await ev.listing(before));
    assert.notDeepEqual(await ev.listing([row("settings.toml", 11)]), await ev.listing(before));
    assert.notDeepEqual(await ev.listing([...before, row("cache-ux0.bin.tmp")]), await ev.listing(before));
  });
});

describe("the live state", () => {
  // The run-9 failures: a page round trip that doesn't come back to 0, and a
  // walk planned from a cache that a rescan had outgrown.
  it("reads viewer fields", () => {
    const v = "Text:a.log top=1 rows=6806 search=";
    assert.equal(ev.viewerField(v, "top"), "1");
    assert.equal(ev.viewerField(v, "rows"), "6806");
    assert.equal(ev.viewerField(v, "zoom"), null);
    assert.equal(ev.viewerField(undefined, "top"), null);
    assert.equal(ev.viewerField("Audio:x.ogg playing=false at=3", "playing"), "false");
  });

  it("passes over a short sound", () => {
    const cards = {
      ux0: card([
        ["ux0:sfx/beep.ogg", 4 << 10],
        ["ux0:music/song.ogg", 3 << 20],
      ]),
    };
    const [, p, target] = ev.plan(cards, ev.AUDIO, ev.ENCRYPTED, 256 << 10)!;
    assert.equal(p.card.path(target), "ux0:music/song.ogg");
  });

  it("finds its file when a rescan moved the rows", async () => {
    // The cache the planner reads is older than the app's tree: the app has
    // since gained big files that push every row down.
    const stale = { ux0: card(UX0) };
    const grown = [...UX0, ...Array.from({ length: 12 }, (_, i): [string, number] => [`ux0:data/newgame/part${i}.dat`, 500 + i])];
    const { s, h, log } = cardRig({ ux0: card(grown) });
    const path = await ev.reach(s, h, log, stale, /theme\.ogg$/i);
    assert.equal(path, "ux0:data/port/theme.ogg");
    assert.equal(s.state.selected, path);
  });

  it("says where a missed walk stopped", async () => {
    const cards = { ux0: card(UX0) };
    // The app's tree lacks the file the cache has: the walk can't end on it.
    const { s, h, log } = cardRig({ ux0: card(UX0.filter(([p]) => !p.includes("theme"))) });
    const said = quiet();
    assert.equal(await ev.reach(s, h, log, cards, /theme\.ogg$/i), false);
    const text = said.join("\n");
    assert.ok(text.includes("walk  to ux0:data/port/theme.ogg on ux0"), text);
    assert.ok(text.includes("walk  stopped at tab=ux0"), text);
  });

  it("waits for scans from the log", async () => {
    const lines = (rounds: string[][]) => ({ lines: async () => (rounds.length > 1 ? rounds.shift()! : rounds[0]) });
    assert.ok(await ev.waitForScans(lines([["[ 1.0] loaded ux0:data/VitDirStat/cache-ux0.bin in 9 ms"]]), 5));
    assert.ok(await ev.waitForScans(lines([["[ 1.0] rescan ux0", "[ 9.0] rescanned ux0:app in 8000 ms: 9 nodes"]]), 5));
    assert.ok(!(await ev.waitForScans(lines([["[ 1.0] rescan ux0"]]), 1.5)));
  });
});

describe("the archive section", () => {
  it("skips a card without archives and ends on the map", async () => {
    const { app, s, h, log } = rig();
    ev.env.fetchCards = async () => ({ ux0: card([["ux0:data/a.bin", 5]]) });
    ea.env.ls = async () => [];
    await ea.section(s, h, log);
    assert.deepEqual(s.failed, []);
    assert.deepEqual([app.st.view, app.st.mode], ["ux0:", "Map"]);
  });

  it("ends on the map even when the section throws", async () => {
    const { app, s, h, log } = rig({ mode: "Largest" });
    ev.env.fetchCards = async () => {
      throw new Error("the card went away");
    };
    await assert.rejects(ea.section(s, h, log), /the card went away/);
    assert.deepEqual([app.st.view, app.st.mode], ["ux0:", "Map"]);
  });

  it("climbs the picker until it closes", async () => {
    // Run 10: the picker opened three levels down, in the archive's own
    // folder, and one ○ only went up a level.
    const picker = {
      depth: 3,
      lines: [] as AppState[],
      press(b: string) {
        if (b === "circle") this.depth -= 1;
        this.lines.push({ ops: this.depth > 0 ? `Dest:Extract:ux0:data:${this.depth}` : "none" });
      },
    };
    const s = new FakeSuite();
    s.step = async (name, gesture, expect = {}) => {
      await gesture();
      s.state = { ...picker.lines.at(-1) };
      if (!Object.entries(expect).every(([k, want]) => typeof want === "function" && want(s.state[k]))) s.failed.push(name);
    };
    const h = new FakeHuman(picker);
    const log = new FakeLog(picker);
    s.state = { ops: "Dest:Extract:ux0:data:3" };
    await ea.backOut(s, h, log);
    assert.deepEqual(s.failed, []);
    assert.equal(h.sent, 3);
    assert.equal(picker.depth, 0);
  });

  it("fails the back-out when a job started", async () => {
    const { app, s, h, log } = rig({ ops: "Dest:Extract:ux0:" });
    s.step = async (_name, gesture) => {
      await gesture();
      Object.assign(s.state, app.lines.at(-1));
    };
    log.lines = async () => ["[ 9.0] Extract job 1 ended in 5 ms: 1 done"];
    s.state = { ...app.st };
    await ea.backOut(s, h, log);
    assert.deepEqual(s.failed, ["the picker closed without extracting"]);
  });

  it("reads Uninstall's trace back", () => {
    const st = { confirm: "Uninstall:ABCD00001 index=3 ticked=Base app,Update" };
    assert.equal(ea.index(st), 3);
    assert.equal(ea.ticked(st), "Base app,Update");
    assert.equal(ea.index({ confirm: undefined }), null);
    assert.ok(ea.NOT_AN_APP.test("ux0:data/x/sce_sys/param.sfo"));
    assert.ok(!ea.NOT_AN_APP.test("ux0:app/ABCD00001/sce_sys/param.sfo"));
  });

  it("reaches a VPK for its Install confirm", async () => {
    const cards = { ux0: card(UX0) };
    const { s, h, log } = cardRig(cards);
    assert.equal(await ev.reach(s, h, log, cards, ea.VPK, null), "ux0:vpk/tool.vpk");
  });
});
