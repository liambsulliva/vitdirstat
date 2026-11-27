import {
	FLAG_PLACEHOLDER,
	PALETTE_UNSCANNED,
	dominantCategory,
	formatCount,
	formatSize,
	frameHeader,
	layout,
	paletteIndex,
	type LayoutCache,
	type NodeId,
	type Rect,
	type Sizes,
	type Tile,
	type Tree
} from '../core';
import { luminance, type ThemeTokens } from './palette';

export interface Frame {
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
	const tiles = layout(tree, sizes, root, { x: 0, y: 0, w, h }, cache);
	const hit = new Int32Array(w * h).fill(-1);
	const top: number[] = [];
	tiles.forEach((t, i) => {
		if (t.depth !== 1) return;
		top.push(i);
		const x1 = Math.min(w, t.x + t.w);
		const y1 = Math.min(h, t.y + t.h);
		for (let y = Math.max(0, t.y); y < y1; y++) hit.fill(i, y * w + Math.max(0, t.x), y * w + x1);
	});
	return { tiles, top, hit, w, h };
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
	return luminance(fill) > 0.3 ? '#0f0f0f' : '#ffffff';
}

/** Name over size, top-left with a 6 px inset, truncated at the tile's edge. */
function drawTileLabel(ctx: CanvasRenderingContext2D, t: Rect, label: TileLabel, o: DrawOptions) {
	if (t.w < 24 || t.h < 22) return;
	ctx.font = `500 ${label.nameSize}px ${o.font}`;
	const name = fit(ctx, label.name, t.w - 12);
	if (!name) return;
	ctx.fillStyle = label.colour;
	ctx.fillText(name, t.x + 6, t.y + 6);
	if (t.h < label.nameSize + 25) return;
	ctx.font = `400 13px ${o.font}`;
	const size = fit(ctx, label.size, t.w - 12);
	if (size) ctx.fillText(size, t.x + 6, t.y + label.nameSize + 9);
}

interface TileLabel {
	name: string;
	size: string;
	nameSize: number;
	colour: string;
}

/** Draws the map in map pixels; the caller has already scaled the context. */
export function drawMap(ctx: CanvasRenderingContext2D, frame: Frame, o: DrawOptions): void {
	ctx.fillStyle = o.tokens.bg;
	ctx.fillRect(0, 0, frame.w, frame.h);
	ctx.textBaseline = 'top';
	const tileFill = (t: Tile) => {
		const freed = !t.small && o.isFreed(t.node);
		return freed && o.hatch ? o.hatch : o.palette[tileColourIndex(t, o)];
	};
	for (const t of frame.tiles) {
		if (t.depth === 1) {
			ctx.fillStyle = t.isOpen ? o.tokens.panel : tileFill(t);
			ctx.fillRect(t.x + 1, t.y + 1, t.w - 1, t.h - 1);
			ctx.fillStyle = o.tokens.frame;
			ctx.fillRect(t.x, t.y, t.w + 1, 1);
			ctx.fillRect(t.x, t.y + t.h, t.w + 1, 1);
			ctx.fillRect(t.x, t.y, 1, t.h + 1);
			ctx.fillRect(t.x + t.w, t.y, 1, t.h + 1);
		} else if (!t.isOpen) {
			ctx.fillStyle = tileFill(t);
			ctx.fillRect(t.x, t.y, t.w, t.h);
		}
	}
	for (const t of frame.tiles) {
		const freed = !t.small && o.isFreed(t.node);
		const size = freed ? 'Freed' : formatSize(tileSize(t, o.sizes));
		if (t.depth === 1 && t.isOpen) {
			const band = frameHeader(t);
			if (!band) continue;
			ctx.font = `400 13px ${o.font}`;
			const sizeW = ctx.measureText(size).width;
			ctx.font = `600 15px ${o.font}`;
			const room = t.w - 13 - sizeW - 10;
			const name = fit(ctx, tileName(t, o.tree), room > 40 ? room : t.w - 13);
			if (!name) continue;
			ctx.fillStyle = o.tokens.fg;
			const baseline = t.y + 1 + Math.floor((band - 15) / 2);
			ctx.fillText(name, t.x + 7, baseline);
			if (room > 40) {
				ctx.font = `400 13px ${o.font}`;
				ctx.fillStyle = o.tokens.fgMuted;
				ctx.fillText(
					size,
					t.x + 7 + ctx.measureText(' ').width + measureAt(ctx, name, `600 15px ${o.font}`),
					baseline + 2
				);
			}
			continue;
		}
		if (t.isOpen || t.depth > 2) continue;
		const fill = o.palette[tileColourIndex(t, o)];
		const inset = t.depth === 1 ? 1 : 0;
		const box = { x: t.x + inset, y: t.y + inset, w: t.w - inset, h: t.h - inset };
		drawTileLabel(
			ctx,
			box,
			{
				name: tileName(t, o.tree),
				size,
				nameSize: t.depth === 1 ? 15 : 13,
				colour: tileTextColour(fill, freed, o.tokens)
			},
			o
		);
	}
}

function measureAt(ctx: CanvasRenderingContext2D, text: string, font: string): number {
	const before = ctx.font;
	ctx.font = font;
	const w = ctx.measureText(text).width;
	ctx.font = before;
	return w;
}
