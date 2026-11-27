import { SvelteSet } from 'svelte/reactivity';
import {
	CATEGORIES,
	CATEGORY_COUNT,
	DEFAULT_RULES,
	FLAG_PLACEHOLDER,
	FLAG_VIRTUAL,
	LayoutCache,
	NO_NODE,
	PROTECTION_RANK,
	computeSizes,
	fileSize,
	formatCount,
	formatSize,
	type Library,
	type LibraryKind,
	type NodeId,
	type Override,
	type Part,
	type SizeMetric,
	type Sizes,
	type Tile,
	type Tree
} from '../core';
import { loadData } from './data';
import { categoryLabel, noteSentence, protectionNote } from './explain';
import { Model } from './model';
import type { Highlight, Theme } from './palette';
import { moveCursor, tileCentre, type Cursor, type Direction, type Frame } from './render';

export type Tab = 'folders' | 'library';
export type View = 'map' | 'largest' | 'marked';
export type Focus = 'main' | 'sidebar';
export type Button =
	| 'up'
	| 'down'
	| 'left'
	| 'right'
	| 'cross'
	| 'circle'
	| 'triangle'
	| 'square'
	| 'l'
	| 'r'
	| 'select'
	| 'start';

export type ViewCls = Library['cls'];

export interface ViewData {
	key: string;
	tab: Tab;
	device: string;
	tree: Tree;
	cls: ViewCls;
	root: NodeId;
	/** Layout sizes: freed items stay so they can be drawn hatched; Show only filters here. */
	sizes: Sizes;
	/** What is really on the card now. */
	live: Sizes;
	cache: LayoutCache;
	libKind: LibraryKind[] | null;
	libTitle: (string | null)[] | null;
}

interface Nav {
	root: NodeId;
	sel: NodeId;
	list: number;
	mark: number;
}

export interface MenuItem {
	id: string;
	label: string;
	isDisabled?: boolean;
	note?: string;
}

export interface UninstallRow {
	label: string;
	detail: string;
	size: number;
	ids: NodeId[];
	isChecked: boolean;
	isLocked: boolean;
	confidence: number | null;
}

export type Overlay =
	| { kind: 'menu'; index: number; target: NodeId; device: number }
	| { kind: 'reclassify'; index: number; target: NodeId }
	| { kind: 'details'; target: NodeId }
	| { kind: 'lock'; target: NodeId }
	| { kind: 'confirm'; ids: NodeId[] }
	| { kind: 'uninstall'; titleKey: string; name: string; rows: UninstallRow[]; index: number }
	| { kind: 'settings'; index: number; editing: number | null }
	| { kind: 'report'; title: string; lines: string[] };

export interface LegendRow {
	cat: number;
	sub: number;
	size: number;
}

export interface ListRow {
	id: NodeId;
	size: number;
}

export interface SettingRow {
	key: string;
	kind: 'heading' | 'choice' | 'category' | 'rule';
	label: string;
	value: string;
	isOn?: boolean;
	isLocked?: boolean;
	cat?: number;
}

const VIEWS: View[] = ['map', 'largest', 'marked'];
const HOLD_STEPS = [1000, 1500, 2000, 3000];
const PART_LABEL: Record<Part, string> = {
	base: 'Base app',
	update: 'Update',
	dlc: 'DLC',
	mod: 'Mod',
	data: 'Data folder',
	saves: 'Saves'
};

class App {
	model = new Model(loadData());

	theme = $state<Theme>('dark');
	metric = $state<SizeMetric>('disk');
	isMotionOn = $state(true);
	holdMs = $state(1500);
	categoryNames = $state<string[]>(CATEGORIES.map((c) => c.name));
	categoryOn = $state<boolean[]>(CATEGORIES.map(() => true));
	ruleOff = new SvelteSet<string>();
	overrides = new Map<string, Override>();

	tab = $state<Tab>('folders');
	views = $state<Record<Tab, View>>({ folders: 'map', library: 'map' });
	device = $state(this.model.devices[0].device);
	focus = $state<Focus>('main');
	legendIndex = $state(0);
	expanded = new SvelteSet<number>();
	highlight = $state<Highlight | null>(null);
	showOnly = $state<Highlight | null>(null);
	navs = $state<Record<string, Nav>>({});
	marks: Record<Tab, SvelteSet<NodeId>> = { folders: new SvelteSet(), library: new SvelteSet() };
	overlays = $state<Overlay[]>([]);
	toast = $state<string | null>(null);
	scanProgress = $state<number | null>(null);
	hold = $state(0);
	/** Bumped whenever the model changes underneath the views. */
	version = $state(0);
	data = $state.raw<ViewData>(null!);
	frame = $state.raw<Frame | null>(null);
	/** Set when going into a folder, so the map can run the snap-zoom from this rectangle. */
	zoom = $state.raw<{ x: number; y: number; w: number; h: number; at: number } | null>(null);

	private cursor: Cursor = { x: 0, y: 0 };
	private toastTimer: ReturnType<typeof setTimeout> | undefined;
	private holdStart = 0;
	private holdFrame = 0;
	private scanTimer: ReturnType<typeof setInterval> | undefined;
	private scanState: {
		devices: string[];
		order: NodeId[];
		done: number;
		bytes: Map<string, number>;
	} | null = null;
	private libVersion = 0;
	private memo = new Map<string, unknown>();

	constructor() {
		this.reclassify();
		this.refresh();
	}

