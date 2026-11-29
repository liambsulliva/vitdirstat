import type { Rect } from '../core';

/** How far the ramp moves from the base colour at its ends. GrandPerspective defaults to 0.5. */
const INTENSITY = 0.4;

type Ramp = Uint8ClampedArray;

const ramps = new Map<string, Ramp>();

function toHsb(hex: string): [number, number, number] {
	const v = parseInt(hex.slice(1), 16);
	const r = ((v >> 16) & 255) / 255;
	const g = ((v >> 8) & 255) / 255;
	const b = (v & 255) / 255;
	const max = Math.max(r, g, b);
	const d = max - Math.min(r, g, b);
	let h = 0;
	if (d > 0) {
		if (max === r) h = ((g - b) / d + 6) % 6;
		else if (max === g) h = (b - r) / d + 2;
		else h = (r - g) / d + 4;
	}
	return [h / 6, max === 0 ? 0 : d / max, max];
}

function fromHsb(h: number, s: number, v: number): [number, number, number] {
	const i = Math.floor(h * 6);
	const f = h * 6 - i;
	const p = v * (1 - s);
	const q = v * (1 - f * s);
	const t = v * (1 - (1 - f) * s);
	const rgb = [
		[v, t, p],
		[q, v, p],
		[p, v, t],
		[p, q, v],
		[t, p, v],
		[v, p, q]
	][i % 6];
	return [rgb[0] * 255, rgb[1] * 255, rgb[2] * 255];
}

/**
 * 256 shades of one colour, darkest first, with the base colour at 128. Darker shades lower the
 * brightness; lighter ones raise it and, once it reaches full, wash out the saturation instead.
 */
function ramp(hex: string): Ramp {
	const cached = ramps.get(hex);
	if (cached) return cached;
	const [h, s, b] = toHsb(hex);
	const out = new Uint8ClampedArray(256 * 3);
	for (let j = 0; j < 256; j++) {
		let sat = s;
		let bright = b;
		if (j < 128) {
			bright = b * (1 - (INTENSITY * (128 - j)) / 128);
		} else {
			const lift = (1 - b + s) * ((INTENSITY * (j - 128)) / 128);
			if (lift < 1 - b) bright = b + lift;
			else {
				bright = 1;
				sat = s + (1 - b) - lift;
			}
		}
		out.set(fromHsb(h, Math.max(0, sat), bright), j * 3);
	}
	ramps.set(hex, out);
	return out;
}

/**
 * Fills `t` the way GrandPerspective does: two linear ramps that meet on the top-left to
 * bottom-right diagonal. Below it the shade follows the row, above it the column, so the top and
 * left edges are light, the bottom and right edges dark, and neighbours read apart with no gap.
 */
export function shadeTile(img: ImageData, t: Rect, hex: string): void {
	const shades = ramp(hex);
	const { data, width } = img;
	const x0 = Math.max(0, t.x);
	const y0 = Math.max(0, t.y);
	const x1 = Math.min(width, t.x + t.w);
	const y1 = Math.min(img.height, t.y + t.h);
	for (let y = y0; y < y1; y++) {
		const fy = (y - t.y + 0.5) / t.h;
		for (let x = x0; x < x1; x++) {
			const fx = (x - t.x + 0.5) / t.w;
			const g = fy > fx ? 1 - fy : 1 - fx;
			const k = Math.min(255, Math.floor(g * 256)) * 3;
			const p = (y * width + x) * 4;
			data[p] = shades[k];
			data[p + 1] = shades[k + 1];
			data[p + 2] = shades[k + 2];
			data[p + 3] = 255;
		}
	}
}
