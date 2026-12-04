// Host tests for test/e2e_usb_real.mts: the gate, the stage logic and the
// log checks, against a fake Vita that writes the real backend's log lines.
// No Vita needed.
//
// Usage: node --test test/e2e_usb_real.test.mts
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { beforeEach, describe, it } from "node:test";
import { io } from "./device.mts";
import * as r from "./e2e_usb_real.mts";
import { RELEASE_ALL } from "./traceflag.mts";

const ROOT = join(import.meta.dirname, "..");
const OK = r.OK;
const CARD = "sdstor0:gcd-lp-ign-entire";

const stamp = (lines: string[]) => lines.map((l, i) => `[${String(i).padStart(6)}.000] ${l}`);

function setup({ begin = OK, unmount = OK, start = OK } = {}) {
  return [
    "usb: start on ux0",
    `usb: lock the PS button and menus: ${OK}`,
    `usb: close other apps: ${OK}`,
    "usb: load ux0:data/VitDirStat/module/vdsusb.skprx: 0x400101db",
    "usb: load the bridge ux0:data/VitDirStat/module/vdsbridge.suprx: 0x400a0123 (start 0x0), ready true",
    "usb: the loaded vdsusb: Matches (bridge ready, app ABI 2)",
    `usb: begin the module's session: ${begin}`,
    `usb: mount 0x800 ux0: on "${CARD}" / ""`,
    'usb: mount 0xf00 uma0: on "sdstor0:xmc-lp-ign-userext" / ""',
    `usb: ux0 is on ${CARD}`,
    `usb: stop MTP: ${OK}`,
    "ui: menu=closed usb=connecting",
    `usb: unmount ux0: ${unmount}`,
    `usb: expose ux0 as ${CARD}: info ${OK}, path ${OK}, start ${start}`,
    "usb: USB connected! | ",
  ];
}

/** What reaches the log before the unmount; the rest is held in memory and
 * lost if the app dies. */
function untilUnmount() {
  const log = setup();
  return log.slice(0, log.findIndex(l => l.startsWith("usb: unmount")));
}

function undo({ mount = OK, ending = 'Stopped { device: "ux0" }' } = {}) {
  return [
    `usb: stop USB storage: ${OK}`,
    `usb: mount ux0: ${mount}`,
    `usb: start MTP: ${OK}`,
    `usb: end the module's session: ${OK}`,
    `usb: unload module: ${OK} (0x0)`,
    `usb: unlock the PS button and menus: ${OK}`,
    "usb: session over: None",
    `usb: ${ending}`,
  ];
}

const PROBE_LOG = [
  "usb: start on ux0",
  "usb: load ux0:data/VitDirStat/module/vdsusb.skprx: 0x400101db",
  "usb: load the bridge ux0:data/VitDirStat/module/vdsbridge.suprx: 0x400a0123 (start 0x0), ready true",
  "usb: the loaded vdsusb: Matches (bridge ready, app ABI 2)",
  `usb: begin the module's session: ${OK}`,
  `usb: mount 0x800 ux0: on "${CARD}" / ""`,
  `usb: ux0 is on ${CARD}`,
  `usb: end the module's session: ${OK}`,
  `usb: unload module: ${OK} (0x0)`,
  "usb: USB mode didn't start | The probe found the card, and the log has the details.",
  'usb: session over: Some(View { device: "ux0", phase: Failed("The probe found the card, and the log has the details.") })',
];

const ROOT_LS = "drwxrwxrwx 1 vita vita 0 Nov 27 05:21 app\n-rw-r--r-- 1 vita vita 13 Nov 27 05:21 id.dat\n";
const UMA_LS = "drwxrwxrwx 1 vita vita 0 Nov 27 05:21 music\n";

/** Answers the way the Vita would; `session` is what the next start logs, and
 * ux0 stays unmounted for `outPolls` checks after a start. */
class FakeVita implements r.Device {
  kind: string;
  session: string[];
  outPolls: number;
  afterLs: { [path: string]: string } | null;
  log: string[] = [];
  presses: string[] = [];
  events: string[] = [];
  out = 0;

