//! Self-update, the half that is pure logic: what a release is called and which one is newer
//! ([`version`]), reading GitHub's answers ([`feed`]), which addresses may be asked
//! ([`source`]), when to ask ([`schedule`]) and how a swap survives a crash at any point
//! ([`journal`]).
//!
//! Nothing here touches the disk, the network or a clock. `crates/rocky-pet/src/update`
//! does the file work with it, `crates/rocky-pet/src/win/update.rs` adds Windows.

pub mod feed;
pub mod journal;
pub mod schedule;
pub mod source;
pub mod version;

pub use feed::{Digest, EXE_ASSET, Release, SUM_ASSET, parse_checksum_file, pick_release};
pub use journal::{Boot, Journal, Phase, Verdict, on_boot};
pub use schedule::UpdateState;
pub use source::{Source, Url};
pub use version::Version;

/// What the shell tells Rocky about updates (`Input::UpdateNews`). Background checks are
/// silent whatever happens, so there are only two reasons to send one: the human picked
/// "Check for updates" in the menu, or Rocky wakes up as a new version for the first time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateNews {
    /// The first wake-up on a new version. Sent once per version.
    Updated { version: String },
    /// Answer: this is the newest release.
    UpToDate { version: String },
    /// Answer: `version` is downloaded and verified, and comes with the next start.
    Ready { version: String },
    /// Answer: `version` exists, but Rocky may not write to his own folder.
    ByHand { version: String },
    /// Answer: GitHub could not be asked (offline, rate limit, ...).
    Unreachable,
    /// Answer: there is a new version, but it did not pass its checks and was thrown away.
    Rejected,
    /// Answer: an untagged developer build, which never replaces itself.
    HomeBuilt,
}
