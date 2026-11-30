import {
	CATEGORIES,
	DEFAULT_RULES,
	PROTECTIONS,
	RULE_NONE,
	RULE_OVERRIDE,
	type NodeId,
	type Protection,
	type Tree
} from '../core';
import type { ViewCls } from './app.svelte';

export interface ProtectionNote {
	level: Protection;
	/** The bold start of the note's one sentence, such as "Locked"; "" for safe items. */
	lead: string;
	/** Path of the item inside a folder that passes its protection up, when it is not the item itself. */
	holds: string | null;
	category: string;
	rule: string | null;
	text: string;
}

export function categoryLabel(names: string[], cat: number, sub: number): string {
	const c = CATEGORIES[cat];
	return sub >= 0 ? `${names[cat]} › ${c.subtypes[sub].name}` : names[cat];
}

export function ruleName(index: number): string {
	if (index === RULE_OVERRIDE) return 'override';
	if (index === RULE_NONE) return 'none';
	return DEFAULT_RULES[index].id;
}

/** Names the category, the rule and the consequence, as the spec asks of every lock. */
export function protectionNote(
	tree: Tree,
	cls: ViewCls,
	id: NodeId,
	names: string[],
	pathOf: (id: NodeId) => string = (n) => tree.path(n)
): ProtectionNote {
	const level = PROTECTIONS[cls.prot[id]];
	const from = cls.protFrom[id];
	const ruleIndex = cls.protRule[from] >= 0 ? cls.protRule[from] : cls.rule[from];
	const rule = ruleIndex >= 0 ? DEFAULT_RULES[ruleIndex] : null;
	const [lead, text] = sentence(level, rule?.explain);
	return {
		level,
		lead,
		holds: from !== id ? pathOf(from) : null,
		category: categoryLabel(names, cls.cat[from], cls.sub[from]),
		rule: rule?.id ?? null,
		text
	};
}

/**
 * The note as a bold lead and the rest, which read as one sentence with a space between.
 * `explain` is a clause that follows "because", as the app's `rules::note` takes it.
 */
function sentence(level: Protection, explain?: string): [string, string] {
	if (level === 'never') return explain ? ['Locked', `because ${explain}.`] : ['Locked.', ''];
	if (level === 'managed') {
		return explain
			? ['Use Uninstall', `because ${explain}.`]
			: ['Use Uninstall', 'so LiveArea stays in sync.'];
	}
	if (level === 'caution') {
		return explain
			? ['Deleting it is permanent,', `and ${explain}.`]
			: ['Deleting it is permanent.', ''];
	}
	return ['', 'Safe because nothing depends on it.'];
}

export function noteSentence(note: ProtectionNote): string {
	return `${note.lead} ${note.text}`.trim();
}
