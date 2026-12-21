//! Which Tailvita MCP release to install, and whether the download is it, as
//! `tailnet/API.md` in tailvita-mcp describes under "Versions".

use serde_json::Value;

use super::https::{Fetch, FetchError, get_bytes};

/// The API version this VitDirStat knows.
pub const API_VERSION: u32 = 2;
const INFO_FILE: &str = "tailvita-mcp-api2.json";
const VPK_FILE: &str = "tailvita-mcp.vpk";
/// The release list's repo. A test build sets another one with
/// `VITDIRSTAT_TAILNET_REPO`.
const REPO: &str = match option_env!("VITDIRSTAT_TAILNET_REPO") {
    Some(repo) => repo,
    None => "liambsulliva/tailvita-mcp",
};
const PER_PAGE: usize = 30;
/// A list that never ends would otherwise be read for ever.
const MAX_PAGES: usize = 20;
const MAX_LIST: u64 = 8 << 20;
const MAX_INFO: u64 = 64 << 10;
/// Far above the real 2.3 MB, and small enough for any card.
const MAX_VPK: u64 = 64 << 20;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(Vec<u64>);

impl Version {
    /// `1.10.0`; anything that isn't numbers between dots is no version.
    pub fn parse(s: &str) -> Option<Version> {
        s.split('.').map(|p| p.parse().ok().filter(|_| p.bytes().all(|b| b.is_ascii_digit()))).collect::<Option<Vec<u64>>>().map(Version)
    }
}

