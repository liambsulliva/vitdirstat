import { writeFileSync } from "node:fs";
import { join } from "node:path";

const UTF8 = 0x0204;
const UTF8S = 0x0004;
const U32 = 0x0404;
type Entry = [string, typeof UTF8 | typeof UTF8S, string] | [string, typeof U32, number];

function sfo(entries: Entry[]) {
  const index = Buffer.alloc(16 * entries.length);
  const keys: Buffer[] = [];
  const values: Buffer[] = [];
  let keyLength = 0;
  let dataLength = 0;
  for (const [i, [key, format, value]] of entries.entries()) {
    const name = Buffer.from(key + "\0");
    const raw = format === U32 ? Buffer.alloc(4) : Buffer.from(value + (format === UTF8 ? "\0" : ""));
    if (format === U32) raw.writeUInt32LE(value);
    const size = Math.ceil(raw.length / 4) * 4;
    index.writeUInt16LE(keyLength, i * 16);
    index.writeUInt16LE(format, i * 16 + 2);
    index.writeUInt32LE(raw.length, i * 16 + 4);
    index.writeUInt32LE(size, i * 16 + 8);
    index.writeUInt32LE(dataLength, i * 16 + 12);
    keys.push(name);
    values.push(raw, Buffer.alloc(size - raw.length));
    keyLength += name.length;
    dataLength += size;
  }
  const keyTable = Buffer.concat(keys, Math.ceil(keyLength / 4) * 4);
  const header = Buffer.alloc(20);
  header.write("\0PSF");
  header.writeUInt32LE(0x101, 4);
  header.writeUInt32LE(20 + index.length, 8);
  header.writeUInt32LE(20 + index.length + keyTable.length, 12);
  header.writeUInt32LE(entries.length, 16);
  return Buffer.concat([header, index, keyTable, ...values]);
}

const cases: Record<string, Entry[]> = {
  content_id: [
    ["APP_VER", UTF8, "01.00"], ["CATEGORY", UTF8, "gd"],
    ["CONTENT_ID", UTF8, "UP0000-ABCD00001_00-MADEUPFIXTURE001"],
    ["TITLE", UTF8, "Made Up"], ["TITLE_ID", UTF8, "ABCD00001"],
  ],
  no_content_id: [["TITLE", UTF8, "Made Up"], ["TITLE_ID", UTF8, "WXYZ12345"]],
  empty_content_id: [["CONTENT_ID", UTF8, ""], ["TITLE_ID", UTF8, "QRST00042"]],
  long_content_id: [["CONTENT_ID", UTF8, "UP0000-LONG00001_00-" + "X".repeat(40)], ["TITLE_ID", UTF8, "LONG00001"]],
  lowercase_title: [["TITLE_ID", UTF8, "abcd00001"]],
  short_title: [["TITLE_ID", UTF8, "ABCD0001"]],
  title_not_utf8: [["ATTRIBUTE", U32, 0x8000], ["TITLE_ID", UTF8S, "ABCD00001"]],
};

for (const [name, entries] of Object.entries(cases)) {
  writeFileSync(join(process.argv[2], name + ".sfo"), sfo(entries));
}
