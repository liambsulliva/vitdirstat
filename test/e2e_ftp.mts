// End-to-end tests of the FTP server and its screens on a real PS Vita.
//
// Drives the Start menu, the FTP dialog, the stop confirm, the footer item
// and Settings (changing a value and changing it back, so nothing is saved)
// with human-timed buttons and touches, and signs in from this machine with
// the PIN the app shows. Only reads go over FTP: PWD, CWD, LIST, NLST, SIZE
// and RETR. Tailnet mode is checked only up to "the daemon isn't running",
// since the Vita's daemon has no local API until Liam approves the new build;
// the rest runs against a mock on the host (`cargo test -p vitdirstat
// tailnet`). Writes, deletes and renames are tested on the host (`cargo test
// -p vitdirstat ftp`), never on the card.
//
// Runs on its own or as a section of test/e2e.mts.
//
// Usage: node test/e2e_ftp.mts [--seed N] [--skip-install] [--vpk PATH] [--out DIR]
import { createHash } from "node:crypto";
import { mkdtempSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  Fatal,
  Human,
  LOADED,
  LOG,
  Log,
  Suite,
  TITLE,
  UP,
  now,
  report,
  runMain,
  say,
  sleep,
  splitLines,
  vita,
  type Expect,
  type Hands,
  type State,
} from "./device.mts";
import { suiteArgs } from "./e2e_viewers.mts";
import { Ftp, FtpError, openRoute, type Route } from "./ftp.mts";
import { protect, setTrace } from "./traceflag.mts";

const CACHE = "ux0:data/VitDirStat/cache-ux0.bin";

function address(state: State): [string, number] | null {
  const m = /^ftp:\/\/([\d.]+):(\d+)$/.exec(state.ftp ?? "");
  return m ? [m[1], Number(m[2])] : null;
}

/** Signs in through the vita tool's route, which may run through the Mac when
 * this machine isn't on the Vita's network. */
async function signIn(route: Route, host: string, port: number, pin: string) {
  const ftp = await Ftp.open(route, host, port, 20);
  try {
    await ftp.login("anyone", pin);
  } catch (e) {
    ftp.close();
    throw e;
  }
  return ftp;
}

/** What the app's data folder holds, to show nothing changed. */
async function listing() {
  return splitLines(await vita(["ls", "ux0:data/VitDirStat"], false))
    .filter(l => !/log(\.1)?\.txt\s*$/.test(l))
    .sort()
    .join("\n");
}

const menuOpen = (v: string | undefined) => v !== "closed";
const starts = (prefix: string) => (v: string | undefined) => (v ?? "").startsWith(prefix);

/** With the menu open, ↑ until the highlighted row is `row`, one checked
 * press at a time. ↑ from the first row wraps to the last. */
async function toRow(s: Suite, h: Hands, row: string, name: string) {
  for (let i = 0; i < 8; i++) {
    if ((s.state.menu ?? "").startsWith(row + ":")) return true;
    await s.step(`↑ looks for ${name}`, () => h.press("up"), { menu: menuOpen });
  }
  s.fail(`the menu has ${name}`, s.state.menu ?? "");
  return false;
}

/** START, ↑ to `row`, ×, then checks `expect`. */
async function openRow(s: Suite, h: Hands, row: string, name: string, expect: Expect) {
  await s.step("START opens the menu", () => h.press("start"), { menu: menuOpen });
  if (await toRow(s, h, row, name)) await s.step(`× runs ${name}`, () => h.press("cross"), expect);
}

/** The Tailnet row on a Vita whose daemon doesn't serve the local API (not
 * installed, not running, or a build from before it). */
async function tailnetSection(s: Suite, h: Hands) {
  say("Tailnet");
  const state = s.state.tailnet;
  if (state === "absent") {
    await s.step("START opens the menu", () => h.press("start"), { menu: menuOpen });
    const seen = new Set<string>();
    for (let i = 0; i < 8; i++) {
      seen.add((s.state.menu ?? "").split(":")[0]);
      await s.step("↑ walks the menu", () => h.press("up"));
    }
    s.check("no Tailnet row without the daemon", !seen.has("Tailnet"), JSON.stringify([...seen]));
    await s.step("○ closes the menu", () => h.press("circle"), { menu: "closed" });
    return;
  }
  s.check("the daemon reads as not running", state === "NotRunning", `tailnet=${state}`);
  await openRow(s, h, "Tailnet", "Start FTP over Tailnet", {
    menu: starts("Tailnet:"),
    connect: "none",
    ftp: "off",
    toast: "Open the Tailnet Daemon bubble first.",
  });
  await s.shot("tailnet-not-running");
  await s.step("○ closes the menu", () => h.press("circle"), { menu: "closed" });
}

