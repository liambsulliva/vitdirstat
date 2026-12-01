//! Which card backs a mount, from the kernel's mount table, and whether any
//! other mount still uses it. USB mode hands a whole card to the computer,
//! so it must expose exactly the card behind the mount it unmounts, and
//! never one that another mount (uma0 or any other) still uses. When the
//! table doesn't settle that, it refuses; it never guesses.

/// One entry of the mount table, as `vdsusb` copies it out.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Mount {
    /// `SceVshMountId`; 0 on the Vita for PFS mounts and devices such as
    /// tty, which have none.
    pub id: i32,
    /// Such as `ux0:`.
    pub name: String,
    pub primary: String,
    pub secondary: String,
    /// The kernel's address for this mount: the same mount keeps it, and a
    /// mount made again gets a new one.
    pub handle: u32,
    pub state: u32,
    pub open: u32,
    pub refs: u32,
    pub vnodes: u32,
    pub pfs: bool,
}

/// What the table shows once the device's own mount was unmounted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AfterUnmount {
    /// Nothing uses the card any more.
    Free,
    /// The very mount that was unmounted (same handle) is still listed: the
    /// unmount hasn't finished, or something still holds it.
    Lingers,
    /// A mount with the device's ID and a new handle uses the card:
    /// something mounted it again straight away.
    Remounted,
    /// Another mount uses the card, or the table doesn't read right.
    Shared(String),
}

/// Why the table didn't settle which card to hand over.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// No mount has the ID.
    NotMounted,
    /// More than one mount has the ID.
    Several,
    /// The mount's block device isn't an `sdstor0:` card partition.
    NotACard(String),
    /// The mount's two block devices name different cards.
    Mixed(String, String),
    /// Another mount uses the same card.
    Shared { block: String, with: String },
    /// The table doesn't read as mount names and block devices, as when
    /// the firmware's layout isn't the one `vdsusb` expects.
    Garbled(String),
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::NotMounted => write!(f, "not mounted"),
            Refusal::Several => write!(f, "mounted more than once"),
            Refusal::NotACard(b) => write!(f, "block device {b:?} isn't a card partition"),
            Refusal::Mixed(a, b) => write!(f, "block devices {a:?} and {b:?} are on different cards"),
            Refusal::Shared { block, with } => write!(f, "{block} is also used by {with}"),
            Refusal::Garbled(what) => write!(f, "the mount table doesn't read right: {what:?}"),
        }
    }
}

/// The card a block device is on: `gcd` for `sdstor0:gcd-lp-ign-entire`.
/// The rest of the name only picks a partition, so two names with the same
/// card share hardware.
pub fn card(block: &str) -> Option<&str> {
    let rest = block.strip_prefix("sdstor0:")?;
    let card = rest.split('-').next()?;
    (!card.is_empty() && rest.len() > card.len()).then_some(card)
}

/// The block device to expose for the mount with `mount_id`: its primary
/// block device, when exactly one mount has that ID, both its block devices
/// are on the same card, and no other mount uses that card.
pub fn backing(mounts: &[Mount], mount_id: i32) -> Result<String, Refusal> {
    garbled(mounts)?;
    let mut found = mounts.iter().filter(|m| m.id == mount_id);
    let mount = found.next().ok_or(Refusal::NotMounted)?;
    if found.next().is_some() {
        return Err(Refusal::Several);
    }
    if !mount.name.ends_with(':') {
        return Err(Refusal::Garbled(mount.name.clone()));
    }
    let key = card(&mount.primary).ok_or_else(|| Refusal::NotACard(mount.primary.clone()))?;
    if !mount.secondary.is_empty() && card(&mount.secondary) != Some(key) {
        return Err(Refusal::Mixed(mount.primary.clone(), mount.secondary.clone()));
    }
    let others = mounts.iter().filter(|m| m.id != mount_id);
    match first_user(others, key) {
        Some(with) => Err(Refusal::Shared { block: mount.primary.clone(), with }),
        None => Ok(mount.primary.clone()),
    }
}

/// The name of a mount that still uses `block`'s card, if any. Once its own
/// mount is gone, nothing should: checked again right before exposing.
pub fn in_use(mounts: &[Mount], block: &str) -> Option<String> {
    if let Err(why) = garbled(mounts) {
        return Some(why.to_string());
    }
    match card(block) {
        Some(key) => first_user(mounts.iter(), key),
        None => Some(format!("{block:?} isn't a card partition")),
    }
}

/// Every name and block device must be plain printable text. A table read
/// with the wrong layout gives pointers and lengths as text, which fails.
fn garbled(mounts: &[Mount]) -> Result<(), Refusal> {
    let plain = |s: &str| s.bytes().all(|b| b.is_ascii_graphic());
    match mounts.iter().flat_map(|m| [&m.name, &m.primary, &m.secondary]).find(|s| !plain(s)) {
        Some(bad) => Err(Refusal::Garbled(bad.clone())),
        None => Ok(()),
    }
}

