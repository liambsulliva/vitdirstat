import type { CategoryId } from './categories';
import { DATA_FOLDERS, HOMEBREW_TITLES, type TitleKind } from './rules';
import { NO_NODE, type NodeId, type Tree } from './tree';

/** One `param.sfo`, as the scanner reports it in `titles.json`. */
export interface TitleRecord {
	titleId: string;
	device: string;
	kind: 'app' | 'patch';
	TITLE: string;
	STITLE: string;
	CATEGORY: string;
	CONTENT_ID: string;
	APP_VER: string;
}

export interface Title {
	key: string;
	titleId: string;
	name: string;
	kind: TitleKind;
	sfoCategory: string;
	contentId: string;
	appVer: string;
	devices: string[];
	hasApp: boolean;
	category: CategoryId;
	subtype: string;
}

export type TitleTable = Map<string, Title>;

export interface OwnerMatch {
	key: string;
	confidence: number;
}

const RETAIL_ID = /^(PCS[A-H]\d{5}|V[CL](JS|JM|AS)\d{5})$/;
const FIRST_PARTY_ID = /^PCSI\d{5}$/;
const SYSTEM_ID = /^NPXS\d{5}$/;
const PS1_ID = /^(S[CL][UEPJAK][SMDT]|NP[A-Z][EFIJ])\d{5}$/;
const PSP_ID = /^(U[CL][UEJAKH][SMDTB]|NP[A-Z][GHXZ])\d{5}$/;

function titleCategory(t: Omit<Title, 'category' | 'subtype'>): [CategoryId, string] {
	const hb = HOMEBREW_TITLES.find((h) => h.titleId === t.titleId);
	if (hb) return [hb.category, hb.subtype];
	const data = DATA_FOLDERS.find((d) => d.titleId === t.titleId);
	if (data) return [data.category, data.subtype];
	switch (t.kind) {
		case 'bubble':
			return ['apps', 'bubble'];
		case 'retail':
		case 'card':
			return t.sfoCategory === 'gd' || t.sfoCategory === 'gp'
				? ['games', 'vita']
				: ['apps', 'hbapp'];
		case 'firstparty':
			return ['apps', 'hbapp'];
		case 'system':
			return ['system', 'files'];
		case 'psm':
			return ['games', 'psm'];
		case 'psp':
			return ['games', 'psp'];
		case 'ps1':
			return ['games', 'ps1'];
		default:
			return ['apps', 'hbapp'];
	}
}

function makeTitle(fields: Omit<Title, 'category' | 'subtype'>): Title {
	const [category, subtype] = titleCategory(fields);
	return { ...fields, category, subtype };
}

function childPath(tree: Tree, from: NodeId, parts: string[]): NodeId {
	let n = from;
	for (const p of parts) {
		if (n === NO_NODE) return NO_NODE;
		n = tree.findChild(n, p);
	}
	return n;
}

/** Structural signals for `app/<TID>`, most reliable first. */
function appKind(
	tree: Tree,
	roots: NodeId[],
	app: NodeId,
	titleId: string,
	contentId: string
): TitleKind {
	if (app !== NO_NODE && tree.findChild(app, 'menucolor.bin') !== NO_NODE) return 'bubble';
	if (contentId.startsWith('HB0001-')) return 'homebrew';
	if (app !== NO_NODE && tree.findChild(app, 'sce_pfs') !== NO_NODE) return 'retail';
	if (roots.some((r) => childPath(tree, r, ['license', 'app', titleId]) !== NO_NODE))
		return 'retail';
	if (RETAIL_ID.test(titleId)) return 'retail';
	if (FIRST_PARTY_ID.test(titleId)) return 'firstparty';
	if (SYSTEM_ID.test(titleId)) return 'system';
	return 'homebrew';
}

