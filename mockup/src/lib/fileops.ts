import { NO_NODE, formatSize, type NodeId, type TitleTable, type Tree } from '../core';
import type { Job } from './app.svelte';

export type FileOp = 'copy' | 'move' | 'delete' | 'extract' | 'install' | 'rename' | 'folder';
export type ConflictChoice = 'replace' | 'both' | 'skip';
export type TailnetState = 'none' | 'stopped' | 'signedout' | 'offline' | 'running';
export type SimOutcome = 'normal' | 'conflict' | 'failure';

const ARCHIVE = /\.(zip|7z|rar|tar|gz|tgz|bz2|tbz2?|xz|txz|lzma|zst)$/i;
const VPK = /\.vpk$/i;
/** The characters the Vita's file system refuses in a name. */
const BAD_NAME = /[\\/:*?"<>|]/;

export const OP_VERB: Record<FileOp, { doing: string; done: string; noun: string }> = {
	copy: { doing: 'Copying', done: 'Copied', noun: 'Copy' },
	move: { doing: 'Moving', done: 'Moved', noun: 'Move' },
	delete: { doing: 'Deleting', done: 'Deleted', noun: 'Delete' },
	extract: { doing: 'Extracting', done: 'Extracted', noun: 'Extract' },
	install: { doing: 'Installing', done: 'Installed', noun: 'Install' },
	rename: { doing: 'Renaming', done: 'Renamed', noun: 'Rename' },
	folder: { doing: 'Making', done: 'Made', noun: 'New folder' }
};

export const FAIL_REASON: Record<FileOp, string> = {
	copy: "The card couldn't read it (error 0x80010005).",
	move: "The card couldn't read it (error 0x80010005), so it stayed where it was.",
	delete: 'Close the app that has it open, then try again.',
	extract: 'The archive failed its CRC check, so nothing was kept.',
	install: 'The promoter refused it with error 0x80870004.',
	rename: 'Close the app that has it open, then try again.',
	folder: 'The card is read-only.'
};

export function isArchive(name: string): boolean {
	return ARCHIVE.test(name) && !VPK.test(name);
}

export function isVpk(name: string): boolean {
	return VPK.test(name);
}

export function stem(name: string): string {
	const dot = name.toLowerCase().endsWith('.tar.gz') ? name.length - 7 : name.lastIndexOf('.');
	return dot > 0 ? name.slice(0, dot) : name;
}

/** `sce_sys/param.sfo` under a folder, or NO_NODE. */
export function paramSfoOf(tree: Tree, id: NodeId): NodeId {
	if (!tree.isDir[id]) return NO_NODE;
	const sys = tree.findChild(id, 'sce_sys');
	return sys === NO_NODE ? NO_NODE : tree.findChild(sys, 'param.sfo');
}

/** An unpacked app folder: param.sfo plus an eboot, which rules out save data folders. */
export function isAppFolder(tree: Tree, id: NodeId): boolean {
	return paramSfoOf(tree, id) !== NO_NODE && tree.findChild(id, 'eboot.bin') !== NO_NODE;
}

/** App folders the system already installed; Install would only reinstall them over themselves. */
export function isInstalledFolder(tree: Tree, id: NodeId): boolean {
	const parent = tree.parent[id];
	return parent !== NO_NODE && /^(app|patch|addcont)$/i.test(tree.name[parent]);
}

export function nameError(name: string, taken: string[]): string | null {
	const trimmed = name.trim();
	if (!trimmed) return 'Type a name.';
	if (BAD_NAME.test(trimmed)) return `A name can't contain \\ / : * ? " < > or |.`;
	if (trimmed.length > 255) return 'That name is too long for the card.';
	if (taken.some((t) => t.toLowerCase() === trimmed.toLowerCase()))
		return `There is already a ${trimmed} here.`;
	return null;
}

/** "Name (2).ext", the Keep both name. */
export function keepBothName(name: string, taken: string[]): string {
	const s = stem(name);
	const ext = name.slice(s.length);
	for (let n = 2; ; n++) {
		const next = `${s} (${n})${ext}`;
		if (!taken.some((t) => t.toLowerCase() === next.toLowerCase())) return next;
	}
}

function hash(text: string): number {
	let h = 2166136261;
	for (let i = 0; i < text.length; i++) h = Math.imul(h ^ text.charCodeAt(i), 16777619);
	return h >>> 0;
}

const KNOWN_IDS: [RegExp, string, string][] = [
	[/vitashell/i, 'VITASHELL', 'VitaShell'],
	[/retroarch/i, 'RETROVITA', 'RetroArch'],
	[/adrenaline/i, 'PSPEMUCFW', 'Adrenaline'],
	[/pkgj/i, 'PKGJ00000', 'PKGj'],
	[/autoplugin/i, 'AUTOPLUG2', 'AutoPlugin 2']
];

export interface InstallInfo {
	title: string;
	titleId: string;
	version: string;
	packageBytes: number;
	installedBytes: number;
	destination: string;
	replaces: string | null;
}

/** Made-up package details; the Vita app reads them from the package's param.sfo. */
export function installInfo(
	tree: Tree,
	titles: TitleTable,
	id: NodeId,
	bytes: number
): InstallInfo {
	const name = tree.name[id];
	const h = hash(name);
	const known = KNOWN_IDS.find(([re]) => re.test(name));
	const title =
		known?.[2] ??
		stem(name)
			.replace(/[_-]v?\d[\w.]*$/i, '')
			.replace(/[_-]+/g, ' ');
	const titleId =
		known?.[1] ??
		(title.replace(/[^a-z]/gi, '').toUpperCase() + 'XXXX').slice(0, 4) +
			String(h % 100000).padStart(5, '0');
	const installed = [...titles.values()].find((t) => t.titleId === titleId && t.hasApp);
	return {
		title,
		titleId,
		version: `0${1 + (h % 3)}.${String(h % 97).padStart(2, '0')}`,
		packageBytes: bytes,
		installedBytes: Math.round(bytes * (tree.isDir[id] ? 1 : 1.18)),
		destination: `ux0:app/${titleId}`,
		replaces: installed ? `Replaces version ${installed.appVer} and keeps its saves.` : null
	};
}

/** The param.sfo keys as the file stores them, sorted by key. Values the fixture lacks are made up. */
export function sfoRows(
	tree: Tree,
	titles: TitleTable,
	owner: string | null,
	folder: NodeId
): [string, string][] {
	const title = owner ? titles.get(owner) : undefined;
	const id = title?.titleId ?? tree.name[folder].toUpperCase().slice(0, 9);
	const name = title?.name ?? tree.name[folder];
	const rows: Record<string, string> = {
		APP_VER: title?.appVer ?? '01.00',
		ATTRIBUTE: '0x00008000',
		ATTRIBUTE2: '0x00000000',
		CATEGORY: title?.sfoCategory ?? 'gd',
		CONTENT_ID: title?.contentId || `XX0000-${id}_00-0000000000000000`,
		GC_RO_SIZE: '0',
		PARENTAL_LEVEL: '1',
		PSP2_DISP_VER: '03.600',
		PSP2_SYSTEM_VER: '0x03600000',
		STITLE: name.slice(0, 51),
		TITLE: name,
		TITLE_ID: id,
		VERSION: '00.00'
	};
	return Object.entries(rows);
}

const ARCHIVE_ENTRIES = [
	'eboot.bin',
	'sce_sys/param.sfo',
	'sce_sys/icon0.png',
	'data/levels.dat',
	'audio/music.ogg',
	'audio/effects.ogg',
	'gfx/sprites.png',
	'gfx/tiles.png',
	'README.txt'
];

/** Fake entry names for the progress screen's current file while extracting. */
export function archiveEntries(staging: string, bytes: number): { path: string; bytes: number }[] {
	const share = bytes / (ARCHIVE_ENTRIES.length + 1);
	const entries = ARCHIVE_ENTRIES.map((e) => ({ path: `${staging}/${e}`, bytes: share }));
	return [...entries, { path: 'Moving the files into place', bytes: share }];
}

/** Extract and install unpack into a staging folder per job, so a crash leaves nothing half-placed. */
export function stagingPath(job: string): string {
	return `ux0:data/VitDirStat/staging/${job}`;
}

export function installSteps(info: InstallInfo): { path: string; bytes: number }[] {
	const b = info.installedBytes;
	const staging = stagingPath(info.titleId);
	return [
		{ path: 'Checking the package', bytes: b * 0.05 },
		{ path: `Unpacking to ${staging}`, bytes: b * 0.45 },
		{ path: `Copying files to ${info.destination}`, bytes: b * 0.4 },
		{ path: 'Adding the bubble to LiveArea', bytes: b * 0.08 },
		{ path: `Clearing ${staging}`, bytes: b * 0.02 }
	];
}

export function makePin(): string {
	return String(Math.floor(Math.random() * 1_000_000)).padStart(6, '0');
}

export function formatDuration(ms: number): string {
	const s = Math.max(1, Math.round(ms / 1000));
	if (s < 60) return `${s} s`;
	return `${Math.floor(s / 60)} min ${s % 60} s`;
}

/** A running job's readings under its bar: its data or files, and the time left. */
export function jobReadings(job: Job): { amount?: string; timeLeft?: string } {
	if (job.op === 'rename' || job.op === 'folder') return {};
	const isDelete = job.op === 'delete';
	const [done, total] = isDelete
		? [job.doneFiles, job.totalFiles]
		: [job.doneBytes, job.totalBytes];
	const share = total === 0 ? 1 : done / total;
	const elapsed = performance.now() - job.startedAt;
	return {
		amount: isDelete
			? `${done.toLocaleString('en-US')} of ${total.toLocaleString('en-US')} files`
			: `${formatSize(done)} of ${formatSize(total)}`,
		timeLeft: share > 0.04 ? formatDuration((elapsed * (1 - share)) / share) : 'Estimating…'
	};
}