  constructor(session: string[] = [], { kind = "real", outPolls = 2, afterLs = null as { [path: string]: string } | null } = {}) {
    this.kind = kind;
    this.session = [...session];
    this.outPolls = outPolls;
    this.afterLs = afterLs;
  }

  async launch() {
    const fw = this.kind === "probe" ? ", probe build" : "";
    this.log = ["VitDirStat 0.1.0 starting", `usb: real firmware 0x03650000, PS TV false, supported${fw}`, "frontend up"];
    this.events.push("launch");
  }

  async install(vpk: string) {
    this.events.push(`install ${vpk}`);
  }

  async lines() {
    return this.out ? null : stamp(this.log);
  }

  async listing(path: string) {
    if (this.out && path === "ux0:") return null;
    let text = path === "ux0:" ? ROOT_LS : UMA_LS;
    if (this.afterLs && this.log.length && (this.log.at(-2) ?? "").concat(this.log.at(-1)!).includes("session over")) {
      text = this.afterLs[path] ?? text;
    }
    return r.parseListing(text);
  }

  async mounted() {
    if (this.out) {
      this.out -= 1;
      return false;
    }
    return true;
  }

  async usbRowDowns() {
    return 9;
  }

  async press(...buttons: string[]) {
    this.presses.push(buttons.join(" "));
    if (buttons.at(-1) === "cross" && buttons[0] === "start" && this.session.length) {
      this.log.push(...this.session);
      this.session = [];
      this.out = this.kind === "real" ? this.outPolls : 0;
    }
  }

  async quitApp() {
    this.events.push("quit");
  }

  async shot(name: string) {
    this.events.push(`shot ${name}`);
    return true;
  }
}

function answers(given: { [key: string]: boolean } = {}) {
  const asked: string[] = [];
  const ask: r.Ask = async key => {
    asked.push(key);
    return given[key] ?? true;
  };
  return { ask, asked };
}

async function run(vita: FakeVita, stages: r.Stage[], ask: r.Ask = answers().ask) {
  const rn = new r.Run(vita, ask, "t5.vpk", "t5-probe.vpk", false, 1);
  rn.poll = 0;
  rn.probeWait = 0;
  return [rn, await rn.go(stages)] as const;
}

beforeEach(() => {
  io.say = () => {};
});

describe("the gate", () => {
  it("refuses without Liam's OK before touching the Vita", async () => {
    const made: string[] = [];
    const code = await r.main(["--probe", "--start"], out => {
      made.push(out);
      return new FakeVita();
    });
    assert.equal(code, 2);
    assert.deepEqual(made, []);
  });

  it("needs a stage", async () => {
    assert.equal(
      await r.main(["--i-have-liams-ok"], () => {
        throw new Error("no Vita");
      }),
      2,
    );
  });

  it("runs stages in their fixed order", () => {
    assert.deepEqual(r.parse(["--i-have-liams-ok", "--quit", "--probe", "--suspend"]).stages, ["probe", "suspend", "quit"]);
  });
});

describe("the buttons", () => {
  it("lets go of every button in one command, PS first", () => {
    assert.ok(RELEASE_ALL.startsWith("release ps; release start"), RELEASE_ALL);
    for (const b of ["cross", "circle", "triangle", "square", "up", "down", "left", "right", "l", "r", "select"]) {
      assert.ok(RELEASE_ALL.includes(`release ${b}`), b);
    }
  });
});