/** Builds the title table from `param.sfo` records and folder structure on every device. */
export function buildTitles(tree: Tree, records: TitleRecord[], roots: NodeId[]): TitleTable {
	const table: TitleTable = new Map();
	const rootOf = (device: string) => roots.find((r) => tree.device[r] === device) ?? NO_NODE;

	for (const r of records.filter((rec) => rec.kind === 'app')) {
		const app = childPath(tree, rootOf(r.device), ['app', r.titleId]);
		const existing = table.get(r.titleId);
		if (existing) {
			if (!existing.devices.includes(r.device)) existing.devices.push(r.device);
			continue;
		}
		table.set(
			r.titleId,
			makeTitle({
				key: r.titleId,
				titleId: r.titleId,
				name: r.STITLE || r.TITLE,
				kind: appKind(tree, roots, app, r.titleId, r.CONTENT_ID),
				sfoCategory: r.CATEGORY,
				contentId: r.CONTENT_ID,
				appVer: r.APP_VER,
				devices: [r.device],
				hasApp: true
			})
		);
	}

	for (const r of records.filter((rec) => rec.kind === 'patch')) {
		const existing = table.get(r.titleId);
		if (existing) {
			if (!existing.devices.includes(r.device)) existing.devices.push(r.device);
			existing.appVer = r.APP_VER;
			continue;
		}
		table.set(
			r.titleId,
			makeTitle({
				key: r.titleId,
				titleId: r.titleId,
				name: r.STITLE || r.TITLE,
				kind: 'card',
				sfoCategory: 'gd',
				contentId: r.CONTENT_ID,
				appVer: r.APP_VER,
				devices: [r.device],
				hasApp: false
			})
		);
	}

	for (const root of roots) {
		const device = tree.device[root];
		const add = (titleId: string, key: string, name: string, kind: TitleKind, hasApp: boolean) => {
			const existing = table.get(key);
			if (existing) {
				if (!existing.devices.includes(device)) existing.devices.push(device);
				return;
			}
			table.set(
				key,
				makeTitle({
					key,
					titleId,
					name,
					kind,
					sfoCategory: '',
					contentId: '',
					appVer: '',
					devices: [device],
					hasApp
				})
			);
		};

		const apps = childPath(tree, root, ['app']);
		if (apps !== NO_NODE) {
			for (const c of tree.children[apps]) {
				const id = tree.name[c].toUpperCase();
				if (!table.has(id)) add(id, id, id, appKind(tree, roots, c, id, ''), true);
			}
		}
		const psm = childPath(tree, root, ['psm']);
		if (psm !== NO_NODE) {
			for (const c of tree.children[psm])
				add(tree.name[c], tree.name[c], tree.name[c], 'psm', true);
		}
		const games = childPath(tree, root, ['pspemu', 'PSP', 'GAME']);
		if (games !== NO_NODE) {
			for (const c of tree.children[games]) {
				const id = tree.name[c].toUpperCase();
				const kind = PS1_ID.test(id) ? 'ps1' : PSP_ID.test(id) ? 'psp' : null;
				if (kind) add(id, `psp:${id}`, id, kind, false);
			}
		}
		const isos = childPath(tree, root, ['pspemu', 'ISO']);
		if (isos !== NO_NODE) {
			for (const c of tree.children[isos]) {
				if (tree.isDir[c]) continue;
				add('', `iso:${tree.path(c)}`, tree.name[c].replace(/\.[^.]+$/, ''), 'psp', false);
			}
		}
	}

	for (const d of DATA_FOLDERS) {
		if (d.titleId && table.has(d.titleId)) continue;
		const key = `data:${d.folder.toLowerCase()}`;
		table.set(
			key,
			makeTitle({
				key,
				titleId: d.titleId ?? '',
				name: d.name,
				kind: 'data',
				sfoCategory: '',
				contentId: '',
				appVer: '',
				devices: [],
				hasApp: false
			})
		);
	}
	return table;
}

function normalise(s: string): string {
	return s.toLowerCase().replace(/[^a-z0-9]/g, '');
}

/** Owner of a `ux0:data/<folder>`: the table, then a folder named after a title ID, then a fuzzy name match. */
export function resolveDataOwner(folder: string, titles: TitleTable): OwnerMatch | null {
	const known = DATA_FOLDERS.find((d) => d.folder.toLowerCase() === folder.toLowerCase());
	if (known) {
		const key =
			known.titleId && titles.has(known.titleId)
				? known.titleId
				: `data:${known.folder.toLowerCase()}`;
		return { key, confidence: 1 };
	}
	const upper = folder.toUpperCase();
	if (titles.get(upper)?.hasApp) return { key: upper, confidence: 1 };

	const f = normalise(folder);
	if (f.length < 4) return null;
	let best: OwnerMatch | null = null;
	for (const t of titles.values()) {
		if (!t.hasApp) continue;
		const n = normalise(t.name);
		if (n.length < 4) continue;
		const [short, long] = n.length <= f.length ? [n, f] : [f, n];
		if (!long.includes(short)) continue;
		const confidence = short.length / long.length;
		if (confidence >= 0.5 && (!best || confidence > best.confidence))
			best = { key: t.key, confidence };
	}
	return best;
}

export function resolvePspOwner(id: string, titles: TitleTable): OwnerMatch | null {
	const key = `psp:${id.slice(0, 9).toUpperCase()}`;
	return titles.has(key) ? { key, confidence: 1 } : null;
}
