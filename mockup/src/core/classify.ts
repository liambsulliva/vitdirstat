import { CATEGORIES, OTHER, categoryIndex, subtypeIndex, type CategoryId } from './categories';
import { compileGlob, matchGlob, type GlobMatch } from './glob';
import { PROTECTION_RANK, PROTECTIONS, type Part, type Protection, type Rule } from './rules';
import { resolveDataOwner, resolvePspOwner, type OwnerMatch, type TitleTable } from './titles';
import { FLAG_PLACEHOLDER, FLAG_VIRTUAL, NO_NODE, type NodeId, type Tree } from './tree';

export const RULE_NONE = -1;
export const RULE_OVERRIDE = -2;

export interface Override {
	category: CategoryId;
	subtype?: string;
}

export interface ClassifyOptions {
	rules: Rule[];
	isRuleEnabled: (id: string) => boolean;
	isCategoryEnabled: (id: CategoryId) => boolean;
	/** Per-folder or per-file overrides from "Reclassify as…", keyed by path. */
	overrides: Map<string, Override>;
}

export interface Classification {
	cat: Int8Array;
	sub: Int8Array;
	/** Index into PROTECTIONS, after folders take the strictest level found inside them. */
	prot: Int8Array;
	/** Rule that decided the category, or RULE_NONE / RULE_OVERRIDE. */
	rule: Int16Array;
	/** Rule that decided the protection of `protFrom`. */
	protRule: Int16Array;
	/** Node whose own rules set the protection; differs from the node when a folder inherits it. */
	protFrom: Int32Array;
	owner: (string | null)[];
	part: (Part | null)[];
	confidence: Float32Array;
}

const compiled = new WeakMap<Rule, RegExp[]>();

function globsOf(rule: Rule): RegExp[] {
	let res = compiled.get(rule);
	if (!res) {
		res = (rule.glob ?? []).map(compileGlob);
		compiled.set(rule, res);
	}
	return res;
}

function extOf(name: string): string {
	const dot = name.lastIndexOf('.');
	return dot <= 0 ? '' : name.slice(dot + 1).toLowerCase();
}

function ownerFor(
	rule: Rule,
	m: GlobMatch,
	tree: Tree,
	id: NodeId,
	titles: TitleTable
): OwnerMatch | null {
	switch (rule.owner) {
		case 'tid':
		case 'save':
			return m.tid && titles.has(m.tid) ? { key: m.tid, confidence: 1 } : null;
		case 'psp':
			return m.tid ? resolvePspOwner(m.tid, titles) : null;
		case 'data':
			return m.dir ? resolveDataOwner(m.dir, titles) : null;
		case 'file':
			return tree.isDir[id] ? null : { key: `iso:${tree.path(id)}`, confidence: 1 };
		default:
			return null;
	}
}

function matchRule(
	rule: Rule,
	tree: Tree,
	id: NodeId,
	path: string,
	titles: TitleTable
): GlobMatch | null {
	const isDir = tree.isDir[id];
	if (rule.filesOnly && isDir) return null;
	if (rule.ext && (isDir || !rule.ext.includes(extOf(tree.name[id])))) return null;
	let m: GlobMatch = {};
	const globs = globsOf(rule);
	if (globs.length > 0) {
		let hit: GlobMatch | null = null;
		for (const re of globs) {
			hit = matchGlob(re, path);
			if (hit) break;
		}
		if (!hit) return null;
		if (hit.dir && !isDir && path.endsWith(`/${hit.dir}`)) return null;
		m = hit;
	}
	if (rule.titleKind) {
		const t = m.tid ? titles.get(m.tid) : undefined;
		if (!t || !rule.titleKind.includes(t.kind)) return null;
	}
	if (rule.titleId && !(m.tid && new RegExp(rule.titleId).test(m.tid))) return null;
	if (rule.sfoCategory) {
		const t = m.tid ? titles.get(m.tid) : undefined;
		if (!t || !rule.sfoCategory.includes(t.sfoCategory)) return null;
	}
	if (rule.owned !== undefined) {
		const source = rule.owner ?? (m.dir ? 'data' : 'tid');
		const owner = ownerFor({ ...rule, owner: source }, m, tree, id, titles);
		if ((owner !== null) !== rule.owned) return null;
	}
	return m;
}