	// Data

	reclassify(): void {
		this.model.reclassify({
			rules: DEFAULT_RULES,
			isRuleEnabled: (id) => !this.ruleOff.has(id),
			isCategoryEnabled: (id) => this.categoryOn[CATEGORIES.findIndex((c) => c.id === id)],
			overrides: this.overrides
		});
		this.libraryChanged();
	}

	private libraryChanged(): void {
		this.libVersion++;
		for (const key of Object.keys(this.navs)) if (key.startsWith('library:')) delete this.navs[key];
		this.marks.library.clear();
	}

	private matchesType(cls: ViewCls, id: NodeId, h: Highlight): boolean {
		return cls.cat[id] === h.cat && (h.sub < 0 || cls.sub[id] === h.sub);
	}

	refresh(): void {
		const m = this.model;
		const show = this.showOnly;
		const key = `${this.tab}:${this.device}:${this.metric}:${show ? `${show.cat}.${show.sub}` : ''}`;
		const scan = m.revealed;
		const scanning = this.scanState;
		const placeholder = (id: NodeId) => {
			if (!scanning) return 0;
			const dev = m.device(m.tree.device[id]);
			if (!dev || !scanning.devices.includes(dev.device)) return 0;
			const used = dev.total - dev.free;
			return Math.max(0, used - (scanning.bytes.get(dev.device) ?? 0));
		};
		if (this.tab === 'folders') {
			const tree = m.tree;
			const cls = m.cls;
			const root = this.device === 'all' ? m.allRoot : m.device(this.device)!.root;
			const seen = (id: NodeId) => !scan || scan[id] === 1;
			const sizes = computeSizes(tree, {
				metric: this.metric,
				cat: cls.cat,
				include: (id) =>
					m.deleted[id] === 0 && seen(id) && (!show || this.matchesType(cls, id, show)),
				placeholder: show ? undefined : placeholder
			});
			const live = computeSizes(tree, {
				metric: this.metric,
				cat: cls.cat,
				include: (id) => m.deleted[id] === 0 && m.freed[id] === 0 && seen(id)
			});
			this.data = {
				key,
				tab: 'folders',
				device: this.device,
				tree,
				cls,
				root,
				sizes,
				live,
				cache: new LayoutCache(),
				libKind: null,
				libTitle: null
			};
		} else {
			const lib = m.library(this.device);
			const freed = (id: NodeId) => lib.tree.src[id] >= 0 && m.freed[lib.tree.src[id]] === 1;
			const sizes = computeSizes(lib.tree, {
				metric: this.metric,
				cat: lib.cls.cat,
				include: (id) => !show || this.matchesType(lib.cls, id, show)
			});
			const live = computeSizes(lib.tree, {
				metric: this.metric,
				cat: lib.cls.cat,
				include: (id) => !freed(id)
			});
			this.data = {
				key,
				tab: 'library',
				device: this.device,
				tree: lib.tree,
				cls: lib.cls,
				root: lib.root,
				sizes,
				live,
				cache: new LayoutCache(),
				libKind: lib.kind,
				libTitle: lib.title
			};
		}
		const navKey = this.navKey();
		const nav = this.navs[navKey];
		if (!nav || (nav.root !== this.data.root && this.data.sizes.value[nav.root] <= 0)) {
			this.navs[navKey] = { root: this.data.root, sel: NO_NODE, list: 0, mark: 0 };
		}
		this.memo.clear();
		this.version++;
	}

	tree(): Tree {
		return this.data.tree;
	}

	isFreed(id: NodeId): boolean {
		const d = this.data;
		const src = d.tab === 'library' ? d.tree.src[id] : id;
		return src >= 0 && this.model.freed[src] === 1;
	}

	/** Source node in the Folders tree for a node of the current tab. */
	source(id: NodeId): NodeId {
		return this.data.tab === 'library' ? this.data.tree.src[id] : id;
	}

	navKey(): string {
		return `${this.tab}:${this.device}`;
	}

	/** Navigation state of the current tab and device; refresh() makes sure it exists. */
	nav(): Nav {
		return this.navs[this.navKey()];
	}

	view(): View {
		return this.views[this.tab];
	}

	// Selection and frame

	setFrame(frame: Frame): void {
		this.frame = frame;
		const nav = this.nav();
		const tile = this.selectedTile();
		if (!tile && frame.top.length > 0) {
			const first = frame.tiles[frame.top[0]];
			nav.sel = first.node;
			this.cursor = tileCentre(first);
		} else if (tile) {
			this.cursor = tileCentre(tile);
		}
	}

	selectedTileIndex(): number {
		const f = this.frame;
		if (!f) return -1;
		const sel = this.nav().sel;
		for (const i of f.top) if (f.tiles[i].node === sel) return i;
		return -1;
	}

	selectedTile(): Tile | null {
		const i = this.selectedTileIndex();
		return i >= 0 ? this.frame!.tiles[i] : null;
	}

	/** The node the sidebar and Start menu talk about. */
	target(): NodeId {
		const v = this.view();
		if (v === 'largest') return this.largestRows()[this.nav().list]?.id ?? NO_NODE;
		if (v === 'marked') return this.markedRows()[this.nav().mark]?.id ?? NO_NODE;
		const tile = this.selectedTile();
		if (tile?.small || this.isPlaceholder(this.nav().sel)) return NO_NODE;
		return this.nav().sel;
	}

