//! Which consoles get USB mode: firmware 3.60 to 3.74 by the real version,
//! never a PS TV.

/// The oldest and newest supported firmware, as `0xMMmm` from the top
/// half of the version word: 3.65 is `0x0365xxxx`.
const OLDEST: u32 = 0x0360;
const NEWEST: u32 = 0x0374;

/// Whether USB mode shows. `real` is the version the boot partition
/// holds (`_vshSblGetSystemSwVersion`), not the one HENkaku may spoof.
pub fn usb_supported(real: u32, is_pstv: bool) -> bool {
    !is_pstv && (OLDEST..=NEWEST).contains(&(real >> 16))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn firmware_3_60_to_3_74_is_supported() {
        for v in [0x0360_0011, 0x0365_0011, 0x0368_0000, 0x0373_0000, 0x0374_0011] {
            assert!(usb_supported(v, false), "{v:#x}");
        }
    }

    #[test]
    fn anything_untested_or_a_ps_tv_is_not() {
        for v in [0, 0x0357_0000, 0x0375_0000, 0x0400_0000] {
            assert!(!usb_supported(v, false), "{v:#x}");
        }
        assert!(!usb_supported(0x0365_0011, true));
    }
}
