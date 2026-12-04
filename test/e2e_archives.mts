// End-to-end tests of Extract here, Extract to…, Install and Uninstall on a
// real Vita.
//
// Every flow runs up to its modal or destination screen, is checked and
// captured, then cancelled with ○. Nothing is extracted, installed or
// uninstalled: Uninstall's × never reaches its hold bar, and the suite runs
// the app dry besides. The real effects are proven by host tests in a
// temporary folder (`cargo test -p vitdirstat-core archive`). The suite lists
// the archive's folder and the app's staging folder before and after to show
// nothing changed.
//
// The archive, the VPK and the installed app are already on the card, found
// in the app's own scan cache (read once over FTP) and reached through the
// device tabs and Largest lists. A kind the card has none of is skipped.
// Their names are never written into the repo.
//
// Runs on its own or as a section of test/e2e.mts.
//
// Usage: node test/e2e_archives.mts [--seed N] [--skip-install] [--vpk PATH] [--out DIR]
import { Human, Suite, runMain, say, splitLines, vita, type Checker, type Hands, type LogReader, type State } from "./device.mts";
import * as ev from "./e2e_viewers.mts";

const STAGING = "ux0:data/VitDirStat/staging";

async function lsFolder(folder: string) {
  return splitLines(await vita(["ls", folder], false)).filter(l => l.trim() && !l.startsWith("vita:"));
}

/** What the host tests swap out. */
export const env = { ls: lsFolder };

/** START, then ↓ until the menu's highlighted row is `row`. */
async function toRow(s: Checker, h: Hands, log: LogReader, row: string) {
  await s.step("START opens the menu", () => h.press("start"), { menu: v => (v ?? "").startsWith("Details:") });
  for (let i = 0; i < 12; i++) {
    if ((s.state.menu ?? "").startsWith(`Files(${row}):`)) return true;
    await h.press("down");
    await ev.state(s, log);
  }
  return false;
}

/** ○ until the Extract to picker closes. It opens in the archive's own
 * folder, and its ○ goes up a level before it closes, as in Copy. */
export async function backOut(s: Checker, h: Hands, log: LogReader) {
  for (let i = 0; i < 8; i++) {
    if (s.state.ops === "none") break;
    await s.step("○ backs out of the picker", () => h.press("circle"), {
      ops: v => v === "none" || (v ?? "").startsWith("Dest:"),
    });
  }
  s.check(
    "the picker closed without extracting",
    s.state.ops === "none" && !(await log.lines()).some(l => /Extract job \d+/.test(l)),
    `ops=${JSON.stringify(s.state.ops)}`,
  );
}

/** Drives Extract and Install up to their screens on files the card already
 * has. A file the walk can't reach is skipped, not failed, and the app
 * always ends on the map at the device root, so the next section starts
 * where it expects. */
export async function section(s: Checker, h: Hands, log: LogReader) {
  say("archives and installs");
  try {
    await archives(s, h, log);
  } finally {
    if (!(await ev.home(s, h, log))) s.fail("the app is back on the map at ux0:", `view=${s.state.view} mode=${s.state.mode}`);
  }
}

const ARCHIVE = /\.(zip|7z|rar|tar|tgz|tar\.gz|tar\.bz2)$/i;
export const VPK = /\.vpk$/i;
// An installed app's param.sfo: the walk reaches files, and Uninstall is
// offered on anything inside the app's folder.
const APP_SFO = /^param\.sfo$/i;
export const NOT_AN_APP = /^(?!ux0:app\/[^/]+\/sce_sys\/param\.sfo$)/i;

/** The ticked rows in Uninstall's trace, "Uninstall:ABCD00001 index=2
 * ticked=Base app,Update". */
export function ticked(state: State) {
  return /ticked=(.*)$/.exec(state.confirm ?? "")?.[1] ?? null;
}

export function index(state: State) {
  const m = /index=(\d+)/.exec(state.confirm ?? "");
  return m ? Number(m[1]) : null;
}

function folderOf(path: string) {
  return path.includes("/") ? path.slice(0, path.lastIndexOf("/")) : path.split(":")[0] + ":";
}

const starts = (prefix: string) => (v: string | undefined) => (v ?? "").startsWith(prefix);

