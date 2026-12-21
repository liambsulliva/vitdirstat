import { SvelteSet } from 'svelte/reactivity';
import {
	CATEGORIES,
	CATEGORY_COUNT,
	DEFAULT_RULES,
	RULE_NONE,
	dominantCategory,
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
import {
	FAIL_REASON,
	OP_VERB,
	archiveEntries,
	installInfo,
	installSteps,
	isAppFolder,
	isArchive,
	isInstalledFolder,
	isVpk,
	keepBothName,
	makePin,
	nameError,
	paramSfoOf,
	sfoRows,
	stagingPath,
	stem,
	type ConflictChoice,
	type FileOp,
	type InstallInfo,
	type SimOutcome,
	type TailnetState
} from './fileops';
import {
	COMPANION_FILES_MISSING,
	COMPANION_URL,
	DAEMON_BYTES,
	FIRST_VERSION,
	NEXT_VERSION,
	SETUP_FAILED,
	type AskAction,
	type SetupFailure,
	type SetupStage,
	type TailnetAction,
	type TailnetGoal
} from './tailnet';
import { Model } from './model';
import type { Highlight, Theme } from './palette';
import { moveCursor, tileCentre, type Cursor, type Direction, type Frame } from './render';

export type Tab = 'folders' | 'library';
export type View = 'map' | 'largest' | 'marked';
export type SortKey = 'size' | 'name' | 'date';
export const SORT_KEYS: SortKey[] = ['size', 'name', 'date'];
const SORT_LABELS: Record<SortKey, [string, string, string]> = {
	size: ['Size', 'largest first', 'smallest first'],
	name: ['Name', 'A to Z', 'Z to A'],
	date: ['Date', 'newest first', 'oldest first']
};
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
	/** Short value at the right edge, such as the device USB exposes. */
	detail?: string;
	/** Rows with a group get a small heading above the first of them. */
	group?: string;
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

export interface OpFile {
	path: string;
	bytes: number;
}

export interface OpItem {
	/** Node in the Folders tree. */
	src: NodeId;
	/** Name at the destination; Keep both changes it. */
	name: string;
	bytes: number;
	files: OpFile[];
	/** What already has this name at the destination. */
	conflict: NodeId;
	isForcedConflict?: boolean;
	isReplacing?: boolean;
	isDone?: boolean;
}

export interface OpResult {
	name: string;
	detail: string;
	bytes: number;
}

export interface SummarySection {
	heading: string;
	rows: OpResult[];
}

/** Where a modal flow stands: select and confirm, its in-modal progress, or why it failed. */
export type ModalStage =
	{ state: 'confirm' } | { state: 'running' } | { state: 'failed'; reason: string };

export interface Job {
	op: FileOp;
	title: string;
	dest: string;
	destDevice: string;
	items: OpItem[];
	item: number;
	file: number;
	/** Cost already spent on the current file. */
	fileDone: number;
	/** Files reached across all items, to place the simulated failure. */
	cursor: number;
	failAt: number;
	doneBytes: number;
	totalBytes: number;
	doneFiles: number;
	totalFiles: number;
	/** Cost per 100 ms tick: bytes, or files when deleting. */
	rate: number;
	startedAt: number;
	forAll: ConflictChoice | null;
	isResolved: boolean;
	isCancelled: boolean;
	isRecovery: boolean;
	/** Runs inside the modal that started it, which closes with a toast when it ends. */
	isModal: boolean;
	install: InstallInfo | null;
	done: OpResult[];
	failed: OpResult[];
	skipped: OpResult[];
}

export interface Recovery {
	items: OpItem[];
	dest: string;
	destDevice: string;
}

export interface FtpClient {
	address: string;
	software: string;
	at: number;
}

export interface FtpTransfer {
	id: number;
	path: string;
	isUpload: boolean;
	bytes: number;
	done: number;
}

export interface FtpSession {
	via: 'lan' | 'tailnet';
	pin: string | null;
	address: string;
	clients: FtpClient[];
	transfers: FtpTransfer[];
	startedAt: number;
}

export type UsbFailure = 'none' | 'module' | 'unmount' | 'handshake';

export interface UsbStep {
	text: string;
	state: 'running' | 'done' | 'failed';
	reason?: string;
}

export interface UsbSession {
	device: string;
	steps: UsbStep[];
	state: 'starting' | 'connected' | 'failed';
}

export type DestOp = 'copy' | 'move' | 'extract';

export type Overlay =
	| { kind: 'menu'; index: number; target: NodeId; device: number }
	| { kind: 'reclassify'; index: number; target: NodeId }
	| { kind: 'details'; target: NodeId }
	| { kind: 'lock'; target: NodeId }
	| { kind: 'confirm'; ids: NodeId[] }
	| {
			kind: 'uninstall';
			titleKey: string;
			name: string;
			rows: UninstallRow[];
			index: number;
			stage: ModalStage;
			/** How far the promoter has got, 0 to 1, while running. */
			share: number;
	  }
	| { kind: 'settings'; index: number; editing: number | null }
	| { kind: 'report'; title: string; lines: string[] }
	| {
			kind: 'dest';
			op: DestOp;
			ids: NodeId[];
			device: string;
			folder: NodeId;
			newFolder: string | null;
			index: number;
	  }
	| {
			kind: 'name';
			mode: 'rename' | 'folder' | 'pick';
			target: NodeId;
			value: string;
			index: number;
			isKeyboardOpen: boolean;
	  }
	| { kind: 'extract'; target: NodeId; stage: ModalStage; choice: 'both' | 'replace' }
	| { kind: 'install'; target: NodeId; info: InstallInfo; stage: ModalStage }
	| { kind: 'sfo'; path: string; name: string; rows: [string, string][]; index: number }
	| { kind: 'progress' }
	| { kind: 'conflict'; index: number; isForAll: boolean }
	| {
			kind: 'summary';
			title: string;
			lead: string;
			sections: SummarySection[];
			recovery: Recovery | null;
			index: number;
	  }
	| { kind: 'expert'; index: number }
	| { kind: 'ftp'; via: 'lan' | 'tailnet' }
	| { kind: 'ftpstop' }
	| { kind: 'tailnet'; stage: SetupStage; goal: TailnetGoal }
	| { kind: 'tailnetmanage'; index: number }
	| { kind: 'ask'; action: AskAction; title: string; note?: string; verb: string; dismiss?: string }
	| { kind: 'link'; title: string; url: string; canRestart: boolean }
	| { kind: 'usb' }
	| { kind: 'usbstop' };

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
	hint?: string;
}

