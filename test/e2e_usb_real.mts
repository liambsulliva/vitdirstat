// USB mode on a real PS Vita with the real kernel module. Run only with
// Liam's OK: it loads vdsusb, unmounts ux0 and hands the card to a computer.
// The runbook is in kmod/README.md.
//
// Each stage is its own flag, and stages run in this order:
//
//   --probe    the usb-probe build: load the module, log the mount table and
//              its decision, unload it. Nothing is unmounted.
//   --start    a real start with the cable in; the computer sees the card,
//              Liam ejects it, the script stops USB mode.
//   --unplug   as --start, but Liam pulls the cable instead of a stop.
//   --suspend  as --start, but Liam puts the Vita to sleep and wakes it.
//   --quit     as --start, but the script quits the app mid-session, so the
//              module's exit handler has to give ux0 back.
//
// Every stage lists ux0: and uma0: before and after, checks the log for each
// step and its undo, takes screenshots, and stops at the first surprise,
// leaving ux0 mounted where it can.
//
// Liam's steps by hand are questions. On a terminal they're asked there;
// otherwise the script waits for a file `<confirm-dir>/<key>.yes` (or `.no`),
// which whoever relays Liam's answer creates.
//
// Usage: node test/e2e_usb_real.mts --i-have-liams-ok [--probe] [--start]
//          [--unplug] [--suspend] [--quit] [--vpk PATH] [--probe-vpk PATH]
//          [--skip-install] [--out DIR] [--confirm-dir DIR]
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, readSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { parseArgs } from "node:util";
import {
  Fatal,
  Human,
  Log,
  TITLE,
  UP,
  bringToFront,
  now,
  runMain,
  say,
  sleep,
  splitLines,
  startApp,
  vita,
  VITA,
} from "./device.mts";
import { protect, setTrace } from "./traceflag.mts";

export const STAGES = ["probe", "start", "unplug", "suspend", "quit"] as const;
export type Stage = (typeof STAGES)[number];
const DEVICE = "ux0";
const LISTED = ["ux0:", "uma0:"];
// What a computer adds to a FAT or exFAT card it mounts. Listed, not a surprise.
const COMPUTER_LEFTOVERS =
  /^(\.fseventsd|\.Spotlight-V100|\.Trashes|\.TemporaryItems|\._.*|System Volume Information|\$RECYCLE\.BIN)$/;
const MOUNT_WAIT = 90;
export const OK = "0x00000000";

