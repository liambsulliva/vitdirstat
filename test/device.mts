// What every device suite shares: the vita tool, human-timed input, the
// app's log and its state lines, and the pass and fail tally.
import { spawn } from "node:child_process";
import { mkdtempSync, readFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { join } from "node:path";
import { setTimeout as wait } from "node:timers/promises";

export const VITA = process.env.VITA_BIN ?? join(homedir(), ".dotagents/bin/vita");
export const TITLE = "VDST00001";
export const LOG = "ux0:data/VitDirStat/log.txt";
export const FLAG = "ux0:data/VitDirStat/trace";
export const REPORTS = "ux0:data/VitDirStat/reports";
export const VPK = "target/armv7-sony-vita-newlibeabihf/release/vitdirstat.vpk";
export const LAG_LIMIT_MS = 250;
const LAUNCH = /VitDirStat \S+ starting$/;
const FIELD = /(\w+)=("(?:[^"\\]|\\.)*"|\S+)/g;

/** A run that can't go on: main prints the message and exits 1. */
export class Fatal extends Error {}
/** The app logged no state line in time; a step fails, the run goes on. */
export class NoState extends Error {}

export type State = { [key: string]: string | undefined };
/** A value must match exactly, null means the field is absent, and a function must return true. */
export type Expect = { [key: string]: string | null | ((value: string | undefined) => boolean) };

export const sleep = (seconds: number) => wait(Math.max(0, seconds * 1000));
export const now = () => performance.now() / 1000;

export function splitLines(text: string) {
  const lines = text.split(/\r\n|\r|\n/);
  if (lines.at(-1) === "") lines.pop();
  return lines;
}

function exec(args: string[]): Promise<{ code: number; stdout: string; stderr: string }> {
  return new Promise((resolve, reject) => {
    const child = spawn(VITA, args, { stdio: ["ignore", "pipe", "pipe"] });
    let stdout = "";
    let stderr = "";
    child.stdout.setEncoding("utf8").on("data", (d: string) => (stdout += d));
    child.stderr.setEncoding("utf8").on("data", (d: string) => (stderr += d));
    child.on("error", reject);
    child.on("close", code => resolve({ code: code ?? 1, stdout, stderr }));
  });
}

// Reads that are safe to repeat. A Vita busy with heavy card work can stop
// answering for a minute or two, which shouldn't end a run. Presses, installs
// and launches are never repeated: a repeat could act twice.
const RETRIED = new Set(["get", "ls", "screenshot", "status"]);
// A folder that isn't there is an answer, not a dropped link, so `ls` gives
// up at once. `get` keeps retrying, since the log is briefly gone mid-rotation.
const MISSING = /^vita: 550 Invalid directory\.$/m;

async function runVita(args: string[], check = true) {
  const deadline = now() + (RETRIED.has(args[0]) ? 180 : 0);
  let run = await exec(args);
  while (run.code !== 0 && now() < deadline && !MISSING.test(run.stdout + run.stderr)) {
    await sleep(5);
    run = await exec(args);
  }
  if (check && run.code !== 0) {
    throw new Fatal(`vita ${args.join(" ")} failed: ${run.stderr.trim() || run.stdout.trim()}`);
  }
  // VitaCompanion refuses a whole chain it can't run (more than 32 commands,
  // say) but still exits 0, so a refused press must not pass for a sent one.
  if (check && args[0] === "cmd" && run.stdout.includes("Error")) {
    throw new Fatal(`vita ${args.join(" ").slice(0, 80)} was refused: ${run.stdout.trim()}`);
  }
  return run.stdout.trim();
}

/** The outside world, swapped out by the host tests. */
export const io = {
  vita: runVita,
  say: (text: string) => void process.stdout.write(text + "\n"),
};

export const vita = (args: string[], check = true) => io.vita(args, check);
export const say = (text: string) => io.say(text);

