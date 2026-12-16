//! What the human sees and hears of updates: nothing, unless they asked, and one happy line
//! after an update.

use rocky_core::geom::{IRect, Monitor, Vec2};
use rocky_core::io::{Input, MenuCmd, Output, PersistedState};
use rocky_core::mind::activities::ActivityKind;
use rocky_core::mind::brain::BrainState;
use rocky_core::mind::updates::{self, CHECKING};
use rocky_core::pet::{Pet, ScriptedBody};
use rocky_core::{Settings, UpdateNews};

const T0: u64 = 1_797_000_000_000;

struct Harness {
    pet: Pet<ScriptedBody>,
    now_ms: u64,
}

impl Harness {
    fn with_state(state: PersistedState) -> Self {
        let settings = Settings {
            interaction_interval_s: 3600,
            sleep_timeout_s: 3600,
            hydration_enabled: false,
            ..Default::default()
        };
        let mut h = Self {
            pet: Pet::with_body(settings, state, 99, ScriptedBody::default()),
            now_ms: T0,
        };
        let monitor = Monitor::with_bottom_taskbar(IRect::from_xywh(0, 0, 1920, 1080), 48, 96);
        h.send(Input::MonitorsChanged(vec![monitor]));
        h
    }

    fn new() -> Self {
        Self::with_state(PersistedState {
            first_run: false,
            last_seen_epoch_s: T0 / 1000 - 60,
            ..Default::default()
        })
    }

    fn send(&mut self, input: Input) -> Vec<Output> {
        let mut out = Vec::new();
        self.pet.handle(input, &mut out);
        out
    }

    fn run_for(&mut self, ms: u64) -> Vec<Output> {
        let mut all = Vec::new();
        let end = self.now_ms + ms;
        while self.now_ms < end {
            self.now_ms += 33;
            all.extend(self.send(Input::Tick {
                dt_ms: 33,
                now_ms: self.now_ms,
            }));
        }
        all
    }

    fn check(&mut self) -> Vec<Output> {
        self.send(Input::MenuAction(MenuCmd::CheckForUpdates))
    }
}

fn updated() -> UpdateNews {
    UpdateNews::Updated {
        version: "0.2.0".to_owned(),
    }
}

fn up_to_date() -> UpdateNews {
    UpdateNews::UpToDate {
        version: "0.1.0".to_owned(),
    }
}

fn all_news() -> Vec<UpdateNews> {
    let version = || "0.12.0-rc.10".to_owned();
    vec![
        UpdateNews::Updated { version: version() },
        UpdateNews::UpToDate { version: version() },
        UpdateNews::Ready { version: version() },
        UpdateNews::ByHand { version: version() },
        UpdateNews::Unreachable,
        UpdateNews::Rejected,
        UpdateNews::HomeBuilt,
    ]
}