/// Whether `new` is above `old`. An installed version that can't be read
/// counts as older.
pub fn is_newer(new: &str, old: &str) -> bool {
    match (Version::parse(new), Version::parse(old)) {
        (Some(new), Some(old)) => new > old,
        (Some(_), None) => true,
        _ => false,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub url: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReleaseError {
    Fetch(FetchError),
    /// No published release has this API version.
    None,
    /// The release's own file doesn't add up.
    Invalid,
}

impl From<FetchError> for ReleaseError {
    fn from(e: FetchError) -> ReleaseError {
        ReleaseError::Fetch(e)
    }
}

/// The tag of the highest published version in one page that has both files.
fn best_tag(page: &[Value]) -> Option<(Version, String)> {
    page.iter()
        .filter(|r| r["draft"] == false && r["prerelease"] == false)
        .filter(|r| {
            let has = |name: &str| r["assets"].as_array().is_some_and(|a| a.iter().any(|f| f["name"] == name));
            has(INFO_FILE) && has(VPK_FILE)
        })
        .filter_map(|r| {
            let tag = r["tag_name"].as_str()?;
            Some((Version::parse(tag.strip_prefix('v')?)?, tag.to_string()))
        })
        .max()
}

/// The newest published release this VitDirStat can use.
pub fn newest(fetch: &dyn Fetch) -> Result<Release, ReleaseError> {
    let mut best: Option<(Version, String)> = None;
    for page in 1..=MAX_PAGES {
        let url = format!("https://api.github.com/repos/{REPO}/releases?per_page={PER_PAGE}&page={page}");
        let list = get_bytes(fetch, &url, MAX_LIST)?;
        let Ok(Value::Array(list)) = serde_json::from_slice(&list) else { return Err(ReleaseError::Invalid) };
        if list.is_empty() {
            break;
        }
        best = best.max(best_tag(&list));
    }
    let (_, tag) = best.ok_or(ReleaseError::None)?;
    let at = |file: &str| format!("https://github.com/{REPO}/releases/download/{tag}/{file}");
    let info: Value = serde_json::from_slice(&get_bytes(fetch, &at(INFO_FILE), MAX_INFO)?).map_err(|_| ReleaseError::Invalid)?;
    parse_info(&info, &tag).map(|(size, sha256, file)| Release { version: tag[1..].to_string(), url: at(&file), size, sha256 }).ok_or(ReleaseError::Invalid)
}

fn parse_info(info: &Value, tag: &str) -> Option<(u64, String, String)> {
    let sha = info["sha256"].as_str()?.to_ascii_lowercase();
    let file = info["file"].as_str()?;
    let size = info["size"].as_u64()?;
    let is_right = info["version"].as_str()? == &tag[1..]
        && info["api"].as_u64()? == API_VERSION as u64
        && sha.len() == 64
        && sha.bytes().all(|b| b.is_ascii_hexdigit())
        && file == VPK_FILE
        && (1..=MAX_VPK).contains(&size);
    is_right.then(|| (size, sha, file.to_string()))
}

/// The first version whose VitaCompanion installer keeps the original backups.
const FIRST_SAFE_INSTALLER: &str = "1.0.1";

/// Whether `version` may install VitaCompanion.
pub fn can_install_companion(version: &str) -> bool {
    Version::parse(version).is_some() && !is_newer(FIRST_SAFE_INSTALLER, version)
}

/// Tailvita MCP as installed on this Vita.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Installed {
    /// A build from before 1.0.0, which has no `release.json`.
    Early,
    Release { version: String, api: u32 },
}

impl Installed {
    /// From `release.json`, or `None` in place of its text when the app
    /// folder has no such file.
    pub fn read(release_json: Option<&str>) -> Installed {
        let parsed = release_json.and_then(|t| serde_json::from_str::<Value>(t).ok()).and_then(|v| {
            Some(Installed::Release { version: v["version"].as_str()?.to_string(), api: v["api"].as_u64()?.try_into().ok()? })
        });
        parsed.unwrap_or(Installed::Early)
    }

    pub fn version(&self) -> Option<&str> {
        match self {
            Installed::Early => None,
            Installed::Release { version, .. } => Some(version),
        }
    }

    /// VitDirStat is the one that needs the update.
    pub fn is_too_new(&self) -> bool {
        matches!(self, Installed::Release { api, .. } if *api > API_VERSION)
    }

    /// It can't do what this VitDirStat asks of it.
    pub fn is_too_old(&self) -> bool {
        match self {
            Installed::Early => true,
            Installed::Release { api, .. } => *api < API_VERSION,
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::HashMap;

    /// GitHub as a map from URL to body.
    #[derive(Default)]
    pub struct Fake {
        pub pages: HashMap<String, Vec<u8>>,
        pub asked: RefCell<Vec<String>>,
        pub error: Option<FetchError>,
    }

    impl Fetch for Fake {
        fn get(&self, url: &str, max: u64, sink: &mut dyn FnMut(&[u8]) -> Result<(), FetchError>) -> Result<(), FetchError> {
            self.asked.borrow_mut().push(url.to_string());
            if let Some(e) = self.error {
                return Err(e);
            }
            let body = self.pages.get(url).ok_or(FetchError::NoAnswer)?;
            if body.len() as u64 > max {
                return Err(FetchError::TooBig);
            }
            body.chunks(1000).try_for_each(sink)
        }
    }

    pub fn entry(tag: &str, api: u32, draft: bool, prerelease: bool) -> Value {
        serde_json::json!({
            "tag_name": tag, "draft": draft, "prerelease": prerelease,
            "assets": [{"name": "tailvita-mcp.vpk"}, {"name": format!("tailvita-mcp-api{api}.json")}],
        })
    }

    impl Fake {
        pub fn with(pages: &[Vec<Value>]) -> Fake {
            let mut fake = Fake::default();
            for (i, page) in pages.iter().chain([&Vec::new()]).enumerate() {
                let url = format!("https://api.github.com/repos/{REPO}/releases?per_page=30&page={}", i + 1);
                fake.pages.insert(url, serde_json::to_vec(page).unwrap());
            }
            fake
        }

        pub fn publish(&mut self, tag: &str, vpk: &[u8]) {
            let sha: String = ring::digest::digest(&ring::digest::SHA256, vpk).as_ref().iter().map(|b| format!("{b:02x}")).collect();
            let info = serde_json::json!({"version": &tag[1..], "api": 2, "file": "tailvita-mcp.vpk", "size": vpk.len(), "sha256": sha});
            let at = format!("https://github.com/{REPO}/releases/download/{tag}");
            self.pages.insert(format!("{at}/tailvita-mcp-api2.json"), info.to_string().into_bytes());
            self.pages.insert(format!("{at}/tailvita-mcp.vpk"), vpk.to_vec());
        }
    }

    #[test]
    fn takes_the_highest_usable_release_whatever_the_order() {
        // test 43 in tailvita-mcp's TESTS.md, newest first as GitHub lists them
        let mut fake = Fake::with(&[vec![
            entry("v1.12.0", 2, true, false),
            entry("v1.11.0", 2, false, true),
            entry("v1.10.0", 2, false, false),
            entry("v2.0.0", 3, false, false),
            entry("v1.9.0", 2, false, false),
        ]]);
        fake.publish("v1.10.0", b"vpk");
        let r = newest(&fake).unwrap();
        assert_eq!((r.version.as_str(), r.size), ("1.10.0", 3));
        assert!(r.url.ends_with("/releases/download/v1.10.0/tailvita-mcp.vpk"));
    }

    #[test]
    fn looks_past_pages_of_releases_it_cant_use() {
        let newer: Vec<Value> = (0..30).map(|i| entry(&format!("v2.{i}.0"), 3, false, false)).collect();
        let mut fake = Fake::with(&[newer.clone(), vec![entry("v1.0.0", 2, false, false)]]);
        fake.publish("v1.0.0", b"vpk");
        assert_eq!(newest(&fake).unwrap().version, "1.0.0");
        assert_eq!(newest(&Fake::with(&[newer])), Err(ReleaseError::None));
        assert_eq!(newest(&Fake::with(&[])), Err(ReleaseError::None));
    }

    #[test]
    fn a_release_whose_file_doesnt_match_its_tag_is_refused() {
        let base = serde_json::json!({"version": "1.0.0", "api": 2, "file": "tailvita-mcp.vpk", "size": 3, "sha256": "a".repeat(64)});
        assert!(parse_info(&base, "v1.0.0").is_some());
        assert!(parse_info(&base, "v1.0.1").is_none());
        for (key, bad) in [
            ("api", serde_json::json!(3)),
            ("file", "../x.vpk".into()),
            ("size", 0.into()),
            ("size", (1u64 << 40).into()),
            ("sha256", "zz".into()),
        ] {
            let mut info = base.clone();
            info[key] = bad;
            assert!(parse_info(&info, "v1.0.0").is_none(), "{key}");
        }
    }

    #[test]
    fn a_list_that_doesnt_come_is_an_error() {
        let fake = Fake { error: Some(FetchError::Clock), ..Fake::default() };
        assert_eq!(newest(&fake), Err(ReleaseError::Fetch(FetchError::Clock)));
    }

    #[test]
    fn only_1_0_1_and_up_may_install_vitacompanion() {
        assert!(["1.0.1", "1.0.10", "1.10.0", "2.0.0"].iter().all(|v| can_install_companion(v)));
        assert!(!["1.0.0", "0.9.9", "garbage", ""].iter().any(|v| can_install_companion(v)));
    }

    #[test]
    fn versions_compare_as_numbers() {
        assert!(is_newer("1.10.0", "1.9.0") && is_newer("1.0.1", "1.0.0") && is_newer("1.0.0", "garbage"));
        assert!(!is_newer("1.0.0", "1.0.0") && !is_newer("1.0.0", "2.0.0") && !is_newer("x", "1.0.0"));
        assert!(Version::parse("1.0.0-beta").is_none() && Version::parse("+1.0").is_none() && Version::parse("").is_none());
    }

    #[test]
    fn installed_builds() {
        let new = Installed::read(Some(r#"{"version":"1.0.0","api":2}"#));
        assert_eq!(new.version(), Some("1.0.0"));
        assert!(!new.is_too_new() && !new.is_too_old());
        assert!(Installed::read(Some(r#"{"version":"2.0.0","api":3}"#)).is_too_new());
        for early in [None, Some(""), Some("{}")] {
            assert_eq!(Installed::read(early), Installed::Early);
        }
        assert!(Installed::Early.is_too_old());
    }

    /// Downloads the published Tailvita MCP from GitHub, so it runs only by name.
    #[test]
    #[ignore]
    fn the_published_release_matches_its_size_and_hash() {
        let github = super::super::https::Github::new();
        let release = newest(&github).unwrap();
        let vpk = get_bytes(&github, &release.url, MAX_VPK).unwrap();
        let sha: String = ring::digest::digest(&ring::digest::SHA256, &vpk).as_ref().iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!((vpk.len() as u64, sha), (release.size, release.sha256));
    }
}
