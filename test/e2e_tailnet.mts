// End-to-end tests of the Tailvita MCP add-on on a real PS Vita that is
// already signed in to Tailscale. Ask Liam before each run: these tests
// start the service in SceShell, and `install` removes and installs an app.
//
//   ftp      starts the service without its bubble, runs FTP over Tailnet,
//            and checks that the service ends by itself afterwards
//   share    turns VitaCompanion sharing on and off again
//   install  removes Tailvita MCP if it is there and installs the newest release
//
// The service must be stopped when `ftp` begins. Signing in, VitaCompanion
// setup and the restart need a person at the Vita, so the release gate in
// docs/tailnet-mcp.md lists them and this file doesn't run them.
//
// Usage: node test/e2e_tailnet.mts --only ftp[,share,install] [--ip TAILNET_IP] [--seed N] [--skip-install] [--vpk PATH] [--out DIR]
import { mkdirSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { parseArgs } from "node:util";
import { Fatal, Human, LOADED, LOG, Log, Suite, TITLE, UP, VPK, now, randomSeed, report, runMain, say, sleep, vita } from "./device.mts";
import { openRow, starts } from "./e2e_ftp.mts";
import { Ftp, type Route } from "./ftp.mts";
import { protect, setTrace } from "./traceflag.mts";

const SMALL = "/ux0:/data/VitDirStat/settings.toml";
const SECTIONS = ["ftp", "share", "install"];
/** A failure names its reason in the log, so waiting stops there too. */
const FAILED = /tailnet: .*flow=failed:(\S+)/;

interface Run {
  ip?: string;
  s: Suite;
  h: Human;
  log: Log;
}

/** Waits for a log line that matches `want` and came after the last input,
 * such as the `tailnet: state=… flow=…` line the app logs on a change. */
const reaches = async ({ s, log }: Run, name: string, want: RegExp, seconds: number) => {
  const deadline = now() + seconds;
  let hit: string | undefined;
  while (!hit && now() < deadline) {
    const lines = await log.lines();
    const last = lines.findLastIndex(l => l.includes("] ui: "));
    hit = lines.slice(last + 1).find(l => want.test(l) || FAILED.test(l));
    if (!hit) await sleep(1);
  }
  s.check(name, hit !== undefined && !FAILED.test(hit), hit ?? `no line like ${want.source} in ${seconds} s`);
};

/** Signs in over the tailnet with the PIN on screen and reads a small file.
 * `ip` stands in for the name where this machine can't resolve it. */
const transfer = async ({ s, ip }: Run) => {
  const [, name, port] = /^ftp:\/\/([\w.-]+):(\d+)$/.exec(s.state.ftp ?? "") ?? [];
  const host = ip ?? name;
  if (!host) return s.fail("the dialog shows an address", `ftp=${s.state.ftp}`);
  const route: Route = { route: "tailnet", host, ftp: Number(port), socks: null, close: () => {} };
  try {
    const ftp = await Ftp.open(route, host, Number(port), 20);
    try {
      await ftp.login("anyone", s.state.pin ?? "");
      const size = await ftp.size(SMALL);
      const data = await ftp.retr(SMALL);
      s.check("a file arrives whole over the tailnet", size !== null && size > 0 && data.length === size, `${data.length} of ${size} bytes`);
    } finally {
      ftp.close();
    }
  } catch (e) {
    s.fail("a computer signs in over the tailnet", String(e));
  }
};

const ftp = async (run: Run) => {
  const { s, h, log } = run;
  s.check("the service is stopped before the test", s.state.tailnet === "NotRunning", `tailnet=${s.state.tailnet}`);
  await openRow(s, h, "Tailnet", "Start FTP over Tailnet", { flow: "connecting" });
  await reaches(run, "the service starts and the tailnet comes up", /ftp listening on port/, 90);
  await s.step("△ does nothing in the dialog", () => h.press("triangle"), {
    connect: "Dialog",
    via: "Tailnet",
    tailnet: "Up",
    ftp: v => /^ftp:\/\/[\w.-]+:\d+$/.test(v ?? ""),
  });
  await transfer(run);
  await s.step("× closes the dialog", () => h.press("cross"), { connect: "none", via: "Tailnet" });
  await openRow(s, h, "Tailnet", "Stop FTP over Tailnet", { connect: "StopConfirm" });
  await s.step("× stops it", () => h.press("cross"), { ftp: "off", toast: starts("FTP stopped") });
  if (s.state.shared === "true") {
    say("        sharing is on, so the service stays");
    return;
  }
  await reaches(run, "the service ends once nothing needs it", /tailnet: state=NotRunning/, 120);
  // a system screenshot beside VitDirStat ends the service, so it waits until here
  await s.shot("after-the-stop");
};

/** Opens Settings on the row with `key`. */
const toSetting = async ({ s, h }: Run, key: string) => {
  await openRow(s, h, "Settings", "Settings", { settings: v => v !== "closed" });
  for (let i = 0; i < 14 && !(s.state.settings ?? "").startsWith(`${key}:`); i++) {
    await s.step(`↓ looks for ${key}`, () => h.press("down"), { settings: v => v !== "closed" });
  }
};

const share = async (run: Run) => {
  const { s, h } = run;
  if (s.state.shared === "true") return s.fail("sharing is off before the test", "it's on, and this test would turn it off");
  await toSetting(run, "tailnet_companion");
  await s.step("× opens the switch", () => h.press("cross"), { flow: "connecting" });
  await reaches(run, "it asks first", /flow=ask:share/, 90);
  await s.step("× shares", () => h.press("cross"), {});
  await reaches(run, "sharing turns on", /flow=none shared=true/, 60);
  await s.step("× turns it off", () => h.press("cross"), { flow: "none" });
  await reaches(run, "sharing turns off", /shared=false/, 30);
  await s.step("○ closes Settings", () => h.press("circle"), { settings: "closed" });
};

const install = async (run: Run) => {
  const { s, h } = run;
  await toSetting(run, "tailnet_mcp");
  if (s.state.tailnet !== "absent") {
    await s.step("× opens the menu", () => h.press("cross"), { flow: starts("manage:") });
    for (let i = 0; i < 3 && s.state.flow !== "manage:Remove"; i++) {
      await s.step("↓ looks for Remove", () => h.press("down"), { flow: starts("manage:") });
    }
    await s.step("× asks", () => h.press("cross"), { flow: "ask:remove" });
    await s.step("× removes", () => h.press("cross"), {});
    await reaches(run, "Tailvita MCP is gone", /state=absent flow=none/, 60);
    const left = await vita(["ls", "ux0:app/TVIT00013"], false);
    s.check("its app folder is gone", !left.includes("eboot.bin"), left);
  }
  await s.step("× sets it up", () => h.press("cross"), { flow: v => v === "looking" || starts("confirm:")(v) });
  await reaches(run, "it finds a release", /flow=confirm:[\d.]+/, 60);
  await s.step("× installs", () => h.press("cross"), {});
  await reaches(run, "it installs, starts and is still signed in", /state=(?!absent)\w+ flow=none/, 300);
  await s.step("○ closes Settings", () => h.press("circle"), { settings: "closed" });
};

await runMain(async () => {
  const { values } = parseArgs({
    options: {
      only: { type: "string", default: "" },
      seed: { type: "string" },
      ip: { type: "string" },
      "skip-install": { type: "boolean", default: false },
      vpk: { type: "string", default: VPK },
      out: { type: "string", default: join(tmpdir(), "vitdirstat-e2e-tailnet") },
    },
  });
  const picked = values.only.split(",").filter(Boolean);
  if (picked.length === 0 || picked.some(p => !SECTIONS.includes(p))) throw new Fatal(`pick sections with --only: ${SECTIONS.join(", ")}`);
  const seed = values.seed === undefined ? randomSeed() : Number(values.seed);
  mkdirSync(values.out, { recursive: true });
  say(`seed ${seed}; screens in ${values.out}`);
  protect();
  setTrace("");
  await vita(["cmd", `quit ${TITLE}`], false);
  if (!values["skip-install"]) await vita(["install", values.vpk]);
  const log = new Log();
  await log.expectLaunch();
  await vita(["launch", TITLE]);
  if (!(await log.waitFor(UP, 60)) || !(await log.waitFor(LOADED, 600))) throw new Fatal("the app didn't come up; see " + LOG);
  await log.waitFor(/glyphs ready/, 30);
  await sleep(3);
  const h = new Human(seed);
  const s = new Suite(h, log, values.out);
  await s.step("△ shows the state", () => h.press("triangle"));
  const run = { s, h, log, ip: values.ip };
  if (picked.includes("ftp")) await ftp(run);
  if (picked.includes("share")) await share(run);
  if (picked.includes("install")) await install(run);
  return report(s, seed);
});
