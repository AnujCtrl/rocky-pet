//! When to look for a new release, and what the updater remembers between runs
//! (`%APPDATA%\RockyPet\update.json`).

use serde::{Deserialize, Serialize};

use super::version::Version;

/// No check in the first minutes after Rocky starts: that is usually right after sign-in,
/// when the PC (and its network) has better things to do.
pub const FIRST_CHECK_AFTER_MS: u64 = 3 * 60_000;
/// One check a day.
pub const CHECK_EVERY_S: u64 = 24 * 60 * 60;
/// After a failed check, try again this much later, doubling every time up to a day.
pub const RETRY_FIRST_S: u64 = 60 * 60;

/// `update.json`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateState {
    /// Unix seconds of the last check, successful or not (0 = never).
    pub last_check_s: u64,
    /// Checks that failed in a row.
    pub failures: u32,
    /// The newest version that was tried here and did not work. Rocky stays away from it
    /// and everything older; the next release gets its chance.
    pub failed_version: Option<Version>,
    /// The version that ran last, to notice the first wake-up on a new one.
    pub last_version: Option<Version>,
}

impl UpdateState {
    /// Never fails: garbage gives the default, which only means an early check.
    pub fn from_json_lossy(json: &str) -> Self {
        crate::io::from_json_lossy(json)
    }

    pub fn to_json_pretty(&self) -> String {
        crate::io::to_json_pretty(self)
    }

    /// Is a background check due at `now_s`?
    pub fn is_due(&self, now_s: u64) -> bool {
        let wait = match self.failures {
            0 => CHECK_EVERY_S,
            n => RETRY_FIRST_S
                .saturating_mul(1 << (n - 1).min(16))
                .min(CHECK_EVERY_S),
        };
        // A last check in the future means the clock was wrong, then or now: check, which
        // also puts the timestamp right.
        self.last_check_s == 0 || now_s < self.last_check_s || now_s - self.last_check_s >= wait
    }

    /// Remember a check that ended at `now_s`.
    pub fn checked(&mut self, now_s: u64, ok: bool) {
        self.last_check_s = now_s;
        self.failures = if ok {
            0
        } else {
            self.failures.saturating_add(1)
        };
    }

    /// `version` did not work here.
    pub fn blame(&mut self, version: Version) {
        self.failed_version = self.failed_version.take().max(Some(version));
    }

    /// Note that `me` is running now. True when that is news to the human: an older version
    /// ran before. `ran_before` says whether Rocky ran on this PC at all; versions from
    /// before the updater left no trace in this file.
    pub fn woke_up_as(&mut self, me: &Version, ran_before: bool) -> bool {
        match self.last_version.replace(me.clone()) {
            Some(last) => last < *me,
            None => ran_before,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_797_000_000;
    const HOUR: u64 = 3600;

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap()
    }

    #[test]
    fn once_a_day() {
        let mut s = UpdateState::default();
        assert!(s.is_due(NOW), "never checked");
        s.checked(NOW, true);
        assert!(!s.is_due(NOW));
        assert!(!s.is_due(NOW + 24 * HOUR - 1));
        assert!(s.is_due(NOW + 24 * HOUR));
    }

    #[test]
    fn failures_back_off_up_to_a_day() {
        let mut s = UpdateState::default();
        for wait_h in [1, 2, 4, 8, 16, 24, 24, 24] {
            s.checked(NOW, false);
            assert!(!s.is_due(NOW + wait_h * HOUR - 1), "{wait_h} h");
            assert!(s.is_due(NOW + wait_h * HOUR), "{wait_h} h");
        }
        s.failures = u32::MAX;
        s.checked(NOW, false);
        assert!(!s.is_due(NOW + HOUR) && s.is_due(NOW + 24 * HOUR));
        s.checked(NOW, true);
        assert_eq!(s.failures, 0);
    }

    #[test]
    fn a_clock_that_was_wrong_does_not_stop_the_checks() {
        let mut s = UpdateState::default();
        s.checked(NOW + 400 * 24 * HOUR, true);
        assert!(s.is_due(NOW));
        s.checked(NOW, true);
        assert!(!s.is_due(NOW + HOUR));
    }

    #[test]
    fn blame_only_moves_up() {
        let mut s = UpdateState::default();
        s.blame(v("0.2.0"));
        s.blame(v("0.1.5"));
        assert_eq!(s.failed_version, Some(v("0.2.0")));
        s.blame(v("0.3.0-rc.1"));
        assert_eq!(s.failed_version, Some(v("0.3.0-rc.1")));
    }

    #[test]
    fn a_new_version_is_news_once() {
        let mut s = UpdateState::default();
        assert!(!s.woke_up_as(&v("0.1.0"), false), "a fresh install is not");
        assert!(!s.woke_up_as(&v("0.1.0"), true));
        assert!(s.woke_up_as(&v("0.2.0"), true));
        assert!(!s.woke_up_as(&v("0.2.0"), true), "never twice");
        assert!(!s.woke_up_as(&v("0.1.0"), true), "rolled back: no news");
        assert!(s.woke_up_as(&v("0.3.0"), true));
        // Coming from a version that had no updater yet.
        assert!(UpdateState::default().woke_up_as(&v("0.1.0-rc.2"), true));
    }

    #[test]
    fn json_round_trip_and_garbage() {
        let mut s = UpdateState::default();
        s.checked(NOW, false);
        s.blame(v("0.2.0-rc.1"));
        s.woke_up_as(&v("0.1.0"), false);
        assert_eq!(UpdateState::from_json_lossy(&s.to_json_pretty()), s);
        assert_eq!(UpdateState::from_json_lossy("nope"), UpdateState::default());
        let partly = r#"{"last_check_s": 5, "failed_version": "banana", "failures": -1}"#;
        assert_eq!(
            UpdateState::from_json_lossy(partly),
            UpdateState {
                last_check_s: 5,
                ..Default::default()
            }
        );
    }
}
