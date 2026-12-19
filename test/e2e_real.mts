// Real file operations on a real PS Vita, driven like a person.
//
// The other suites run the app dry. This one turns dry mode off and lets
// the app write, so it only ever touches what it made itself:
//
//   uma0:VitDirStat-test and ux0:data/VitDirStat-test, its two folders
//   the app VDTT00001, a throwaway, with its data and save folders
//
// Every operation is started through the app's own screens, and the result is
// read back over VitaCompanion's FTP server and compared by SHA-1 with the
// files on this machine. Needs Liam's OK before each run (docs/spec.md).
//
// Usage: node test/e2e_real.mts --fixtures DIR [--only a,b] [--rounds N] [--seed N] [--out DIR]
import { createHash } from "node:crypto";
import { mkdirSync, readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { parseArgs } from "node:util";
import {
  Fatal, Human, LOADED, Log, Suite, TITLE, UP, bringToFront, now, randomSeed, relaunch, report, runMain, say, sleep, startApp, vita,
} from "./device.mts";
import { burst, home, state, waitForScans } from "./e2e_viewers.mts";
import { Ftp, FtpError, companion, openRoute, remote, type Route } from "./ftp.mts";
import { protect, setTrace } from "./traceflag.mts";

const U = "uma0:VitDirStat-test";
const X = "ux0:data/VitDirStat-test";
const APP = "VDTT00001";
const APP_DIR = `ux0:app/${APP}`;
const APP_DATA = `ux0:data/${APP}`;
const APP_SAVE = `ux0:user/00/savedata/${APP}`;
const STAGING = "ux0:data/VitDirStat/staging";
const JOURNAL = "journal.bin";

const { values: args } = parseArgs({
  options: {
    fixtures: { type: "string" },
    only: { type: "string", default: "setup,core,names,stop,kill,killdelete,cutextract,extract,install,ftp,cleanup" },
    rounds: { type: "string", default: "3" },
    seed: { type: "string" },
    out: { type: "string", default: "/tmp/vitdirstat-real" },
  },
});

const up = (path: string) => (path.includes("/") ? path.slice(0, path.lastIndexOf("/")) : path.slice(0, path.indexOf(":") + 1));
const base = (path: string) => path.slice(Math.max(path.lastIndexOf("/"), path.indexOf(":")) + 1);
const child = (folder: string, name: string) => (folder.endsWith(":") ? folder + name : `${folder}/${name}`);
const sha = (b: Buffer) => createHash("sha1").update(b).digest("hex");

// What a folder holds: "dir", or a file's size and hash.
type Files = Map<string, string>;

function local(path: string, hashed = true): Files {
  const out: Files = new Map();
  const walk = (dir: string, rel: string) => {
    for (const e of readdirSync(dir, { withFileTypes: true })) {
      const r = rel ? `${rel}/${e.name}` : e.name;
      if (e.isDirectory()) {
        out.set(r, "dir");
        walk(join(dir, e.name), r);
      } else if (e.isFile()) {
        const b = readFileSync(join(dir, e.name));
        out.set(r, hashed ? `${b.length} ${sha(b)}` : `${b.length}`);
      }
    }
  };
  walk(path, "");
  return out;
}

function differ(want: Files, got: Files | null) {
  if (!got) return "it isn't there";
  const out: string[] = [];
  for (const [k, v] of want) if (got.get(k) !== v) out.push(`${k}: wanted ${v}, got ${got.get(k) ?? "nothing"}`);
  for (const k of got.keys()) if (!want.has(k)) out.push(`${k}: extra`);
  return out.slice(0, 4).join("; ") + (out.length > 4 ? ` and ${out.length - 4} more` : "");
}

class Run {
  s: Suite;
  h: Human;
  log: Log;
  route: Route;
  fx: string;
  jobs = 0;
  seed: number;

  constructor(s: Suite, h: Human, log: Log, route: Route, fx: string, seed: number) {
    [this.s, this.h, this.log, this.route, this.fx, this.seed] = [s, h, log, route, fx, seed];
  }

  // The card, over VitaCompanion

  async card<T>(work: (ftp: Ftp) => Promise<T>): Promise<T> {
    for (let i = 0; ; i++) {
      let ftp: Ftp | null = null;
      try {
        ftp = await companion(this.route);
        const out = await work(ftp);
        await ftp.quit().catch(() => {});
        return out;
      } catch (e) {
        ftp?.close();
        if (i >= 3) throw e;
        await sleep(3);
      }
    }
  }

  private async entries(ftp: Ftp, folder: string) {
    await ftp.cwd(remote(folder));
    return (await ftp.lines("LIST")).flatMap(l => {
      const m = /^([-d])\S+\s+\d+\s+\S+\s+\S+\s+(\d+)\s+\S+\s+\S+\s+\S+ (.*)$/.exec(l);
      return m && m[3] !== "." && m[3] !== ".." ? [{ dir: m[1] === "d", size: Number(m[2]), name: m[3] }] : [];
    });
  }

  names(folder: string) {
    return this.card(async ftp => {
      try {
        return await this.entries(ftp, folder);
      } catch (e) {
        if (e instanceof FtpError) return null;
        throw e;
      }
    });
  }

  async has(path: string) {
    const list = await this.names(up(path));
    return Boolean(list?.some(e => e.name === base(path)));
  }

  /** The folder's whole content, or null when it isn't there. */
  async read(path: string, hashed = true): Promise<Files | null> {
    if (!(await this.has(path))) return null;
    return this.card(async ftp => {
      const out: Files = new Map();
      const walk = async (folder: string, rel: string) => {
        const list = await this.entries(ftp, folder);
        for (const e of list) {
          const r = rel ? `${rel}/${e.name}` : e.name;
          if (e.dir) out.set(r, "dir");
          else if (hashed) {
            const b = e.size ? await ftp.retr(remote(`${folder}/${e.name}`)) : Buffer.alloc(0);
            out.set(r, `${b.length} ${sha(b)}`);
          } else out.set(r, String(e.size));
        }
        for (const e of list) if (e.dir) await walk(`${folder}/${e.name}`, rel ? `${rel}/${e.name}` : e.name);
      };
      await walk(path, "");
      return out;
    });
  }

  async put(path: string, data: Buffer) {
    await this.card(ftp => ftp.stor(remote(path), data));
  }

  async mkdir(path: string) {
    await this.card(ftp => ftp.mkd(remote(path)).catch(() => {}));
  }

  async upload(from: string, to: string) {
    await this.card(async ftp => {
      const walk = async (dir: string, at: string) => {
        await ftp.mkd(remote(at)).catch(() => {});
        for (const e of readdirSync(dir, { withFileTypes: true })) {
          if (e.isDirectory()) await walk(join(dir, e.name), `${at}/${e.name}`);
          else await ftp.stor(remote(`${at}/${e.name}`), readFileSync(join(dir, e.name)));
        }
      };
      await walk(from, to);
    });
  }

  /** Removes one of this suite's own folders over FTP, between rounds. */
  async wipe(path: string) {
    if (!path.startsWith(`${U}/`) && !path.startsWith(`${X}/`)) throw new Fatal(`${path} isn't this suite's to remove`);
    if (!(await this.has(path))) return;
    await this.card(async ftp => {
      const walk = async (folder: string) => {
        for (const e of await this.entries(ftp, folder)) {
          if (e.dir) await walk(`${folder}/${e.name}`);
          else await ftp.dele(remote(`${folder}/${e.name}`));
        }
        await ftp.cwd("/");
        await ftp.rmd(remote(folder));
      };
      await walk(path);
    });
  }

  truth(name: string, hashed = true) {
    return local(join(this.fx, "truth", name), hashed);
  }

  async same(name: string, path: string, want: Files, hashed = true) {
    const why = differ(want, await this.read(path, hashed));
    this.s.check(name, !why, why);
    return !why;
  }

  async sameFile(name: string, path: string, want: Buffer) {
    const there = await this.has(path);
    const got = there ? await this.card(ftp => ftp.retr(remote(path))) : null;
    this.s.check(name, got !== null && got.equals(want), got ? `${got.length} bytes, not the same` : "it isn't there");
  }

  async gone(name: string, path: string) {
    this.s.check(name, !(await this.has(path)), `${path} is still there`);
  }

  /** No journal, staging or half-written copy is left by a job that ended. */
  async tidy(name: string, ...folders: string[]) {
    const left: string[] = [];
    if ((await this.names("ux0:data/VitDirStat"))?.some(e => e.name.startsWith(JOURNAL))) left.push(JOURNAL);
    for (const f of [STAGING, ...folders]) {
      for (const e of (await this.names(f)) ?? []) {
        if (f === STAGING || /\.vdst|\.tmp$|\.part/i.test(e.name)) left.push(child(f, e.name));
      }
    }
    this.s.check(`${name}: nothing half-written is left`, !left.length, left.join(", "));
  }

  // The app's screens

  async press(...buttons: string[]) {
    const before = this.h.sent;
    await this.h.press(...buttons);
    return state(this.s, this.log, this.h.sent - before);
  }

  get ops() {
    return this.s.state.ops ?? "none";
  }

  private async tab(dev: string) {
    const order = ["ux0", "uma0", "imc0", "xmc0", "grw0", "ur0"];
    for (let i = 0; i < 8 && this.s.state.tab !== dev; i++) {
      await this.press(order.indexOf(dev) > order.indexOf(this.s.state.tab ?? "ux0") ? "r" : "l");
    }
    if (this.s.state.tab !== dev) throw new Fatal(`can't open the ${dev} tab`);
  }

  /** ↓ through the open list to `path`. */
  private async seek(path: string) {
    if (this.s.state.selected === path) return true;
    // The list opens on the map's selection, which can be any row.
    for (let i = 0; i < 40; i++) {
      const was = this.s.state.selected;
      const seen = (await burst(this.s, this.h, this.log, "up", i ? 8 : 1)).map(f => f.selected);
      if (seen.includes(path)) {
        for (let k = 0; k < 9 && this.s.state.selected !== path; k++) await this.press("down");
        return this.s.state.selected === path;
      }
      if (seen.every(p => p === was)) break;
    }
    for (let i = 0; i < 40; i++) {
      const was = this.s.state.selected;
      const seen = (await burst(this.s, this.h, this.log, "down", 8)).map(f => f.selected);
      const at = seen.lastIndexOf(path);
      if (at >= 0) {
        for (let k = 0; k < 9 && this.s.state.selected !== path; k++) await this.press("up");
        return this.s.state.selected === path;
      }
      if (seen.length && seen.every(p => p === was)) return false;
    }
    return false;
  }

  /** Selects `path` in its folder's Largest list, reached from the device. */
  async select(path: string) {
    await waitForScans(this.log);
    if (!Object.keys(this.s.state).length) await this.press("up");
    const chain: string[] = [];
    for (let p = path; !p.endsWith(":"); p = up(p)) chain.unshift(p);
    const closed = () => {
      const st = this.s.state;
      return st.menu === "closed" && this.ops === "none" && !st.viewer && !st.confirm && !st.details && st.settings === "closed" && st.focus === "Main";
    };
    const above = () => chain.slice(0, -1).indexOf(this.s.state.view ?? "");
    // Already in a folder on the way: go on from there, from its first row.
    if (closed() && this.s.state.mode === "Largest" && (this.s.state.view ?? "").startsWith(path.slice(0, path.indexOf(":") + 1))) {
      for (let i = 0; i < 8 && above() < 0 && !(this.s.state.view ?? "").endsWith(":"); i++) await this.press("circle");
      await burst(this.s, this.h, this.log, "triangle", 3);
      chain.splice(0, above() + 1);
    } else {
      if (!(await home(this.s, this.h, this.log))) throw new Fatal("can't get back to the map");
      await this.tab(path.slice(0, path.indexOf(":")));
      for (let i = 0; i < 12 && !(this.s.state.view ?? "").endsWith(":"); i++) await this.press("circle");
    }
    for (const step of chain) {
      if (this.s.state.mode !== "Largest") await this.press("triangle");
      if (!(await this.seek(step))) throw new Missing(`${step} isn't in the Largest list of ${this.s.state.view}`);
      if (step !== path) {
        await this.press("cross");
        if (this.s.state.view !== step) throw new Missing(`× didn't open ${step}`);
      }
    }
  }

  /** START, then ↓ to `item` and × unless `run` is false. */
  async menu(item: string, run = true) {
    await this.press("start");
    const is = (m: string | undefined) => (m ?? "").startsWith(`${item}:`);
    for (let k = 0; k < 3 && !is(this.s.state.menu); k++) {
      const seen = await burst(this.s, this.h, this.log, "down", 8);
      const at = seen.findIndex(f => is(f.menu));
      if (at >= 0) for (let i = 0; i < 9 && !is(this.s.state.menu); i++) await this.press("up");
    }
    if (!is(this.s.state.menu)) throw new Missing(`the menu has no ${item}`);
    if (run) await this.press("cross");
  }

  async rescan(dev: string) {
    if (!(await home(this.s, this.h, this.log))) throw new Fatal("can't get back to the map");
    await this.tab(dev);
    const count = async () => (await this.log.lines()).filter(l => l.includes(`${dev}: scan done`)).length;
    const before = await count();
    await this.menu("Rescan");
    const deadline = now() + 900;
    while ((await count()) <= before) {
      if (now() > deadline) throw new Fatal(`${dev} never finished its rescan`);
      await sleep(2);
    }
    await sleep(1);
  }

  /** Walks the destination picker to `dest` and leaves it open there. */
  async pick(dest: string) {
    const at = () => {
      const m = /^Dest:\w+:(.*):(\d+)$/.exec(this.ops);
      if (!m) throw new Missing(`the picker isn't open: ${this.ops}, toast ${this.s.state.toast}`);
      return { folder: m[1], index: Number(m[2]) };
    };
    const inside = (p: string, f: string) => p === f || p.startsWith(f.endsWith(":") ? f : f + "/");
    for (let i = 0; i < 8 && !at().folder.startsWith(dest.slice(0, dest.indexOf(":") + 1)); i++) await this.press("right");
    for (let i = 0; i < 8 && !inside(dest, at().folder); i++) await this.press("circle");
    while (at().folder !== dest) {
      const here = at();
      const rest = dest.slice(here.folder.length).replace(/^\//, "");
      const next = rest.split("/")[0];
      const folders = ((await this.names(here.folder)) ?? []).filter(e => e.dir).map(e => e.name);
      const keyed = folders.map(n => [n.toLowerCase(), n]).sort((a, b) => (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0));
      const want = keyed.findIndex(([, n]) => n === next) + 1;
      if (!want) throw new Missing(`${child(here.folder, next)} isn't on the card`);
      const delta = want - here.index;
      if (delta) await burst(this.s, this.h, this.log, delta > 0 ? "down" : "up", Math.abs(delta));
      await this.press("cross");
      if (at().folder !== child(here.folder, next)) throw new Missing(`the picker opened ${at().folder}, not ${next}`);
    }
  }

  private async done() {
    return (await this.log.lines()).filter(l => l.includes("] job done: "));
  }

  async mark() {
    this.jobs = (await this.done()).length;
  }

  /** Waits for the job started after `mark` to end. */
  async ended(timeout = 240) {
    const deadline = now() + timeout;
    while (now() < deadline) {
      const d = await this.done();
      if (d.length > this.jobs) {
        await waitForScans(this.log);
        return d.at(-1)!.split("job done: ")[1];
      }
      await sleep(1);
    }
    throw new Fatal("the job never ended");
  }

  /** Copy or Move of the selection to `dest`, through the picker. `choice`
   * answers the name conflict: 0 Replace, 1 Keep both, 2 Skip. */
  async send(op: "Copy" | "Move", src: string, dest: string, choice?: number) {
    await this.select(src);
    await this.menu(op);
    await this.pick(dest);
    await this.mark();
    await this.press("triangle");
    if (choice !== undefined) await this.answer(choice);
    return this.ended();
  }

  async answer(choice: number, all = false) {
    for (let i = 0; i < 20 && !this.ops.startsWith("Conflict:"); i++) {
      await sleep(0.7);
      // ↑ only moves the highlight, so it's a safe way to read the screen.
      await this.press("up");
    }
    if (!this.ops.startsWith("Conflict:")) throw new Missing(`no name conflict came up: ${this.ops}`);
    while (Number(this.ops.split(":")[1]) < choice) await this.press("down");
    if (all) await this.press("square");
    await this.press("cross");
  }

  async hold(ms: number) {
    await vita(["cmd", `press cross;wait ${ms}ms;release cross`]);
    this.h.sent += 1;
    await this.h.pause();
    return state(this.s, this.log);
  }

  async remove(...paths: string[]) {
    for (const p of paths) {
      // The last one is the selection itself; the others are marked.
      await this.select(p);
      if (p !== paths.at(-1)) {
        await this.press("square");
        if (this.s.state.details) await this.press("circle");
      }
    }
    await this.menu("Delete");
    if (this.ops !== `Confirm:${paths.length}`) throw new Missing(`the delete confirm reads ${this.ops}, toast ${this.s.state.toast}`);
    await this.mark();
    await this.hold(2300);
    return this.ended();
  }

  /** Presses `button`, then kills the app `ms` later, timed on the Vita. */
  async kill(button: string, ms: number) {
    await this.log.expectLaunch();
    await vita(["cmd", `press ${button};wait 100ms;release ${button};wait ${ms}ms;quit ${TITLE}`]);
    await sleep(2);
    await startApp();
    this.h.sent = 0;
    if (!(await this.log.waitFor(UP, 60)) || !(await this.log.waitFor(LOADED, 600))) throw new Fatal("the app didn't come back after the kill");
    await sleep(2);
    await bringToFront(this.h, this.log);
    this.s.state = {};
    await this.press("up");
    return this.ops.startsWith("Recovery");
  }

  async recover(finish: boolean) {
    await this.mark();
    if (!finish) await this.press("right");
    await this.press("cross");
    return this.ended();
  }

  async guard(name: string, work: () => Promise<unknown>) {
    const started = now();
    try {
      await work();
    } catch (e) {
      if (!(e instanceof Error)) throw e;
      this.s.fail(name, `${e.constructor.name}: ${e.message}`);
      await this.s.shot(`fail-${name.replace(/\W+/g, "-").slice(0, 50)}`);
      if (e instanceof Fatal) {
        await relaunch(this.h, this.log);
        this.s.state = {};
        await this.press("up");
      }
    }
    say(`        ${name}: ${Math.round(now() - started)} s`);
  }
}

class Missing extends Error {}

const sections: { [name: string]: (r: Run) => Promise<void> } = {
  // Pictures of the dialogs for a person to look at.
  async look(r) {
    await r.select(`${U}/load`);
    await r.s.shot("look-list");
    await r.menu("Delete", false);
    await r.s.shot("look-menu");
    await r.press("cross");
    await r.s.shot("look-delete");
    await r.press("circle");
    const copy = async (choice?: number) => {
      await r.select(`${U}/load`);
      await r.menu("Copy");
      await r.pick(X);
      await r.mark();
      await r.press("triangle");
      if (choice !== undefined) {
        for (let i = 0; i < 20 && !r.ops.startsWith("Conflict:"); i++) {
          await sleep(0.7);
          await r.press("up");
        }
        await r.s.shot("look-conflict");
        await r.answer(choice);
      } else {
        await sleep(1);
        await r.s.shot("look-progress-early");
        await sleep(3);
        await r.s.shot("look-progress");
      }
      await r.ended();
      await r.s.shot("look-after");
    };
    await copy();
    await copy(2);
    await r.select("ux0:data");
    await r.menu("Delete", false);
    await r.s.shot("look-menu-own-data");
    await r.press("circle");
    await r.remove(`${X}/load`);
    await r.gone("the copy is deleted", `${X}/load`);
  },

  async setup(r) {
    for (const p of [U, X, APP_DIR, APP_DATA, APP_SAVE]) if (await r.has(p)) throw new Fatal(`${p} is already on the card; look at it before running this`);
    await r.mkdir(U);
    for (const d of ["out", "moved", "back", "kill"]) await r.mkdir(`${U}/${d}`);
    await r.mkdir(X);
    const t = join(r.fx, "truth");
    const started = now();
    for (const n of ["tree", "many"]) await r.upload(join(t, n), `${U}/src/${n}`.replace(`src/${n}`, `${n}`));
    await r.mkdir(`${U}/load`);
    await r.put(`${U}/load/big.bin`, readFileSync(join(t, "big.bin")));
    await r.upload(join(t, "tree"), `${U}/load/tree`);
    for (const n of ["note.txt", "one.bin", "two.bin", "three.bin"]) await r.put(`${U}/${n}`, readFileSync(join(t, n)));
    await r.upload(join(r.fx, "arc"), `${U}/arc`);
    await r.upload(join(r.fx, "pkg"), `${U}/pkg`);
    say(`        uploaded the test files in ${Math.round(now() - started)} s`);
    await r.same("the uploaded tree is right", `${U}/tree`, r.truth("tree"));
    await r.rescan("uma0");
  },

  async core(r) {
    for (let n = 1; n <= Number(args.rounds); n++) {
      const tree = r.truth("tree");
      await r.guard(`round ${n}: copy a folder on one device`, async () => {
        say("        " + (await r.send("Copy", `${U}/tree`, `${U}/out`)));
        await r.same(`round ${n}: the copied folder matches`, `${U}/out/tree`, tree);
        await r.same(`round ${n}: the original is untouched`, `${U}/tree`, tree);
      });
      await r.guard(`round ${n}: Keep both, Replace and Skip`, async () => {
        await r.send("Copy", `${U}/tree`, `${U}/out`, 1);
        await r.same(`round ${n}: Keep both makes tree (2)`, `${U}/out/tree (2)`, tree);
        await r.same(`round ${n}: Keep both leaves the first one`, `${U}/out/tree`, tree);
        await r.put(`${U}/out/tree/stray.txt`, Buffer.from("not in the original"));
        await r.put(`${U}/out/tree/cover.bin`, Buffer.from("changed"));
        await r.send("Copy", `${U}/tree`, `${U}/out`, 2);
        const kept = await r.read(`${U}/out/tree`);
        r.s.check(`round ${n}: Skip leaves the one that's there`, kept?.has("stray.txt") === true && kept.get("cover.bin")!.startsWith("7 "), differ(tree, kept));
        await r.send("Copy", `${U}/tree`, `${U}/out`, 0);
        await r.same(`round ${n}: Replace leaves exactly the new one`, `${U}/out/tree`, tree);
      });
      await r.guard(`round ${n}: copy 300 small files`, async () => {
        say("        " + (await r.send("Copy", `${U}/many`, `${U}/out`)));
        await r.same(`round ${n}: all 300 match`, `${U}/out/many`, r.truth("many"));
      });
      await r.guard(`round ${n}: move on one device`, async () => {
        await r.send("Move", `${U}/out/tree`, `${U}/moved`);
        await r.same(`round ${n}: the moved folder matches`, `${U}/moved/tree`, tree);
        await r.gone(`round ${n}: the moved folder left its old place`, `${U}/out/tree`);
      });
      await r.guard(`round ${n}: move to ux0 and back`, async () => {
        say("        " + (await r.send("Move", `${U}/moved/tree`, X)));
        await r.same(`round ${n}: it arrived on ux0`, `${X}/tree`, tree);
        await r.gone(`round ${n}: it left uma0`, `${U}/moved/tree`);
        // The folder has to be big enough for ux0's Largest list to show it.
        say("        " + (await r.send("Copy", `${U}/load`, X)));
        await r.same(`round ${n}: the 48 MB copy to ux0 matches`, `${X}/load/tree`, tree);
        await r.sameFile(`round ${n}: the 48 MB file matches`, `${X}/load/big.bin`, readFileSync(join(r.fx, "truth/big.bin")));
        await r.send("Move", `${X}/tree`, `${U}/back`);
        await r.same(`round ${n}: it came back to uma0`, `${U}/back/tree`, tree);
        await r.gone(`round ${n}: it left ux0`, `${X}/tree`);
      });
      await r.guard(`round ${n}: delete one file, one folder and several at once`, async () => {
        await r.send("Copy", `${U}/one.bin`, `${U}/out`);
        await r.sameFile(`round ${n}: a single file copies`, `${U}/out/one.bin`, readFileSync(join(r.fx, "truth/one.bin")));
        await r.send("Copy", `${U}/two.bin`, `${U}/out`);
        await r.send("Copy", `${U}/three.bin`, `${U}/out`);
        await r.remove(`${U}/out/one.bin`);
        await r.gone(`round ${n}: the file is deleted`, `${U}/out/one.bin`);
        await r.remove(`${U}/out/many`);
        await r.gone(`round ${n}: the folder of 300 is deleted`, `${U}/out/many`);
        await r.remove(`${U}/out/two.bin`, `${U}/out/three.bin`, `${U}/out/tree (2)`);
        const left = await r.names(`${U}/out`);
        const still = left?.filter(e => ["two.bin", "three.bin", "tree (2)"].includes(e.name));
        r.s.check(`round ${n}: the marked items are deleted`, still?.length === 0, JSON.stringify(left));
        await r.remove(`${U}/back/tree`);
        await r.remove(`${X}/load`);
        await r.gone(`round ${n}: the ux0 copy is deleted`, `${X}/load`);
      });
      await r.same(`round ${n}: the source folder is still untouched`, `${U}/tree`, tree);
      await r.tidy(`round ${n}`, U, `${U}/out`, `${U}/moved`, `${U}/back`, X);
    }
  },

  async names(r) {
    const typed = async () => {
      // A tap on a letter adds it; START is the keyboard's Enter.
      await sleep(1.5);
      await vita(["cmd", "press front-touch 0 960 800;wait 90ms;release front-touch 0"]);
      await sleep(1);
      await r.s.shot("keyboard-typed");
      await vita(["cmd", "press start;wait 120ms;release start"]);
      await sleep(1.5);
      await r.h.press("down");
      r.s.state = await r.log.nextState(1);
      r.h.sent = Number(r.s.state.inputs);
      return /^Name:\w+:1:-:(.*)$/.exec(r.ops)?.[1] ?? "";
    };
    const rename = async (path: string) => {
      await r.select(path);
      await r.menu("Rename");
      if (!r.ops.startsWith("Name:Rename")) throw new Missing(`Rename didn't open: ${r.s.state.toast}`);
      await r.press("cross");
      const name = await typed();
      if (!name || name === base(path)) throw new Missing(`the keyboard typed nothing: ${r.ops}`);
      await r.mark();
      await r.press("cross");
      await r.ended();
      return child(up(path), name);
    };
    await r.guard("rename a file", async () => {
      const to = await rename(`${U}/note.txt`);
      await r.sameFile(`the file is renamed`, to, readFileSync(join(r.fx, "truth/note.txt")));
      await r.gone("the old name is gone", `${U}/note.txt`);
    });
    await r.guard("rename a folder", async () => {
      await r.send("Copy", `${U}/tree`, `${U}/out`);
      const to = await rename(`${U}/out/tree`);
      await r.same("the renamed folder matches", to, r.truth("tree"));
      await r.gone("the folder's old name is gone", `${U}/out/tree`);
    });
    await r.guard("make a new folder", async () => {
      await r.select(`${U}/one.bin`);
      await r.menu("NewFolder");
      await r.press("down", "cross");
      await sleep(1);
      r.s.check("New folder is on the card", await r.has(`${U}/New folder`), String(r.s.state.toast));
      await r.select(`${U}/one.bin`);
      await r.menu("NewFolder");
      await r.press("down", "cross");
      r.s.check("a name already in use is refused", /already/.test(r.s.state.toast ?? ""), String(r.s.state.toast));
      await r.press("circle");
    });
    await r.guard("copy into a folder made in the picker", async () => {
      await r.select(`${U}/two.bin`);
      await r.menu("Copy");
      await r.pick(`${U}/moved`);
      await r.press("cross");
      await r.press("down", "cross");
      await r.mark();
      await r.press("triangle");
      await r.ended();
      await r.sameFile("the file is in the new folder", `${U}/moved/New folder/two.bin`, readFileSync(join(r.fx, "truth/two.bin")));
    });
    await r.tidy("names", U, `${U}/out`);
  },

  async stop(r) {
    const load = r.truth("load", false);
    await r.guard("stop a copy partway", async () => {
      await r.select(`${U}/load`);
      await r.menu("Copy");
      await r.pick(X);
      await r.mark();
      await vita(["cmd", "press triangle;wait 100ms;release triangle;wait 900ms;press circle;wait 100ms;release circle"]);
      r.h.sent += 2;
      await state(r.s, r.log, 2);
      const line = await r.ended();
      say("        " + line);
      r.s.check("the copy says it stopped", /^Copy stopped/.test(line), line);
      await r.gone("the stopped copy left nothing behind", `${X}/load`);
      await r.same("the original is whole", `${U}/load`, load, false);
      await r.tidy("stop", X);
    });
    await r.guard("stop a move partway", async () => {
      await r.select(`${U}/load`);
      await r.menu("Move");
      await r.pick(X);
      await r.mark();
      await vita(["cmd", "press triangle;wait 100ms;release triangle;wait 900ms;press circle;wait 100ms;release circle"]);
      r.h.sent += 2;
      await state(r.s, r.log, 2);
      const line = await r.ended();
      r.s.check("the move says it stopped", /^Move stopped/.test(line), line);
      await r.gone("the stopped move left nothing on ux0", `${X}/load`);
      await r.same("every file is still on uma0", `${U}/load`, load, false);
      await r.tidy("stop move", X);
    });
  },

  async kill(r) {
    const load = r.truth("load");
    // Puts both places back over FTP, so a slow scan of ux0 isn't needed.
    const reset = async () => {
      await r.wipe(`${X}/load`);
      if (differ(load, await r.read(`${U}/load`))) {
        await r.wipe(`${U}/load`);
        await r.upload(join(r.fx, "truth/load"), `${U}/load`);
      }
      await r.rescan("uma0");
    };
    let span = 5000;
    await r.guard("time a full copy", async () => {
      await r.send("Copy", `${U}/load`, X);
      const line = (await r.log.lines()).filter(l => /\] Copy job \d+ ended in/.test(l)).at(-1) ?? "";
      span = Number(/ended in (\d+) ms/.exec(line)?.[1] ?? span);
      say(`        ${line}`);
      await r.wipe(`${X}/load`);
    });
    for (const [op, share, finish] of [
      ["Copy", 0.4, true], ["Copy", 0.7, false], ["Move", 0.3, true], ["Move", 0.6, false], ["Move", 0.95, true], ["Move", 1.05, false],
    ] as const) {
      const name = `kill a ${op.toLowerCase()} at ${Math.round(share * 100)}%, then ${finish ? "Finish" : "Stop"}`;
      await r.guard(name, async () => {
        await r.select(`${U}/load`);
        await r.menu(op);
        await r.pick(X);
        const offered = await r.kill("triangle", Math.round(span * share));
        await r.s.shot(`recovery-${op}-${Math.round(share * 100)}`);
        const whole = !differ(load, await r.read(`${U}/load`));
        const arrived = !differ(load, await r.read(`${X}/load`));
        say(`        after the kill: recovery ${offered}, original whole ${whole}, copy whole ${arrived}`);
        r.s.check(`${name}: no file is lost at the kill`, whole || arrived, "neither place has every file");
        if (offered) say("        " + (await r.recover(finish)));
        const src = await r.read(`${U}/load`);
        const dst = await r.read(`${X}/load`);
        if (offered && finish) {
          r.s.check(`${name}: the result is complete`, !differ(load, dst), differ(load, dst));
          if (op === "Move") r.s.check(`${name}: the original is gone`, src === null, "it's still there");
          else r.s.check(`${name}: the original is whole`, !differ(load, src), differ(load, src));
        } else {
          const one = [src, dst].filter(f => f !== null);
          r.s.check(
            `${name}: it's whole, in the places it should be`,
            one.every(f => !differ(load, f)) && (op === "Move" ? one.length === 1 : !differ(load, src)),
            `uma0: ${differ(load, src) || "whole"}; ux0: ${differ(load, dst) || "whole"}`,
          );
        }
        await r.tidy(name, U, X);
        await reset();
      });
    }
  },

  async killdelete(r) {
    for (const [ms, finish] of [[700, true], [700, false]] as const) {
      const name = `kill a delete, then ${finish ? "Finish" : "Stop"}`;
      await r.guard(name, async () => {
        // A run cut short leaves this folder, and the copy would ask about it.
        if (await r.has(`${U}/kill/many`)) {
          await r.rescan("uma0");
          await r.remove(`${U}/kill/many`);
        }
        await r.send("Copy", `${U}/many`, `${U}/kill`);
        await r.select(`${U}/kill/many`);
        await r.menu("Delete");
        await r.log.expectLaunch();
        // The hold bar needs × down, so this one has its own chain.
        await vita(["cmd", `press cross;wait 2000ms;release cross;wait ${ms}ms;quit ${TITLE}`]);
        await sleep(2);
        await startApp();
        r.h.sent = 0;
        if (!(await r.log.waitFor(UP, 60)) || !(await r.log.waitFor(LOADED, 600))) throw new Fatal("the app didn't come back");
        await sleep(2);
        await bringToFront(r.h, r.log);
        await r.press("up");
        const offered = r.ops.startsWith("Recovery");
        const left = (await r.names(`${U}/kill/many`))?.length ?? 0;
        say(`        after the kill: recovery ${offered}, ${left} of 300 files left`);
        if (offered) say("        " + (await r.recover(finish)));
        if (offered && finish) await r.gone(`${name}: the folder is gone`, `${U}/kill/many`);
        const want = r.truth("many");
        const rest = await r.read(`${U}/kill/many`);
        r.s.check(`${name}: what's left isn't damaged`, [...(rest ?? [])].every(([k, v]) => want.get(k) === v), "a file changed");
        await r.same(`${name}: the source is untouched`, `${U}/many`, want);
        await r.tidy(name, `${U}/kill`);
        await r.press("circle");
        await r.rescan("uma0");
        if (await r.has(`${U}/kill/many`)) await r.remove(`${U}/kill/many`);
      });
    }
  },

  async cutextract(r) {
    await r.guard("kill an extract, then Stop", async () => {
      await r.select(`${U}/arc/packed.7z`);
      await r.menu("Files(ExtractHere)");
      await sleep(2);
      const offered = await r.kill("cross", 600);
      say(`        after the kill: recovery ${offered}`);
      if (offered) say("        " + (await r.recover(false)));
      await r.gone("the cut extract left no folder", `${U}/arc/packed`);
      await r.tidy("kill extract", `${U}/arc`);
      await r.press("circle");
    });
  },

  async extract(r) {
    const pack = r.truth("pack");
    const noEmpty = new Map([...pack].filter(([k]) => k !== "empty"));
    const run = async (name: string, right = false) => {
      await r.select(`${U}/arc/${name}`);
      await r.menu("Files(ExtractHere)");
      for (let i = 0; i < 30 && /ExtractHere:reading/.test(r.s.state.confirm ?? "ExtractHere:reading"); i++) {
        await sleep(1);
        await r.press("select");
      }
      if (right) await r.press("right");
      say(`        ${name}: ${r.s.state.confirm}`);
      await r.mark();
      await r.press("cross");
      const line = await r.ended();
      await r.press("select");
      return line;
    };
    for (const [name, folder, want] of [
      ["zipped.zip", "zipped", pack], ["packed.7z", "packed", noEmpty], ["solid.rar", "solid", pack],
      ["plain.tar", "plain", pack], ["gz.tar.gz", "gz", pack], ["bz.tar.bz2", "bz", pack],
      ["winrar5.rar", "winrar5", r.truth("real/o5")],
    ] as const) {
      await r.guard(`extract ${name}`, async () => {
        say("        " + (await run(name)));
        await r.same(`${name} unpacks to the right files`, `${U}/arc/${folder}`, want);
      });
    }
    await r.guard("extract winrar4.rar", async () => {
      say("        " + (await run("winrar4.rar")));
      const got = await r.read(`${U}/arc/winrar4`);
      const want = [...r.truth("real/o4")];
      r.s.check("winrar4.rar unpacks to the right files", want.every(([k, v]) => got?.get(k) === v), JSON.stringify([...(got ?? [])]));
    });
    await r.guard("extract over a folder that's there", async () => {
      await run("zipped.zip");
      await r.same("Keep both unpacks to zipped (2)", `${U}/arc/zipped (2)`, pack);
      await r.put(`${U}/arc/zipped/stray.txt`, Buffer.from("stray"));
      await run("zipped.zip", true);
      await r.same("Replace leaves exactly the archive's files", `${U}/arc/zipped`, pack);
    });
    await r.guard("extract a damaged archive", async () => {
      const line = await run("broken.zip");
      r.s.check("the damaged archive says it failed", /failed/i.test(r.s.state.confirm ?? ""), `${line} ${r.s.state.confirm}`);
      await r.s.shot("extract-damaged");
      await r.gone("the damaged archive leaves nothing", `${U}/arc/broken`);
      await r.press("cross");
    });
    await r.guard("extract an archive that points outside its folder", async () => {
      say("        " + (await run("slip.zip")));
      const inside = (await r.names(`${U}/arc/slip`))?.map(e => e.name) ?? [];
      const outside = (await r.has(`${U}/arc/escaped.txt`)) || (await r.has(`${U}/escaped.txt`));
      r.s.check("nothing lands outside the folder", !outside && !inside.includes("escaped.txt"), inside.join(", "));
      if (/failed/.test(r.s.state.confirm ?? "")) await r.press("cross");
    });
    await r.guard("extract to ux0", async () => {
      await r.select(`${U}/arc/plain.tar`);
      await r.menu("Files(ExtractTo)");
      await r.pick(X);
      await r.mark();
      await r.press("triangle");
      say("        " + (await r.ended()));
      await r.same("the archive unpacked on ux0", `${X}/plain`, pack);
    });
    await r.tidy("extract", `${U}/arc`, X);
  },

  async install(r) {
    const pad = readFileSync(join(r.fx, "pkg/appdir/pad.bin"));
    const install = async (from: string, version: string) => {
      await r.select(from);
      await r.menu("Files(Install)");
      for (let i = 0; i < 30 && /Install:reading/.test(r.s.state.confirm ?? "Install:reading"); i++) {
        await sleep(1);
        await r.press("select");
      }
      r.s.check(`${base(from)} shows its title ID`, r.s.state.confirm === `Install:${APP}`, String(r.s.state.confirm));
      await r.s.shot(`install-${base(from)}`);
      await r.mark();
      await r.press("cross");
      const line = await r.ended(300);
      r.s.check(`${base(from)} installs`, /^Installed (?!0 )/.test(line), line);
      const sfo = await r.card(ftp => ftp.retr(remote(`${APP_DIR}/sce_sys/param.sfo`)));
      r.s.check(`${base(from)} is the version on the card`, sfo.includes(version), "another version");
    };
    const uninstall = async (saves: boolean) => {
      await r.rescan("ux0");
      await r.select(APP_DIR);
      await r.menu("Files(Uninstall)");
      await sleep(1);
      await r.press("select");
      const n = () => Number(/index=(\d+)/.exec(r.s.state.confirm ?? "")?.[1] ?? -1);
      say(`        ${r.s.state.confirm}`);
      r.s.check("Saves start unticked", !/ticked=.*Saves/.test(r.s.state.confirm ?? ""), String(r.s.state.confirm));
      await r.s.shot(`uninstall-${saves ? "with" : "keep"}-saves`);
      if (saves) {
        // Saves is the last row, just above the hold bar.
        await r.press("up", "cross");
        r.s.check("× ticks Saves", /ticked=.*Saves/.test(r.s.state.confirm ?? ""), String(r.s.state.confirm));
        await r.press("down");
      }
      const dlc = `ux0:addcont/${APP}`;
      const before = [await r.read(APP_SAVE), await r.read(dlc)];
      if (!saves) {
        // Up from the hold bar: Saves, Data folder, DLC.
        await r.press("up", "up", "up", "cross");
        r.s.check("× unticks DLC", !/ticked=.*DLC/.test(r.s.state.confirm ?? ""), String(r.s.state.confirm));
        await r.press("down", "down", "down");
      }
      if (n() < 0 || !(r.s.state.confirm ?? "").startsWith(`Uninstall:${APP} `)) throw new Missing(`not the throwaway app: ${r.s.state.confirm}`);
      await r.hold(2300);
      const ok = await r.log.waitFor(new RegExp(`uninstall ${APP}: done`), 120);
      const lines = (await r.log.lines()).filter(l => l.includes("uninstall "));
      r.s.check("the uninstall finishes", ok, lines.at(-1));
      say("        " + lines.at(-1));
      await waitForScans(r.log);
      await r.gone("the app folder is gone", APP_DIR);
      await r.gone("its data folder is gone", APP_DATA);
      await r.gone("its LiveArea files are gone", `ux0:appmeta/${APP}`);
      if (saves) await r.gone("its DLC is gone", dlc);
      else {
        await r.same("the kept saves are unchanged", APP_SAVE, before[0]!);
        await r.same("the kept DLC is unchanged", dlc, before[1]!);
        await r.tidy("uninstall", "ux0:user/00/savedata", "ux0:addcont");
      }
      r.s.check(saves ? "its saves are gone" : "its saves are kept", (await r.has(APP_SAVE)) === !saves, "wrong");
    };
    const seedData = async () => {
      await r.mkdir(APP_DATA);
      await r.put(`${APP_DATA}/config.txt`, Buffer.from("data"));
      await r.mkdir(APP_SAVE);
      await r.put(`${APP_SAVE}/slot.dat`, Buffer.from("save"));
    };
    await r.guard("install a VPK", async () => {
      await install(`${U}/pkg/v1.vpk`, "01.00");
      await r.sameFile("its files match the package", `${APP_DIR}/pad.bin`, pad);
    });
    await r.guard("install an unpacked app over it", () => install(`${U}/pkg/appdir`, "01.00"));
    await r.guard("update it from a newer VPK", () => install(`${U}/pkg/v2.vpk`, "02.00"));
    await r.guard("the installed app starts", async () => {
      await seedData();
      await vita(["cmd", `quit ${TITLE}`], false);
      await sleep(3);
      await vita(["launch", APP]);
      await sleep(6);
      r.s.check("the throwaway app ran", await r.has(`${APP_DATA}/ran.txt`), "it wrote no file");
      await vita(["cmd", `quit ${APP}`], false);
      await sleep(2);
      await relaunch(r.h, r.log);
      r.s.state = {};
      await r.press("up");
    });
    await r.guard("locks and Expert mode", async () => {
      await r.rescan("ux0");
      const file = `${APP_DIR}/big.bin`;
      await r.select(file);
      await r.menu("Delete");
      r.s.check("an installed app's file can't be deleted", r.ops === "none" && Boolean(r.s.state.toast), `${r.ops} ${r.s.state.toast}`);
      await r.press("circle");
      const expert = async () => {
        await r.menu("Settings");
        for (let i = 0; i < 14 && !(r.s.state.settings ?? "").startsWith("expert_mode"); i++) await r.press("down");
        await r.press("right");
      };
      await expert();
      await r.press("down");
      await r.hold(6500);
      await r.s.shot("expert-on");
      await r.press("select");
      r.s.check("Expert mode turns on", r.s.state.expert === "true", JSON.stringify(r.s.state));
      for (let i = 0; i < 4 && r.s.state.settings !== "closed"; i++) await r.press("circle");
      if (r.s.state.expert === "true") {
        await r.remove(file);
        await r.gone("Expert mode deletes a locked file", file);
        if (!(await home(r.s, r.h, r.log))) throw new Fatal("can't get home");
        await expert();
        r.s.check("Expert mode turns off at once", r.s.state.expert === "false", String(r.s.state.expert));
        for (let i = 0; i < 4 && r.s.state.settings !== "closed"; i++) await r.press("circle");
      }
      await install(`${U}/pkg/v2.vpk`, "02.00");
    });
    await r.guard("uninstall and keep the saves", async () => {
      await r.mkdir("ux0:addcont");
      await r.mkdir(`ux0:addcont/${APP}`);
      await r.put(`ux0:addcont/${APP}/dlc.bin`, Buffer.from("dlc"));
      await uninstall(false);
    });
    await r.guard("a crash in the middle of an uninstall", async () => {
      const list = "ux0:data/VitDirStat/kept.txt";
      const before = (await r.read(APP_SAVE))!;
      await vita(["cmd", `quit ${TITLE}`], false);
      await sleep(3);
      // What the card holds if the app dies while the promoter runs.
      await r.card(async ftp => {
        await ftp.send(`RNFR ${remote(APP_SAVE)}`);
        await ftp.void(`RNTO ${remote(`${APP_SAVE}.vdst-kept`)}`);
        await ftp.stor(remote(list), Buffer.from(APP_SAVE));
      });
      await relaunch(r.h, r.log);
      r.s.state = {};
      await r.press("up");
      await r.same("the next launch puts the saves back", APP_SAVE, before);
      await r.gone("the list of kept folders is gone", list);
      await r.tidy("crash in an uninstall", "ux0:user/00/savedata");
    });
    await r.guard("install again, then uninstall with the saves", async () => {
      await install(`${U}/pkg/v2.vpk`, "02.00");
      await r.mkdir(APP_DATA);
      await r.put(`${APP_DATA}/config.txt`, Buffer.from("data"));
      await uninstall(true);
    });
    await r.tidy("install");
  },

  async ftp(r) {
    await r.mkdir(`${U}/ftp`);
    if (!(await home(r.s, r.h, r.log))) throw new Fatal("can't get back to the map");
    await r.menu("Ftp");
    await r.log.waitFor(/ftp listening on port/, 15);
    await r.press("triangle");
    const at = /^ftp:\/\/([\d.]+):(\d+)$/.exec(r.s.state.ftp ?? "");
    if (!at) throw new Fatal(`FTP didn't start: ${r.s.state.ftp}`);
    const open = async () => {
      const ftp = await Ftp.open(r.route, at[1], Number(at[2]), 30);
      await ftp.login("test", r.s.state.pin ?? "");
      return ftp;
    };
    const pin = r.s.state.pin;
    const dir = `/uma0:/VitDirStat-test/ftp`;
    const refused = async (name: string, run: () => Promise<unknown>) => {
      try {
        await run();
        r.s.fail(name, "it was allowed");
      } catch (e) {
        r.s.check(name, e instanceof FtpError, String(e));
      }
    };
    await r.guard("FTP writes", async () => {
      r.s.state.pin = pin;
      const ftp = await open();
      const one = readFileSync(join(r.fx, "truth/one.bin"));
      const big = readFileSync(join(r.fx, "truth/big.bin")).subarray(0, 12 << 20);
      for (let i = 1; i <= Number(args.rounds); i++) {
        await ftp.stor(`${dir}/up${i}.bin`, one);
        await r.sameFile(`upload ${i} matches`, `${U}/ftp/up${i}.bin`, one);
      }
      await ftp.stor(`${dir}/big.bin`, big);
      await r.sameFile("a 12 MB upload matches", `${U}/ftp/big.bin`, big);
      r.s.check("it downloads the same", (await ftp.retr(`${dir}/big.bin`)).equals(big), "different bytes");
      await ftp.stor(`${dir}/up1.bin`, Buffer.from("replaced"));
      await r.sameFile("an upload replaces a file", `${U}/ftp/up1.bin`, Buffer.from("replaced"));
      await ftp.stor(`${dir}/é 日本.txt`, Buffer.from("name"));
      r.s.check("a name with accents survives", (await ftp.nlst().catch(() => [])).length >= 0 && (await (await ftp.cwd(dir), ftp.nlst())).includes("é 日本.txt"), "not listed");
      await ftp.dele(`${dir}/é 日本.txt`);
      await ftp.mkd(`${dir}/made`);
      await ftp.send(`RNFR ${dir}/up2.bin`);
      await ftp.void(`RNTO ${dir}/made/moved.bin`);
      await r.sameFile("a rename moves the file", `${U}/ftp/made/moved.bin`, one);
      await refused("a folder with files in it can't be removed", () => ftp.rmd(`${dir}/made`));
      await ftp.dele(`${dir}/made/moved.bin`);
      await ftp.rmd(`${dir}/made`);
      await r.gone("delete and remove folder work", `${U}/ftp/made`);
      await refused("uploads into VitDirStat's own folder are refused", () => ftp.stor("/ux0:/data/VitDirStat/test.txt", Buffer.from("x")));
      await ftp.quit();
    });
    await r.guard("FTP upload cut off", async () => {
      r.s.state.pin = pin;
      const ftp = await open();
      const old = await r.card(c => c.retr(remote(`${U}/ftp/up3.bin`)));
      await ftp.dropUpload(`${dir}/up3.bin`, readFileSync(join(r.fx, "truth/big.bin")).subarray(0, 4 << 20));
      await sleep(5);
      const names = (await r.names(`${U}/ftp`))!.map(e => e.name);
      r.s.check("a cut upload leaves no partial file", !names.some(n => n.includes("vdst-")), names.join(", "));
      await r.sameFile("the file it would replace is still there", `${U}/ftp/up3.bin`, old);
    });
    await r.press("circle");
    await r.menu("Ftp");
    await r.press("cross");
    r.s.check("FTP stops", r.s.state.ftp === "off", String(r.s.state.ftp));
  },

  async cleanup(r) {
    // The app removes its own test folders, which is one more real delete.
    // Something big goes in the ux0 one first, so ux0's Largest list shows it.
    if ((await r.has(X)) && (await r.has(`${U}/load`)) && !(await r.has(`${X}/load`))) await r.send("Copy", `${U}/load`, X);
    if (await r.has(U)) {
      await r.guard("the app deletes its test folder on uma0", async () => {
        await r.rescan("uma0");
        await r.remove(U);
        await r.gone("uma0's test folder is gone", U);
      });
    }
    if (await r.has(X)) {
      await r.guard("the app deletes its test folder on ux0", async () => {
        await r.rescan("ux0");
        await r.remove(X);
        await r.gone("ux0's test folder is gone", X);
      });
    }
  },
};

await runMain(async () => {
  if (!args.fixtures) throw new Fatal("--fixtures is needed");
  mkdirSync(args.out, { recursive: true });
  const seed = args.seed === undefined ? randomSeed() : Number(args.seed);
  say(`seed ${seed}`);
  protect();
  // Tracing on, file operations real.
  setTrace("real\n");
  const log = new Log();
  await log.expectLaunch();
  await startApp();
  if (!(await log.waitFor(UP, 60)) || !(await log.waitFor(LOADED, 600))) throw new Fatal("the app didn't come up");
  await sleep(2);
  if ((await log.lines()).some(l => l.includes("dry run"))) throw new Fatal("the app is in dry mode");
  const h = new Human(seed);
  await bringToFront(h, log);
  const s = new Suite(h, log, args.out);
  const route = await openRoute();
  try {
    const r = new Run(s, h, log, route, args.fixtures, seed);
    await r.press("up");
    // A job an earlier run left unfinished.
    if (r.ops.startsWith("Recovery")) say(`  note  stopped a leftover job: ${await r.recover(false)}`);
    for (const name of args.only.split(",")) {
      say(name);
      await r.guard(name, () => sections[name](r));
    }
    const lines = await log.lines();
    s.check("nothing panicked", !lines.some(l => l.includes("panic")), "a panic is in the log");
  } finally {
    route.close();
  }
  return report(s, seed);
});
