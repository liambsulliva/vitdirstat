import type { Button } from './app.svelte';

/** The spec's keyboard map for the mockup. */
export const KEY_MAP: Record<string, Button> = {
	ArrowUp: 'up',
	ArrowDown: 'down',
	ArrowLeft: 'left',
	ArrowRight: 'right',
	z: 'cross',
	x: 'circle',
	s: 'triangle',
	a: 'square',
	q: 'l',
	w: 'r',
	Shift: 'select',
	Enter: 'start'
};

export const KEY_LEGEND: [string, string][] = [
	['Arrows', 'D-pad'],
	['Z', '×'],
	['X', '○'],
	['S', '△'],
	['A', '□'],
	['Q', 'L'],
	['W', 'R'],
	['Shift', 'Select'],
	['Enter', 'Start']
];

export function buttonFor(e: KeyboardEvent): Button | undefined {
	return KEY_MAP[e.key.length === 1 ? e.key.toLowerCase() : e.key];
}
