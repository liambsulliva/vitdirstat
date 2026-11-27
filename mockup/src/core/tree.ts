export type NodeId = number;
export const NO_NODE: NodeId = -1;

export const FLAG_SKIPPED = 1;
export const FLAG_ERROR = 2;
export const FLAG_UNSCANNED_DIR = 4;
/** The synthetic "not scanned yet" block under a device root. */
export const FLAG_PLACEHOLDER = 8;
/** Grouping nodes that exist only in the app: the All root, Library categories, titles, parts. */
export const FLAG_VIRTUAL = 16;

export interface SnapshotFile {
	name: string;
	type: 'file';
	size: number;
	mtime?: string;
}

export interface SnapshotDir {
	name: string;
	type: 'dir';
	children?: SnapshotEntry[];
	skipped?: boolean;
	error?: string;
	unscanned?: boolean;
}

export type SnapshotEntry = SnapshotFile | SnapshotDir;

export interface Snapshot {
	device: string;
	total: number | null;
	free: number | null;
	scannedAt: string;
	root: SnapshotDir;
}

/**
 * Arena of nodes stored as parallel arrays, the same shape as the planned Rust `Tree`.
 * A parent is always added before its children, so ids grow away from the root.
 */
export class Tree {
	name: string[] = [];
	parent: NodeId[] = [];
	children: NodeId[][] = [];
	isDir: boolean[] = [];
	bytes: number[] = [];
	mtime: (string | null)[] = [];
	flags: number[] = [];
	error: (string | null)[] = [];
	/** Device of each node, or '' for virtual nodes above the devices. */
	device: string[] = [];
	/** For a clone (Library), the node it copies in the source tree. */
	src: NodeId[] = [];
	private paths: (string | null)[] = [];

	get length(): number {
		return this.name.length;
	}

	add(
		parent: NodeId,
		name: string,
		isDir: boolean,
		bytes = 0,
		opts: { flags?: number; mtime?: string | null; device?: string; src?: NodeId } = {}
	): NodeId {
		const id = this.name.length;
		this.name.push(name);
		this.parent.push(parent);
		this.children.push([]);
		this.isDir.push(isDir);
		this.bytes.push(bytes);
		this.mtime.push(opts.mtime ?? null);
		this.flags.push(opts.flags ?? 0);
		this.error.push(null);
		this.device.push(opts.device ?? (parent === NO_NODE ? '' : this.device[parent]));
		this.src.push(opts.src ?? NO_NODE);
		this.paths.push(null);
		if (parent !== NO_NODE) this.children[parent].push(id);
		return id;
	}

	/** Paths read like the Vita's own: `ux0:data/gtasa/gta_sa.cfg`. */
	path(id: NodeId): string {
		const cached = this.paths[id];
		if (cached !== null) return cached;
		const parent = this.parent[id];
		let result: string;
		if (parent === NO_NODE || this.flags[parent] & FLAG_VIRTUAL) result = this.name[id];
		else {
			const base = this.path(parent);
			result = base.endsWith(':') ? base + this.name[id] : `${base}/${this.name[id]}`;
		}
		this.paths[id] = result;
		return result;
	}

	ancestors(id: NodeId): NodeId[] {
		const chain: NodeId[] = [];
		for (let n = id; n !== NO_NODE; n = this.parent[n]) chain.unshift(n);
		return chain;
	}

	isAncestor(ancestor: NodeId, id: NodeId): boolean {
		for (let n = id; n !== NO_NODE; n = this.parent[n]) if (n === ancestor) return true;
		return false;
	}

	/** Pre-order walk of a subtree. */
	walk(root: NodeId, visit: (id: NodeId) => boolean | void): void {
		const stack = [root];
		while (stack.length > 0) {
			const id = stack.pop()!;
			if (visit(id) === false) continue;
			const kids = this.children[id];
			for (let i = kids.length - 1; i >= 0; i--) stack.push(kids[i]);
		}
	}

	findChild(parent: NodeId, name: string): NodeId {
		const lower = name.toLowerCase();
		for (const c of this.children[parent]) if (this.name[c].toLowerCase() === lower) return c;
		return NO_NODE;
	}
}

/** Adds a snapshot under `parent` and returns the device root. Walks iteratively, as the scanner will. */
export function addSnapshot(tree: Tree, parent: NodeId, snapshot: Snapshot): NodeId {
	const root = tree.add(parent, snapshot.root.name, true, 0, { device: snapshot.device });
	const stack: [SnapshotEntry, NodeId][] = [];
	const kids = snapshot.root.children ?? [];
	for (let i = kids.length - 1; i >= 0; i--) stack.push([kids[i], root]);
	while (stack.length > 0) {
		const [entry, into] = stack.pop()!;
		if (entry.type === 'file') {
			tree.add(into, entry.name, false, entry.size, { mtime: entry.mtime ?? null });
			continue;
		}
		let flags = 0;
		if (entry.skipped) flags |= FLAG_SKIPPED;
		if (entry.error) flags |= FLAG_ERROR;
		if (entry.unscanned) flags |= FLAG_UNSCANNED_DIR;
		const id = tree.add(into, entry.name, true, 0, { flags });
		if (entry.error) tree.error[id] = entry.error;
		const sub = entry.children ?? [];
		for (let i = sub.length - 1; i >= 0; i--) stack.push([sub[i], id]);
	}
	return root;
}