/// Bubbles in order, without the repeats that only move them along with Rocky.
fn bubbles(out: &[Output]) -> Vec<String> {
    let mut texts: Vec<String> = out
        .iter()
        .filter_map(|o| match o {
            Output::ShowBubble { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect();
    texts.dedup();
    texts
}

fn text(news: &UpdateNews) -> String {
    updates::line(news).0
}

#[test]
fn a_manual_check_is_passed_on_once_and_answered_in_his_bubble() {
    let mut h = Harness::new();
    h.run_for(500);
    let out = h.check();
    let asked = |out: &[Output]| {
        out.iter()
            .filter(|o| **o == Output::CheckForUpdates)
            .count()
    };
    assert_eq!(asked(&out), 1);
    assert_eq!(bubbles(&out), [CHECKING]);
    let out = h.send(Input::UpdateNews(up_to_date()));
    assert_eq!(bubbles(&out), [text(&up_to_date())]);
    let later = h.run_for(60_000);
    assert_eq!(asked(&later), 0);
    assert!(bubbles(&later).iter().all(|b| *b == text(&up_to_date())));
    assert_eq!(h.pet.brain_state(), BrainState::Roaming);
}

#[test]
fn no_news_ever_uses_a_notification_or_steals_the_settings_window() {
    for news in all_news() {
        let mut h = Harness::new();
        h.run_for(200);
        let mut out = h.check();
        out.extend(h.send(Input::UpdateNews(news)));
        out.extend(h.run_for(20_000));
        assert!(!out.iter().any(|o| matches!(
            o,
            Output::Notify { .. } | Output::OpenSettingsDialog | Output::ShowPanel(_)
        )));
    }
}

#[test]
fn asking_brings_a_hidden_rocky_back() {
    let mut h = Harness::new();
    h.run_for(200);
    h.send(Input::HotkeyPressed);
    assert!(!h.pet.is_visible());
    assert_eq!(bubbles(&h.check()), [CHECKING]);
    assert!(h.pet.is_visible());
}

#[test]
fn asking_ends_an_activity_and_a_question_but_is_sent_only_once() {
    for kind in ActivityKind::ALL {
        let mut h = Harness::new();
        h.run_for(200);
        let mut out = Vec::new();
        h.pet.start_activity(kind, &mut out);
        h.run_for(1_500);
        let mut out = h.check();
        out.extend(h.run_for(15_000));
        let asked = out.iter().filter(|o| **o == Output::CheckForUpdates);
        assert_eq!(asked.count(), 1, "{kind:?}");
        assert!(bubbles(&out).contains(&CHECKING.to_owned()), "{kind:?}");
    }
    let mut h = Harness::new();
    h.run_for(200);
    h.send(Input::MenuAction(MenuCmd::AskQuestion));
    let out = h.check();
    assert!(out.contains(&Output::HidePanel));
    assert_eq!(bubbles(&out), [CHECKING]);
}

#[test]
fn the_happy_line_is_said_once() {
    let mut h = Harness::new();
    h.run_for(200);
    assert!(
        bubbles(&h.send(Input::UpdateNews(updated()))).is_empty(),
        "not in the middle of something"
    );
    let out = h.run_for(60_000);
    assert_eq!(bubbles(&out), [text(&updated())]);
    h.send(Input::MenuAction(MenuCmd::TogglePause));
    h.send(Input::MenuAction(MenuCmd::TogglePause));
    assert!(bubbles(&h.run_for(60_000)).is_empty());
}

#[test]
fn the_happy_line_waits_for_a_good_moment() {
    // Hidden.
    let mut h = Harness::new();
    h.run_for(200);
    h.send(Input::HotkeyPressed);
    h.send(Input::UpdateNews(updated()));
    assert!(bubbles(&h.run_for(30_000)).is_empty());
    h.send(Input::HotkeyPressed);
    assert_eq!(bubbles(&h.run_for(1_000)), [text(&updated())]);

    // Behind a fullscreen app.
    let mut h = Harness::new();
    h.run_for(200);
    h.send(Input::FullscreenChanged(true));
    h.send(Input::UpdateNews(updated()));
    assert!(bubbles(&h.run_for(30_000)).is_empty());
    h.send(Input::FullscreenChanged(false));
    assert_eq!(bubbles(&h.run_for(1_000)), [text(&updated())]);

    // Paused, and asleep.
    for cmd in [MenuCmd::TogglePause, MenuCmd::TakeNap] {
        let mut h = Harness::new();
        h.run_for(200);
        h.send(Input::MenuAction(cmd));
        h.run_for(6_000);
        h.send(Input::UpdateNews(updated()));
        assert!(bubbles(&h.run_for(30_000)).is_empty(), "{cmd:?}");
        match cmd {
            MenuCmd::TogglePause => h.send(Input::MenuAction(cmd)),
            _ => h.send(Input::ShowRequested),
        };
        let said = bubbles(&h.run_for(20_000));
        assert!(said.contains(&text(&updated())), "{cmd:?}: {said:?}");
    }

    // Focus: not a word until the break.
    let mut h = Harness::new();
    h.run_for(200);
    h.send(Input::MenuAction(MenuCmd::ToggleFocus));
    h.run_for(10_000);
    h.send(Input::UpdateNews(updated()));
    assert!(!bubbles(&h.run_for(60_000)).contains(&text(&updated())));
    h.send(Input::MenuAction(MenuCmd::ToggleFocus));
    assert!(bubbles(&h.run_for(30_000)).contains(&text(&updated())));

    // In the human's hand.
    let mut h = Harness::new();
    h.run_for(200);
    let cursor = Vec2::new(500.0, 500.0);
    h.send(Input::RockyDragStart { cursor });
    h.send(Input::UpdateNews(updated()));
    assert!(bubbles(&h.run_for(5_000)).is_empty());
    h.send(Input::RockyDragEnd { cursor });
    assert!(bubbles(&h.run_for(20_000)).contains(&text(&updated())));
}

#[test]
fn the_greeting_comes_before_the_news() {
    let mut h = Harness::with_state(PersistedState {
        first_run: false,
        last_seen_epoch_s: T0 / 1000 - 3 * 86_400,
        ..Default::default()
    });
    h.send(Input::UpdateNews(updated()));
    let said = bubbles(&h.run_for(30_000));
    assert_eq!(said.len(), 2, "{said:?}");
    assert!(said[0].starts_with("Welcome back"));
    assert_eq!(said[1], text(&updated()));
}

#[test]
fn installing_is_the_shells_business() {
    let mut h = Harness::new();
    h.run_for(200);
    let out = h.send(Input::MenuAction(MenuCmd::InstallUpdate));
    assert_eq!(out, [Output::InstallUpdate]);
}

#[test]
fn every_line_is_rockys_voice_and_puts_no_pressure_on_the_human() {
    for news in all_news() {
        let (text, _) = updates::line(&news);
        assert!(text.is_ascii() && text.len() <= 120, "{text}");
        if !matches!(
            news,
            UpdateNews::Unreachable | UpdateNews::Rejected | UpdateNews::HomeBuilt
        ) {
            assert!(text.contains("0.12.0-rc.10"), "{text}");
        }
        let lower = text.to_lowercase();
        for word in [
            "please", "must", "should", "need", "now!!", "restart", "sorry", "error", "failed",
        ] {
            assert!(!lower.contains(word), "{word:?} in {text}");
        }
    }
}
