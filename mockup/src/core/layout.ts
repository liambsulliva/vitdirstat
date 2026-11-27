import type { Sizes } from './sizes';
import type { NodeId, Tree } from './tree';

export interface Rect {
	x: number;
	y: number;
	w: number;
	h: number;
}

export interface Tile {
	node: NodeId;
	x: number;
	y: number;
	w: number;
	h: number;
	/** 1 for the selectable children of the view root, deeper levels count up from there. */
	depth: number;
	/** Index of the depth-1 tile this one sits in. */
	top: number;
	/** True when the folder's children are drawn inside it. */
	isOpen: boolean;
	/** Set on the "N small files" block: how many children it stands for and their total size. */
	small?: { count: number; size: number; parent: NodeId };
}

/** Squarified layout of one folder, in coordinates relative to the folder (0 to 1). */
interface FolderLayout {
	ids: NodeId[];
	rects: Rect[];
	/** For each child, the index of the first child in its row. */
	rowStart: number[];
	/** For each child, the rectangle left over when its row started. */
	rest: Rect[];
}

export interface LayoutOptions {
	minTile: number;
	/** Gap between siblings at each depth. Depth 0 is 0 because top-level frames share their outline. */
	gutters: number[];
	minFolder: number;
	/** Padding inside a top-level frame, and the most it shrinks to on small frames. */
	framePad: number;
	/** Height of a top-level frame's label band. */
	frameHeader: number;
}

export const DEFAULT_LAYOUT: LayoutOptions = {
	minTile: 3,
	gutters: [0, 1, 1, 1],
	minFolder: 5,
	framePad: 4,
	frameHeader: 22
};

/**
 * Top-level tiles are frames, as in the Ghost Trick progress map: a 1 px outline on every edge
 * (shared with the neighbour), a label band along the top and padding around the children.
 * Returns the band's height, or 0 when the frame is too short to carry a label.
 */
export function frameHeader(t: Rect, opts: LayoutOptions = DEFAULT_LAYOUT): number {
	const band = Math.min(opts.frameHeader, Math.floor(t.h / 5));
	return band >= 18 && t.w >= 48 ? band : 0;
}

export function frameInner(t: Rect, opts: LayoutOptions = DEFAULT_LAYOUT): Rect {
	const pad = Math.max(1, Math.min(opts.framePad, Math.floor(t.w / 8), Math.floor(t.h / 8)));
	const top = frameHeader(t, opts) || pad;
	return { x: t.x + 1 + pad, y: t.y + 1 + top, w: t.w - 1 - 2 * pad, h: t.h - 1 - top - pad };
}

/**
 * Keeps each folder's squarified layout once computed, relative to the folder, so zooming in only
 * stretches what is already on screen and lays out the newly visible levels. Clear it when sizes change.
 */
export class LayoutCache {
	private folders = new Map<NodeId, FolderLayout>();

	get(id: NodeId): FolderLayout | undefined {
		return this.folders.get(id);
	}

	set(id: NodeId, layout: FolderLayout): void {
		this.folders.set(id, layout);
	}

	clear(): void {
		this.folders.clear();
	}
}

function worst(row: number[], sum: number, side: number): number {
	let max = 0;
	let min = Infinity;
	for (const v of row) {
		if (v > max) max = v;
		if (v < min) min = v;
	}
	const s2 = sum * sum;
	const w2 = side * side;
	return Math.max((w2 * max) / s2, s2 / (w2 * min));
}

/** Bruls, Huizing and van Wijk's squarified treemap. `areas` must be sorted largest first. */
export function squarify(
	areas: number[],
	rect: Rect
): { rects: Rect[]; rowStart: number[]; rest: Rect[] } {
	const rects: Rect[] = [];
	const rowStart: number[] = [];
	const rest: Rect[] = [];
	let free = { ...rect };
	let i = 0;
	while (i < areas.length) {
		const side = Math.min(free.w, free.h);
		const start = { ...free };
		const row = [areas[i]];
		let sum = areas[i];
		let j = i + 1;
		while (j < areas.length) {
			const next = sum + areas[j];
			if (worst([...row, areas[j]], next, side) > worst(row, sum, side)) break;
			row.push(areas[j]);
			sum = next;
			j++;
		}
		const horizontal = free.w >= free.h;
		const thickness = horizontal ? sum / free.h : sum / free.w;
		let offset = 0;
		for (const a of row) {
			const len = a / thickness;
			rects.push(
				horizontal
					? { x: free.x, y: free.y + offset, w: thickness, h: len }
					: { x: free.x + offset, y: free.y, w: len, h: thickness }
			);
			rowStart.push(i);
			rest.push(start);
			offset += len;
		}
		free = horizontal
			? { x: free.x + thickness, y: free.y, w: Math.max(0, free.w - thickness), h: free.h }
			: { x: free.x, y: free.y + thickness, w: free.w, h: Math.max(0, free.h - thickness) };
		i = j;
	}
	return { rects, rowStart, rest };
}