	isPlaceholder(id: NodeId): boolean {
		return id >= 0 && (this.tree().flags[id] & FLAG_PLACEHOLDER) !== 0;
	}

	selectTile(index: number, cursor?: Cursor): void {
		const f = this.frame;
		if (!f) return;
		const t = f.tiles[index];
		this.nav().sel = t.node;
		this.cursor = cursor ?? tileCentre(t);
	}

	tapTile(index: number, at: Cursor): void {
		if (index < 0) return;
		if (index === this.selectedTileIndex()) this.enterSelected();
		else this.selectTile(index, at);
	}

	enterSelected(): void {
		const tile = this.selectedTile();
		if (!tile) return;
		if (this.isPlaceholder(tile.node)) return;
		if (tile.small) {
			this.say(`${formatCount(tile.small.count, 'file', 'files')} too small to draw at this size.`);
			return;
		}
		this.enter(tile.node, tile);
	}

	enter(id: NodeId, from?: { x: number; y: number; w: number; h: number }): void {
		const tree = this.tree();
		if (!tree.isDir[id] || tree.children[id].length === 0 || this.data.sizes.value[id] <= 0) {
			this.openOverlay({ kind: 'details', target: id });
			return;
		}
		const nav = this.nav();
		nav.root = id;
		nav.sel = NO_NODE;
		this.zoom = from && this.isMotionOn ? { ...from, at: performance.now() } : null;
	}

	up(): void {
		const nav = this.nav();
		if (nav.root === this.data.root) return;
		const tree = this.tree();
		nav.sel = nav.root;
		nav.root = tree.parent[nav.root];
		this.zoom = null;
	}

	goTo(id: NodeId): void {
		const tree = this.tree();
		const nav = this.nav();
		nav.root = tree.isDir[id] && tree.children[id].length > 0 ? id : tree.parent[id];
		nav.sel = tree.isDir[id] ? NO_NODE : id;
		this.views[this.tab] = 'map';
		this.zoom = null;
	}

	crumbs(): NodeId[] {
		const chain = this.tree().ancestors(this.nav().root);
		return chain.slice(Math.max(0, chain.indexOf(this.data.root)));
	}

	// Lists

	largestRows(): ListRow[] {
		const key = `largest:${this.nav().root}`;
		const hit = this.memo.get(key) as ListRow[] | undefined;
		if (hit) return hit;
		const d = this.data;
		const tree = d.tree;
		const root = this.nav().root;
		const rows: ListRow[] = [];
		if (d.tab === 'library' && d.libKind) {
			const kind = d.libKind;
			tree.walk(root, (id) => {
				if (kind[id] === 'title') {
					rows.push({ id, size: d.sizes.value[id] });
					return false;
				}
				if (kind[id] === 'clone' || kind[id] === 'unassigned') {
					if (id !== root && !tree.isDir[id]) rows.push({ id, size: d.sizes.value[id] });
				}
			});
		} else {
			tree.walk(root, (id) => {
				if (id === root || tree.flags[id] & (FLAG_PLACEHOLDER | FLAG_VIRTUAL)) return;
				if (d.sizes.value[id] > 0) rows.push({ id, size: d.sizes.value[id] });
			});
		}
		rows.sort((a, b) => b.size - a.size);
		const top = rows.slice(0, 300);
		this.memo.set(key, top);
		return top;
	}

	markedRows(): ListRow[] {
		const d = this.data;
		return [...this.marks[this.tab]]
			.map((id) => ({ id, size: d.live.value[id] }))
			.sort((a, b) => b.size - a.size);
	}

	legendRows(): LegendRow[] {
		const key = `legend:${[...this.expanded].join(',')}`;
		const hit = this.memo.get(key) as LegendRow[] | undefined;
		if (hit) return hit;
		const d = this.data;
		const subSizes = new Map<string, number>();
		if (this.expanded.size > 0) {
			d.tree.walk(d.root, (id) => {
				if (d.tree.isDir[id]) return;
				const k = `${d.cls.cat[id]}.${d.cls.sub[id]}`;
				subSizes.set(k, (subSizes.get(k) ?? 0) + d.live.value[id]);
			});
		}
		const rows: LegendRow[] = [];
		for (let c = 0; c < CATEGORY_COUNT; c++) {
			if (!this.categoryOn[c]) continue;
			const size = d.live.cats[d.root * CATEGORY_COUNT + c];
			rows.push({ cat: c, sub: -1, size });
			if (!this.expanded.has(c)) continue;
			CATEGORIES[c].subtypes.forEach((_, s) => {
				const ss = subSizes.get(`${c}.${s}`) ?? 0;
				if (ss > 0) rows.push({ cat: c, sub: s, size: ss });
			});
		}
		this.memo.set(key, rows);
		return rows;
	}

	// Overlays and messages

	openOverlay(o: Overlay): void {
		this.overlays.push(o);
	}

	closeOverlay(): void {
		this.overlays.pop();
		this.cancelHold();
	}

	topOverlay(): Overlay | undefined {
		return this.overlays[this.overlays.length - 1];
	}

	say(message: string): void {
		this.toast = message;
		clearTimeout(this.toastTimer);
		this.toastTimer = setTimeout(() => (this.toast = null), 3200);
	}

	label(cat: number, sub: number): string {
		return categoryLabel(this.categoryNames, cat, sub);
	}