/** Whether `run` throws; any error counts, as a refused or dropped session does. */
async function throws(run: () => Promise<unknown>) {
  try {
    await run();
    return false;
  } catch (e) {
    if (e instanceof Fatal) throw e;
    return true;
  }
}

const why = (e: unknown) => (e instanceof Error ? `${e.constructor.name}: ${e.message}` : String(e));

export async function section(s: Suite, h: Hands, log: Log) {
  say("FTP");
  const before = await listing();
  await s.step("START opens the menu", () => h.press("start"), { menu: menuOpen });
  await s.step("↑ lands on Settings", () => h.press("up"), { menu: starts("Settings:") });
  await toRow(s, h, "Ftp", "Start FTP server");
  await s.shot("ftp-menu");
  await s.step("○ changes their mind", () => h.press("circle"), { menu: "closed", connect: "none", ftp: "off" });
  await openRow(s, h, "Ftp", "Start FTP server", {
    menu: "closed",
    connect: "Dialog",
    via: "Wifi",
    ftp: v => v === "pending" || starts("ftp://")(v),
  });
  // The server starts on its own thread; the dialog fills in when it's up.
  s.check("the server starts", await log.waitFor(/ftp listening on port/, 10), "no 'ftp listening' line");
  await s.step("△ does nothing in the dialog", () => h.press("triangle"), {
    connect: "Dialog",
    ftp: starts("ftp://"),
    pin: v => /^\d{6}$/.test(v ?? ""),
  });
  await s.shot("ftp-dialog");
  const state = { ...s.state };
  const where = address(state);
  const pin = state.pin ?? "";
  if (!where) {
    s.fail("the dialog shows an address", state.ftp ?? "");
    return;
  }
  const [host, port] = where;
  const route = await openRoute();
  try {
    await signedIn(s, h, log, route, host, port, pin, state);
  } finally {
    route.close();
  }

  say("Settings");
  await openRow(s, h, "Settings", "Settings", { settings: v => v !== "closed" });
  await s.shot("settings");
  // Other features' rows come first; walk down to the FTP port by name.
  for (let i = 0; i < 12 && !(s.state.settings ?? "").startsWith("ftp_port:"); i++) {
    await s.step("↓ looks for FTP port", () => h.press("down"), { settings: v => v !== "closed" });
  }
  await s.step("→ changes the port", () => h.press("right"), { settings: "ftp_port:2122" });
  await s.step("← puts it back", () => h.press("left"), { settings: "ftp_port:2121" });
  await s.step("○ closes Settings", () => h.press("circle"), { settings: "closed", menu: "closed" });
  await tailnetSection(s, h);
  s.check("nothing on the card changed", (await listing()) === before, "the app's data folder changed");
}

