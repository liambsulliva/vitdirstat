import {
	FLAG_PLACEHOLDER,
	PALETTE_UNSCANNED,
	dominantCategory,
	layout,
	paletteIndex,
	type LayoutCache,
	type NodeId,
	type Rect,
	type Sizes,
	type Tile,
	type Tree
} from '../core';
import type { ThemeTokens } from './palette';
import { shadeTile } from './shade';

/** Margin on the left, right and bottom, lined up with the wordmark in the header. */
export const MAP_INSET = 24;
/** Top of the map, below the title line that MapView draws in HTML. */
export const MAP_HEADER = 44;

export interface Frame {
	/** The map area, inside the margins. */
	area: Rect;
	tiles: Tile[];
	/** Indices into `tiles` of the selectable (depth 1) tiles. */
	top: number[];
	/** One entry per map pixel: the index of the selectable tile there, or -1 for a gutter. */
	hit: Int32Array;
	w: number;
	h: number;
}

export interface Cursor {
	x: number;
	y: number;
}

export type Direction = 'up' | 'down' | 'left' | 'right';

export function buildFrame(
	tree: Tree,
	sizes: Sizes,
	root: NodeId,
	w: number,
	h: number,
	cache: LayoutCache
): Frame {
	const area = { x: MAP_INSET, y: MAP_HEADER, w: w - 2 * MAP_INSET, h: h - MAP_HEADER - MAP_INSET };
	const tiles = layout(tree, sizes, root, area, cache);
	const hit = new Int32Array(w * h).fill(-1);
	const top: number[] = [];
	tiles.forEach((t, i) => {
		if (t.depth !== 1) return;
		top.push(i);
		const x1 = Math.min(w, t.x + t.w);
		const y1 = Math.min(h, t.y + t.h);
		for (let y = Math.max(0, t.y); y < y1; y++) hit.fill(i, y * w + Math.max(0, t.x), y * w + x1);
	});
	return { area, tiles, top, hit, w, h };
}

/**
 * D-pad movement through the hit-test buffer: the cursor keeps its position on the other axis,
 * steps one pixel past the selected tile's edge and walks on, skipping gutters, until it meets a tile.
 */
export function moveCursor(
	frame: Frame,
	from: number,
	cursor: Cursor,
	dir: Direction
): { index: number; cursor: Cursor } | null {
	const t = frame.tiles[from];
	const dx = dir === 'left' ? -1 : dir === 'right' ? 1 : 0;
	const dy = dir === 'up' ? -1 : dir === 'down' ? 1 : 0;
	let x = Math.min(Math.max(cursor.x, t.x), t.x + t.w - 1);
	let y = Math.min(Math.max(cursor.y, t.y), t.y + t.h - 1);
	if (dx > 0) x = t.x + t.w;
	if (dx < 0) x = t.x - 1;
	if (dy > 0) y = t.y + t.h;
	if (dy < 0) y = t.y - 1;
	while (x >= 0 && y >= 0 && x < frame.w && y < frame.h) {
		const i = frame.hit[y * frame.w + x];
		if (i >= 0 && i !== from) return { index: i, cursor: { x, y } };
		x += dx;
		y += dy;
	}
	return null;
}

export function tileCentre(t: Tile): Cursor {
	return { x: t.x + Math.floor(t.w / 2), y: t.y + Math.floor(t.h / 2) };
}

export interface DrawOptions {
	tree: Tree;
	sizes: Sizes;
	cat: ArrayLike<number>;
	sub: ArrayLike<number>;
	palette: string[];
	tokens: ThemeTokens;
	isFreed: (id: NodeId) => boolean;
	hatch: CanvasPattern | null;
}

function tileColourIndex(t: Tile, o: DrawOptions): number {
	const id = t.node;
	if (o.tree.flags[id] & FLAG_PLACEHOLDER) return PALETTE_UNSCANNED;
	if (t.small) return paletteIndex(o.cat[id], -1);
	if (o.tree.isDir[id]) return paletteIndex(dominantCategory(o.sizes, id, o.cat[id]), -1);
	return paletteIndex(o.cat[id], o.sub[id]);
}

/** Diagonal hatching for freed space, built at device resolution so it stays crisp when scaled. */
export function makeHatch(
	ctx: CanvasRenderingContext2D,
	tokens: ThemeTokens,
	pixel: number
): CanvasPattern | null {
	const size = Math.max(4, Math.round(6 * pixel));
	const c = document.createElement('canvas');
	c.width = size;
	c.height = size;
	const g = c.getContext('2d');
	if (!g) return null;
	g.fillStyle = tokens.card;
	g.fillRect(0, 0, size, size);
	g.strokeStyle = tokens.fgMuted;
	g.lineWidth = Math.max(1, pixel);
	g.beginPath();
	g.moveTo(-1, size + 1);
	g.lineTo(size + 1, -1);
	g.stroke();
	const pattern = ctx.createPattern(c, 'repeat');
	pattern?.setTransform(new DOMMatrix().scale(1 / pixel));
	return pattern;
}

/**
 * Draws the map in map pixels; the caller has already scaled the context. There are no gutters or
 * borders: each file's shading is what sets it apart from its neighbours.
 */
export function drawMap(ctx: CanvasRenderingContext2D, frame: Frame, o: DrawOptions): void {
	ctx.fillStyle = o.tokens.bg;
	ctx.fillRect(0, 0, frame.w, frame.h);

	const img = new ImageData(frame.w, frame.h);
	const freed: Tile[] = [];
	for (const t of frame.tiles) {
		if (t.isOpen) continue;
		if (!t.small && o.isFreed(t.node)) freed.push(t);
		else shadeTile(img, t, o.palette[tileColourIndex(t, o)]);
	}
	const shaded = document.createElement('canvas');
	shaded.width = frame.w;
	shaded.height = frame.h;
	shaded.getContext('2d')?.putImageData(img, 0, 0);
	ctx.imageSmoothingEnabled = false;
	ctx.drawImage(shaded, 0, 0);
	if (o.hatch) {
		ctx.fillStyle = o.hatch;
		for (const t of freed) ctx.fillRect(t.x, t.y, t.w, t.h);
	}
}
