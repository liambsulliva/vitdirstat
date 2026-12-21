//! The two matchers rules use: path globs and a small regex subset for
//! title IDs. Both compare ASCII case-insensitively, as exFAT does.

/// User storage devices that `{dev}` stands for. Mount names don't say
/// which medium is behind them, so all five get the same rules.
pub const USER_DEVICES: [&str; 5] = ["ux0", "uma0", "imc0", "xmc0", "grw0"];

/// A compiled path glob such as `{dev}:app/{TID}/**` or `**/*.vpk`.
///
/// The part before `:` is the device: `{dev}`, a literal name or `*`. A
/// pattern with no `:` matches on every device. After it, `*` and `?` work
/// inside one segment, `**` spans any number of segments including none,
/// and a `{TID}` segment matches a title ID such as `PCSE00001`.
#[derive(Clone, Debug)]
pub struct Glob {
    device: DevicePat,
    segments: Vec<Seg>,
}

#[derive(Clone, Debug)]
enum DevicePat {
    Any,
    User,
    Name(String),
}

#[derive(Clone, Debug)]
enum Seg {
    AnyDepth,
    TitleId,
    Lit(String),
    Suffix(String),
    Wild(String),
}

/// A path split into its device and non-empty segments, on the stack for
/// normal depths so rule matching doesn't allocate per glob.
pub enum PathParts<'a> {
    Stack([&'a str; 32], usize),
    Heap(Vec<&'a str>),
}

impl<'a> PathParts<'a> {
    pub fn split(path: &'a str) -> (&'a str, PathParts<'a>) {
        let (device, rest) = path.split_once(':').unwrap_or(("", path));
        let mut buf = [""; 32];
        let mut len = 0;
        let mut iter = rest.split('/').filter(|s| !s.is_empty());
        for seg in iter.by_ref() {
            if len < buf.len() {
                buf[len] = seg;
                len += 1;
            } else {
                let mut v = Vec::with_capacity(64);
                v.extend_from_slice(&buf);
                v.push(seg);
                v.extend(iter);
                return (device, PathParts::Heap(v));
            }
        }
        (device, PathParts::Stack(buf, len))
    }

    pub fn as_slice(&self) -> &[&'a str] {
        match self {
            PathParts::Stack(buf, len) => &buf[..*len],
            PathParts::Heap(v) => v,
        }
    }
}

impl Glob {
    pub fn new(pattern: &str) -> Glob {
        let (device, rest) = match pattern.split_once(':') {
            Some((d, rest)) if !d.contains('/') => {
                let device = match d {
                    "{dev}" => DevicePat::User,
                    "*" => DevicePat::Any,
                    name => DevicePat::Name(name.to_ascii_lowercase()),
                };
                (device, rest)
            }
            _ => (DevicePat::Any, pattern),
        };
        let segments = rest
            .split('/')
            .filter(|s| !s.is_empty())
            .map(|s| match s {
                "**" => Seg::AnyDepth,
                "{TID}" => Seg::TitleId,
                _ if !s.contains('*') && !s.contains('?') => Seg::Lit(s.to_ascii_lowercase()),
                _ if s.starts_with('*') && !s[1..].contains(['*', '?']) => Seg::Suffix(s[1..].to_ascii_lowercase()),
                _ => Seg::Wild(s.to_ascii_lowercase()),
            })
            .collect();
        Glob { device, segments }
    }

    /// Matches a full path such as `ux0:app/PCSE00001/eboot.bin`.
    pub fn matches(&self, path: &str) -> bool {
        let (device, parts) = PathParts::split(path);
        self.matches_parts(device, parts.as_slice())
    }

    /// Matches a path already split by [`PathParts::split`].
    pub fn matches_parts(&self, device: &str, parts: &[&str]) -> bool {
        self.matches_prefix(device, parts) && match_segments(&self.segments, parts)
    }

    pub(crate) fn matches_prefix(&self, device: &str, parts: &[&str]) -> bool {
        if let (Some(Seg::Lit(lit)), Some(first)) = (self.segments.first(), parts.first()) {
            if first.len() != lit.len() || !first.eq_ignore_ascii_case(lit) {
                return false;
            }
        }
        match &self.device {
            DevicePat::Any => true,
            DevicePat::User => USER_DEVICES.iter().any(|d| d.eq_ignore_ascii_case(device)),
            DevicePat::Name(n) => n.eq_ignore_ascii_case(device),
        }
    }
}

fn match_segments(pat: &[Seg], path: &[&str]) -> bool {
    match pat.split_first() {
        None => path.is_empty(),
        Some((Seg::AnyDepth, [])) => true,
        Some((Seg::AnyDepth, [Seg::AnyDepth, ..])) => match_segments(&pat[1..], path),
        Some((Seg::AnyDepth, rest @ [_])) => !path.is_empty() && match_segments(rest, &path[path.len() - 1..]),
        Some((Seg::AnyDepth, rest)) => (0..=path.len()).any(|skip| match_segments(rest, &path[skip..])),
        Some((seg, rest)) => {
            let Some((first, tail)) = path.split_first() else {
                return false;
            };
            let ok = match seg {
                Seg::TitleId => is_title_id(first),
                Seg::Lit(lit) => first.len() == lit.len() && first.eq_ignore_ascii_case(lit),
                Seg::Suffix(end) => first.len() >= end.len() && first.as_bytes()[first.len() - end.len()..].eq_ignore_ascii_case(end.as_bytes()),
                Seg::Wild(w) => wildcard(w.as_bytes(), first.as_bytes()),
                Seg::AnyDepth => unreachable!(),
            };
            ok && match_segments(rest, tail)
        }
    }
}

/// `*` and `?` within one path segment. `pat` is already lowercase.
fn wildcard(pat: &[u8], s: &[u8]) -> bool {
    let (mut p, mut i) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while i < s.len() {
        if p < pat.len() && (pat[p] == b'?' || pat[p] == s[i].to_ascii_lowercase()) {
            p += 1;
            i += 1;
        } else if p < pat.len() && pat[p] == b'*' {
            star = Some((p, i));
            p += 1;
        } else if let Some((sp, si)) = star {
            p = sp + 1;
            i = si + 1;
            star = Some((sp, si + 1));
        } else {
            return false;
        }
    }
    pat[p..].iter().all(|&c| c == b'*')
}

/// Four letters and five digits, the shape every Vita, PSP and PS1 title
/// ID has.
pub fn is_title_id(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 9 && b[..4].iter().all(u8::is_ascii_alphabetic) && b[4..].iter().all(u8::is_ascii_digit)
}

/// The first path segment that looks like a title ID.
pub fn title_id_in_path(path: &str) -> Option<&str> {
    let rest = path.split_once(':').map_or(path, |(_, r)| r);
    rest.split('/').find(|s| is_title_id(s))
}

/// A regex subset for title IDs, matched against the whole string:
/// literals, `\d`, classes like `[A-H]` or `[CL]`, groups of literal
/// alternatives like `(JS|JM|AS)`, and `{n}` repeats after any of them.
/// `PCS[A-H]\d{5}` and `V[CL](JS|JM|AS)\d{5}` are typical.
#[derive(Clone, Debug)]
pub struct IdPattern {
    tokens: Vec<(Tok, u8)>,
}

#[derive(Clone, Debug)]
enum Tok {
    Lit(u8),
    Digit,
    Class(Vec<(u8, u8)>),
    Alt(Vec<Vec<u8>>),
}

impl IdPattern {
    pub fn new(src: &str) -> Result<IdPattern, String> {
        let b = src.as_bytes();
        let mut i = 0;
        let mut tokens = Vec::new();
        while i < b.len() {
            let tok = match b[i] {
                b'\\' => {
                    i += 1;
                    match b.get(i) {
                        Some(b'd') => Tok::Digit,
                        Some(&c) => Tok::Lit(c.to_ascii_uppercase()),
                        None => return Err(format!("`{src}` ends with a backslash")),
                    }
                }
                b'[' => {
                    let end = find(b, i, b']').ok_or_else(|| format!("`{src}` has an unclosed ["))?;
                    let body = &b[i + 1..end];
                    let mut ranges = Vec::new();
                    let mut j = 0;
                    while j < body.len() {
                        let lo = body[j].to_ascii_uppercase();
                        if j + 2 < body.len() && body[j + 1] == b'-' {
                            ranges.push((lo, body[j + 2].to_ascii_uppercase()));
                            j += 3;
                        } else {
                            ranges.push((lo, lo));
                            j += 1;
                        }
                    }
                    i = end;
                    Tok::Class(ranges)
                }
                b'(' => {
                    let end = find(b, i, b')').ok_or_else(|| format!("`{src}` has an unclosed ("))?;
                    let alts = b[i + 1..end].split(|&c| c == b'|').map(|a| a.to_ascii_uppercase()).collect();
                    i = end;
                    Tok::Alt(alts)
                }
                b'.' | b'*' | b'+' | b'?' | b'^' | b'$' | b'{' => {
                    return Err(format!("`{src}` uses `{}`, which title ID patterns don't support", b[i] as char));
                }
                c => Tok::Lit(c.to_ascii_uppercase()),
            };
            i += 1;
            let mut count = 1u8;
            if b.get(i) == Some(&b'{') {
                let end = find(b, i, b'}').ok_or_else(|| format!("`{src}` has an unclosed {{"))?;
                count = std::str::from_utf8(&b[i + 1..end])
                    .ok()
                    .and_then(|n| n.parse().ok())
                    .ok_or_else(|| format!("`{src}` has a bad repeat count"))?;
                i = end + 1;
            }
            tokens.push((tok, count));
        }
        Ok(IdPattern { tokens })
    }

    pub fn matches(&self, s: &str) -> bool {
        match_tokens(&self.tokens, 0, s.as_bytes())
    }
}

fn find(b: &[u8], from: usize, c: u8) -> Option<usize> {
    b[from..].iter().position(|&x| x == c).map(|p| from + p)
}

fn match_tokens(tokens: &[(Tok, u8)], done: u8, s: &[u8]) -> bool {
    let Some(((tok, count), rest)) = tokens.split_first() else {
        return s.is_empty();
    };
    if done == *count {
        return match_tokens(rest, 0, s);
    }
    let next = |len: usize| match_tokens(tokens, done + 1, &s[len..]);
    match tok {
        Tok::Lit(c) => s.first().is_some_and(|b| b.to_ascii_uppercase() == *c) && next(1),
        Tok::Digit => s.first().is_some_and(u8::is_ascii_digit) && next(1),
        Tok::Class(ranges) => s.first().is_some_and(|b| {
            let u = b.to_ascii_uppercase();
            ranges.iter().any(|&(lo, hi)| (lo..=hi).contains(&u))
        }) && next(1),
        Tok::Alt(alts) => alts.iter().any(|a| s.len() >= a.len() && s[..a.len()].eq_ignore_ascii_case(a) && next(a.len())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs_expand_dev_to_user_devices_only() {
        let g = Glob::new("{dev}:tai/**");
        assert!(g.matches("ux0:tai"));
        assert!(g.matches("uma0:tai/config.txt"));
        assert!(!g.matches("ur0:tai/config.txt"));
        assert!(!g.matches("ux0:data/tai"));
    }

    #[test]
    fn globs_are_case_insensitive() {
        let g = Glob::new("ux0:data/RetroFlow/ROMS/**");
        assert!(g.matches("UX0:data/retroflow/roms/gba/a.gba"));
    }

    #[test]
    fn globs_with_title_id_segments() {
        let g = Glob::new("{dev}:app/{TID}/**");
        assert!(g.matches("ux0:app/PCSE00001/eboot.bin"));
        assert!(!g.matches("ux0:app/VITASHELL/eboot.bin"));
        assert!(Glob::new("{dev}:app/*/**").matches("ux0:app/VITASHELL/eboot.bin"));
    }

    #[test]
    fn globs_without_a_device_and_with_wildcards() {
        let g = Glob::new("**/*.vpk");
        assert!(g.matches("ux0:downloads/VitaShell.vpk"));
        assert!(g.matches("uma0:x.VPK"));
        assert!(!g.matches("ux0:x.vpk.part"));
        assert!(Glob::new("{dev}:data/psp2core-*.psp2dmp").matches("ux0:data/psp2core-123-abc.psp2dmp"));
        assert!(Glob::new("**/*.state*").matches("ux0:data/retroarch/states/zelda.state3"));
    }

    #[test]
    fn suffixes_only_match_the_last_segment_after_a_globstar() {
        let g = Glob::new("**/**/💾*.vpk");
        assert!(g.matches("ux0:a/b/💾save.VPK"));
        assert!(!g.matches("ux0:a/b/💾save.VPK/file"));
        for name in ["", "A", ".vpk", "a.vPk", "📦.vpk", "温かい", "x.vpk.part"] {
            let root = format!("ux0:{name}");
            assert_eq!(Glob::new("**/*.vpk").matches(&root), wildcard(b"*.vpk", name.as_bytes()));
        }
        assert!(Glob::new("**/**").matches("ux0:"));
        assert!(!Glob::new("**/*").matches("ux0:"));
        assert!(Glob::new("**/roms/**").matches("ux0:data/roms/title/game.bin"));
    }

    #[test]
    fn title_ids() {
        assert!(is_title_id("PCSE00001"));
        assert!(!is_title_id("VITASHELL"));
        assert_eq!(title_id_in_path("ux0:patch/PCSB00245/eboot.bin"), Some("PCSB00245"));
        assert_eq!(title_id_in_path("ux0:data/gtasa"), None);
    }

    #[test]
    fn id_patterns() {
        let retail = IdPattern::new(r"PCS[A-H]\d{5}").unwrap();
        assert!(retail.matches("PCSE00001"));
        assert!(retail.matches("pcsb00245"));
        assert!(!retail.matches("PCSI00001"));
        assert!(!retail.matches("PCSE0001"));
        let card = IdPattern::new(r"V[CL](JS|JM|AS)\d{5}").unwrap();
        assert!(card.matches("VCJS10001"));
        assert!(card.matches("VLAS20002"));
        assert!(!card.matches("VCXS10001"));
        assert!(IdPattern::new("PCS.*").is_err());
        assert!(IdPattern::new("PCS[A").is_err());
    }
}
