//! The updater as the UI thread sees it: what is due, what is waiting, and what to tell the
//! human. It never waits for anything; the work happens in [`Job`]s on a worker thread, one
//! at a time.

use rocky_core::UpdateNews;
use rocky_core::update::schedule::FIRST_CHECK_AFTER_MS;
use rocky_core::update::{Source, UpdateState, Version};

use super::fetch::{Found, Trouble};

/// Rocky has run this long (ms): he works. Confirms a new version, see `flow::confirm`.
pub const SETTLE_AFTER_MS: u64 = 10_000;
/// Enough to count as working when the human quits before that.
pub const SETTLED_AT_EXIT_MS: u64 = 3_000;
/// The end-to-end test has no time for `FIRST_CHECK_AFTER_MS`.
const TEST_FIRST_CHECK_MS: u64 = 15_000;

/// Work for the worker thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Job {
    /// Once per run: confirm a version on trial, clean up after the last update.
    Settle { on_trial: bool },
    /// Look for a new release.
    Check { manual: bool },
}

/// What a job brought.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Done {
    pub state: UpdateState,
    pub result: JobResult,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JobResult {
    /// `news`: this is the first run of a new version.
    Settled {
        news: bool,
        waiting: Option<Version>,
    },
    Checked(Result<Found, Trouble>),
}

/// An update the menu offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Offer {
    /// Downloaded and verified; installing it restarts Rocky.
    Restart(Version),
    /// Only the human can install it: open its page.
    Page(Version),
}

/// What the app should do next.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    Start(Job),
    Tell(UpdateNews),
    /// Quit and hand over to the helper.
    Restart,
    OpenPage(Version),
}

/// Updates of a Rocky that knows which release he is.
#[derive(Debug)]
pub struct Agent {
    me: Version,
    state: UpdateState,
    first_check_ms: u64,
    on_trial: bool,
    settled: bool,
    running: bool,
    /// The human waits for an answer.
    asked: bool,
    /// The human wants the update as soon as the running job is done.
    install: bool,
    offer: Option<Offer>,
}

impl Agent {
    pub fn new(me: Version, source: Source, state: UpdateState, on_trial: bool) -> Self {
        Self {
            me,
            state,
            first_check_ms: match source {
                Source::GitHub => FIRST_CHECK_AFTER_MS,
                Source::Loopback(_) => TEST_FIRST_CHECK_MS,
            },
            on_trial,
            settled: false,
            running: false,
            asked: false,
            install: false,
            offer: None,
        }
    }

    /// What the menu offers right now.
    pub fn offer(&self) -> Option<&Offer> {
        self.offer.as_ref()
    }

    /// About once a second: `up_ms` since the start, wall clock `now_s`, and whether
    /// automatic updates are on.
    pub fn poll(&mut self, up_ms: u64, now_s: u64, auto: bool) -> Option<Act> {
        if self.running {
            return None;
        }
        if !self.settled {
            return (up_ms >= SETTLE_AFTER_MS).then(|| self.settle());
        }
        if self.asked {
            return Some(self.start(Job::Check { manual: true }));
        }
        let due = auto && up_ms >= self.first_check_ms && self.state.is_due(now_s);
        due.then(|| self.start(Job::Check { manual: false }))
    }

    /// The menu's "Check for updates". The answer follows as [`Act::Tell`].
    pub fn ask(&mut self) -> Option<Act> {
        self.asked = true;
        if self.running {
            return None;
        }
        if !self.settled {
            // Whoever can use the menu has a working Rocky.
            return Some(self.settle());
        }
        Some(self.start(Job::Check { manual: true }))
    }

    /// The menu's "Update to ..." entry.
    pub fn install(&mut self) -> Option<Act> {
        match &self.offer {
            Some(Offer::Page(version)) => Some(Act::OpenPage(version.clone())),
            Some(Offer::Restart(_)) if self.running => {
                self.install = true;
                None
            }
            Some(Offer::Restart(_)) => Some(Act::Restart),
            None => None,
        }
    }

    fn settle(&mut self) -> Act {
        self.settled = true;
        let on_trial = std::mem::take(&mut self.on_trial);
        self.start(Job::Settle { on_trial })
    }

    fn start(&mut self, job: Job) -> Act {
        self.running = true;
        Act::Start(job)
    }

    /// Still on trial: confirm at exit if Rocky ran for [`SETTLED_AT_EXIT_MS`].
    pub fn is_on_trial(&self) -> bool {
        self.on_trial
    }