// The log lines each stage expects, in order, as [anchor, pattern]. The
// anchor is the format string's text as it stands in the Rust source, so a
// host test catches a log line that changed; the pattern matches the line.
export const L = {
  start: ["usb: start on {device}", new RegExp(`usb: start on ${DEVICE}$`)],
  lock: ["usb: lock the PS button and menus: ", new RegExp(`usb: lock the PS button and menus: ${OK}`)],
  apps: ["usb: close other apps: ", /usb: close other apps: /],
  load: ["usb: load {MODULE_PATH}: ", /usb: (load \S+: 0x[0-9a-f]{8}|vdsusb is still loaded from an earlier session)/],
  bridge: ["usb: load the bridge {BRIDGE_PATH}: ", /usb: load the bridge \S+: 0x[0-9a-f]{8} \(start 0x0\), ready true$/],
  module: ["usb: the loaded {MODULE_NAME}: ", /usb: the loaded vdsusb: Matches /],
  begin: ["usb: begin the module's session: ", new RegExp(`usb: begin the module's session: ${OK}`)],
  table: ["usb: mount {:#x} {} on ", /usb: mount 0x[0-9a-f]+ \S*:? on /],
  card: ["usb: {device} is on {block}", new RegExp(`usb: ${DEVICE} is on sdstor0:\\S+$`)],
  mtp_off: ["usb: stop MTP: ", /usb: stop MTP: /],
  unmount: ["usb: unmount {device}: ", new RegExp(`usb: unmount ${DEVICE}: ${OK}`)],
  expose: [
    "usb: expose {device} as {card}: ",
    new RegExp(`usb: expose ${DEVICE} as sdstor0:\\S+: info ${OK}, path ${OK}, start ${OK}`),
  ],
  connected: ['format!("{} | {}", v.heading(), v.line())', /usb: USB connected! \| $/],
  vstor_off: ["usb: stop USB storage: ", /usb: stop USB storage: /],
  remount: ["usb: mount {device}: ", new RegExp(`usb: mount ${DEVICE}: ${OK}`)],
  mtp_on: ["usb: start MTP: ", /usb: start MTP: /],
  end: ["usb: end the module's session: ", /usb: end the module's session: /],
  unlock: ["usb: unlock the PS button and menus: ", /usb: unlock the PS button and menus: /],
  over: ["usb: session over: ", /usb: session over: /],
  slept: ["usb: the module took the card back for a suspend", /usb: the module took the card back for a suspend/],
  probe_line: [
    "The probe found the card, and the log has the details.",
    /usb: USB mode didn't start \| The probe found the card, and the log has the details\./,
  ],
} satisfies { [key: string]: [string, RegExp] };
type Key = keyof typeof L;

const ENDINGS: { [stage: string]: RegExp } = {
  start: /usb: Stopped \{ device: "ux0" \}/,
  unplug: /usb: Unplugged \{ device: "ux0" \}/,
  suspend: /usb: Slept \{ device: "ux0" \}/,
};
const SETUP: Key[] = ["start", "lock", "apps", "load", "bridge", "module", "begin", "table", "card", "mtp_off", "unmount", "expose"];
const UNDO: Key[] = ["vstor_off", "remount", "mtp_on", "end", "unlock", "over"];
// The popup's line comes from the frame loop and "session over" from the
// session thread, so neither is held to an order against the other.
const PROBE: Key[] = ["start", "load", "bridge", "module", "begin", "table", "card", "end"];
// A probe must load vdsusb itself, after the app's launch: with a copy left
// loaded from earlier, the bridge's imports would resolve either way and the
// probe couldn't tell a fixed build from a broken one.
const REUSED = /usb: vdsusb is still loaded from an earlier session/;
// Lines a probe must never log: it changes nothing.
const PROBE_NEVER = [/usb: unmount /, /usb: expose /, /usb: stop MTP/, /usb: lock the PS/, /usb: close other apps/];

/** Something the stage didn't expect; the run stops here. */
class Surprise extends Error {}

/** The keys of the log lines a stage must show, in order. */
export function expected(stage: Stage): Key[] {
  if (stage === "probe") return PROBE;
  if (stage === "suspend") return [...SETUP, "connected", "slept", ...UNDO];
  // The app dies with its held lines; only what it wrote before the unmount
  // reaches the log.
  if (stage === "quit") return SETUP.slice(0, SETUP.indexOf("unmount"));
  return [...SETUP, "connected", ...UNDO];
}

/** Finds each key's line after the previous one's. Returns the first key
 * that is missing, or null. */
export function checkSequence(lines: string[], keys: Key[]) {
  let i = 0;
  for (const key of keys) {
    const pattern = L[key][1];
    while (i < lines.length && !pattern.test(lines[i])) i += 1;
    if (i === lines.length) return key;
    i += 1;
  }
  return null;
}

/** The lines from the last session's start on. */
export function sessionLines(lines: string[]) {
  const start = lines.findLastIndex(l => L.start[1].test(l));
  return start < 0 ? [] : lines.slice(start);
}

type Listing = Map<string, [isDir: boolean, size: string]>;

/** `vita ls` output by name as [isDir, size]; dates are left out, since a
 * mount or a read can touch them. */
export function parseListing(text: string): Listing {
  const out: Listing = new Map();
  for (const line of splitLines(text)) {
    const parts = line.trim().split(/\s+/);
    if (parts.length < 9 || line.startsWith("vita:")) continue;
    const isDir = parts[0].startsWith("d");
    out.set(line.trim().replace(/^(\S+\s+){8}/, ""), [isDir, isDir ? "" : parts[4]]);
  }
  return out;
}

/** [added by the computer, other changes] between two listings. */
export function diffListing(before: Listing, after: Listing): [string[], string[]] {
  const leftovers: string[] = [];
  const changes: string[] = [];
  for (const name of [...new Set([...before.keys(), ...after.keys()])].sort()) {
    const a = before.get(name);
    const b = after.get(name);
    if (!a) (COMPUTER_LEFTOVERS.test(name) ? leftovers : changes).push(`new: ${name}`);
    else if (!b) changes.push(`gone: ${name}`);
    else if (a[0] !== b[0] || a[1] !== b[1]) changes.push(`changed: ${name} ${JSON.stringify(a)} -> ${JSON.stringify(b)}`);
  }
  return [leftovers, changes];
}

/** Everything the stages do on the Vita, so the host tests can stand in. */
export interface Device {
  listing(path: string): Promise<Listing | null>;
  mounted(): Promise<boolean>;
  lines(): Promise<string[] | null>;
  press(...buttons: string[]): Promise<void>;
  usbRowDowns(): Promise<number>;
  install(vpk: string): Promise<void>;
  launch(): Promise<void>;
  quitApp(): Promise<void>;
  shot(name: string): Promise<boolean>;
}

const run = (args: string[]) => {
  const r = spawnSync(VITA, args, { encoding: "utf8" });
  return { code: r.status ?? 1, stdout: r.stdout ?? "" };
};

class Vita implements Device {
  private out: string;
  private human: Human;
  private log = new Log();

  constructor(out: string, seed = 7) {
    this.out = out;
    this.human = new Human(seed);
  }

  async listing(path: string) {
    const r = run(["ls", path]);
    return r.code === 0 ? parseListing(r.stdout) : null;
  }

  async mounted() {
    return run(["ls", "ux0:data/VitDirStat"]).code === 0;
  }

  async lines() {
    try {
      return await this.log.lines();
    } catch (e) {
      if (e instanceof Fatal) return null;
      throw e;
    }
  }

  press(...buttons: string[]) {
    return this.human.press(...buttons);
  }

  /** ↓ presses from the menu's first row to the USB row, read from the state
   * line while ux0 is still mounted, so the stop can be pressed blind once
   * the log is out of reach. Closes the menu again. */
  async usbRowDowns() {
    await this.press("start");
    for (let downs = 0; downs < 20; downs++) {
      if (((await this.log.nextState(1)).menu ?? "").startsWith("Usb:")) {
        await this.press("circle");
        await this.log.nextState(1);
        return downs;
      }
      await this.press("down");
    }
    throw new Surprise("the Start menu has no USB row");
  }

  async install(vpk: string) {
    await vita(["cmd", `quit ${TITLE}`], false);
    await vita(["install", vpk]);
  }

  async launch() {
    await startApp();
    this.log.seen = 0;
    this.human.sent = 0;
    if (!(await this.log.waitFor(UP, 60))) throw new Surprise("VitDirStat didn't come up");
    await sleep(2);
    await bringToFront(this.human, this.log);
  }

  async quitApp() {
    await vita(["cmd", `quit ${TITLE}`], false);
  }

  async shot(name: string) {
    return run(["screenshot", "--system", join(this.out, `${name}.png`)]).code === 0;
  }
}

export type Ask = (key: string, question: string) => Promise<boolean>;

function readLine() {
  const byte = Buffer.alloc(1);
  let text = "";
  while (readSync(0, byte, 0, 1, null) === 1 && byte[0] !== 10) text += byte.toString("latin1");
  return text;
}

/** Liam's steps: on a terminal, asked there; otherwise answered with a
 * `<key>.yes` or `<key>.no` file in `folder`. */
function asker(folder: string, timeout = 20 * 60): Ask {
  return async (key, question) => {
    say(`\n>>> LIAM: ${question}`);
    if (process.stdin.isTTY) {
      process.stdout.write("    yes or no? ");
      return readLine().trim().toLowerCase().startsWith("y");
    }
    mkdirSync(folder, { recursive: true });
    const yes = join(folder, `${key}.yes`);
    const no = join(folder, `${key}.no`);
    say(`    answer with: touch ${yes}   (or ${no})`);
    const deadline = now() + timeout;
    while (now() < deadline) {
      for (const [path, answer] of [
        [yes, true],
        [no, false],
      ] as const) {
        if (existsSync(path)) {
          rmSync(path);
          return answer;
        }
      }
      await sleep(2);
    }
    return false;
  };
}

export class Run {
  private vita: Device;
  private ask: Ask;
  private wait: number;
  private realVpk: string;
  private probeVpk: string;
  private skipInstall: boolean;
  private installed: string | null = null;
  private downs: number | null = null;
  passed: string[] = [];
  // Seconds between looks at ux0 while waiting for it, and how long a probe
  // gets to report.
  poll = 2;
  probeWait = 30;

  constructor(vita: Device, ask: Ask, realVpk: string, probeVpk: string, skipInstall: boolean, wait = MOUNT_WAIT) {
    this.vita = vita;
    this.ask = ask;
    this.realVpk = realVpk;
    this.probeVpk = probeVpk;
    this.skipInstall = skipInstall;
    this.wait = wait;
  }

  private ok(what: string) {
    this.passed.push(what);
    say(`  pass  ${what}`);
  }

  private require(cond: boolean, what: string, why = "") {
    if (!cond) throw new Surprise(what + (why ? `: ${why}` : ""));
    this.ok(what);
  }

  /** ux0: and uma0: at the top level. `show` prints them, so the runbook's
   * check after a restart has something to compare with. */
  private async listings(show = false) {
    const out = new Map<string, Listing>();
    for (const path of LISTED) {
      const got = await this.vita.listing(path);
      if (got === null && path === "ux0:") throw new Surprise("ux0: can't be listed");
      out.set(path, got ?? new Map());
      if (show) {
        const names = [...out.get(path)!].sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0)).map(([n, [d]]) => n + (d ? "/" : ""));
        say(`  before  ${path} ${names.join(", ")}`);
      }
    }
    return out;
  }

  private compare(before: Map<string, Listing>, after: Map<string, Listing>, allowComputer: boolean) {
    for (const path of LISTED) {
      const [leftovers, changes] = diffListing(before.get(path)!, after.get(path)!);
      if (leftovers.length) {
        say(`  note  the computer left ${leftovers.join(", ")} on ${path}`);
        if (!allowComputer) changes.push(...leftovers);
      }
      this.require(!changes.length, `${path} listing unchanged`, changes.join("; "));
    }
  }

  private async build(kind: "probe" | "real") {
    const vpk = kind === "probe" ? this.probeVpk : this.realVpk;
    if (this.installed !== kind) {
      if (!this.skipInstall) await this.vita.install(vpk);
      this.installed = kind;
    }
    await this.vita.launch();
    const lines = (await this.vita.lines()) ?? [];
    const want = kind === "probe" ? /, probe build/ : /supported$/;
    const fw = lines.filter(l => l.includes("usb: real firmware"));
    const last = fw.at(-1);
    this.require(
      last !== undefined && !last.includes("hidden") && want.test(last) && !last.includes("stub"),
      `the ${kind} build runs with USB mode shown`,
      last ?? "no firmware line",
    );
  }

  private async waitMounted() {
    const deadline = now() + this.wait;
    while (now() < deadline) {
      if (await this.vita.mounted()) return true;
      await sleep(this.poll);
    }
    return false;
  }

  private async checkLog(stage: Stage) {
    const lines = await this.vita.lines();
    this.require(lines !== null, "the log reads after the stage");
    const since = sessionLines(lines!);
    const missing = checkSequence(since, expected(stage));
    this.require(
      missing === null,
      `the log shows every ${stage} step in order`,
      `missing or out of order: ${missing} (${missing ? L[missing][1].source : ""})`,
    );
    if (stage in ENDINGS) {
      this.require(since.some(l => ENDINGS[stage].test(l)), `the ${stage} ending is logged`, ENDINGS[stage].source);
    }
    if (since.some(l => /usb: Stranded/.test(l))) throw new Surprise("ux0 is stranded: see the runbook");
    return since;
  }

  private async startSession(stage: Stage) {
    const downs = (this.downs = await this.vita.usbRowDowns());
    await this.vita.shot(`${stage}-before`);
    await this.vita.press("start", ...Array(downs).fill("down"), "cross");
    return downs;
  }

  private async connected(stage: Stage) {
    const good = await this.ask(
      `${stage}-connected`,
      'Does the Vita show "USB connected!" and the computer a disk named "PS Vita"? ' +
        "Press the PS button once too: VitDirStat must stay on screen.",
    );
    this.require(good, "the computer sees the card and the PS button is locked");
    await this.vita.shot(`${stage}-connected`);
    this.require(await this.ask(`${stage}-ejected`, 'Eject "PS Vita" on the computer, then answer yes.'), "Liam ejected the card");
  }

  private async probe() {
    say("stage: probe");
    await this.build("probe");
    const before = await this.listings(true);
    const downs = (this.downs = await this.vita.usbRowDowns());
    await this.vita.press("start", ...Array(downs).fill("down"), "cross");
    const deadline = now() + this.probeWait;
    let since: string[];
    for (;;) {
      since = sessionLines((await this.vita.lines()) ?? []);
      if (since.some(l => L.probe_line[1].test(l)) || now() >= deadline) break;
      await sleep(2);
    }
    await this.vita.shot("probe-done");
    const shown = new RegExp(`${L.table[1].source}|${L.card[1].source}|usb: won't expose`);
    for (const line of since) if (shown.test(line)) say(`  log   ${line}`);
    this.require(
      !since.some(l => REUSED.test(l)),
      "the probe loaded vdsusb after the app's launch",
      "vdsusb was already loaded: restart the Vita (Liam's OK) and run the probe again",
    );
    this.require(
      checkSequence(since, PROBE) === null,
      "the probe loaded, read the table, chose a card and unloaded",
      `missing: ${checkSequence(since, PROBE)}`,
    );
    this.require(since.some(l => L.probe_line[1].test(l)), "the popup says the probe found the card");
    const bad = since.filter(l => PROBE_NEVER.some(p => p.test(l)));
    this.require(!bad.length, "the probe changed nothing", bad.join("; "));
    await this.vita.press("cross");
    this.compare(before, await this.listings(), false);
  }

  private async real(stage: Stage) {
    say(`stage: ${stage}`);
    await this.build("real");
    const before = await this.listings(true);
    const downs = await this.startSession(stage);
    await this.connected(stage);
    if (stage === "start") await this.vita.press("start", ...Array(downs).fill("down"), "cross", "cross");
    else if (stage === "unplug") {
      this.require(await this.ask("unplug-pulled", "Pull the USB cable out of the Vita now, then answer yes."), "Liam pulled the cable");
    } else if (stage === "suspend") {
      this.require(
        await this.ask(
          "suspend-woke",
          "Press the power button once so the Vita sleeps, wait ten seconds, " +
            "press it again and unlock the screen. Answer yes once it's awake.",
        ),
        "Liam put the Vita to sleep and woke it",
      );
    } else if (stage === "quit") await this.vita.quitApp();
    this.require(await this.waitMounted(), "ux0 is mounted again", `not within ${this.wait} s`);
    // Before any relaunch: the log reader starts at the newest launch.
    await this.checkLog(stage);
    if (stage === "quit") {
      await this.vita.launch();
      this.ok("VitDirStat starts again after the module cleaned up");
    }
    await this.vita.shot(`${stage}-after`);
    this.compare(before, await this.listings(), true);
    if (stage === "unplug") await this.ask("unplug-replugged", "Plug the USB cable back in for the next stage, then answer yes.");
  }

  /** After a surprise: stop USB mode if ux0 is out, and say what's left. */
  private async makeSafe() {
    if (await this.vita.mounted()) {
      say("  ux0 is mounted.");
      return true;
    }
    say("  ux0 isn't mounted; stopping USB mode from the menu.");
    if (this.downs === null) {
      say(
        "  The USB row was never found, so USB mode can't be stopped from here. " +
          'Follow "If ux0 stays unmounted" in kmod/README.md.',
      );
      return false;
    }
    try {
      await this.vita.press("start", ...Array(this.downs).fill("down"), "cross", "cross");
    } catch (e) {
      if (!(e instanceof Fatal)) throw e;
    }
    if (await this.waitMounted()) {
      say("  ux0 is mounted again.");
      return true;
    }
    say('  ux0 is still not mounted. Follow "If ux0 stays unmounted" in kmod/README.md.');
    return false;
  }

  async go(stages: Stage[]) {
    try {
      for (const stage of stages) {
        if (stage === "probe") await this.probe();
        else await this.real(stage);
      }
    } catch (e) {
      if (!(e instanceof Surprise)) throw e;
      say(`\nSURPRISE: ${e.message}`);
      await this.makeSafe();
      return 1;
    }
    say(`\n${this.passed.length} checks passed: ${stages.join(", ")}`);
    return 0;
  }
}

