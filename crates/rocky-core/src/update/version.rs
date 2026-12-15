//! Release versions, `MAJOR.MINOR.PATCH[-PRERELEASE]`, ordered by the semver 2.0 rules.
//!
//! A release is named by its tag (`v0.1.0-rc.2`), not by the crate version: both
//! `v0.1.0-rc.1` and `v0.1.0` are built from crate version `0.1.0`.

use std::cmp::Ordering;
use std::fmt;

use serde::{Deserialize, Serialize};

/// One dot-separated part of a prerelease. The variant order is semver's: numbers sort
/// below words.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Ident {
    Number(u64),
    Word(String),
}

/// A parsed release version.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Version {
    core: [u64; 3],
    /// Empty for a stable release.
    pre: Vec<Ident>,
}

impl Version {
    /// Parse `1.2.3` or `1.2.3-rc.1`.
    ///
    /// Strict on purpose: whatever does not parse is not a release Rocky can compare, and is
    /// skipped. That includes build metadata (`1.2.3+abc`), which semver leaves unordered:
    /// two releases that differ only there could never replace each other.
    pub fn parse(text: &str) -> Option<Self> {
        let (core, pre) = match text.split_once('-') {
            Some((core, pre)) => (core, Some(pre)),
            None => (text, None),
        };
        let mut numbers = core.split('.').map(number);
        let core = [numbers.next()??, numbers.next()??, numbers.next()??];
        if numbers.next().is_some() {
            return None;
        }
        let pre = match pre {
            Some(pre) => pre.split('.').map(ident).collect::<Option<Vec<_>>>()?,
            None => Vec::new(),
        };
        Some(Self { core, pre })
    }

    /// Parse a release tag: `v` plus a version.
    pub fn from_tag(tag: &str) -> Option<Self> {
        Self::parse(tag.strip_prefix('v')?)
    }

    /// The tag this version is released under.
    pub fn tag(&self) -> String {
        format!("v{self}")
    }

    pub fn is_prerelease(&self) -> bool {
        !self.pre.is_empty()
    }

    /// Would a Rocky of this version update to `other`? Only ever forwards; a stable Rocky
    /// takes only stable releases, a prerelease Rocky takes both.
    pub fn wants(&self, other: &Version) -> bool {
        other > self && (self.is_prerelease() || !other.is_prerelease())
    }
}

/// A numeric identifier: digits without a leading zero.
fn number(s: &str) -> Option<u64> {
    let digits = !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !digits || (s.len() > 1 && s.starts_with('0')) {
        return None;
    }
    s.parse().ok()
}

fn ident(s: &str) -> Option<Ident> {
    if s.bytes().all(|b| b.is_ascii_digit()) {
        return number(s).map(Ident::Number);
    }
    s.bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        .then(|| Ident::Word(s.to_owned()))
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        self.core
            .cmp(&other.core)
            // "1.0.0" comes after every "1.0.0-something".
            .then_with(|| self.pre.is_empty().cmp(&other.pre.is_empty()))
            .then_with(|| self.pre.cmp(&other.pre))
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [major, minor, patch] = self.core;
        write!(f, "{major}.{minor}.{patch}")?;
        for (i, part) in self.pre.iter().enumerate() {
            f.write_str(if i == 0 { "-" } else { "." })?;
            match part {
                Ident::Number(n) => write!(f, "{n}")?,
                Ident::Word(w) => f.write_str(w)?,
            }
        }
        Ok(())
    }
}

impl TryFrom<String> for Version {
    type Error = String;

    fn try_from(s: String) -> Result<Self, String> {
        Self::parse(&s).ok_or_else(|| format!("{s:?} is not a release version"))
    }
}

impl From<Version> for String {
    fn from(v: Version) -> String {
        v.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap_or_else(|| panic!("{s} does not parse"))
    }

    #[test]
    fn parses_and_prints_the_same_text() {
        for s in [
            "0.1.0",
            "10.20.30",
            "0.1.0-rc.1",
            "1.0.0-alpha",
            "1.0.0-x-y.7.z",
        ] {
            assert_eq!(v(s).to_string(), s);
            assert_eq!(Version::from_tag(&format!("v{s}")), Some(v(s)));
            assert_eq!(v(s).tag(), format!("v{s}"));
        }
    }

    #[test]
    fn rejects_what_is_not_a_release_version() {
        for s in [
            "",
            "1",
            "1.2",
            "1.2.3.4",
            "1.2.x",
            "01.2.3",
            "1.2.03",
            "1.2.3-",
            "1.2.3-rc..1",
            "1.2.3-rc.01",
            "1.2.3-rc_1",
            "1.2.3+build",
            "1.2.3-rc.1+build",
            " 1.2.3",
            "+1.2.3",
            "-1.2.3",
            "v1.2.3",
            "99999999999999999999.0.0",
        ] {
            assert_eq!(Version::parse(s), None, "{s:?}");
        }
        for tag in ["1.2.3", "V1.2.3", "vv1.2.3", "release-1.2.3", "v", ""] {
            assert_eq!(Version::from_tag(tag), None, "{tag:?}");
        }
    }

    #[test]
    fn orders_like_semver() {
        // The example chain from semver.org, plus the traps around it.
        let chain = [
            "0.1.0-rc.1",
            "0.1.0-rc.2",
            "0.1.0-rc.10",
            "0.1.0",
            "0.1.1-alpha.1",
            "0.1.1",
            "0.2.0",
            "0.10.0",
            "1.0.0-1",
            "1.0.0-alpha",
            "1.0.0-alpha.1",
            "1.0.0-alpha.beta",
            "1.0.0-beta",
            "1.0.0-beta.2",
            "1.0.0-beta.11",
            "1.0.0-rc.1",
            "1.0.0",
            "2.0.0",
        ];
        for (i, a) in chain.iter().enumerate() {
            for (j, b) in chain.iter().enumerate() {
                assert_eq!(v(a).cmp(&v(b)), i.cmp(&j), "{a} against {b}");
            }
        }
    }

    #[test]
    fn the_crate_version_trap() {
        // The exe used to call itself by its crate version. Compared like that, it is newer
        // than every prerelease of itself and never updates; by its tag it does.
        assert!(!v("0.1.0").wants(&v("0.1.0-rc.2")));
        assert!(v("0.1.0-rc.1").wants(&v("0.1.0-rc.2")));
    }

    #[test]
    fn channels() {
        let stable = v("0.2.0");
        assert!(stable.wants(&v("0.2.1")));
        assert!(stable.wants(&v("1.0.0")));
        assert!(!stable.wants(&v("0.3.0-rc.1")), "no previews for stable");
        assert!(!stable.wants(&v("0.2.0")));
        assert!(!stable.wants(&v("0.1.9")), "never backwards");

        let preview = v("0.2.0-rc.1");
        assert!(preview.wants(&v("0.2.0-rc.2")));
        assert!(preview.wants(&v("0.2.0")));
        assert!(preview.wants(&v("0.3.0-beta.1")));
        assert!(!preview.wants(&v("0.2.0-rc.1")));
        assert!(!preview.wants(&v("0.1.0")));
    }

    #[test]
    fn json_is_the_plain_text() {
        let json = serde_json::to_string(&v("0.1.0-rc.2")).unwrap();
        assert_eq!(json, "\"0.1.0-rc.2\"");
        assert_eq!(
            serde_json::from_str::<Version>(&json).unwrap(),
            v("0.1.0-rc.2")
        );
        assert!(serde_json::from_str::<Version>("\"soon\"").is_err());
    }
}
