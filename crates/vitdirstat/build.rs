use std::path::PathBuf;
use std::process::Command;

fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("vita") {
        // vita-elf-create appends about 2 KiB of SCE module data after the
        // text segment, and the 64 KiB-aligned data segment can leave less
        // room than that ("segment 1 overlaps"). VitaSDK's linker script adds
        // `__sce_headroom` before the alignment; only link addresses move.
        println!("cargo::rustc-link-arg=-Wl,--defsym,__sce_headroom=0x1000");
        let sdk = std::env::var("VITASDK").expect("VITASDK must point to VitaSDK");
        println!("cargo::rustc-link-search=native={sdk}/arm-vita-eabi/lib");
        // vitasdk-sys has no taiHEN feature; starting Tailvita-MCP loads its
        // SceShell module through taiHEN's user library, and USB mode its
        // kernel module.
        println!("cargo::rustc-link-lib=static=taihen_stub");
        if cfg!(feature = "usb-real") {
            build_kernel_module();
        }
    }
}

/// Builds `kmod/` with VitaSDK's CMake setup into `OUT_DIR`. The app
/// embeds the module from there; nothing goes into the source tree.
fn build_kernel_module() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let source = manifest.join("../../kmod");
    let build = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("kmod");
    println!("cargo::rerun-if-changed={}", source.display());
    // Always from an empty folder: files synced from elsewhere keep their
    // old timestamps, so make would reuse objects built from older sources.
    if build.exists() {
        std::fs::remove_dir_all(&build).expect("can't clear the old kmod build");
    }
    let run = |cmd: &mut Command| {
        let status = cmd.status().expect("cmake must be installed to build kmod/");
        assert!(status.success(), "building kmod/ failed: {cmd:?}");
    };
    run(Command::new("cmake").arg("-S").arg(&source).arg("-B").arg(&build).arg("-DCMAKE_BUILD_TYPE=Release"));
    run(Command::new("cmake").arg("--build").arg(&build));
    // The app embeds both modules. It links neither's stubs: imports are
    // resolved at launch, before vdsusb loads, so the app reaches vdsusb's
    // syscalls only through the table vdsbridge fills (usb/bridge.rs).
    for name in ["vdsusb.skprx", "vdsbridge.suprx"] {
        let module = build.join(name);
        assert!(module.is_file(), "kmod/ built no {}", module.display());
    }
}
