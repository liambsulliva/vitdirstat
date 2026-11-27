import {
	FLAG_PLACEHOLDER,
	FLAG_VIRTUAL,
	NO_NODE,
	Tree,
	addSnapshot,
	buildLibrary,
	buildTitles,
	classify,
	computeSizes,
	fileSize,
	type Classification,
	type ClassifyOptions,
	type Library,
	type NodeId,
	type TitleTable
} from '../core';
import { estimateTotal, type LoadedData } from './data';

export interface DeviceInfo {
	device: string;
	root: NodeId;
	placeholder: NodeId;
	total: number;
	free: number;
	isEstimated: boolean;
	scannedAt: string;
	isLocked: boolean;
}

/** Everything the scan produced, plus the mockup's delete state. Not reactive; the app bumps a version. */
export class Model {
	tree = new Tree();
	allRoot: NodeId;
	devices: DeviceInfo[] = [];
	titles: TitleTable;
	cls!: Classification;
	/** 1 for nodes deleted in this session, drawn hatched until the next rescan. */
	freed: Uint8Array;
	/** 1 for nodes a rescan has dropped for good. */
	deleted: Uint8Array;
	/** During a scan, 1 for files the scan has reached. */
	revealed: Uint8Array | null = null;
	isLocal: boolean;
	private libraries = new Map<string, Library>();

	constructor(data: LoadedData) {
		this.isLocal = data.isLocal;
		this.allRoot = this.tree.add(NO_NODE, 'All', true, 0, { flags: FLAG_VIRTUAL });
		for (const snap of data.snapshots) {
			const root = addSnapshot(this.tree, this.allRoot, snap);
			const placeholder = this.tree.add(root, 'Not scanned yet', false, 0, {
				flags: FLAG_PLACEHOLDER
			});
			let scanned = 0;
			this.tree.walk(root, (id) => {
				if (!this.tree.isDir[id]) scanned += fileSize(this.tree.bytes[id], 'disk');
			});
			const isEstimated = snap.total === null || snap.free === null;
			const total = isEstimated ? estimateTotal(scanned) : snap.total!;
			this.devices.push({
				device: snap.device,
				root,
				placeholder,
				total,
				free: isEstimated ? total - scanned : snap.free!,
				isEstimated,
				scannedAt: snap.scannedAt,
				isLocked: snap.device === 'ur0'
			});
		}
		this.freed = new Uint8Array(this.tree.length);
		this.deleted = new Uint8Array(this.tree.length);
		this.titles = buildTitles(
			this.tree,
			data.titles,
			this.devices.map((d) => d.root)
		);
	}

	reclassify(opts: ClassifyOptions): void {
		this.cls = classify(this.tree, this.titles, opts);
		this.libraries.clear();
	}

	device(name: string): DeviceInfo | undefined {
		return this.devices.find((d) => d.device === name);
	}

	library(device: string): Library {
		let lib = this.libraries.get(device);
		if (!lib) {
			const roots = this.devices
				.filter((d) => device === 'all' || d.device === device)
				.map((d) => d.root);
			lib = buildLibrary(this.tree, this.cls, this.titles, roots, (id) => this.deleted[id] === 1);
			this.libraries.set(device, lib);
		}
		return lib;
	}

	/** Flags the subtrees as freed and returns the bytes on disk they held. */
	free(ids: NodeId[]): number {
		const sizes = computeSizes(this.tree, {
			metric: 'disk',
			cat: this.cls.cat,
			include: (id) => this.freed[id] === 0 && this.deleted[id] === 0
		});
		let total = 0;
		for (const id of ids) {
			if (this.freed[id]) continue;
			const bytes = sizes.value[id];
			total += bytes;
			const dev = this.device(this.tree.device[id]);
			if (dev) dev.free += bytes;
			this.tree.walk(id, (n) => {
				this.freed[n] = 1;
			});
		}
		return total;
	}

	/** A rescan drops freed nodes for good. */
	dropFreed(): void {
		for (let id = 0; id < this.freed.length; id++) {
			if (this.freed[id]) this.deleted[id] = 1;
		}
		this.freed.fill(0);
		this.libraries.clear();
	}

	/** Files of a device in the order a depth-first scan reaches them. */
	scanOrder(device: string): NodeId[] {
		const dev = this.device(device);
		if (!dev) return [];
		const order: NodeId[] = [];
		this.tree.walk(dev.root, (id) => {
			if (this.deleted[id]) return false;
			if (!this.tree.isDir[id] && !(this.tree.flags[id] & FLAG_PLACEHOLDER)) order.push(id);
		});
		return order;
	}
}
