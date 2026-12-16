//! Reading what GitHub answers: the release list of the REST API and `sha256sum` files.
//! Both are untrusted input: whatever is not exactly as expected is skipped.

use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::version::Version;

/// The release asset that replaces the running exe.
pub const EXE_ASSET: &str = "RockyPet.exe";
/// Its published checksum (`sha256sum` format).
pub const SUM_ASSET: &str = "RockyPet.exe.sha256";
/// No RockyPet.exe will ever be this big (it is about 2 MB); more is not one.
pub const MAX_EXE_BYTES: u64 = 64 * 1024 * 1024;

/// A SHA-256 digest; as text, 64 lowercase hex digits.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Digest(pub [u8; 32]);

impl Digest {
    /// Parse 64 hex digits, either case.
    pub fn parse(hex: &str) -> Option<Self> {
        let hex = hex.as_bytes();
        if hex.len() != 64 {
            return None;
        }
        let mut out = [0; 32];
        for (byte, pair) in out.iter_mut().zip(hex.as_chunks::<2>().0) {
            let nibble = |c: u8| char::from(c).to_digit(16);
            *byte = (nibble(pair[0])? * 16 + nibble(pair[1])?) as u8;
        }
        Some(Self(out))
    }
}

impl fmt::Display for Digest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|b| write!(f, "{b:02x}"))
    }
}

impl fmt::Debug for Digest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl TryFrom<String> for Digest {
    type Error = &'static str;

    fn try_from(s: String) -> Result<Self, Self::Error> {
        Self::parse(&s).ok_or("not a SHA-256 digest")
    }
}

impl From<Digest> for String {
    fn from(d: Digest) -> String {
        d.to_string()
    }
}

/// The digest `sha256sum` wrote for the file `name`: lines of `<hex>  <name>` (or
/// `<hex> *<name>` in binary mode). `None` when the file is not listed, or listed twice
/// with different digests.
pub fn parse_checksum_file(text: &str, name: &str) -> Option<Digest> {
    let mut found = None;
    for line in text.trim_start_matches('\u{feff}').lines() {
        let Some((hex, file)) = line.split_once(' ') else {
            continue;
        };
        let file = file.trim_end();
        let Some(file) = file.strip_prefix(' ').or_else(|| file.strip_prefix('*')) else {
            continue;
        };
        if file != name {
            continue;
        }
        let digest = Digest::parse(hex)?;
        if found.is_some_and(|d| d != digest) {
            return None;
        }
        found = Some(digest);
    }
    found
}

/// A release worth updating to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    /// The size of `RockyPet.exe` in bytes.
    pub exe_size: u64,
    /// GitHub's own SHA-256 of `RockyPet.exe`, when the API reports one. A second opinion
    /// next to the published `.sha256` file; the two must agree.
    pub exe_digest: Option<Digest>,
}

/// The newest release in the API's release list that a Rocky of version `me` wants (see
/// [`Version::wants`]) and that is also newer than `above`: one he already has waiting, or
/// one that did not work here. `Ok(None)` when there is none.
///
/// Drafts, tags that are not versions and releases without both files are skipped. The last
/// one matters: GitHub shows a release before all its assets are uploaded.
pub fn pick_release(
    json: &str,
    me: &Version,
    above: Option<&Version>,
) -> Result<Option<Release>, String> {
    let list: Value = serde_json::from_str(json).map_err(|e| format!("release list: {e}"))?;
    let list = list.as_array().ok_or("the release list is not a list")?;
    Ok(list
        .iter()
        .filter_map(read_release)
        .filter(|(r, flagged)| {
            // A release can be marked as a prerelease without saying so in its tag.
            me.wants(&r.version)
                && (me.is_prerelease() || !flagged)
                && above.is_none_or(|a| r.version > *a)
        })
        .map(|(r, _)| r)
        .max_by(|a, b| a.version.cmp(&b.version)))
}

/// Is `version` (still) in the API's release list? One that is not was withdrawn.
pub fn is_listed(json: &str, version: &Version) -> bool {
    let list: Value = serde_json::from_str(json).unwrap_or_default();
    list.as_array().is_some_and(|l| {
        l.iter()
            .filter_map(read_release)
            .any(|(r, _)| r.version == *version)
    })
}

