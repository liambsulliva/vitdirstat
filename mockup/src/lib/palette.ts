import { CATEGORIES, PALETTE_SIZE, PALETTE_STRIDE, PALETTE_UNSCANNED } from '../core';

export type Theme = 'dark' | 'light';

export interface ThemeTokens {
	bg: string;
	fg: string;
	fgMuted: string;
	border: string;
	card: string;
	greyed: string;
	unscanned: string;
	tileText: string;
	/** Fill of a top-level frame, which also shows through the 1 px gaps between its tiles. */
	panel: string;
	/** Outline of a top-level frame. */
	frame: string;
}

export const TOKENS: Record<Theme, ThemeTokens> = {
	dark: {
		bg: '#0f0f0f',
		fg: '#ffffff',
		fgMuted: '#b5b5b5',
		border: '#333333',
		card: '#151515',
		greyed: '#2b323d',
		unscanned: '#333333',
		tileText: '#0f0f0f',
		panel: '#202832',
		frame: '#8993a1'
	},
	light: {
		bg: '#ffffff',
		fg: '#000000',
		fgMuted: '#3a3a3a',
		border: '#cccccc',
		card: '#f0f0f0',
		greyed: '#cccccc',
		unscanned: '#dddddd',
		tileText: '#ffffff',
		panel: '#e4e8ee',
		frame: '#8993a1'
	}
};

/** Subtype steps alternate lighter and darker around the category colour. */
const STEPS = [0, 1, -1, 2, -2, 3, -3];

function parse(hex: string): [number, number, number] {
	const v = parseInt(hex.slice(1), 16);
	return [(v >> 16) & 255, (v >> 8) & 255, v & 255];
}

function toHex([r, g, b]: number[]): string {
	return '#' + [r, g, b].map((c) => Math.round(c).toString(16).padStart(2, '0')).join('');
}

function mix(hex: string, target: number, amount: number): string {
	return toHex(parse(hex).map((c) => c + (target - c) * amount));
}

export function step(hex: string, n: number): string {
	if (n === 0) return hex;
	return n > 0 ? mix(hex, 255, 0.12 * n) : mix(hex, 0, 0.12 * -n);
}

export function luminance(hex: string): number {
	const [r, g, b] = parse(hex).map((c) => {
		const s = c / 255;
		return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
	});
	return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

export interface Highlight {
	cat: number;
	sub: number;
}

/**
 * The 256-entry palette idea from the Vita renderer, cut down: greying out other types rewrites
 * palette entries and never touches the layout.
 */
export function buildPalette(theme: Theme, highlight: Highlight | null): string[] {
	const t = TOKENS[theme];
	const palette = new Array<string>(PALETTE_SIZE).fill(t.greyed);
	CATEGORIES.forEach((c, ci) => {
		const base = theme === 'dark' ? c.dark : c.light;
		for (let s = -1; s < PALETTE_STRIDE - 1; s++) {
			const index = ci * PALETTE_STRIDE + s + 1;
			const isOn =
				!highlight || (highlight.cat === ci && (highlight.sub < 0 || highlight.sub === s));
			palette[index] = isOn ? (s < 0 ? base : step(base, STEPS[s])) : t.greyed;
		}
	});
	palette[PALETTE_UNSCANNED] = t.unscanned;
	return palette;
}

export function categoryColour(theme: Theme, cat: number, sub = -1): string {
	const c = CATEGORIES[cat];
	const base = theme === 'dark' ? c.dark : c.light;
	return sub < 0 ? base : step(base, STEPS[sub]);
}
