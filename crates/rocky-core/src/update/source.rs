//! Which addresses the updater may talk to: GitHub over https, and nothing else.
//!
//! Redirects are followed by hand (`crates/rocky-pet/src/update/fetch.rs`), so every single
//! hop goes through [`Source::allows`]; the HTTP stack is told never to follow one itself.

use std::fmt;

/// The repository releases come from.
pub const REPO: &str = "AnujCtrl/rocky-pet";
/// Releases asked for at once, newest first. Prereleases count, so leave room for a few.
const PER_PAGE: u32 = 30;

/// An absolute http(s) URL, split the way WinHTTP wants it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Url {
    pub https: bool,
    /// Lowercase, without the port.
    pub host: String,
    pub port: u16,
    /// Path and query, starting with `/`.
    pub path: String,
}

impl Url {
    /// Parse `http(s)://host[:port][/path][?query]`.
    ///
    /// Anything unusual is refused rather than interpreted: user info, backslashes, spaces,
    /// control characters, non-ASCII, IPv6 literals and fragments.
    pub fn parse(text: &str) -> Option<Self> {
        if !text.bytes().all(|b| b.is_ascii_graphic()) || text.contains(['\\', '#']) {
            return None;
        }
        let (https, rest) = match text.strip_prefix("https://") {
            Some(rest) => (true, rest),
            None => (false, text.strip_prefix("http://")?),
        };
        let end = rest.find(['/', '?']).unwrap_or(rest.len());
        let (authority, tail) = rest.split_at(end);
        let (host, port) = match authority.split_once(':') {
            Some((host, port)) => (host, port.parse().ok()?),
            None => (authority, if https { 443 } else { 80 }),
        };
        let host_ok = !host.is_empty()
            && host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-');
        if !host_ok {
            return None;
        }
        let path = if tail.starts_with('/') {
            tail.to_owned()
        } else {
            format!("/{tail}")
        };
        Some(Self {
            https,
            host: host.to_ascii_lowercase(),
            port,
            path,
        })
    }
}

impl fmt::Display for Url {
    /// Without the query: GitHub's redirects carry signed tokens there, and this text ends
    /// up in `update.log`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let scheme = if self.https { "https" } else { "http" };
        let path = self.path.split('?').next().unwrap_or_default();
        write!(f, "{scheme}://{}:{}{path}", self.host, self.port)
    }
}

/// Where releases come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    GitHub,
    /// A stand-in for GitHub on this very machine, for end-to-end tests. Only a build
    /// compiled for testing has one (`crates/rocky-pet/build.rs`), and since it is nothing
    /// but a port number it can never name another host.
    Loopback(u16),
}

impl Source {
    /// The release list (`/releases/latest` would skip every prerelease).
    pub fn releases_url(self) -> Url {
        let path = format!("/repos/{REPO}/releases?per_page={PER_PAGE}");
        self.url("api.github.com", path)
    }

    /// A release asset. Built from the tag instead of taken from the API's answer, so that
    /// answer cannot send the updater anywhere else. `tag` comes from a parsed `Version`.
    pub fn asset_url(self, tag: &str, name: &str) -> Url {
        let path = format!("/{REPO}/releases/download/{tag}/{name}");
        self.url("github.com", path)
    }

    /// The page a human downloads `tag` from; always the real one.
    pub fn release_page(tag: &str) -> String {
        format!("https://github.com/{REPO}/releases/tag/{tag}")
    }

    fn url(self, host: &str, path: String) -> Url {
        match self {
            Source::GitHub => Url {
                https: true,
                host: host.to_owned(),
                port: 443,
                path,
            },
            Source::Loopback(port) => Url {
                https: false,
                host: "127.0.0.1".to_owned(),
                port,
                path,
            },
        }
    }

