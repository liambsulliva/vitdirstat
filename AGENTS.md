# AGENTS.md

- Read `docs/spec.md` before changing behaviour; it records the decisions. Update it when a decision changes.
- `crates/vitdirstat-core` stays free of I/O, threads and clocks so it builds for the host, the Vita and wasm. Vita-only code and `vitasdk-sys` live in `crates/vitdirstat` under `cfg(target_os = "vita")`.
- Host tests: `cargo test -p vitdirstat-core`.
- VPK: `cargo vita build vpk --release -p vitdirstat`, run on the Mac with `~/.dotagents/bin/mac-run`. The NAS builds only when the Mac is unavailable.
- Mockup: `cd mockup && npm ci && npm run dev`; checks with `npm run check && npm run build`.
- Never use `std::fs` metadata for file sizes on the Vita; it truncates sizes of 2 GiB and up. Use `sceIoDread`.
- Look: flat fills, 1px hairlines, square corners, no gradients or glow.
