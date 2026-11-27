# Research

Findings gathered on 2026-11-27 before writing `docs/spec.md`. Each section lists its sources. Items marked "unverified" need checking on hardware or against a second source.

## Competitors

| | Vita Storage Manager | Free Space Analyzer | PSV Cleaner (storage screen) |
|---|---|---|---|
| Source | [StaticLift/vita-storage-manager](https://github.com/StaticLift/vita-storage-manager) | [theheroGAC/Free-Space-Analyzer](https://github.com/theheroGAC/Free-Space-Analyzer) | [theheroGAC/PSV-Cleaner](https://github.com/theheroGAC/PSV-Cleaner) |
| Last release | v1.0, 2026-11-12 | 1.05, 2025-11-04 | 1.18, 2026-11-17 |
| Code | C, one 3,241-line `main.c`, vita2d, PGF font | C, about 920 lines, vita2d | C, about 11.9k lines, vita2d |
| Devices | ux0 only | ux0, ur0, uma0, imc0 | ux0, ur0, uma0, imc0 |
| Categories | 8 fixed, from paths, title IDs and param.sfo | none; extension filters give one total | 9, by root folder name |
| Views | stacked bar, per-row bars, item detail page | used/free bar, folder list | used/free bar, category table, top folders |
| Drill-down | no | yes, 16 levels, 128 entries per folder | yes, 8 levels, 256 entries per folder |
| Actions | uninstall through the promoter with a checklist; delete extras and saves | recursive delete of anything, no protection | delete unless protected |
| Input | buttons, left stick | buttons | buttons, front touch |
| Threads and cache | scan and delete threads; cache checked against free space | scans on the UI thread on every folder change | one worker, no cache |

### Weak points to beat

1. No treemap exists on the Vita. Searches of GitHub and the web found only these tools.
2. VSM computes "System & Other" as a remainder (`compute_totals_m`, `main.c:1571-1586`) and can't open it. On a modded card it holds `rePatch`, `reAddcont`, `tai`, `appmeta`, `license`, `psm` and `cache`.
3. VSM scans ux0 only; none of the three join a title's parts across devices.
4. VSM replaces non-Latin-1 text with `?` (`safe_text`, `main.c:1954-1985`) because its Latin PGF font overflowed vita2d's glyph cache.
5. Free Space Analyzer freezes on every folder change and undercounts silently past its limits.
6. VSM's categories are fixed. Its `PCS[A-I]` retail test likely files game-card dumps (VCJS, VLJS) as homebrew (inferred, untested). Its settings file has three directives and no editor.
7. Free Space Analyzer deletes anything, including `ur0:tai`, after one confirm.
8. Neither VSM nor Free Space Analyzer supports touch.
9. VSM caps items at 2,000, units at 6,000 and paths at 200 characters.
10. None of them export a report.

### Tricks worth copying

- Free, total and cluster size: `sceIoDevctl(dev, 0x3001, NULL, 0, &info, sizeof info)` returns `{max_size, free_size, cluster_size, unk}` (VSM `main.c:1588-1599`, VitaShell `file.c:973-985`). VitaShell falls back to `sceAppMgrGetDevInfo` for ux0 and detects safe mode when the devctl returns `0x80010030`.
- Size on disk: VSM rounds each file up to the cluster size and estimates exFAT directory entries (`main.c:500-529`).
- Incremental rescan: VSM decides "unchanged" when free space matches to the byte and app fingerprints (mtime and size of the app folder, `eboot.bin`, `param.sfo`) match (`main.c:1638-1668`).
- VSM shows the cached result at once, scans into a second model and swaps; it writes the cache through `.tmp` plus rename.
- Uninstall: load PAF with `{0x400000, 0xEA60, 0x40000, 0, 0}`, load `SCE_SYSMODULE_INTERNAL_PROMOTER_UTIL`, `scePromoterUtilityInit()`, `scePromoterUtilityDeletePkg(id)`, then remove any leftover `ux0:app/<id>` (VSM `main.c:3137-3145`, `1814-1822`). VitaShell also calls `sceAppMgrDestroyOtherApp()` first (`package_installer.c:125-155`).
- VSM keeps saves during an uninstall by renaming them aside and restoring them, re-running the restore at start-up in case it was killed halfway.
- Retail icons come from `ur0:appmeta/<ID>/icon0.png`, because the copies in `ux0:app` are encrypted.
- VitaShell treats an all-zero `sce_sys/package/work.bin` as custom homebrew (`refresh.c:45-56`).
- Read `SCE_SYSTEM_PARAM_ID_ENTER_BUTTON` to swap × and ○.
- vita2d notes from VSM, if vita2d is ever used: call `vita2d_wait_rendering_done()` each frame, keep textures in CDRAM.

## Rust on the Vita

State on 2026-11-27. The NAS has VitaSDK at `~/vitasdk` (gcc 15.2.0), cargo-vita 0.2.2 (newest on crates.io) and one toolchain, `nightly-2026-06-01` with `rust-src`. The NAS's vdpm has only vitaGL and vitashark installed, so SDL2 needs `vdpm sdl2` there; the Mac was not checked.

- **std.** The [target doc](https://doc.rust-lang.org/nightly/rustc/platform-support/armv7-sony-vita-newlibeabihf.html) says std mostly works; `std::process` returns errors. `read_dir`, metadata, create, write and `remove_dir_all` are covered by the [vita-rust std tests](https://github.com/vita-rust/examples/blob/main/crates/0-std-tests/src/tests_fs.rs).
- **Large files.** On this target `off_t` is a 32-bit `c_long` ([libc newlib](https://github.com/rust-lang/libc/blob/main/src/unix/newlib/mod.rs)), and newlib copies the 64-bit `SceIoStat.st_size` into it ([syscalls.c](https://github.com/vitasdk/newlib/blob/vita/newlib/libc/sys/vita/syscalls.c)). Files of 2 GiB or more get wrong sizes through `std::fs`.
- **Directory reads.** `DirEntry::file_type()` calls `metadata()` on Vita, so std costs a second stat per entry, while `SceIoDirent` already carries the full `SceIoStat`. Raw `sceIoDread` gets name, 64-bit size, mode and times in one call.
- **Paths.** Sources disagree. tailscale-vita found raw writes to `ux0:/data/...` silently lost and normalises to `ux0:data/...`; syncthing-vita found listing top-level `ux0:music` can fail while `ux0:/music` works. Store paths as device plus components and test both spellings for writes.
- **Symlinks.** exFAT has none; `lstat` equals `stat`. VitaShell "symlinks" are ordinary files starting `F1 1E 00 00`.
- **Threads.** `std::thread` runs on pthread-embedded and works with explicit stack sizes (tailnet in `/workspace/tailvita-mcp`).
- **Graphics.** SDL2 from vdpm "fully works on Vita" per the [vita-rust book](https://github.com/vita-rust/book/blob/main/src/dev/graphics.md), with an [official example](https://github.com/vita-rust/examples/tree/main/crates/3-sdl); [retsend](https://github.com/mxmgorin/retsend) ships with it in 2026. SDL2 on Vita draws through GXM and offers no GL. The software framebuffer route is shipped by [syncthing-vita](https://github.com/GeoffreyMetais/syncthing-vita). vita2d's Rust bindings are new and untested; wgpu and winit have no usable Vita backend.
- **Input.** vitasdk-sys 0.3.3 has `SceCtrl_stub` and `SceTouch_stub`. Through SDL2, touch arrives as finger events from separate front and back devices; set `SDL_HINT_TOUCH_MOUSE_EVENTS=0`.
- **System data.** `SceSqlite_stub` exports the `sqlite3_*` API; load `SCE_SYSMODULE_SQLITE` first and declare the functions with `extern "C"`. rusqlite on Vita is unverified; avoid it. `ScePromoterUtil_stub` is in vitasdk-sys.
- **cargo-vita quirks.** It sets `RUSTFLAGS` itself, so `.cargo/config.toml` rustflags are ignored ([build.rs](https://github.com/vita-rust/cargo-vita/blob/main/src/commands/build.rs)); put link arguments in `build.rs`. It reads `build_std` from the first default workspace package. Its default fself flag `-s` (safe mode) blocks restricted APIs; set `vita_make_fself_flags = []`.
- **Conventions from tailnet.** `rust-toolchain.toml` pins `nightly-2026-06-01`; release profile `panic = "unwind"`, `lto = true`, `opt-level = 2`; `build.rs` adds `-Wl,--defsym,__sce_headroom=0x1000` to avoid "segment 1 overlaps"; `TARGET_AR=arm-vita-eabi-ar` on the Mac; a panic hook writes to the log file.
- **Memory.** newlib's heap is one block, 128 MiB by default; override with `_newlib_heap_size_user`. `ATTRIBUTE2=12` raises the main budget to 365 MiB. Set `sceUserMainThreadStackSize` explicitly.
- **CI.** The `ghcr.io/vita-rust/vitasdk-rs` image stopped rebuilding in May 2026. Copy [retsend's workflow](https://github.com/mxmgorin/retsend/blob/main/.github/workflows/build-vita.yml) instead: a dated nightly with `rust-src`, vdpm at a fixed commit with `vdpm install sdl2`, cached `~/vitasdk`, `cargo install cargo-vita --version 0.2.2 --locked`.
- **wasm.** The core crate compiles to `wasm32-unknown-unknown` as long as it has no I/O or threads.

## Treemap layout and interaction

### Layout algorithms

From Bederson, Shneiderman and Wattenberg, [Ordered and Quantum Treemaps](https://www.cs.umd.edu/~ben/papers/Bederson2002Ordered.pdf) (2002), 100 items at one level:

| Algorithm | Avg aspect ratio | Avg change |
|---|---|---|
| Slice-and-dice | 304.00 | 0.25 |
| Pivot-by-middle | 3.51 | 2.95 |
| Strip | 2.83 | 7.01 |
| Squarified | 1.19 | 14.82 |

- [Squarified](https://www.win.tue.nl/~vanwijk/stm.pdf) gives the best aspect ratios. Its weak point is stability when sizes change; drilling in changes no sizes.
- [Snap-zoom](https://iihm.imag.fr/publs/2007/InfoVis07-ztm-blanch.pdf) (Blanch and Lecolinet 2007) stretches the target folder to fill the window so nothing on screen moves.
- GrandPerspective builds a Huffman-style binary tree per folder (`TreeBalancer.m`) and splits along the longer side (`TreeLayoutBuilder.m`).
- Tiny files: QDirStat uses a 3 px minimum tile (`DefaultMinTileSize`); DaisyDisk and gp-treemap merge small items into an "other" block; GrandPerspective culls below one pixel centre; WinDirStat draws folder frames only from 5 px.

### Rendering

- WinDirStat's cushions follow [van Wijk and van de Wetering](https://www.win.tue.nl/~vanwijk/ctm.pdf); WinDirStat 2 now ships a Flat preset. Bruls et al. describe frame widths shrinking per level, `d_l = ceil(w·f^(l-1))`, which is the basis for narrowing gutters.
- vita2d's `vita2d_draw_rectangle` costs a shader bind, a uniform reservation and a `sceGxmDraw` per rectangle; 50k per frame would swamp the CPU. Its temp pool is 1 MB and its shared index buffer covers about 10,922 rectangles per draw. Render the map once to a texture instead.
- GXM supports P8 paletted textures. A 960×544 P8 texture is 510 KB; a u32 hit-test buffer is 2 MB.

### Interaction references

- GrandPerspective: arrow keys move a virtual cursor (`moveSelectedItem`); "selection focus" moves up the folder chain; masks hide non-matching files in place while filters re-lay out.
- WinDirStat outlines files of a selected extension without dimming others; QDirStat dims everything outside a branch.
- DaisyDisk: pinch-open drills in, pinch-close goes up; items collect in a Collector before deletion.
- ncdu: arrows move through items, `d` deletes with confirmation, `r` refreshes a folder.
- A tap can't tell a file from its folder; tapping again or a branch list resolves it (Blanch and Lecolinet).

### Scanning

- QDirStat measured system calls as the main scan cost; `fstatat()` alone saved 25%.
- ncdu 2.5 threads each scan their own folder and push subfolders to a 16-slot queue only when there's room; an early version with 8 threads ran about 3x slower on a warm cache from lock contention.
- QDirStat cut one load from 24.6 s to 6.5 s by updating views less often during the scan.
- ncdu 2 uses 25 B per file and 56 B per folder plus names. A 32 B node plus a shared name buffer is about 15 MB for 300k entries.

## Vita storage layout

Sources are listed at the end of this section. psdevwiki and wiki.henkaku.xyz were read through Wayback Machine snapshots because both block automated clients.

### Devices

| Mount | Backing | Treatment |
|---|---|---|
| ux0 | memory card, or internal storage on a 2000/PSTV, or SD2Vita/USB through StorageMgr/YAMT | scan |
| uma0, imc0, xmc0 | USB/PSVSD/SD2Vita, internal 1 GB, Sony card when not ux0 | scan, same rules as ux0 |
| grw0 | game card writable area, or a remapped device | scan |
| gro0 | game card read-only | counts toward its title, never deletable |
| ur0 | internal user partition: tai, app.db, LiveArea cache | show, locked |
| os0, vs0, vd0, tm0, ud0, sa0, pd0, sd0 | system | hide |

Mount names don't identify the medium; StorageMgr and YAMT remap freely, so treat {ux0, uma0, imc0, xmc0, grw0} as interchangeable. In HENkaku safe mode VitaShell lists only ux0.

### Paths

| Path | Holds | Protection | Default category |
|---|---|---|---|
| `{dev}:app/<TID>` | installed app or game | managed | from title kind |
| `{dev}:patch/<TID>` | update (`CATEGORY=gp`) | caution | owner, update |
| `{dev}:addcont/<TID>/<label>` | DLC | caution | owner, DLC |
| `{dev}:license/...`, `ux0:nonpdrm/...` | licences | never | system |
| `{dev}:appmeta/<TID>` | icons and metadata copied at install | managed | owner, meta |
| `{dev}:user/00/savedata/<dir>` | saves | caution | saves |
| `{dev}:rePatch/<TID>`, `reAddcont/<TID>` | rePatch overlays | caution | owner, mod |
| `{dev}:psm/<TID>` | PlayStation Mobile games | managed | games, PSM |
| `{dev}:theme/<CONTENT_ID>` | themes | managed | apps, theme |
| `{dev}:bgdl/t/<n>` | background downloads | caution | cruft if stale |
| `{dev}:temp` | system temp | safe | cruft |
| `{dev}:data/psp2core-*.psp2dmp` | crash dumps | safe | cruft |
| `ux0:data/pkg` | VitaShell install staging | safe | cruft |
| `ux0:data/{gtasa,Bully,maxpayne,gta3,xash3d,Quake}` | port data | caution | games, port |
| `ux0:data/{retroarch,DaedalusX64}` | emulator data | caution | apps, emulator |
| `ux0:data/RetroFlow/ROMS/<System>` | ROMs | caution | games, ROM |
| `{dev}:pspemu/ISO/*.{iso,cso,zso,dax}` | PSP games | caution | games, PSP |
| `{dev}:pspemu/PSP/GAME/<ID>` | PS1, PSP homebrew, PSN PSP games | caution | games or apps |
| `{dev}:pspemu/PSP/SAVEDATA`, `SAVESTATE` | PSP saves and savestates | caution | saves |
| `{dev}:tai` | plugins and config | never | system |
| `ux0:VitaShell` | VitaShell config | caution | apps |
| `{dev}:pkgj/<CONTENT_ID>` | partial downloads | safe | cruft |
| `**/*.vpk` | leftover installers | safe | cruft |
| `{dev}:{video,music,picture}` | system media libraries | caution | media |
| `ux0:id.dat`, `iconlayout.ini`, `mtp`, `mms`, `SceIoTrash` | system files | never | system |
| `ur0:shell/db/app.db` | SceShell app database | never | system |

There's no VitaShell recycle bin and no `PSP/GAME/PBOOT` folder; `PBOOT.PBP` is a file.

### Classification signals

- param.sfo CATEGORY: `gd` game (also the vita-mksfoex default, so homebrew is `gd` too), `gp` patch, `gdc`/`gpc` non-game app, `gda` system app, `gdd` background app, `ac` DLC, `sd` save.
- vita-mksfoex defaults mark homebrew: `CONTENT_ID` generated as `HB0001-<TID>_00-0000000000000000`.
- Title IDs: `NPXS\d{5}` system; `PCS[A-H]\d{5}` retail Vita; `PCSI\d{5}` first-party apps; `V[CL](JS|JM|AS)\d{5}` Japanese and Asian cards; `U[CL][UEJAKH][SMDTB]\d{5}` PSP UMD; `S[CL][UEPJAK][SMDT]\d{5}` PS1 disc; `NP[A-Z][EFIJ]\d{5}` PS1 Classic; `NP[A-Z][GHXZ]\d{5}` PSP digital and minis.
- Structural signals for `app/<TID>`, most reliable first: `menucolor.bin` means Adrenaline bubble; `HB0001-` content ID means homebrew; `sce_pfs/` or a licence means retail; all-zero `work.bin` means homebrew; then the title ID pattern.
- `ur0:shell/db/app.db`: `tbl_appinfo(titleId, key, val)` keyed by fnv1a32 of the SFO key name (CATEGORY `566916785`, TITLE_ID `278217076`); `tbl_appinfo_icon` has titles.
- PSP SFO CATEGORY values (`UG`, `MG`, `ME` for PS1, `EG`, `PG`, `MS`) are unverified.

### Delete routes

- Never offer: system partitions, `tai`, app.db, `ur0:user`, `id.dat`, `license`, `nonpdrm`, `iconlayout.ini`, `mtp`, `mms`, `SceIoTrash`, the h-encore chain (`PCSG90096`, `bootstrap.self`), Adrenaline's `flash0` and `adrenaline.bin`.
- Deleting `ux0:app/<TID>` by hand leaves app.db stale; VitaShell's Refresh LiveArea only adds missing titles. Use the promoter route.
- Never delete `bgdl/t/*` while it's queued.

### Sources

- [wiki.henkaku.xyz Partitions](https://wiki.henkaku.xyz/vita/Partitions), [SceIofilemgr](https://wiki.henkaku.xyz/vita/SceIofilemgr)
- psdevwiki: [Partitions](https://www.psdevwiki.com/vita/Partitions), [Files on the PS Vita](https://www.psdevwiki.com/vita/Files_on_the_PS_Vita), [PARAM.SFO](https://www.psdevwiki.com/vita/PARAM.SFO), [App.db](https://www.psdevwiki.com/vita/App.db), [Title ID](https://www.psdevwiki.com/vita/Title_ID)
- VitaShell: [file.c](https://github.com/TheOfficialFloW/VitaShell/blob/master/file.c), [utils.c](https://github.com/TheOfficialFloW/VitaShell/blob/master/utils.c), [refresh.c](https://github.com/TheOfficialFloW/VitaShell/blob/master/refresh.c), [package_installer.c](https://github.com/TheOfficialFloW/VitaShell/blob/master/package_installer.c)
- [vita-headers](https://github.com/vitasdk/vita-headers), [vita-mksfoex](https://github.com/vitasdk/vita-toolchain/blob/master/src/vita-mksfoex/vita-mksfoex.c)
- [StorageMgr](https://github.com/CelesteBlue-dev/PSVita-StorageMgr), [YAMT](https://github.com/SKGleba/yamt-vita), [vita.hacks.guide](https://vita.hacks.guide/storagemgr)
- [Adrenaline](https://github.com/TheOfficialFloW/Adrenaline), [NoNpDrm](https://github.com/TheOfficialFloW/NoNpDrm), [NoPspEmuDrm](https://github.com/LiEnby/NoPspEmuDrm), [rePatch](https://github.com/dots-tb/rePatch-reDux0), [pkgj](https://github.com/blastrock/pkgj)
- [RetroFlow](https://github.com/jimbob4000/RetroFlow-Launcher), [libretro Vita guide](https://docs.libretro.com/guides/install-psv/), [gtasa_vita](https://github.com/TheOfficialFloW/gtasa_vita), [vitaQuake](https://github.com/Rinnegatamante/vitaQuake)

## Design source

The site's source is `/workspace/personal-website-v3` (Astro 5, Tailwind 4); tokens are in `src/styles/global.css` lines 33-94.

- Geist Sans throughout, Martian Mono for paths and code. Both OFL-1.1. (VitDirStat uses the Vita system font for now.)
- Hierarchy from size and weight; caps and tracking are almost never used. Headings use negative tracking (-0.035em).
- Colour means only "which section you're in". Hover adds a 6-8% foreground tint, never colour.
- 1px hairlines, a 4/8/12/16/24/32/48/64 spacing scale, 24 px mobile and 64 px desktop margins, flush-left ragged-right text, dates hung at the right edge.
- Motion: 150 ms and 200 ms on `cubic-bezier(0.22,1,0.36,1)`.
- Not carried over: 12 px rounded cards, pills, centred page titles, spring press motion.
