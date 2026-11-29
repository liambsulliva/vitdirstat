# vdsusb

The kernel module behind VitDirStat's USB mode. It clears the path prefix table in Sony's `SceUsbstorVStorDriver`, so the app can hand the driver an `sdstor0:` block device and the computer sees the whole device as a disk. Stopping the module restores the table.

It was written from public facts (module and library names, NIDs and the table's offset) and shares no code with other homebrew.

- Firmware 3.60 to 3.74. The app checks the real firmware version before it loads the module, and hides USB mode on PS TV.
- The module patches nothing unless the bytes at the table's offset still look like a prefix table.

Build it with VitaSDK:

```sh
cmake -S kmod -B kmod/build && cmake --build kmod/build
```

The app's `build.rs` does this for Vita builds and puts `vdsusb.skprx` in the VPK under `module/`.