/** Seeded, so a failing run's timings can be repeated with --seed. */
export class Rng {
  private s: number;

  constructor(seed: number) {
    this.s = seed >>> 0;
  }

  next() {
    // mulberry32
    let t = (this.s = (this.s + 0x6d2b79f5) >>> 0);
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  }

  uniform(a: number, b: number) {
    return a + (b - a) * this.next();
  }

  int(a: number, b: number) {
    return a + Math.floor(this.next() * (b - a + 1));
  }

  choice<T>(items: readonly T[]): T {
    return items[Math.floor(this.next() * items.length)];
  }
}

export const randomSeed = () => Math.floor(Math.random() * 2 ** 30);

export interface Hands {
  sent: number;
  rng: Rng;
  press(...buttons: string[]): Promise<void>;
  tap(x: number, y: number): Promise<void>;
  pause(): Promise<void>;
}

/** Gestures with human timing, each sent as one chained command. */
export class Human implements Hands {
  rng: Rng;
  // Gestures sent so far; the app logs one state line for each.
  sent = 0;

  constructor(seed: number) {
    this.rng = new Rng(seed);
  }

  pause() {
    return sleep(this.rng.uniform(0.25, 0.6));
  }

  async press(...buttons: string[]) {
    for (const button of buttons) {
      const hold = this.rng.int(80, 150);
      await vita(["cmd", `press ${button};wait ${hold}ms;release ${button}`]);
      this.sent += 1;
      await this.pause();
    }
  }

  async tap(x: number, y: number) {
    // The front panel's coordinates are twice the screen's.
    const rest = this.rng.int(60, 120);
    const jitter = (v: number) => v + this.rng.int(-2, 2);
    const tx = jitter(x) * 2;
    const ty = jitter(y) * 2;
    await vita(["cmd", `press front-touch 0 ${tx} ${ty};wait ${rest}ms;release front-touch 0`]);
    this.sent += 1;
    await this.pause();
  }
}

/** The fields of a `] ui: ` line. */
export function fields(line: string): State {
  const out: State = {};
  for (const [, key, value] of line.slice(line.indexOf("] ui: ") + 6).matchAll(FIELD)) {
    out[key] = value.startsWith('"') ? value.slice(1, -1).replaceAll('\\"', '"') : value;
  }
  return out;
}

export interface LogReader {
  seen: number;
  lines(): Promise<string[]>;
  nextState(inputs?: number, timeout?: number): Promise<State>;
}

/** The app's log since this run's launch, and its interface lines. */
export class Log implements LogReader {
  dir = mkdtempSync(join(tmpdir(), "vitdirstat-e2e-"));
  seen = 0;
  // Set by expectLaunch: the log's launch count and length just before a
  // launch, so the previous session isn't read as the new one.
  private before: [number, number] | null = null;

  private async read() {
    const local = join(this.dir, "log.txt");
    await vita(["get", LOG, local]);
    return splitLines(readFileSync(local, "utf8"));
  }

  /** Call just before quitting and launching the app. Until the new process
   * writes its launch line, the newest session in the log is still the old
   * one, with its own "frontend up" and interface lines. */
  async expectLaunch() {
    const text = await this.read();
    this.before = [text.filter(l => LAUNCH.test(l)).length, text.length];
    this.seen = 0;
  }

  async lines() {
    const text = await this.read();
    if (this.before !== null) {
      const launches = text.filter(l => LAUNCH.test(l)).length;
      // More launch lines, or a shorter file because the app moved a big
      // log to log.1.txt at launch, means the new session has begun.
      if (launches > this.before[0] || text.length < this.before[1]) this.before = null;
      else return [];
    }
    // Only the launch line itself; trace values such as "ftp=starting" must not count.
    const start = text.findLastIndex(l => LAUNCH.test(l));
    return text.slice(Math.max(start, 0));
  }