	note(id: NodeId) {
		return protectionNote(this.tree(), this.data.cls, id, this.categoryNames, (n) => {
			const src = this.source(n);
			return src >= 0 ? this.model.tree.path(src) : this.tree().path(n);
		});
	}

	// Marking and deleting

	private canDelete(id: NodeId): boolean {
		return this.data.cls.prot[id] <= PROTECTION_RANK.caution && !this.isFreed(id);
	}

	toggleMark(id: NodeId): void {
		if (id === NO_NODE) {
			this.say('Go into the folder to mark small files one by one.');
			return;
		}
		const tree = this.tree();
		const marks = this.marks[this.tab];
		if (marks.has(id)) {
			marks.delete(id);
			return;
		}
		if (this.isFreed(id)) return;
		const prot = this.data.cls.prot[id];
		if (prot === PROTECTION_RANK.never) {
			this.openOverlay({ kind: 'lock', target: id });
			return;
		}
		if (prot === PROTECTION_RANK.managed) return this.routeManaged(id);
		for (const m of marks) {
			if (tree.isAncestor(m, id)) {
				this.say('Its folder is already marked.');
				return;
			}
		}
		for (const m of [...marks]) if (tree.isAncestor(id, m)) marks.delete(m);
		marks.add(id);
	}

	private routeManaged(id: NodeId): void {
		const key = this.titleFor(id);
		if (key) this.openUninstall(key);
		else this.openOverlay({ kind: 'lock', target: id });
	}

	/** Marks every deletable item of a type in the current folder, folding whole folders into one mark. */
	markType(h: Highlight): void {
		const d = this.data;
		const tree = d.tree;
		const root = this.nav().root;
		const n = tree.length;
		const all = new Uint8Array(n).fill(1);
		const any = new Uint8Array(n);
		for (let id = n - 1; id >= 0; id--) {
			if (!tree.isDir[id]) {
				const ok = d.live.value[id] > 0 && this.matchesType(d.cls, id, h);
				all[id] = ok ? 1 : d.live.value[id] > 0 ? 0 : 1;
				any[id] = ok ? 1 : 0;
			}
			const p = tree.parent[id];
			if (p >= 0) {
				all[p] &= all[id];
				any[p] |= any[id];
			}
		}
		const picked: NodeId[] = [];
		tree.walk(root, (id) => {
			if (!any[id]) return false;
			if (id !== root && all[id] && this.canDelete(id)) {
				picked.push(id);
				return false;
			}
		});
		const marks = this.marks[this.tab];
		for (const id of picked) {
			for (const m of [...marks]) if (tree.isAncestor(id, m)) marks.delete(m);
			if (![...marks].some((m) => tree.isAncestor(m, id))) marks.add(id);
		}
		this.say(
			picked.length > 0
				? `Marked ${formatCount(picked.length, 'item', 'items')} of ${this.label(h.cat, h.sub)}.`
				: `Nothing of ${this.label(h.cat, h.sub)} here can be deleted.`
		);
	}

	openDelete(extra: NodeId = NO_NODE): void {
		const ids = new Set(this.marks[this.tab]);
		if (extra !== NO_NODE) {
			if (!this.canDelete(extra)) return this.toggleMark(extra);
			ids.add(extra);
		}
		if (ids.size === 0) {
			this.say('Mark something with □ first.');
			return;
		}
		this.openOverlay({ kind: 'confirm', ids: [...ids] });
	}

	private finishDelete(ids: NodeId[]): void {
		const tree = this.tree();
		const srcIds: NodeId[] = [];
		for (const id of ids) {
			tree.walk(id, (n) => {
				const src = this.source(n);
				if (src < 0) return;
				srcIds.push(src);
				return false;
			});
		}
		const freed = this.model.free(srcIds);
		this.marks.folders.clear();
		this.marks.library.clear();
		this.overlays = [];
		this.refresh();
		this.say(`Freed ${formatSize(freed)}. The space shows hatched until the next rescan.`);
	}

	// Uninstall

	/** Title that Uninstall would remove for this node, if it is an installed app. */
	titleFor(id: NodeId): string | null {
		if (id === NO_NODE) return null;
		const d = this.data;
		const key = d.libTitle
			? d.libTitle[id]
			: this.model.cls.part[id] === 'base'
				? this.model.cls.owner[id]
				: null;
		if (!key) return null;
		return this.model.titles.get(key)?.hasApp ? key : null;
	}

	openUninstall(key: string): void {
		const m = this.model;
		const tree = m.tree;
		const cls = m.cls;
		const title = m.titles.get(key);
		if (!title) return;
		const groups = new Map<string, UninstallRow>();
		const sizes = computeSizes(tree, {
			metric: this.metric,
			cat: cls.cat,
			include: (id) => m.deleted[id] === 0 && m.freed[id] === 0
		});
		for (let id = 0; id < tree.length; id++) {
			if (cls.owner[id] !== key || m.deleted[id] || m.freed[id]) continue;
			const p = tree.parent[id];
			if (p >= 0 && cls.owner[p] === key) continue;
			const part = cls.part[id] ?? 'data';
			const path = tree.path(id);
			const isMod = part === 'mod';
			const label = isMod
				? path.includes('reAddcont')
					? 'reAddcont'
					: 'rePatch'
				: PART_LABEL[part];
			const groupKey = part === 'data' ? `data:${path}` : label;
			const row = groups.get(groupKey) ?? {
				label,
				detail: path,
				size: 0,
				ids: [],
				isChecked: part !== 'saves' && (part !== 'data' || cls.confidence[id] >= 0.99),
				isLocked: part === 'base',
				confidence: part === 'data' ? cls.confidence[id] : null
			};
			if (row.ids.length > 0) row.detail = `${row.ids.length + 1} folders`;
			row.ids.push(id);
			row.size += sizes.value[id];
			groups.set(groupKey, row);
		}
		const order = ['Base app', 'Update', 'DLC', 'rePatch', 'reAddcont', 'Data folder', 'Saves'];
		const rows = [...groups.values()].sort(
			(a, b) => order.indexOf(a.label) - order.indexOf(b.label)
		);
		this.openOverlay({
			kind: 'uninstall',
			titleKey: key,
			name: title.name,
			rows,
			index: rows.length
		});
	}

