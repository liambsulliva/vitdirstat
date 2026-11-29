# VitDirStat

<img src="docs/images/readme-banner.png" alt="VitDirStat on a PS Vita: the treemap of ux0, the selected folder's details and the category legend" width="100%">

A disk usage analyzer for the PS Vita that draws your storage as a block treemap, in the tradition of WinDirStat and GrandPerspective. Written in Rust.

Work in progress. The design is in [docs/spec.md](docs/spec.md) and the research behind it in [docs/research.md](docs/research.md).

## What it does

- Draws a shaded treemap of every mounted device (ux0, uma0, imc0, xmc0, grw0, ur0), or all of them at once.
- Sorts files into Games, Apps, Media, Saves, System, Cruft and Other with ordered rules.
- Lists the biggest files and folders in a Largest view, and the ones you mark with □ in a Marked view.
- Greys out every other type when you tap one in the legend.
- Opens the last scan straight away and rescans when you ask.
- Exports a report of every device to `ux0:data/VitDirStat/reports/` as Markdown and CSV.
- Works with buttons and touch, and tells you why a locked file can't be deleted.

## Layout

- `crates/vitdirstat-core`: layout, rules and parsing in plain Rust, tested on the host.
- `crates/vitdirstat`: the Vita app.
- `mockup/`: a web mockup of the interface (Vite, Svelte 5).
- `test/`: end-to-end and battery tests that drive the app on a real Vita.
- `tools/icons.sh`: draws the bubble icon, the LiveArea art and the mockup's favicons.

## Licence

[Be Gay Do Crimes](LICENSE).
