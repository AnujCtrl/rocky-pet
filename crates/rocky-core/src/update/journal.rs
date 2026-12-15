//! The update journal: what happens to `RockyPet.exe` and how far it got, written next to
//! the exe before every step. [`on_boot`] reads it at each start and decides what to do, so
//! a crash or a power cut at any point is just another way to get there.
//!
//! # Who does what
//! A running exe cannot be overwritten. The usual way around that, renaming it aside and
//! moving the new one in, leaves a moment with nothing at the path that the shortcuts and
//! the Run entry point to. So the running Rocky copies himself to `old.exe`, starts that
//! copy as the **helper** and exits; the helper replaces the exe in one atomic rename. The
//! path always holds a complete exe, old or new.
//!
//! The helper is the old, proven version. It starts the new one, watches it, and puts itself
//! back if that one dies, which also covers a new exe that cannot run at all.
//!
//! ```text
//!            download verified          start, or "update now"
//!  (nothing) ----------------> Staged ------------------------> Swapping
//!      ^                         ^  |                               |
//!      |                         |  | exe cannot be replaced        | exe replaced
//!      |                         +--+-------------------------------+
//!      |    it runs                                                 v
//!      +------------------------------------------------------- Trial
//!      |                                                            | it died
//!      |    remembered as failed                                    v
//!      +------------------------- RolledBack <----------------- RollingBack
//! ```

use serde::{Deserialize, Serialize};

use super::feed::Digest;
use super::version::Version;

/// The journal format. A journal of another format is treated as none at all.
pub const SCHEMA: u32 = 1;
/// Starting the helper did not get anywhere this many times: give up.
pub const MAX_HANDOVERS: u32 = 3;
/// The new version was started this often and never proved that it runs: give up.
pub const MAX_STARTS: u32 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    /// `new.exe` is complete, verified, and waits for the next start.
    Staged,
    /// `old.exe` is a copy of the exe; the helper is about to replace the exe, or just did.
    Swapping,
    /// The exe is the new version and has not proven itself yet.
    Trial,
    /// The new version failed; the helper is putting `old.exe` back, or just did.
    RollingBack,
    /// The exe is the old version again.
    RolledBack,
}

/// `journal.json` in the update folder next to the exe.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Journal {
    pub schema: u32,
    pub phase: Phase,
    /// The version that is (or was) being replaced.
    pub from: Version,
    /// The version that comes in.
    pub to: Version,
    /// Checksums of both exes: they tell which one is at the path, whatever happened.
    pub new_sha256: Digest,
    pub old_sha256: Option<Digest>,
    /// The human asked for this one ("Check for updates"), so it is installed even with
    /// automatic updates off.
    #[serde(default)]
    pub requested: bool,
    /// Helpers started in this phase.
    #[serde(default)]
    pub handovers: u32,
    /// Starts of the new version without a sign of life.
    #[serde(default)]
    pub starts: u32,
    /// Command line for Rocky once the helper is done (`--autostart`).
    #[serde(default)]
    pub args: Vec<String>,
}

impl Journal {
    /// A freshly verified download.
    pub fn staged(from: Version, to: Version, new_sha256: Digest, requested: bool) -> Self {
        Self {
            schema: SCHEMA,
            phase: Phase::Staged,
            from,
            to,
            new_sha256,
            old_sha256: None,
            requested,
            handovers: 0,
            starts: 0,
            args: Vec::new(),
        }
    }

    /// Enter `phase`, with a fresh count of helpers.
    pub fn enter(&mut self, phase: Phase) {
        self.phase = phase;
        self.handovers = 0;
    }

    /// Strict, unlike the settings: a half-understood journal is worse than none.
    pub fn parse(json: &str) -> Option<Self> {
        let journal: Self = serde_json::from_str(json).ok()?;
        (journal.schema == SCHEMA).then_some(journal)
    }

    pub fn to_json_pretty(&self) -> String {
        crate::io::to_json_pretty(self)
    }
}

/// What a starting Rocky does about a pending update.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Boot {
    /// Start normally.
    Run,
    /// Start normally, and report success once everything works: this is the new version.
    Trial,
    /// Start the helper and exit; the helper starts Rocky again.
    HandOver,
    /// A helper is at work right now and will start Rocky: exit and stay out of its way.
    Yield,
}

/// [`on_boot`]'s answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Verdict {
    pub boot: Boot,
    /// This version did not work here: do not try it again.
    pub failed: Option<Version>,
    /// The journal is over and done with; it and its files can go.
    pub obsolete: bool,
}

impl Verdict {
    const fn boot(boot: Boot) -> Self {
        Self {
            boot,
            failed: None,
            obsolete: false,
        }
    }

    const fn obsolete(failed: Option<Version>) -> Self {
        Self {
            boot: Boot::Run,
            failed,
            obsolete: true,
        }
    }
}