	private finishUninstall(o: Extract<Overlay, { kind: 'uninstall' }>): void {
		const ids = o.rows.filter((r) => r.isChecked).flatMap((r) => r.ids);
		const freed = this.model.free(ids);
		const left = o.rows.filter((r) => !r.isChecked);
		const title = this.model.titles.get(o.titleKey);
		const licence = this.model.devices
			.map((d) => `${d.device}:license/app/${title?.titleId}`)
			.filter((p) => this.findPath(p) !== NO_NODE);
		const lines = [`Freed ${formatSize(freed)}.`];
		if (left.length === 0 && licence.length === 0) lines.push('Nothing of it is left on the card.');
		else {
			lines.push('Still on the card:');
			for (const r of left) lines.push(`${r.label}, ${r.detail}, ${formatSize(r.size)}`);
			for (const p of licence) lines.push(`Licence, ${p}. Kept so a reinstall still launches.`);
		}
		this.marks.folders.clear();
		this.marks.library.clear();
		this.overlays = [{ kind: 'report', title: `Uninstalled ${o.name}`, lines }];
		this.refresh();
	}

	private findPath(path: string): NodeId {
		const tree = this.model.tree;
		for (let id = 0; id < tree.length; id++)
			if (tree.path(id) === path && !this.model.deleted[id]) return id;
		return NO_NODE;
	}

	// Hold to confirm

	startHold(): void {
		if (this.holdFrame) return;
		this.holdStart = performance.now();
		const tick = () => {
			this.hold = Math.min(1, (performance.now() - this.holdStart) / this.holdMs);
			if (this.hold >= 1) {
				this.holdFrame = 0;
				this.hold = 0;
				this.confirmHeld();
				return;
			}
			this.holdFrame = requestAnimationFrame(tick);
		};
		this.holdFrame = requestAnimationFrame(tick);
	}

	cancelHold(): void {
		cancelAnimationFrame(this.holdFrame);
		this.holdFrame = 0;
		this.hold = 0;
	}

	private confirmHeld(): void {
		const o = this.topOverlay();
		if (o?.kind === 'confirm') this.finishDelete(o.ids);
		else if (o?.kind === 'uninstall') this.finishUninstall(o);
	}

	// Scan

	rescan(): void {
		if (this.scanState) return;
		this.overlays = [];
		this.model.dropFreed();
		this.marks.folders.clear();
		this.marks.library.clear();
		const devices = this.device === 'all' ? this.model.devices.map((d) => d.device) : [this.device];
		const order = devices.flatMap((d) => this.model.scanOrder(d));
		const revealed = new Uint8Array(this.model.tree.length).fill(1);
		for (const id of order) revealed[id] = 0;
		this.model.revealed = revealed;
		this.scanState = { devices, order, done: 0, bytes: new Map() };
		this.scanProgress = 0;
		if (this.tab !== 'folders') this.tab = 'folders';
		const perTick = Math.max(1, Math.ceil(order.length / 22));
		this.scanTimer = setInterval(() => this.scanTick(perTick), 250);
		this.refresh();
	}

	private scanTick(perTick: number): void {
		const s = this.scanState;
		const m = this.model;
		if (!s || !m.revealed) return;
		const end = Math.min(s.order.length, s.done + perTick);
		for (let i = s.done; i < end; i++) {
			const id = s.order[i];
			m.revealed[id] = 1;
			const dev = m.tree.device[id];
			s.bytes.set(dev, (s.bytes.get(dev) ?? 0) + fileSize(m.tree.bytes[id], 'disk'));
		}
		s.done = end;
		this.scanProgress = s.order.length === 0 ? 1 : end / s.order.length;
		if (end >= s.order.length) {
			clearInterval(this.scanTimer);
			const now = new Date().toISOString();
			for (const d of s.devices) {
				const info = m.device(d);
				if (info) info.scannedAt = now;
			}
			m.revealed = null;
			this.scanState = null;
			this.scanProgress = null;
			this.reclassify();
			this.say('Scan finished.');
		}
		this.refresh();
	}

	// Menus

