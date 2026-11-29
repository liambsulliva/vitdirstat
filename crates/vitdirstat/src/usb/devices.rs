//! The devices USB mode can hand over, with the system's mount ID for each.
//! Which card backs a mount comes from the kernel's mount table at start
//! (see [`super::backing`]), never from a fixed list: storage plugins move
//! mounts between cards.

/// A device USB mode can expose.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Exposable {
    pub name: &'static str,
    /// `SceVshMountId`, for `vshIoUmount` and `_vshIoMount`.
    pub mount_id: i32,
}

/// In the order the "USB exposes" setting steps through them.
pub const EXPOSABLE: [Exposable; 4] = [
    Exposable { name: "ux0", mount_id: 0x800 },
    Exposable { name: "uma0", mount_id: 0xF00 },
    Exposable { name: "imc0", mount_id: 0xD00 },
    Exposable { name: "grw0", mount_id: 0xA00 },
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
}
