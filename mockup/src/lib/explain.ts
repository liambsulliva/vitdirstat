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
	/** "Locked.", "Uninstall only.", "Caution." or "" for safe items. */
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
	const lead =
		level === 'never'
			? 'Locked.'
			: level === 'managed'
				? 'Uninstall only.'
				: level === 'caution'
					? 'Caution.'
					: '';
	let text = rule?.explain ?? '';
	if (level === 'managed' && !rule?.explain)
		text =
			'Uninstall removes it through the system, so LiveArea and the app database stay in step.';
	if (level === 'caution' && !text) text = 'There is no undo once it is deleted.';
	if (level === 'safe') text = 'Safe to delete. Nothing depends on it.';
	return {
		level,
		lead,
		holds: from !== id ? pathOf(from) : null,
		category: categoryLabel(names, cls.cat[from], cls.sub[from]),
		rule: rule?.id ?? null,
		text
	};
}

export function noteSentence(note: ProtectionNote): string {
	const where = note.holds ? `It holds ${note.holds}, which is ${note.category}` : note.category;
	const rule = note.rule ? ` (rule ${note.rule})` : '';
	return `${note.lead} ${where}${rule}. ${note.text}`.trim();
}