async function archives(s: Checker, h: Hands, log: LogReader) {
  if (!(await ev.waitForScans(log))) say("  note  a scan was still running after 5 minutes; the caches may lag the app");
  const cards = await ev.env.fetchCards();
  const before = new Map([[STAGING, await env.ls(STAGING)]]);

  const archive = await ev.reach(s, h, log, cards, ARCHIVE, null);
  if (archive) {
    before.set(folderOf(archive), await env.ls(folderOf(archive)));
    await s.step("START then ○ changes its mind", () => h.press("start", "circle"), { menu: "closed", confirm: null });
    if (await toRow(s, h, log, "ExtractHere")) {
      await s.step("× opens the Extract here confirm", () => h.press("cross"), { menu: "closed", confirm: starts("ExtractHere:") });
      await s.shot("extract-here");
      await s.step("○ cancels it", () => h.press("circle"), { confirm: null });
    } else s.fail("the menu offers Extract here", s.state.menu ?? "");
    if (await toRow(s, h, log, "ExtractTo")) {
      await s.step("× opens the destination picker", () => h.press("cross"), { menu: "closed", ops: starts("Dest:Extract") });
      await s.shot("extract-to");
      await s.step("↓ moves in the picker", () => h.press("down"), { ops: starts("Dest:Extract") });
      await backOut(s, h, log);
    } else s.fail("the menu offers Extract to", s.state.menu ?? "");
  } else ev.skipOrFail(s, archive, "archive");

  const vpk = await ev.reach(s, h, log, cards, VPK, null);
  if (vpk) {
    if (!before.has(folderOf(vpk))) before.set(folderOf(vpk), await env.ls(folderOf(vpk)));
    if (await toRow(s, h, log, "Install")) {
      await s.step("× opens the Install confirm", () => h.press("cross"), { menu: "closed", confirm: starts("Install:") });
      await s.shot("install-confirm");
      await s.step("a tap outside the panel cancels it", () => h.tap(20, 20), { confirm: null });
    } else s.fail("the menu offers Install", s.state.menu ?? "");
  } else ev.skipOrFail(s, vpk, "VPK");

  const app = await ev.reach(s, h, log, cards, APP_SFO, NOT_AN_APP);
  if (app) {
    if (await toRow(s, h, log, "Uninstall")) {
      await s.step("× opens the Uninstall checklist", () => h.press("cross"), { menu: "closed", confirm: starts("Uninstall:") });
      await s.shot("uninstall-confirm");
      const bar = index(s.state);
      s.check("the hold bar has the focus first", bar !== null && bar > 0, s.state.confirm ?? "");
      if (bar) {
        // ↑ before any ×: × on the hold bar would start the hold.
        await s.step("↑ moves to the last row", () => h.press("up"), { confirm: v => index({ confirm: v }) === bar - 1 });
        if (index(s.state) === bar - 1) {
          const was = ticked(s.state);
          const locked = bar === 1;
          await s.step(locked ? "× leaves the base app ticked" : "× ticks or unticks it", () => h.press("cross"), {
            confirm: v => (ticked({ confirm: v }) === was) === locked,
          });
        }
      }
      await s.step("○ cancels it", () => h.press("circle"), { confirm: null });
    } else s.fail("the menu offers Uninstall", s.state.menu ?? "");
  } else ev.skipOrFail(s, app, "installed app");

  let same = true;
  for (const [folder, lines] of before) same &&= (await env.ls(folder)).join("\n") === lines.join("\n");
  s.check("nothing on the card changed", same, "a listing changed");
  const lines = await log.lines();
  s.check("no job started", !lines.some(l => /(Extract|Install) job \d+ ended|\] uninstall/.test(l)), "a job ran");
  s.check("nothing panicked", !lines.some(l => l.includes("panic")), "a panic is in the log");
}

if (import.meta.main) {
  await runMain(async () => {
    const args = ev.suiteArgs("vitdirstat-e2e-archives");
    const log = await ev.launchAlone("dry\n", args.skipInstall, args.vpk);
    const h = new Human(args.seed);
    const s = new Suite(h, log, args.out);
    await section(s, h, log);
    say(`${s.passed} passed, ${s.failed.length} failed, max lag ${s.maxLag} ms`);
    return s.failed.length ? 1 : 0;
  });
}
