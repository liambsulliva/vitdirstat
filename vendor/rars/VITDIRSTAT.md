# rars 0.13.1, patched for the PS Vita

This is [rars](https://github.com/bitplane/rars) 0.13.1 from crates.io, under its
Apache-2.0 licence (`COPYING`). The workspace's `[patch.crates-io]` points here. The
crate's tests, benches and examples are left out, and `Cargo.toml` lists only the
library.

Changes, to send upstream:

1. `memmap2` and the mapped PPMd pool are off on `target_os = "vita"`. The Vita's
   newlib has no `mmap`, so memmap2 fails to build there. The pool falls back to a
   zeroed `Vec`, as it already does off Unix and Windows.
2. Decoder workspace (`codec/workspace.rs`) and the PPMd pool (`Pool::try_zeroed`)
   allocate with `try_reserve_exact`. On a heap without overcommit, such as newlib's
   on the Vita, an allocation that doesn't fit returns
   `io::ErrorKind::OutOfMemory` instead of aborting the process. The workspace
   path is the one `ArchiveReadOptions::max_reader_workspace_bytes` selects.

`git diff --no-index` against the crates.io source shows the full patch.

To update: copy the new release's `src`, `COPYING` and `README.md` over this folder,
reapply the two changes, then run `cargo test -p vitdirstat-core` and a Vita build.