const VIEWS: View[] = ['map', 'largest', 'marked'];
const HOLD_STEPS = [1000, 1500, 2000, 3000];
const FTP_PORTS = [2121, 2122, 1337, 21];
//* the rows a list shows, as the app works out VISIBLE_ROWS: 544 px less the header, footer and list bar, in 48 px rows
const LIST_PAGE_ROWS = Math.floor((544 - 48 - 40 - 40) / 48);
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
	sortKey = $state<SortKey>('size');
	isSortReversed = $state(false);
	isMotionOn = $state(true);
	holdMs = $state(1500);
	isExpertMode = $state(false);
	ftpPort = $state(2121);
	isFtpOpen = $state(false);
	usbDevice = $state('ux0');
	/** Mockup-only switches for states the Vita reports, set from below the frame. */
	sim = $state({
		isWifiOn: true,
		isPstv: false,
		tailnet: 'none' as TailnetState,
		isFirmwareSupported: true,
		isCompanionRunning: true,
		hasCompanionFiles: true,
		isDaemonTooNew: false,
		hasCompanionBooted: true,
		setupFailure: 'none' as SetupFailure,
		outcome: 'normal' as SimOutcome,
		usbFailure: 'none' as UsbFailure
	});
	job = $state<Job | null>(null);
	ftp = $state<FtpSession | null>(null);
	daemonVersion = $state<string | null>(null);
	latestVersion = $state(FIRST_VERSION);
	isSignedIn = $state(false);
	isRestarting = $state(false);
	isCompanionShared = $state(false);
	isCompanionSetupPending = $state(false); // a file on the card in the app, so it survives the restart
	readonly signInUrl = 'https://login.tailscale.com/a/1a2b3c4d5e6f';
	usb = $state<UsbSession | null>(null);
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
	private jobTimer: ReturnType<typeof setInterval> | undefined;
	private setupTimer: ReturnType<typeof setTimeout> | undefined;
	private ftpTimer: ReturnType<typeof setInterval> | undefined;
	private usbTimer: ReturnType<typeof setTimeout> | undefined;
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
		const top = this.sortRows(rows.slice(0, 300));
		this.memo.set(key, top);
		return top;
	}

	markedRows(): ListRow[] {
		const d = this.data;
		return this.sortRows([...this.marks[this.tab]].map((id) => ({ id, size: d.live.value[id] })));
	}

	/** Orders list rows by the chosen sort, breaking ties by name. */
	private sortRows(rows: ListRow[]): ListRow[] {
		const tree = this.tree();
		const byName = (a: ListRow, b: ListRow) =>
			tree.name[a.id].localeCompare(tree.name[b.id], 'en', { sensitivity: 'base' });
		const key = this.sortKey;
		const flip = this.isSortReversed ? -1 : 1;
		return rows.sort((a, b) => {
			let order = 0;
			if (key === 'size') order = b.size - a.size;
			else if (key === 'date') order = this.modified(b.id) - this.modified(a.id);
			else order = byName(a, b);
			return order * flip || byName(a, b);
		});
	}

	/**
	 * When a row was last modified, in ms since the epoch. The sample data has no folder
	 * dates, so a folder takes its newest entry's, which is what adding a file does on FAT.
	 */
	modified(id: NodeId): number {
		const memoKey = `mtime:${this.tab}:${this.device}`;
		let cache = this.memo.get(memoKey) as Map<NodeId, number> | undefined;
		if (!cache) this.memo.set(memoKey, (cache = new Map()));
		const hit = cache.get(id);
		if (hit !== undefined) return hit;
		const tree = this.tree();
		const src = this.source(id);
		const own = src >= 0 ? this.model.tree.mtime[src] : tree.mtime[id];
		const time = own
			? Date.parse(own)
			: Math.max(0, ...tree.children[id].map((c) => this.modified(c)));
		cache.set(id, time);
		return time;
	}

	/** The sort as the list header and the Start menu name it, such as "Name, A to Z". */
	sortLabel(): { key: string; order: string } {
		const [key, first, reversed] = SORT_LABELS[this.sortKey];
		return { key, order: this.isSortReversed ? reversed : first };
	}

	/** In a list, L steps to the next sort and R reverses the order. */
	private pressSort(btn: 'l' | 'r'): void {
		if (btn === 'r') return this.setSort(this.sortKey, !this.isSortReversed);
		const i = SORT_KEYS.indexOf(this.sortKey);
		this.setSort(SORT_KEYS[(i + 1) % SORT_KEYS.length], false);
	}

	/** Changes the sort and keeps the selected row on the same item. */
	setSort(key: SortKey, isReversed: boolean): void {
		const nav = this.nav();
		const v = this.view();
		const picked =
			v === 'largest'
				? this.largestRows()[nav.list]?.id
				: v === 'marked'
					? this.markedRows()[nav.mark]?.id
					: undefined;
		this.sortKey = key;
		this.isSortReversed = isReversed;
		for (const k of [...this.memo.keys()]) if (k.startsWith('largest:')) this.memo.delete(k);
		this.version++;
		if (picked === undefined) return;
		if (v === 'largest') nav.list = this.largestRows().findIndex((r) => r.id === picked);
		else nav.mark = this.markedRows().findIndex((r) => r.id === picked);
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
		if (this.overlays.pop()?.kind === 'tailnet') this.leaveSetup();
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

	/** A node's category as the sidebar shows it: folders no rule claims read "Mixed, mostly …". */
	categoryOf(id: NodeId): string {
		const d = this.data;
		if (d.tree.isDir[id] && d.cls.rule[id] === RULE_NONE && d.libKind === null)
			return `Mixed, mostly ${this.categoryNames[dominantCategory(d.live, id, d.cls.cat[id])]}`;
		return this.label(d.cls.cat[id], d.cls.sub[id]);
	}

	note(id: NodeId) {
		return protectionNote(this.tree(), this.data.cls, id, this.categoryNames, (n) => {
			const src = this.source(n);
			return src >= 0 ? this.model.tree.path(src) : this.tree().path(n);
		});
	}

	/** Protection note for a node of the Folders tree, whatever tab is showing. */
	sourceNote(src: NodeId) {
		return protectionNote(this.model.tree, this.model.cls, src, this.categoryNames);
	}

	// Marking and deleting

	private canDelete(id: NodeId): boolean {
		return this.protOf(id) <= PROTECTION_RANK.caution && !this.isFreed(id);
	}

	/** Device of a node in the current tab, through its source in Library. */
	deviceOf(id: NodeId): string {
		const src = this.source(id);
		return src >= 0 ? this.model.tree.device[src] : '';
	}

	/** Protection after Expert mode, which turns Locked into Caution everywhere but ur0. */
	protOf(id: NodeId): number {
		const prot = this.data.cls.prot[id];
		if (prot === PROTECTION_RANK.never && this.isExpertUnlocked(id)) return PROTECTION_RANK.caution;
		return prot;
	}

	isExpertUnlocked(id: NodeId): boolean {
		return (
			this.isExpertMode &&
			this.data.cls.prot[id] >= PROTECTION_RANK.managed &&
			this.deviceOf(id) !== 'ur0'
		);
	}

	/** Why moving, renaming or replacing this item is blocked, or null when it is allowed. */
	/** Why the app can't touch a device: the computer has it over USB. */
	usbBlock(device: string): string | null {
		return this.usb && this.usb.state !== 'failed' && this.usb.device === device
			? `${device} is connected over USB.`
			: null;
	}

	writeBlock(id: NodeId): string | null {
		const usb = this.usbBlock(this.deviceOf(id));
		if (usb) return usb;
		const isLocked = this.data.cls.prot[id] >= PROTECTION_RANK.managed;
		if (isLocked && !this.isExpertMode) return noteSentence(this.note(id));
		if (this.deviceOf(id) === 'ur0') return 'ur0 is read-only, even in Expert mode.';
		return null;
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
		const prot = this.protOf(id);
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

	/** Folders-tree nodes behind ids of the current tab; a Library title stands for its parts. */
	sources(ids: NodeId[]): NodeId[] {
		const tree = this.tree();
		const out: NodeId[] = [];
		for (const id of ids) {
			tree.walk(id, (n) => {
				const src = this.source(n);
				if (src < 0) return;
				out.push(src);
				return false;
			});
		}
		return out;
	}

	private finishDelete(ids: NodeId[]): void {
		const srcs = this.sources(ids);
		this.startJob('delete', this.opItems('delete', srcs, NO_NODE), '', '');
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
			index: rows.length,
			stage: { state: 'confirm' },
			share: 0
		});
	}

	/** The promoter works inside the Uninstall modal, which closes with a toast. */
	private runUninstall(o: Extract<Overlay, { kind: 'uninstall' }>): void {
		o.stage = { state: 'running' };
		o.share = 0;
		const isFailing = this.sim.outcome === 'failure';
		clearInterval(this.jobTimer);
		this.jobTimer = setInterval(() => {
			o.share = Math.min(1, o.share + 0.05);
			if (isFailing && o.share >= 0.6) {
				clearInterval(this.jobTimer);
				o.stage = {
					state: 'failed',
					reason: 'The promoter refused it with error 0x80870004.'
				};
				return;
			}
			if (o.share >= 1) {
				clearInterval(this.jobTimer);
				this.finishUninstall(o);
			}
		}, 100);
	}

	private finishUninstall(o: Extract<Overlay, { kind: 'uninstall' }>): void {
		const ids = o.rows.filter((r) => r.isChecked).flatMap((r) => r.ids);
		const freed = this.model.free(ids);
		this.marks.folders.clear();
		this.marks.library.clear();
		this.overlays = [];
		this.refresh();
		this.say(`Uninstalled ${o.name} and freed ${formatSize(freed)}.`);
	}

	// Hold to confirm

	startHold(): void {
		if (this.holdFrame) return;
		this.holdStart = performance.now();
		const tick = () => {
			this.hold = Math.min(1, (performance.now() - this.holdStart) / this.holdDuration());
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

	/** Expert mode takes twice the usual hold, and never less than 3 seconds. */
	holdDuration(): number {
		return this.topOverlay()?.kind === 'expert' ? Math.max(3000, this.holdMs * 2) : this.holdMs;
	}

	private confirmHeld(): void {
		const o = this.topOverlay();
		if (o?.kind === 'confirm') this.finishDelete(o.ids);
		else if (o?.kind === 'uninstall') this.runUninstall(o);
		else if (o?.kind === 'expert') {
			this.isExpertMode = true;
			this.closeOverlay();
			this.say('Expert mode is on, so locked items show a caution line instead of a lock.');
		}
	}

	// File operations

	/** Sizes over the whole Folders tree, for the destination picker and the operations. */
	modelSizes(): Sizes {
		const hit = this.memo.get('model-sizes') as Sizes | undefined;
		if (hit) return hit;
		const m = this.model;
		const sizes = computeSizes(m.tree, {
			metric: 'logical',
			cat: m.cls.cat,
			include: (id) => m.deleted[id] === 0 && m.freed[id] === 0
		});
		this.memo.set('model-sizes', sizes);
		return sizes;
	}

	/** A child of a folder by name, ignoring what this session deleted. */
	liveChild(parent: NodeId, name: string): NodeId {
		const m = this.model;
		const lower = name.toLowerCase();
		for (const c of m.tree.children[parent])
			if (m.tree.name[c].toLowerCase() === lower && !m.deleted[c] && !m.freed[c]) return c;
		return NO_NODE;
	}

	liveNames(parent: NodeId): string[] {
		const m = this.model;
		return m.tree.children[parent]
			.filter((c) => !m.deleted[c] && !m.freed[c] && !(m.tree.flags[c] & FLAG_PLACEHOLDER))
			.map((c) => m.tree.name[c]);
	}

	/** What Copy, Move and Delete act on: every marked item plus the selection. */
	opTargets(id: NodeId): NodeId[] {
		const ids = new Set(this.marks[this.tab]);
		if (id !== NO_NODE) ids.add(id);
		return [...ids];
	}

	private filesOf(src: NodeId): OpFile[] {
		const m = this.model;
		const files: OpFile[] = [];
		m.tree.walk(src, (n) => {
			if (m.deleted[n] || m.freed[n] || m.tree.flags[n] & FLAG_PLACEHOLDER) return false;
			if (!m.tree.isDir[n]) files.push({ path: m.tree.path(n), bytes: m.tree.bytes[n] });
		});
		return files;
	}

	/** Bytes an archive unpacks to; the mockup guesses, the Vita app reads the archive's index. */
	unpackedBytes(src: NodeId): number {
		return Math.round(this.model.tree.bytes[src] * 1.4);
	}

	opItems(
		op: FileOp,
		srcs: NodeId[],
		destFolder: NodeId,
		newFolder: string | null = null
	): OpItem[] {
		const m = this.model;
		const items = srcs.map((src): OpItem => {
			const name = op === 'extract' ? stem(m.tree.name[src]) : m.tree.name[src];
			const isNamed = destFolder !== NO_NODE && newFolder === null;
			const files =
				op === 'extract'
					? archiveEntries(stagingPath(name), this.unpackedBytes(src))
					: this.filesOf(src);
			return {
				src,
				name,
				bytes: files.reduce((sum, f) => sum + f.bytes, 0),
				files,
				conflict: isNamed && op !== 'delete' ? this.liveChild(destFolder, name) : NO_NODE
			};
		});
		const first = items[0];
		const canConflict = op === 'copy' || op === 'move' || op === 'extract';
		if (this.sim.outcome === 'conflict' && canConflict && first && first.conflict === NO_NODE) {
			first.conflict = first.src;
			first.isForcedConflict = true;
		}
		return items;
	}

	openDest(op: DestOp, srcs: NodeId[]): void {
		const m = this.model;
		const first = srcs[0];
		let device = m.tree.device[first];
		let folder = m.tree.parent[first];
		if (device === 'ur0') {
			device = m.devices[0].device;
			folder = m.devices[0].root;
		}
		this.openOverlay({ kind: 'dest', op, ids: srcs, device, folder, newFolder: null, index: 0 });
	}

	destFolders(o: Extract<Overlay, { kind: 'dest' }>): NodeId[] {
		if (o.newFolder !== null) return [];
		const m = this.model;
		const tree = m.tree;
		return tree.children[o.folder]
			.filter(
				(c) =>
					tree.isDir[c] &&
					!m.deleted[c] &&
					!m.freed[c] &&
					!(tree.flags[c] & (FLAG_PLACEHOLDER | FLAG_VIRTUAL))
			)
			.sort((a, b) => tree.name[a].localeCompare(tree.name[b], 'en', { sensitivity: 'base' }));
	}

	/** Where the picker puts things, as a Vita path. */
	destPath(o: Extract<Overlay, { kind: 'dest' }>): string {
		const base = this.model.tree.path(o.folder);
		if (o.newFolder === null) return base;
		return base.endsWith(':') ? base + o.newFolder : `${base}/${o.newFolder}`;
	}

	destNeed(o: Extract<Overlay, { kind: 'dest' }>): number {
		const m = this.model;
		if (o.op === 'extract') return o.ids.reduce((s, id) => s + this.unpackedBytes(id), 0);
		const sizes = this.modelSizes();
		return o.ids
			.filter((id) => o.op === 'copy' || m.tree.device[id] !== o.device)
			.reduce((s, id) => s + sizes.value[id], 0);
	}

	/** Why the picker can't use the folder it shows, or null. */
	destBlock(o: Extract<Overlay, { kind: 'dest' }>): string | null {
		const tree = this.model.tree;
		const dev = this.model.device(o.device)!;
		if (dev.isLocked) return 'ur0 is read-only, even in Expert mode.';
		const usb = this.usbBlock(o.device);
		if (usb) return usb;
		if (o.newFolder === null) {
			if (o.ids.some((id) => tree.isAncestor(id, o.folder)))
				return "A folder can't go inside itself.";
			if (o.op === 'move' && o.ids.every((id) => tree.parent[id] === o.folder))
				return o.ids.length > 1 ? 'They are already here.' : 'It is already here.';
		}
		const need = this.destNeed(o);
		if (need > dev.free) return `${o.device} doesn't have room for it.`;
		return null;
	}

	setDestDevice(o: Extract<Overlay, { kind: 'dest' }>, dir: 1 | -1): void {
		const devices = this.model.devices;
		const i = devices.findIndex((d) => d.device === o.device);
		const next = devices[(i + dir + devices.length) % devices.length];
		o.device = next.device;
		o.folder = next.root;
		o.newFolder = null;
		o.index = 0;
	}

	destUp(o: Extract<Overlay, { kind: 'dest' }>): void {
		if (o.newFolder !== null) {
			o.newFolder = null;
			o.index = 0;
			return;
		}
		const root = this.model.device(o.device)!.root;
		if (o.folder === root) return this.closeOverlay();
		const from = o.folder;
		o.folder = this.model.tree.parent[from];
		o.index = this.destFolders(o).indexOf(from) + 1;
	}

	/** Row 0 is New folder here, then the subfolders, then the action. */
	pickDest(o: Extract<Overlay, { kind: 'dest' }>, index: number): void {
		o.index = index;
		const folders = this.destFolders(o);
		if (index === 0) {
			if (this.model.device(o.device)!.isLocked) {
				this.say('ur0 is read-only, even in Expert mode.');
				return;
			}
			this.openOverlay({
				kind: 'name',
				mode: 'pick',
				target: o.folder,
				value: 'New folder',
				index: 0,
				isKeyboardOpen: false
			});
			return;
		}
		if (index <= folders.length) {
			const id = folders[index - 1];
			if (o.ids.includes(id)) return;
			o.folder = id;
			o.index = 0;
			return;
		}
		this.runDest(o);
	}

	runDest(o: Extract<Overlay, { kind: 'dest' }>): void {
		const block = this.destBlock(o);
		if (block) {
			this.say(block);
			return;
		}
		const destFolder = o.newFolder === null ? o.folder : NO_NODE;
		this.startJob(
			o.op,
			this.opItems(o.op, o.ids, destFolder, o.newFolder),
			this.destPath(o),
			o.device
		);
	}

	runExtractHere(o: Extract<Overlay, { kind: 'extract' }>): void {
		const tree = this.model.tree;
		const src = o.target;
		const parent = tree.parent[src];
		const dev = this.model.device(tree.device[src]);
		if (dev && this.unpackedBytes(src) > dev.free) return;
		const items = this.opItems('extract', [src], parent);
		this.startJob('extract', items, tree.path(parent), tree.device[src], null, false, true);
		// A folder already there was settled in the modal, with < and >.
		if (this.job) this.job.forAll = o.choice;
		o.stage = { state: 'running' };
	}

	openName(mode: 'rename' | 'folder', target: NodeId): void {
		const value = mode === 'rename' ? this.model.tree.name[target] : 'New folder';
		this.openOverlay({ kind: 'name', mode, target, value, index: 0, isKeyboardOpen: false });
	}

	/** Names a new name may not take: everything beside it, apart from the item being renamed. */
	takenNames(o: Extract<Overlay, { kind: 'name' }>): string[] {
		const tree = this.model.tree;
		if (o.mode === 'rename') {
			const parent = tree.parent[o.target];
			return this.liveNames(parent).filter((n) => n !== tree.name[o.target]);
		}
		return this.liveNames(o.target);
	}

	nameProblem(o: Extract<Overlay, { kind: 'name' }>): string | null {
		if (o.mode === 'rename' && o.value === this.model.tree.name[o.target])
			return 'Type a new name first.';
		return nameError(o.value, this.takenNames(o));
	}

	finishName(o: Extract<Overlay, { kind: 'name' }>): void {
		const problem = this.nameProblem(o);
		if (problem) {
			this.say(problem);
			return;
		}
		const tree = this.model.tree;
		const name = o.value.trim();
		this.closeOverlay();
		if (o.mode === 'pick') {
			const dest = this.topOverlay();
			if (dest?.kind !== 'dest') return;
			dest.newFolder = name;
			dest.index = 1;
			return;
		}
		// Both run as one-item jobs, so the same modal shows their progress.
		const isRename = o.mode === 'rename';
		const folder = isRename ? tree.parent[o.target] : o.target;
		const where = tree.path(folder);
		const item: OpItem = {
			src: o.target,
			name,
			bytes: 1,
			files: [
				{
					path: isRename
						? tree.path(o.target)
						: where.endsWith(':')
							? where + name
							: `${where}/${name}`,
					bytes: 1
				}
			],
			conflict: NO_NODE
		};
		this.startJob(isRename ? 'rename' : 'folder', [item], where, tree.device[folder]);
	}

	openInstall(src: NodeId): void {
		const info = installInfo(this.model.tree, this.model.titles, src, this.modelSizes().value[src]);
		this.openOverlay({ kind: 'install', target: src, info, stage: { state: 'confirm' } });
	}

	runInstall(o: Extract<Overlay, { kind: 'install' }>): void {
		if (o.info.installedBytes > (this.model.device('ux0')?.free ?? 0)) return;
		const info = o.info;
		const files = installSteps(info);
		const item: OpItem = {
			src: o.target,
			name: info.title,
			bytes: files.reduce((s, f) => s + f.bytes, 0),
			files,
			conflict: NO_NODE
		};
		this.startJob('install', [item], info.destination, 'ux0', info, false, true);
		o.stage = { state: 'running' };
	}

	openSfo(src: NodeId): void {
		const tree = this.model.tree;
		const sfo = tree.isDir[src] ? paramSfoOf(tree, src) : src;
		const folder = tree.parent[tree.parent[sfo]];
		const owner = this.model.cls.owner[folder] ?? this.model.cls.owner[sfo];
		const rows = sfoRows(tree, this.model.titles, owner, folder);
		const name = rows.find(([k]) => k === 'TITLE')?.[1] ?? tree.name[folder];
		this.openOverlay({ kind: 'sfo', path: tree.path(sfo), name, rows, index: 0 });
	}

	// Jobs: progress, conflicts and the finish summary

	startJob(
		op: FileOp,
		items: OpItem[],
		dest: string,
		destDevice: string,
		install: InstallInfo | null = null,
		isRecovery = false,
		isModal = false
	): void {
		const totalBytes = items.reduce((s, i) => s + i.bytes, 0);
		const totalFiles = items.reduce((s, i) => s + i.files.length, 0);
		const cost = op === 'delete' ? totalFiles : totalBytes;
		const scale = op === 'delete' ? totalFiles : totalBytes / 2 ** 20;
		const seconds = Math.min(7, Math.max(2, 2 + Math.log2(Math.max(1, scale)) / 2.5));
		const verb = OP_VERB[op];
		const title =
			op === 'install'
				? `${verb.doing} ${items[0].name}`
				: isRecovery
					? 'Finishing the move'
					: `${verb.doing} ${items.length === 1 ? items[0].name : formatCount(items.length, 'item', 'items')}`;
		this.job = {
			op,
			title,
			dest,
			destDevice,
			items,
			item: 0,
			file: 0,
			fileDone: 0,
			cursor: 0,
			failAt: this.sim.outcome === 'failure' ? Math.floor(totalFiles * 0.6) : -1,
			doneBytes: 0,
			totalBytes,
			doneFiles: 0,
			totalFiles,
			rate: Math.max(1, cost / (seconds * 10)),
			startedAt: performance.now(),
			forAll: null,
			isResolved: false,
			isCancelled: false,
			isRecovery,
			isModal,
			install,
			done: [],
			failed: [],
			skipped: []
		};
		this.cancelHold();
		if (!isModal) this.overlays = [{ kind: 'progress' }];
		clearInterval(this.jobTimer);
		this.jobTimer = setInterval(() => this.jobTick(), 100);
	}

	/** The item the job is on, if it waits on a conflict. */
	conflictItem(): OpItem | null {
		const j = this.job;
		return j ? (j.items[j.item] ?? null) : null;
	}

	/** Conflicts still ahead of the current one. */
	conflictsLeft(): number {
		const j = this.job;
		if (!j) return 0;
		return j.items.slice(j.item + 1).filter((i) => i.conflict !== NO_NODE).length;
	}

	/** Why Replace is off for the current conflict, or null. */
	replaceBlock(item: OpItem): string | null {
		const m = this.model;
		if (item.conflict === item.src && !item.isForcedConflict) return 'It is the same item.';
		if (m.cls.prot[item.conflict] >= PROTECTION_RANK.managed) {
			if (!this.isExpertMode) return this.sourceNote(item.conflict).text;
			if (m.tree.device[item.conflict] === 'ur0') return 'ur0 is read-only, even in Expert mode.';
		}
		return null;
	}

	resolveConflict(choice: ConflictChoice, isForAll: boolean): void {
		const j = this.job;
		const item = this.conflictItem();
		if (!j || !item) return;
		if (choice === 'replace' && this.replaceBlock(item)) return;
		if (isForAll) j.forAll = choice;
		if (this.topOverlay()?.kind === 'conflict') this.overlays.pop();
		this.applyChoice(choice);
	}

	private applyChoice(choice: ConflictChoice): void {
		const j = this.job!;
		const item = j.items[j.item];
		if (choice === 'replace' && this.replaceBlock(item)) choice = 'both';
		if (choice === 'skip') {
			j.skipped.push({
				name: item.name,
				detail: 'The one already there stays.',
				bytes: item.bytes
			});
			j.doneBytes += item.bytes;
			j.doneFiles += item.files.length;
			j.cursor += item.files.length;
			this.nextItem();
			return;
		}
		if (choice === 'both')
			item.name = keepBothName(item.name, this.liveNames(this.model.tree.parent[item.conflict]));
		else item.isReplacing = true;
		j.isResolved = true;
	}

	private nextItem(): void {
		const j = this.job!;
		j.item++;
		j.file = 0;
		j.fileDone = 0;
		j.isResolved = false;
	}

	private jobTick(): void {
		const j = this.job;
		if (!j) return;
		if (this.topOverlay()?.kind === 'conflict') return;
		if (j.isCancelled) return this.finishJob();
		let budget = j.rate;
		while (budget > 0 && j.item < j.items.length) {
			const item = j.items[j.item];
			const isFresh = j.file === 0 && j.fileDone === 0;
			if (isFresh && !j.isResolved && item.conflict !== NO_NODE) {
				if (j.forAll) {
					this.applyChoice(j.forAll);
					continue;
				}
				this.openOverlay({ kind: 'conflict', index: 1, isForAll: false });
				return;
			}
			const f = item.files[j.file];
			if (!f) {
				const verb = OP_VERB[j.op].done;
				const where = j.op === 'delete' ? this.model.tree.path(item.src) : j.dest;
				j.done.push({
					name: item.name,
					detail: item.isReplacing
						? `${verb} to ${where}, over the old one`
						: j.op === 'delete'
							? where
							: `${verb} to ${where}`,
					bytes: item.bytes
				});
				item.isDone = true;
				this.nextItem();
				continue;
			}
			if (j.cursor === j.failAt) {
				const left = item.files.slice(j.file);
				j.failed.push({
					name: item.name,
					detail: FAIL_REASON[j.op],
					bytes: item.bytes
				});
				j.doneBytes += left.reduce((s, x) => s + x.bytes, 0) - j.fileDone;
				j.doneFiles += left.length;
				j.cursor += left.length;
				this.nextItem();
				continue;
			}
			const cost = j.op === 'delete' ? 1 : Math.max(1, f.bytes);
			const take = Math.min(budget, cost - j.fileDone);
			j.fileDone += take;
			budget -= take;
			if (j.op !== 'delete') j.doneBytes += Math.min(take, f.bytes);
			if (j.fileDone >= cost) {
				if (j.op === 'delete') j.doneBytes += f.bytes;
				j.file++;
				j.cursor++;
				j.doneFiles++;
				j.fileDone = 0;
			}
		}
		if (j.item >= j.items.length) this.finishJob();
	}

	/** The file the job is working on, for the progress screen. */
	jobFile(): string {
		const j = this.job;
		if (!j) return '';
		return j.items[j.item]?.files[j.file]?.path ?? '';
	}

	cancelJob(): void {
		if (this.job) this.job.isCancelled = true;
	}

	private finishJob(): void {
		clearInterval(this.jobTimer);
		const j = this.job;
		if (!j) return;
		if (j.isModal) return this.finishModalJob(j);
		const m = this.model;
		const verb = OP_VERB[j.op];
		if (j.isCancelled) {
			const current = j.items[j.item];
			if (current) {
				const partial =
					j.op === 'move'
						? 'Part of it moved, and the rest stayed where it was.'
						: j.op === 'delete'
							? 'Some files inside it are already gone.'
							: 'The part already written was removed.';
				j.skipped.push({ name: current.name, detail: partial, bytes: current.bytes });
			}
			for (const item of j.items.slice(j.item + 1))
				j.skipped.push({ name: item.name, detail: 'Not started.', bytes: item.bytes });
		}
		const doneSrcs = j.items.filter((i) => i.isDone).map((i) => i.src);
		const doneBytes = j.done.reduce((s, d) => s + d.bytes, 0);
		let lead = '';
		const dest = m.device(j.destDevice);
		if (j.op === 'delete') {
			const freed = m.free(doneSrcs);
			this.marks.folders.clear();
			this.marks.library.clear();
			lead = `Freed ${formatSize(freed)}.`;
		} else if (j.op === 'install') {
			if (dest) dest.free -= doneBytes;
			lead = j.done.length > 0 ? '' : 'Nothing was installed.';
		} else {
			const moved =
				j.op === 'move' ? doneSrcs.filter((s) => m.tree.device[s] !== j.destDevice) : [];
			const added =
				j.op === 'move' ? moved.reduce((s, id) => s + this.modelSizes().value[id], 0) : doneBytes;
			if (moved.length > 0) m.free(moved);
			if (dest) dest.free = Math.max(0, dest.free - added);
			if (j.op === 'move' || j.op === 'copy') this.marks[this.tab].clear();
			lead = j.done.length > 0 ? `In ${j.dest}${j.dest.endsWith(':') ? '' : '.'}` : '';
		}
		const total = j.items.length;
		const noun = (n: number) => formatCount(n, 'item', 'items');
		const name = j.op === 'install' ? j.items[0].name : total === 1 ? j.items[0].name : noun(total);
		const title = j.isCancelled
			? `${verb.noun} stopped`
			: j.isRecovery && j.failed.length === 0
				? 'Finished the move'
				: j.failed.length > 0 || j.skipped.length > 0
					? `${verb.done} ${j.done.length} of ${noun(total)}`
					: `${verb.done} ${name}`;
		if (j.isCancelled) lead = `Stopped after ${j.done.length} of ${noun(total)}.`;
		const sections: SummarySection[] = [
			{ heading: 'Done', rows: j.done },
			{ heading: 'Failed', rows: j.failed },
			{ heading: j.isCancelled ? 'Not done' : 'Skipped', rows: j.skipped }
		].filter((s) => s.rows.length > 0);
		this.job = null;
		this.memo.clear();
		this.refresh();
		// Nothing failed: the modal closes and one line says what happened.
		// A failure keeps the modal up with its reason, as USB mode does.
		if (j.failed.length === 0) {
			this.overlays = [];
			this.say(this.jobToast(j, name));
			return;
		}
		this.overlays = [{ kind: 'summary', title, lead, sections, recovery: null, index: 0 }];
	}

	/** The toast for a job that ended without failures. */
	private jobToast(j: Job, name: string): string {
		const noun = (n: number) => formatCount(n, 'item', 'items');
		const total = j.items.length;
		const where = j.dest;
		if (j.isCancelled)
			return `${OP_VERB[j.op].noun} stopped after ${j.done.length} of ${noun(total)}.`;
		const some = j.skipped.length > 0 ? `${j.done.length} of ${noun(total)}` : name;
		const skipped = j.skipped.length > 0 ? `, with ${j.skipped.length} skipped` : '';
		switch (j.op) {
			case 'delete': {
				const freed = j.done.reduce((s, d) => s + d.bytes, 0);
				return `Deleted ${some} and freed ${formatSize(freed)}${skipped}.`;
			}
			case 'install':
				return `Installed ${name}.`;
			case 'rename':
				return `Renamed ${this.model.tree.name[j.items[0].src]} to ${name}.`;
			case 'folder':
				return `Made ${where.endsWith(':') ? where + name : `${where}/${name}`}.`;
			default:
				return `${OP_VERB[j.op].done} ${some} to ${where}${skipped}${skipped || !where.endsWith(':') ? '.' : ''}`;
		}
	}

	/** A job that ran inside its modal: success closes it with a toast; a failure or a stop stays in the modal. */
	private finishModalJob(j: Job): void {
		const done = j.done.reduce((s, d) => s + d.bytes, 0);
		const dest = this.model.device(j.destDevice);
		if (dest) dest.free = Math.max(0, dest.free - done);
		const o = this.topOverlay();
		this.job = null;
		this.memo.clear();
		this.refresh();
		const reason = j.isCancelled
			? j.op === 'install'
				? 'Stopped before anything was installed.'
				: 'Stopped and removed the part already written.'
			: j.failed.length > 0
				? FAIL_REASON[j.op]
				: undefined;
		if (reason && (o?.kind === 'extract' || o?.kind === 'install')) {
			o.stage = { state: 'failed', reason };
			return;
		}
		this.overlays = [];
		const name = j.items[0]?.name ?? '';
		if (j.op === 'install') this.say(`Installed ${name}.`);
		else this.say(`Extracted to ${j.dest}${j.dest.endsWith(':') ? '' : '/'}${name}.`);
	}

	/** What the launch check shows when the journal holds a move that never finished. */
	openRecovery(): void {
		const m = this.model;
		const ux0 = m.devices[0];
		const files: NodeId[] = [];
		const downloads = m.tree.findChild(ux0.root, 'downloads');
		const from = downloads !== NO_NODE ? downloads : ux0.root;
		m.tree.walk(from, (n) => {
			if (files.length >= 4) return false;
			if (m.deleted[n] || m.freed[n] || m.cls.prot[n] >= PROTECTION_RANK.managed) return false;
			if (!m.tree.isDir[n] && m.tree.bytes[n] > 0) files.push(n);
		});
		const other = m.devices.find((d) => d.device !== ux0.device && !d.isLocked) ?? ux0;
		const folder = m.tree.path(from).replace(/^[a-z0-9]+:/, '');
		const dest = `${other.device}:${folder}`;
		const items = this.opItems('move', files, NO_NODE);
		const row = (i: OpItem, detail: string): OpResult => ({ name: i.name, detail, bytes: i.bytes });
		const half = items[2];
		const sections: SummarySection[] = [
			{ heading: 'Moved', rows: items.slice(0, 2).map((i) => row(i, `Now in ${dest}`)) }
		];
		if (half)
			sections.push({
				heading: `Copied, but still on ${ux0.device} too`,
				rows: [row(half, `The copy in ${dest} is complete.`)]
			});
		if (items.length > 3)
			sections.push({
				heading: 'Not started',
				rows: items.slice(3).map((i) => row(i, `Still in ${m.tree.path(m.tree.parent[i.src])}`))
			});
		const at = new Date(Date.now() - 26 * 60 * 1000);
		const when = at.toLocaleString('en-GB', {
			day: 'numeric',
			month: 'short',
			hour: '2-digit',
			minute: '2-digit'
		});
		const finish = items.slice(2).map((i, k) =>
			k === 0
				? {
						...i,
						files: [{ path: `Removing the original ${m.tree.path(i.src)}`, bytes: i.bytes }]
					}
				: i
		);
		this.overlays = [
			{
				kind: 'summary',
				title: "A move didn't finish",
				lead: `VitDirStat closed during a move on ${when}.`,
				sections,
				recovery: { items: finish, dest, destDevice: other.device },
				index: 0
			}
		];
	}

	resolveRecovery(isFinish: boolean): void {
		const o = this.topOverlay();
		if (o?.kind !== 'summary' || !o.recovery) return;
		if (isFinish) {
			this.startJob('move', o.recovery.items, o.recovery.dest, o.recovery.destDevice, null, true);
			return;
		}
		this.overlays = [];
		this.say(`Removed the extra copy in ${o.recovery.dest}, so every file is in one place.`);
	}

	// Connections

	//* the installed Tailvita MCP has a newer API than this VitDirStat knows
	get needsAppUpdate(): boolean {
		return this.sim.isDaemonTooNew && this.daemonVersion !== null;
	}

	tailnetBlock(): string | null {
		const t = this.sim.tailnet;
		if (this.usbBlock(this.usb?.device ?? '')) return "Tailnet can't run while USB mode does.";
		if (!this.sim.isFirmwareSupported) return 'Not on firmware 3.74.';
		if (this.needsAppUpdate) return 'Update VitDirStat first.';
		if (!this.sim.isWifiOn) return 'Wi-Fi is off.';
		if (t === 'offline') return 'Tailnet offline.';
		return null;
	}

	private setupOverlay(): Extract<Overlay, { kind: 'tailnet' }> | undefined {
		const o = this.topOverlay();
		return o?.kind === 'tailnet' ? o : undefined;
	}

	setTailnetState(state: TailnetState): void {
		this.sim.tailnet = state;
		this.daemonVersion = state === 'none' ? null : (this.daemonVersion ?? this.latestVersion);
		this.isSignedIn = state !== 'none' && state !== 'signedout';
		if (!this.isSignedIn) this.isCompanionShared = false;
		if (state !== 'running' && this.ftp?.via === 'tailnet') this.stopFtp();
	}

	//* opens setup at the first step this Vita still needs
	openTailnet(goal: TailnetGoal): void {
		if (this.sim.tailnet === 'running') return this.finishTailnet(goal);
		this.openOverlay({ kind: 'tailnet', stage: { state: 'confirm' }, goal });
		if (this.daemonVersion) this.startDaemon();
	}

	private failSetup(failure: Exclude<SetupFailure, 'none'>): void {
		const o = this.setupOverlay();
		if (o) o.stage = { state: 'failed', ...SETUP_FAILED[failure] };
	}

	installDaemon(): void {
		const o = this.setupOverlay();
		if (!o) return;
		const failure = this.sim.setupFailure;
		clearTimeout(this.setupTimer);
		o.stage = { state: 'downloading', done: 0 };
		const tick = () => {
			const top = this.setupOverlay();
			if (top?.stage.state !== 'downloading') return;
			top.stage.done = Math.min(DAEMON_BYTES, top.stage.done + DAEMON_BYTES / 20);
			if (failure === 'download' && top.stage.done > DAEMON_BYTES / 2)
				return this.failSetup(failure);
			if (top.stage.done < DAEMON_BYTES) {
				this.setupTimer = setTimeout(tick, 120);
				return;
			}
			if (failure === 'hash') return this.failSetup(failure);
			top.stage = { state: 'installing' };
			this.setupTimer = setTimeout(() => {
				if (failure === 'install') return this.failSetup(failure);
				this.daemonVersion = this.latestVersion;
				this.sim.tailnet = this.isSignedIn ? 'stopped' : 'signedout';
				this.startDaemon();
			}, 1500);
		};
		this.setupTimer = setTimeout(tick, 120);
	}

	private startDaemon(): void {
		const o = this.setupOverlay();
		if (!o) return;
		o.stage = { state: 'starting' };
		clearTimeout(this.setupTimer);
		this.setupTimer = setTimeout(() => {
			if (this.sim.setupFailure === 'start') return this.failSetup('start');
			if (this.isSignedIn) return this.finishSignIn();
			o.stage = { state: 'signin' };
		}, 2000);
	}

	retryTailnet(): void {
		if (this.sim.tailnet === 'none') this.installDaemon();
		else this.startDaemon();
	}

	private leaveSetup(): void {
		clearTimeout(this.setupTimer);
	}

	finishSignIn(): void {
		const o = this.setupOverlay();
		if (!o) return;
		this.isSignedIn = true;
		this.sim.tailnet = 'running';
		this.closeOverlay();
		this.finishTailnet(o.goal);
	}

	private finishTailnet(goal: TailnetGoal): void {
		if (goal === 'ftp') this.openFtp('tailnet');
		else if (goal === 'companion') this.askCompanion();
		else if (goal === 'setup') this.openCompanionSetup();
		else if (goal === 'share') this.shareCompanion();
		else this.sleepDaemon();
	}

	//* stops the daemon once neither FTP nor VitaCompanion needs it
	private sleepDaemon(): void {
		if (this.sim.tailnet === 'running' && !this.isCompanionShared && this.ftp?.via !== 'tailnet')
			this.sim.tailnet = 'stopped';
	}

	private askCompanion(): void {
		this.openOverlay({
			kind: 'ask',
			action: 'companion',
			title: 'Share VitaCompanion over Tailnet?',
			note: 'Devices on your tailnet can then control this Vita without a password.',
			verb: 'Share'
		});
	}

	private shareCompanion(): void {
		this.isCompanionShared = true;
		if (this.isCompanionSetupPending)
			this.openOverlay({
				kind: 'link',
				title: 'Connect a computer',
				url: COMPANION_URL,
				canRestart: false
			});
	}

	private openCompanionSetup(): void {
		this.isCompanionSetupPending = true;
		this.openOverlay({
			kind: 'link',
			title: 'Set up VitaCompanion',
			url: COMPANION_URL,
			canRestart: true
		});
	}

	closeLink(): void {
		this.closeOverlay();
		this.isCompanionSetupPending = false;
		this.sleepDaemon();
	}

	askRestart(): void {
		if (!this.sim.hasCompanionFiles) return this.say(COMPANION_FILES_MISSING);
		this.openOverlay({
			kind: 'ask',
			action: 'restart',
			title: 'Restart the Vita?',
			note: 'If it gets stuck starting, turn it off and hold L while it starts.',
			verb: 'Restart'
		});
	}

	private restartVita(): void {
		if (this.ftp) this.endFtp();
		if (this.sim.tailnet === 'running') this.sim.tailnet = 'stopped';
		this.overlays = [];
		this.isRestarting = true;
		this.setupTimer = setTimeout(() => {
			this.isRestarting = false;
			this.sim.isCompanionRunning = this.sim.hasCompanionBooted;
			if (this.isCompanionSetupPending) this.resumeCompanionSetup();
		}, 2500);
	}

	private resumeCompanionSetup(): void {
		if (this.sim.isCompanionRunning) return this.askCompanion();
		this.openOverlay({
			kind: 'ask',
			action: 'setup',
			title: "VitaCompanion isn't running",
			note: this.sim.hasCompanionFiles ? undefined : COMPANION_FILES_MISSING,
			verb: 'Open setup'
		});
	}

	//* opening VitaShell closes the app, so an unfinished setup shows its code at the next launch
	reopenApp(): void {
		if (this.ftp) this.endFtp();
		clearTimeout(this.setupTimer);
		this.overlays = [];
		if (!this.isCompanionSetupPending) return;
		if (this.sim.isCompanionRunning) this.askCompanion();
		else if (!this.tailnetBlock()) this.openTailnet('setup');
	}

	launchWithUpdate(): void {
		this.setTailnetState('stopped');
		this.daemonVersion = FIRST_VERSION;
		this.latestVersion = NEXT_VERSION;
		this.overlays = [
			{
				kind: 'ask',
				action: 'update',
				title: 'New version available, update?',
				note: `Tailvita MCP ${this.latestVersion}`,
				verb: 'Update',
				dismiss: 'Not now'
			}
		];
	}

	private changeCompanion(): void {
		if (this.needsAppUpdate) this.say(this.tailnetBlock()!);
		else if (this.isCompanionShared) {
			this.isCompanionShared = false;
			this.sleepDaemon();
		} else if (this.tailnetBlock()) this.say(this.tailnetBlock()!);
		else this.openTailnet(this.sim.isCompanionRunning ? 'companion' : 'setup');
	}

	tailnetActions(): { id: TailnetAction; label: string }[] {
		if (this.needsAppUpdate) return [{ id: 'remove', label: 'Remove' }];
		const rows: { id: TailnetAction; label: string }[] = [];
		if (this.daemonVersion !== this.latestVersion)
			rows.push({ id: 'update', label: `Update to ${this.latestVersion}` });
		rows.push(
			this.isSignedIn ? { id: 'signout', label: 'Sign out' } : { id: 'signin', label: 'Sign in' }
		);
		rows.push({ id: 'remove', label: 'Remove' });
		return rows;
	}

	runTailnetAction(action: TailnetAction): void {
		if (action === 'signout' && this.tailnetBlock()) this.say(this.tailnetBlock()!);
		else if (action === 'signout')
			this.openOverlay({
				kind: 'ask',
				action,
				title: 'Sign out of Tailscale?',
				verb: 'Sign out'
			});
		else if (action === 'remove')
			this.openOverlay({ kind: 'ask', action, title: 'Remove Tailvita MCP?', verb: 'Remove' });
		else {
			const block = this.tailnetBlock();
			if (block) return this.say(block);
			if (this.ftp?.via === 'tailnet') return this.say('Stop FTP over Tailnet first.');
			this.closeOverlay();
			if (action === 'signin') this.openTailnet('settings');
			else this.openOverlay({ kind: 'tailnet', stage: { state: 'confirm' }, goal: 'settings' });
		}
	}

	dismissAsk(action: AskAction): void {
		this.closeOverlay();
		if (action === 'setup' || action === 'companion') this.isCompanionSetupPending = false;
		if (action === 'companion') this.sleepDaemon();
	}

	runAsk(action: AskAction): void {
		this.closeOverlay();
		if (action === 'companion') {
			this.openTailnet('share');
			return;
		}
		if (action === 'setup') return this.openTailnet('setup');
		if (action === 'restart') return this.restartVita();
		if (action === 'update') {
			this.openOverlay({ kind: 'tailnet', stage: { state: 'confirm' }, goal: 'settings' });
			this.installDaemon();
			return;
		}
		if (this.ftp?.via === 'tailnet') this.endFtp();
		if (action === 'signout') {
			this.setTailnetState('signedout');
			this.say('Signed out of Tailscale.');
			return;
		}
		this.closeOverlay();
		this.sim.tailnet = 'none';
		this.daemonVersion = null;
		this.isCompanionShared = false;
		this.say('Tailvita MCP removed.');
	}

	usbDevices(): string[] {
		return this.model.devices.filter((d) => !d.isLocked).map((d) => d.device);
	}

	openFtp(via: 'lan' | 'tailnet'): void {
		if (this.ftp) {
			this.overlays = [{ kind: 'ftpstop' }];
			return;
		}
		this.overlays = [{ kind: 'ftp', via }];
		if (!this.sim.isWifiOn) return;
		this.ftp = {
			via,
			pin: this.isFtpOpen ? null : makePin(),
			address: `ftp://${via === 'lan' ? '192.168.4.37' : 'vita.tailnet-name.ts.net'}:${this.ftpPort}`,
			clients: [],
			transfers: [],
			startedAt: performance.now()
		};
		clearInterval(this.ftpTimer);
		this.ftpTimer = setInterval(() => this.ftpTick(), 250);
	}

	private ftpTick(): void {
		const f = this.ftp;
		if (!f) return;
		const t = performance.now() - f.startedAt;
		const isLan = f.via === 'lan';
		if (t > 1500 && f.clients.length === 0)
			f.clients.push({
				address: isLan ? '192.168.4.20' : 'laptop.tailnet-name.ts.net',
				software: 'FileZilla 3.68',
				at: Date.now()
			});
		if (t > 2500 && f.transfers.length === 0)
			f.transfers.push({
				id: 1,
				path: 'ux0:downloads/Adrenaline-7.vpk',
				isUpload: true,
				bytes: 9.4 * 2 ** 20,
				done: 0
			});
		if (t > 6000 && f.clients.length === 1)
			f.clients.push({
				address: isLan ? '192.168.4.31' : '100.88.14.2',
				software: 'Cyberduck 9.1',
				at: Date.now()
			});
		if (t > 7000 && f.transfers.length === 1)
			f.transfers.push({
				id: 2,
				path: 'ux0:picture/SCREENSHOT/2026-11-27-213012.jpg',
				isUpload: false,
				bytes: 1.1 * 2 ** 20,
				done: 0
			});
		for (const x of f.transfers)
			x.done = Math.min(x.bytes, x.done + (x.isUpload ? 0.5 : 0.12) * 2 ** 20);
	}

	showFtp(): void {
		if (this.ftp) this.overlays = [{ kind: 'ftp', via: this.ftp.via }];
	}

	private endFtp(): void {
		clearInterval(this.ftpTimer);
		this.ftp = null;
	}

	stopFtp(): void {
		const changed = this.ftp?.transfers.filter((x) => x.isUpload && x.done > 0).length ?? 0;
		this.endFtp();
		this.sleepDaemon();
		this.overlays = [];
		this.say(changed > 0 ? 'FTP stopped, so rescan to see the files it changed.' : 'FTP stopped.');
	}

	stepUsbDevice(dir: 1 | -1): void {
		if (this.usb) {
			this.say('Stop USB mode first.');
			return;
		}
		const choices = this.usbDevices();
		const i = choices.indexOf(this.usbDevice);
		this.usbDevice = choices[(i + dir + choices.length) % choices.length];
	}

	/** USB from the Start menu: starts it, or asks before stopping it. */
	toggleUsb(): void {
		if (this.usb?.state === 'failed') this.usb = null;
		if (this.usb) this.overlays = [{ kind: 'usbstop' }];
		else this.startUsb();
	}

	showUsb(): void {
		if (this.usb) this.overlays = [{ kind: 'usb' }];
	}

	private startUsb(): void {
		const device = this.usbDevice;
		const failure = this.sim.usbFailure;
		const plan: { text: string; ms: number; act?: () => void; fail?: string }[] = [];
		if (this.scanState) plan.push({ text: 'Stopping scan…', ms: 300, act: () => this.stopScan() });
		if (this.sim.tailnet === 'running')
			plan.push({
				text: 'Closing Tailnet…',
				ms: 500,
				act: () => {
					this.sim.tailnet = 'stopped';
					if (this.ftp?.via === 'tailnet') {
						clearInterval(this.ftpTimer);
						this.ftp = null;
					}
				}
			});
		plan.push({
			text: 'Loading kernel module…',
			ms: 400,
			fail: failure === 'module' ? 'The USB module is missing, so reinstall VitDirStat.' : undefined
		});
		plan.push({ text: 'Stopping MTP driver…', ms: 300 });
		plan.push({
			text: `Unmounting ${device}…`,
			ms: 500,
			fail: failure === 'unmount' ? 'Another app has a file open.' : undefined
		});
		plan.push({
			text: 'Waiting for the computer…',
			ms: 1200,
			fail: failure === 'handshake' ? 'No computer answered, so check the cable.' : undefined
		});
		const session: UsbSession = { device, steps: [], state: 'starting' };
		this.usb = session;
		this.overlays = [{ kind: 'usb' }];
		let i = 0;
		const next = () => {
			const usb = this.usb;
			if (!usb) return;
			if (i >= plan.length) {
				usb.state = 'connected';
				return;
			}
			const step = plan[i];
			usb.steps.push({ text: step.text, state: 'running' });
			this.usbTimer = setTimeout(() => {
				const line = usb.steps[usb.steps.length - 1];
				if (step.fail) {
					line.state = 'failed';
					line.reason = step.fail;
					usb.state = 'failed';
					return;
				}
				step.act?.();
				line.state = 'done';
				i++;
				next();
			}, step.ms);
		};
		next();
	}

	stopUsb(): void {
		clearTimeout(this.usbTimer);
		const device = this.usb?.device ?? this.usbDevice;
		this.usb = null;
		this.overlays = [];
		this.say(`USB mode stopped, so rescan ${device} to see what changed.`);
	}

	/** Leaves a failed start's popup; nothing was handed over, so nothing to undo here. */
	dismissUsb(): void {
		if (this.usb?.state === 'failed') this.usb = null;
		this.closeOverlay();
	}

	private stopScan(): void {
		clearInterval(this.scanTimer);
		this.model.revealed = null;
		this.scanState = null;
		this.scanProgress = null;
		this.refresh();
	}

	/** Why Rescan can't run now, or null. */
	rescanBlock(): string | null {
		const devices = this.device === 'all' ? this.model.devices.map((d) => d.device) : [this.device];
		for (const d of devices) {
			const block = this.usbBlock(d);
			if (block) return block;
		}
		return null;
	}

	// Scan

	rescan(): void {
		if (this.scanState) return;
		const block = this.rescanBlock();
		if (block) {
			this.say(block);
			return;
		}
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
		const targets = this.opTargets(id);
		const many = (verb: string, tail: string) =>
			targets.length > 1 ? `${verb} ${targets.length} items${tail}` : `${verb}${tail}`;
		const expertNote = 'Locked without Expert mode.';
		const folder = this.openFolder();
		const newFolder: MenuItem | null =
			folder === NO_NODE
				? null
				: {
						id: 'newfolder',
						label: 'New folder…',
						isDisabled:
							this.model.tree.device[folder] === 'ur0' ||
							!!this.usbBlock(this.model.tree.device[folder]),
						note:
							this.usbBlock(this.model.tree.device[folder]) ??
							(this.model.tree.device[folder] === 'ur0'
								? 'ur0 is read-only, even in Expert mode.'
								: undefined)
					};
		if (id !== NO_NODE) {
			const prot = this.protOf(id);
			const isMarked = marks.has(id);
			const freed = this.isFreed(id);
			const note = this.note(id);
			const src = this.source(id);
			const tree = this.model.tree;
			const isReal = src >= 0 && !(this.tree().flags[id] & FLAG_VIRTUAL);
			const block = this.writeBlock(id);
			const isUnlocked = this.isExpertUnlocked(id);
			const usb = this.usbBlock(this.deviceOf(id)) ?? undefined;
			context.push({ id: 'details', label: 'Details' });
			const titleKey = this.titleFor(id);
			const locked = prot === PROTECTION_RANK.never && !titleKey;
			context.push({
				id: 'mark',
				label: isMarked ? 'Unmark' : 'Mark for deletion',
				isDisabled: freed || locked || (prot === PROTECTION_RANK.managed && !titleKey)
			});
			if (isReal) {
				context.push({
					id: 'copy',
					label: many('Copy', ' to…'),
					isDisabled: freed || !!usb,
					note: usb
				});
				context.push({
					id: 'move',
					label: many('Move', ' to…'),
					isDisabled: freed || !!block,
					note: block ?? (isUnlocked ? expertNote : undefined)
				});
				context.push({
					id: 'rename',
					label: 'Rename…',
					isDisabled: freed || !!block,
					note: block ?? (isUnlocked ? expertNote : undefined)
				});
			}
			if (newFolder) context.push(newFolder);
			if (titleKey) context.push({ id: 'uninstall', label: 'Uninstall…' });
			else
				context.push({
					id: 'delete',
					label: many('Delete', '…'),
					isDisabled: freed || prot >= PROTECTION_RANK.managed || !!usb,
					note: usb
						? usb
						: prot >= PROTECTION_RANK.managed
							? noteSentence(note)
							: isUnlocked
								? expertNote
								: undefined
				});
			if (isReal && !tree.isDir[src] && isArchive(tree.name[src])) {
				const isReadOnly = tree.device[src] === 'ur0';
				context.push({
					id: 'extracthere',
					label: 'Extract here…',
					isDisabled: freed || isReadOnly || !!usb,
					note: usb ?? (isReadOnly ? 'ur0 is read-only, even in Expert mode.' : undefined)
				});
				context.push({
					id: 'extractto',
					label: 'Extract to…',
					isDisabled: freed || !!usb,
					note: usb
				});
			}
			if (isReal && this.isInstallable(src))
				context.push({ id: 'install', label: 'Install', isDisabled: freed || !!usb, note: usb });
			if (isReal && this.hasSfo(src))
				context.push({ id: 'sfo', label: 'Show param.sfo', isDisabled: !!usb, note: usb });
			context.push({
				id: 'reclassify',
				label: 'Reclassify as…',
				isDisabled: !!(this.tree().flags[id] & FLAG_VIRTUAL)
			});
		} else {
			const usb =
				[...marks].map((m) => this.usbBlock(this.deviceOf(m))).find((b) => b) ?? undefined;
			if (marks.size > 0) {
				const n = formatCount(marks.size, 'marked item', 'marked items');
				context.push({ id: 'copy', label: `Copy ${n} to…`, isDisabled: !!usb, note: usb });
				context.push({ id: 'move', label: `Move ${n} to…`, isDisabled: !!usb, note: usb });
			}
			if (newFolder) context.push(newFolder);
			if (marks.size > 0)
				context.push({
					id: 'delete',
					label: `Delete ${formatCount(marks.size, 'marked item', 'marked items')}…`,
					isDisabled: !!usb,
					note: usb
				});
		}
		if (this.showOnly) context.push({ id: 'showall', label: 'Show all types' });
		else {
			const h = this.highlight ?? (id !== NO_NODE ? { cat: this.data.cls.cat[id], sub: -1 } : null);
			if (h) context.push({ id: 'showonly', label: `Show only ${this.label(h.cat, h.sub)}` });
		}
		const global: MenuItem[] = [
			{ id: 'device', label: 'Device' },
			...(this.view() === 'map' ? [] : [{ id: 'sort', label: 'Sort' }]),
			{
				id: 'rescan',
				label: 'Rescan',
				isDisabled: this.scanProgress !== null || !!this.rescanBlock(),
				note: this.rescanBlock() ?? undefined
			},
			{
				id: 'export',
				label: 'Export report',
				isDisabled: !!this.usbBlock('ux0'),
				note: this.usbBlock('ux0') ?? undefined
			}
		];
		const ftpVia = this.ftp?.via;
		global.push({
			id: 'ftp',
			label: ftpVia === 'lan' ? 'Stop FTP server' : 'Start FTP server',
			group: 'Connect',
			isDisabled: ftpVia === 'tailnet',
			note: ftpVia === 'tailnet' ? 'FTP is running over Tailnet.' : undefined,
			detail: ftpVia
				? undefined
				: !this.sim.isWifiOn
					? 'Wi-Fi off'
					: this.isFtpOpen
						? 'Open, no PIN'
						: 'PIN'
		});
		if (!this.sim.isPstv) {
			global.push({ id: 'usb', label: 'Start USB mode', group: 'Connect', isDisabled: true });
		}
		const block = ftpVia === 'tailnet' ? null : this.tailnetBlock();
		const isLan = ftpVia === 'lan';
		global.push({
			id: 'tailnet',
			label: ftpVia === 'tailnet' ? 'Stop FTP over Tailnet' : 'Start FTP over Tailnet',
			group: 'Connect',
			detail: this.sim.tailnet === 'none' && !block && !isLan ? 'Set up' : undefined,
			isDisabled: !!block || isLan,
			note: block ?? (isLan ? 'FTP is running on Wi-Fi.' : undefined)
		});
		global.push({ id: 'settings', label: 'Settings' });
		return { context, global };
	}

	/** The folder the map or list has open, when it is a real folder that can take a new one. */
	openFolder(): NodeId {
		if (this.tab !== 'folders') return NO_NODE;
		const root = this.nav().root;
		return this.tree().flags[root] & FLAG_VIRTUAL ? NO_NODE : root;
	}

	isInstallable(src: NodeId): boolean {
		const tree = this.model.tree;
		if (!tree.isDir[src]) return isVpk(tree.name[src]);
		return isAppFolder(tree, src) && !isInstalledFolder(tree, src);
	}

	hasSfo(src: NodeId): boolean {
		const tree = this.model.tree;
		if (!tree.isDir[src]) return tree.name[src].toLowerCase() === 'param.sfo';
		return isAppFolder(tree, src) || (isInstalledFolder(tree, src) && paramSfoOf(tree, src) >= 0);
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
			case 'copy':
			case 'move':
				this.closeOverlay();
				this.openDest(itemId, this.sources(this.opTargets(id)));
				break;
			case 'rename':
				this.closeOverlay();
				this.openName('rename', this.source(id));
				break;
			case 'newfolder':
				this.closeOverlay();
				this.openName('folder', this.openFolder());
				break;
			case 'extracthere':
				this.overlays = [
					{ kind: 'extract', target: this.source(id), stage: { state: 'confirm' }, choice: 'both' }
				];
				break;
			case 'extractto':
				this.closeOverlay();
				this.openDest('extract', [this.source(id)]);
				break;
			case 'install':
				this.closeOverlay();
				this.openInstall(this.source(id));
				break;
			case 'sfo':
				this.closeOverlay();
				this.openSfo(this.source(id));
				break;
			case 'ftp':
				this.openFtp('lan');
				break;
			case 'tailnet':
				if (this.ftp) this.openFtp('tailnet');
				else {
					this.closeOverlay();
					this.openTailnet('ftp');
				}
				break;
			case 'usb':
				return;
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
			case 'sort':
				this.setSort(this.sortKey, !this.isSortReversed);
				break;
			case 'rescan':
				this.rescan();
				break;
			case 'export': {
				this.closeOverlay();
				if (this.usbBlock('ux0')) return this.say(this.usbBlock('ux0')!);
				const date = new Date().toISOString().slice(0, 10);
				this.say(`Saved ux0:data/VitDirStat/reports/${date}.md and ${date}.csv.`);
				break;
			}
			case 'settings':
				this.overlays = [{ kind: 'settings', index: 1, editing: null }];
				break;
		}
	}

	/** Left and right change the device or the sort on their rows, and otherwise jump between the two columns. */
	private menuSideways(o: Extract<Overlay, { kind: 'menu' }>, btn: 'left' | 'right'): void {
		const { context, global } = this.menuItems(o);
		const items = [...context, ...global];
		if (items[o.index]?.id === 'sort') {
			const n = SORT_KEYS.length;
			const i = SORT_KEYS.indexOf(this.sortKey);
			return this.setSort(SORT_KEYS[(i + (btn === 'left' ? -1 : 1) + n) % n], false);
		}
		if (items[o.index]?.id === 'device') {
			const n = this.deviceChoices().length;
			o.device = (o.device + (btn === 'left' ? -1 : 1) + n) % n;
			return;
		}
		const isLeft = o.index < context.length;
		if (isLeft && global.length > 0)
			o.index = context.length + Math.min(o.index, global.length - 1);
		else if (!isLeft && context.length > 0)
			o.index = Math.min(o.index - context.length, context.length - 1);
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
			{ key: 'h-files', kind: 'heading', label: 'File operations', value: '' },
			{
				key: 'expert',
				kind: 'choice',
				label: 'Expert mode',
				value: this.isExpertMode ? 'On' : 'Off'
			},
			{ key: 'h-connect', kind: 'heading', label: 'Connections', value: '' },
			{
				key: 'ftpopen',
				kind: 'choice',
				label: 'FTP sign-in',
				value: this.isFtpOpen ? 'Open, no PIN' : 'PIN'
			},
			{
				key: 'ftpport',
				kind: 'choice',
				label: 'FTP port',
				value: String(this.ftpPort)
			},
			{
				key: 'tailnet',
				kind: 'choice',
				label: 'Tailvita MCP',
				value: !this.sim.isFirmwareSupported
					? 'Not on 3.74'
					: !this.daemonVersion
						? 'Set up'
						: this.needsAppUpdate
							? 'Update VitDirStat first'
							: this.daemonVersion !== this.latestVersion
								? 'Update'
								: this.isSignedIn
									? 'Signed in'
									: 'Signed out',
				isLocked: !this.sim.isFirmwareSupported
			}
		];
		if (this.sim.isFirmwareSupported)
			rows.push({
				key: 'companion',
				kind: 'choice',
				label: 'VitaCompanion over Tailnet',
				value: this.isCompanionShared ? 'On' : this.sim.isCompanionRunning ? 'Off' : 'Set up'
			});
		rows.push({ key: 'h-categories', kind: 'heading', label: 'Categories', value: '' });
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
			case 'expert':
				if (this.isExpertMode) {
					this.isExpertMode = false;
					this.say('Expert mode is off, so locked items are locked again.');
				} else this.openOverlay({ kind: 'expert', index: 0 });
				return;
			case 'ftpport': {
				const i = FTP_PORTS.indexOf(this.ftpPort);
				const step = dir === -1 ? -1 : 1;
				this.ftpPort = FTP_PORTS[(i + step + FTP_PORTS.length) % FTP_PORTS.length];
				return;
			}
			case 'ftpopen':
				this.isFtpOpen = !this.isFtpOpen;
				return;
			case 'tailnet':
				if (row.isLocked) return;
				if (this.daemonVersion) this.openOverlay({ kind: 'tailnetmanage', index: 0 });
				else if (this.tailnetBlock()) this.say(this.tailnetBlock()!);
				else this.openTailnet('settings');
				return;
			case 'companion':
				this.changeCompanion();
				return;
			case 'usbdevice':
				this.stepUsbDevice(dir === -1 ? -1 : 1);
				return;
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
		if (this.isRestarting) return;
		const o = this.topOverlay();
		if (o) return this.pressOverlay(o, btn);
		switch (btn) {
			case 'triangle':
				return this.cycleView();
			case 'l':
			case 'r':
				if (this.view() === 'map') return this.setTab(btn === 'l' ? 'folders' : 'library');
				return this.pressSort(btn);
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
				return set(index - LIST_PAGE_ROWS);
			case 'right':
				return set(index + LIST_PAGE_ROWS);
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
		if (!(tree.isDir[id] && tree.children[id].length > 0))
			return this.openOverlay({ kind: 'details', target: id });
		this.goTo(id);
		// a list stays a list until △ changes the view
		this.views[this.tab] = 'largest';
		this.nav().list = 0;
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
		if (o.kind === 'menu' && (btn === 'left' || btn === 'right')) return this.menuSideways(o, btn);
		switch (o.kind) {
			case 'menu': {
				const { context, global } = this.menuItems(o);
				const items = [...context, ...global];
				if (btn === 'up') o.index = (o.index - 1 + items.length) % items.length;
				else if (btn === 'down') o.index = (o.index + 1) % items.length;
				else if (btn === 'cross' && items[o.index]) this.runMenu(items[o.index].id);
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
				if (o.stage.state === 'running') return;
				if (o.stage.state === 'failed') {
					if (btn === 'cross' || btn === 'circle') this.closeOverlay();
					return;
				}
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
			case 'dest': {
				const last = this.destFolders(o).length + 1;
				if (btn === 'up') o.index = Math.max(0, o.index - 1);
				else if (btn === 'down') o.index = Math.min(last, o.index + 1);
				else if (btn === 'left' || btn === 'l') this.setDestDevice(o, -1);
				else if (btn === 'right' || btn === 'r') this.setDestDevice(o, 1);
				else if (btn === 'cross') this.pickDest(o, o.index);
				else if (btn === 'triangle') this.runDest(o);
				else if (btn === 'circle') this.destUp(o);
				return;
			}
			case 'name':
				if (o.isKeyboardOpen) {
					if (btn === 'circle') o.isKeyboardOpen = false;
					return;
				}
				if (btn === 'up' || btn === 'down') o.index = btn === 'up' ? 0 : 1;
				else if (btn === 'cross') {
					if (o.index === 0) o.isKeyboardOpen = true;
					else this.finishName(o);
				} else if (btn === 'circle') this.closeOverlay();
				return;
			case 'extract':
			case 'install':
				if (o.stage.state === 'running') {
					if (btn === 'circle') this.cancelJob();
				} else if (o.stage.state === 'failed') {
					if (btn === 'cross' || btn === 'circle') this.closeOverlay();
				} else if (btn === 'circle') this.closeOverlay();
				else if (btn === 'cross') {
					if (o.kind === 'extract') this.runExtractHere(o);
					else this.runInstall(o);
				} else if (o.kind === 'extract' && (btn === 'left' || btn === 'right'))
					o.choice = o.choice === 'both' ? 'replace' : 'both';
				return;
			case 'sfo':
				if (btn === 'up') o.index = Math.max(0, o.index - 1);
				else if (btn === 'down') o.index = Math.min(o.rows.length - 1, o.index + 1);
				else if (btn === 'cross' || btn === 'circle') this.closeOverlay();
				return;
			case 'progress':
				if (btn === 'circle') this.cancelJob();
				return;
			case 'conflict': {
				const choices: ConflictChoice[] = ['replace', 'both', 'skip'];
				const item = this.conflictItem();
				const lowest = item && this.replaceBlock(item) ? 1 : 0;
				if (btn === 'up') o.index = Math.max(lowest, o.index - 1);
				else if (btn === 'down') o.index = Math.min(choices.length - 1, o.index + 1);
				else if (btn === 'square') o.isForAll = !o.isForAll;
				else if (btn === 'cross') this.resolveConflict(choices[o.index], o.isForAll);
				else if (btn === 'circle') this.resolveConflict('skip', o.isForAll);
				return;
			}
			case 'summary':
				if (o.recovery) {
					if (btn === 'left' || btn === 'up') o.index = 0;
					else if (btn === 'right' || btn === 'down') o.index = 1;
					else if (btn === 'cross') this.resolveRecovery(o.index === 0);
					return;
				}
				if (btn === 'cross' || btn === 'circle') this.closeOverlay();
				return;
			case 'expert':
				if (btn === 'up') o.index = 0;
				else if (btn === 'down') o.index = 1;
				else if (btn === 'cross') {
					if (o.index === 1) this.startHold();
					else this.closeOverlay();
				} else if (btn === 'circle') this.closeOverlay();
				return;
			case 'ftp':
				if (btn === 'cross' || btn === 'circle') this.closeOverlay();
				return;
			case 'tailnet':
				if (o.stage.state === 'installing') return;
				if (btn === 'circle') this.closeOverlay();
				else if (btn === 'cross' && o.stage.state === 'confirm') this.installDaemon();
				else if (btn === 'cross' && o.stage.state === 'failed') this.retryTailnet();
				return;
			case 'tailnetmanage': {
				const rows = this.tailnetActions();
				if (btn === 'up') o.index = Math.max(0, o.index - 1);
				else if (btn === 'down') o.index = Math.min(rows.length - 1, o.index + 1);
				else if (btn === 'cross') this.runTailnetAction(rows[o.index].id);
				else if (btn === 'circle') this.closeOverlay();
				return;
			}
			case 'ask':
				if (btn === 'cross') this.runAsk(o.action);
				else if (btn === 'circle') this.dismissAsk(o.action);
				return;
			case 'link':
				if (btn === 'cross' && o.canRestart) this.askRestart();
				else if (btn === 'circle') this.closeLink();
				return;
			case 'ftpstop':
				if (btn === 'cross') this.stopFtp();
				else if (btn === 'circle') this.closeOverlay();
				return;
			case 'usb':
				if (btn === 'cross' || btn === 'circle') this.dismissUsb();
				return;
			case 'usbstop':
				if (btn === 'cross') this.stopUsb();
				else if (btn === 'circle') this.closeOverlay();
				return;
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