/// One entry of the list, and whether GitHub marks it as a prerelease.
fn read_release(v: &Value) -> Option<(Release, bool)> {
    let flag = |key: &str| v.get(key).and_then(Value::as_bool);
    if flag("draft")? {
        return None;
    }
    let version = Version::from_tag(v.get("tag_name")?.as_str()?)?;
    let assets = v.get("assets")?.as_array()?;
    let asset = |name: &str| {
        assets.iter().find(|a| {
            let text = |key: &str| a.get(key).and_then(Value::as_str);
            text("name") == Some(name) && text("state") == Some("uploaded")
        })
    };
    asset(SUM_ASSET)?;
    let exe = asset(EXE_ASSET)?;
    let exe_size = exe.get("size")?.as_u64()?;
    if exe_size == 0 || exe_size > MAX_EXE_BYTES {
        return None;
    }
    let exe_digest = exe
        .get("digest")
        .and_then(Value::as_str)
        .and_then(|d| Digest::parse(d.strip_prefix("sha256:")?));
    Some((
        Release {
            version,
            exe_size,
            exe_digest,
        },
        flag("prerelease")?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The real answer of `GET /repos/AnujCtrl/rocky-pet/releases` on 2026-12-15 (account
    /// details removed).
    const LIVE: &str = include_str!("../../tests/fixtures/github_releases_live.json");
    const LIVE_SHA: &str = "9cc5dad8b9f5f6a3c62bd155a3999417f4b9f835f44693401657c826eb092619";

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap()
    }

    /// `(tag, prerelease, draft, complete)` entries as API JSON.
    fn list(entries: &[(&str, bool, bool, bool)]) -> String {
        let items: Vec<String> = entries
            .iter()
            .map(|(tag, pre, draft, complete)| {
                let state = if *complete { "uploaded" } else { "starter" };
                format!(
                    r#"{{"tag_name":"{tag}","prerelease":{pre},"draft":{draft},"assets":[
                        {{"name":"RockyPet-Setup.exe","state":"uploaded","size":5}},
                        {{"name":"RockyPet.exe","state":"{state}","size":7}},
                        {{"name":"RockyPet.exe.sha256","state":"uploaded","size":79}}]}}"#
                )
            })
            .collect();
        format!("[{}]", items.join(","))
    }

    fn picked(json: &str, me: &str, above: Option<&str>) -> Option<String> {
        pick_release(json, &v(me), above.map(v).as_ref())
            .unwrap()
            .map(|r| r.version.to_string())
    }

    #[test]
    fn the_live_release_list() {
        let newer = pick_release(LIVE, &v("0.1.0-rc.0"), None).unwrap().unwrap();
        assert_eq!(newer.version, v("0.1.0-rc.1"));
        assert_eq!(newer.exe_size, 1_957_888);
        assert_eq!(newer.exe_digest, Digest::parse(LIVE_SHA));
        assert_eq!(picked(LIVE, "0.1.0-rc.1", None), None, "already there");
        assert_eq!(picked(LIVE, "0.0.9", None), None, "stable: no previews");
        assert_eq!(picked(LIVE, "0.1.0", None), None);
    }

    #[test]
    fn withdrawn_releases_are_noticed() {
        assert!(is_listed(LIVE, &v("0.1.0-rc.1")));
        assert!(!is_listed(LIVE, &v("0.1.0")));
        let json = list(&[
            ("v0.2.0", false, true, true),
            ("v0.3.0", false, false, false),
        ]);
        assert!(!is_listed(&json, &v("0.2.0")), "a draft again");
        assert!(!is_listed(&json, &v("0.3.0")), "its exe is gone");
        assert!(!is_listed("{}", &v("0.3.0")) && !is_listed("", &v("0.3.0")));
    }

    #[test]
    fn stable_builds_take_stable_releases_only() {
        let json = list(&[
            ("v0.4.0-rc.1", true, false, true),
            ("v0.2.0", false, false, true),
            ("v0.3.0", false, false, true),
            ("v0.1.0", false, false, true),
        ]);
        assert_eq!(picked(&json, "0.1.0", None).as_deref(), Some("0.3.0"));
        assert_eq!(picked(&json, "0.3.0", None), None);
        // Ahead of everything published: never backwards.
        assert_eq!(picked(&json, "0.5.0", None), None);
    }

    #[test]
    fn prerelease_builds_take_both() {
        let json = list(&[
            ("v0.2.0-rc.9", true, false, true),
            ("v0.2.0-rc.10", true, false, true),
            ("v0.1.0", false, false, true),
        ]);
        assert_eq!(
            picked(&json, "0.1.0-rc.1", None).as_deref(),
            Some("0.2.0-rc.10")
        );
        let json = list(&[
            ("v0.2.0-rc.9", true, false, true),
            ("v0.2.0", false, false, true),
        ]);
        assert_eq!(
            picked(&json, "0.2.0-rc.9", None).as_deref(),
            Some("0.2.0"),
            "the stable release of one's own prerelease"
        );
    }

    #[test]
    fn a_release_marked_prerelease_is_one_whatever_its_tag_says() {
        let json = list(&[("v0.2.0", true, false, true)]);
        assert_eq!(picked(&json, "0.1.0", None), None);
        assert_eq!(picked(&json, "0.1.0-rc.1", None).as_deref(), Some("0.2.0"));
    }

    #[test]
    fn drafts_odd_tags_and_unfinished_uploads_are_skipped() {
        let json = list(&[
            ("v9.0.0", false, true, true),
            ("nightly", false, false, true),
            ("v8.0", false, false, true),
            ("v7.0.0", false, false, false),
            ("v0.2.0", false, false, true),
        ]);
        assert_eq!(picked(&json, "0.1.0", None).as_deref(), Some("0.2.0"));
    }

    #[test]
    fn nothing_at_or_below_the_bar() {
        let json = list(&[
            ("v0.2.0", false, false, true),
            ("v0.3.0", false, false, true),
        ]);
        assert_eq!(picked(&json, "0.1.0", Some("0.3.0")), None);
        assert_eq!(
            picked(&json, "0.1.0", Some("0.2.0")).as_deref(),
            Some("0.3.0")
        );
    }

    #[test]
    fn broken_answers() {
        for bad in [
            "",
            "<html>",
            r#"{"message":"API rate limit exceeded"}"#,
            "7",
        ] {
            assert!(pick_release(bad, &v("0.1.0"), None).is_err(), "{bad:?}");
        }
        assert_eq!(picked("[]", "0.1.0", None), None);
        // One broken entry does not hide the others.
        let good = list(&[("v0.2.0", false, false, true)]);
        let json = format!("[null, 3, {{\"tag_name\": 5}}, {}", &good[1..]);
        assert_eq!(picked(&json, "0.1.0", None).as_deref(), Some("0.2.0"));
        // An absurd size is not a RockyPet.exe.
        let huge = good.replace("\"size\":7", "\"size\":99999999999");
        assert_eq!(picked(&huge, "0.1.0", None), None);
    }

    #[test]
    fn digests() {
        let d = Digest::parse(LIVE_SHA).unwrap();
        assert_eq!(d.to_string(), LIVE_SHA);
        assert_eq!(Digest::parse(&LIVE_SHA.to_uppercase()), Some(d));
        assert_eq!(Digest::parse(&LIVE_SHA[1..]), None);
        assert_eq!(Digest::parse(&format!("{LIVE_SHA}0")), None);
        assert_eq!(Digest::parse(&LIVE_SHA.replace('9', "g")), None);
        assert_eq!(
            Digest::parse(&"\u{e9}".repeat(32)),
            None,
            "64 bytes, no hex"
        );
        let json = serde_json::to_string(&d).unwrap();
        assert_eq!(serde_json::from_str::<Digest>(&json).unwrap(), d);
    }

    #[test]
    fn checksum_files() {
        let d = Digest::parse(LIVE_SHA);
        // Exactly the bytes of the live v0.1.0-rc.1 asset.
        let live = format!("{LIVE_SHA}  RockyPet.exe\n");
        assert_eq!(live.len(), 79);
        assert_eq!(parse_checksum_file(&live, EXE_ASSET), d);
        for same in [
            format!("{LIVE_SHA} *RockyPet.exe"),
            format!("{LIVE_SHA}  RockyPet.exe\r\n"),
            format!("\u{feff}{}  RockyPet.exe\n", LIVE_SHA.to_uppercase()),
            format!("{}  RockyPet-Setup.exe\n{live}", "0".repeat(64)),
            format!("{live}{live}"),
        ] {
            assert_eq!(parse_checksum_file(&same, EXE_ASSET), d, "{same:?}");
        }
        for bad in [
            String::new(),
            LIVE_SHA.to_owned(),
            format!("{LIVE_SHA}  RockyPet-Setup.exe\n"),
            format!("{LIVE_SHA}  dist/RockyPet.exe\n"),
            format!("{}  RockyPet.exe\n", &LIVE_SHA[..63]),
            format!("{live}{}  RockyPet.exe\n", "0".repeat(64)),
            "<html>Not Found</html>".to_owned(),
        ] {
            assert_eq!(parse_checksum_file(&bad, EXE_ASSET), None, "{bad:?}");
        }
    }
}
