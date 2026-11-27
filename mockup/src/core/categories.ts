export type CategoryId = 'games' | 'apps' | 'media' | 'saves' | 'system' | 'cruft' | 'other';

export interface Subtype {
	id: string;
	name: string;
}

export interface Category {
	id: CategoryId;
	name: string;
	dark: string;
	light: string;
	subtypes: Subtype[];
}

export const CATEGORIES: Category[] = [
	{
		id: 'games',
		name: 'Games',
		dark: '#81d7a5',
		light: '#007a37',
		subtypes: [
			{ id: 'vita', name: 'Vita retail' },
			{ id: 'hbgame', name: 'Homebrew game' },
			{ id: 'psp', name: 'PSP' },
			{ id: 'ps1', name: 'PS1' },
			{ id: 'rom', name: 'ROM' },
			{ id: 'port', name: 'Port' },
			{ id: 'psm', name: 'PSM' }
		]
	},
	{
		id: 'apps',
		name: 'Apps',
		dark: '#7baeff',
		light: '#1f4fff',
		subtypes: [
			{ id: 'hbapp', name: 'Homebrew app' },
			{ id: 'emulator', name: 'Emulator' },
			{ id: 'bubble', name: 'Adrenaline bubble' },
			{ id: 'plugin', name: 'Plugin' },
			{ id: 'theme', name: 'Theme' },
			{ id: 'unowned', name: 'Unowned data' }
		]
	},
	{
		id: 'media',
		name: 'Media',
		dark: '#e99af7',
		light: '#c800e0',
		subtypes: [
			{ id: 'video', name: 'Video' },
			{ id: 'music', name: 'Music' },
			{ id: 'pictures', name: 'Pictures' }
		]
	},
	{
		id: 'saves',
		name: 'Saves',
		dark: '#f5cf77',
		light: '#957000',
		subtypes: [
			{ id: 'vita', name: 'Vita save' },
			{ id: 'psp', name: 'PSP save' },
			{ id: 'state', name: 'Savestate' }
		]
	},
	{
		id: 'system',
		name: 'System',
		dark: '#cea580',
		light: '#5c3a21',
		subtypes: [
			{ id: 'licence', name: 'Licence' },
			{ id: 'plugins', name: 'Plugins' },
			{ id: 'database', name: 'Database' },
			{ id: 'files', name: 'System files' }
		]
	},
	{
		id: 'cruft',
		name: 'Cruft',
		dark: '#ffa581',
		light: '#e8360a',
		subtypes: [
			{ id: 'temp', name: 'Temp' },
			{ id: 'dump', name: 'Crash dump' },
			{ id: 'partial', name: 'Partial download' },
			{ id: 'installer', name: 'Installer' },
			{ id: 'orphan', name: 'Orphan' }
		]
	},
	{ id: 'other', name: 'Other', dark: '#8a8a8a', light: '#5a5a5a', subtypes: [] }
];

export const CATEGORY_COUNT = CATEGORIES.length;
export const OTHER = CATEGORY_COUNT - 1;
/** Palette slots per category: the base colour plus up to seven subtype steps. */
export const PALETTE_STRIDE = 8;
/** Palette slot for the "not scanned yet" block. */
export const PALETTE_UNSCANNED = CATEGORY_COUNT * PALETTE_STRIDE;
export const PALETTE_SIZE = PALETTE_UNSCANNED + 1;

export function categoryIndex(id: CategoryId): number {
	return CATEGORIES.findIndex((c) => c.id === id);
}

export function subtypeIndex(cat: number, id: string | undefined): number {
	if (id === undefined) return -1;
	return CATEGORIES[cat].subtypes.findIndex((s) => s.id === id);
}

export function paletteIndex(cat: number, sub: number): number {
	return cat * PALETTE_STRIDE + (sub < 0 ? 0 : sub + 1);
}
