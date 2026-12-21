# VitDirStat spec

VitDirStat is a disk usage analyzer for the PS Vita. It scans the Vita's storage devices and draws them as a block treemap, in the tradition of WinDirStat and GrandPerspective, with a flat, square-edged look taken from the Swiss design of [liambsullivan.com](https://liambsullivan.com). It is written in Rust.

This spec records the decisions made before the first line of code. `docs/research.md` has the research behind them.

## Why another storage app

Three Vita apps show storage use today, and none of them draws a treemap.

- [Vita Storage Manager](https://github.com/StaticLift/vita-storage-manager) has 8 fixed categories, scans ux0 only, has no folder browser and no touch input. Its "System & Other" bucket is whatever is left over, and it can't be opened.
- [Free Space Analyzer](https://theherogac00.itch.io/freespaceanalyzer) is a folder list. Its extension filters miscount: `.bin` catches every homebrew `eboot.bin`, and Vita games don't count as games.
- [PSV Cleaner](https://github.com/theheroGAC/PSV-Cleaner) has a storage screen that sorts files by root folder name only.

VitDirStat's advantages:

1. A block treemap of every mounted device, plus a combined view.
2. Categories decided by ordered, editable rules, with subtypes and per-title overrides, so the user decides what counts as a game, an app or media.
3. A Library view that groups a title's base app, update, DLC, mods, data and saves into one block, across devices.
4. Tapping a type in the legend greys out everything else in the treemap.
5. Full touch and full button control.
6. Safe deletion with a reason shown for every locked item, and uninstall through the system's promoter so LiveArea stays consistent.

## Platform and stack

| Item | Choice |
|---|---|
| Title ID | `VDST00001` |
| Language | Rust, std, `nightly-2026-06-01` with `rust-src` |
| Build | cargo-vita 0.2.2, VitaSDK, `cargo vita build vpk --release` |
| Graphics | SDL2 from vdpm (2.32.8) through rust-sdl2 0.38, drawing on the GPU |
| Fallback graphics | software framebuffer through `sceDisplay` |
| Text | the Vita's system font through libpvf (Latin sans-serif, `ltn0.pvf` regular and `ltn4.pvf` bold) for now; revisit custom fonts later |
| Scanner | raw `sceIoDopen` / `sceIoDread`, on worker threads |
| App data | `ux0:data/VitDirStat/` (cache, `rules.toml`, `settings.toml`, `reports/`, `log.txt`) |
| Permissions | unsafe homebrew (`vita_make_fself_flags = []`); needed for ur0, other devices, devctl and the promoter |

Constraints the research found:

- `std::fs` reports wrong sizes for files of 2 GiB or more on this target, because newlib's `off_t` is 32-bit. The scanner must read sizes from `SceIoStat` through `sceIoDread`, which also saves one stat call per entry.
- cargo-vita sets `RUSTFLAGS` itself, so link arguments go in `build.rs`, not `.cargo/config.toml`.
- Free, total and cluster size per device come from `sceIoDevctl(dev, 0x3001)`. In safe mode that call fails, and the app should tell the user to enable unsafe homebrew.
- Walk the tree iteratively, never recursively, and set the main thread stack and newlib heap size explicitly.

### Workspace layout

```
crates/vitdirstat-core   pure Rust, no I/O; tested on the host, later compiled to wasm
crates/vitdirstat        the Vita app: scanner, SDL2 frontend, input, devices, promoter
mockup/                  Vite + TypeScript + Svelte 5 web mockup
docs/                    spec, research
```

`vitdirstat-core` holds the tree arena, the squarified layout, the classification rules engine, the `param.sfo` parser, the title ownership pass, the size formatting, and a `DirSource` trait the scanner drives. It has no `std::fs`, no threads and no clock, so the same code runs in host tests, on the Vita and in WebAssembly.

## Screens and navigation

The screen is 960×544.

```
┌──────────────────────────────────────────┬───────────────────┐
│ VitDirStat   ux0: / data / gtasa         │  ux0  uma0  ur0  All
│ Folders   Library                        │                   │
├──────────────────────────────────────────┼───────────────────┤
│                                          │ gtasa             │
│                                          │ 2.41 GB (9.8%)    │
│            treemap ~700×440              │ Games › Ports     │
│                                          │ ───────────────── │
│                                          │ ■ Games   41.2 GB │
│                                          │ ■ Apps     6.1 GB │
│                                          │ ■ Media    3.0 GB │
│                                          │ ■ Saves    0.4 GB │
│                                          │ ■ Cruft    1.1 GB │
├──────────────────────────────────────────┴───────────────────┤
│ × Open  ○ Up  △ View  □ Mark  START   Scanned 27 Nov ⟳ 18.3 GB │
└──────────────────────────────────────────────────────────────┘
```

- **Header.** The wordmark "VitDirStat", a breadcrumb path in the current tab, the two tabs, and the device switcher: every mounted storage device plus "All".
- **Main area.** The current tab's view.
- **Sidebar.** Details of the selection (name, size, share of the current view, category › subtype, owner, protection), then the legend.
- **Footer.** Button hints on the left. On the right, the scan date with a rescan icon, then free space. In a list, L and R have a hint each, "L Sort" and "R Reverse", and the scan date goes when the FTP address leaves no room for it. During a scan, a progress bar in the foreground colour runs along the bottom edge.

### Tabs

L and R switch between two tabs.

- **Folders** is the real directory tree of the current device.
- **Library** groups storage by owning title: category, then title, then the title's parts (base, update, DLC, mods, data, saves). Things that can't be tied to a title go in an "Unassigned" block inside their category. Titles span devices, so a game on ux0 with data on uma0 is one block.

### Views

△ cycles the main area of the current tab through three views. The sidebar stays the same in each.

1. **Map**, the treemap.
2. **Largest**, a ranked list of what the tab contains. In Folders it lists files and folders by size. In Library it lists titles by their combined size.
3. **Marked**, the delete queue for this tab, with a total and the delete action.

The legend highlight greys out non-matching rows in the lists the same way it greys out tiles.

Largest and Marked sort by size, name or date modified, either way round. Largest still picks its 300 rows by size, and the sort only orders them; Marked keeps its Delete row last. Each key starts in one order, largest first, A to Z or newest first, and reversing gives the other. Ties go by name. In a list, L steps to the next key and R reverses the order; the Start menu's Sort row and a tap on the sort in the list's header do the same. The header shows the sort on the right, such as "Name, A to Z", before Marked's count and total. A change keeps the selection on the same item. Sorted by date, each row's second line starts with the date, such as "19 Nov 2026, ux0:app". The sort is the `list_sort` setting ("Sort lists" under Display and behaviour), saved as soon as it changes and shared by both lists.

A file's date is its own modified time, and a folder's is the folder's own, which changes when an entry is added or removed inside it but not when a file inside changes. The scan reads both from `sceIoDread`'s stat, which the Vita keeps in UTC, so no extra reads are needed, and the list shows them in local time. The time is a u32 of seconds in the node's padding, so a node stays 48 bytes. A folder read again after a file operation keeps the date it had until the next full scan.

### Devices

- Every mounted user storage device gets its own treemap: ux0, uma0, imc0, xmc0, grw0.
- ur0 is shown, and locked.
- "All" puts each device in as one top-level tile.
- os0, vs0, vd0, tm0, ud0, sa0, pd0, gro0 and the debug devices are hidden. gro0 (game card, read-only) counts toward its title in Library but is never deletable.

## Treemap

### Layout

- Squarified (Bruls, Huizing and van Wijk), with each folder's children sorted by size once when the scan finishes.
- Rectangles snap to whole pixels. The minimum tile is 3 px. Files below that merge into one "N small files" block per folder, so no area is left blank.
- Going into a folder uses snap-zoom. The folder's rectangle stretches to fill the map, so nothing already on screen moves, and only the newly visible deeper levels are laid out.
- Selection works one level at a time. The current folder's children are the selectable tiles. Deeper levels are drawn inside them for texture and context but can't be selected until you go in.

### Rendering

Flat and minimal: clean lines and sharp edges. No cushion shading, gradients, bloom or glow.

- Flat fills in the category colour, or a subtype step of it.
- The header is one 48 px row: the wordmark and breadcrumbs on the left, the Folders and Library tabs on the right, the device tabs over the sidebar. The map is one block for the open device or folder, with no frame per top-level folder. Above it, a title line shows the device tab's label (ux0, All) or the open folder's name, then the size in muted text. The title sits on the same line as the first line of the sidebar. The map has a 24 px margin on the left, right and bottom, lined up with the wordmark.
- Tiles have no gutters and no borders. Each file is shaded the way GrandPerspective does it: two linear ramps meet on the top-left to bottom-right diagonal, so the top and left edges are lighter and the bottom and right edges darker, and neighbours read apart by shade alone. The ramp runs 256 shades from the category colour, darker by lowering brightness and lighter by raising it, then washing out saturation once brightness is full. Its intensity is 0.4 (GrandPerspective defaults to 0.5). On the Vita the ramp is quantised into the paletted (P8) map texture: each colour step (a category's plain colour, or one of its subtypes) gets 6 palette entries sampled at ramp shades 0, 43, 85, 128, 192 and 255, so the fourth entry is the step colour itself. A 4×4 ordered dither spreads the shades in between over neighbouring pixels. The 35 steps take 210 of the 240 entries after the 16 interface colours.
- Square corners everywhere.
- The selection is a 2 px outline in the foreground colour, inset by 2 px, or drawn flush on tiles narrower or shorter than 8 px so thin slivers keep a visible cursor. A toast hides only outlines that overlap its card.
- The map has no labels on tiles. The sidebar names and sizes the selected folder or Library section.
- Text draws into the same P8 buffer. Entries 226 to 239 hold seven partial shades each of the foreground and the muted text colour over the background, so glyph edges stay antialiased at eight levels. The Latin face has no ○ and substitutes `>` for ›, so the app draws both itself: ○ as a ring and › as two strokes. Protection notes are written to fit three lines of the sidebar at 13 px.
- The CPU draws the map into a 960×544 paletted (P8) texture whenever the layout changes. The same pass fills a hit-test buffer that maps each pixel to its item. Each frame the GPU draws that texture plus the overlays: selection, labels, cursor. Greying out other types only rewrites the 256-entry palette, so it's instant and can fade over a few frames.
- Freed space after a delete shows as hatched tiles until the next rescan.

### Legend

- Seven categories, each with a total size. Each row expands to its subtypes.
- Tapping a row (or × on it with the sidebar focused) solos that type. Every tile of another type turns flat grey (#262626 in dark mode), and the seams and folder lines stay visible so the folders can still be read. Tapping the same row again clears the highlight. Selecting another row switches to it.
- Soloing a subtype greys out the rest of its category too.
- "Show only" (in the Start menu) lays the map out again with only the soloed type's files. The grey-out keeps the layout; "Show only" changes it.

## Categories and colours

The categories use liambsullivan.com's section colours, in the site's dark and light values. Subtypes are lighter and darker steps of their category's colour.

| Category | Site token | Dark | Light | Subtypes |
|---|---|---|---|---|
| Games | engineering | #81d7a5 | #007a37 | Vita retail, homebrew games, PSP, PS1, ROMs, ports, PSM |
| Apps | career | #7baeff | #1f4fff | homebrew apps, emulators, Adrenaline bubbles, plugins, themes, unowned data |
| Media | design | #e99af7 | #c800e0 | videos, music, pictures |
| Saves | photography | #f5cf77 | #957000 | Vita saves, PSP saves, savestates |
| System | walnut | #cea580 | #5c3a21 | licences, plugins, databases, system files |
| Cruft | writing | #ffa581 | #e8360a | temp, crash dumps, partial downloads, installers, orphans |
| Other | rail grey | #8a8a8a | #5a5a5a | |

PNC orange from the site is unused, because it sits too close to the writing red-orange. The site's #ff8400 brand orange belongs to liambsullivan.com and doesn't appear in the app.

In settings, categories can be renamed and switched off. A category that's off sends its files to the next rule that matches.

## Classification rules

Rules live in `ux0:data/VitDirStat/rules.toml`, and the app ships a default set. The app reloads the file on rescan.

- Rules are ordered, and the first match decides the category.
- Protection is decided separately: the strictest level among all matching rules wins. Editing or reordering rules can't remove protection by accident.
- A rule can match on a path glob (case-insensitive, `{dev}` expands to every user storage device, `{TID}` captures a title ID segment), extension, title ID pattern, `param.sfo` CATEGORY, the owning title's kind (retail, homebrew, Adrenaline bubble), and files present in the folder.
- Each "never" rule carries a plain explanation that the app shows when the user tries to delete a match.
- On the device, the settings screen lists the built-in rules with on/off switches, and "Reclassify as…" in the Start menu adds a per-title or per-folder override. Writing new glob rules happens in the file.

Signals the default rules use (details and sources in `docs/research.md`):

- `ux0:app/<TID>` with `menucolor.bin` is an Adrenaline bubble.
- `CONTENT_ID` starting with `HB0001-`, or an all-zero `sce_sys/package/work.bin`, is homebrew.
- `sce_pfs/`, a licence in `ux0:license/app/<TID>`, or a retail title ID (`PCS[A-H]\d{5}`, `V[CL](JS|JM|AS)\d{5}`) is retail.
- `PCSI\d{5}` is a first-party app. `NPXS\d{5}` is system.
- PSP and PS1 titles live in `pspemu/ISO` and `pspemu/PSP/GAME`; IDs and `EBOOT.PBP` SFO data tell them apart.
- ROM extensions count as games anywhere. Ambiguous extensions (`.bin`, `.zip`, `.7z`, `.img`) count only inside a ROM folder.
- Known port and emulator folders under `ux0:data` (gtasa, Bully, maxpayne, gta3, xash3d, Quake, retroarch, DaedalusX64 and others) map to their categories and owners through an editable table.

## Ownership (Library tab)

1. Build a title table from every device's `app/*/sce_sys/param.sfo`, `ur0:app`, gro0, `ur0:shell/db/app.db` (read-only, through the system SQLite), `pspemu/PSP/GAME` and `pspemu/ISO`.
2. Attribute by path: `app`, `patch`, `appmeta`, `rePatch`, `reAddcont`, `addcont`, `psm`, `cache`, `license` and `grw0` folders named `<TID>` go to that title.
3. Saves map through `INSTALL_DIR_SAVEDATA` (or the title ID) and its `_ADD_x` variants. A save claimed by no title is an orphan save.
4. `ux0:data/<folder>` matches through the editable table, then a folder named after an installed title ID, then a fuzzy match on title names with a confidence score. Anything left is "unowned data".
   - The name match also accepts the title's name with a suffix (`starfox_old_20260101`, 90%) and a folder that starts with a homebrew title ID's letters (`abcd_vita` for ABCD00001, 85%), or that those letters start with (`wxy` for WXYZ00001, 70%). Matches under 50% don't count.
   - Data owned by an installed title takes that title's class, unless a more specific rule (ROMs, savestates) already claimed it.
   - A homebrew title whose data folder is at least 64 MiB and bigger than its app folder counts as a port (Games › Ports), with its data. Ports ship a small eboot and load the game from ux0:data.
   - Owners are worked out after each scan, from every app's `param.sfo`, and saved with the cache. Folders no rule claims, such as `ux0:app` and `ux0:data` themselves, read "Mixed, mostly <largest category>". The CSV's owner column names the title or data-table owner.
5. A title in app.db or gro0 with no `ux0:app` folder is a game card title; its update and saves are not orphans.

## Scanning

- On launch the app shows the cached scan straight away, stamped with its date. The rescan icon next to the date starts a new scan, as does Rescan in the Start menu. If the device's free space differs from the cached value, it shows "Card changed since last scan. Rescan?" It never rescans a whole device on its own.
- After a file operation, the app reads again only the folders the job changed: the destination, the parent of each source it moved, renamed or deleted, the staging area for an extract or install, and `ux0:app` for an install. A new folder reads its parent again. Each folder's fresh contents replace the old ones in the tree, the sizes above it follow, the owners are worked out again, free space is read, and the cache is saved, all on a thread of its own. The view and selection carry over to the new tree, before the next input reads it. The Start menu and Details stay open while the item they act on is still there, and close otherwise. A dry run, or a job whose items all failed or stopped before anything changed, reads nothing.
- The treemap updates after a second without input. Each update waits at least 700 ms or six times the cost of the last update, whichever is longer. On a single device the map counts new files and adds up the folder totals again. The All view rebuilds its totals because combining trees changes node IDs. Only finished maps enter the tab cache. A press reuses the last map, and a slow frame never costs a press. The progress bar updates independently. The map's total stays at the device's used space as the grey "not scanned yet" block shrinks.
- Sizes default to space on disk: each file rounded up to the device's cluster size. Settings can switch to logical bytes, and the detail panel shows both.
- The cache (format 3, which added each entry's modified time) is a binary snapshot written atomically (`.tmp` then rename) to `ux0:data/VitDirStat/cache-<device>.bin`. Deletes made in the app update it directly. It records the device's total and free space read after the file is written, so the write itself doesn't count as a change. Free space within 1 MiB of the recorded value still counts as unchanged, because the app's log grows on its own. A cache from another format version or cluster size is ignored and the card is scanned again.
- The Start menu's right column holds the device switcher, Rescan and Export report; its left column has the file operations (see "File operations"). Until the Library tab exists, L and R step through the device tabs on the map; in a list they sort it (see "Views"). A tab change or a full Rescan closes the Start menu and Details, since both act on the old tree's selection; the app drops node ids that don't fit the tree it's handed instead of reading past it. Buttons don't come from SDL's events: a thread samples the pad (`sceCtrlPeekBufferPositive2`) every 4 ms while buttons are in use and every 16 ms after 2 s without a change, and queues each press and release, so a tap shorter than a slow frame still counts. Holding a direction repeats it every 50 ms after 300 ms, so a list or the map can be scrubbed. Only the direction pressed last repeats, and a repeat queues only once the frame loop has taken the last press, so the selection stops when the button is let go. The thread runs above the main thread's priority: the Vita doesn't share a core between equal priorities, so at the same priority a long glyph render or layout could hide a whole press from it. L and R are the handheld's triggers or the PS TV's L1 and R1. The scanner works through the devices in tab order.
- Two workers share a folder queue. Each reads a whole folder with `sceIoDread` and closes it before opening another. A manual rescan visits every folder. A file can change size without changing its parent folder's timestamp. After an app operation, only the affected folders need that check.
- During a scan the app requests 444 MHz for the CPU and 222 MHz for the bus when either runs more slowly. The last scan to finish or stop for USB restores the clocks the app changed. It leaves a clock alone if another tool changed it during the scan.
- The scanner lets the UI draw between batches of sorted folders. The All tab, reports and the owner lookup can share a finished tree. A new scan can reuse the memory once those readers have finished. A late owner lookup or cache save cannot replace a newer scan.
- Cache recovery decodes each candidate once and keeps the first tree that passes the checks. On launch, the app rotates a log at 512 KiB, or 1 MiB with the trace flag. See [scan timings](scan-performance.md) for the hardware measurements.
- While scanning, the app keeps a heap of the largest files for the Largest view.

## Controls

× and ○ swap automatically on units whose system setting makes ○ confirm (`SCE_SYSTEM_PARAM_ID_ENTER_BUTTON`).

| Button | Treemap or list focused | Sidebar focused |
|---|---|---|
| D-pad | move between tiles spatially; in a list ↑ and ↓ move a row, and ← and → a page of the rows it shows, stopping at the first and last | move through legend rows |
| × | go into folder, or open file details | solo that type |
| ○ | up one level | clear highlight, focus back to the main area |
| △ | cycle view: Map, Largest, Marked | same |
| □ | mark or unmark for deletion | mark everything of this type in the view |
| L / R | previous or next tab; in Largest or Marked, next sort key or reverse the order | same |
| Select | move focus between main area and sidebar | same |
| Start | menu | same |
| Left stick | free cursor that selects the tile under it | scroll |

D-pad movement in the treemap uses a virtual cursor, as GrandPerspective does: the cursor keeps its position on the other axis, steps 1 px past the selected tile's edge, and selects whatever tile the hit-test buffer has there, skipping the margin.

Front touch:

- Tap a tile to select it. Tap it again to go in.
- Pinch out to go in, pinch in to go up. A two-finger tap also goes up.
- Long-press a tile to open the Start menu for it.
- Tap a legend row to solo that type; tap again to clear.
- Tap a tab or device in the header to switch to it.

The rear touchpad moves a hover crosshair that shows details live. It never selects or deletes, and touches near its edges are ignored.

The PSTV gets the same button map without touch.

### Start menu

```
┌ gtasa  2.41 GB  Games › Ports ───────┐
│ Details                              │
│ Mark for deletion                    │
│ Delete…  /  Uninstall…               │
│ Reclassify as…                       │
│ Show only Games                      │
├──────────────────────────────────────┤
│ Device   ux0  uma0  ur0  All         │
│ Rescan                               │
│ Export report                        │
│ Settings                             │
└──────────────────────────────────────┘
```

The top half follows the current selection. A locked item still lists Delete, greyed out, with its reason underneath.

## Deleting

Four protection levels:

| Level | Examples | Behaviour |
|---|---|---|
| Never | `tai`, `id.dat`, `license`, `nonpdrm`, `ur0:shell`, `ur0:user`, system partitions | Can't be marked. The Start menu and Details give the rule's explanation. |
| Managed | `app/<TID>`, `appmeta/<TID>`, `psm`, themes | Routed to Uninstall. |
| Caution | saves, patches, DLC, ROMs, media, port data | Deletable. The confirm adds a warning line when the rule explains one. |
| Safe | `temp`, crash dumps, `data/pkg`, leftover `.vpk` files, stale partial downloads | Deletable without a warning. |

A lock explanation names the category, the rule and the consequence. The rule's `explain` is a clause that reads after "Locked because", so a toast or a menu note says it in one sentence:

> Locked because HENkaku loads your plugins from here.

The Details popup adds the category and the rule: "System › Plugins is locked by rule `tai` because HENkaku loads your plugins from here."

Flow:

1. Mark items with □ or from the Start menu. The Marked view lists them with sizes and a total. On the map, a marked item gets a 2 px yellow border (#ffd60a dark, #e0a800 light).
2. Choose Delete. The confirm screen lists what goes and any warnings, with "Deleting it is permanent." right above the hold bar.
3. Hold × for 1.5 seconds (adjustable in settings) to confirm. The Vita has no trash, so nothing brings an item back.
4. Freed space shows as hatched tiles, and the cache updates.

### Uninstall

Started from a title in Library, or from anything inside a `ux0:app/<title ID>` folder (the Start menu's "Uninstall…"). A checklist shows the base app (always on), update, DLC, rePatch and reAddcont, data folders and saves. Data folders show how sure the match is; only sure matches start ticked. Saves start unticked. The hold bar has the focus first; ↑ and ↓ move through the rows, × ticks one, and holding × on the bar uninstalls.

It runs `sceAppMgrDestroyOtherApp`, removes the other ticked folders, then loads PAF and the promoter, calls `scePromoterUtilityDeletePkg(titleid)`, and unloads them, as VitaShell does. With the trace flag set to `dry` it walks the steps and removes nothing. Afterwards the app rechecks `patch`, `addcont`, `appmeta`, `license` and saves for that title and reports what's left. On hardware `scePromoterUtilityDeletePkg` also removes the title's saves, whatever is ticked. So the app first renames every folder that stays to `<name>.vdst-kept` (unticked rows, plus saves, updates and DLC on the card that the last scan missed), lists them in `ux0:data/VitDirStat/kept.txt`, and renames them back when the promoter is done. After a crash the next launch puts them back. If a folder can't be set aside, nothing is removed.

## File management and connections

VitDirStat reaches feature parity with VitaShell for file work, without taking any of its code: VitaShell is GPL-3.0. The UI stays as it is: there is no file-browser view. New operations hang off what already exists: the Start menu, Details, the Largest and Marked lists, and the map selection. New screens are designed in the mockup and approved before they're ported.

### Scope

- File operations: copy, move, rename, delete, new folder and new file, properties (Details), sorting, marking, SHA-1.
- Archives: browse and extract zip, 7z, RAR and tar; compress to zip.
- Installs: VPK files and extracted app folders; Refresh LiveArea; licence database refresh.
- Viewers and editors: text with search, hex, photos, audio.
- Connections: FTP, Tailnet and USB.
- Of VitaShell's extras, only the param.sfo viewer. No QR downloader, self-update, themes or coredump viewer.

Order of work: ownership first, then file operations, FTP, Tailnet, archives and installs, viewers, and USB last.

### Safety

- The protection levels apply to every operation, from the menus, over FTP and over USB. Locked items can't be copied over, moved, renamed or deleted; the item stays visible, greyed, with its reason.
- Expert mode (Settings) turns Locked into Caution, behind a deliberate confirm. ur0 stays read-only even in Expert mode.
- Every multi-step operation (copy, move, delete, extract, install) keeps a journal (`journal.rs`), written through the crash-safe store before the first change and after each step. A journal found at launch means the operation was interrupted: the app says what was and wasn't done and offers to finish or stop.
- A move inside one device is a rename. A move between devices is journalled: copy everything, check the sizes, then delete the originals. A crash can leave both copies, never neither.
- Extractions and installs stage in `ux0:data/VitDirStat/staging/<job>`, inside the app's own data folder, and rename into place when done. Leftover staging is cleared at launch through the journal. VitDirStat never uses another tool's folder such as `ux0:data/pkg`.
- Destructive tests on hardware need the owner's OK before each run, including removing test folders.

### File operations

Copy, Move, Rename, New folder, Delete and Details act on the selection and on every marked item. The engine is `fileop` in `vitdirstat-core`, with no I/O: the app hands it an `Fs` (`sceIo*` on the Vita) and saves its journal through the crash-safe store.

- **Start menu.** A 760 px panel in two columns, as in the mockup. The left column follows the selection or the marked items: Details, Mark for deletion, Copy to…, Move to…, Rename…, New folder… (in the open folder), Delete…. A row that can't be used stays, greyed, with its reason on a second line, and Expert mode adds "Locked without Expert mode." under what it unlocks. The right column holds Device, Sort (only while Largest or Marked is open), Rescan and Export report. ↑ and ↓ run through both columns; ← and → jump between them, pick a device on the Device row, or pick a key on the Sort row, which starts it in its first order. × on the Sort row reverses the order and leaves the menu open, and its second line names the order, such as "largest first, × reverses". A tap runs a row; on the Sort row, a tap on a key picks it, or reverses it if it's already picked.
- **Destination picker.** A full screen: "Copy 3 items to" with what it needs, the devices with their free space (ur0 read-only), the folder shown, "New folder here", the folders in it, a bar of the device's space with what the job adds, and "Copy here". ← and → change device, × opens a folder, ○ goes up and closes at the root, △ runs it. It refuses a folder inside a moved folder, a move to where the items already are, ur0 and too little space, and says why. A new folder is made only when the job starts.
- **Names.** Rename and New folder open a small dialog; × on the name opens the Vita's own keyboard with the current name in it. Names with `\ / : * ? " < > |`, an existing name (any case), or more than 255 UTF-16 units are refused with the reason. A change of case alone goes through a temporary name, since the card ignores case. Renaming a folder moves everything in it, so Rename checks what the folder holds, as Move and Delete do. The dialog looks at the first 256 entries and refuses a lock it finds there, which settles a folder such as ux0:app at once; the rename itself runs as a one-item job on the worker, which checks everything inside before it renames.
- **Delete.** The confirm lists every item, its path and size, and a Caution or Expert mode line where it has one, then "Hold × to delete" for the hold length set in Settings. Letting go early does nothing.
- **Jobs.** Copy, Move and Delete run on a worker thread. The progress screen shows the file in hand under the bar, then the share done with the data or files, and the time left on a line of its own so it never gets cut off; ○ stops after the file in hand. Each item goes through phases and the journal (`ux0:data/VitDirStat/journal.bin`) is written before each phase changes. Work inside a phase can run again: a copy keeps files already complete at the destination, and a removal treats anything gone as removed, so the journal is written a few times per item, not once per file. A copy writes each file under a temporary name (`.vdstmp`) and renames it into place. A move within a device is one rename; between devices it copies, checks every size, then removes the original. A failed or stopped item leaves no half copy. A full card stops the job. Before it starts, a job takes each source's size and file count from the scan and checks every path inside against the locks in memory, reading only the source itself from the card; a source the scan couldn't read in full is walked on the card instead. Either way the progress screen shows "Checking N files" until the work begins.
- **Conflicts.** When something with the same name is at the destination, the job waits: Replace, Keep both ("Name (2).ext") or Skip, with "Do this for all conflicts" on □. Replace is greyed for a locked item, the item itself, or a folder that holds the item being copied, moved or extracted; a Replace for all becomes Keep both there.
- **Finish summary.** Done, Failed and Skipped (or Not done after a stop), each item with where it went or why it failed. Afterwards the devices the job changed are scanned again.
- **Unfinished job at launch.** A journal found at launch opens "A move didn't finish": what moved, what was copied but is still at the source, what was copied partway and what never started. Finish carries on. Stop removes the extra copies so every file is in one place; an original already partly removed finishes moving, since the copy is the only complete one. Leftover staging with no journal is cleared at launch. The journal is a file anything can write, so before Finish or Stop acts on it, every unfinished item goes through the same protection checks as a new job, with Expert mode taken from Settings, never from the journal. A journal that fails them is removed and nothing is changed.
- **Protection.** Copying from anything is allowed. Removing, moving, renaming or replacing needs Safe or Caution, and a folder that holds a locked item counts as locked. Making something new is allowed in any writable folder, so plugins can still go into `ux0:tai`. ur0 is read-only, even in Expert mode, and VitDirStat's own folder, which holds the journal, is never touched.
- **Expert mode.** A row in Settings, which owns the screen and `settings.toml`; the file operations supply the row's behaviour. Turning it on asks first and takes a hold twice the usual length, at least 3 s; turning it off is immediate. It turns Locked and Uninstall only into Caution everywhere but ur0. Removing, moving, renaming or making anything on a device USB mode has is refused with its reason, and a running job holds its devices so USB mode waits for it.
- **Extract and install.** The engine stages them in `ux0:data/VitDirStat/staging/<job>/<item>` through a `Producer` the archive code supplies, then renames the result into place, or copies it when the destination is on another device, and clears staging.
- **Tests.** Host tests cut the power at every step of a move, copy, delete, rename and extract, then relaunch with Finish and with Stop. A move never leaves a file in neither place, and a stop leaves each file in exactly one. While the trace flag holds `dry`, the app logs every write instead of making it, so the device tests can press anything.

### Archives and installs

- zip, 7z, RAR (1.3 to 7) and tar, plain or with gzip or bzip2, are read in `vitdirstat-core/src/archive`, from a reader the frontend opens; compressing writes zip. zip reads stored and deflated entries. Files that are already compressed (images, audio, archives, VPKs) go into a new zip stored, the rest deflated.
- RAR comes from the `rars` crate, vendored in `vendor/rars` with two small changes to send upstream: no memory mapping on the Vita (its newlib has no `mmap`), and fallible allocation for the decoder workspace and the PPMd model. tar is our own reader, because the `tar` crate pulls in `filetime`, which doesn't build for the Vita.
- Entry names pass through one check before anything is written: `..` or a device prefix (`ux0:`, `C:`) leaves the entry out, `\` becomes `/`, and characters exFAT can't store become `_`. Links are left out.
- Solid 7z and RAR archives need their whole dictionary in memory. There is no fixed cap: large archives must unpack whenever the Vita can hold them.
  - Before unpacking, the app reads each dictionary size from the archive's headers, capped at the data it decodes, since the decoders grow their window with the output. It adds the working buffers and an 8 MiB reserve, measures the free heap, and refuses only when that won't fit: "Needs 412 MB of memory, 180 MB free."
  - The dictionary is allocated fallibly (`try_reserve`), so a miss is an error message ("Ran out of memory while unpacking."), never an abort.
  - For a big extract, the app drops the in-memory scan tree first and reloads it from the cache afterwards, which frees what the tree holds.
  - The newlib heap is 288 MiB. With 192 MiB, 152 MiB of the 365 MiB budget (`ATTRIBUTE2=12`) was still free once SDL was up; with 288 MiB, 56 MiB is. Measured on hardware, the largest LZMA window that unpacks is 144 MiB (112 MiB with the old heap), and 160 MiB is refused with an error. Windows grow by doubling, so the old and new buffers overlap for a moment.
- The Start menu offers "Extract here…" and "Extract to…" on an archive, and "Install" on a VPK or on an app folder outside the system's app folders. Each row is greyed with the reason while USB mode has the device, and Extract here also on ur0.
  - Extract here, Install and Uninstall each run in one 520 px modal, as the mockup's `ExtractHere.svelte`, `InstallConfirm.svelte` and `Uninstall.svelte` draw them: the confirm, then a progress bar in the same modal, then a one-line toast when it worked, or a failure that stays open with its one-line reason until × Done. ○ stops Extract and Install after the file in hand; Uninstall runs to the end once it starts. Metadata that doesn't fit its window (paths, sizes, reasons, hints) is drawn smaller, down to 11 px, and only then cut with an ellipsis, in the middle for a path. The app's own sentences are worded to fit one line at full size. Names in headings and lists keep their size and end in an ellipsis.
  - Extract here's confirm shows `<folder>/<archive name>/`, the unpacked size read from the archive's index, and the device's free space. × appears only once the size is known and fits. A folder by that name already there gets a row in the modal, where ← and → pick Keep both or Replace before anything is written.
  - Extract to… opens the file operations' destination picker, and unpacks into a folder named after the archive in the chosen folder.
  - Install's confirm shows title, title ID, version, package and installed sizes, free space on ux0 and `ux0:app/<title ID>`, plus the version it replaces when the title is installed.
  - Both run as jobs on the file operation worker. The archive unpacks, or the package is staged, in `ux0:data/VitDirStat/staging/<job>`, then renamed into place, or handed to the promoter, which moves it to ux0:app. The journal covers a crash at any point.
- Installs check `param.sfo` and promote with `scePromoterUtilityPromotePkgWithRif`, loading PAF and the promoter module first, as pkgj does. A package without `sce_sys/package/head.bin` gets one built from its `param.sfo`, as VitaCompanion does for every `vita install`: SKGleba/VitaDeploy's MIT package-head template with the content ID filled in and its three digests recomputed (`vitdirstat-core/src/headbin.rs`, notices in `THIRD_PARTY_NOTICES.md`). Its output matches VitaCompanion's byte for byte (`tools/headbin-reference`). VitaShell's GPL template is never used. There is no warning for unsigned packages or unsafe homebrew features: people who install homebrew know the risk.

### Viewers

- "Open" in the Start menu shows a selected file in the viewer that fits it. The first bytes decide, then the name: param.sfo, images (PNG, JPEG, BMP), audio (MP3, AAC in M4A, FLAC, Ogg Vorbis, WAV), text, and hex for everything else. An app folder with `sce_sys/param.sfo` gets "Show param.sfo" instead.
- Viewers only read. They fill the screen: the file name and kind at the top, the path under it, button hints at the bottom. ○ closes, and L and R don't switch tabs while a viewer is open. A press redraws the viewer alone, never the map.
- Text loads the first 4 MiB, decoded as UTF-8, UTF-16 with a BOM, or Latin-1, and wraps to the screen with line numbers. ↑ and ↓ scroll, ← and → page, △ opens the keyboard to search (case-insensitive), □ and × step to the next and previous match, which is underlined on a highlighted row.
- Hex shows 16 bytes a row with offsets and ASCII, and reads only the rows around the screen through `sceIoLseek`, so files over 4 GiB open at once.
- Images decode to RGBA within 64 megapixels and the free heap, and fit the screen with a box filter. △ steps through Fit, 100% and 200%; the D-pad moves the picture.
- Audio plays on its own thread through a BGM audio port at the file's rate. × pauses and plays, ← and → jump 10 seconds. Closing the viewer stops it.
- param.sfo is a panel, as in the mockup: every key and value, numbers in hex.

### FTP

- Started from the Start menu's Connect group with "Start FTP server". The row shows the sign-in mode at its right edge ("PIN" or "Open, no PIN"), or "Wi-Fi off".
- Starting it opens a small dialog with the address and the PIN, one digit per box. The boxes have a 1 px border in the divider colour (`--border`, the mockup's `border-line`) with square corners; the Vita port uses the same palette entry. × closes the dialog and the server keeps running in the background while the rest of the app works as usual.
- While it runs, the menu item reads "Stop FTP server". Selecting it asks "Stop the FTP server?" with one line on how many clients disconnect and how many transfers stop, and no line when nobody is connected. × stops it; ○ keeps it running. The toast after a stop says to rescan when files changed.
- With Wi-Fi off, the dialog reads "Connect to Wi-Fi first" and nothing starts. If the port is taken, it reads "Port 2121 is busy". In open mode the dialog shows a warning box in place of the PIN.
- A random 6-digit PIN from `sceKernelGetRandomNumber`, new each session, is the password, with any username. Each wrong PIN waits a second, and the fifth on one connection drops it. Wrong PINs also count across connections: every fifth one locks sign-in for everyone, even with the right PIN, for 30 s, then 60 s, doubling up to 15 minutes. If the system's random numbers fail, FTP doesn't start. Open mode (no PIN, like VitaShell) is a setting.
- Settings has three rows under Connections: FTP sign-in (PIN or open), FTP port (2121, 2122 or 21; 1337 stays free for VitaCompanion) and ur0 over FTP (Hidden by default, or Read-only). They apply the next time FTP starts.
- The root lists the devices as `ux0:`, `uma0:` and so on; a client path is `/ux0:/data/...`. ur0 is left out unless Settings shows it, and then refuses every write. A device the computer has over USB isn't listed, and every command on it answers "ux0 is connected over USB." Every command holds its device through `usb::lock` while it works. When USB mode claims a device, transfers on it stop within a quarter second (426), so USB mode's wait for open files ends instead of failing on a slow client.
- The protection rules apply: a Never item can't be deleted, renamed or uploaded over, and a device's root can't be removed. New files may still go into a locked folder, such as a plugin into `ux0:tai`. VitDirStat's own folder, `ux0:data/VitDirStat`, can be read but takes no writes of any kind, and the folders that hold it can't be renamed or removed: a forged journal, settings file or trace flag would get past every other rule.
- Uploads go to `<name>.<n>.vdst-upload` next to the target and are renamed on success; a dropped upload or a stop removes the partial file. FTP closes the data connection after a whole upload and a cut one alike, so the app also checks the control connection: if the client closed it or sent ABOR, the upload counts as dropped and the old file stays. Replacing a file first renames the old one to `<name>.<n>.vdst-old`, then puts the upload in place and deletes the old one; if the upload can't take its place, the old file goes back. Every transfer streams in 64 KiB chunks, so it holds at most 64 KiB of the file in memory. Listings read sizes through `sceIoDread`.
- Passive mode only (PASV and EPSV), with data ports 50100 to 50119. A data connection must come from the control connection's address. Up to 8 clients at once, of which at most 4 not yet signed in: a fifth drops the oldest of them, and an unsigned connection closes after 30 s idle.
- The power tick keeps the Vita awake while FTP runs.
- A footer item, "FTP <address>", shows while the server runs and reopens the dialog when tapped. "USB <device>" shows the same way while USB mode runs.
- The server is adapted from the MIT-licensed ts-ftp in tailscale-vita, moved onto `std::net`. Networking links `SceNet_stub` and `SceNetCtl_stub` alongside `SceSysmodule_stub`, which loads the network module.

### Tailnet

- Tailvita MCP, the app from tailvita-mcp (bubble `TVIT00013`, service `TVIT00014`), puts the Vita on a tailnet. VitDirStat installs, starts, updates and removes it, and controls it through the local API, version 2, which `tailnet/API.md` in that repo describes. The app never reads the service's config or identity.
- "Start FTP over Tailnet" always shows in the Connect group, with "Set up" at its right until Tailvita MCP is installed. The row greys with the reason on a line under it, and pressing it says the reason as a toast:
  - "Not on firmware 3.74.": the real firmware isn't 3.60, 3.65, 3.67 or 3.68.
  - "Update VitDirStat first.": the installed Tailvita MCP has a newer API version.
  - "Wi-Fi is off." and "Tailnet offline.": no Wi-Fi, or the service runs but Tailscale doesn't answer.
  - "FTP is running on Wi-Fi.": one FTP session runs at a time, and the Wi-Fi row greys with "FTP is running over Tailnet." the same way.
  - "Port 21 can't go over Tailnet.": the service only forwards ports from 1024 up.
- With the tailnet up, the row starts FTP at once. Otherwise setup opens at the first step this Vita still needs: find the release, confirm, download, install, start, sign in. After the confirm, one screen lists the steps as a command-line tool does: a spinner on the running one, a white dot and a bold label on each one done, and the steps to come muted. A muted line under the running step says what it's doing, such as how much has downloaded, and a failure stops on its step with the reason on that line. The sign-in shows its QR code in place of the list. "Try again" runs the step that failed. ○ cancels every step but the install.
- One thread runs these jobs in order (`tailnet/flow.rs`), and the screens (`app/tailnet.rs`) only send jobs and show events. Each job carries an id, so a late event from a cancelled one changes nothing. The PS button is locked while the service starts and while the promoter works, because closing the app then has restarted the Vita.
- Releases come from `tailvita-mcp` on GitHub over HTTPS with rustls and ring, with Mozilla's root certificates built in. Redirects are followed only to GitHub's hosts. The size and the SHA-256 must match before the promoter sees the file, and the download is deleted afterwards or at the next launch. The promoter takes the package from `ux0:data/VitDirStat/tailnet-staged`.
- Two rows in Settings, under Connections, open screens instead of stepping through values. "Tailvita MCP" shows the sign-in state and opens a menu with Update, Sign out or Sign in, and Remove. "VitaCompanion over Tailnet" is the sharing switch, or opens VitaCompanion setup while VitaCompanion isn't running. Installing it needs Tailvita MCP 1.0.1 or later, because the installer in 1.0.0 replaces its own backups. On an older one setup offers the update first and then continues, and it installs nothing if the update is declined or fails. FTP, the sign-in and sharing a VitaCompanion that already runs still work on 1.0.0. Setup then shows three lines: the build is derived from devnoname120's VitaCompanion and neither devnoname120 nor VitDirStat supports it, its ports have no password, and it adds a kernel plugin that loads at every boot. × Install has Tailvita MCP download it, copy it to ur0:tai and add it to the taiHEN config, and the same steps screen follows each step through `setup.install`, with its `detail` or `error` under the step. Those three steps can't be stopped. Then "Restart the Vita" waits for × Restart Vita or ○ Later, and a launch after Later shows it again. It's left out on other firmware.
- At launch, once Wi-Fi is up and only with Tailvita MCP installed, VitDirStat continues an open VitaCompanion setup and checks for a newer release. What they find waits until no other screen is open. "Not now" on an update is kept in `ux0:data/VitDirStat/tailnet-skipped`, and the last known sign-in state in `ux0:data/VitDirStat/tailnet-signed-in`.
- QR codes have a 4-module quiet zone and 6 px modules in a square box. The sign-in link never goes into the log or the trace line.
- Either start row reads "Wait for FTP to start." while a start is under way. The server starts on its own thread, so the dialog opens at once and reads "Starting…" until the address and PIN are ready.
- Starting it checks `/node`, starts the server on 127.0.0.1 only, then sends `POST /forward {"port":2121,"kind":"ftp","app":"VDST00001"}` to the service on 127.0.0.1:41112 with the bearer token from `ux0:data/tailscale-vita-api/token`. A 202 (the tailnet went down meanwhile) removes the forward again and the dialog reads "Tailnet offline". A 409 reads "Tailnet has no free forward", and other errors read "Tailnet couldn't open the port".
- The dialog is the FTP dialog titled "FTP over Tailnet", with the address `ftp://<MagicDNS name>:2121` (or the tailnet IP when there's no name). The footer shows "FTP <tailnet IP>:2121". The menu row reads "Stop FTP over Tailnet", with the same stop confirm.
- The server answers PASV with 127.0.0.1; the daemon's forwarder rewrites it to the tailnet IP and carries the data connections.
- One watch thread keeps the state on screen current: Wi-Fi, `GET /state` (or `/node` on a build from before API 2), and the forward. Starting runs on its own thread and stopping sends its `DELETE` from another, so the frame never waits on the daemon.
- While the session runs, the watch thread checks `GET /forward` and posts the forward again when it's missing or listed as `failed`, as after a daemon restart. If the session stopped while that post was in flight, it removes the forward again.
- A `POST` gets 4 s to answer, since the daemon answers once the port is bound; other requests get 2 s. After a failed `POST` (anything but 400 or 409), the app sends `DELETE` for the port, since the forward may exist anyway.
- Quitting the app stops the server and removes the forward. The forwarded port is also noted in `ux0:data/VitDirStat/tailnet-forward`, so a forward left by a quit from the home screen is removed at the next launch, before it can fill one of the daemon's two places.
- Tailnet and USB can't run at once: the service writes to the memory card. USB mode stops it, and it starts again afterwards if VitaCompanion is shared.

### USB

Release builds show "Start USB mode" in grey on supported Vitas. Buttons and touch leave it inactive. Settings omits "USB exposes". The VPK includes neither the kernel module nor its bridge. USB remains on the roadmap. The behaviour below applies to development builds with `usb-real`, `usb-probe` or `usb-stub`.

- USB mass storage needs a small kernel module that patches Sony's USB storage driver. VitDirStat writes its own, in C, under its own licence: `vdsusb` in `kmod/`. It zeroes the check in `SceUsbstorVStorDriver` that only accepts images under `ux0:/umass/` (segment 0, offset 0x1738, 0x6E bytes of Thumb code that compare the path one character at a time), so the driver accepts an `sdstor0:` block device as its image. It patches nothing unless that code still compares against `ux0:/umass/`, and stopping the module restores it. The app's `build.rs` builds it with VitaSDK's CMake, from an empty folder each time, and the app embeds it in `eboot.bin`. Only a real (non-stub) build carries it. USB mode writes it to `ux0:data/VitDirStat/module/vdsusb.skprx` just before loading it, so the VPK itself has no extra file.
- USB is read-write or nothing; there is no read-only stage. The device it exposes is a setting ("USB exposes"), shown next to the menu item. Until the Settings screen exists, it is ux0. The choices are ux0, uma0, imc0 and grw0.
- Which card to hand over comes from the kernel's own mount table, never from a fixed list, because storage plugins move mounts between cards (an SD card adapter in the game-card slot as ux0, with the memory card as uma0). `vdsusb`'s syscall `vdsusbListMounts` copies out every mount's ID, name and block devices (SceIofilemgr's `vfsGetMntList` and `vfsGetMntInfo`). The app reaches it, and the module's other syscalls, only through the table that `vdsbridge.suprx` fills once it is loaded after `vdsusb`; the app imports none of them, since imports are resolved at launch, before the module exists. The app decides (`usb::backing`), right after the module loads and while the device is still mounted:
  - Exactly one mount must have the device's mount ID, its block device must be an `sdstor0:` card partition, and its second block device, if any, must be on the same card. That block device is what gets exposed.
  - No other mount may use that card, on any partition, through either block device. That includes uma0 and the system's PFS mounts such as app0:.
  - After the unmount the table is read again, and nothing may use the card any more. Each entry carries the kernel's handle for its mount, so a listing that still names the device tells two cases apart:
    - The same handle means the unmounted mount lingers. The app looks again every quarter second for 2 seconds, then refuses: "The card didn't let go after the unmount."
    - A new handle means something outside VitDirStat mounted the card again at once (a storage plugin, say). It refuses straight away: "The card was mounted again by something else."
    - Either way it logs the whole table once, with each mount's handle, state and counts, then the device's own entry on each later look.
  - If the table can't be read, or anything above doesn't hold, USB mode doesn't start ("Can't tell which card to hand over." or "Another device is mounted from the same card.") and every step is undone. It never guesses.
- "Start USB mode" sits in the Start menu's Connect group. It opens a small popup with no explanation. Its heading reads "USB connecting…" while the mode starts. One muted line under it shows the step in progress, and each step's text replaces the last. When the last step finishes, the heading changes to "USB connected!" and the line goes away. There are no checkmarks and no list of past steps. The steps, in order, with the first two only when they apply:
  - Stopping scan…
  - Closing Tailnet… (this also stops FTP over Tailnet, if it ran)
  - Loading kernel module…
  - Stopping MTP driver… (then up to 5 s for the USB controller to read deactivated: the stop returns before MTP's driver is off it)
  - Unmounting ux0… (after the app closes every file it holds on it; the unmount is forced, since the system keeps the app's own folder mounted as app0:)
  - Waiting for the computer… (up to 30 seconds)

  Other apps are still closed before the module loads, without a line of their own.
- If a step fails, the heading changes to "USB mode didn't start" and the line shows a reason of a few words: "The scan didn't stop.", "Tailnet didn't close.", "USB storage driver not found.", "The USB module is missing, so reinstall VitDirStat.", "This USB driver isn't supported.", "A file is still open.", "Another app has a file open.", "Can't tell which card to hand over.", "Another device is mounted from the same card.", "The USB driver didn't start." or "No computer answered, so check the cable." The steps already done are undone in reverse, the device is mounted again and USB mode doesn't start. The Tailnet Daemon and other apps stay closed.
- × closes the popup and USB mode keeps running in the background. The menu item then reads "Stop USB mode". Selecting it asks for confirmation ("Eject ux0 on the computer first."), then hands the device back and remounts it. A pulled cable does the same without asking. Either way a toast says to rescan the device to see what changed.
- Mounting the device again is tried four times, a quarter second apart. If every try fails, the toast says "ux0 couldn't be mounted again, so restart the Vita." The device stays blocked with that same line, and held log lines and setting changes stay in memory rather than go to a device that isn't there.
- From the first step until everything is undone, the PS button, the quick menu and the power-off menu are locked (`sceShellUtilLock`), so VitDirStat can't be left or closed while it has the device. Closing it then would leave the device unmounted and the module loaded until a restart. The unlock is owed from before the lock call, every undo step runs on its own so one that panics can't skip the ones after it, and the unlock comes last on every ending. Real and probe builds also unlock at launch. The stub backend and the probe never lock, and a stub build makes no shell call at all. The lock belongs to VitDirStat's process, so it ends with the process; the kernel module can't reach the shell's lock calls.
- `vdsusb` also cleans up when the app can't. The app tells it when a session begins, when the card is exposed and when the session ends.
  - If VitDirStat's process exits or is killed mid-session (a crash, not only a panic), a process-event handler stops USB storage, mounts the device again and drops the driver patch. The next start puts the patch back.
  - Before the Vita suspends, a system-event handler stops USB storage and marks the session as ended by sleep. On resume the app sees the mark, undoes the rest as for a stop (mounting the device again, four tries) and says "USB mode stopped when the Vita went to sleep. ux0 is mounted again; rescan to see what the computer changed."
  - The handlers only change plain flags with atomics, so they never wait on a lock that a dead thread may hold.
- If `vdsusb` is still loaded from an earlier session, the start uses that copy instead of loading a second one, which would refuse to start on the bytes the first copy already cleared.
- Before anything calls `vdsusb`, the app checks which build it is. `VDSUSB_ABI` names the layout of what the syscalls exchange (2 since `VdsMount` grew to 0xBC bytes). The bridge asks for it by calling `vdsusbListMounts` with a special capacity, which a copy that knows the question answers with its ABI. A copy older than 2 takes the question for a too-small array and returns an error, without touching memory, and asking never reaches an import that could be unresolved. A copy that answers anything but the app's ABI, if it was left loaded from earlier, makes USB mode refuse before it unmounts anything: "Restart the Vita to update the USB module." A copy this session loaded itself always matches; if it doesn't, the start fails as "This USB driver isn't supported."
- Starting USB storage is tried again every quarter second for up to 5 s while the controller answers `SCE_UDCD_ERROR_DRIVER_IN_PROGRESS` (0x80243006), which it did 52 ms after MTP stopped. Each try is logged. Any other error, or 5 s of in-progress, fails as "The USB driver didn't start." The undo restarts MTP the same way, retrying 0x80243006 and 0x80543602 (seen right after USB storage stopped and undocumented in VitaSDK), so Content Manager's link comes back without a restart. The log says whether it did.
- `vdsusb` doesn't unload: the module manager answers `SCE_KERNEL_ERROR_MODULEMGR_IN_USE` (0x8002d002) for a module that exports a syscall library. It stays loaded until a restart, with its session ended, and the next start finds it and checks its ABI. The log line says so.
- The mount table must read as plain text: every name and block device printable, and the device's own entry a mount name ending in `:`. A table read with the wrong layout for the firmware fails that, and USB mode refuses to start. `vdsusb` gives the snapshot 4 KiB of room, so a longer layout can't write past it.
- While USB mode runs or starts, the footer shows "USB ux0" ("USB starting" until the computer answers). Tapping it reopens the popup.
- While the computer has a device, the app doesn't touch it at all. `usb::lock` in the app crate is the one check every feature uses: `check(path)` fails with "ux0 is connected over USB." from the first step until the device is mounted again, and `hold(path)` keeps USB mode from taking a device while a file there is open. Blocked with that line:
  - scans and rescans (a running scan stops at its next folder and keeps what it read);
  - cache saves (skipped, with a log line);
  - exports (they write to ux0);
  - file operations, as source or destination, and the destination picker;
  - param.sfo reads, including the owner pass;
  - FTP access to it.
- The map and lists from memory stay browsable.
- If the app's own log or settings file is on the exposed device, the app holds log lines and setting changes in memory (`usb::spool`) and writes them once USB mode stops.
- Every box in the FTP and USB dialogs and their stop confirms has a 1 px border in the divider colour. None has a thick or white outline; the map's selection outline is the only one.
- Supported firmware is 3.60 to 3.74. A version check hides USB on anything untested, and on PS TV. The check reads the real version (`_vshSblGetSystemSwVersion`): HENkaku setups often report a spoofed, newer one through `sceKernelGetSystemSwVersion`. The app logs both at startup.
- Builds with the `usb-stub` feature swap in a stub backend for the device tests (`node test/e2e.mts --usb`). It loads no module, leaves Sony's USB driver alone and unmounts nothing, but shows the same steps, timings and failures. Its starts cycle from each launch: connects, module fails, unmount fails, no computer. So that a stub build never looks like a working USB mode, its Start menu row and its popup carry one more muted line: "In this test build, the computer won't see the card." The trace logs it as `usbnote`.
- Builds with the `usb-probe` feature are for checking a console's layout before a real run. A start loads the real module, logs the whole mount table and which card backs the device, and unloads it. It stops nothing, closes nothing, unmounts nothing and exposes nothing, then ends with a "Probe only: …" line. It can't be combined with `usb-stub`.
- USB ships only after a hardware test that pulls the cable mid-copy and finds the card still mounts and reads cleanly, run with the owner's OK. If it can't be made safe, USB moves to the backlog rather than shipping read-only.

## Export

"Export report" writes the current scan to `ux0:data/VitDirStat/reports/<date>.md` (readable summary) and `<date>.csv` (path, size, category, subtype, owner).

## Settings

The Settings screen fills the screen, as in the mockup: a 48 px title bar, rows under section headings, and a bar of button hints. ↑ and ↓ move, ← and → change the value, × steps it forward and ○ closes. A tap selects a row; a second tap, or a tap on its value, changes it.

- Each feature registers its own rows (`settings.rs`, `Settings::register`): a key, a section, a label, an optional hint, and choices with the default first. A row can ask its owner to confirm a change first, as Expert mode does.
- The file holds one `key = "value"` line per setting. Lines the app doesn't know stay as they are, and a value that isn't one of the row's choices reads as the default.
- Closing the screen saves through the crash-safe store, and only when something changed. A new list sort saves as soon as it changes, from the screen or from a list.

- Theme: dark (default) or light.
- Size metric: space on disk (default) or logical bytes.
- Categories: rename, switch on or off.
- Built-in rules: switch on or off.
- Hold-to-confirm length.
- Motion off.
- Rear touchpad on or off.
- Clear cache.
- Expert mode: Locked becomes Caution, behind a deliberate confirm. ur0 stays read-only.
- FTP sign-in (PIN or open), FTP port (2121, 2122 or 21) and ur0 over FTP (hidden or read-only).
- Which device USB exposes, in USB development builds only.

## Visual design

Taken from the Swiss parts of liambsullivan.com, and leaving out its rounded cards, pills, centred titles and spring motion.

| Token | Dark | Light |
|---|---|---|
| bg | #0f0f0f | #ffffff |
| fg | #ffffff | #000000 |
| fg-muted | #b5b5b5 | #3a3a3a |
| border | #333333 | #cccccc |
| card | #151515 | #f0f0f0 |
| control-hover | #2a2a2a | #d0d0d0 |
| greyed tile | #2b323d | #cccccc |

- Hierarchy comes from size and weight, not caps or tracking. Text is flush left and ragged right; sizes and dates hang at the right edge.
- 1px hairlines in the border colour. Square corners on tiles and panels.
- Spacing scale 4, 8, 12, 16, 24, 32, 48 px. 24 px outer margins. Touch targets at least 44 px.
- Panels are as tall as what they hold: a modal's heading starts 16 px below its top edge, and a full-screen title bar (Settings, Expert mode) is 48 px, the same as the header.
- Copy carries only what the screen can't show: labels, values, warnings before a destructive step, and how to recover from a failure. A warning sits in the dialog for the action it's about, next to the button that does it, and never in the sidebar. No captions that restate a label, no helper lines under empty lists, and no line that explains a choice whose label already says it (Skip in a name conflict, Replace for a single file).
- Type scale at 960×544: display 40, title 28, heading 22, body 18, meta 15, small 13.
- Motion: 150 ms for selection, 200 ms for zoom, eased `cubic-bezier(0.22, 1, 0.36, 1)`. A setting turns motion off.

## Mockup

`mockup/` is a Vite, TypeScript and Svelte 5 app that shows how the finished app will look and behave. It serves over Tailscale for testing on a phone.

- An exact 960×544 frame, scaled to fit the window.
- Zen Kaku Gothic New (Google Fonts) stands in for the Vita system font, and the mockup says so.
- Screens: Folders and Library tabs, each with Map, Largest and Marked views; legend highlight and "Show only"; live scan with the progress bar; the Start menu with context actions and the device switcher; delete confirm with hold-to-confirm and lock explanations; uninstall checklist; settings; All storage.
- Keyboard: arrow keys for the D-pad, Z for ×, X for ○, S for △, A for □, Q and W for L and R, Shift for Select, Enter for Start. Touch and mouse work as on the Vita's front screen.
- Data: a made-up fixture in the repo, modelled on a modded card. A local snapshot of a real card (`mockup/data/local/`, gitignored) replaces it when present.
- The first version lays out the treemap in TypeScript, shaped like the planned Rust API. The "wasm mockup" milestone replaces that with `vitdirstat-core` compiled to WebAssembly.

## Milestones

Every version tag publishes a full GitHub release. The tag must match the workspace version with a leading `v`. GitHub uses the notes in `docs/releases/<tag>.md` and attaches the VPK and its SHA-256 checksum.

| Milestone | Scope |
|---|---|
| 0.1 Scan and treemap | Device list and free space, scanner, cache, Folders tab with Map and Largest, D-pad and touch navigation, export. Read-only. |
| 0.2 Library and rules | Rules engine and default rules, categories and legend highlight, Show only, Library tab, ownership pass, settings. |
| 0.3 Delete | Protection levels, lock explanations, Marked view, delete flow, hatched freed space, cache updates. |
| 0.4 Uninstall | Promoter-based uninstall with a checklist and leftover report. |
| Wasm mockup | Compile `vitdirstat-core` to WebAssembly and drive the mockup's layout and classification from it. |

Version 1.0 ships file operations, FTP, Tailnet, archive extraction, app installs and viewers. USB mode stays on the roadmap until it passes the hardware checks above.

Version 1.1.0 adds installing and controlling Tailvita MCP, whose decisions are in [tailnet-mcp.md](tailnet-mcp.md). It is based on Tailvita MCP 1.0.1 and ships after it. It also lets a held direction scrub a list or the map, keeps a list open when × opens a folder from it, pages through lists with ← and →, and sorts lists by name, date modified or size, in either order. It ships only when every test in that file's release gate passes, and these list changes have passed their own tests on the Vita.

## Open questions for hardware

- Which `ux0:` path spelling works for writes (`ux0:data/...` or `ux0:/data/...`).
- SDL2 frame time with a full-screen P8 texture and overlays.
- What `scePromoterUtilityDeletePkg` removes besides `app/<TID>`.
- Whether `sceIoDevctl` free space on ux0 excludes a system reserve.
- Whether reading `ur0:shell/db/app.db` read-only is safe while SceShell runs.
- Whether `VDST00001` is free on VitaDB.
