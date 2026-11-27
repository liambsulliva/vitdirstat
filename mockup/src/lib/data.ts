import type { Snapshot, TitleRecord } from '../core';

const local = import.meta.glob<unknown>('../../data/local/*.json', {
	eager: true,
	import: 'default'
});
const fixture = import.meta.glob<unknown>('../data/*.json', { eager: true, import: 'default' });

export interface LoadedData {
	snapshots: Snapshot[];
	titles: TitleRecord[];
	isLocal: boolean;
}

/** Devices in switcher order. ur0 is shown but locked; system devices are never shown. */
export const DEVICE_ORDER = ['ux0', 'uma0', 'imc0', 'xmc0', 'grw0', 'ur0'];

function pick(files: Record<string, unknown>): LoadedData | null {
	const snapshots: Snapshot[] = [];
	let titles: TitleRecord[] = [];
	for (const [path, value] of Object.entries(files)) {
		const name = path.slice(path.lastIndexOf('/') + 1);
		if (name === 'titles.json') titles = value as TitleRecord[];
		else if (/^tree-\w+\.json$/.test(name)) snapshots.push(value as Snapshot);
	}
	const shown = snapshots.filter((s) => DEVICE_ORDER.includes(s.device));
	if (shown.length === 0) return null;
	shown.sort((a, b) => DEVICE_ORDER.indexOf(a.device) - DEVICE_ORDER.indexOf(b.device));
	return { snapshots: shown, titles, isLocal: false };
}

/** A local snapshot of a real card, when present, replaces the fixture. */
export function loadData(): LoadedData {
	const real = pick(local);
	if (real) return { ...real, isLocal: true };
	return pick(fixture)!;
}

const GiB = 1024 ** 3;

/** With no device info, assume the smallest common card size that holds what was scanned. */
export function estimateTotal(scanned: number): number {
	let size = 4 * GiB;
	while (size < scanned * 1.02) size *= 2;
	return size;
}
