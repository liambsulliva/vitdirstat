import {
	FLAG_PLACEHOLDER,
	PALETTE_UNSCANNED,
	dominantCategory,
	formatCount,
	formatSize,
	layout,
	paletteIndex,
	type LayoutCache,
	type NodeId,
	type Rect,
	type Sizes,
	type Tile,
	type Tree
} from '../core';
import { step, type ThemeTokens } from './palette';

/** Left margin, lined up with the header's tabs. */
export const MAP_INSET = 24;
/** Height of the band above the map that carries the view's title. */
export const MAP_HEADER = 26;

export interface Frame {
	/** Title and size shown above the map: the device tab's label, or the open folder's name. */
	title: string;
	size: number;
	/** The outlined map area. Tiles sit 1 px inside it. */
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
	cache: LayoutCache,
	title: string
): Frame {
	const area = { x: MAP_INSET, y: MAP_HEADER, w: w - MAP_INSET, h: h - MAP_HEADER };
	const inner = { x: area.x + 1, y: area.y + 1, w: area.w - 2, h: area.h - 2 };
	const tiles = layout(tree, sizes, root, inner, cache);
	const hit = new Int32Array(w * h).fill(-1);
	const top: number[] = [];
	tiles.forEach((t, i) => {
		if (t.depth !== 1) return;
		top.push(i);
		const x1 = Math.min(w, t.x + t.w);
		const y1 = Math.min(h, t.y + t.h);
		for (let y = Math.max(0, t.y); y < y1; y++) hit.fill(i, y * w + Math.max(0, t.x), y * w + x1);
	});
	return { title, size: sizes.value[root], area, tiles, top, hit, w, h };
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
	font: string;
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

function fit(ctx: CanvasRenderingContext2D, text: string, max: number): string {
	if (ctx.measureText(text).width <= max) return text;
	let lo = 0;
	let hi = text.length;
	while (lo < hi) {
		const mid = Math.ceil((lo + hi) / 2);
		if (ctx.measureText(text.slice(0, mid) + '…').width <= max) lo = mid;
		else hi = mid - 1;
	}
	return lo === 0 ? '' : text.slice(0, lo) + '…';
}

export function tileName(t: Tile, tree: Tree): string {
	if (t.small) return formatCount(t.small.count, 'small file', 'small files');
	return tree.name[t.node];
}

export function tileSize(t: Tile, sizes: Sizes): number {
	return t.small ? t.small.size : sizes.value[t.node];
}

function tileTextColour(fill: string, freed: boolean, tokens: ThemeTokens): string {
	if (freed) return tokens.fg;
	if (fill === tokens.greyed) return tokens.fgMuted;
	return '#ffffff';
}

/** Name over size, top-left with a 6 px inset, truncated at the tile's edge. */
function drawTileLabel(ctx: CanvasRenderingContext2D, t: Rect, label: TileLabel, o: DrawOptions) {
	if (t.w < 24 || t.h < 22) return;
	ctx.font = `500 ${label.nameSize}px ${o.font}`;
	const name = fit(ctx, label.name, t.w - 12);
	if (!name) return;
	ctx.fillStyle = label.colour;
	// A thin dark outline under the glyphs keeps white text legible on the light category colours.
	ctx.strokeStyle = 'rgba(0, 0, 0, 0.6)';
	ctx.lineWidth = 2.5;
	ctx.lineJoin = 'round';
	const text = (str: string, x: number, y: number) => {
		ctx.strokeText(str, x, y);
		ctx.fillText(str, x, y);
	};
	text(name, t.x + 6, t.y + 6);
	if (t.h < label.nameSize + 25) return;
	ctx.font = `400 13px ${o.font}`;
	const size = fit(ctx, label.size, t.w - 12);
	if (size) text(size, t.x + 6, t.y + label.nameSize + 9);
}

interface TileLabel {
	name: string;
	size: string;
	nameSize: number;
	colour: string;
}

/**
 * Draws the map in map pixels; the caller has already scaled the context. There are no gutters:
 * each file darkens its own right and bottom pixel into a seam, and each open folder draws a 1 px
 * background line around itself, so folders read apart from files without thick dividers.
 */
export function drawMap(ctx: CanvasRenderingContext2D, frame: Frame, o: DrawOptions): void {
	const { area } = frame;
	const inner = { x: area.x + 1, y: area.y + 1, w: area.w - 2, h: area.h - 2 };
	ctx.fillStyle = o.tokens.bg;
	ctx.fillRect(0, 0, frame.w, frame.h);
	ctx.textBaseline = 'top';

	const size = formatSize(frame.size);
	ctx.font = `600 15px ${o.font}`;
	const title = fit(ctx, frame.title, area.w - 80);
	ctx.fillStyle = o.tokens.fg;
	ctx.fillText(title, area.x, 4);
	const titleW = ctx.measureText(title).width;
	ctx.font = `400 13px ${o.font}`;
	ctx.fillStyle = o.tokens.fgMuted;
	ctx.fillText(size, area.x + titleW + 6, 6);

	for (const t of frame.tiles) {
		if (t.isOpen) continue;
		const freed = !t.small && o.isFreed(t.node);
		const fill = o.palette[tileColourIndex(t, o)];
		ctx.fillStyle = freed && o.hatch ? o.hatch : fill;
		ctx.fillRect(t.x, t.y, t.w, t.h);
		ctx.fillStyle = freed ? o.tokens.bg : step(fill, -2);
		ctx.fillRect(t.x + t.w - 1, t.y, 1, t.h);
		ctx.fillRect(t.x, t.y + t.h - 1, t.w - 1, 1);
	}
	ctx.fillStyle = o.tokens.bg;
	for (const t of frame.tiles) {
		if (!t.isOpen) continue;
		// Left and top go one pixel outside, over the neighbour's seam, so two folders share a line.
		const x0 = t.x > inner.x ? t.x - 1 : t.x;
		const y0 = t.y > inner.y ? t.y - 1 : t.y;
		const x1 = t.x + t.w - 1;
		const y1 = t.y + t.h - 1;
		ctx.fillRect(x0, y0, x1 - x0 + 1, 1);
		ctx.fillRect(x0, y1, x1 - x0 + 1, 1);
		ctx.fillRect(x0, y0, 1, y1 - y0 + 1);
		ctx.fillRect(x1, y0, 1, y1 - y0 + 1);
	}
	ctx.fillStyle = o.tokens.frame;
	ctx.fillRect(area.x, area.y, area.w, 1);
	ctx.fillRect(area.x, area.y + area.h - 1, area.w, 1);
	ctx.fillRect(area.x, area.y, 1, area.h);
	ctx.fillRect(area.x + area.w - 1, area.y, 1, area.h);

	const labelled: Rect[] = [];
	for (const t of frame.tiles) {
		if (t.depth > 2) continue;
		if (t.isOpen && t.depth === 2) continue;
		// A folder's label sits in its top-left corner, so its first child stays unlabelled.
		if (t.depth === 2 && labelled.some((r) => overlaps(t, r))) continue;
		const freed = !t.small && o.isFreed(t.node);
		const fill = o.palette[tileColourIndex(t, o)];
		const name = tileName(t, o.tree);
		const nameSize = t.depth === 1 ? 15 : 13;
		const box = { x: t.x + 1, y: t.y + 1, w: t.w - 2, h: t.h - 2 };
		drawTileLabel(
			ctx,
			box,
			{
				name,
				size: freed ? 'Freed' : formatSize(tileSize(t, o.sizes)),
				nameSize,
				colour: tileTextColour(fill, freed, o.tokens)
			},
			o
		);
		if (t.depth === 1 && t.isOpen) {
			ctx.font = `500 ${nameSize}px ${o.font}`;
			const w = Math.min(box.w, ctx.measureText(name).width + 12);
			labelled.push({ x: box.x, y: box.y, w, h: Math.min(box.h, nameSize + 28) });
		}
	}
}

function overlaps(a: Rect, b: Rect): boolean {
	return a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h;
}
