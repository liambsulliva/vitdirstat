// Writes the made-up fixture in src/data/. Run with `npm run fixture`; the output is committed.
import { mkdirSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

interface FileEntry {
	name: string;
	type: 'file';
	size: number;
	mtime: string;
}

interface DirEntry {
	name: string;
	type: 'dir';
	children?: Entry[];
	skipped?: boolean;
	error?: string;
	unscanned?: boolean;
}

type Entry = FileEntry | DirEntry;

interface TitleEntry {
	titleId: string;
	device: string;
	kind: 'app' | 'patch';
	TITLE: string;
	STITLE: string;
	CATEGORY: string;
	CONTENT_ID: string;
	APP_VER: string;
}

const KB = 1024;
const MB = 1024 * KB;
const GB = 1024 * MB;

let seed = 0x5eed1234;
function random(): number {
	seed |= 0;
	seed = (seed + 0x6d2b79f5) | 0;
	let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
	t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
	return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
}

function between(min: number, max: number): number {
	return Math.round(min + random() * (max - min));
}

function mtime(): string {
	const start = Date.UTC(2024, 0, 1);
	const end = Date.UTC(2026, 10, 20);
	return new Date(start + random() * (end - start)).toISOString().slice(0, 19) + 'Z';
}

function file(name: string, size: number): FileEntry {
	return { name, type: 'file', size: Math.max(0, Math.round(size)), mtime: mtime() };
}

function dir(name: string, children: Entry[]): DirEntry {
	return { name, type: 'dir', children };
}

function weights(count: number): number[] {
	const raw = Array.from({ length: count }, () => Math.exp((random() - 0.5) * 3));
	const sum = raw.reduce((a, b) => a + b, 0);
	return raw.map((w) => w / sum);
}

function spread(names: string[], total: number): FileEntry[] {
	const w = weights(names.length);
	return names.map((name, i) => file(name, total * w[i]));
}

function numbered(prefix: string, ext: string, count: number, total: number): FileEntry[] {
	const names = Array.from(
		{ length: count },
		(_, i) => `${prefix}${String(i + 1).padStart(3, '0')}.${ext}`
	);
	return spread(names, total);
}

const titles: TitleEntry[] = [];

function addTitle(
	titleId: string,
	device: string,
	kind: 'app' | 'patch',
	title: string,
	contentId: string,
	appVer = '01.00',
	category = kind === 'patch' ? 'gp' : 'gd'
): void {
	titles.push({
		titleId,
		device,
		kind,
		TITLE: title,
		STITLE: title.length > 26 ? title.slice(0, 26) : title,
		CATEGORY: category,
		CONTENT_ID: contentId,
		APP_VER: appVer
	});
}

function sceSys(extra: Entry[] = []): DirEntry {
	return dir('sce_sys', [
		file('param.sfo', 1.4 * KB),
		file('icon0.png', between(14, 40) * KB),
		file('pic0.png', between(200, 600) * KB),
		dir('livearea', [
			dir('contents', [
				file('bg.png', between(200, 900) * KB),
				file('startup.png', between(30, 90) * KB),
				file('template.xml', 2 * KB)
			])
		]),
		...extra
	]);
}

function retailApp(id: string, size: number, dataNames: string[]): DirEntry {
	const eboot = between(6, 24) * MB;
	return dir(id, [
		file('eboot.bin', eboot),
		sceSys([
			dir('package', [
				file('head.bin', 8 * KB),
				file('work.bin', 512),
				file('body.bin', between(40, 200) * KB)
			]),
			file('clearsign', 1 * KB),
			file('keystone', 96)
		]),
		dir('sce_pfs', [
			file('files.db', between(80, 400) * KB),
			file('unicv.db', between(20, 120) * KB),
			dir('icv.db', numbered('', 'icv', 6, 600 * KB))
		]),
		dir('sce_module', [
			file('libc.suprx', 400 * KB),
			file('libfios2.suprx', 220 * KB),
			file('libult.suprx', 60 * KB)
		]),
		dir('data', spread(dataNames, size - eboot))
	]);
}

function homebrewApp(id: string, size: number, extra: Entry[] = []): DirEntry {
	const extraSize = extra.reduce((sum, e) => sum + entrySize(e), 0);
	return dir(id, [
		file('eboot.bin', Math.max(200 * KB, size - extraSize - 400 * KB)),
		sceSys([dir('package', [file('work.bin', 512)])]),
		...extra
	]);
}

function entrySize(e: Entry): number {
	if (e.type === 'file') return e.size;
	return (e.children ?? []).reduce((sum, c) => sum + entrySize(c), 0);
}

function patch(id: string, size: number): DirEntry {
	return dir(id, [
		file('eboot.bin', between(6, 20) * MB),
		sceSys([dir('package', [file('head.bin', 8 * KB), file('work.bin', 512)])]),
		dir('sce_pfs', [file('files.db', between(20, 90) * KB)]),
		dir('data', numbered('patch', 'psarc', between(2, 9), size))
	]);
}

function save(id: string, size: number): DirEntry {
	return dir(id, [
		dir('sce_sys', [
			file('param.sfo', 1.4 * KB),
			file('keystone', 96),
			dir('safemem.dat', [file('safemem.dat', 64 * KB)])
		]),
		dir('sce_pfs', [file('files.db', 12 * KB)]),
		...numbered('data', 'bin', between(1, 4), size)
	]);
}

function licence(id: string): DirEntry {
	return dir(id, [file(`${id.toLowerCase()}0000000000000000.rif`, 512)]);
}

function gameData(prefix: string, count: number): string[] {
	const exts = ['psarc', 'pak', 'dat', 'arc', 'bnk', 'cpk'];
	return Array.from({ length: count }, (_, i) => {
		const ext = exts[i % exts.length];
		return `${prefix}_${String(i).padStart(2, '0')}.${ext}`;
	});
}

// ux0: a 64 GB card with a fairly full modded setup.

const retail: [string, string, number, string, number][] = [
	['PCSE00120', 'Persona 4 Golden', 3.1 * GB, 'UP0177-PCSE00120_00-PERSONA4GOLDEN01', 34],
	['PCSA00011', 'Gravity Rush', 2.6 * GB, 'UP9000-PCSA00011_00-GRAVITYRUSH00001', 22],
	['PCSA00029', 'Uncharted: Golden Abyss', 3.4 * GB, 'UP9000-PCSA00029_00-UNCHARTEDGA00001', 41],
	['PCSB00204', 'Tearaway', 2.9 * GB, 'EP9000-PCSB00204_00-TEARAWAY00000001', 28],
	['PCSB00395', 'Rayman Legends', 2.1 * GB, 'EP0001-PCSB00395_00-RAYMANLEGENDS001', 19],
	['VLJS00071', 'Dangan Ronpa', 1.9 * GB, 'JP0102-VLJS00071_00-DANGANRONPAVITA1', 16],
	['PCSE00317', 'Borderlands 2', 3.4 * GB, 'UP1001-PCSE00317_00-BORDERLANDS20001', 52],
	['PCSE00412', 'Freedom Wars', 2.8 * GB, 'UP9000-PCSE00412_00-FREEDOMWARS00001', 36],
	['PCSB00182', 'Need for Speed Most Wanted', 2.4 * GB, 'EP0006-PCSB00182_00-NFSMOSTWANTED001', 30],
	['PCSA00099', 'Hotline Miami', 0.6 * GB, 'UP9000-PCSA00099_00-HOTLINEMIAMI0001', 12]
];

const ux0App: DirEntry[] = [];
for (const [id, title, size, contentId, count] of retail) {
	ux0App.push(retailApp(id, size, gameData(title.split(/\W/)[0].toLowerCase(), count)));
	addTitle(id, 'ux0', 'app', title, contentId);
}

const homebrew: [string, string, number, Entry[]][] = [
	['VITASHELL', 'VitaShell', 14 * MB, [dir('module', numbered('mod', 'suprx', 4, 1.2 * MB))]],
	['PKGJ00000', 'PKGj', 6 * MB, []],
	['RETROVITA', 'RetroArch', 118 * MB, []],
	[
		'PSPEMUCFW',
		'Adrenaline',
		9 * MB + 31 * MB,
		[
			dir('flash0', [
				dir('kd', numbered('kd', 'prx', 40, 14 * MB)),
				dir('vsh', [dir('module', numbered('vsh', 'prx', 30, 12 * MB))]),
				dir('font', numbered('ltn', 'pgf', 16, 4 * MB))
			]),
			dir('sce_module', [file('adrenaline_user.suprx', 90 * KB)])
		]
	],
	['AUTOPLUG2', 'AutoPlugin 2', 5 * MB, []],
	['MLCL00001', 'Moonlight', 11 * MB, []],
	['VHBB00001', 'Vita Homebrew Browser', 8 * MB, []],
	['VDST00001', 'VitDirStat', 4 * MB, []],
	['DEDALOX64', 'DaedalusX64', 22 * MB, []],
	['GTASA0000', 'GTA: San Andreas', 26 * MB, []],
	['XASH00000', 'Half-Life (Xash3D)', 12 * MB, []],
	[
		'SRB200000',
		'Sonic Robo Blast 2',
		290 * MB,
		[dir('data', numbered('srb2_', 'pk3', 6, 270 * MB))]
	],
	['RETROFLOW', 'RetroFlow', 38 * MB, []]
];

for (const [id, title, size, extra] of homebrew) {
	ux0App.push(homebrewApp(id, size, extra));
	addTitle(id, 'ux0', 'app', title, `HB0001-${id}_00-0000000000000000`, '01.00', 'gd');
}

const bubbles: [string, string][] = [
	['PSPEMU001', 'Crisis Core'],
	['PSPEMU002', 'Final Fantasy VII'],
	['PSPEMU003', 'Persona 3 Portable']
];
for (const [id, title] of bubbles) {
	ux0App.push(
		dir(id, [
			file('eboot.bin', 120 * KB),
			file('menucolor.bin', 4),
			dir('data', [file('boot.inf', 1 * KB)]),
			sceSys()
		])
	);
	addTitle(id, 'ux0', 'app', title, `HB0001-${id}_00-0000000000000000`);
}

addTitle(
	'PCSE00120',
	'ux0',
	'patch',
	'Persona 4 Golden',
	'UP0177-PCSE00120_00-PERSONA4GOLDEN01',
	'01.01'
);
addTitle(
	'PCSA00029',
	'ux0',
	'patch',
	'Uncharted: Golden Abyss',
	'UP9000-PCSA00029_00-UNCHARTEDGA00001',
	'01.04'
);
addTitle(
	'PCSA00011',
	'ux0',
	'patch',
	'Gravity Rush',
	'UP9000-PCSA00011_00-GRAVITYRUSH00001',
	'01.02'
);
addTitle(
	'PCSE00411',
	'ux0',
	'patch',
	'Ys: Memories of Celceta',
	'UP0001-PCSE00411_00-YSCELCETA0000001',
	'01.03'
);
addTitle(
	'PCSE00274',
	'ux0',
	'patch',
	'Killzone Mercenary',
	'UP9000-PCSE00274_00-KILLZONEMERC0001',
	'01.12'
);

const romSets: [string, string, number, number][] = [
	['gba', 'gba', 140, 1.1 * GB],
	['snes', 'sfc', 120, 210 * MB],
	['megadrive', 'md', 80, 120 * MB],
	['gb', 'gb', 60, 40 * MB],
	['nes', 'nes', 70, 18 * MB]
];

const romGames = [
	'Pocket Quest',
	'Sky Racer',
	'Metal Knight',
	'Star Drift',
	'Forest Tale',
	'Neon Runner',
	'Castle Dawn',
	'Puzzle Tower'
];

function romFiles(ext: string, count: number, total: number): FileEntry[] {
	const names = Array.from(
		{ length: count },
		(_, i) => `${romGames[i % romGames.length]} ${Math.floor(i / romGames.length) + 1}.${ext}`
	);
	return spread(names, total);
}

const retroarch = dir('retroarch', [
	file('retroarch.cfg', 48 * KB),
	dir(
		'cores',
		spread(
			[
				'mgba_libretro.self',
				'snes9x_libretro.self',
				'genesis_plus_gx_libretro.self',
				'gambatte_libretro.self',
				'fceumm_libretro.self',
				'pcsx_rearmed_libretro.self'
			],
			38 * MB
		)
	),
	dir('system', [file('gba_bios.bin', 16 * KB), file('scph5501.bin', 512 * KB)]),
	dir('saves', numbered('save', 'srm', 45, 6 * MB)),
	dir('states', numbered('state', 'state', 60, 180 * MB)),
	dir('thumbnails', numbered('thumb', 'png', 120, 60 * MB)),
	dir('roms', [
		...romSets.map(([folder, ext, count, total]) => dir(folder, romFiles(ext, count, total))),
		dir('psx', [
			file('Spyglass Saga (Disc 1).bin', 640 * MB),
			file('Spyglass Saga (Disc 1).cue', 1 * KB),
			file('Spyglass Saga (Disc 2).bin', 610 * MB),
			file('Spyglass Saga (Disc 2).cue', 1 * KB)
		])
	])
]);

const ux0Data = dir('data', [
	dir('gtasa', [
		dir('texdb', numbered('txd', 'img', 12, 1.3 * GB)),
		dir('audio', [
			dir('streams', numbered('stream', 'ogg', 18, 620 * MB)),
			dir('sfx', numbered('sfx', 'osw', 6, 220 * MB))
		]),
		dir('data', numbered('data', 'dat', 40, 120 * MB)),
		dir('models', numbered('gta', 'img', 4, 160 * MB)),
		file('gta_sa.cfg', 3 * KB),
		file('libGTASA.so', 9 * MB)
	]),
	retroarch,
	dir('xash3d', [
		dir('valve', [
			dir('maps', numbered('c1a', 'bsp', 60, 330 * MB)),
			dir('sound', numbered('snd', 'wav', 80, 140 * MB)),
			file('pak0.pak', 120 * MB)
		]),
		file('libxash.so', 4 * MB)
	]),
	dir('DaedalusX64', [
		dir('Roms', romFiles('z64', 6, 160 * MB)),
		dir('SaveGames', numbered('sv', 'sra', 6, 2 * MB)),
		file('roms.ini', 300 * KB)
	]),
	dir('RetroFlow', [
		dir('COVERS', numbered('cover', 'png', 220, 90 * MB)),
		dir('ROMS', [
			dir('GBA', romFiles('gba', 20, 160 * MB)),
			dir('MD', romFiles('zip', 18, 28 * MB))
		]),
		file('config.lua', 20 * KB)
	]),
	dir('MoonlightVita', [file('moonlight.ini', 2 * KB), file('key.pem', 2 * KB)]),
	dir('VitDirStat', [
		file('settings.toml', 1 * KB),
		file('rules.toml', 6 * KB),
		file('cache.bin', 2.4 * MB)
	]),
	dir('pkg', [dir('PCSE00890', [file('PCSE00890.pkg', 410 * MB)]), file('install.tmp', 28 * MB)]),
	dir('savemgr', numbered('backup', 'zip', 5, 64 * MB)),
	dir('old_backups', [file('vitashell_backup.zip', 240 * MB), file('notes.txt', 3 * KB)]),
	file('psp2core-1730412011-0x0000a7c1d3-eboot.bin.psp2dmp', 42 * MB),
	file('psp2core-1741008832-0x00009c21aa-eboot.bin.psp2dmp', 66 * MB),
	file('psp2core-1755310264-0x0000b81e4f-SceShell.psp2dmp', 31 * MB),
	file('psp2core-1762900141-0x0000a00213-eboot.bin.psp2dmp', 88 * MB)
]);

const isos: [string, number][] = [
	['Crisis Core - Final Fantasy VII.iso', 1.7 * GB],
	['Monster Hunter Freedom Unite.iso', 1.0 * GB],
	['Persona 3 Portable.cso', 0.9 * GB],
	['God of War - Chains of Olympus.cso', 0.8 * GB],
	['Patapon.iso', 0.3 * GB],
	['Lumines.iso', 0.25 * GB]
];

const pspemu = dir('pspemu', [
	dir(
		'ISO',
		isos.map(([name, size]) => file(name, size))
	),
	dir('PSP', [
		dir('GAME', [
			dir('SCUS94163', [file('EBOOT.PBP', 1.4 * GB), file('KEYS.BIN', 16)]),
			dir('SLUS00594', [file('EBOOT.PBP', 0.7 * GB)]),
			dir('NPUZ00043', [file('EBOOT.PBP', 52 * MB), file('PARAM.PBP', 20 * KB)]),
			dir('PROMETHEUS', [file('EBOOT.PBP', 2 * MB)])
		]),
		dir('SAVEDATA', [
			dir('ULUS10336DATA00', numbered('DATA', 'BIN', 3, 1.2 * MB)),
			dir('ULUS10391SYS', numbered('DATA', 'BIN', 2, 0.4 * MB)),
			dir('ULES01213DATA01', numbered('DATA', 'BIN', 2, 2.4 * MB)),
			dir('SCUS94163SAVE', numbered('SLOT', 'BIN', 3, 0.3 * MB))
		]),
		dir('SAVESTATE', numbered('STATE_', 'BIN', 14, 420 * MB))
	]),
	dir('adrenaline', [file('adrenaline.bin', 3 * KB), file('settings.bin', 1 * KB)]),
	dir('seplugins', [file('game.txt', 1 * KB), file('vsh.txt', 1 * KB)])
]);

const albums = [
	'Night Drive',
	'Paper Planes',
	'Low Tide',
	'Signal Fires',
	'Glasshouse',
	'Northbound',
	'Static Bloom',
	'Harbour Lights'
];

const ux0Root = dir('ux0:', [
	dir('app', ux0App),
	dir('patch', [
		patch('PCSE00120', 260 * MB),
		patch('PCSA00029', 410 * MB),
		patch('PCSA00011', 44 * MB),
		patch('PCSE00411', 640 * MB),
		patch('PCSE00274', 1.1 * GB)
	]),
	dir('addcont', [
		dir('PCSE00120', [
			dir('P4GCOSTUME000001', [file('costume.dat', 22 * MB), sceSys()]),
			dir('P4GCOSTUME000002', [file('costume.dat', 18 * MB), sceSys()]),
			dir('P4GPERSONA000003', [file('persona.dat', 9 * MB), sceSys()])
		]),
		dir('PCSB00204', [dir('TEARAWAYDLC00001', [file('dlc.psarc', 140 * MB), sceSys()])])
	]),
	dir('rePatch', [
		dir('PCSE00120', [dir('data', numbered('mod', 'bin', 8, 180 * MB)), file('eboot.bin', 14 * MB)])
	]),
	dir('reAddcont', [dir('PCSB00204', [dir('TEARAWAYDLC00002', [file('dlc.psarc', 60 * MB)])])]),
	dir('psm', [
		dir('NPOA00042', [dir('RO', [dir('Application', numbered('app', 'dll', 6, 44 * MB))])])
	]),
	dir('theme', [
		dir('PCSFTH0000000001', [file('theme.xml', 4 * KB), ...numbered('bg', 'png', 8, 11 * MB)])
	]),
	dir('license', [
		dir(
			'app',
			retail.map(([id]) => licence(id))
		),
		dir('addcont', [licence('PCSE00120'), licence('PCSB00204')])
	]),
	dir('nonpdrm', [dir('license', [dir('app', [licence('PCSE00411')])])]),
	dir('user', [
		dir('00', [
			dir('savedata', [
				save('PCSE00120', 6 * MB),
				save('PCSA00011', 3 * MB),
				save('PCSA00029', 4 * MB),
				save('PCSB00204', 9 * MB),
				save('PCSB00395', 2 * MB),
				save('VLJS00071', 1 * MB),
				save('PCSE00274', 12 * MB),
				save('PCSE00411', 5 * MB),
				save('PCSB00560', 7 * MB)
			]),
			dir('np', [file('myprofile.dat', 12 * KB)])
		])
	]),
	pspemu,
	ux0Data,
	dir('tai', [
		file('config.txt', 2 * KB),
		file('nonpdrm.skprx', 40 * KB),
		file('reF00D.skprx', 52 * KB),
		file('rePatch.skprx', 61 * KB),
		file('ioplus.skprx', 18 * KB),
		file('udcd_uvc.skprx', 70 * KB),
		file('vitacheat.suprx', 120 * KB),
		dir('vitacheat', [dir('db', numbered('', 'psv', 40, 3 * MB))])
	]),
	dir('VitaShell', [
		dir('internal', [file('lastdir.txt', 1 * KB), file('settings.txt', 1 * KB)]),
		dir('theme', [dir('Default', numbered('img', 'png', 30, 4 * MB))])
	]),
	dir('video', [
		file('Ocean timelapse.mp4', 820 * MB),
		file('Concert 2025.mp4', 1.3 * GB),
		file('Trip to Kyoto.mp4', 640 * MB),
		file('Speedrun PB.mp4', 380 * MB),
		file('Trailer.mp4', 140 * MB)
	]),
	dir(
		'music',
		albums.map((album) =>
			dir(album, numbered('Track ', 'mp3', between(9, 14), between(60, 110) * MB))
		)
	),
	dir('picture', [
		dir('SCREENSHOT', [
			dir('PCSE00120', numbered('photo_', 'jpg', 80, 28 * MB)),
			dir('PCSA00011', numbered('photo_', 'jpg', 54, 22 * MB)),
			dir('NPXS10015', numbered('photo_', 'jpg', 30, 9 * MB)),
			dir('GTASA0000', numbered('photo_', 'jpg', 26, 10 * MB))
		]),
		dir('CAMERA', numbered('IMG_', 'jpg', 420, 480 * MB)),
		dir('WALLPAPER', numbered('wall_', 'png', 18, 24 * MB))
	]),
	dir('temp', [dir('app_work', numbered('tmp', 'dat', 12, 48 * MB)), file('sqlite.tmp', 4 * MB)]),
	dir('bgdl', [dir('t', [dir('00000001', [file('d0.pdb', 4 * KB), file('f0.dat', 220 * MB)])])]),
	dir('pkgj', [
		file('config.txt', 1 * KB),
		dir('EP0001-PCSB00420_00-RAYMANORIGINS001', [
			file('package.pkg.part', 710 * MB),
			file('resume.dat', 2 * KB)
		])
	]),
	dir('downloads', [
		file('VitaShell.vpk', 13 * MB),
		file('RetroArch_v1.19.vpk', 120 * MB),
		file('Adrenaline_7.vpk', 9 * MB)
	]),
	file('AutoPlugin2.vpk', 6 * MB),
	dir('mtp', [file('mtp.db', 600 * KB)]),
	{ name: 'mms', type: 'dir', error: '0x80010013' },
	dir('SceIoTrash', []),
	file('id.dat', 512),
	file('iconlayout.ini', 4 * KB)
]);

// ur0: the internal system partition. Small, locked.

const allAppIds = [
	...retail.map(([id]) => id),
	...homebrew.map(([id]) => id),
	...bubbles.map(([id]) => id)
];
const ur0Root = dir('ur0:', [
	dir('tai', [
		file('config.txt', 2 * KB),
		file('henkaku.suprx', 64 * KB),
		file('henkaku.skprx', 120 * KB),
		file('storagemgr.skprx', 34 * KB),
		file('storage_config.txt', 1 * KB)
	]),
	dir('shell', [
		dir('db', [file('app.db', 3.4 * MB), file('app.db-journal', 0)]),
		dir('livearea', numbered('la', 'dat', 20, 18 * MB))
	]),
	dir(
		'appmeta',
		[...allAppIds, 'PCSE00274', 'PCSE00411'].map((id) =>
			dir(id, [file('icon0.png', between(18, 46) * KB), file('pic0.png', between(150, 500) * KB)])
		)
	),
	dir('user', [
		dir('00', [dir('savedata', [save('NPXS10001', 1 * MB), save('NPXS10015', 2 * MB)])])
	]),
	dir('temp', [file('sqlite', 8 * MB)]),
	dir('vsh', [dir('etc', [file('vsh.dat', 128 * KB)])]),
	dir('license', [dir('app', [licence('PCSE00274')])])
]);

// uma0: an SD2Vita with a few big items. No device info, so the app estimates its size.

const uma0Root = dir('uma0:', [
	dir('app', [retailApp('PCSE00274', 3.6 * GB, gameData('killzone', 38))]),
	dir('video', [
		file('Feature film.mkv', 3.8 * GB),
		file('Documentary.mp4', 2.2 * GB),
		file('Season 1 E01.mp4', 1.1 * GB)
	]),
	dir('pspemu', [dir('ISO', [file('Kingdom Hearts Birth by Sleep.iso', 1.4 * GB)])]),
	dir('backup', [file('ux0-backup-2026-03.zip', 6.2 * GB)])
]);
addTitle('PCSE00274', 'uma0', 'app', 'Killzone Mercenary', 'UP9000-PCSE00274_00-KILLZONEMERC0001');

const CLUSTER = 32 * KB;
function diskUsage(e: Entry): number {
	if (e.type === 'file') return Math.ceil(e.size / CLUSTER) * CLUSTER;
	return (e.children ?? []).reduce((sum, c) => sum + diskUsage(c), 0);
}

const outDir = join(dirname(fileURLToPath(import.meta.url)), '..', 'src', 'data');
mkdirSync(outDir, { recursive: true });
const scannedAt = '2026-11-24T19:42:00Z';

function writeTree(device: string, root: DirEntry, total: number | null): void {
	const free = total === null ? null : total - diskUsage(root) - 96 * MB;
	const tree = { device, total, free, scannedAt, root };
	writeFileSync(join(outDir, `tree-${device}.json`), JSON.stringify(tree) + '\n');
}

writeTree('ux0', ux0Root, 59.5 * GB);
writeTree('ur0', ur0Root, 3.5 * GB);
writeTree('uma0', uma0Root, null);
writeFileSync(join(outDir, 'titles.json'), JSON.stringify(titles, null, '\t') + '\n');
