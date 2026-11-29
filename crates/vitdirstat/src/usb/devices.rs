//! The devices USB mode can hand over, with the system's mount ID for each
//! and the block device the USB storage driver reads.

/// A device USB mode can expose.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Exposable {
    pub name: &'static str,
    /// `SceVshMountId`, for `vshIoUmount` and `_vshIoMount`.
    pub mount_id: i32,
    /// The whole partition under `sdstor0:`.
    pub block: &'static str,
}

/// In the order the "USB exposes" setting steps through them. ux0 is the
/// Sony memory card's user partition; on a setup that remaps ux0 to an
/// SD2Vita, pick uma0 or the game card instead.
pub const EXPOSABLE: [Exposable; 4] = [
    Exposable { name: "ux0", mount_id: 0x800, block: "sdstor0:xmc-lp-ign-userext" },
    Exposable { name: "uma0", mount_id: 0xF00, block: "sdstor0:gcd-lp-ign-entire" },
    Exposable { name: "imc0", mount_id: 0xD00, block: "sdstor0:int-lp-ign-userext" },
    Exposable { name: "grw0", mount_id: 0xA00, block: "sdstor0:gcd-lp-ign-gamerw" },
];

pub fn find(device: &str) -> Option<Exposable> {
    let device = device.trim_end_matches(':');
    EXPOSABLE.iter().copied().find(|e| e.name.eq_ignore_ascii_case(device))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devices_are_found_with_or_without_their_colon() {
        assert_eq!(find("ux0:").unwrap().mount_id, 0x800);
        assert_eq!(find("UMA0").unwrap().name, "uma0");
        assert_eq!(find("ur0"), None);
        assert_eq!(find("os0:"), None);
    }

    #[test]
    fn every_block_device_is_an_sdstor0_partition() {
        for e in EXPOSABLE {
            assert!(e.block.starts_with("sdstor0:") && e.block.len() < 0x40, "{}", e.block);
        }
    }
}
