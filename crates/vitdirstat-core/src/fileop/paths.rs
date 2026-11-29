//! Vita paths as strings: `ux0:` is a device root, and its children follow
//! the colon with no slash (`ux0:data`), as the scan tree spells them.

/// `path` with `name` appended. A device root takes the name with no slash.
pub fn join(path: &str, name: &str) -> String {
    let mut out = path.to_string();
    crate::tree::join(&mut out, name);
    out
}

/// The folder holding `path`, or `None` for a device root.
pub fn parent(path: &str) -> Option<&str> {
    let colon = path.find(':')?;
    if colon + 1 >= path.len() {
        return None;
    }
    match path.rfind('/') {
        Some(slash) if slash > colon => Some(&path[..slash]),
        _ => Some(&path[..=colon]),
    }
}

/// The last name in `path`; a device root is its own name.
pub fn file_name(path: &str) -> &str {
    match parent(path) {
        Some(p) => path[p.len()..].trim_start_matches('/'),
        None => path,
    }
}

/// The device of `path` without its colon, such as `ux0`.
pub fn device(path: &str) -> &str {
    path.split_once(':').map_or("", |(d, _)| d)
}

/// Whether `inner` is `outer` or lies inside it, ignoring case as the
/// Vita's file systems do.
pub fn is_inside(inner: &str, outer: &str) -> bool {
    let (i, o) = (inner.to_ascii_lowercase(), outer.to_ascii_lowercase());
    if i == o {
        return true;
    }
    i.len() > o.len() && i.starts_with(&o) && (o.ends_with(':') || i.as_bytes()[o.len()] == b'/')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_and_joins() {
        assert_eq!(join("ux0:", "data"), "ux0:data");
        assert_eq!(join("ux0:data", "x"), "ux0:data/x");
        assert_eq!(parent("ux0:data/x"), Some("ux0:data"));
        assert_eq!(parent("ux0:data"), Some("ux0:"));
        assert_eq!(parent("ux0:"), None);
        assert_eq!(file_name("ux0:data/x y"), "x y");
        assert_eq!(file_name("ux0:data"), "data");
        assert_eq!(device("uma0:data"), "uma0");
        assert!(is_inside("ux0:data/x", "ux0:data"));
        assert!(is_inside("UX0:Data/x", "ux0:data"));
        assert!(is_inside("ux0:data", "ux0:"));
        assert!(!is_inside("ux0:datax", "ux0:data"));
        assert!(!is_inside("ux0:data", "ux0:data/x"));
    }
}