export function parse(argv: string[]) {
  const { values } = parseArgs({
    args: argv,
    options: {
      "i-have-liams-ok": { type: "boolean", default: false },
      ...Object.fromEntries(STAGES.map(s => [s, { type: "boolean" as const, default: false }])),
      vpk: { type: "string", default: "t5.vpk" },
      "probe-vpk": { type: "string", default: "t5-probe.vpk" },
      "skip-install": { type: "boolean", default: false },
      out: { type: "string", default: join(tmpdir(), "vitdirstat-usb-real") },
      "confirm-dir": { type: "string", default: join(tmpdir(), "vitdirstat-usb-real-answers") },
    },
  });
  const v = values as { [key: string]: string | boolean };
  return {
    ok: v["i-have-liams-ok"] === true,
    stages: STAGES.filter(s => v[s] === true),
    vpk: String(v.vpk),
    probeVpk: String(v["probe-vpk"]),
    skipInstall: v["skip-install"] === true,
    out: String(v.out),
    confirmDir: String(v["confirm-dir"]),
  };
}

export async function main(argv: string[], makeVita?: (out: string) => Device, ask?: Ask) {
  const args = parse(argv);
  if (!args.ok) {
    say(
      "Refusing to start: this loads the real kernel module and unmounts ux0. Run it only with Liam's OK, " +
        "with --i-have-liams-ok. The runbook is in kmod/README.md.",
    );
    return 2;
  }
  if (!args.stages.length) {
    say("Pick at least one stage: " + STAGES.map(s => `--${s}`).join(", "));
    return 2;
  }
  mkdirSync(args.out, { recursive: true });
  const device = (makeVita ?? (out => new Vita(out)))(args.out);
  if (!makeVita) {
    // Restores the flag at exit, SIGTERM included, after letting go of every
    // button.
    protect();
    setTrace("dry\n");
  }
  const runner = new Run(device, ask ?? asker(args.confirmDir), args.vpk, args.probeVpk, args.skipInstall);
  say(`real USB stages: ${args.stages.join(", ")}; screens in ${args.out}`);
  return runner.go(args.stages);
}

if (import.meta.main) await runMain(() => main(process.argv.slice(2)));
