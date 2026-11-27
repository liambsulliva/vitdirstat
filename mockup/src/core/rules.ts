import type { CategoryId } from './categories';

export type Protection = 'safe' | 'caution' | 'managed' | 'never';
export const PROTECTION_RANK: Record<Protection, number> = {
	safe: 0,
	caution: 1,
	managed: 2,
	never: 3
};
export const PROTECTIONS: Protection[] = ['safe', 'caution', 'managed', 'never'];

export type Part = 'base' | 'update' | 'dlc' | 'mod' | 'data' | 'saves';
export type TitleKind =
	| 'retail'
	| 'card'
	| 'homebrew'
	| 'bubble'
	| 'firstparty'
	| 'system'
	| 'psm'
	| 'psp'
	| 'ps1'
	| 'data';

/**
 * How a rule ties a match to a title.
 * `tid`: the `{TID}` capture is the title ID. `save`: a save folder named after a title.
 * `data`: a `ux0:data` folder, matched through the table, a title ID or a fuzzy name match.
 * `psp`: a PSP or PS1 game folder or save, keyed by its 9-character game ID.
 * `file`: the matched file is its own title (PSP ISOs).
 */
export type OwnerSource = 'tid' | 'save' | 'data' | 'psp' | 'file';

export interface Rule {
	id: string;
	/** What the rule matches, for the settings screen. */
	name: string;
	glob?: string[];
	ext?: string[];
	titleKind?: TitleKind[];
	/** Regular expression the `{TID}` capture must match. */
	titleId?: string;
	sfoCategory?: string[];
	/** Requires the owner lookup to succeed (true) or fail (false). */
	owned?: boolean;
	/** Matches files only, never folders. */
	filesOnly?: boolean;
	/** `owner` takes the category of the owning title. */
	category?: CategoryId | 'owner';
	subtype?: string;
	protection?: Protection;
	/** Shown when a match is locked, or as the warning line for a caution match. */
	explain?: string;
	owner?: OwnerSource;
	part?: Part;
}

export interface DataFolder {
	folder: string;
	name: string;
	titleId?: string;
	category: CategoryId;
	subtype: string;
}

/** Known `ux0:data` folders. The Vita app reads the same table from `rules.toml`. */
export const DATA_FOLDERS: DataFolder[] = [
	{
		folder: 'gtasa',
		name: 'GTA: San Andreas',
		titleId: 'GTASA0000',
		category: 'games',
		subtype: 'port'
	},
	{ folder: 'gta3', name: 'GTA III', titleId: 'GTA300000', category: 'games', subtype: 'port' },
	{ folder: 'Bully', name: 'Bully', titleId: 'BULLY0000', category: 'games', subtype: 'port' },
	{
		folder: 'maxpayne',
		name: 'Max Payne',
		titleId: 'MAXPAYNE0',
		category: 'games',
		subtype: 'port'
	},
	{
		folder: 'xash3d',
		name: 'Half-Life (Xash3D)',
		titleId: 'XASH00000',
		category: 'games',
		subtype: 'port'
	},
	{ folder: 'Quake', name: 'vitaQuake', titleId: 'QUAK00001', category: 'games', subtype: 'port' },
	{
		folder: 'retroarch',
		name: 'RetroArch',
		titleId: 'RETROVITA',
		category: 'apps',
		subtype: 'emulator'
	},
	{
		folder: 'DaedalusX64',
		name: 'DaedalusX64',
		titleId: 'DEDALOX64',
		category: 'apps',
		subtype: 'emulator'
	},
	{
		folder: 'RetroFlow',
		name: 'RetroFlow',
		titleId: 'RETROFLOW',
		category: 'apps',
		subtype: 'hbapp'
	},
	{
		folder: 'VitDirStat',
		name: 'VitDirStat',
		titleId: 'VDST00001',
		category: 'apps',
		subtype: 'hbapp'
	}
];

/** Homebrew title IDs that are games or emulators rather than plain apps. */
export const HOMEBREW_TITLES: { titleId: string; category: CategoryId; subtype: string }[] = [
	{ titleId: 'SRB200000', category: 'games', subtype: 'hbgame' },
	{ titleId: 'PSPEMUCFW', category: 'apps', subtype: 'emulator' },
	{ titleId: 'PCSG90096', category: 'apps', subtype: 'hbapp' }
];

