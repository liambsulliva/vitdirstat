import { parseArgs } from "node:util";
import { setTimeout as sleep } from "node:timers/promises";
import { download, protect, setTrace, vita } from "./traceflag.mts";

const { values } = parseArgs({ options: {
  minutes: { type: "string", default: "10" },
  "skip-install": { type: "boolean" },
  help: { type: "boolean", short: "h" },
} });
if (values.help) {
  process.stdout.write("Usage: node test/power.mts [--minutes N] [--skip-install]\n");
  process.exit(0);
}
const minutes = Number(values.minutes);
if (!Number.isFinite(minutes) || minutes < 0) throw new Error("--minutes must be a nonnegative number");
const span = minutes * 60000;
const title = "VDST00001";
const pattern = /\[\s*([\d.]+)\] power: pct=\d+ mah=(\d+) mv=(\d+) temp=[\d.]+ charging=(\w+) online=(\w+) busy=(\w+)/;

function samples() {
  const lines = download("ux0:data/VitDirStat/log.txt").toString().split("\n");
  return lines.slice(Math.max(0, lines.findLastIndex(line => line.includes("starting")))).flatMap(line => {
    const match = pattern.exec(line);
    if (!match) return [];
    const [, t, mah, mv, charging, online, busy] = match;
    return [{ t: Number(t), mah: Number(mah), mv: Number(mv), charging: charging === "true", online: online === "true", busy: busy === "true" }];
  });
}

async function press(...buttons: string[]) {
  for (const button of buttons) {
    vita(["cmd", `press ${button};wait 100ms;release ${button}`]);
    await sleep(400);
  }
}

protect();
setTrace("");
vita(["cmd", "quit " + title], false);
if (!values["skip-install"]) vita(["install", "target/armv7-sony-vita-newlibeabihf/release/vitdirstat.vpk"]);
vita(["launch", title]);
await sleep(45000);
const first = samples().at(-1);
if (!first) throw new Error("No battery samples in the app log.");
if (first.charging || first.online) throw new Error("Unplug the Vita and run again on battery power.");

const start = Date.now();
await sleep(span);
const idle = samples().filter(s => s.t >= first.t);
await press("start", "down", "down", "cross");
await sleep(span);
const scan = samples().filter(s => s.t >= (idle.at(-1)?.t ?? 0) && s.busy);
const exportStart = Date.now();
while (Date.now() - exportStart < span) {
  await press("start", "down", "down", "down", "cross");
  await sleep(20000);
}
const exported = samples().filter(s => s.t > (scan.at(-1)?.t ?? 0));
process.stdout.write(`Battery drain over ${minutes} minutes per phase\n`);
for (const [name, phase] of Object.entries({ idle, scan, export: exported })) {
  const a = phase[0], b = phase.at(-1);
  const volts = a && b ? `${a.mv}→${b.mv} mV` : "no samples";
  const rate = a && b && b.t > a.t ? `${((a.mah - b.mah) * 3600 / (b.t - a.t)).toFixed(0)} mAh/h` : "too few samples";
  process.stdout.write(`  ${name.padEnd(6)}  ${phase.length} samples  ${volts}  ${rate}\n`);
}
process.stdout.write(`(took ${((Date.now() - start) / 60000).toFixed(0)} minutes)\n`);