async function signedIn(
  s: Suite,
  h: Hands,
  log: Log,
  route: Route,
  host: string,
  port: number,
  pin: string,
  state: State,
) {
  let ftp: Ftp | null = null;
  try {
    const wrong = pin !== "000000" ? "000000" : "111111";
    try {
      await (await signIn(route, host, port, wrong)).quit();
      s.fail("a wrong PIN is refused", "signed in");
    } catch (e) {
      if (!(e instanceof FtpError)) throw e;
      s.check("a wrong PIN is refused", e.message.startsWith("530"), e.message);
    }
    ftp = await signIn(route, host, port, pin);
    s.check("the PIN signs in with any username", true);
    let pwd = await ftp.pwd();
    s.check("PWD starts at the root", pwd === "/", pwd);
    const roots = await ftp.nlst();
    s.check("the root lists the devices", roots.includes("ux0:"), JSON.stringify(roots));
    s.check("ur0 is hidden", !roots.includes("ur0:"), JSON.stringify(roots));
    await ftp.cwd("/ux0:/data/VitDirStat");
    pwd = await ftp.pwd();
    s.check("CWD into a folder", pwd === "/ux0:/data/VitDirStat", pwd);
    const lines = await ftp.lines("LIST");
    s.check("LIST shows the app's cache", lines.some(l => l.endsWith("cache-ux0.bin")), lines.join("\n"));
    const size = await ftp.size("cache-ux0.bin");
    const local = join(mkdtempSync(join(tmpdir(), "vitdirstat-ftp-")), "cache.bin");
    await vita(["get", CACHE, local]);
    const want = readFileSync(local);
    s.check("SIZE matches the file", size === want.length, `${size} vs ${want.length}`);
    const started = now();
    const got = await ftp.retr("cache-ux0.bin");
    const took = now() - started;
    const sha1 = (b: Buffer) => createHash("sha1").update(b).digest("hex");
    s.check("RETR streams the whole file", sha1(got) === sha1(want), `${got.length} bytes`);
    say(`        ${(want.length / Math.max(took, 0.001) / 1024).toFixed(0)} KiB/s`);
    try {
      await ftp.cwd("/ur0:");
      s.fail("CWD into ur0 is refused", "allowed");
    } catch (e) {
      if (!(e instanceof FtpError)) throw e;
      s.check("CWD into ur0 is refused", true);
    }
  } catch (e) {
    if (e instanceof Fatal) throw e;
    s.fail("FTP from this machine", why(e));
    ftp?.close();
    ftp = null;
  }

  await s.step("× closes the dialog and the server keeps running", () => h.press("cross"), { connect: "none", ftp: state.ftp! });
  await s.shot("ftp-footer");
  const item = s.state.ftpitem ?? "";
  if (/^\d+,\d+$/.test(item)) {
    const [x, y] = item.split(",").map(Number);
    await s.step("tapping the footer item reopens the dialog", () => h.tap(x, y), { connect: "Dialog" });
    await s.step("○ closes it", () => h.press("circle"), { connect: "none", ftp: state.ftp! });
    await s.step(
      "tapping it twice opens it, then outside closes it",
      async () => {
        await h.tap(x, y);
        await h.tap(480, 70);
      },
      { connect: "none", ftp: state.ftp! },
    );
  } else s.fail("the footer shows FTP and the address", item);

  await openRow(s, h, "Ftp", "Stop FTP server", { connect: "StopConfirm" });
  await s.shot("ftp-stop");
  await s.step("○ keeps it running", () => h.press("circle"), { connect: "none", ftp: state.ftp! });
  if (ftp) {
    const client = ftp;
    try {
      await client.void("NOOP");
      s.check("the client stays connected", true);
    } catch (e) {
      if (e instanceof Fatal) throw e;
      s.fail("the client stays connected", why(e));
    }
  }
  s.check("the Vita stays awake while FTP runs", await log.waitFor(/power: .*busy=true/, 40), "no busy power line");
  if (![undefined, "absent"].includes(s.state.tailnet)) {
    await openRow(s, h, "Tailnet", "Start FTP over Tailnet", { connect: "none", toast: "FTP is running on Wi-Fi." });
    await s.step("○ closes the menu", () => h.press("circle"), { menu: "closed" });
  }
  await openRow(s, h, "Ftp", "Stop FTP server", { connect: "StopConfirm" });
  await s.step("× stops it", () => h.press("cross"), { connect: "none", ftp: "off", toast: starts("FTP stopped") });
  await s.shot("ftp-stopped");
  if (ftp) {
    const client = ftp;
    if (await throws(() => client.void("NOOP"))) s.check("the stop disconnects the client", true);
    else s.fail("the stop disconnects the client", "still answering");
    client.close();
  }
  if (await throws(async () => (await signIn(route, host, port, pin)).quit())) s.check("nothing listens after the stop", true);
  else s.fail("nothing listens after the stop", "signed in");
}

if (import.meta.main) {
  await runMain(async () => {
    const args = suiteArgs("vitdirstat-e2e-ftp");
    // An empty flag: tracing on, file operations real, which this suite never starts.
    protect();
    setTrace("");
    await vita(["cmd", `quit ${TITLE}`], false);
    if (!args.skipInstall) await vita(["install", args.vpk]);
    await vita(["launch", TITLE]);
    const log = new Log();
    if (!(await log.waitFor(UP, 60)) || !(await log.waitFor(LOADED, 600))) throw new Fatal("the app didn't come up; see " + LOG);
    // The font cache fills a few glyphs a frame for about four seconds after
    // launch; a person reaching for START takes about as long.
    await log.waitFor(/glyphs ready/, 30);
    await sleep(1);
    const h = new Human(args.seed);
    const s = new Suite(h, log, args.out);
    await section(s, h, log);
    return report(s, args.seed);
  });
}
