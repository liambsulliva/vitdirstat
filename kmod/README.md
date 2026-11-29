# vdsusb

The kernel module behind VitDirStat's USB mode. It turns off the check in Sony's `SceUsbstorVStorDriver` that only accepts images under `ux0:/umass/`, so the app can hand the driver an `sdstor0:` block device and the computer sees the whole device as a disk. Stopping the module puts the check back.

It was written from public facts (module and library names, NIDs and the check's offset) and shares no code with other homebrew.

- Firmware 3.60 to 3.74. The app checks the real firmware version before it loads the module, and hides USB mode on PS TV.
- The module patches nothing unless the code at that offset still compares the path against `ux0:/umass/`.
- It has one syscall, `vdsusbListMounts`, which copies out the kernel's mount table (each mount's ID, name and block devices). The app uses it to find the card behind the device it hands over; the module decides nothing.
- The build also makes `libvdsusb_stub_weak.a`, the app's import stub for that syscall. Being weak, it lets the app start without the module.

Build it with VitaSDK:

```sh
cmake -S kmod -B kmod/build && cmake --build kmod/build
```

The app's `build.rs` does this for every Vita build, from an empty folder each time. Real (non-stub) builds embed `vdsusb.skprx` in `eboot.bin`. USB mode writes it to `ux0:data/VitDirStat/module/` just before loading it. It also links `libvdsusb_stub_weak.a` into the app by its full path.