const ROM_EXT = [
	'gba',
	'gbc',
	'gb',
	'nes',
	'fds',
	'sfc',
	'smc',
	'md',
	'gen',
	'smd',
	'sms',
	'gg',
	'n64',
	'z64',
	'v64',
	'nds',
	'pce',
	'ws',
	'wsc',
	'ngp',
	'ngc',
	'a26',
	'lnx',
	'chd',
	'cue',
	'ccd',
	'm3u'
];
const AMBIGUOUS_ROM_EXT = ['bin', 'zip', '7z', 'img', 'iso'];
const PS1_ID = '^(S[CL][UEPJAK][SMDT]|NP[A-Z][EFIJ])\\d{5}$';
const PSP_ID = '^(U[CL][UEJAKH][SMDTB]|NP[A-Z][GHXZ])\\d{5}$';

/**
 * Ordered: the first rule that matches decides the category. Protection takes the strictest match,
 * and anything no rule protects counts as caution. The broad ux0:data rules set no protection so
 * the safe rules for staging folders and crash dumps inside ux0:data still apply.
 */
export const DEFAULT_RULES: Rule[] = [
	{
		id: 'id-dat',
		name: 'ux0:id.dat',
		glob: ['ux0:id.dat'],
		category: 'system',
		subtype: 'files',
		protection: 'never',
		explain:
			'The Vita reads this file to recognise the memory card. Without it the system can ask to format the card.'
	},
	{
		id: 'system-files',
		name: 'iconlayout.ini, mtp, mms, SceIoTrash',
		glob: ['{dev}:iconlayout.ini', '{dev}:mtp/**', '{dev}:mms/**', '{dev}:SceIoTrash/**'],
		category: 'system',
		subtype: 'files',
		protection: 'never',
		explain:
			'The system manages these files. Deleting them can reset the home screen layout or break content transfer.'
	},
	{
		id: 'tai',
		name: 'Plugin folder on a storage device',
		glob: ['{dev}:tai/**'],
		category: 'system',
		subtype: 'plugins',
		protection: 'never',
		explain:
			'HENkaku loads your plugins from ux0:tai. Deleting it makes HENkaku fall back to ur0:tai, so your plugins stop loading and your setup changes.'
	},
	{
		id: 'ur0-tai',
		name: 'ur0:tai',
		glob: ['ur0:tai/**'],
		category: 'system',
		subtype: 'plugins',
		protection: 'never',
		explain:
			'HENkaku and StorageMgr load from ur0:tai at boot. Deleting it stops your plugins and storage mounts from loading.'
	},
	{
		id: 'license',
		name: 'Licences and NoNpDrm licences',
		glob: ['{dev}:license/**', 'ur0:license/**', 'ux0:nonpdrm/**'],
		category: 'system',
		subtype: 'licence',
		protection: 'never',
		explain:
			'Games and DLC check their licence here when they start. Deleting it stops them from launching.'
	},
	{
		id: 'ur0-shell',
		name: 'ur0:shell',
		glob: ['ur0:shell/**'],
		category: 'system',
		subtype: 'database',
		protection: 'never',
		explain:
			'SceShell keeps the LiveArea database here. Deleting it can leave the home screen empty or stuck at boot.'
	},
	{
		id: 'adrenaline-core',
		name: "Adrenaline's flash0 and adrenaline.bin",
		glob: ['{dev}:app/PSPEMUCFW/flash0/**', '{dev}:pspemu/adrenaline/adrenaline.bin'],
		category: 'apps',
		subtype: 'emulator',
		protection: 'never',
		explain:
			'Adrenaline starts PSP mode from these files. Deleting them stops every PSP and PS1 game from booting.'
	},
	{
		id: 'h-encore',
		name: 'h-encore chain',
		glob: ['{dev}:app/PCSG90096/**', '**/bootstrap.self'],
		protection: 'never',
		explain:
			'h-encore starts HENkaku after a reboot. Deleting it leaves you with no way to run homebrew until you set it up again.'
	},
	{
		id: 'ur0',
		name: 'Everything on ur0',
		glob: ['ur0:**'],
		protection: 'never',
		explain:
			'ur0 is the internal system partition. VitDirStat shows it but never deletes from it, because a mistake there can stop the Vita from booting.'
	},
	{
		id: 'vpk',
		name: 'Leftover .vpk installers',
		ext: ['vpk'],
		category: 'cruft',
		subtype: 'installer',
		protection: 'safe'
	},
	{
		id: 'crash-dump',
		name: 'Crash dumps',
		ext: ['psp2dmp'],
		category: 'cruft',
		subtype: 'dump',
		protection: 'safe'
	},
	{
		id: 'temp',
		name: 'System temp folder',
		glob: ['{dev}:temp/**'],
		category: 'cruft',
		subtype: 'temp',
		protection: 'safe'
	},
	{
		id: 'pkg-staging',
		name: 'VitaShell install staging',
		glob: ['ux0:data/pkg/**'],
		category: 'cruft',
		subtype: 'installer',
		protection: 'safe'
	},
	{
		id: 'pkgj-partial',
		name: 'PKGj partial downloads',
		glob: ['{dev}:pkgj/??????-*/**'],
		category: 'cruft',
		subtype: 'partial',
		protection: 'safe'
	},
	{
		id: 'bgdl',
		name: 'Background downloads',
		glob: ['{dev}:bgdl/**'],
		category: 'cruft',
		subtype: 'partial',
		protection: 'caution',
		explain:
			'The system may still be downloading this. Check the notifications before you delete it.'
	},
	{
		id: 'rom',
		name: 'ROM files anywhere',
		ext: ROM_EXT,
		filesOnly: true,
		category: 'games',
		subtype: 'rom',
		protection: 'caution',
		explain: 'You will need to copy the ROM back to play it again.'
	},
	{
		id: 'rom-folder',
		name: '.bin, .zip, .7z, .img inside a ROM folder',
		glob: ['**/roms/**', '**/rom/**'],
		ext: AMBIGUOUS_ROM_EXT,
		filesOnly: true,
		category: 'games',
		subtype: 'rom',
		protection: 'caution',
		explain: 'You will need to copy the ROM back to play it again.'
	},
	{
		id: 'bubble',
		name: 'Adrenaline bubbles',
		glob: ['{dev}:app/{TID}/**'],
		titleKind: ['bubble'],
		category: 'apps',
		subtype: 'bubble',
		protection: 'managed',
		owner: 'tid',
		part: 'base'
	},
	{
		id: 'app',
		name: 'Installed apps and games',
		glob: ['{dev}:app/{TID}/**'],
		category: 'owner',
		protection: 'managed',
		owner: 'tid',
		part: 'base',
		explain:
			'Uninstall removes it through the system, so LiveArea and the app database stay in step.'
	},
	{
		id: 'psm',
		name: 'PlayStation Mobile games',
		glob: ['{dev}:psm/{TID}/**'],
		category: 'games',
		subtype: 'psm',
		protection: 'managed',
		owner: 'tid',
		part: 'base'
	},
	{
		id: 'theme',
		name: 'Themes',
		glob: ['{dev}:theme/**'],
		category: 'apps',
		subtype: 'theme',
		protection: 'managed',
		explain: 'Remove themes in Settings › Themes & Backgrounds so the system forgets them too.'
	},
	{
		id: 'patch',
		name: 'Game updates',
		glob: ['{dev}:patch/{TID}/**'],
		category: 'owner',
		protection: 'caution',
		owner: 'tid',
		part: 'update',
		explain: 'The game goes back to its original version until you download the update again.'
	},
	{
		id: 'addcont',
		name: 'DLC',
		glob: ['{dev}:addcont/{TID}/**'],
		category: 'owner',
		protection: 'caution',
		owner: 'tid',
		part: 'dlc',
		explain: 'The DLC disappears from the game until you download it again.'
	},
	{
		id: 'repatch',
		name: 'rePatch and reAddcont mods',
		glob: ['{dev}:rePatch/{TID}/**', '{dev}:reAddcont/{TID}/**'],
		category: 'owner',
		protection: 'caution',
		owner: 'tid',
		part: 'mod',
		explain: 'The game runs without this mod.'
	},
	{
		id: 'appmeta',
		name: 'App metadata',
		glob: ['{dev}:appmeta/{TID}/**', 'ur0:appmeta/{TID}/**'],
		category: 'owner',
		protection: 'managed',
		owner: 'tid',
		part: 'base'
	},
	{
		id: 'cache',
		name: 'App cache',
		glob: ['{dev}:cache/{TID}/**'],
		category: 'owner',
		protection: 'safe',
		owner: 'tid',
		part: 'data'
	},
	{
		id: 'orphan-save',
		name: 'Saves with no installed title',
		glob: ['{dev}:user/00/savedata/{TID}/**'],
		owned: false,
		category: 'cruft',
		subtype: 'orphan',
		protection: 'caution',
		explain: 'No installed title claims this save. Deleting it is permanent.'
	},
	{
		id: 'vita-save',
		name: 'Vita saves',
		glob: ['{dev}:user/00/savedata/{TID}/**', 'ur0:user/00/savedata/{TID}/**'],
		category: 'saves',
		subtype: 'vita',
		protection: 'caution',
		owner: 'save',
		part: 'saves',
		explain: 'Your progress in this game is lost for good. There is no undo.'
	},
	{
		id: 'psp-iso',
		name: 'PSP ISO and CSO files',
		glob: ['{dev}:pspemu/ISO/**'],
		ext: ['iso', 'cso', 'zso', 'dax'],
		category: 'games',
		subtype: 'psp',
		protection: 'caution',
		owner: 'file',
		part: 'base',
		explain: 'You will need to copy the game back to play it again.'
	},
	{
		id: 'psp-save',
		name: 'PSP saves',
		glob: ['{dev}:pspemu/PSP/SAVEDATA/{TID}*/**'],
		category: 'saves',
		subtype: 'psp',
		protection: 'caution',
		owner: 'psp',
		part: 'saves',
		explain: 'Your progress in this game is lost for good. There is no undo.'
	},
	{
		id: 'psp-savestate',
		name: 'Adrenaline savestates',
		glob: ['{dev}:pspemu/PSP/SAVESTATE/**'],
		category: 'saves',
		subtype: 'state',
		protection: 'caution',
		explain: 'Savestates are lost for good. In-game saves are kept.'
	},
	{
		id: 'ps1-game',
		name: 'PS1 games in pspemu',
		glob: ['{dev}:pspemu/PSP/GAME/{TID}/**'],
		titleId: PS1_ID,
		category: 'games',
		subtype: 'ps1',
		protection: 'caution',
		owner: 'psp',
		part: 'base',
		explain: 'You will need to copy the game back to play it again.'
	},
	{
		id: 'psp-game',
		name: 'PSP games in pspemu',
		glob: ['{dev}:pspemu/PSP/GAME/{TID}/**'],
		titleId: PSP_ID,
		category: 'games',
		subtype: 'psp',
		protection: 'caution',
		owner: 'psp',
		part: 'base',
		explain: 'You will need to copy the game back to play it again.'
	},
	{
		id: 'psp-homebrew',
		name: 'PSP homebrew',
		glob: ['{dev}:pspemu/PSP/GAME/**'],
		category: 'apps',
		subtype: 'hbapp',
		protection: 'caution'
	},
	{
		id: 'pspemu',
		name: 'Other Adrenaline files',
		glob: ['{dev}:pspemu/**'],
		category: 'apps',
		subtype: 'emulator',
		protection: 'caution',
		explain: 'Adrenaline settings and plugins live here.'
	},
	{
		id: 'vitashell',
		name: 'VitaShell settings',
		glob: ['ux0:VitaShell/**'],
		category: 'apps',
		subtype: 'hbapp',
		protection: 'caution'
	},
	{
		id: 'data-owned',
		name: 'Data folders of installed titles',
		glob: ['{dev}:data/{DIR}/**'],
		owned: true,
		category: 'owner',

		owner: 'data',
		part: 'data',
		explain: 'The title loses its data, settings and progress kept in this folder.'
	},
	{
		id: 'data-unowned',
		name: 'Data folders no title claims',
		glob: ['{dev}:data/{DIR}/**'],
		category: 'apps',
		subtype: 'unowned',

		explain: 'No installed title claims this folder, but a plugin or app may still read it.'
	},
	{
		id: 'video',
		name: 'Video library',
		glob: ['{dev}:video/**'],
		category: 'media',
		subtype: 'video',
		protection: 'caution'
	},
	{
		id: 'music',
		name: 'Music library',
		glob: ['{dev}:music/**'],
		category: 'media',
		subtype: 'music',
		protection: 'caution'
	},
	{
		id: 'picture',
		name: 'Pictures and screenshots',
		glob: ['{dev}:picture/**'],
		category: 'media',
		subtype: 'pictures',
		protection: 'caution'
	},
	{
		id: 'video-ext',
		name: 'Video files elsewhere',
		ext: ['mp4', 'mkv', 'avi', 'm4v', 'webm'],
		category: 'media',
		subtype: 'video',
		protection: 'caution'
	},
	{
		id: 'music-ext',
		name: 'Music files elsewhere',
		ext: ['mp3', 'm4a', 'flac', 'aac'],
		category: 'media',
		subtype: 'music',
		protection: 'caution'
	},
	{
		id: 'picture-ext',
		name: 'Pictures elsewhere',
		ext: ['jpg', 'jpeg', 'bmp', 'gif'],
		category: 'media',
		subtype: 'pictures',
		protection: 'caution'
	}
];