    /// May the updater fetch `url`? Asked for the first address and every redirect.
    pub fn allows(self, url: &Url) -> bool {
        match self {
            // Release assets redirect to release-assets.githubusercontent.com (before 2025:
            // objects.githubusercontent.com). GitHub may move them again; a copy that only
            // knew today's host could then never update itself out of it.
            Source::GitHub => {
                url.https
                    && url.port == 443
                    && (url.host == "api.github.com"
                        || url.host == "github.com"
                        || url.host.ends_with(".githubusercontent.com"))
            }
            Source::Loopback(port) => !url.https && url.port == port && url.host == "127.0.0.1",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(s: &str) -> Url {
        Url::parse(s).unwrap_or_else(|| panic!("{s} does not parse"))
    }

    #[test]
    fn urls_split_into_their_parts() {
        let u = url("https://GitHub.com/a/b?c=d");
        assert_eq!(
            (u.https, u.host.as_str(), u.port, u.path.as_str()),
            (true, "github.com", 443, "/a/b?c=d")
        );
        assert_eq!(url("http://127.0.0.1:8099/x").port, 8099);
        assert_eq!(url("https://github.com").path, "/");
        assert_eq!(url("https://github.com?x=1").path, "/?x=1");
    }

    #[test]
    fn odd_urls_are_refused() {
        for s in [
            "",
            "github.com/a",
            "ftp://github.com/a",
            "HTTPS://github.com/a",
            "//github.com/a",
            "/relative",
            "https://",
            "https:///a",
            "https://github.com@evil.example/a",
            "https://user:pass@github.com/a",
            "https://github.com:99999/a",
            "https://github.com:/a",
            "https://github.com\\@evil.example/a",
            "https://[::1]/a",
            "https://github.com/a b",
            "https://github.com/a\r\nHost: evil.example",
            "https://github.com/#frag",
            "https://gith\u{fc}b.com/a",
        ] {
            assert_eq!(Url::parse(s), None, "{s:?}");
        }
    }

    #[test]
    fn printing_hides_the_query() {
        let signed = url("https://release-assets.githubusercontent.com/a/b?sig=secret&jwt=x");
        let shown = signed.to_string();
        assert_eq!(
            shown,
            "https://release-assets.githubusercontent.com:443/a/b"
        );
    }

    #[test]
    fn github_means_https_on_github_hosts_only() {
        let gh = Source::GitHub;
        assert!(gh.allows(&gh.releases_url()));
        assert!(gh.allows(&gh.asset_url("v0.1.0-rc.1", "RockyPet.exe")));
        for ok in [
            "https://release-assets.githubusercontent.com/github-production-release-asset/1?sp=r",
            "https://objects.githubusercontent.com/x",
            "https://api.github.com/repositories/1211517210/releases",
        ] {
            assert!(gh.allows(&url(ok)), "{ok}");
        }
        for bad in [
            "http://github.com/AnujCtrl/rocky-pet/releases",
            "http://api.github.com/repos",
            "https://github.com:8443/x",
            "http://github.com:443/x",
            "https://evilgithub.com/x",
            "https://github.com.evil.example/x",
            "https://githubusercontent.com/x",
            "https://evilgithubusercontent.com/x",
            "https://gist.github.com/x",
            "https://anujctrl.github.io/x",
            "https://127.0.0.1/x",
            "http://127.0.0.1:8099/x",
            "http://localhost/x",
        ] {
            assert!(!gh.allows(&url(bad)), "{bad}");
        }
    }

    #[test]
    fn urls_point_at_the_repository() {
        let gh = Source::GitHub;
        assert_eq!(
            gh.releases_url(),
            url("https://api.github.com/repos/AnujCtrl/rocky-pet/releases?per_page=30")
        );
        assert_eq!(
            gh.asset_url("v0.1.0-rc.1", "RockyPet.exe.sha256"),
            url(
                "https://github.com/AnujCtrl/rocky-pet/releases/download/v0.1.0-rc.1/RockyPet.exe.sha256"
            )
        );
        assert_eq!(
            Source::release_page("v0.2.0"),
            "https://github.com/AnujCtrl/rocky-pet/releases/tag/v0.2.0"
        );
    }

    #[test]
    fn the_test_source_reaches_one_local_port_and_nothing_else() {
        let test = Source::Loopback(8099);
        assert_eq!(
            test.releases_url().to_string(),
            "http://127.0.0.1:8099/repos/AnujCtrl/rocky-pet/releases"
        );
        assert!(test.allows(&test.releases_url()));
        assert!(test.allows(&test.asset_url("v1.0.0", "RockyPet.exe")));
        for bad in [
            "http://127.0.0.1:8100/x",
            "http://localhost:8099/x",
            "http://evil.example:8099/x",
            "https://127.0.0.1:8099/x",
            "https://github.com/x",
        ] {
            assert!(!test.allows(&url(bad)), "{bad}");
        }
    }
}
