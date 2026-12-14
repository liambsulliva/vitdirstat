# vdsusb

The kernel module behind VitDirStat's USB mode. It turns off the check in Sony's `SceUsbstorVStorDriver` that only accepts images under `ux0:/umass/`, so the app can hand the driver an `sdstor0:` block device and the computer sees the whole device as a disk. Stopping the module puts the check back.

It was written from public facts (module and library names, NIDs and the check's offset) and shares no code with other homebrew.

- Firmware 3.60 to 3.74. The app checks the real firmware version before it loads the module, and hides USB mode on PS TV.
- The module patches nothing unless the code at that offset still compares the path against `ux0:/umass/`.
- Its syscall `vdsusbListMounts` copies out the kernel's mount table (each mount's ID, name and block devices). The app uses it to find the card behind the device it hands over; the module decides nothing.
- It ends a session the app can't: on the app's exit or kill it stops USB storage, mounts the device again and drops its patch, and before a suspend it stops USB storage and marks the session so the app ends it on resume. The app reports the session through `vdsusbBegin`, `vdsusbExposed`, `vdsusbEnded` and `vdsusbEnd`.
- The app never imports these syscalls. A process's imports are resolved once, at launch, before USB mode loads `vdsusb`, so an import made then stays unresolved and the first call jumps to address 0. That crashed a probe with C2-12828-1. Instead, `bridge/` builds `vdsbridge.suprx`, a small user module the app loads after `vdsusb`. Its imports of the syscalls resolve at its own load, and its `module_start` writes their addresses into a table whose address the app passes in `argp`. The app calls only through that table, once the bridge has set its version.
- `VDSUSB_ABI` is the layout of what the syscalls exchange. Bump it whenever that changes, together with `ABI` in `crates/vitdirstat/src/usb/bridge.rs`; a host test checks the two agree. The bridge asks a loaded copy for it through `vdsusbListMounts` with capacity `VDSUSB_VERSION_QUERY`, so the question needs no syscall an older copy might lack. Copies older than 2 return an error to it. A loaded module stays until a restart, so an app updated over an older copy finds it still there. The app refuses that copy, before anything is unmounted, with "Restart the Vita to update the USB module."

Build it with VitaSDK:

```sh
cmake -S kmod -B kmod/build && cmake --build kmod/build
```

The app's `build.rs` builds both modules in an empty folder for `usb-real` and `usb-probe` only. Those builds embed `vdsusb.skprx` and `vdsbridge.suprx` in `eboot.bin`, and USB mode writes them to `ux0:data/VitDirStat/module/` just before loading them. The app links no stub of either; only the bridge links `libvdsusb_stub.a`.

## Real USB runbook

This is the one device session that loads the real module and gives ux0 to a computer. It runs only with Liam's OK. Everything else uses the `usb-stub` build (`node test/e2e.mts --usb`).

### Before

- Build both VPKs on the Mac from the same commit:
  - real: `cargo vita build vpk --release -p vitdirstat --features usb-real`, copied to `t5.vpk`
  - probe: `cargo vita build vpk --release -p vitdirstat --features usb-probe`, copied to `t5-probe.vpk`
- Each VPK lists 6 files with `unzip -l`. The module is inside `eboot.bin`, not a file of its own.
- The Vita is charged, on the home screen, and connected to the computer by USB. USB mode closes other apps and the Tailnet Daemon.

### Stages

T0 runs one stage at a time and reads the result before the next. Each stage lists ux0: and uma0: before and after, checks the log for every step and its undo, and saves screenshots in `--out`. It stops at the first surprise and stops USB mode if ux0 is out.

| Stage | T0 runs | Liam does by hand |
|---|---|---|
| 1, probe | `node test/e2e_usb_real.mts --i-have-liams-ok --probe` | Nothing. Read the mount table it prints: ux0 should be on `sdstor0:gcd-…` and uma0 on `sdstor0:xmc-…`. |
| 2, start | `… --i-have-liams-ok --start` | Confirm "USB connected!" and a "PS Vita" disk on the computer, press PS once (nothing should happen), then eject the disk on the computer. The script stops USB mode. |
| 3, cable | `… --i-have-liams-ok --unplug` | As stage 2 and eject, then pull the cable. Plug it back in afterwards. |
| 4, suspend | `… --i-have-liams-ok --suspend` | As stage 2 and eject, then press the power button once, wait ten seconds, press it again and unlock. |
| 5, quit | `… --i-have-liams-ok --quit` | As stage 2 and eject. The script quits VitDirStat itself (PS is locked), and the module's exit handler has to give ux0 back. |

Each question waits for Liam's answer. On a terminal it's typed there. Otherwise T0 relays it by creating `<confirm-dir>/<key>.yes` or `.no`; the script prints the exact path. The script's host tests are `node --test test/e2e_usb_real.test.mts`.

Every stage leaves `vdsusb` loaded until the next restart. Its unload answers 0x8002d002 (`SCE_KERNEL_ERROR_MODULEMGR_IN_USE`), because a module that exports a syscall library doesn't unload, and the log line says so. That is expected: the session is ended, and the next start reuses that copy after checking its ABI.

### If ux0 stays unmounted

The script says so and names this section. Nothing VitDirStat does survives a restart: the module isn't in any taiHEN config, and ur0:tai is never written.

1. If the computer still shows the "PS Vita" disk, eject it there first.
2. If VitDirStat is open, use Start, then Stop USB mode, and wait a minute.
3. If ux0 is still missing, or the app is gone, restart the Vita (hold the power button, then Restart). This needs Liam's hands and OK. A restart unloads the module and mounts every device as usual.
4. Afterwards, list ux0: and compare it with the "before" listing the script printed.