  async waitFor(pattern: RegExp, timeout: number) {
    const deadline = now() + timeout;
    while (now() < deadline) {
      if ((await this.lines()).some(l => pattern.test(l))) return true;
      await sleep(1);
    }
    return false;
  }

  /** The interface state once the app has logged a line for each of the
   * last `inputs` inputs. Some inputs, such as an export, take seconds
   * before their line comes. */
  async nextState(inputs = 1, timeout = 20) {
    const deadline = now() + timeout;
    while (now() < deadline) {
      const ui = (await this.lines()).filter(l => l.includes("] ui: "));
      if (ui.length >= this.seen + inputs) {
        this.seen = ui.length;
        return fields(ui.at(-1)!);
      }
      // Each poll is a new FTP session to VitaCompanion; keep them to one a second.
      await sleep(1);
    }
    throw new NoState("the app logged no interface state after the input");
  }
}

export interface Checker {
  state: State;
  passed: number;
  failed: string[];
  step(name: string, gesture: () => Promise<unknown>, expect?: Expect): Promise<void>;
  check(name: string, ok: boolean, why?: string): void;
  fail(name: string, why: string): void;
  shot(name: string): Promise<void>;
}

export function matches(want: Expect[string], got: string | undefined) {
  if (want === null) return got === undefined;
  if (typeof want === "function") return want(got);
  return got === want;
}

export class Suite implements Checker {
  passed = 0;
  failed: string[] = [];
  state: State = {};
  maxLag = 0;
  private silent = 0;
  private human: Hands;
  private log: LogReader;
  private out: string;

  constructor(human: Hands, log: LogReader, out: string) {
    this.human = human;
    this.log = log;
    this.out = out;
  }

  /** Runs `gesture`, then checks the interface state against `expect`. */
  async step(name: string, gesture: () => Promise<unknown>, expect: Expect = {}) {
    const before = this.human.sent;
    await gesture();
    try {
      this.state = await this.log.nextState(this.human.sent - before);
    } catch (e) {
      if (!(e instanceof NoState)) throw e;
      this.fail(name, e.message);
      this.silent += 1;
      if (this.silent >= 3) {
        // Every later check would fail on the input count, so stop here.
        await this.shot("stopped-answering");
        throw new Fatal(
          "the app stopped answering presses; the Vita may be locked, asleep or on another app (see stopped-answering.png)",
        );
      }
      return;
    }
    this.silent = 0;
    const wrong: string[] = [];
    const inputs = this.state.inputs;
    if (inputs !== String(this.human.sent)) {
      wrong.push(`ghost or lost input: the app acted on ${inputs} of ${this.human.sent} inputs`);
      // Count from the app's number from here on, so one lost press fails
      // one check and not every check after it.
      if (/^\d+$/.test(inputs ?? "")) this.human.sent = Number(inputs);
    }
    const lag = Number((this.state.lag ?? "0ms").replace(/[ms]+$/, "") || 0);
    this.maxLag = Math.max(this.maxLag, lag);
    if (lag > LAG_LIMIT_MS) wrong.push(`input lag ${lag} ms`);
    for (const [key, want] of Object.entries(expect)) {
      const got = this.state[key];
      if (!matches(want, got)) {
        wrong.push(`${key}=${JSON.stringify(got)}` + (typeof want === "function" ? "" : `, wanted ${JSON.stringify(want)}`));
      }
    }
    if (wrong.length) this.fail(name, wrong.join("; "));
    else {
      this.passed += 1;
      say(`  pass  ${name}`);
    }
  }

  check(name: string, ok: boolean, why = "") {
    if (ok) {
      this.passed += 1;
      say(`  pass  ${name}`);
    } else this.fail(name, why);
  }

  fail(name: string, why: string) {
    this.failed.push(name);
    say(`  FAIL  ${name}: ${why}`);
  }

  async shot(name: string) {
    await vita(["screenshot", "--system", join(this.out, `${name}.png`)], false);
  }
}

