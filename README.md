# VitDirStat

<img src="docs/images/readme-banner.png" alt="VitDirStat on a PS Vita: the treemap of ux0, the selected folder's details and the category legend" width="100%">

A disk usage analyzer for the PS Vita that draws your storage as a block treemap, in the tradition of WinDirStat and GrandPerspective. Written in Rust.

[Download the latest VPK](https://github.com/liambsulliva/vitdirstat/releases/latest).

## What it does

- Draws a shaded treemap of every mounted device (ux0, uma0, imc0, xmc0, grw0, ur0), or all of them at once.
- Sorts files into Games, Apps, Media, Saves, System, Cruft and Other with ordered rules.
- Groups each game or app with its updates, DLC, mods, data and saves in a Library tab.
- Lists the biggest files and folders in a Largest view, and the ones you mark with □ in a Marked view.
- Sorts those lists by size, name or date modified, in either order.
- Scrubs through a list or the map while you hold a direction, and pages through lists with ← and →.
- Greys out every other type when you tap one in the legend.
- Opens the last scan straight away and rescans when you ask.
- Exports a report of every device to `ux0:data/VitDirStat/reports/` as Markdown and CSV.
- Works with buttons and touch, and tells you why a locked file can't be deleted.
- Copies, moves, renames and deletes files and folders, and offers to finish an interrupted job at the next launch.
- Shows text, images and `param.sfo` details, plays audio and lets you inspect files in hex.
- Extracts ZIP, 7z, RAR and tar archives.
- Installs apps from VPKs and unpacked folders. You can choose which files to keep when you uninstall an app.
- Runs an FTP server over Wi-Fi, or over your tailnet with [Tailvita MCP](https://github.com/liambsulliva/tailvita-mcp), which VitDirStat can install for you.

## Roadmap

- USB mode will let a computer mount the Vita as a drive. For now, "Start USB mode" is greyed out.
- A text editor will let you change text files on the Vita. For now, the text viewer only reads them.

## Layout

See the [design](docs/spec.md) and [research](docs/research.md).

- `crates/vitdirstat-core`: layout, rules and parsing in plain Rust, tested on the host.
- `crates/vitdirstat`: the Vita app.
- `kmod/`: the kernel module for USB mode.
- `mockup/`: a web mockup of the interface (Vite, Svelte 5).
- `test/`: end-to-end and battery tests that drive the app on a real Vita.
- `vendor/rars`: the RAR reader, with small changes for the Vita.
- `tools/icons.sh`: draws the bubble icon, the LiveArea art and the mockup's favicons.

## Licence

[Be Gay Do Crimes](LICENSE).