	menuItems(o: Extract<Overlay, { kind: 'menu' }>): { context: MenuItem[]; global: MenuItem[] } {
		const context: MenuItem[] = [];
		const id = o.target;
		const marks = this.marks[this.tab];
		if (id !== NO_NODE) {
			const prot = this.data.cls.prot[id];
			const isMarked = marks.has(id);
			const freed = this.isFreed(id);
			const note = this.note(id);
			context.push({ id: 'details', label: 'Details' });
			const titleKey = this.titleFor(id);
			const locked = prot === PROTECTION_RANK.never && !titleKey;
			context.push({
				id: 'mark',
				label: isMarked ? 'Unmark' : 'Mark for deletion',
				isDisabled: freed || locked || (prot === PROTECTION_RANK.managed && !titleKey)
			});
			if (titleKey) context.push({ id: 'uninstall', label: 'Uninstall…' });
			else
				context.push({
					id: 'delete',
					label: marks.size > 0 && !isMarked ? `Delete ${marks.size + 1} items…` : 'Delete…',
					isDisabled: freed || prot >= PROTECTION_RANK.managed,
					note: prot >= PROTECTION_RANK.managed ? noteSentence(note) : undefined
				});
			context.push({
				id: 'reclassify',
				label: 'Reclassify as…',
				isDisabled: !!(this.tree().flags[id] & FLAG_VIRTUAL)
			});
		} else if (marks.size > 0) {
			context.push({
				id: 'delete',
				label: `Delete ${formatCount(marks.size, 'marked item', 'marked items')}…`
			});
		}
		if (this.showOnly) context.push({ id: 'showall', label: 'Show all types' });
		else {
			const h = this.highlight ?? (id !== NO_NODE ? { cat: this.data.cls.cat[id], sub: -1 } : null);
			if (h) context.push({ id: 'showonly', label: `Show only ${this.label(h.cat, h.sub)}` });
		}
		const global: MenuItem[] = [
			{ id: 'device', label: 'Device' },
			{ id: 'rescan', label: 'Rescan', isDisabled: this.scanProgress !== null },
			{ id: 'export', label: 'Export report' },
			{ id: 'settings', label: 'Settings' }
		];
		return { context, global };
	}

	deviceChoices(): string[] {
		return [...this.model.devices.map((d) => d.device), 'all'];
	}

	openMenu(target = this.target()): void {
		if (this.topOverlay()?.kind === 'menu') {
			this.closeOverlay();
			return;
		}
		const choices = this.deviceChoices();
		this.openOverlay({ kind: 'menu', index: 0, target, device: choices.indexOf(this.device) });
	}

	runMenu(itemId: string): void {
		const o = this.topOverlay();
		if (o?.kind !== 'menu') return;
		const all = this.menuItems(o);
		const item = [...all.context, ...all.global].find((i) => i.id === itemId);
		if (!item || item.isDisabled) return;
		const id = o.target;
		switch (itemId) {
			case 'details':
				this.closeOverlay();
				this.openOverlay({ kind: 'details', target: id });
				break;
			case 'mark':
				this.closeOverlay();
				this.toggleMark(id);
				break;
			case 'delete':
				this.closeOverlay();
				this.openDelete(id);
				break;
			case 'uninstall':
				this.closeOverlay();
				this.openUninstall(this.titleFor(id)!);
				break;
			case 'reclassify':
				this.openOverlay({ kind: 'reclassify', index: 0, target: id });
				break;
			case 'showonly': {
				const h = this.highlight ?? { cat: this.data.cls.cat[id], sub: -1 };
				this.highlight = h;
				this.showOnly = h;
				this.closeOverlay();
				this.resetRoots();
				break;
			}
			case 'showall':
				this.showOnly = null;
				this.closeOverlay();
				this.resetRoots();
				break;
			case 'device':
				this.setDevice(this.deviceChoices()[o.device]);
				this.closeOverlay();
				break;
			case 'rescan':
				this.rescan();
				break;
			case 'export': {
				this.closeOverlay();
				const date = new Date().toISOString().slice(0, 10);
				this.say(`Saved ux0:data/VitDirStat/reports/${date}.md and ${date}.csv.`);
				break;
			}
			case 'settings':
				this.overlays = [{ kind: 'settings', index: 1, editing: null }];
				break;
		}
	}

	reclassifyOptions(): { cat: number; sub: number }[] {
		const out: { cat: number; sub: number }[] = [];
		CATEGORIES.forEach((c, ci) => {
			if (!this.categoryOn[ci]) return;
			out.push({ cat: ci, sub: -1 });
			c.subtypes.forEach((_, si) => out.push({ cat: ci, sub: si }));
		});
		return out;
	}

	applyReclassify(target: NodeId, choice: { cat: number; sub: number }): void {
		const src = this.source(target);
		if (src < 0) return;
		const c = CATEGORIES[choice.cat];
		this.overrides.set(this.model.tree.path(src), {
			category: c.id,
			subtype: choice.sub >= 0 ? c.subtypes[choice.sub].id : undefined
		});
		this.overlays = [];
		this.reclassify();
		this.refresh();
		this.say(`${this.model.tree.name[src]} now counts as ${this.label(choice.cat, choice.sub)}.`);
	}

	// Settings