    /// A job ended.
    pub fn done(&mut self, done: Done) -> Vec<Act> {
        self.running = false;
        self.state = done.state;
        let mut acts = Vec::new();
        match done.result {
            JobResult::Settled { news, waiting } => {
                if let Some(version) = waiting {
                    self.offer = Some(Offer::Restart(version));
                }
                if news {
                    acts.push(Act::Tell(UpdateNews::Updated {
                        version: self.me.to_string(),
                    }));
                }
            }
            JobResult::Checked(result) => {
                match &result {
                    Ok(Found::Ready(v)) => self.offer = Some(Offer::Restart(v.clone())),
                    Ok(Found::ByHand(v)) => self.offer = Some(Offer::Page(v.clone())),
                    Ok(Found::UpToDate) => self.offer = None,
                    Err(_) => {} // whatever was waiting still is
                }
                if std::mem::take(&mut self.asked) {
                    acts.push(Act::Tell(self.answer(&result)));
                }
            }
        }
        if std::mem::take(&mut self.install) {
            acts.extend(self.install());
        }
        acts
    }

    fn answer(&self, result: &Result<Found, Trouble>) -> UpdateNews {
        let ready = |v: &Version| UpdateNews::Ready {
            version: v.to_string(),
        };
        match (result, &self.offer) {
            (Ok(Found::UpToDate), _) => UpdateNews::UpToDate {
                version: self.me.to_string(),
            },
            (Ok(Found::Ready(v)), _) => ready(v),
            (Ok(Found::ByHand(v)), _) => UpdateNews::ByHand {
                version: v.to_string(),
            },
            // GitHub is silent, but there is something to tell already.
            (Err(_), Some(Offer::Restart(v))) => ready(v),
            (Err(Trouble::Unreachable(_)), _) => UpdateNews::Unreachable,
            (Err(Trouble::Rejected(_)), _) => UpdateNews::Rejected,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_797_000_000;
    const FIRST: u64 = FIRST_CHECK_AFTER_MS;

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap()
    }

    fn agent() -> Agent {
        let state = UpdateState::default();
        Agent::new(v("0.1.0"), Source::GitHub, state, false)
    }

    fn settled(agent: &mut Agent) {
        let act = agent.poll(SETTLE_AFTER_MS, NOW, true);
        assert_eq!(act, Some(Act::Start(Job::Settle { on_trial: false })));
        let result = JobResult::Settled {
            news: false,
            waiting: None,
        };
        assert!(finish(agent, result).is_empty());
    }

    fn finish(agent: &mut Agent, result: JobResult) -> Vec<Act> {
        let mut state = agent.state.clone();
        if let JobResult::Checked(r) = &result {
            state.checked(NOW, r.is_ok());
        }
        agent.done(Done { state, result })
    }

    fn check(manual: bool) -> Option<Act> {
        Some(Act::Start(Job::Check { manual }))
    }

    #[test]
    fn settles_first_then_checks_a_while_after_the_start() {
        let mut a = agent();
        assert_eq!(a.poll(SETTLE_AFTER_MS - 1, NOW, true), None);
        settled(&mut a);
        assert_eq!(a.poll(FIRST - 1, NOW, true), None);
        assert_eq!(a.poll(FIRST, NOW, true), check(false));
        assert_eq!(a.poll(FIRST + 1_000, NOW, true), None, "one at a time");
        assert!(finish(&mut a, JobResult::Checked(Ok(Found::UpToDate))).is_empty());
        assert_eq!(a.poll(FIRST + 2_000, NOW + 2, true), None);
        assert_eq!(a.poll(FIRST + 2_000, NOW + 86_400, true), check(false));
    }

    #[test]
    fn switched_off_means_no_background_check() {
        let mut a = agent();
        settled(&mut a);
        for day in 0..10 {
            assert_eq!(a.poll(FIRST * 10, NOW + day * 86_400, false), None);
        }
        assert_eq!(a.ask(), check(true), "the menu still works");
    }

    #[test]
    fn background_checks_are_silent_however_they_end() {
        for result in [
            Ok(Found::UpToDate),
            Ok(Found::Ready(v("0.2.0"))),
            Ok(Found::ByHand(v("0.2.0"))),
            Err(Trouble::Unreachable("offline".into())),
            Err(Trouble::Rejected("bad".into())),
        ] {
            let mut a = agent();
            settled(&mut a);
            a.poll(FIRST, NOW, true);
            assert_eq!(finish(&mut a, JobResult::Checked(result)), []);
        }
    }

    #[test]
    fn a_question_gets_exactly_one_answer() {
        let version = || "0.2.0".to_owned();
        for (result, news) in [
            (
                Ok(Found::UpToDate),
                UpdateNews::UpToDate {
                    version: "0.1.0".into(),
                },
            ),
            (
                Ok(Found::Ready(v("0.2.0"))),
                UpdateNews::Ready { version: version() },
            ),
            (
                Ok(Found::ByHand(v("0.2.0"))),
                UpdateNews::ByHand { version: version() },
            ),
            (
                Err(Trouble::Unreachable("x".into())),
                UpdateNews::Unreachable,
            ),
            (Err(Trouble::Rejected("x".into())), UpdateNews::Rejected),
        ] {
            let mut a = agent();
            settled(&mut a);
            assert_eq!(a.ask(), check(true));
            assert_eq!(a.ask(), None, "asked twice, checked once");
            let acts = finish(&mut a, JobResult::Checked(result.clone()));
            assert_eq!(acts, [Act::Tell(news)]);
            assert_eq!(a.poll(FIRST, NOW + 1, false), None);
        }
    }

    #[test]
    fn a_question_during_a_background_check_is_answered_by_it() {
        let mut a = agent();
        settled(&mut a);
        a.poll(FIRST, NOW, true);
        assert_eq!(a.ask(), None);
        let acts = finish(&mut a, JobResult::Checked(Ok(Found::UpToDate)));
        assert!(matches!(acts[..], [Act::Tell(UpdateNews::UpToDate { .. })]));
    }

    #[test]
    fn a_question_right_after_the_start_settles_first() {
        let mut a = Agent::new(
            v("0.2.0"),
            Source::GitHub,
            UpdateState::default(),
            true, // on trial
        );
        assert_eq!(a.ask(), Some(Act::Start(Job::Settle { on_trial: true })));
        assert!(!a.is_on_trial());
        let news = JobResult::Settled {
            news: true,
            waiting: None,
        };
        let acts = finish(&mut a, news);
        assert!(matches!(acts[..], [Act::Tell(UpdateNews::Updated { .. })]));
        assert_eq!(a.poll(5_000, NOW, true), check(true));
    }

    #[test]
    fn offline_with_an_update_waiting() {
        let mut a = agent();
        settled(&mut a);
        a.ask();
        finish(&mut a, JobResult::Checked(Ok(Found::Ready(v("0.2.0")))));
        a.ask();
        let offline = JobResult::Checked(Err(Trouble::Unreachable("x".into())));
        assert_eq!(
            finish(&mut a, offline),
            [Act::Tell(UpdateNews::Ready {
                version: "0.2.0".into()
            })]
        );
        assert_eq!(a.offer(), Some(&Offer::Restart(v("0.2.0"))));
    }

    #[test]
    fn installing_waits_for_a_running_job() {
        let mut a = agent();
        assert_eq!(a.install(), None, "nothing to install");
        settled(&mut a);
        a.poll(FIRST, NOW, true);
        finish(&mut a, JobResult::Checked(Ok(Found::Ready(v("0.2.0")))));
        assert_eq!(a.install(), Some(Act::Restart));
        a.poll(FIRST, NOW + 86_400, true);
        assert_eq!(a.install(), None);
        let acts = finish(&mut a, JobResult::Checked(Ok(Found::Ready(v("0.3.0")))));
        assert_eq!(acts, [Act::Restart]);
        // Withdrawn while the human was waiting: nothing happens.
        a.poll(FIRST, NOW + 2 * 86_400, true);
        a.install();
        let acts = finish(&mut a, JobResult::Checked(Ok(Found::UpToDate)));
        assert!(acts.is_empty() && a.offer().is_none());
    }

    #[test]
    fn by_hand_opens_the_page() {
        let mut a = agent();
        settled(&mut a);
        a.poll(FIRST, NOW, true);
        finish(&mut a, JobResult::Checked(Ok(Found::ByHand(v("0.2.0")))));
        assert_eq!(a.install(), Some(Act::OpenPage(v("0.2.0"))));
    }

    #[test]
    fn an_update_from_the_last_run_is_offered() {
        let mut a = agent();
        a.poll(SETTLE_AFTER_MS, NOW, false);
        let waiting = JobResult::Settled {
            news: false,
            waiting: Some(v("0.2.0")),
        };
        finish(&mut a, waiting);
        assert_eq!(a.offer(), Some(&Offer::Restart(v("0.2.0"))));
    }
}