/** START, then ↓ until the menu is on `item` (such as "Export"), read from
 * the app's state line rather than counted, since the Start menu's rows
 * change with what's installed and running. True when it got there. */
export async function pressToRow(h: Hands, log: LogReader, item: string, limit = 20) {
  await h.press("start");
  for (let i = 0; i < limit; i++) {
    const state = await log.nextState(1);
    if ((state.menu ?? "").startsWith(`${item}:`)) return true;
    await h.press("down");
  }
  await log.nextState(1);
  return false;
}

/** Quits the app if it runs and starts it. Without the pause, a launch that
 * follows a quit can leave the app running behind the home screen. */
export async function startApp() {
  await vita(["cmd", `quit ${TITLE}`], false);
  await sleep(3);
  await vita(["launch", TITLE]);
}

/** The Tailvita-MCP state the app logged last. It logs each change by itself,
 * so this needs no input. Empty before the first one. */
export function tailnetState(lines: string[]): State {
  const line = lines.findLast(l => l.includes("] tailnet: state="));
  return line ? Object.fromEntries([...line.matchAll(FIELD)].map(([, key, value]) => [key, value])) : {};
}

/** A VitaCompanion setup left open on the Vita can raise its screen this long
 * after a launch, in seconds. */
const LATE_SCREEN = 15;

async function stopIfAsked(log: LogReader) {
  const { flow = "none" } = tailnetState(await log.lines());
  if (flow !== "none") throw new Fatal(`a Tailvita-MCP screen is open (${flow}); close it on the Vita first`);
}

/** Presses ↑ until the app logs it, launching it again when it doesn't,
 * since an app behind the home screen gets no presses. ↑ is harmless on the
 * map's top-left tile and on the home screen. Waits first, and stops before
 * any input when a Tailvita-MCP screen is open, since it would take every
 * press meant for the map and × would accept what it asks. */
export async function bringToFront(h: Hands, log: LogReader, settle = LATE_SCREEN) {
  for (let i = 0; i < 3; i++) {
    await sleep(settle);
    await stopIfAsked(log);
    await h.press("up");
    try {
      const state = await log.nextState(1, 6);
      h.sent = Number(state.inputs ?? "0");
      if ((state.flow ?? "none") !== "none") {
        throw new Fatal(`a Tailvita-MCP screen is open (${state.flow}); close it on the Vita first`);
      }
      return;
    } catch (e) {
      if (!(e instanceof NoState)) throw e;
      await vita(["launch", TITLE]);
      await sleep(3);
    }
  }
  throw new Fatal("VitDirStat never came to the front; check the Vita's screen");
}

export const UP = /frontend up/;
export const LOADED = /loaded .*cache-ux0|ux0: scan done/;

/** Quits and starts the app again; inputs count from zero after. */
export async function relaunch(h: Hands, log: Log) {
  await log.expectLaunch();
  await startApp();
  h.sent = 0;
  if (!(await log.waitFor(UP, 60)) || !(await log.waitFor(LOADED, 600))) {
    throw new Fatal("the app didn't come back after a relaunch");
  }
  await sleep(2);
  await bringToFront(h, log);
}

/** Runs a suite's main: a Fatal prints its message and exits 1, and the
 * exit code is otherwise the one main returns. */
export async function runMain(main: () => Promise<number>) {
  let code: number;
  try {
    code = await main();
  } catch (e) {
    if (!(e instanceof Fatal)) throw e;
    process.stderr.write(e.message + "\n");
    code = 1;
  }
  process.exit(code);
}

/** The tally every suite prints at its end; 1 when anything failed. */
export function report(s: Suite, seed: number) {
  say(`\nlongest input lag ${s.maxLag} ms`);
  say(`${s.passed} passed, ${s.failed.length} failed (seed ${seed})`);
  for (const name of s.failed) say(`  failed: ${name}`);
  return s.failed.length ? 1 : 0;
}
