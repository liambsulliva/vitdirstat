import { CATEGORIES, CATEGORY_COUNT, categoryIndex, subtypeIndex } from './categories';
import type { Classification } from './classify';
import { PROTECTION_RANK, type Part } from './rules';
import type { TitleTable } from './titles';
import { FLAG_PLACEHOLDER, FLAG_VIRTUAL, NO_NODE, Tree, type NodeId } from './tree';

export type LibraryKind = 'root' | 'category' | 'title' | 'part' | 'unassigned' | 'clone';

export const PART_NAMES: Record<Part, string> = {
	base: 'Base',
	update: 'Update',
	dlc: 'DLC',
	mod: 'Mods',
	data: 'Data',
	saves: 'Saves'
};
const PART_ORDER: Part[] = ['base', 'update', 'dlc', 'mod', 'data', 'saves'];

export interface Library {
	tree: Tree;
	root: NodeId;
	kind: LibraryKind[];
	/** Title key for title and part nodes and their clones. */
	title: (string | null)[];
	/** Category, subtype and protection for every node, read from the source for clones. */
	cls: Pick<
		Classification,
		'cat' | 'sub' | 'prot' | 'rule' | 'protRule' | 'protFrom' | 'owner' | 'part' | 'confidence'
	>;
}

/**
 * Groups storage by owning title: category, then title, then the title's parts.
 * Leaves are clones of the source nodes, so a title can span devices.
 */
export function buildLibrary(
	src: Tree,
	cls: Classification,
	titles: TitleTable,
	roots: NodeId[],
	isGone: (id: NodeId) => boolean
): Library {
	const n = src.length;
	const anyOwned = new Uint8Array(n);
	const catMask = new Uint16Array(n);
	for (let id = n - 1; id >= 0; id--) {
		if (isGone(id) || src.flags[id] & FLAG_PLACEHOLDER) continue;
		if (cls.owner[id]) anyOwned[id] = 1;
		if (!src.isDir[id]) catMask[id] |= 1 << cls.cat[id];
		const p = src.parent[id];
		if (p >= 0) {
			anyOwned[p] |= anyOwned[id];
			catMask[p] |= catMask[id];
		}
	}

	const byTitle = new Map<string, Map<Part, NodeId[]>>();
	const unassigned: NodeId[][] = Array.from({ length: CATEGORY_COUNT }, () => []);

	const place = (id: NodeId) => {
		if (isGone(id) || src.flags[id] & FLAG_PLACEHOLDER) return;
		const owner = cls.owner[id];
		if (owner) {
			let parts = byTitle.get(owner);
			if (!parts) byTitle.set(owner, (parts = new Map()));
			const part = cls.part[id] ?? 'data';
			parts.set(part, [...(parts.get(part) ?? []), id]);
			return;
		}
		const mask = catMask[id];
		if (mask === 0) return;
		if (!src.isDir[id] || (!anyOwned[id] && (mask & (mask - 1)) === 0)) {
			unassigned[src.isDir[id] ? Math.log2(mask) : cls.cat[id]].push(id);
			return;
		}
		for (const c of src.children[id]) place(c);
	};
	for (const r of roots) for (const c of src.children[r]) place(c);

	const tree = new Tree();
	const kind: LibraryKind[] = [];
	const title: (string | null)[] = [];
	const cat: number[] = [];
	const sub: number[] = [];
	const add = (
		parent: NodeId,
		name: string,
		k: LibraryKind,
		t: string | null,
		c: number,
		s: number,
		srcId = NO_NODE
	) => {
		const id = tree.add(
			parent,
			name,
			k === 'clone' ? src.isDir[srcId] : true,
			k === 'clone' ? src.bytes[srcId] : 0,
			{
				flags: k === 'clone' ? src.flags[srcId] & ~FLAG_VIRTUAL : FLAG_VIRTUAL,
				mtime: k === 'clone' ? src.mtime[srcId] : null,
				device: k === 'clone' ? src.device[srcId] : '',
				src: srcId
			}
		);
		kind.push(k);
		title.push(t);
		cat.push(c);
		sub.push(s);
		return id;
	};
	const cloneInto = (parent: NodeId, srcRoot: NodeId, t: string | null) => {
		const stack: [NodeId, NodeId][] = [[srcRoot, parent]];
		while (stack.length > 0) {
			const [s, into] = stack.pop()!;
			if (isGone(s)) continue;
			const id = add(into, src.name[s], 'clone', t, cls.cat[s], cls.sub[s], s);
			const kids = src.children[s];
			for (let i = kids.length - 1; i >= 0; i--) stack.push([kids[i], id]);
		}
	};

	const root = add(NO_NODE, 'Library', 'root', null, CATEGORY_COUNT - 1, -1);
	const titlesByCat: string[][] = Array.from({ length: CATEGORY_COUNT }, () => []);
	for (const key of byTitle.keys()) {
		const t = titles.get(key);
		if (t) titlesByCat[categoryIndex(t.category)].push(key);
	}
	for (let c = 0; c < CATEGORY_COUNT; c++) {
		if (titlesByCat[c].length === 0 && unassigned[c].length === 0) continue;
		const catNode = add(root, CATEGORIES[c].name, 'category', null, c, -1);
		for (const key of titlesByCat[c]) {
			const t = titles.get(key)!;
			const parts = byTitle.get(key)!;
			const s = subtypeIndex(c, t.subtype);
			const titleNode = add(catNode, t.name, 'title', key, c, s);
			const used = PART_ORDER.filter((p) => parts.has(p));
			for (const p of used) {
				const into = used.length > 1 ? add(titleNode, PART_NAMES[p], 'part', key, c, s) : titleNode;
				for (const id of parts.get(p)!) cloneInto(into, id, key);
			}
		}
		if (unassigned[c].length > 0) {
			const un = add(catNode, 'Unassigned', 'unassigned', null, c, -1);
			for (const id of unassigned[c]) cloneInto(un, id, null);
		}
	}

	const m = tree.length;
	const lib: Library['cls'] = {
		cat: Int8Array.from(cat),
		sub: Int8Array.from(sub),
		prot: new Int8Array(m),
		rule: new Int16Array(m).fill(-1),
		protRule: new Int16Array(m).fill(-1),
		protFrom: new Int32Array(m),
		owner: title.slice(),
		part: new Array<Part | null>(m).fill(null),
		confidence: new Float32Array(m)
	};
	for (let id = 0; id < m; id++) {
		const s = tree.src[id];
		lib.protFrom[id] = id;
		if (s === NO_NODE) continue;
		lib.prot[id] = cls.prot[s];
		lib.rule[id] = cls.rule[s];
		lib.protRule[id] = cls.protRule[s];
		lib.part[id] = cls.part[s];
		lib.confidence[id] = cls.confidence[s];
	}
	for (let id = m - 1; id > 0; id--) {
		const p = tree.parent[id];
		if (lib.prot[id] > lib.prot[p]) {
			lib.prot[p] = lib.prot[id];
			lib.protFrom[p] = lib.protFrom[id];
		}
	}
	for (let id = 0; id < m; id++) {
		const k = kind[id];
		const t = title[id] ? titles.get(title[id]!) : undefined;
		const isBase = k === 'part' && tree.name[id] === PART_NAMES.base;
		if (t?.hasApp && (k === 'title' || isBase)) {
			lib.prot[id] = PROTECTION_RANK.managed;
			lib.protFrom[id] = id;
		}
	}
	return { tree, root, kind, title, cls: lib };
}
