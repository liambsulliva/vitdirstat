import { CATEGORY_COUNT } from './categories';
import { FLAG_PLACEHOLDER, type NodeId, type Tree } from './tree';

export type SizeMetric = 'disk' | 'logical';

export const CLUSTER_SIZE = 32 * 1024;

export interface Sizes {
	/** Size of each node in the chosen metric, folders summed. */
	value: Float64Array;
	files: Uint32Array;
	/** Per node, CATEGORY_COUNT sums by category, used for the dominant colour of a folder. */
	cats: Float64Array;
}

export interface SizeOptions {
	metric: SizeMetric;
	/** Category index per node (classification). */
	cat: ArrayLike<number>;
	/** Files to leave out entirely (Show only, scan progress, deleted). */
	include?: (id: NodeId) => boolean;
	/** Size of each placeholder block, by node. */
	placeholder?: (id: NodeId) => number;
}

export function fileSize(bytes: number, metric: SizeMetric): number {
	if (metric === 'logical') return bytes;
	return Math.ceil(bytes / CLUSTER_SIZE) * CLUSTER_SIZE;
}

export function computeSizes(tree: Tree, opts: SizeOptions): Sizes {
	const n = tree.length;
	const value = new Float64Array(n);
	const files = new Uint32Array(n);
	const cats = new Float64Array(n * CATEGORY_COUNT);
	for (let id = n - 1; id >= 0; id--) {
		if (!tree.isDir[id]) {
			if (tree.flags[id] & FLAG_PLACEHOLDER) {
				value[id] = opts.placeholder?.(id) ?? 0;
			} else if (!opts.include || opts.include(id)) {
				const size = fileSize(tree.bytes[id], opts.metric);
				value[id] = size;
				files[id] = 1;
				cats[id * CATEGORY_COUNT + opts.cat[id]] = size;
			}
		}
		const p = tree.parent[id];
		if (p < 0) continue;
		value[p] += value[id];
		files[p] += files[id];
		for (let c = 0; c < CATEGORY_COUNT; c++)
			cats[p * CATEGORY_COUNT + c] += cats[id * CATEGORY_COUNT + c];
	}
	return { value, files, cats };
}

export function dominantCategory(sizes: Sizes, id: NodeId, fallback: number): number {
	let best = fallback;
	let bestSize = 0;
	for (let c = 0; c < CATEGORY_COUNT; c++) {
		const s = sizes.cats[id * CATEGORY_COUNT + c];
		if (s > bestSize) {
			bestSize = s;
			best = c;
		}
	}
	return best;
}