/// The circumstances of a start.
#[derive(Clone, Copy, Debug)]
pub struct Circumstances {
    /// Automatic updates are on.
    pub auto: bool,
    /// A helper holds the update folder's lock.
    pub helper_active: bool,
    /// `--skip-update`: start whatever is there, install nothing.
    pub skip: bool,
}

/// Rocky of version `me` starts from the exe that `journal` is about. What now?
///
/// `me` decides which side of the swap the crash happened on: it is compiled into the exe
/// at the path, so unlike the journal it cannot be out of date.
pub fn on_boot(journal: &Journal, me: &Version, at: Circumstances) -> Verdict {
    let is_new = *me == journal.to;
    let is_old = *me == journal.from;
    let tired = journal.handovers >= MAX_HANDOVERS;
    let failed = || Some(journal.to.clone());
    // The new version runs with a helper at its side that can put the old one back. After a
    // crash there is none yet; and when none can be started, running beats not running.
    let watched = || {
        Verdict::boot(if at.helper_active || tired {
            Boot::Trial
        } else {
            Boot::HandOver
        })
    };
    match journal.phase {
        Phase::Staged | Phase::Swapping if !is_new && !me.wants(&journal.to) => {
            // Somebody installed another version by hand in the meantime.
            Verdict::obsolete(None)
        }
        // The same bytes are already here.
        Phase::Staged if is_new => Verdict::obsolete(None),
        Phase::Staged => {
            if at.helper_active || at.skip || !(at.auto || journal.requested) {
                Verdict::boot(Boot::Run)
            } else if tired {
                Verdict::obsolete(failed())
            } else {
                Verdict::boot(Boot::HandOver)
            }
        }

        // The exe was replaced: by the helper, just now, or before the lights went out. Not
        // `Yield`, even if the helper could not note down that it was done: it starts this
        // very exe next, and somebody has to stay.
        Phase::Swapping if is_new => watched(),
        Phase::Swapping if at.helper_active => Verdict::boot(Boot::Yield),
        // ...or before it was replaced.
        Phase::Swapping if at.skip => Verdict::boot(Boot::Run),
        Phase::Swapping if tired => Verdict::obsolete(failed()),
        Phase::Swapping => Verdict::boot(Boot::HandOver),

        Phase::Trial if is_new => watched(),
        Phase::Trial => Verdict::obsolete(None),

        Phase::RollingBack if is_new && at.helper_active => Verdict::boot(Boot::Yield),
        Phase::RollingBack if is_new => watched(),
        Phase::RollingBack | Phase::RolledBack if is_old => Verdict::obsolete(failed()),
        // A third version, or the failed one installed again by hand: let it try.
        Phase::RollingBack | Phase::RolledBack => Verdict::obsolete(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap()
    }

    fn journal(phase: Phase) -> Journal {
        Journal {
            phase,
            ..Journal::staged(v("0.1.0"), v("0.2.0"), Digest([7; 32]), false)
        }
    }

    const NORMAL: Circumstances = Circumstances {
        auto: true,
        helper_active: false,
        skip: false,
    };
    const WATCHED: Circumstances = Circumstances {
        helper_active: true,
        ..NORMAL
    };

    fn boot(j: &Journal, me: &str, at: Circumstances) -> Boot {
        on_boot(j, &v(me), at).boot
    }

    #[test]
    fn json_round_trip_and_strictness() {
        let mut j = journal(Phase::Trial);
        j.old_sha256 = Some(Digest([1; 32]));
        j.args = vec!["--autostart".into()];
        let json = j.to_json_pretty();
        assert!(json.contains("\"trial\""), "{json}");
        assert_eq!(Journal::parse(&json), Some(j));
        for bad in [
            String::new(),
            "{}".to_owned(),
            json.replace("\"trial\"", "\"tribal\""),
            json.replace("0.2.0", "soon"),
            json.replace("\"schema\": 1", "\"schema\": 2"),
            json[..json.len() / 2].to_owned(),
        ] {
            assert_eq!(Journal::parse(&bad), None, "{bad}");
        }
    }

    #[test]
    fn a_staged_update_is_installed_at_the_next_start() {
        let j = journal(Phase::Staged);
        assert_eq!(boot(&j, "0.1.0", NORMAL), Boot::HandOver);
        let skip = Circumstances {
            skip: true,
            ..NORMAL
        };
        assert_eq!(boot(&j, "0.1.0", skip), Boot::Run);
    }

    #[test]
    fn with_updates_off_only_what_was_asked_for() {
        let off = Circumstances {
            auto: false,
            ..NORMAL
        };
        let mut j = journal(Phase::Staged);
        let verdict = on_boot(&j, &v("0.1.0"), off);
        assert_eq!(verdict, Verdict::boot(Boot::Run), "kept for the menu");
        j.requested = true;
        assert_eq!(boot(&j, "0.1.0", off), Boot::HandOver);
        // A swap that already began is finished either way.
        assert_eq!(boot(&journal(Phase::Trial), "0.2.0", off), Boot::HandOver);
    }

    #[test]
    fn another_version_by_hand_makes_the_staged_one_obsolete() {
        let j = journal(Phase::Staged);
        for me in ["0.2.0", "0.3.0"] {
            assert_eq!(on_boot(&j, &v(me), NORMAL), Verdict::obsolete(None), "{me}");
        }
        // In between: the staged one is still newer.
        assert_eq!(boot(&j, "0.1.5", NORMAL), Boot::HandOver);
        // A preview must not replace a stable version that came by hand.
        let preview = Journal::staged(v("0.1.0-rc.1"), v("0.2.0-rc.1"), Digest([7; 32]), false);
        assert_eq!(boot(&preview, "0.1.0-rc.1", NORMAL), Boot::HandOver);
        assert!(on_boot(&preview, &v("0.1.0"), NORMAL).obsolete);
    }

    #[test]
    fn a_crash_during_the_swap_goes_on_from_either_side() {
        let j = journal(Phase::Swapping);
        assert_eq!(
            boot(&j, "0.1.0", NORMAL),
            Boot::HandOver,
            "not yet replaced"
        );
        assert_eq!(
            boot(&j, "0.2.0", NORMAL),
            Boot::HandOver,
            "already replaced"
        );
        assert_eq!(boot(&j, "0.1.0", WATCHED), Boot::Yield);
        assert_eq!(
            boot(&j, "0.2.0", WATCHED),
            Boot::Trial,
            "started by the helper"
        );
    }

    #[test]
    fn helpers_that_get_nowhere_are_not_started_forever() {
        for phase in [Phase::Staged, Phase::Swapping] {
            let mut j = journal(phase);
            j.handovers = MAX_HANDOVERS;
            assert_eq!(
                on_boot(&j, &v("0.1.0"), NORMAL),
                Verdict::obsolete(Some(v("0.2.0"))),
                "{phase:?}"
            );
        }
        // On the new side there is something to lose: run it, unwatched.
        for phase in [Phase::Swapping, Phase::Trial, Phase::RollingBack] {
            let mut j = journal(phase);
            j.handovers = MAX_HANDOVERS;
            assert_eq!(boot(&j, "0.2.0", NORMAL), Boot::Trial, "{phase:?}");
            j.enter(Phase::Trial);
            assert_eq!(j.handovers, 0);
        }
    }

    #[test]
    fn the_new_version_is_always_watched_when_possible() {
        let j = journal(Phase::Trial);
        assert_eq!(boot(&j, "0.2.0", WATCHED), Boot::Trial);
        assert_eq!(boot(&j, "0.2.0", NORMAL), Boot::HandOver);
        assert!(
            on_boot(&j, &v("0.1.0"), NORMAL).obsolete,
            "put back by hand"
        );
    }

    #[test]
    fn rolling_back() {
        let j = journal(Phase::RollingBack);
        assert_eq!(boot(&j, "0.2.0", NORMAL), Boot::HandOver, "finish it");
        assert_eq!(boot(&j, "0.2.0", WATCHED), Boot::Yield);
        let done = Verdict::obsolete(Some(v("0.2.0")));
        assert_eq!(on_boot(&j, &v("0.1.0"), NORMAL), done);
        let j = journal(Phase::RolledBack);
        assert_eq!(on_boot(&j, &v("0.1.0"), NORMAL), done);
        assert_eq!(on_boot(&j, &v("0.1.0"), WATCHED), done);
        // The human insists on the version that failed: no hard feelings.
        assert_eq!(on_boot(&j, &v("0.2.0"), NORMAL), Verdict::obsolete(None));
    }

    /// Whatever the journal says, a start leads to a running Rocky: at once, or through a
    /// helper that is active or may still be started.
    #[test]
    fn no_state_leaves_the_human_without_rocky() {
        for phase in [
            Phase::Staged,
            Phase::Swapping,
            Phase::Trial,
            Phase::RollingBack,
            Phase::RolledBack,
        ] {
            for me in ["0.0.9", "0.1.0", "0.1.5", "0.2.0", "0.3.0", "0.3.0-rc.1"] {
                for bits in 0..32u32 {
                    let mut j = journal(phase);
                    j.requested = bits & 1 != 0;
                    j.handovers = if bits & 2 != 0 { MAX_HANDOVERS } else { 0 };
                    let at = Circumstances {
                        auto: bits & 4 != 0,
                        helper_active: bits & 8 != 0,
                        skip: bits & 16 != 0,
                    };
                    let verdict = on_boot(&j, &v(me), at);
                    match verdict.boot {
                        Boot::Run | Boot::Trial => {}
                        Boot::Yield => assert!(at.helper_active),
                        Boot::HandOver => assert!(!at.helper_active && j.handovers == 0),
                    }
                    if verdict.boot == Boot::Trial {
                        assert_eq!(me, "0.2.0", "only the new version is on trial");
                    }
                }
            }
        }
    }
}