/// Reads the table after the unmount against `before`, the device's own
/// entry from just before it.
pub fn after_unmount(mounts: &[Mount], before: &Mount, block: &str) -> AfterUnmount {
    let Some(with) = in_use(mounts, block) else { return AfterUnmount::Free };
    let key = card(block);
    let same_id = mounts.iter().find(|m| m.id == before.id && (card(&m.primary) == key || card(&m.secondary) == key));
    match same_id {
        Some(m) if m.handle == before.handle => AfterUnmount::Lingers,
        Some(_) => AfterUnmount::Remounted,
        None => AfterUnmount::Shared(with),
    }
}

fn first_user<'a>(mut mounts: impl Iterator<Item = &'a Mount>, key: &str) -> Option<String> {
    mounts
        .find(|m| card(&m.primary) == Some(key) || card(&m.secondary) == Some(key))
        .map(|m| if m.name.is_empty() { format!("mount {:#x}", m.id) } else { m.name.clone() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(id: i32, name: &str, primary: &str, secondary: &str) -> Mount {
        Mount { id, name: name.into(), primary: primary.into(), secondary: secondary.into(), ..Mount::default() }
    }

    /// Sony's own layout: ux0 on the memory card, nothing else on it.
    fn stock() -> Vec<Mount> {
        vec![
            m(0x200, "os0:", "sdstor0:int-lp-act-os", ""),
            m(0x300, "vs0:", "sdstor0:int-lp-ign-vsh", ""),
            m(0x100, "ur0:", "sdstor0:int-lp-ign-user", ""),
            m(0x800, "ux0:", "sdstor0:xmc-lp-ign-userext", "sdstor0:xmc-lp-ign-userext"),
            m(-1, "app0:", "", ""),
        ]
    }

    #[test]
    fn card_is_the_part_before_the_first_dash() {
        assert_eq!(card("sdstor0:gcd-lp-ign-entire"), Some("gcd"));
        assert_eq!(card("sdstor0:xmc-lp-ign-userext"), Some("xmc"));
        assert_eq!(card("sdstor0:gcd"), None);
        assert_eq!(card("sdstor0:"), None);
        assert_eq!(card("ux0:app/ABCD00001"), None);
        assert_eq!(card(""), None);
    }

    #[test]
    fn stock_ux0_exposes_the_memory_card() {
        assert_eq!(backing(&stock(), 0x800), Ok("sdstor0:xmc-lp-ign-userext".into()));
    }

    #[test]
    fn a_remapped_ux0_exposes_the_card_it_is_really_on() {
        // An SD card adapter in the game-card slot as ux0, with the memory
        // card moved to uma0.
        let mounts = vec![
            m(0x100, "ur0:", "sdstor0:int-lp-ign-user", ""),
            m(0x800, "ux0:", "sdstor0:gcd-lp-ign-entire", ""),
            m(0xF00, "uma0:", "sdstor0:xmc-lp-ign-userext", ""),
        ];
        assert_eq!(backing(&mounts, 0x800), Ok("sdstor0:gcd-lp-ign-entire".into()));
        assert_eq!(backing(&mounts, 0xF00), Ok("sdstor0:xmc-lp-ign-userext".into()));
    }

    #[test]
    fn a_card_another_mount_uses_is_refused() {
        // uma0 on another partition of ux0's card.
        let mut mounts = stock();
        mounts.push(m(0xF00, "uma0:", "sdstor0:xmc-lp-ign-other", ""));
        assert_eq!(
            backing(&mounts, 0x800),
            Err(Refusal::Shared { block: "sdstor0:xmc-lp-ign-userext".into(), with: "uma0:".into() })
        );
        // Through its secondary device as well.
        let mut mounts = stock();
        mounts.push(m(0xA00, "grw0:", "", "sdstor0:xmc-lp-ign-gamerw"));
        assert!(matches!(backing(&mounts, 0x800), Err(Refusal::Shared { .. })));
    }

    #[test]
    fn a_pfs_mount_naming_the_card_counts_as_a_user() {
        let mut mounts = stock();
        mounts.push(m(-1, "app0:", "sdstor0:xmc-lp-ign-userext", ""));
        assert!(matches!(backing(&mounts, 0x800), Err(Refusal::Shared { .. })));
    }

    #[test]
    fn anything_unclear_is_refused() {
        assert_eq!(backing(&stock(), 0xF00), Err(Refusal::NotMounted));
        let mut twice = stock();
        twice.push(m(0x800, "ux0:", "sdstor0:gcd-lp-ign-entire", ""));
        assert_eq!(backing(&twice, 0x800), Err(Refusal::Several));
        let not_a_card = vec![m(0x800, "ux0:", "host0:", "")];
        assert_eq!(backing(&not_a_card, 0x800), Err(Refusal::NotACard("host0:".into())));
        let empty = vec![m(0x800, "ux0:", "", "")];
        assert_eq!(backing(&empty, 0x800), Err(Refusal::NotACard("".into())));
        let mixed = vec![m(0x800, "ux0:", "sdstor0:xmc-lp-ign-userext", "sdstor0:gcd-lp-ign-entire")];
        assert!(matches!(backing(&mixed, 0x800), Err(Refusal::Mixed(..))));
        assert_eq!(backing(&[], 0x800), Err(Refusal::NotMounted));
    }

    #[test]
    fn after_the_unmount_nothing_may_use_the_card() {
        let block = "sdstor0:xmc-lp-ign-userext";
        let mut gone: Vec<Mount> = stock().into_iter().filter(|x| x.id != 0x800).collect();
        assert_eq!(in_use(&gone, block), None);
        // The unmount said yes but the mount is still listed.
        assert_eq!(in_use(&stock(), block), Some("ux0:".into()));
        // Something else picked the card up in between.
        gone.push(m(0xF00, "", "sdstor0:xmc-lp-ign-userext", ""));
        assert_eq!(in_use(&gone, block), Some("mount 0xf00".into()));
        assert!(in_use(&gone, "md0:").is_some());
    }

    #[test]
    fn a_table_read_with_the_wrong_layout_is_refused() {
        // Pointer bytes where text should be, as a shifted layout gives.
        let mut shifted = stock();
        shifted[1].primary = "\u{1}\u{80}\u{3}sdstor0:int".into();
        assert!(matches!(backing(&shifted, 0x800), Err(Refusal::Garbled(_))));
        assert!(in_use(&shifted, "sdstor0:xmc-lp-ign-userext").is_some());
        // The device's own entry must read as a mount name.
        let mut nameless = stock();
        nameless[3].name = "ux0".into();
        assert!(matches!(backing(&nameless, 0x800), Err(Refusal::Garbled(_))));
        // Spaces count too: no mount name or block device has one.
        let mut spaced = stock();
        spaced[0].name = "os0: ".into();
        assert!(matches!(backing(&spaced, 0x800), Err(Refusal::Garbled(_))));
    }

    /// The table the Vita showed on 1 December, with ux0 on the SD card
    /// adapter as `ext`, and PFS mounts with no ID or block device.
    fn seen(ux0_handle: u32) -> Vec<Mount> {
        vec![
            Mount { pfs: true, handle: 0x1000, ..m(0, "PDcfa78d40c2d1d0:", "", "") },
            Mount { handle: 0x2000, ..m(0xF00, "uma0:", "sdstor0:xmc-lp-ign-userext", "sdstor0:xmc-lp-ign-userext") },
            Mount { handle: ux0_handle, refs: 3, ..m(0x800, "ux0:", "sdstor0:ext-lp-act-entire", "") },
            Mount { handle: 0x4000, ..m(0x600, "ur0:", "sdstor0:int-lp-ign-user", "") },
            Mount { handle: 0x5000, ..m(0, "tty", "dummy_ttyp_dev_fs", "") },
        ]
    }

    #[test]
    fn the_vitas_own_layout_exposes_the_ext_card() {
        assert_eq!(backing(&seen(0x3000), 0x800), Ok("sdstor0:ext-lp-act-entire".into()));
    }

    #[test]
    fn after_the_unmount_the_handle_tells_a_lingering_mount_from_a_new_one() {
        let block = "sdstor0:ext-lp-act-entire";
        let before = seen(0x3000)[2].clone();
        let gone: Vec<Mount> = seen(0x3000).into_iter().filter(|x| x.id != 0x800).collect();
        assert_eq!(after_unmount(&gone, &before, block), AfterUnmount::Free);
        // Still listed with the same handle: not finished, or still held.
        assert_eq!(after_unmount(&seen(0x3000), &before, block), AfterUnmount::Lingers);
        // Listed again with a new handle: mounted again by something else.
        assert_eq!(after_unmount(&seen(0x9000), &before, block), AfterUnmount::Remounted);
        // Another mount on the card.
        let mut other = gone.clone();
        other.push(Mount { handle: 0x6000, ..m(0xA00, "grw0:", "sdstor0:ext-lp-act-gamerw", "") });
        assert_eq!(after_unmount(&other, &before, block), AfterUnmount::Shared("grw0:".into()));
        // A garbled table never reads as free.
        let mut garbled = gone;
        garbled[0].name = "\u{1}".into();
        assert!(matches!(after_unmount(&garbled, &before, block), AfterUnmount::Shared(_)));
    }
}