describe("the log checks", () => {
  it("needs the lines in order", () => {
    assert.equal(r.checkSequence(stamp([...setup(), ...undo()]), r.expected("start")), null);
    const swapped = stamp([...setup(), ...undo()]);
    const i = swapped.findIndex(l => l.includes("mount ux0:") && !l.includes("unmount"));
    const j = swapped.findIndex(l => l.includes("stop USB storage"));
    [swapped[i], swapped[j]] = [swapped[j], swapped[i]];
    assert.equal(r.checkSequence(swapped, r.expected("start")), "remount");
    assert.equal(r.checkSequence(stamp([...setup({ unmount: "0x80010010" }), ...undo()]), r.expected("start")), "unmount");
  });

  it("counts only the last session", () => {
    const lines = stamp([...setup(), ...undo(), "usb: start on ux0", "usb: lock the PS button and menus: 0x80020001"]);
    assert.equal(r.sessionLines(lines)[0].split("] ")[1], "usb: start on ux0");
    assert.equal(r.checkSequence(r.sessionLines(lines), r.expected("start")), "lock");
  });

  it("notes the computer's leftovers and counts anything else as a change", () => {
    const before = r.parseListing(ROOT_LS);
    const after = r.parseListing(
      ROOT_LS + "drwxrwxrwx 1 vita vita 0 Nov 30 01:00 .fseventsd\n-rw-r--r-- 1 vita vita 4096 Nov 30 01:00 ._id.dat\n",
    );
    assert.deepEqual(r.diffListing(before, after), [["new: ._id.dat", "new: .fseventsd"], []]);
    const changed = r.parseListing(ROOT_LS.replace(" 13 ", " 14 ").replace("app", "apps"));
    assert.deepEqual(r.diffListing(before, changed)[1], ["gone: app", "new: apps", 'changed: id.dat [false,"13"] -> [false,"14"]']);
  });

  it("doesn't count new dates as a change", () => {
    assert.deepEqual(r.diffListing(r.parseListing(ROOT_LS), r.parseListing(ROOT_LS.replaceAll("Nov 27", "Dec 01"))), [[], []]);
  });

  it("finds every expected line in the Rust source", () => {
    const src = ["crates/vitdirstat/src/usb/vita.rs", "crates/vitdirstat/src/usb/session.rs", "crates/vitdirstat/src/vita/mod.rs"]
      .map(p => readFileSync(join(ROOT, p), "utf8"))
      .join("");
    for (const [key, [anchor]] of Object.entries(r.L)) assert.ok(src.includes(anchor), key);
    for (const ending of ["Stopped { device", "Unplugged { device", "Slept { device", "Stranded { device"]) {
      assert.ok(src.includes(ending), ending);
    }
  });
});