	settingRows(): SettingRow[] {
		const rows: SettingRow[] = [
			{ key: 'h-display', kind: 'heading', label: 'Display and behaviour', value: '' },
			{
				key: 'theme',
				kind: 'choice',
				label: 'Theme',
				value: this.theme === 'dark' ? 'Dark' : 'Light'
			},
			{
				key: 'metric',
				kind: 'choice',
				label: 'Sizes',
				value: this.metric === 'disk' ? 'Space on disk' : 'Logical bytes'
			},
			{ key: 'motion', kind: 'choice', label: 'Motion', value: this.isMotionOn ? 'On' : 'Off' },
			{
				key: 'hold',
				kind: 'choice',
				label: 'Hold to confirm',
				value: `${(this.holdMs / 1000).toFixed(1)} s`
			},
			{ key: 'h-categories', kind: 'heading', label: 'Categories', value: '' }
		];
		CATEGORIES.forEach((c, ci) =>
			rows.push({
				key: `cat:${c.id}`,
				kind: 'category',
				label: this.categoryNames[ci],
				value: this.categoryOn[ci] ? 'On' : 'Off',
				isOn: this.categoryOn[ci],
				isLocked: c.id === 'other',
				cat: ci
			})
		);
		rows.push({ key: 'h-rules', kind: 'heading', label: 'Built-in rules', value: '' });
		for (const r of DEFAULT_RULES) {
			const isNever = r.protection === 'never';
			rows.push({
				key: `rule:${r.id}`,
				kind: 'rule',
				label: r.name,
				value: isNever ? 'Always on' : this.ruleOff.has(r.id) ? 'Off' : 'On',
				isOn: isNever || !this.ruleOff.has(r.id),
				isLocked: isNever
			});
		}
		return rows;
	}

	changeSetting(row: SettingRow, dir: 1 | -1 | 0): void {
		switch (row.key) {
			case 'theme':
				this.theme = this.theme === 'dark' ? 'light' : 'dark';
				return;
			case 'metric':
				this.metric = this.metric === 'disk' ? 'logical' : 'disk';
				this.refresh();
				return;
			case 'motion':
				this.isMotionOn = !this.isMotionOn;
				return;
			case 'hold': {
				const i = HOLD_STEPS.indexOf(this.holdMs);
				const next =
					dir === 0
						? (i + 1) % HOLD_STEPS.length
						: Math.min(HOLD_STEPS.length - 1, Math.max(0, i + dir));
				this.holdMs = HOLD_STEPS[next];
				return;
			}
		}
		if (row.isLocked) return;
		if (row.kind === 'category' && row.cat !== undefined) {
			this.categoryOn[row.cat] = !this.categoryOn[row.cat];
			if (this.highlight?.cat === row.cat) this.highlight = null;
			if (this.showOnly?.cat === row.cat) this.showOnly = null;
		} else if (row.kind === 'rule') {
			const id = row.key.slice(5);
			if (this.ruleOff.has(id)) this.ruleOff.delete(id);
			else this.ruleOff.add(id);
		} else return;
		this.reclassify();
		this.refresh();
	}

	renameCategory(cat: number, name: string): void {
		const trimmed = name.trim();
		this.categoryNames[cat] = trimmed || CATEGORIES[cat].name;
	}

	// Navigation state

	setTab(tab: Tab): void {
		if (this.tab === tab) return;
		this.tab = tab;
		this.zoom = null;
		this.frame = null;
		this.refresh();
	}

	setDevice(device: string): void {
		if (this.device === device) return;
		this.device = device;
		this.zoom = null;
		this.frame = null;
		this.refresh();
	}

	private resetRoots(): void {
		this.zoom = null;
		this.navs = {};
		this.refresh();
	}

	cycleView(): void {
		const v = this.view();
		this.views[this.tab] = VIEWS[(VIEWS.indexOf(v) + 1) % VIEWS.length];
	}

	clearHighlight(): void {
		this.highlight = null;
		if (this.showOnly) {
			this.showOnly = null;
			this.resetRoots();
		}
	}

	solo(row: Highlight): void {
		const h = this.highlight;
		if (h && h.cat === row.cat && h.sub === row.sub) return this.clearHighlight();
		this.highlight = { cat: row.cat, sub: row.sub };
		if (this.showOnly) {
			this.showOnly = { ...this.highlight };
			this.resetRoots();
		}
	}

	isDimmed(id: NodeId): boolean {
		const h = this.highlight;
		if (!h) return false;
		const d = this.data;
		if (d.tree.isDir[id]) return d.live.cats[id * CATEGORY_COUNT + h.cat] <= 0;
		return !this.matchesType(d.cls, id, h);
	}

	// Input

	press(btn: Button): void {
		const o = this.topOverlay();
		if (o) return this.pressOverlay(o, btn);
		switch (btn) {
			case 'triangle':
				return this.cycleView();
			case 'l':
				return this.setTab('folders');
			case 'r':
				return this.setTab('library');
			case 'select':
				this.focus = this.focus === 'main' ? 'sidebar' : 'main';
				return;
			case 'start':
				return this.openMenu();
		}
		if (this.focus === 'sidebar') return this.pressSidebar(btn);
		const v = this.view();
		if (v === 'map') return this.pressMap(btn);
		return this.pressList(btn, v);
	}

	release(btn: Button): void {
		if (btn === 'cross') this.cancelHold();
	}

	private pressMap(btn: Button): void {
		switch (btn) {
			case 'up':
			case 'down':
			case 'left':
			case 'right': {
				const f = this.frame;
				const from = this.selectedTileIndex();
				if (!f || from < 0) return;
				const next = moveCursor(f, from, this.cursor, btn as Direction);
				if (next) {
					this.nav().sel = f.tiles[next.index].node;
					this.cursor = next.cursor;
				}
				return;
			}
			case 'cross':
				return this.enterSelected();
			case 'circle':
				return this.up();
			case 'square': {
				const tile = this.selectedTile();
				if (!tile || this.isPlaceholder(tile.node)) return;
				return this.toggleMark(tile.small ? NO_NODE : tile.node);
			}
		}
	}

