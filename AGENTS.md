# AGENTS.md

- Read `docs/spec.md` before changing behaviour; it records the decisions. Update it when a decision changes.
- `crates/vitdirstat-core` stays free of I/O, threads and clocks so it builds for the host, the Vita and wasm. Vita-only code and `vitasdk-sys` live in `crates/vitdirstat` under `cfg(target_os = "vita")`.
- Host tests: `cargo test -p vitdirstat-core`, and `node --test test/*.test.mts` for the device suites' helpers and FTP client.
- VPK: `~/.dotagents/bin/mac-run 'export PATH=$HOME/.cargo/bin:$PATH && cargo vita build vpk --release -p vitdirstat'`. The PATH export matters because Homebrew's cargo comes first in mac-run's shell and ignores `rust-toolchain.toml`. The NAS builds only when the Mac is unavailable.
- Mockup: `cd mockup && npm ci && npm run dev`; checks with `npm run check && npm run build`.
- End-to-end on the Vita: `node test/e2e.mts` installs the release VPK, drives the app with human-timed buttons and touches through VitaCompanion, and checks the state line the app logs after each input while `ux0:data/VitDirStat/trace` exists. It runs only non-destructive flows; anything that deletes or uninstalls needs Liam's OK first.
- Never use `std::fs` metadata for file sizes on the Vita; it truncates sizes of 2 GiB and up. Use `sceIoDread`.
- Look: flat interface, square corners, no glow. Treemap tiles use GrandPerspective-style shading and have no borders or labels (see docs/spec.md).
