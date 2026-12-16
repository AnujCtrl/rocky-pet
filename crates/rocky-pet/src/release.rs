//! Which release this exe is. `crates/rocky-pet/build.rs` decides at build time:
//!
//! * `ROCKYPET_RELEASE_TAG=v0.1.0-rc.2` (set by `installer/build.ps1` and `just win <tag>`)
//!   makes it the release `0.1.0-rc.2`.
//! * Without a tag it is a developer build, `0.1.0+dev`. It never asks GitHub anything and
//!   never replaces itself.
//!
//! The crate version alone will not do: `v0.1.0-rc.1` and `v0.1.0` are both built from
//! crate version `0.1.0`, so a Rocky that only knew that could never tell them apart.

use rocky_core::update::{Source, Version};

/// `0.1.0-rc.2` for a release, `0.1.0+dev` for anything else. Printed by `--version` (the
/// updater and `installer/build.ps1` rely on that exact line) and shown in the tray.
pub const VERSION: &str = env!("ROCKYPET_VERSION");

/// Set in builds made for the end-to-end test of the updater: they take releases from this
/// port of 127.0.0.1 instead of GitHub. A compile-time choice, so no setting, argument or
/// environment variable can redirect a shipped exe.
const TEST_PORT: Option<u16> = match option_env!("ROCKYPET_TEST_PORT") {
    Some(port) => match u16::from_str_radix(port, 10) {
        Ok(port) => Some(port),
        Err(_) => panic!("ROCKYPET_TEST_PORT is not a port number"),
    },
    None => None,
};

/// The version to compare releases with; `None` for a developer build (`+dev` does not parse
/// as a release version).
pub fn identity() -> Option<Version> {
    Version::parse(VERSION)
}

/// Where this build takes its updates from.
pub const fn source() -> Source {
    match TEST_PORT {
        Some(port) => Source::Loopback(port),
        None => Source::GitHub,
    }
}

/// What `--version` prints.
pub fn version_line(version: &str) -> String {
    format!("RockyPet {version}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_version_belongs_to_this_crate() {
        let crate_version = rocky_core::VERSION;
        match identity() {
            Some(v) => {
                assert_eq!(v.to_string(), VERSION);
                assert!(VERSION.starts_with(crate_version));
            }
            None => assert_eq!(VERSION, format!("{crate_version}+dev")),
        }
    }

    #[test]
    fn a_developer_build_is_no_release() {
        assert_eq!(Version::parse("0.1.0+dev"), None);
        assert_eq!(version_line("0.1.0-rc.2"), "RockyPet 0.1.0-rc.2");
    }
}