function folderLayout(tree: Tree, sizes: Sizes, id: NodeId, w: number, h: number): FolderLayout {
	const ids = tree.children[id].filter((c) => sizes.value[c] > 0);
	ids.sort((a, b) => sizes.value[b] - sizes.value[a]);
	const total = sizes.value[id];
	const areas = ids.map((c) => (sizes.value[c] / total) * w * h);
	const { rects, rowStart, rest } = squarify(areas, { x: 0, y: 0, w, h });
	const rel = (r: Rect): Rect => ({ x: r.x / w, y: r.y / h, w: r.w / w, h: r.h / h });
	return { ids, rects: rects.map(rel), rowStart, rest: rest.map(rel) };
}

/**
 * Lays out `root` in `rect` (pixels). Children snap to whole pixels, files too small for a 3 px
 * tile merge into one block per folder, top-level tiles become frames, and deeper tiles sit 1 px apart.
 */
export function layout(
	tree: Tree,
	sizes: Sizes,
	root: NodeId,
	rect: Rect,
	cache: LayoutCache,
	opts: LayoutOptions = DEFAULT_LAYOUT
): Tile[] {
	const tiles: Tile[] = [];
	const visit = (id: NodeId, box: Rect, depth: number, top: number) => {
		if (sizes.value[id] <= 0) return;
		const g = opts.gutters[Math.min(depth, opts.gutters.length - 1)];
		// Lay out in a box one gutter larger, then trim each tile by the gutter on its right and bottom.
		const outer = { x: box.x, y: box.y, w: box.w + g, h: box.h + g };
		let fl = cache.get(id);
		if (!fl) {
			fl = folderLayout(tree, sizes, id, outer.w, outer.h);
			cache.set(id, fl);
		}
		const toPx = (r: Rect) => {
			const x0 = Math.round(outer.x + r.x * outer.w);
			const y0 = Math.round(outer.y + r.y * outer.h);
			const x1 = Math.round(outer.x + (r.x + r.w) * outer.w);
			const y1 = Math.round(outer.y + (r.y + r.h) * outer.h);
			return { x: x0, y: y0, w: x1 - x0 - g, h: y1 - y0 - g };
		};
		const firstTile: number[] = [];
		for (let i = 0; i < fl.ids.length; i++) {
			const child = fl.ids[i];
			const px = toPx(fl.rects[i]);
			if (px.w < opts.minTile || px.h < opts.minTile) {
				// Squarified rows run largest first, so everything from this row on shares one rectangle.
				const start = fl.rowStart[i];
				if (start < i) tiles.length = firstTile[start];
				const block = toPx(fl.rest[i]);
				let size = 0;
				for (let k = start; k < fl.ids.length; k++) size += sizes.value[fl.ids[k]];
				if (block.w > 0 && block.h > 0) {
					tiles.push({
						node: fl.ids[start],
						...block,
						depth: depth + 1,
						top: depth === 0 ? tiles.length : top,
						isOpen: false,
						small: { count: fl.ids.length - start, size, parent: id }
					});
				}
				break;
			}
			firstTile.push(tiles.length);
			const childTop = depth === 0 ? tiles.length : top;
			const inner = depth === 0 ? frameInner(px, opts) : px;
			const canOpen =
				tree.isDir[child] &&
				tree.children[child].length > 0 &&
				inner.w >= opts.minFolder &&
				inner.h >= opts.minFolder;
			tiles.push({ node: child, ...px, depth: depth + 1, top: childTop, isOpen: canOpen });
			if (canOpen) visit(child, inner, depth + 1, childTop);
		}
	};
	// One pixel short on the right and bottom, so the last frames' outlines stay on the map.
	visit(root, { x: rect.x, y: rect.y, w: rect.w - 1, h: rect.h - 1 }, 0, -1);
	return tiles;
}