	private pressList(btn: Button, v: View): void {
		const nav = this.nav();
		const rows = v === 'largest' ? this.largestRows() : this.markedRows();
		const count = v === 'marked' && rows.length > 0 ? rows.length + 1 : rows.length;
		const index = v === 'largest' ? nav.list : nav.mark;
		const set = (i: number) => {
			const clamped = Math.max(0, Math.min(count - 1, i));
			if (v === 'largest') nav.list = clamped;
			else nav.mark = clamped;
		};
		switch (btn) {
			case 'up':
				return set(index - 1);
			case 'down':
				return set(index + 1);
			case 'left':
				return set(index - 8);
			case 'right':
				return set(index + 8);
			case 'cross':
				if (v === 'marked' && index === rows.length) return this.openDelete();
				if (rows[index]) this.openRow(rows[index].id);
				return;
			case 'circle':
				if (v === 'largest') return this.up();
				this.views[this.tab] = 'map';
				return;
			case 'square':
				if (rows[index]) this.toggleMark(rows[index].id);
				if (v === 'marked') set(index);
				return;
		}
	}

	openRow(id: NodeId): void {
		const tree = this.tree();
		if (tree.isDir[id] && tree.children[id].length > 0) this.goTo(id);
		else this.openOverlay({ kind: 'details', target: id });
	}

	private pressSidebar(btn: Button): void {
		const rows = this.legendRows();
		const row = rows[this.legendIndex];
		switch (btn) {
			case 'up':
				this.legendIndex = Math.max(0, this.legendIndex - 1);
				return;
			case 'down':
				this.legendIndex = Math.min(rows.length - 1, this.legendIndex + 1);
				return;
			case 'right':
				if (row && row.sub < 0) this.expanded.add(row.cat);
				this.memo.clear();
				return;
			case 'left':
				if (!row) return;
				this.expanded.delete(row.cat);
				this.memo.clear();
				this.legendIndex = this.legendRows().findIndex((r) => r.cat === row.cat && r.sub < 0);
				return;
			case 'cross':
				if (row) this.solo(row);
				return;
			case 'circle':
				this.clearHighlight();
				this.focus = 'main';
				return;
			case 'square':
				if (row) this.markType(row);
				return;
		}
	}

	toggleExpanded(cat: number): void {
		if (this.expanded.has(cat)) this.expanded.delete(cat);
		else this.expanded.add(cat);
		this.memo.clear();
	}

	private pressOverlay(o: Overlay, btn: Button): void {
		if (btn === 'start' && o.kind === 'menu') return this.closeOverlay();
		switch (o.kind) {
			case 'menu': {
				const { context, global } = this.menuItems(o);
				const items = [...context, ...global];
				if (btn === 'up') o.index = (o.index - 1 + items.length) % items.length;
				else if (btn === 'down') o.index = (o.index + 1) % items.length;
				else if ((btn === 'left' || btn === 'right') && items[o.index]?.id === 'device') {
					const n = this.deviceChoices().length;
					o.device = (o.device + (btn === 'left' ? -1 : 1) + n) % n;
				} else if (btn === 'cross' && items[o.index]) this.runMenu(items[o.index].id);
				else if (btn === 'circle') this.closeOverlay();
				return;
			}
			case 'reclassify': {
				const opts = this.reclassifyOptions();
				if (btn === 'up') o.index = Math.max(0, o.index - 1);
				else if (btn === 'down') o.index = Math.min(opts.length - 1, o.index + 1);
				else if (btn === 'cross') this.applyReclassify(o.target, opts[o.index]);
				else if (btn === 'circle') this.closeOverlay();
				return;
			}
			case 'details':
			case 'lock':
			case 'report':
				if (btn === 'cross' || btn === 'circle') this.closeOverlay();
				return;
			case 'confirm':
				if (btn === 'cross') this.startHold();
				else if (btn === 'circle') this.closeOverlay();
				return;
			case 'uninstall': {
				const last = o.rows.length;
				if (btn === 'up') o.index = Math.max(0, o.index - 1);
				else if (btn === 'down') o.index = Math.min(last, o.index + 1);
				else if (btn === 'cross') {
					if (o.index === last) this.startHold();
					else if (!o.rows[o.index].isLocked)
						o.rows[o.index].isChecked = !o.rows[o.index].isChecked;
				} else if (btn === 'circle') this.closeOverlay();
				return;
			}
			case 'settings': {
				if (o.editing !== null) return;
				const rows = this.settingRows();
				const move = (d: number) => {
					let i = o.index;
					do i = Math.max(0, Math.min(rows.length - 1, i + d));
					while (rows[i].kind === 'heading' && i > 0 && i < rows.length - 1);
					if (rows[i].kind !== 'heading') o.index = i;
				};
				const row = rows[o.index];
				if (btn === 'up') move(-1);
				else if (btn === 'down') move(1);
				else if (btn === 'left' || btn === 'right')
					this.changeSetting(row, btn === 'left' ? -1 : 1);
				else if (btn === 'cross') {
					if (row.kind === 'category' && row.cat !== undefined) o.editing = row.cat;
					else this.changeSetting(row, 0);
				} else if (btn === 'circle' || btn === 'start') this.closeOverlay();
				return;
			}
		}
	}
}

export const app = new App();