function overrideFor(tree: Tree, id: NodeId, overrides: Map<string, Override>): Override | null {
	if (overrides.size === 0) return null;
	for (let n = id; n !== NO_NODE; n = tree.parent[n]) {
		if (tree.flags[n] & FLAG_VIRTUAL) break;
		const o = overrides.get(tree.path(n));
		if (o) return o;
	}
	return null;
}

/** Runs the ordered rules over every node. The first category match wins; the strictest protection wins. */
export function classify(tree: Tree, titles: TitleTable, opts: ClassifyOptions): Classification {
	const n = tree.length;
	const out: Classification = {
		cat: new Int8Array(n).fill(OTHER),
		sub: new Int8Array(n).fill(-1),
		prot: new Int8Array(n).fill(PROTECTION_RANK.caution),
		rule: new Int16Array(n).fill(RULE_NONE),
		protRule: new Int16Array(n).fill(RULE_NONE),
		protFrom: new Int32Array(n),
		owner: new Array<string | null>(n).fill(null),
		part: new Array<Part | null>(n).fill(null),
		confidence: new Float32Array(n)
	};
	const rules = opts.rules.filter((r) => opts.isRuleEnabled(r.id));
	const ruleIndex = rules.map((r) => opts.rules.indexOf(r));

	for (let id = 0; id < n; id++) {
		out.protFrom[id] = id;
		if (tree.flags[id] & (FLAG_VIRTUAL | FLAG_PLACEHOLDER)) continue;
		const path = tree.path(id);
		let catDone = false;
		let ownerDone = false;
		let protRank = -1;

		const override = overrideFor(tree, id, opts.overrides);
		if (override && opts.isCategoryEnabled(override.category)) {
			const c = categoryIndex(override.category);
			out.cat[id] = c;
			out.sub[id] = subtypeIndex(c, override.subtype);
			out.rule[id] = RULE_OVERRIDE;
			catDone = true;
		}

		for (let i = 0; i < rules.length; i++) {
			const rule = rules[i];
			const m = matchRule(rule, tree, id, path, titles);
			if (!m) continue;
			if (rule.protection && PROTECTION_RANK[rule.protection] > protRank) {
				protRank = PROTECTION_RANK[rule.protection];
				out.protRule[id] = ruleIndex[i];
			}
			const owner = !ownerDone && rule.owner ? ownerFor(rule, m, tree, id, titles) : null;
			if (owner) {
				out.owner[id] = owner.key;
				out.part[id] = rule.part ?? null;
				out.confidence[id] = owner.confidence;
				ownerDone = true;
			}
			if (catDone || !rule.category) continue;
			let catId: CategoryId;
			let subId: string | undefined;
			if (rule.category === 'owner') {
				const t = owner ? titles.get(owner.key) : m.tid ? titles.get(m.tid) : undefined;
				if (!t) continue;
				catId = t.category;
				subId = t.subtype;
			} else {
				catId = rule.category;
				subId = rule.subtype;
			}
			if (!opts.isCategoryEnabled(catId)) continue;
			const c = categoryIndex(catId);
			out.cat[id] = c;
			out.sub[id] = subtypeIndex(c, subId);
			out.rule[id] = ruleIndex[i];
			catDone = true;
		}
		if (protRank >= 0) out.prot[id] = protRank;
	}

	// A folder is as protected as the strictest thing inside it.
	for (let id = n - 1; id >= 0; id--) {
		const p = tree.parent[id];
		if (p < 0) continue;
		if (out.prot[id] > out.prot[p]) {
			out.prot[p] = out.prot[id];
			out.protFrom[p] = out.protFrom[id];
		}
	}
	return out;
}

export function protectionOf(cls: Classification, id: NodeId): Protection {
	return PROTECTIONS[cls.prot[id]];
}

export function categoryLabel(cat: number, sub: number): string {
	const c = CATEGORIES[cat];
	return sub >= 0 ? `${c.name} › ${c.subtypes[sub].name}` : c.name;
}
