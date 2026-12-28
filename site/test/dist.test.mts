import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";

const dist = join(import.meta.dirname, "../dist");
const html = readFileSync(join(dist, "index.html"), "utf8");

test("every local file the page links to exists", () => {
  const paths = [...html.matchAll(/(?:src|href)="(\/[^"#?]+)"/g)].map(
    (match) => match[1],
  );
  assert.ok(paths.length > 5);
  assert.deepEqual(
    [...paths, "/og.png"].filter((path) => !existsSync(join(dist, path))),
    [],
  );
});

test("no private address is on the page", () => {
  // icon paths go, because their numbers can read as addresses
  const text = html.replace(/\sd="[^"]*"/g, "");
  assert.doesNotMatch(
    text,
    /\b(?:10|192\.168|172\.(?:1[6-9]|2\d|3[01]))(?:\.\d{1,3}){2,3}\b/,
  );
});
