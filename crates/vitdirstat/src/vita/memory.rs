//! Free memory, for the archive extractor's check before it unpacks.
//!
//! newlib takes its whole heap as one memory block at start-up
//! (`_newlib_heap_size_user` in `main.rs`) and `malloc` carves it up, so the
//! heap's free space is its size minus what `mallinfo` reports in use. Main
//! memory outside the heap (what SDL and thread stacks draw from) comes
//! from `sceKernelGetFreeMemorySize`.

use vitasdk_sys::{SceKernelFreeMemorySizeInfo, sceKernelGetFreeMemorySize};

use crate::log::log;

/// newlib's `struct mallinfo`, where every field is a `size_t`.
#[repr(C)]
#[derive(Default)]
struct Mallinfo {
    arena: usize,
    ordblks: usize,
    smblks: usize,
    hblks: usize,
    hblkhd: usize,
    usmblks: usize,
    fsmblks: usize,
    uordblks: usize,
    fordblks: usize,
    keepcost: usize,
}

unsafe extern "C" {
    fn mallinfo() -> Mallinfo;
}

const MIB: u64 = 1 << 20;

pub fn heap_size() -> u64 {
    crate::_newlib_heap_size_user as u64
}

pub fn heap_used() -> u64 {
    // SAFETY: mallinfo only reads the allocator's counters.
    unsafe { mallinfo() }.uordblks as u64
}

/// Bytes of heap not in use. Fragmentation can make the largest single
/// allocation smaller; the decoders allocate fallibly for that case.
pub fn heap_free() -> u64 {
    heap_size().saturating_sub(heap_used())
}

/// The largest block, to the MiB, that `try_reserve_exact` gets right now,
/// up to `cap`. Each probe is freed at once.
pub fn largest_block(cap: u64) -> u64 {
    let (mut lo, mut hi) = (0u64, cap / MIB);
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let mut probe: Vec<u8> = Vec::new();
        if probe.try_reserve_exact((mid * MIB) as usize).is_ok() {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    lo * MIB
}

/// Main memory the system can still hand out, outside the heap.
pub fn main_free() -> u64 {
    // SAFETY: the call fills the struct, whose size it reads from `size`.
    let mut info: SceKernelFreeMemorySizeInfo = unsafe { std::mem::zeroed() };
    info.size = std::mem::size_of::<SceKernelFreeMemorySizeInfo>() as i32;
    // SAFETY: `info` is a valid, sized out-parameter.
    let r = unsafe { sceKernelGetFreeMemorySize(&mut info) };
    if r < 0 { 0 } else { info.size_user.max(0) as u64 }
}

pub fn log_state(when: &str) {
    log!(
        "memory {when}: heap {} MiB, used {} MiB, free {} MiB, largest block {} MiB, main free {} MiB",
        heap_size() / MIB,
        heap_used() / MIB,
        heap_free() / MIB,
        largest_block(heap_size()) / MIB,
        main_free() / MIB
    );
}

/// Unpacks zeros through LZMA2 windows of growing size, in memory only,
/// and logs the largest that fits. A `memprobe` build runs this at
/// start-up; nothing touches the card.
#[cfg(feature = "memprobe")]
pub fn probe_dictionaries() {
    use std::io::{Read, Write};
    use std::time::Instant;

    let top = heap_free();
    log!("memprobe: encoding {} MiB of zeros", top / MIB);
    let started = Instant::now();
    let mut options = lzma_rust2::Lzma2Options::with_preset(0);
    // A small encoder window keeps the encoder cheap; any larger decoder
    // window reads the same stream.
    options.lzma_options.dict_size = 1 << 20;
    let mut writer = lzma_rust2::Lzma2Writer::new(Vec::new(), options);
    let zeros = vec![0u8; 1 << 16];
    for _ in 0..top / (1 << 16) {
        if writer.write_all(&zeros).is_err() {
            log!("memprobe: encoder failed");
            return;
        }
    }
    let Ok(stream) = writer.finish() else {
        log!("memprobe: encoder failed");
        return;
    };
    log!("memprobe: {} KiB stream in {} ms", stream.len() / 1024, started.elapsed().as_millis());
    let mut buf = vec![0u8; 1 << 16];
    let mut best = 0;
    let mut dict = 16 * MIB;
    while dict <= top {
        let started = Instant::now();
        let mut reader = lzma_rust2::Lzma2Reader::new(&stream[..], dict as u32, None);
        let mut left = dict;
        let mut result = Ok(());
        while left > 0 {
            match reader.read(&mut buf[..left.min(1 << 16) as usize]) {
                Ok(0) => break,
                Ok(n) => left -= n as u64,
                Err(e) => {
                    result = Err(e);
                    break;
                }
            }
        }
        drop(reader);
        match result {
            Ok(()) => {
                log!("memprobe: {} MiB window unpacked in {} ms", dict / MIB, started.elapsed().as_millis());
                best = dict;
            }
            Err(e) => {
                log!("memprobe: {} MiB window refused: {e}", dict / MIB);
                break;
            }
        }
        dict += 16 * MIB;
    }
    log!("memprobe: largest window {} MiB", best / MIB);
}
