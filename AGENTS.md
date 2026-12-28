# AGENTS.md

- Read `docs/spec.md` before changing behaviour; it records the decisions. Update it when a decision changes.
- `crates/vitdirstat-core` stays free of I/O, threads and clocks so it builds for the host, the Vita and wasm. Vita-only code and `vitasdk-sys` live in `crates/vitdirstat` under `cfg(target_os = "vita")`.
- Host tests: `cargo test -p vitdirstat-core`, and `node --test test/*.test.mts` for the device suites' helpers and FTP client.
- VPK: the NAS builds it, because the account `mac-run` uses has no Rust Vita tools: `VITASDK=$HOME/vitasdk PATH=$HOME/.cargo/bin:$HOME/vitasdk/bin:$PATH CARGO_BUILD_JOBS=2 nice -n 15 cargo vita build vpk --release -p vitdirstat`. Host tests run on the Mac.
- Mockup: `cd mockup && npm ci && npm run dev`; checks with `npm run check && npm run build`.
- Site: `cd site && npm ci && npm run dev`; checks with `npm run build && npm test`. `site/src/data/release.ts` holds the version, so update it with each release. The screenshots in `site/src/assets/captures/` show only test files and sample data, never game titles or a LAN address from a real card.
- End-to-end on the Vita: `node test/e2e.mts` installs the release VPK, drives the app with human-timed buttons and touches through VitaCompanion, and checks the state line the app logs after each input while `ux0:data/VitDirStat/trace` exists. It runs only non-destructive flows; anything that deletes or uninstalls needs Liam's OK first.
- Real file operations on the Vita: `node test/e2e_real.mts --fixtures DIR` copies, moves, deletes, extracts, installs and uninstalls its own test files. Ask Liam before each run.
- Tailvita MCP on the Vita: `node test/e2e_tailnet.mts --only ftp,share,install` starts its service, shares VitaCompanion for a moment, and removes and reinstalls it. Ask Liam before each run.
- Never use `std::fs` metadata for file sizes on the Vita; it truncates sizes of 2 GiB and up. Use `sceIoDread`.
- Look: flat interface, square corners, no glow. Treemap tiles use GrandPerspective-style shading and have no borders or labels (see docs/spec.md).
