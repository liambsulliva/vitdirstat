fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("vita") {
        // vita-elf-create appends about 2 KiB of SCE module data after the
        // text segment, and the 64 KiB-aligned data segment can leave less
        // room than that ("segment 1 overlaps"). VitaSDK's linker script adds
        // `__sce_headroom` before the alignment; only link addresses move.
        println!("cargo::rustc-link-arg=-Wl,--defsym,__sce_headroom=0x1000");
    }
}
