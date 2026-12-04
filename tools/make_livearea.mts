import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { crc32, deflateSync } from "node:zlib";

const palette = [0x0f0f0f, 0x81d7a5, 0x7baeff, 0xe99af7, 0xf5cf77, 0xcea580, 0xffa581, 0x8a8a8a];
const blocks = [[1, 41.2], [2, 6.1], [3, 3], [6, 1.6], [5, 1.2], [4, 0.6]];
type Rect = [number, number, number, number];

function aspect(row: number[], sum: number, side: number) {
  const ratio = (side / sum) ** 2;
  return Math.max(ratio * Math.max(...row), 1 / (ratio * Math.min(...row)));
}

function tiles([x, y, width, height]: Rect) {
  const right = x + width;
  const bottom = y + height;
  const total = blocks.reduce((sum, [, weight]) => sum + weight, 0);
  const areas = blocks.map(([, weight]) => weight * width * height / total);
  const result: Rect[] = [];
  for (let i = 0; i < areas.length;) {
    const w = right - x;
    const h = bottom - y;
    const side = Math.min(w, h);
    let end = i + 1;
    let sum = areas[i];
    let worst = aspect([sum], sum, side);
    while (end < areas.length) {
      const next = aspect(areas.slice(i, end + 1), sum + areas[end], side);
      if (next > worst) break;
      worst = next;
      sum += areas[end++];
    }
    const vertical = w >= h;
    const thickness = end === areas.length ? Math.max(w, h) : sum / side;
    let pos = vertical ? y : x;
    for (let k = i; k < end; k++) {
      const edge = k + 1 === end ? (vertical ? bottom : right) : pos + areas[k] / thickness;
      result.push(vertical ? [x, pos, x + thickness, edge] : [pos, y, edge, y + thickness]);
      pos = edge;
    }
    if (vertical) x += thickness;
    else y += thickness;
    i = end;
  }
  return result;
}

function chunk(kind: string, data: Buffer) {
  const bytes = Buffer.alloc(12 + data.length);
  bytes.writeUInt32BE(data.length);
  bytes.write(kind, 4);
  data.copy(bytes, 8);
  bytes.writeUInt32BE(crc32(bytes.subarray(4, -4)), bytes.length - 4);
  return bytes;
}

function draw(width: number, height: number, [x, y, w, h]: Rect) {
  const header = Buffer.alloc(13);
  header.writeUInt32BE(width);
  header.writeUInt32BE(height, 4);
  header.set([8, 3], 8);
  const colors = Buffer.from(palette.flatMap(c => [c >> 16, c >> 8 & 255, c & 255]));
  const stride = width + 1;
  const pixels = Buffer.alloc(height * stride);
  for (const [i, rect] of tiles([x, y, w + 2, h + 2]).entries()) {
    const [left, top, right, bottom] = rect.map(Math.round);
    for (let row = top; row < bottom - 2; row++) {
      const offset = row * stride + 1;
      pixels.fill(blocks[i][0], offset + left, offset + right - 2);
    }
  }
  return Buffer.concat([
    Buffer.from("89504e470d0a1a0a", "hex"), chunk("IHDR", header), chunk("PLTE", colors),
    chunk("IDAT", deflateSync(pixels, { level: 9 })), chunk("IEND", Buffer.alloc(0)),
  ]);
}

const images: [string, number, number, Rect][] = [
  ["icon0.png", 128, 128, [16, 16, 96, 96]],
  ["livearea/contents/bg.png", 840, 500, [456, 48, 336, 404]],
  ["livearea/contents/startup.png", 280, 158, [16, 16, 248, 126]],
];
for (const [name, width, height, area] of images) {
  const path = join(import.meta.dirname, "../crates/vitdirstat/static/sce_sys", name);
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(path, draw(width, height, area));
  process.stdout.write(`wrote ${path}\n`);
}