describe("the stages", () => {
  it("passes a probe that changes nothing", async () => {
    const v = new FakeVita(PROBE_LOG, { kind: "probe" });
    const [rn, code] = await run(v, ["probe"]);
    assert.equal(code, 0, rn.passed.join("; "));
    assert.ok(v.events.includes("install t5-probe.vpk"));
    assert.ok(rn.passed.includes("the probe changed nothing"));
  });

  it("stops a probe that found vdsusb already loaded, which proves nothing", async () => {
    const log = [...PROBE_LOG];
    log[1] = "usb: vdsusb is still loaded from an earlier session; checking it";
    const [rn, code] = await run(new FakeVita(log, { kind: "probe" }), ["probe"]);
    assert.equal(code, 1);
    assert.ok(!rn.passed.includes("the probe loaded vdsusb after the app's launch"));
  });

  it("catches the crash seen on the Vita at the bridge", async () => {
    // 1d17b4b: the load worked, then nothing: the app died on its first
    // syscall. A bridge that didn't fill its table looks like this too.
    for (const log of [
      PROBE_LOG.slice(0, 2),
      [...PROBE_LOG.slice(0, 2), "usb: load the bridge x: 0x400a0123 (start 0x0), ready false"],
    ]) {
      assert.equal((await run(new FakeVita(log, { kind: "probe" }), ["probe"]))[1], 1);
    }
  });

  it("stops the start at an outdated module before anything is unmounted", async () => {
    const log = setup();
    const i = log.findIndex(l => l.includes("the loaded vdsusb"));
    const short = [...log.slice(0, i), "usb: the loaded vdsusb: Outdated (bridge not loaded, app ABI 2)", "usb: session over: None"];
    const [rn, code] = await run(new FakeVita(short, { outPolls: 0 }), ["start"]);
    assert.equal(code, 1);
    assert.ok(!rn.passed.includes("the log shows every start step in order"));
  });

  it("calls a probe that unmounts a surprise", async () => {
    const log = [...PROBE_LOG.slice(0, 5), `usb: unmount ux0: ${OK}`, ...PROBE_LOG.slice(5)];
    const [rn, code] = await run(new FakeVita(log, { kind: "probe" }), ["probe"]);
    assert.equal(code, 1);
    assert.ok(!rn.passed.includes("the probe changed nothing"));
  });

  it("stops the run when the probe refuses the card", async () => {
    const log = [...PROBE_LOG.slice(0, 4), "usb: won't expose ux0: sdstor0:gcd-lp-ign-entire is also used by grw0:", ...PROBE_LOG.slice(5)];
    const v = new FakeVita(log, { kind: "probe" });
    assert.equal((await run(v, ["probe", "start"]))[1], 1);
    assert.ok(!v.events.includes("install t5.vpk"));
  });

  it("refuses a build with the stub", async () => {
    const v = new FakeVita(PROBE_LOG, { kind: "probe" });
    v.launch = async () => {
      v.log = ["usb: real firmware 0x03650000, PS TV false, supported, stub backend", "frontend up"];
    };
    assert.equal((await run(v, ["probe"]))[1], 1);
  });

  it("hands over, stops blind and checks every undo step", async () => {
    const v = new FakeVita([...setup(), ...undo()]);
    const { ask, asked } = answers();
    const [rn, code] = await run(v, ["start"], ask);
    assert.equal(code, 0, rn.passed.join("; "));
    assert.deepEqual(asked, ["start-connected", "start-ejected"]);
    // The stop goes in by count, since the log is out of reach.
    assert.equal(v.presses.at(-1), "start " + "down ".repeat(9) + "cross cross");
    assert.ok(rn.passed.includes("the log shows every start step in order"));
  });

  it("catches a remount that failed", async () => {
    const v = new FakeVita([...setup(), ...undo({ mount: "0x80010013", ending: 'Stranded { device: "ux0" }' })]);
    const [rn, code] = await run(v, ["start"]);
    assert.equal(code, 1);
    assert.ok(!rn.passed.includes("the log shows every start step in order"));
  });

  it("stops USB mode and waits for ux0 when Liam says no", async () => {
    const v = new FakeVita([...setup(), ...undo()], { outPolls: 3 });
    const { ask, asked } = answers({ "start-connected": false });
    assert.equal((await run(v, ["start", "suspend"], ask))[1], 1);
    assert.deepEqual(asked, ["start-connected"]);
    assert.equal(v.presses.at(-1), "start " + "down ".repeat(9) + "cross cross");
  });

  it("needs each of unplug, suspend and quit to end its own way", async () => {
    assert.equal((await run(new FakeVita([...setup(), ...undo({ ending: 'Unplugged { device: "ux0" }' })]), ["unplug"]))[1], 0);
    const slept = [...setup(), "usb: the module took the card back for a suspend", ...undo({ ending: 'Slept { device: "ux0" }' })];
    assert.equal((await run(new FakeVita(slept), ["suspend"]))[1], 0);
    // A suspend without the module's mark is a surprise.
    assert.equal((await run(new FakeVita([...setup(), ...undo({ ending: 'Slept { device: "ux0" }' })]), ["suspend"]))[1], 1);
    // An unplug that ended as a stop is one too.
    assert.equal((await run(new FakeVita([...setup(), ...undo()]), ["unplug"]))[1], 1);
  });

  it("needs the module to give ux0 back after a quit", async () => {
    // The app dies before its held lines reach the card.
    const v = new FakeVita(untilUnmount());
    const [rn, code] = await run(v, ["quit"]);
    assert.equal(code, 0, rn.passed.join("; "));
    assert.ok(v.events.includes("quit"));
    assert.equal(v.events.filter(e => e === "launch").length, 2);
    assert.equal((await run(new FakeVita(untilUnmount(), { outPolls: 1e12 }), ["quit"]))[1], 1);
  });

  it("calls files the computer changed a surprise", async () => {
    const afterLs = { "ux0:": ROOT_LS + "-rw-r--r-- 1 vita vita 9 Nov 30 01:00 notes.txt\n" };
    const [rn, code] = await run(new FakeVita([...setup(), ...undo()], { afterLs }), ["start"]);
    assert.equal(code, 1);
    assert.ok(rn.passed.includes("the log shows every start step in order"));
  });
});
