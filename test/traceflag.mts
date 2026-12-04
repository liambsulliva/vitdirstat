import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { join } from "node:path";

const folder = "ux0:data/VitDirStat";
const flag = folder + "/trace";
const executable = join(homedir(), ".dotagents/bin/vita");

export function vita(args: string[], check = true) {
  const run = spawnSync(executable, args, { encoding: "utf8" });
  if (run.error) throw run.error;
  if (check && run.status !== 0) throw new Error(run.stderr.trim() || run.stdout.trim() || "vita command failed");
  return run.stdout.trim();
}

function withFile<T>(fn: (file: string) => T): T {
  const dir = mkdtempSync(join(tmpdir(), "vitdirstat-"));
  try {
    return fn(join(dir, "data"));
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

export function download(path: string) {
  return withFile(file => {
    vita(["get", path, file]);
    return readFileSync(file);
  });
}

export function setTrace(content: string | Buffer) {
  withFile(file => {
    writeFileSync(file, content);
    vita(["put", file, flag]);
  });
}

export function releaseButtons() {
  const buttons = ["ps", "start", "select", "cross", "circle", "triangle", "square", "up", "down", "left", "right", "l", "r"];
  vita(["cmd", buttons.map(b => "release " + b).join(";")], false);
}

export function protect() {
  const exists = vita(["ls", folder]).split(/\r?\n/).some(line => line.trim().split(/\s+/).at(-1) === "trace");
  const before = exists ? download(flag) : null;
  process.once("exit", () => {
    try {
      releaseButtons();
    } finally {
      if (before === null) vita(["rm", flag]);
      else setTrace(before);
    }
  });
  process.once("SIGHUP", () => process.exit(129));
  process.once("SIGINT", () => process.exit(130));
  process.once("SIGTERM", () => process.exit(143));
  return before;
}
