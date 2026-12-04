// Host tests for the file operation suite's card listing: which entries it
// compares, and the check that a skipped file was never written by the app.
// No Vita needed.
//
// Usage: node --test test/e2e_fileops.test.mts
import assert from "node:assert/strict";
import { describe, it } from "node:test";
import * as ef from "./e2e_fileops.mts";

const BEFORE = [
  "drwxr-xr-x 1 vita vita 0 Nov 30 09:00 VitDirStat",
  "-rw-r--r-- 1 vita vita 214433 Nov 30 16:42 vitadb.json",
  "-rw-r--r-- 1 vita vita 12 Nov 30 09:00 notes.txt",
  "vita: via lan (10.0.0.1)",
];

describe("the card listing", () => {
  it("names each entry's full path", () => {
    assert.equal(ef.entryPath("ux0:data", BEFORE[1]), "ux0:data/vitadb.json");
    assert.equal(ef.entryPath("ux0:", "drwxr-xr-x 1 vita vita 0 Nov 30 09:00 data"), "ux0:data");
    assert.equal(ef.entryPath("ux0:data", "-rw-r--r-- 1 vita vita 3 Nov 30 09:00 a name.txt"), "ux0:data/a name.txt");
  });

  it("doesn't count another app's rewrite as a change", () => {
    // Run 1 on device: VitaDB refreshed vitadb.json an hour on.
    const after = BEFORE.map(l => l.replace("16:42", "17:42"));
    assert.deepEqual(ef.kept("ux0:data", BEFORE), ef.kept("ux0:data", after));
  });

  it("still counts the same name elsewhere", () => {
    const before = ["-rw-r--r-- 1 vita vita 5 Nov 30 09:00 vitadb.json"];
    const after = ["-rw-r--r-- 1 vita vita 6 Nov 30 10:00 vitadb.json"];
    assert.notDeepEqual(ef.kept("uma0:", before), ef.kept("uma0:", after));
  });

  it("still counts other changes", () => {
    const after = [...BEFORE.slice(0, 2), "-rw-r--r-- 1 vita vita 13 Nov 30 10:00 notes.txt"];
    assert.notDeepEqual(ef.kept("ux0:data", BEFORE), ef.kept("ux0:data", after));
  });

  it("fails a dry-run write to a skipped file", () => {
    const log = [
      "[ 10.000] dry run: Delete ux0:data/sample.iso (1 bytes, 1 files) to None: Pending",
      "[ 11.000] dry run: remove ux0:data/vitadb.json",
    ];
    assert.deepEqual(ef.writesTo(log, ef.OTHER_APPS), [log[1]]);
    assert.deepEqual(ef.writesTo(log.slice(0, 1), ef.OTHER_APPS), []);
  });
});
