//! Names a new or renamed item may take, and the Keep both name.

/// The characters the Vita's file systems refuse in a name.
const BAD: &[char] = &['\\', '/', ':', '*', '?', '"', '<', '>', '|'];

/// The longest name exFAT takes, in UTF-16 units.
const MAX_NAME: usize = 255;

/// Why `name` can't be used in a folder that already holds `taken`, or
/// `None` when it can. Names compare without case, as on the card.
pub fn name_error<S: AsRef<str>>(name: &str, taken: &[S]) -> Option<String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Some("Type a name.".into());
    }
    if trimmed.contains(BAD) || trimmed.chars().any(char::is_control) {
        return Some("A name can't contain \\ / : * ? \" < > or |.".into());
    }
    if trimmed == "." || trimmed == ".." {
        return Some("That name is reserved.".into());
    }
    if trimmed.encode_utf16().count() > MAX_NAME {
        return Some("That name is too long for the card.".into());
    }
    if trimmed.ends_with(super::TEMP_SUFFIX) {
        return Some("VitDirStat uses that ending for files it is still writing.".into());
    }
    if taken.iter().any(|t| same_name(t.as_ref(), trimmed)) {
        return Some(format!("There is already a {trimmed} here."));
    }
    None
}

/// Whether two names are the same on the card, which ignores case.
pub fn same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// Two-part endings that count as one extension.
const TAR_ENDINGS: [&str; 4] = [".tar.gz", ".tar.bz2", ".tar.xz", ".tar.zst"];

/// `name` without its extension; `.tar.gz`, `.tar.bz2`, `.tar.xz` and
/// `.tar.zst` count as one.
pub fn stem(name: &str) -> &str {
    let lower = name.to_ascii_lowercase();
    let tar = TAR_ENDINGS.iter().find(|e| lower.ends_with(*e) && name.len() > e.len());
    let dot = match tar {
        Some(e) => Some(name.len() - e.len()),
        None => name.rfind('.'),
    };
    match dot {
        Some(d) if d > 0 => &name[..d],
        _ => name,
    }
}

/// `Name (2).ext`, or the first number after it that isn't taken.
pub fn keep_both_name<S: AsRef<str>>(name: &str, taken: &[S]) -> String {
    let s = stem(name);
    let ext = &name[s.len()..];
    (2..)
        .map(|n| format!("{s} ({n}){ext}"))
        .find(|next| !taken.iter().any(|t| same_name(t.as_ref(), next)))
        .unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_names() {
        let taken = ["Saves", "readme.txt"];
        assert_eq!(name_error("  ", &taken).as_deref(), Some("Type a name."));
        assert!(name_error("a/b", &taken).unwrap().contains("can't contain"));
        assert!(name_error("a:b", &taken).is_some());
        assert!(name_error("tab\there", &taken).is_some());
        assert_eq!(name_error("..", &taken).as_deref(), Some("That name is reserved."));
        assert_eq!(name_error("saves", &taken).as_deref(), Some("There is already a saves here."));
        assert_eq!(name_error("README.TXT", &taken).as_deref(), Some("There is already a README.TXT here."));
        assert!(name_error(&"x".repeat(256), &taken).unwrap().contains("too long"));
        assert_eq!(name_error(&"x".repeat(255), &taken), None);
        // 200 characters that each take one UTF-16 unit but three bytes.
        assert_eq!(name_error(&"日".repeat(200), &taken), None);
        assert!(name_error("x.vdstmp", &taken).is_some());
        assert_eq!(name_error("Saves 2", &taken), None);
        assert_eq!(name_error("Ünïcode 🎮", &taken), None);
    }

    #[test]
    fn keep_both_counts_up() {
        assert_eq!(keep_both_name("game.iso", &["game.iso"]), "game (2).iso");
        assert_eq!(keep_both_name("game.iso", &["game.iso", "GAME (2).iso"]), "game (3).iso");
        assert_eq!(keep_both_name("Saves", &["Saves"]), "Saves (2)");
        assert_eq!(keep_both_name("pack.tar.gz", &["pack.tar.gz"]), "pack (2).tar.gz");
        assert_eq!(keep_both_name(".hidden", &[".hidden"]), ".hidden (2)");
        assert_eq!(stem("a.b.c"), "a.b");
        for name in ["pack.tar.gz", "pack.tar.bz2", "pack.TAR.XZ", "pack.tar.zst", "pack.tgz", "pack.tbz2", "pack.zip"] {
            assert_eq!(stem(name), "pack", "{name}");
        }
        assert_eq!(stem(".tar.gz"), ".tar");
        assert_eq!(keep_both_name("pack.tar.bz2", &["pack.tar.bz2"]), "pack (2).tar.bz2");
    }
}
