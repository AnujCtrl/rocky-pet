//! Rocky's twelve activities, end to end: the real [`Pet`] with the real body, watched
//! frame by frame the way the shell sees it.
//!
//! The heart of it is [`Show::assert_no_magic`]: nothing may appear out of thin air and
//! nothing may vanish into it. Every item comes out of an open hatch (or the ship's cargo
//! bay) and goes back into one, every lid opens and shuts smoothly, and Rocky himself never
//! jumps.

use std::f32::consts::FRAC_PI_2;

use rocky_core::anim::{AnimKey, AnimState, Sound};
use rocky_core::geom::{IRect, IVec2, Monitor, Vec2};
use rocky_core::gfx::activity_view::{clip_below, render_activity, render_carried_item};
use rocky_core::gfx::raster::Canvas;
use rocky_core::io::{Input, MenuCmd, Output, PersistedState, Prop, TrophyId};
use rocky_core::mind::activities::{
    ActivityKind, ActivityPhase, ActivityProp, ActivityScene, BALL_R_1X, BRISK_STOW_MS, Bell, Bolt,
    CarriedItem, Catch, Director, Domino, FIRST_DOMINO_MS, HatchSite, HatchState, MAX_DOMINOES,
    MIMIC_DELAY_MS, Note, PINS, Pin, SonarLabel, SonarRing, Spark, ValetSignal, Wand,
    base_six_clock, base6, landing_precision, lines,
    sim::{DominoChain, PinDeck, time_of_day},
};
use rocky_core::mind::brain::{BrainState, SPONTANEOUS_GAIN, lines as brain_lines};
use rocky_core::pet::{Pet, VALET_AFTER_MS, WATCH_IDLE_MS, WATCH_NIGHT_IDLE_MS};
use rocky_core::settings::Settings;

const DT: u32 = 33;
const SCALE: i32 = 2;
const FLOOR: i32 = 1032;
/// 2025-12-06, 14:40:00 UTC (a decent hour: no night watch by itself).
const T0: u64 = 1_765_032_000_000;
const MINUTE: u64 = 60_000;

fn monitor() -> Monitor {
    Monitor::with_bottom_taskbar(IRect::from_xywh(0, 0, 1920, 1080), 48, 96)
}

fn ship() -> IRect {
    IRect::from_xywh(1_000, 420, 600, 470)
}

/// No questions, no naps, no check-ins: only what a test asks for.
fn calm() -> Settings {
    Settings {
        interaction_interval_s: 3_600,
        sleep_timeout_s: 3_600,
        hydration_enabled: false,
        ..Settings::default()
    }
}

/// One tick as the shell saw it.
#[derive(Clone, Debug)]
struct Frame {
    act: Option<(ActivityKind, ActivityPhase)>,
    scene: Option<ActivityScene>,
    foot: IVec2,
    anim: AnimKey,
    visible: bool,
    on_ship: bool,
    ladder: bool,
    said: Vec<String>,
    heard: Vec<(Sound, f32)>,
}

impl Frame {
    fn carried(&self) -> Option<CarriedItem> {
        self.scene.as_ref()?.carried_item
    }

    fn hatch(&self) -> Option<HatchState> {
        self.scene.as_ref()?.hatch
    }

    /// The hatch he is busy at, or the one he pops out of.
    fn mouth(&self) -> Option<HatchState> {
        self.hatch().or(self.scene.as_ref()?.peek_hatch())
    }

    fn brief(&self) -> String {
        let scene = self.scene.as_ref();
        format!(
            "{:?} {:?} at {:?} visible={} clip={:?} carried={:?}@{:?} stow={:?} hatch={:?} props={:?}",
            self.act,
            self.anim.state,
            self.foot,
            self.visible,
            scene.map(|s| s.rocky_clip_y),
            self.carried(),
            scene.map(|s| s.carried_at),
            scene.map(|s| s.stow),
            self.mouth(),
            self.props()
        )
    }

    fn props(&self) -> &[ActivityProp] {
        self.scene.as_ref().map_or(&[], |s| &s.props)
    }

    fn phase(&self) -> Option<ActivityPhase> {
        self.act.map(|a| a.1)
    }

    /// Props of the activity itself that are solid things (not light or sound).
    fn solid(&self) -> bool {
        self.props().iter().any(|p| {
            !matches!(
                p,
                ActivityProp::Jam { .. }
                    | ActivityProp::Sonar { .. }
                    | ActivityProp::Crawlspace { .. }
            )
        })
    }
}

/// A shell that writes everything down.
struct Show {
    pet: Pet,
    now_ms: u64,
    cursor: Option<Vec2>,
    last: Frame,
    film: Vec<Frame>,
}

impl Show {
    fn with(settings: Settings, seed: u64, ship: Option<IRect>) -> Self {
        let state = PersistedState {
            first_run: false,
            ..PersistedState::default()
        };
        let mut show = Self {
            pet: Pet::new(settings, state, seed),
            now_ms: T0,
            cursor: None,
            last: Frame {
                act: None,
                scene: None,
                foot: IVec2::ZERO,
                anim: AnimKey::default(),
                visible: false,
                on_ship: false,
                ladder: false,
                said: Vec::new(),
                heard: Vec::new(),
            },
            film: Vec::new(),
        };
        show.send(Input::MonitorsChanged(vec![monitor()]));
        if let Some(rect) = ship {
            show.send(Input::ShipOpened { rect });
        }
        show.run(300);
        show
    }

    fn new(seed: u64, ship: Option<IRect>) -> Self {
        Self::with(calm(), seed, ship)
    }

    /// Apply outputs like the shell would; bubbles and sounds collect in the next frame.
    fn apply(&mut self, out: &[Output]) {
        let f = &mut self.last;
        for o in out {
            match o {
                Output::ShowActivity(scene) => f.scene = Some(scene.clone()),
                Output::HideActivity => {
                    assert!(f.scene.is_some(), "HideActivity without a scene");
                    f.scene = None;
                }
                Output::MoveAndRender { pos, anim, visible } => {
                    (f.foot, f.anim, f.visible) = (*pos, *anim, *visible);
                }
                Output::ShowBubble { text, .. } if f.said.last() != Some(text) => {
                    f.said.push(text.clone());
                }
                Output::PlaySound { sound, gain } => f.heard.push((*sound, *gain)),
                Output::ShowProp(p) => f.ladder = matches!(p, Prop::Ladder { .. }),
                Output::HideProp => f.ladder = false,
                _ => {}
            }
        }
    }

    fn send(&mut self, input: Input) -> Vec<Output> {
        let mut out = Vec::new();
        self.pet.handle(input, &mut out);
        self.apply(&out);
        out
    }

    fn tick(&mut self) {
        self.now_ms += u64::from(DT);
        self.last.said.clear();
        self.last.heard.clear();
        let out = self.send(Input::Tick {
            dt_ms: DT,
            now_ms: self.now_ms,
        });
        let moves = out
            .iter()
            .filter(|o| matches!(o, Output::MoveAndRender { .. }))
            .count();
        assert_eq!(moves, 1, "one MoveAndRender per tick");
        self.last.act = self.pet.activity();
        self.last.on_ship = self.pet.body().is_on_ship();
        self.film.push(self.last.clone());
    }

    fn run(&mut self, ms: u32) {
        for _ in 0..ms.div_ceil(DT) {
            self.tick();
        }
    }

    /// Tick until `done` or the limit; panics when it never happens.
    fn until(&mut self, what: &str, limit_ms: u32, done: impl Fn(&Self) -> bool) {
        for _ in 0..limit_ms / DT {
            if done(self) {
                return;
            }
            self.tick();
        }
        panic!(
            "{what}: not within {limit_ms} ms ({:?})",
            self.pet.activity()
        );
    }

    fn until_phase(&mut self, phase: ActivityPhase) {
        self.until(&format!("{phase:?}"), 90_000, |s| {
            s.last.phase() == Some(phase)
        });
    }

    fn move_cursor(&mut self, pos: Vec2) {
        self.cursor = Some(pos);
        self.send(Input::CursorMoved { pos });
    }

    fn start(&mut self, kind: ActivityKind) {
        self.film.clear();
        let mut out = Vec::new();
        assert!(self.pet.start_activity(kind, &mut out), "{kind:?} starts");
        self.apply(&out);
        assert_eq!(self.pet.brain_state(), BrainState::Activity);
        self.tick();
    }

    /// Play on until Rocky is free and the stage is empty. (A night watch lasts until the
    /// human is back, so after a while the cursor moves.)
    fn finish(&mut self) {
        if let Some((ActivityKind::NightWatch, _)) = self.pet.activity() {
            self.until_phase(ActivityPhase::Performing);
            self.run(9_000);
            let at = self.cursor.unwrap_or(Vec2::new(900.0, 700.0));
            self.move_cursor(at + Vec2::new(-60.0, 10.0));
        }
        self.until("the end", 180_000, |s| {
            s.pet.activity().is_none() && s.last.scene.is_none()
        });
        assert_ne!(self.pet.brain_state(), BrainState::Activity);
    }

    /// Everything Rocky said since the film started.
    fn said(&self) -> Vec<&str> {
        self.film
            .iter()
            .flat_map(|f| f.said.iter().map(String::as_str))
            .collect()
    }

    fn phases(&self) -> Vec<ActivityPhase> {
        let mut v: Vec<ActivityPhase> = self.film.iter().filter_map(Frame::phase).collect();
        v.dedup();
        v
    }

    /// The golden rule: no magic pop-in, no magic pop-out, no teleporting.
    fn assert_no_magic(&self, what: &str) {
        let mut fetched = false;
        for (i, pair) in self.film.windows(2).enumerate() {
            let (a, b) = (&pair[0], &pair[1]);
            let at = || format!("{what}, frame {i}:\n   {}\n-> {}", a.brief(), b.brief());
            // Rocky moves, he does not jump.
            let step = (b.foot - a.foot).as_vec2();
            assert!(step.x.hypot(step.y) < 60.0, "he jumped: {}", at());
            // Lids move smoothly, and appear and disappear shut.
            let lid = |f: &Frame| f.mouth().map_or(0.0, |h| h.open);
            let site = |f: &Frame| f.mouth().map(|h| h.site);
            let same = match (a.mouth(), b.mouth()) {
                (Some(p), Some(q)) => p.pos == q.pos || p.site == HatchSite::Ship,
                _ => true,
            };
            if site(a) == Some(HatchSite::Ship) && site(b) != site(a) && b.act.is_none() {
                // The ship was minimized, and its cargo bay with it.
            } else if same {
                assert!((lid(a) - lid(b)).abs() < 0.5, "a lid snapped: {}", at());
            } else {
                assert!(lid(a) < 0.2 && lid(b) < 0.5, "a hatch moved: {}", at());
            }
            match (a.carried(), b.carried()) {
                (None, Some(item)) => {
                    let at_claw = b.scene.as_ref().unwrap().carried_at;
                    let from_hatch = b.mouth().is_some_and(|h| {
                        let d = (at_claw - h.pos).as_vec2();
                        h.open > 0.5 && d.x.abs() < 140.0 && d.y.abs() < 140.0
                    });
                    // Else picked up from the stage, where it was before; or found inside
                    // the taskbar, out of sight.
                    let inside = b.foot.y > FLOOR + 60 * SCALE;
                    assert!(
                        from_hatch || inside || a.solid(),
                        "{item:?} out of thin air: {}",
                        at()
                    );
                    let d = (at_claw - b.foot).as_vec2();
                    assert!(
                        from_hatch || d.x.hypot(d.y) < 240.0,
                        "{item:?} appeared far from him: {}",
                        at()
                    );
                    fetched = true;
                }
                (Some(item), None) => {
                    // Put down on stage, or dropped into an open hatch.
                    let stowed = a.mouth().is_some_and(|h| h.open > 0.5);
                    let ghost = a.scene.as_ref().is_some_and(|s| s.stow > 0.5);
                    // Or he took it along, all the way under the rim of the hatch.
                    let under = a.scene.as_ref().is_some_and(|s| {
                        s.rocky_clip_y
                            .is_some_and(|y| s.carried_at.y > y + 9 * SCALE)
                    });
                    assert!(
                        stowed || ghost || under || b.solid() || a.solid(),
                        "{item:?} vanished: {}",
                        at()
                    );
                }
                (Some(p), Some(q)) if p == q && b.act.is_some() => {
                    let of = |f: &Frame| f.scene.as_ref().unwrap().carried_at - f.foot;
                    let d = (of(b) - of(a)).as_vec2();
                    assert!(d.x.hypot(d.y) < 150.0, "{p:?} hopped: {}", at());
                }
                _ => {}
            }
            if !a.solid() && b.solid() {
                assert!(fetched, "a prop out of thin air: {}", at());
                assert!(
                    a.carried().is_some() || a.hatch().is_some(),
                    "he did not bring it: {}",
                    at()
                );
            }
            if a.solid() && !b.solid() {
                let ghost = a.scene.as_ref().is_some_and(|s| s.stow > 0.8);
                assert!(b.carried().is_some() || ghost, "a prop vanished: {}", at());
            }
            // He is only invisible where nobody can see him: inside the taskbar.
            if !b.visible {
                let clip = b.scene.as_ref().and_then(|s| s.rocky_clip_y);
                assert!(
                    clip.is_some_and(|y| b.foot.y >= y + 60 * SCALE),
                    "he vanished: {}",
                    at()
                );
            }
        }
        let end = self.film.last().unwrap();
        assert!(
            end.scene.is_none() && end.visible,
            "{what}: stage not empty"
        );
    }
}

/// The kinds that fetch something, with it.
fn fetching_kinds() -> impl Iterator<Item = (ActivityKind, CarriedItem)> {
    ActivityKind::ALL
        .into_iter()
        .filter_map(|k| Some((k, k.fetched_item()?)))
}

// ------------------------------------------------------------------ the lifecycle ------

#[test]
fn every_activity_runs_its_whole_lifecycle_without_magic() {
    for kind in ActivityKind::ALL {
        for (name, rect) in [("ship open", Some(ship())), ("ship minimized", None)] {
            if rect.is_none() && kind.needs_ship() {
                continue;
            }
            for seed in [3, 77] {
                let what = format!("{kind:?} ({name}, seed {seed})");
                let mut show = Show::new(seed, rect);
                show.move_cursor(Vec2::new(1_400.0, 900.0));
                show.start(kind);
                show.finish();
                assert_eq!(
                    show.phases(),
                    [
                        ActivityPhase::Fetching,
                        ActivityPhase::Setup,
                        ActivityPhase::Performing,
                        ActivityPhase::PackingUp
                    ],
                    "{what}"
                );
                show.assert_no_magic(&what);
                show.run(200);
                assert_eq!(show.pet.brain_state(), BrainState::Roaming, "{what}");
            }
        }
    }
}

#[test]
fn with_the_ship_open_he_climbs_aboard_to_fetch_and_to_stow() {
    for (kind, item) in fetching_kinds() {
        let mut show = Show::new(5, Some(ship()));
        show.move_cursor(Vec2::new(700.0, 900.0));
        show.start(kind);
        show.finish();
        let first = show
            .film
            .iter()
            .position(|f| f.carried().is_some())
            .unwrap_or_else(|| panic!("{kind:?} never carried anything"));
        let f = &show.film[first];
        assert_eq!(f.carried(), Some(item), "{kind:?}");
        assert_eq!(f.phase(), Some(ActivityPhase::Fetching), "{kind:?}");
        assert!(f.on_ship, "{kind:?}: he reaches into the bay from the roof");
        assert_eq!(f.hatch().unwrap().site, HatchSite::Ship, "{kind:?}");
        assert_eq!(f.hatch().unwrap().pos.y, ship().top, "{kind:?}");
        // He came up a ladder, rung by rung.
        let climb: Vec<&Frame> = show.film[..first].iter().filter(|f| f.ladder).collect();
        assert!(climb.len() > 10, "{kind:?}: no ladder");
        assert!(
            climb.iter().any(|f| f.anim.state == AnimState::Climb),
            "{kind:?}"
        );
        // Thinking, then curious, before anything comes out.
        for look in [AnimState::Thinking, AnimState::Curious] {
            let seen = show.film[..=first + 1].iter().any(|f| f.anim.state == look);
            assert!(seen, "{kind:?}: {look:?} at the bay");
        }
        // And everything went back where it came from.
        let last = show
            .film
            .iter()
            .rposition(|f| f.carried().is_some())
            .unwrap();
        let f = &show.film[last];
        assert_eq!(f.phase(), Some(ActivityPhase::PackingUp), "{kind:?}");
        assert!(f.on_ship, "{kind:?}: stowed aboard: {}", f.brief());
        assert_eq!(f.hatch().unwrap().site, HatchSite::Ship, "{kind:?}");
    }
}

#[test]
fn with_the_ship_minimized_everything_comes_from_a_taskbar_hatch() {
    for (kind, item) in fetching_kinds().filter(|(k, _)| !k.needs_ship()) {
        let mut show = Show::new(6, None);
        show.move_cursor(Vec2::new(1_300.0, 900.0));
        show.start(kind);
        show.finish();
        let first = show
            .film
            .iter()
            .position(|f| f.carried().is_some())
            .unwrap_or_else(|| panic!("{kind:?} never carried anything"));
        let f = &show.film[first];
        assert_eq!(f.carried(), Some(item), "{kind:?}");
        assert_eq!(f.phase(), Some(ActivityPhase::Fetching), "{kind:?}");
        let hatch = f.hatch().expect("a hatch");
        assert_eq!((hatch.site, hatch.pos.y), (HatchSite::Taskbar, FLOOR));
        assert!(hatch.open > 0.95, "{kind:?}: the lid is open first");
        // The lid hinged open over several frames...
        let opening: Vec<f32> = show.film[..first]
            .iter()
            .filter_map(|f| f.hatch().map(|h| h.open))
            .filter(|&o| o > 0.0 && o < 1.0)
            .collect();
        assert!(opening.len() >= 6, "{kind:?}: {opening:?}");
        assert!(opening.windows(2).all(|w| w[0] <= w[1]), "{kind:?}");
        // ...and it was shut again before he set anything up.
        let setup = show
            .film
            .iter()
            .position(|f| f.phase() == Some(ActivityPhase::Setup))
            .unwrap();
        assert!(first < setup, "{kind:?}");
        assert!(show.film[setup].hatch().is_none(), "{kind:?}");
        assert!(!show.film[..setup].iter().any(Frame::solid), "{kind:?}");
        // The way back ends the same way: last thing in, lid shut, seam gone.
        let packing: Vec<&Frame> = show
            .film
            .iter()
            .filter(|f| f.phase() == Some(ActivityPhase::PackingUp))
            .collect();
        let put_in = packing.iter().rposition(|f| f.carried().is_some()).unwrap();
        assert!(packing[put_in].hatch().unwrap().open > 0.95, "{kind:?}");
        let shut = packing[put_in + 1..]
            .iter()
            .filter_map(|f| f.hatch())
            .next_back()
            .unwrap();
        assert!(shut.open < 0.05 && shut.seam < 0.2, "{kind:?}: {shut:?}");
    }
}

#[test]
fn the_carried_item_stays_in_his_claw_while_he_walks() {
    let mut show = Show::new(8, None);
    show.start(ActivityKind::PrivateLunch);
    show.finish();
    let mut walked = 0;
    for f in &show.film {
        let Some(scene) = &f.scene else { continue };
        if f.carried().is_some() && f.anim.state == AnimState::Run && scene.hatch.is_none() {
            let d = scene.carried_at - f.foot;
            let side = if f.anim.dir.faces_right() { 1 } else { -1 };
            assert_eq!((d.x * side, d.y), (24 * SCALE, -38 * SCALE));
            walked += 1;
        }
    }
    assert!(walked > 5, "he carried it somewhere");
}

#[test]
fn ship_only_activities_wait_for_the_ship() {
    for kind in ActivityKind::ALL {
        let mut show = Show::new(9, None);
        let mut out = Vec::new();
        assert_eq!(
            show.pet.start_activity(kind, &mut out),
            !kind.needs_ship(),
            "{kind:?}"
        );
    }
}

// ------------------------------------------------------------------ crawlspace ---------

#[test]
fn crawlspace_pops_up_where_you_knock() {
    let mut show = Show::new(21, None);
    show.start(ActivityKind::CrawlspaceInspection);
    show.until_phase(ActivityPhase::Performing);
    assert!(!show.last.visible, "he is inside the taskbar");
    let lamp = show.last.props().iter().find_map(|p| match p {
        ActivityProp::Crawlspace { lamp, .. } => *lamp,
        _ => None,
    });
    assert!(lamp.unwrap().y > FLOOR, "his lamp shines through it");
    let mut finds = Vec::new();
    for x in [400.0f32, 1_500.0] {
        let pos = Vec2::new(x, FLOOR as f32 + 12.0);
        show.send(Input::TaskbarKnock { pos });
        show.until("he pops up", 12_000, |s| {
            let hatch = s.last.scene.as_ref().and_then(ActivityScene::peek_hatch);
            hatch.is_some_and(|h| h.open >= 1.0 && (h.pos.x as f32 - x).abs() < 3.0)
                && s.last.visible
                && s.last.carried().is_some()
        });
        assert!((show.last.foot.x as f32 - x).abs() < 3.0);
        assert_eq!(show.last.anim.state, AnimState::Excited);
        finds.push(show.last.carried().unwrap());
        // Only his upper half is above the floor.
        let clip = show.last.scene.as_ref().unwrap().rocky_clip_y.unwrap();
        assert!((FLOOR..FLOOR + 10).contains(&clip));
        show.run(600);
        assert!(
            show.said()
                .contains(&lines::souvenir(finds[finds.len() - 1])),
            "{:?}",
            show.said()
        );
    }
    assert_ne!(finds[0], finds[1], "another souvenir each time");
    show.finish();
    assert!(show.said().contains(&lines::CRAWL_DONE));
    show.assert_no_magic("crawlspace");
}

#[test]
fn three_quick_knocks_invite_him_into_the_taskbar() {
    let mut show = Show::new(22, None);
    let pos = Vec2::new(900.0, 1_040.0);
    show.send(Input::TaskbarKnock { pos });
    show.run(1_500);
    for _ in 0..2 {
        show.send(Input::TaskbarKnock { pos });
        show.run(200);
    }
    assert_eq!(show.pet.activity(), None, "too slow for an invitation");
    show.send(Input::TaskbarKnock { pos });
    assert_eq!(
        show.pet.activity().map(|a| a.0),
        Some(ActivityKind::CrawlspaceInspection)
    );
}

// ------------------------------------------------------------------ dominoes -----------

fn line_of(f: &Frame) -> Vec<Domino> {
    f.props()
        .iter()
        .find_map(|p| match p {
            ActivityProp::Dominoes { dominoes, .. } => Some(dominoes.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

#[test]
fn focus_grows_the_domino_line_silently_and_the_break_tips_it() {
    for rect in [None, Some(ship())] {
        let settings = Settings {
            pomodoro_focus_min: 15,
            ..calm()
        };
        let mut show = Show::with(settings, 31, rect);
        show.send(Input::MenuAction(MenuCmd::ToggleFocus));
        show.run(6_000);
        show.film.clear();
        // Up to the last minute of the session.
        show.run(14 * 60_000 - 10_000);
        // (The trophy for a first focus session is the toy box's, not an activity's.)
        let said = show.said();
        assert!(said.iter().all(|t| t.contains("TROPHY")), "{said:?}");
        for f in &show.film {
            assert!(f.heard.is_empty() || !f.said.is_empty(), "{:?}", f.heard);
        }
        let counts: Vec<usize> = show.film.iter().map(|f| line_of(f).len()).collect();
        assert!(
            counts.windows(2).all(|w| w[1] == w[0] || w[1] == w[0] + 1),
            "one at a time"
        );
        assert!(*counts.last().unwrap() >= 5, "{:?}", counts.last());
        let first = counts.iter().position(|&n| n == 1).unwrap() as u32 * DT;
        assert!(
            first >= FIRST_DOMINO_MS - 7_000,
            "the first one takes a while"
        );
        // Each was carried to its place from a hatch or the ship.
        let site = rect.map_or(HatchSite::Taskbar, |_| HatchSite::Ship);
        for (i, f) in show.film.iter().enumerate().skip(1) {
            if f.carried().is_some() && show.film[i - 1].carried().is_none() {
                assert_eq!(f.carried(), Some(CarriedItem::Domino));
                assert_eq!(f.hatch().unwrap().site, site);
            }
        }

        // Ding! The break tips them all.
        let n = show.pet.dominoes();
        show.film.clear();
        show.until("the cascade", 120_000, |s| {
            s.last.phase() == Some(ActivityPhase::Performing)
        });
        assert!(show.said().contains(&brain_lines::FOCUS_DONE));
        assert!(show.pet.dominoes() >= n);
        show.finish();
        let fallen: Vec<Vec<f32>> = show
            .film
            .iter()
            .map(|f| line_of(f).iter().map(|d| d.tilt).collect())
            .collect();
        // The fall runs down the line, first to last.
        let when = |i: usize| {
            fallen
                .iter()
                .position(|t| t.get(i).is_some_and(|&a| a > 0.2))
                .unwrap_or_else(|| panic!("domino {i} never fell"))
        };
        let starts: Vec<usize> = (0..n).map(when).collect();
        assert!(starts.windows(2).all(|w| w[0] < w[1]), "{starts:?}");
        assert!(show.said().contains(&lines::DOMINO_BREAK), "break time!");
        let rung = show.film.iter().any(|f| {
            f.props().iter().any(|p| {
                matches!(p, ActivityProp::Dominoes { bell: Some(b), .. } if b.swing.abs() > 0.05)
            })
        });
        assert!(rung, "the bell rings");
        assert_eq!(show.pet.dominoes(), 0, "all swept up");
        assert_eq!(show.last.scene, None);
    }
}

#[test]
fn a_knock_on_the_line_tips_it_early() {
    let mut show = Show::with(
        Settings {
            pomodoro_focus_min: 25,
            ..calm()
        },
        32,
        None,
    );
    show.send(Input::MenuAction(MenuCmd::ToggleFocus));
    show.run(8 * 60_000);
    let n = show.pet.dominoes();
    assert!(n >= 2, "{n}");
    let at = line_of(&show.last)[0].pos;
    show.film.clear();
    show.send(Input::TaskbarKnock {
        pos: at.as_vec2() - Vec2::new(0.0, 8.0),
    });
    show.until("the fall", 60_000, |s| {
        line_of(&s.last).iter().filter(|d| d.tilt > 1.0).count() == n
    });
    assert!(show.said().contains(&lines::DOMINO_DING));
    assert!(!show.said().contains(&lines::DOMINO_BREAK));
    show.until("sweeping", 60_000, |s| s.pet.activity().is_none());
    assert_eq!(show.pet.dominoes(), 0);
}

#[test]
fn the_line_never_outgrows_ten_and_survives_hiding() {
    let mut show = Show::with(
        Settings {
            pomodoro_focus_min: 60,
            ..calm()
        },
        33,
        None,
    );
    show.send(Input::MenuAction(MenuCmd::ToggleFocus));
    show.run(40 * 60_000);
    assert_eq!(show.pet.dominoes(), MAX_DOMINOES);
    assert_eq!(line_of(&show.last).len(), MAX_DOMINOES);
    let out = show.send(Input::HotkeyPressed);
    assert!(out.contains(&Output::HideActivity));
    show.run(1_000);
    show.send(Input::HotkeyPressed);
    show.tick();
    assert_eq!(line_of(&show.last).len(), MAX_DOMINOES, "still standing");
}

#[test]
fn domino_chain_passes_the_push_on() {
    let mut chain = DominoChain::default();
    for _ in 0..10 {
        chain.push();
    }
    for _ in 0..100 {
        chain.step(0.02);
    }
    assert_eq!(chain.fallen(), 0, "nothing falls by itself");
    chain.tip();
    let mut rings = 0;
    for _ in 0..600 {
        rings += usize::from(chain.step(0.02));
    }
    assert_eq!((chain.fallen(), rings), (10, 1));
    assert!(chain.is_settled());
}

// ------------------------------------------------------------------ first contact ------

#[test]
fn first_contact_copies_the_cursor_after_a_beat() {
    let mut show = Show::new(41, None);
    show.move_cursor(Vec2::new(1_200.0, 950.0));
    show.start(ActivityKind::CursorFirstContact);
    show.until_phase(ActivityPhase::Performing);
    // Let him settle into the conversation, then make one sudden move.
    show.run(1_500);
    let before = show.last.foot.x;
    show.move_cursor(Vec2::new(1_330.0, 950.0));
    let mut reacted = None;
    for i in 1..60u32 {
        show.tick();
        // Creeping closer is slow; copying a 130 px move is not.
        if (show.last.foot.x - before).abs() > 30 {
            reacted = Some(i * DT);
            break;
        }
    }
    let reacted = reacted.expect("he copies the move");
    assert!(
        (MIMIC_DELAY_MS..MIMIC_DELAY_MS + 500).contains(&reacted),
        "{reacted} ms"
    );
}

#[test]
fn the_gift_is_opened_by_a_click_and_the_empty_capsule_goes_home() {
    let mut show = Show::new(42, None);
    show.move_cursor(Vec2::new(1_200.0, 900.0));
    show.start(ActivityKind::CursorFirstContact);
    let capsule = |f: &Frame| {
        f.props().iter().find_map(|p| match p {
            ActivityProp::GiftCapsule { pos, spin, open } => Some((*pos, *spin, *open)),
            _ => None,
        })
    };
    show.until("the toss", 60_000, |s| capsule(&s.last).is_some());
    let mut top = FLOOR;
    while let Some((pos, spin, _)) = capsule(&show.last) {
        top = top.min(pos.y);
        if spin == 0.0 && pos.y > FLOOR - 40 {
            break;
        }
        show.tick();
    }
    assert!(top < FLOOR - 90, "it flies in an arc, up to {top}");
    let (pos, ..) = capsule(&show.last).unwrap();
    assert!((pos.x - 1_200).abs() < 220, "towards the cursor: {pos:?}");
    show.run(500);
    show.send(Input::TaskbarKnock { pos: pos.as_vec2() });
    show.run(600);
    assert!(show.said().contains(&lines::CONTACT_OPENED));
    assert_eq!(show.last.anim.state, AnimState::Excited, "he cheers");
    assert_eq!(capsule(&show.last).unwrap().2, 1.0);
    show.finish();
    let back = show.film.iter().filter_map(Frame::carried).next_back();
    assert_eq!(back, Some(CarriedItem::EmptyCapsule));
    show.assert_no_magic("first contact");
}

#[test]
fn a_cursor_resting_low_gets_a_visitor_now_and_then() {
    let mut show = Show::new(43, None);
    // High up nobody minds it; moving all the time is not an invitation either.
    let mut starts = 0;
    for i in 0..(20 * 60_000 / DT) {
        if i % 900 == 0 {
            // A pause of half a minute in the lower part of the screen.
            show.move_cursor(Vec2::new(900.0 + (i % 7) as f32, 900.0));
        }
        let before = show.pet.activity();
        show.tick();
        if before.is_none() && show.pet.activity().is_some() {
            starts += 1;
            assert_eq!(
                show.pet.activity().map(|a| a.0),
                Some(ActivityKind::CursorFirstContact)
            );
            let loud = show.film.iter().flat_map(|f| &f.heard);
            assert!(loud.clone().all(|&(_, g)| g <= SPONTANEOUS_GAIN));
        }
    }
    assert_eq!(starts, 1, "once in a while, not all the time");
}

// ------------------------------------------------------------------ bowling ------------

fn pins_of(f: &Frame) -> Vec<Pin> {
    f.props()
        .iter()
        .find_map(|p| match p {
            ActivityProp::BowlingPins { pins } => Some(pins.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

#[test]
fn bowling_knocks_pins_down_and_counts_them() {
    let mut show = Show::new(51, None);
    show.start(ActivityKind::PressureBallBowling);
    show.until_phase(ActivityPhase::Performing);
    let pins = pins_of(&show.last);
    assert_eq!(pins.len(), PINS);
    assert!(pins.iter().all(|p| p.standing && p.angle == 0.0));
    show.until("the score", 40_000, |s| {
        s.said()
            .iter()
            .any(|t| *t == lines::BOWL_PERFECT || t.contains("ins") && t.contains('!'))
    });
    show.finish();
    let ball: Vec<(IVec2, f32)> = show
        .film
        .iter()
        .flat_map(|f| f.props())
        .filter_map(|p| match p {
            ActivityProp::PressureBall {
                center,
                angle,
                inflate,
            } if *inflate >= 1.0 => Some((*center, *angle)),
            _ => None,
        })
        .collect();
    // It really rolls: the turn matches the way travelled.
    let (first, last) = (ball[0], ball[ball.len() - 1]);
    let way = (last.0.x - first.0.x) as f32;
    let turn = (last.1 - first.1) * (BALL_R_1X * SCALE) as f32;
    assert!(way.abs() > 200.0, "{way}");
    assert!(
        (way - turn).abs() < way.abs() * 0.15 + 30.0,
        "{way} / {turn}"
    );
    // The pins fell one after the other, on impact, and the score is honest.
    let down_at: Vec<usize> = show
        .film
        .iter()
        .map(|f| pins_of(f).iter().filter(|p| !p.standing).count())
        .collect();
    let down = *down_at.iter().max().unwrap();
    assert!(down >= 1);
    let score = lines::bowling_score(down);
    assert!(show.said().contains(&score.as_str()), "{:?}", show.said());
    show.assert_no_magic("bowling");
}

#[test]
fn you_can_fling_the_ball_yourself() {
    let mut show = Show::new(52, None);
    show.start(ActivityKind::PressureBallBowling);
    show.until_phase(ActivityPhase::Performing);
    show.run(400);
    let from = show.last.foot.as_vec2() - Vec2::new(0.0, 60.0);
    let pin = pins_of(&show.last)[0].pos.as_vec2();
    let dir = (pin.x - from.x).signum();
    show.send(Input::RockyDragStart { cursor: from });
    assert_eq!(
        show.pet.brain_state(),
        BrainState::Activity,
        "part of the game"
    );
    let mut cursor = from;
    for _ in 0..8 {
        cursor += Vec2::new(dir * 26.0, -6.0);
        show.send(Input::RockyDragMove { cursor });
        show.tick();
    }
    show.send(Input::RockyDragEnd { cursor });
    show.until("the end of the roll", 40_000, |s| {
        s.last.phase() == Some(ActivityPhase::PackingUp)
    });
    let down = show
        .film
        .iter()
        .map(|f| pins_of(f).iter().filter(|p| !p.standing).count())
        .max();
    assert!(down >= Some(1), "{down:?}");
    show.finish();
    assert_eq!(show.pet.brain_state(), BrainState::Roaming);
}

#[test]
fn pins_obey_gravity_and_momentum() {
    let mut rng = fastrand::Rng::with_seed(4);
    let mut deck = PinDeck::new(2.0);
    while deck.stand(600.0, 1.0, 1_000.0, &mut rng) {}
    assert_eq!(deck.pins.len(), PINS);
    for _ in 0..200 {
        deck.step(0.01, None, &mut rng);
    }
    assert_eq!(deck.down(), 0, "they stand by themselves");
    let mut x = 400.0;
    for _ in 0..600 {
        x += 480.0 * 0.004;
        deck.step(0.004, Some((x, 76.0, 480.0)), &mut rng);
    }
    for _ in 0..600 {
        deck.step(0.01, None, &mut rng);
    }
    assert!(deck.is_settled());
    assert!(deck.down() >= 3, "{}", deck.down());
    for p in &deck.pins {
        assert!(p.pos.is_finite() && p.pos.y <= 1_012.0, "on the floor");
        if !p.standing {
            assert!((p.angle.abs() - FRAC_PI_2).abs() < 0.3, "flat: {}", p.angle);
            assert!(p.pos.x >= 595.0, "pushed along");
        }
    }
}

// ------------------------------------------------------------------ lunch --------------

#[test]
fn peeking_at_lunch_is_a_scandal() {
    // Hovering, clicking him, and clicking the screen are all peeking.
    for how in 0..3 {
        let mut show = Show::new(61 + how, None);
        show.start(ActivityKind::PrivateLunch);
        show.until_phase(ActivityPhase::Performing);
        show.run(2_000);
        assert!(!show.said().contains(&lines::LUNCH_SCANDAL));
        let feet = show.last.foot;
        let at = feet.as_vec2() - Vec2::new(20.0, 70.0);
        match how {
            0 => show.move_cursor(at),
            1 => {
                show.send(Input::RockyClick);
            }
            _ => {
                show.send(Input::TaskbarKnock { pos: at });
            }
        }
        show.run(700);
        assert!(show.said().contains(&lines::LUNCH_SCANDAL), "{how}");
        assert_eq!(lines::LUNCH_SCANDAL, "HUMAN!! NO WATCH EAT!! BAD BAD BAD!!");
        assert!(show.last.foot.y < feet.y - 40, "up over the screen");
        assert_eq!(show.last.anim.state, AnimState::Excited);
        assert!(show.last.visible);
        show.finish();
        assert!(show.said().contains(&lines::LUNCH_PEEKED));
        show.assert_no_magic("a spoiled lunch");
    }
    // Left alone he eats in peace.
    let mut show = Show::new(64, None);
    show.move_cursor(Vec2::new(100.0, 100.0));
    show.start(ActivityKind::PrivateLunch);
    show.finish();
    assert!(show.said().contains(&lines::LUNCH_POLITE));
    assert!(
        show.said().contains(&lines::LUNCH_MUNCH[0]),
        "muffled munching"
    );
}

#[test]
fn the_screen_unfolds_panel_by_panel_and_hides_him() {
    let mut show = Show::new(65, None);
    show.start(ActivityKind::PrivateLunch);
    show.finish();
    let panels: Vec<f32> = show
        .film
        .iter()
        .flat_map(|f| f.props())
        .filter_map(|p| match p {
            ActivityProp::PrivacyScreen { panels, .. } => Some(*panels),
            _ => None,
        })
        .collect();
    let top = panels.iter().position(|&p| p >= 3.0).unwrap();
    assert!(top > 20, "over a second, not at once");
    assert!(panels[..top].windows(2).all(|w| w[0] <= w[1]));
    assert!(*panels.last().unwrap() < 0.3, "folded up again");
    // The unfolded screen covers the place where he eats.
    let f = show
        .film
        .iter()
        .find(|f| {
            f.props()
                .iter()
                .any(|p| matches!(p, ActivityProp::PrivacyScreen { panels, .. } if *panels >= 3.0))
        })
        .unwrap();
    let (canvas, rect) = render_activity(f.scene.as_ref().unwrap(), 2);
    let middle = f.foot - IVec2::new(0, 30 * SCALE) - rect.top_left();
    for dx in -60..60 {
        assert_eq!(canvas.alpha(middle.x + dx, middle.y), 255, "see-through!");
    }
}

// ------------------------------------------------------------------ the clock ----------

#[test]
fn base_six_time_is_exact() {
    for n in 0..2_000u32 {
        assert_eq!(u32::from_str_radix(&base6(n, 1), 6), Ok(n));
    }
    assert_eq!(base6(0, 3), "000");
    assert_eq!(base6(35, 1), "55");
    assert_eq!(base6(36, 1), "100");
    let day = 1_765_065_600_000u64; // 2025-12-07 00:00 UTC
    for minute in 0..24 * 60u32 {
        let text = base_six_clock(day + u64::from(minute) * MINUTE + 59_999, 0);
        let (h, m) = text.split_once(':').unwrap();
        assert_eq!((h.len(), m.len()), (2, 3), "{text}");
        assert!(text.chars().all(|c| c == ':' || ('0'..='5').contains(&c)));
        let read = |s: &str| u32::from_str_radix(s, 6).unwrap();
        assert_eq!(read(h) * 60 + read(m), minute);
    }
    assert_eq!(base_six_clock(day, 0), "00:000");
    assert_eq!(base_six_clock(day + 642 * MINUTE, 0), "14:110", "10:42");
    assert_eq!(base_six_clock(day + 1_439 * MINUTE, 0), "35:135", "23:59");
    // Local time, east and west of UTC, around midnight.
    assert_eq!(time_of_day(day, 330), (5, 30));
    assert_eq!(time_of_day(day, -300), (19, 0));
    assert_eq!(base_six_clock(day, 330), "05:050");
}

#[test]
fn the_base_six_clock_shows_the_real_time_in_the_corner() {
    let mut show = Show::new(71, None);
    show.pet.set_utc_offset_minutes(330);
    show.start(ActivityKind::BaseSixClock);
    show.until("the show", 60_000, |s| {
        s.last.phase() == Some(ActivityPhase::Performing)
    });
    show.run(200);
    let (center, text) = show
        .last
        .props()
        .iter()
        .find_map(|p| match p {
            ActivityProp::BaseSixClock { center, text, peel } if *peel == 0.0 => {
                Some((*center, text.clone()))
            }
            _ => None,
        })
        .expect("stuck to the taskbar");
    assert_eq!(text, base_six_clock(show.now_ms, 330));
    assert!(center.x > 1_920 - 130 && center.y > FLOOR, "{center:?}");
    assert_eq!(show.last.anim.state, AnimState::Happy, "a proud grin");
    show.finish();
    assert!(show.said().contains(&lines::CLOCK_PEEL));
    show.assert_no_magic("the clock");
}

// ------------------------------------------------------------------ jam & sonar --------

#[test]
fn the_jam_echoes_your_clicks_in_harmony() {
    let notes_near = |f: &Frame, at: Vec2| {
        f.props()
            .iter()
            .filter_map(|p| match p {
                ActivityProp::Jam { notes, .. } => Some(notes),
                _ => None,
            })
            .flatten()
            .filter(|n| (n.pos.x as f32 - at.x).abs() < 60.0)
            .count()
    };
    let mut show = Show::new(81, None);
    show.start(ActivityKind::TaskbarJam);
    show.until_phase(ActivityPhase::Performing);
    show.run(1_000);
    let mut used = [false; 5];
    let at = Vec2::new(300.0, 1_030.0);
    assert_eq!(notes_near(&show.last, at), 0);
    show.send(Input::TaskbarKnock { pos: at });
    show.run(900);
    assert!(
        show.film
            .iter()
            .rev()
            .take(28)
            .any(|f| notes_near(f, at) >= 2),
        "a chord where you clicked"
    );
    show.finish();
    for f in &show.film {
        for p in f.props() {
            if let ActivityProp::Jam { pads, .. } = p {
                for (u, k) in used.iter_mut().zip(pads) {
                    *u |= *k > 0.9;
                }
            }
        }
    }
    assert_eq!(used, [true; 5], "all five limbs play");
    let said = show.said();
    assert!(said.contains(&lines::JAM_BOW) && said.contains(&lines::JAM_ECHO));
}

#[test]
fn sonar_rings_grow_fade_and_find_the_human() {
    let mut show = Show::new(82, None);
    show.move_cursor(Vec2::new(1_150.0, 850.0));
    show.start(ActivityKind::SonarPing);
    show.finish();
    let mut labels: Vec<String> = Vec::new();
    let mut widest = 0;
    for pair in show.film.windows(2) {
        let sonar = |f: &Frame| {
            f.props().iter().find_map(|p| match p {
                ActivityProp::Sonar {
                    center,
                    rings,
                    labels,
                } => Some((*center, rings.clone(), labels.clone())),
                _ => None,
            })
        };
        let (Some(a), Some(b)) = (sonar(&pair[0]), sonar(&pair[1])) else {
            continue;
        };
        assert_eq!(a.0, b.0, "concentric");
        for l in &b.2 {
            if !labels.contains(&l.text) {
                labels.push(l.text.clone());
            }
        }
        for r in &b.1 {
            widest = widest.max(r.radius);
            assert!((0.0..=1.0).contains(&r.strength));
            // The wider, the fainter.
            let outer = b.1.iter().filter(|o| o.radius > r.radius);
            assert!(outer.clone().all(|o| o.strength <= r.strength));
        }
        if a.1.len() == b.1.len() {
            for (x, y) in a.1.iter().zip(&b.1) {
                assert!(y.radius > x.radius || y.radius < 40, "they expand");
            }
        }
    }
    labels.sort();
    assert_eq!(
        labels,
        ["HEARTBEAT: 72 BPM", "LOUD RECTANGLE", "WARM HUMAN"]
    );
    assert!(widest > 350, "across the lower desktop: {widest}");
}

// ------------------------------------------------------------------ the ship -----------

fn chain_of(f: &Frame) -> Option<(IVec2, IVec2, Option<Catch>, Option<i32>)> {
    f.props().iter().find_map(|p| match p {
        ActivityProp::FishingChain {
            tip,
            hook,
            caught,
            waterline,
            ..
        } => Some((*tip, *hook, *caught, *waterline)),
        _ => None,
    })
}

#[test]
fn ship_fishing_lets_the_chain_down_to_the_taskbar_and_reels_something_up() {
    let mut show = Show::new(91, Some(ship()));
    show.start(ActivityKind::ShipFishing);
    show.until_phase(ActivityPhase::Performing);
    assert!(show.last.on_ship, "from the roof");
    let (tip, hook, caught, waterline) = chain_of(&show.last).unwrap();
    assert!(
        tip.y < ship().top && hook.y > FLOOR - 60,
        "{tip:?} {hook:?}"
    );
    assert!((tip.x - hook.x).abs() < 30);
    assert!(
        tip.x < ship().left || tip.x > ship().right,
        "clear of the hull"
    );
    assert_eq!((caught, waterline), (None, None));
    show.finish();
    let catches: Vec<Catch> = {
        let mut v: Vec<Catch> = show.film.iter().filter_map(|f| chain_of(f)?.2).collect();
        v.dedup();
        v
    };
    assert_eq!(catches.len(), 2, "{catches:?}");
    assert_ne!(catches[0], catches[1]);
    for c in catches {
        assert!(show.said().contains(&lines::catch(c)));
    }
    assert!(show.said().contains(&lines::FISH_DONE));
    show.assert_no_magic("ship fishing");
}

#[test]
fn without_the_ship_he_fishes_in_the_crawlspace() {
    let mut show = Show::new(92, None);
    show.start(ActivityKind::ShipFishing);
    show.until_phase(ActivityPhase::Performing);
    let (_, hook, _, waterline) = chain_of(&show.last).unwrap();
    assert_eq!(waterline, Some(FLOOR));
    assert!(hook.y > FLOOR, "down the hatch");
    let hatch = show.last.hatch().expect("a fishing hole");
    assert!(hatch.open >= 1.0 && (hatch.pos.x - hook.x).abs() < 30);
    show.finish();
    show.assert_no_magic("crawlspace fishing");
}

#[test]
fn swimming_over_the_hook_gets_your_cursor_caught() {
    let mut show = Show::new(93, Some(ship()));
    show.start(ActivityKind::ShipFishing);
    show.until_phase(ActivityPhase::Performing);
    let hook = chain_of(&show.last).unwrap().1;
    for i in 0..30 {
        let jitter = (i % 3) as f32;
        show.move_cursor(hook.as_vec2() + Vec2::new(jitter, 4.0));
        show.tick();
        if chain_of(&show.last).is_some_and(|c| c.2 == Some(Catch::Cursor)) {
            break;
        }
    }
    assert_eq!(chain_of(&show.last).unwrap().2, Some(Catch::Cursor));
    show.run(4_000);
    assert!(show.said().contains(&lines::catch(Catch::Cursor)));
}

#[test]
fn the_hull_walk_tightens_five_bolts_on_a_tether() {
    let mut show = Show::new(94, Some(ship()));
    show.start(ActivityKind::TetheredHullWalk);
    show.until_phase(ActivityPhase::Performing);
    show.run(2_800);
    // A nudge in zero-G: wheee!
    show.send(Input::RockyClick);
    let start = show.film.len();
    show.run(700);
    assert!(show.said().contains(&lines::HULL_SPIN));
    let mut facings: Vec<_> = show.film[start..].iter().map(|f| f.anim.dir).collect();
    facings.dedup();
    assert!(facings.len() >= 4, "he spins: {facings:?}");
    show.finish();

    let tether = |f: &Frame| {
        f.props().iter().find_map(|p| match p {
            ActivityProp::Tether {
                anchor,
                end,
                bolts,
                sparks,
                ..
            } => Some((*anchor, *end, bolts.clone(), sparks.len())),
            _ => None,
        })
    };
    let mut tight = [0.0f32; 5];
    let mut sparked = 0;
    for f in &show.film {
        let Some((anchor, end, bolts, sparks)) = tether(f) else {
            continue;
        };
        assert_eq!(bolts.len(), 5);
        assert_eq!(anchor.y, ship().top, "clipped to the roof");
        for (t, b) in tight.iter_mut().zip(&bolts) {
            assert!(b.tight >= *t, "bolts stay tight");
            *t = b.tight;
            assert!(ship().contains(b.pos));
        }
        sparked += sparks;
        if f.phase() == Some(ActivityPhase::Performing) {
            // The tether holds on to him.
            let d = (end - f.foot).as_vec2();
            assert!(d.x.abs() < 30.0 && (d.y + 68.0).abs() < 30.0, "{d:?}");
        }
    }
    assert_eq!(tight, [1.0; 5]);
    assert!(sparked > 20, "tiny sparks");
    assert!(show.said().contains(&lines::HULL_DONE));
    show.assert_no_magic("the hull walk");
}

#[test]
fn minimizing_the_ship_mid_walk_brings_him_down_tidily() {
    let mut show = Show::new(95, Some(ship()));
    show.start(ActivityKind::TetheredHullWalk);
    show.until_phase(ActivityPhase::Performing);
    show.run(3_000);
    show.send(Input::ShipMinimized);
    show.until("the stage is clear", 1_200, |s| s.last.scene.is_none());
    show.until("back on the taskbar", 6_000, |s| s.last.foot.y == FLOOR);
    show.run(4_000);
    assert_eq!(show.pet.brain_state(), BrainState::Roaming);
}

#[test]
fn moving_the_ship_calls_the_valet() {
    let mut show = Show::new(96, Some(ship()));
    show.film.clear();
    // Dragged in many small moves, in two bursts.
    let mut rect = ship();
    for i in 0..40 {
        rect = rect.offset(IVec2::new(-7, if i % 2 == 0 { 2 } else { -1 }));
        show.send(Input::ShipMoved { rect });
        show.tick();
        assert_eq!(show.pet.activity(), None, "not while it moves");
    }
    show.run(VALET_AFTER_MS + 100);
    assert_eq!(
        show.pet.activity().map(|a| a.0),
        Some(ActivityKind::ValetParking)
    );
    show.finish();
    let px = landing_precision(rect, monitor().work);
    let grade = lines::landing(px);
    assert!(grade.starts_with(&format!("Landing precision: {px} px!")));
    assert!(show.said().contains(&grade.as_str()), "{:?}", show.said());
    assert_eq!(lines::landing(3), "Landing precision: 3 px! Amaze!");
    // Left, right and stop, with both wands lit; then the tape up to the keel.
    let mut signals = Vec::new();
    let mut tape = 0;
    let performed = |f: &&Frame| f.phase() == Some(ActivityPhase::Performing);
    for p in show.film.iter().filter(performed).flat_map(|f| f.props()) {
        match p {
            ActivityProp::ValetWands { signal, glow, .. }
                if *glow > 0.9 && !signals.contains(signal) =>
            {
                signals.push(*signal);
            }
            ActivityProp::TapeMeasure { from, to, label } => {
                assert_eq!(from.x, to.x, "straight up");
                if !label.is_empty() {
                    assert_eq!(*label, format!("{px} PX"));
                    assert_eq!(to.y, rect.bottom, "up to the keel");
                    tape += 1;
                }
            }
            _ => {}
        }
    }
    for want in [ValetSignal::Left, ValetSignal::Right, ValetSignal::Stop] {
        assert!(signals.contains(&want), "{want:?} in {signals:?}");
    }
    assert!(tape > 10);
    show.assert_no_magic("valet parking");
}

#[test]
fn a_nudge_is_not_worth_a_valet() {
    let mut show = Show::new(97, Some(ship()));
    let rect = ship().offset(IVec2::new(6, 4));
    show.send(Input::ShipMoved { rect });
    show.run(4_000);
    assert_eq!(show.pet.activity(), None);
    // Nor is a move while the human focuses.
    show.send(Input::MenuAction(MenuCmd::ToggleFocus));
    show.run(6_000);
    let rect = ship().offset(IVec2::new(-200, 0));
    show.send(Input::ShipMoved { rect });
    show.run(20_000);
    assert_eq!(show.pet.activity(), None);
}

#[test]
fn landing_precision_measures_the_parking_lane() {
    let work = monitor().work;
    for (x, want) in [
        (0, 0),
        (40, 0),
        (43, 3),
        (60, 20),
        (77, 3),
        (-3, 3),
        (1_000, 0),
    ] {
        let hull = IRect::from_xywh(x, 300, 500, 400);
        assert_eq!(landing_precision(hull, work), want, "{x}");
    }
}

// ------------------------------------------------------------------ night watch --------

#[test]
fn an_idle_human_gets_a_night_watch_and_a_shift_report() {
    let settings = Settings {
        sleep_timeout_s: 60,
        ..calm()
    };
    let mut show = Show::with(settings, 101, None);
    show.move_cursor(Vec2::new(1_200.0, 500.0));
    show.run(WATCH_IDLE_MS - 5_000);
    assert_eq!(
        show.pet.brain_state(),
        BrainState::Sleeping,
        "a cozy nap first"
    );
    assert_eq!(show.pet.activity(), None);
    show.film.clear();
    show.run(6_000);
    assert_eq!(
        show.pet.activity().map(|a| a.0),
        Some(ActivityKind::NightWatch)
    );
    show.until_phase(ActivityPhase::Performing);
    let camp = |f: &Frame| {
        f.props().iter().find_map(|p| match p {
            ActivityProp::NightWatch {
                blanket,
                lantern,
                glow,
                sparks,
                ..
            } => Some((*blanket, *lantern, *glow, sparks.len())),
            _ => None,
        })
    };
    let (blanket, lantern, glow, _) = camp(&show.last).unwrap();
    assert!(
        (blanket.x - 1_200).abs() < 160,
        "beside the cursor: {blanket:?}"
    );
    assert_eq!((lantern.y, glow), (FLOOR, 1.0));
    // He stays for as long as it takes, shooing sparks.
    show.run(60_000);
    assert_eq!(show.last.phase(), Some(ActivityPhase::Performing));
    assert!(show.film.iter().any(|f| camp(f).is_some_and(|c| c.3 > 0)));
    assert!(show.said().contains(&lines::WATCH_SHOO[0]));
    // Good morning!
    show.film.clear();
    show.move_cursor(Vec2::new(1_260.0, 520.0));
    show.run(500);
    let report = show.said().join("\n");
    assert!(report.starts_with("You back!"), "{report}");
    let seconds: u32 = report
        .split("Watch was ")
        .nth(1)
        .and_then(|s| s.split(' ').next())
        .and_then(|s| s.parse().ok())
        .expect("how long");
    assert!((55..90).contains(&seconds), "{seconds}");
    assert!(report.contains(&format!("In base six, {}.", base6(seconds, 1))));
    show.finish();
    show.assert_no_magic("the night watch");
}

#[test]
fn late_at_night_he_keeps_watch_sooner() {
    let mut show = Show::new(102, None);
    // 14:40 UTC is 00:40 ten hours further east.
    show.pet.set_utc_offset_minutes(600);
    show.move_cursor(Vec2::new(800.0, 500.0));
    show.run(WATCH_NIGHT_IDLE_MS + 2_000);
    assert_eq!(
        show.pet.activity().map(|a| a.0),
        Some(ActivityKind::NightWatch)
    );
}

#[test]
fn a_human_who_sent_him_to_bed_or_focuses_gets_no_watch() {
    let mut show = Show::new(103, None);
    show.move_cursor(Vec2::new(800.0, 500.0));
    show.send(Input::MenuAction(MenuCmd::TakeNap));
    show.run(WATCH_IDLE_MS + 60_000);
    assert_eq!(show.pet.brain_state(), BrainState::Sleeping);

    let settings = Settings {
        pomodoro_focus_min: 30,
        ..calm()
    };
    let mut show = Show::with(settings, 104, None);
    show.move_cursor(Vec2::new(800.0, 500.0));
    show.send(Input::MenuAction(MenuCmd::ToggleFocus));
    show.run(12 * 60_000);
    let watched = show
        .film
        .iter()
        .any(|f| f.act.map(|a| a.0) == Some(ActivityKind::NightWatch));
    assert!(!watched);
}

/// Any ship, any cursor, knocks and clicks in between, and (half the time) an interruption
/// at a bad moment: still nothing pops in or out.
#[test]
fn no_magic_wherever_the_ship_is_and_whenever_you_interrupt() {
    for round in 0..16 * ActivityKind::ALL.len() {
        let kind = ActivityKind::ALL[round % ActivityKind::ALL.len()];
        let mut rng = fastrand::Rng::with_seed(round as u64);
        let w = rng.i32(320..900);
        let rect = IRect::from_xywh(
            rng.i32(-100..2_020 - w),
            rng.i32(150..600),
            w,
            rng.i32(240..500),
        );
        let has_ship = kind.needs_ship() || rng.u32(..3) > 0;
        let mut show = Show::new(round as u64, has_ship.then_some(rect));
        show.run(rng.u32(..12_000));
        let anywhere =
            |rng: &mut fastrand::Rng| Vec2::new(rng.f32() * 1_920.0, 500.0 + rng.f32() * 560.0);
        show.move_cursor(anywhere(&mut rng));
        show.start(kind);
        let stop_at = rng.bool().then(|| rng.u32(30..1_500));
        let mut i = 0;
        while show.pet.activity().is_some() || show.last.scene.is_some() {
            i += 1;
            assert!(i < 6_000, "{kind:?}, round {round}: never ends");
            if stop_at == Some(i) {
                show.send(match rng.u32(..3) {
                    0 => Input::MenuAction(MenuCmd::JazzHands),
                    1 => Input::MenuAction(MenuCmd::ToggleFocus),
                    _ => Input::ShipMinimized,
                });
            }
            match rng.u32(..360) {
                0..=3 => {
                    let pos = Vec2::new(anywhere(&mut rng).x, FLOOR as f32 + 8.0);
                    show.send(Input::TaskbarKnock { pos });
                }
                4 | 5 => {
                    let pos = anywhere(&mut rng);
                    show.move_cursor(pos);
                }
                6 if show.last.phase() == Some(ActivityPhase::Performing) => {
                    show.send(Input::RockyClick);
                }
                _ => {}
            }
            show.tick();
        }
        show.run(2_000);
        show.assert_no_magic(&format!("{kind:?}, round {round}"));
    }
}

// ------------------------------------------------------------------ interruptions ------

#[test]
fn a_click_interrupts_briskly_but_tidily() {
    for kind in ActivityKind::ALL {
        let mut show = Show::new(111, Some(ship()));
        show.move_cursor(Vec2::new(1_500.0, 800.0));
        show.start(kind);
        show.until("something to put away", 60_000, |s| {
            s.last.phase() == Some(ActivityPhase::Setup)
                && (s.last.carried().is_some() || !s.last.props().is_empty())
                || s.last.phase() == Some(ActivityPhase::Performing)
        });
        let had_things = show.last.solid() || show.last.carried().is_some();
        show.send(Input::MenuAction(MenuCmd::JazzHands));
        let from = show.film.len();
        // Rocky answers at once, unless he first has to climb out of the taskbar.
        if kind != ActivityKind::CrawlspaceInspection {
            assert_eq!(show.pet.brain_state(), BrainState::Greeting, "{kind:?}");
        }
        let limit = if kind == ActivityKind::CrawlspaceInspection {
            4_000
        } else {
            BRISK_STOW_MS + 100
        };
        show.until("an empty stage", limit, |s| {
            s.last.scene.is_none() && s.pet.activity().is_none()
        });
        if kind == ActivityKind::CrawlspaceInspection {
            assert_eq!(
                show.pet.brain_state(),
                BrainState::Greeting,
                "then he waves"
            );
            continue;
        }
        // The things fold into a hatch over several frames, then the lid shuts.
        let ghost: Vec<&ActivityScene> = show.film[from..]
            .iter()
            .filter_map(|f| f.scene.as_ref())
            .collect();
        if had_things {
            assert!(ghost.len() > 15, "{kind:?}: {}", ghost.len());
            assert!(ghost.iter().all(|s| s.phase == ActivityPhase::PackingUp));
            assert!(ghost.windows(2).all(|w| w[0].stow <= w[1].stow));
            assert!(ghost.iter().any(|s| s.stow > 0.2 && s.stow < 0.8));
            assert!(ghost.iter().any(|s| s.hatch.unwrap().open > 0.9));
            let last = ghost.last().unwrap();
            assert!(last.props.is_empty() && last.carried_item.is_none());
            assert!(last.hatch.unwrap().open < 0.1, "{kind:?}");
        }
        show.run(4_000);
        assert_eq!(show.pet.brain_state(), BrainState::Roaming, "{kind:?}");
    }
}

#[test]
fn hiding_fullscreen_and_quitting_clear_the_stage_at_once() {
    for kind in ActivityKind::ALL {
        for how in 0..3 {
            let mut show = Show::new(112, Some(ship()));
            show.move_cursor(Vec2::new(1_500.0, 800.0));
            show.start(kind);
            show.until_phase(ActivityPhase::Performing);
            show.until("a scene", 5_000, |s| s.last.scene.is_some());
            let out = match how {
                0 => show.send(Input::MenuAction(MenuCmd::ToggleHide)),
                1 => show.send(Input::FullscreenChanged(true)),
                _ => show.send(Input::MenuAction(MenuCmd::Quit)),
            };
            assert!(out.contains(&Output::HideActivity), "{kind:?} {how}");
            if how == 2 {
                assert_eq!(out.last(), Some(&Output::Exit));
                continue;
            }
            assert_eq!(show.pet.activity(), None);
            show.run(1_000);
            assert!(show.last.scene.is_none() && !show.last.visible);
            // Back again he simply roams; nothing is left over.
            show.send(if how == 0 {
                Input::MenuAction(MenuCmd::ToggleHide)
            } else {
                Input::FullscreenChanged(false)
            });
            show.run(8_000);
            assert!(show.last.scene.is_none() && show.last.visible);
            assert!(show.last.foot.y <= FLOOR);
        }
    }
}

#[test]
fn drags_settings_focus_and_monitors_interrupt_too() {
    for kind in ActivityKind::ALL {
        for how in 0..5 {
            let mut show = Show::new(113, Some(ship()));
            show.start(kind);
            show.until_phase(ActivityPhase::Setup);
            show.run(1_200);
            let cursor = show.last.foot.as_vec2() - Vec2::new(0.0, 60.0);
            match how {
                0 => {
                    show.send(Input::RockyDragStart { cursor });
                    assert_eq!(show.pet.brain_state(), BrainState::Dragged, "{kind:?}");
                    show.run(1_200);
                    show.send(Input::RockyDragEnd { cursor });
                }
                1 => {
                    let out = show.send(Input::MenuAction(MenuCmd::OpenSettings));
                    assert!(out.contains(&Output::OpenSettingsDialog));
                }
                2 => {
                    show.send(Input::MenuAction(MenuCmd::ToggleFocus));
                }
                3 => {
                    show.send(Input::MenuAction(MenuCmd::TogglePause));
                }
                _ => {
                    let small = IRect::from_xywh(0, 0, 1280, 720);
                    let monitors = vec![Monitor::with_bottom_taskbar(small, 40, 96)];
                    show.send(Input::MonitorsChanged(monitors));
                }
            }
            show.until("a clear stage", 4_500, |s| {
                s.pet.activity().is_none() && s.last.scene.is_none()
            });
            show.run(9_000);
            let floor = if how == 4 { 680 } else { FLOOR };
            assert!(show.last.foot.y <= floor, "{kind:?} {how}");
            assert!(show.last.visible, "{kind:?} {how}");
            let want = if how == 3 {
                BrainState::Idle
            } else {
                BrainState::Roaming
            };
            assert_eq!(show.pet.brain_state(), want, "{kind:?} {how}");
        }
    }
}

// ------------------------------------------------------------------ pacing -------------

#[test]
fn do_something_fun_starts_one_right_away() {
    let mut seen = Vec::new();
    for seed in 0..40 {
        let mut show = Show::new(200 + seed, (seed % 2 == 0).then(ship));
        show.send(Input::MenuAction(MenuCmd::RandomActivity));
        let (kind, phase) = show.pet.activity().expect("at once");
        assert_eq!(phase, ActivityPhase::Fetching);
        assert!(seed % 2 == 0 || !kind.needs_ship());
        if !seen.contains(&kind) {
            seen.push(kind);
        }
    }
    assert!(seen.len() >= 9, "a good mix: {seen:?}");
}

#[test]
fn asking_again_packs_up_first() {
    let mut show = Show::new(121, None);
    show.start(ActivityKind::PrivateLunch);
    show.until_phase(ActivityPhase::Performing);
    show.run(1_000);
    show.film.clear();
    show.send(Input::MenuAction(MenuCmd::RandomActivity));
    assert_eq!(show.pet.activity(), None, "first the screen folds away");
    show.run(BRISK_STOW_MS + 200);
    let (kind, _) = show.pet.activity().expect("then the next one");
    assert_ne!(kind, ActivityKind::PrivateLunch);
    show.finish();
}

#[test]
fn it_works_from_hiding_from_sleep_and_in_free_roam() {
    let mut show = Show::new(122, None);
    show.send(Input::HotkeyPressed);
    show.run(500);
    show.send(Input::MenuAction(MenuCmd::RandomActivity));
    assert!(show.pet.activity().is_some() && show.pet.is_visible());

    let mut show = Show::new(123, None);
    show.send(Input::MenuAction(MenuCmd::TakeNap));
    show.run(500);
    show.send(Input::MenuAction(MenuCmd::RandomActivity));
    assert!(show.pet.activity().is_some());

    // Floating about, he comes down for it and floats off again afterwards.
    let mut show = Show::with(
        Settings {
            free_roam: true,
            ..calm()
        },
        124,
        None,
    );
    show.run(9_000);
    show.start(ActivityKind::BaseSixClock);
    show.until_phase(ActivityPhase::Performing);
    assert_eq!(show.last.foot.y, FLOOR);
    show.finish();
    show.assert_no_magic("from free roam");
    show.run(20_000);
    assert!(show.last.foot.y < FLOOR, "afloat: {:?}", show.last.foot);
    assert!(show.pet.settings().free_roam);
}

#[test]
fn left_alone_he_finds_something_to_do_softly_and_not_too_often() {
    let settings = Settings {
        interaction_interval_s: 60,
        ..calm()
    };
    let mut show = Show::with(settings, 131, None);
    show.run(60 * 60_000);
    let mut starts: Vec<(usize, ActivityKind)> = Vec::new();
    for (i, pair) in show.film.windows(2).enumerate() {
        if let (None, Some((kind, _))) = (pair[0].act, pair[1].act) {
            starts.push((i, kind));
        }
    }
    assert!((5..=14).contains(&starts.len()), "{starts:?}");
    for w in starts.windows(2) {
        assert!(
            (w[1].0 - w[0].0) as u32 * DT > 4 * 60_000,
            "room to breathe"
        );
        assert_ne!(w[0].1, w[1].1, "something new each time");
    }
    // (Trophies and streaks celebrate at full volume; that is the toy box, not this.)
    let busy = show.film.iter().filter(|f| f.act.is_some());
    let loudest = busy.flat_map(|f| &f.heard);
    let loud: Vec<_> = loudest.filter(|&(_, g)| *g > SPONTANEOUS_GAIN).collect();
    assert!(loud.is_empty(), "{:?}", &loud[..loud.len().min(12)]);
    // Nothing that needs the ship, or a human to react to, came out of the blue.
    assert!(starts.iter().all(|(_, k)| !k.needs_ship()
        && *k != ActivityKind::NightWatch
        && *k != ActivityKind::CursorFirstContact));
}

#[test]
fn focus_puts_a_running_show_away() {
    let mut show = Show::new(132, None);
    show.start(ActivityKind::TaskbarJam);
    show.until_phase(ActivityPhase::Performing);
    show.run(2_000);
    show.send(Input::MenuAction(MenuCmd::ToggleFocus));
    show.run(5_000);
    assert_eq!(show.pet.activity(), None);
    show.film.clear();
    show.run(70_000);
    assert!(
        show.film
            .iter()
            .all(|f| f.heard.is_empty() && f.said.is_empty())
    );
}

#[test]
fn the_director_remembers_what_was_on_lately() {
    let mut director = Director::new(7);
    assert!(!director.is_rested(), "not right after the start");
    director.rest(10 * 60_000);
    assert!(director.is_rested());
    for _ in 0..200 {
        let kind = director.pick(false, false);
        assert!(!kind.needs_ship() && kind != ActivityKind::NightWatch);
    }
}

#[test]
fn a_storm_of_inputs_never_breaks_the_show() {
    for seed in 0..12u64 {
        let mut rng = fastrand::Rng::with_seed(seed);
        let mut show = Show::with(
            Settings {
                interaction_interval_s: 10,
                sleep_timeout_s: 30,
                pomodoro_focus_min: 1,
                pomodoro_break_min: 1,
                ..calm()
            },
            seed,
            (seed % 2 == 0).then(ship),
        );
        let mut rect = ship();
        for _ in 0..2_500 {
            let p = Vec2::new(rng.f32() * 1_920.0, 700.0 + rng.f32() * 380.0);
            let input = match rng.u32(..60) {
                0 => Input::RockyClick,
                1 => Input::RockyDragStart { cursor: p },
                2 => Input::RockyDragMove { cursor: p },
                3 | 4 => Input::RockyDragEnd { cursor: p },
                5..=8 => Input::CursorMoved { pos: p },
                9..=11 => Input::TaskbarKnock { pos: p },
                12 => Input::ShipOpened { rect },
                13 => Input::ShipMinimized,
                14 | 15 => {
                    rect = IRect::from_xywh(rng.i32(0..1_300), rng.i32(150..550), 600, 470);
                    Input::ShipMoved { rect }
                }
                16 => Input::FullscreenChanged(rng.bool()),
                17 | 18 => {
                    let cmd = MenuCmd::ALL[rng.usize(..MenuCmd::ALL.len())];
                    if cmd == MenuCmd::Quit {
                        continue;
                    }
                    Input::MenuAction(cmd)
                }
                19..=21 => Input::MenuAction(MenuCmd::RandomActivity),
                22 => Input::ShipCallRocky,
                23 => Input::ShipTrophyClicked(TrophyId::ALL[0]),
                24 => Input::HotkeyPressed,
                _ => {
                    show.run(rng.u32(33..900));
                    continue;
                }
            };
            show.send(input);
            show.tick();
            let acting = show.pet.activity().is_some();
            let state = show.pet.brain_state();
            assert_eq!(acting, state == BrainState::Activity, "{state:?}");
            if let Some(scene) = &show.last.scene {
                assert!(show.pet.is_visible(), "nothing on stage while hidden");
                assert!(scene.stow.is_finite());
                let (canvas, r) = render_activity(scene, 2);
                assert_eq!(canvas.size(), IVec2::new(r.width(), r.height()));
            }
        }
        // Whatever happened, he ends up free.
        show.send(Input::RockyDragEnd {
            cursor: Vec2::new(900.0, 900.0),
        });
        show.send(Input::FullscreenChanged(false));
        if !show.pet.is_visible() {
            show.send(Input::HotkeyPressed);
        }
        if show.pet.is_paused() {
            show.send(Input::MenuAction(MenuCmd::TogglePause));
        }
        show.send(Input::MenuAction(MenuCmd::JazzHands));
        show.run(5_000);
        assert!(
            show.last.visible && show.last.foot.y <= FLOOR,
            "seed {seed}"
        );
    }
}

#[test]
fn the_same_seed_plays_the_same_show() {
    let play = || {
        let mut show = Show::new(141, Some(ship()));
        show.move_cursor(Vec2::new(900.0, 900.0));
        show.start(ActivityKind::ShipFishing);
        show.finish();
        show.film
            .iter()
            .map(|f| (f.scene.clone(), f.foot))
            .collect::<Vec<_>>()
    };
    assert!(play() == play());
}

// ------------------------------------------------------------------ drawing ------------

/// Premultiplied, exactly as big as its rectangle, and tight on every side.
fn assert_clean(canvas: &Canvas, rect: IRect, what: &str) {
    assert_eq!(
        canvas.size(),
        IVec2::new(rect.width(), rect.height()),
        "{what}"
    );
    assert!(
        canvas
            .px
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3]),
        "{what}: premultiplied"
    );
    let ink = canvas
        .ink_bounds()
        .unwrap_or_else(|| panic!("{what}: blank"));
    assert_eq!(ink, canvas.rect(), "{what}: tight");
}

#[test]
fn all_twelve_render_clean_at_every_scale() {
    for kind in ActivityKind::ALL {
        let mut show = Show::new(151, Some(ship()));
        show.move_cursor(Vec2::new(1_300.0, 850.0));
        show.start(kind);
        show.finish();
        let mut drawn = 0;
        for (i, f) in show.film.iter().enumerate() {
            let Some(scene) = &f.scene else { continue };
            if i % 23 != 0 {
                continue;
            }
            let (canvas, rect) = render_activity(scene, 2);
            if rect.width() == 1 {
                assert_eq!(canvas.count_ink(), 0, "{kind:?}: nothing to see yet");
                continue;
            }
            assert_clean(&canvas, rect, &format!("{kind:?} frame {i}"));
            drawn += 1;
        }
        assert!(drawn >= 5, "{kind:?}: {drawn}");
        // The busiest moment of the performance, at all scales.
        let best = show
            .film
            .iter()
            .filter(|f| f.phase() == Some(ActivityPhase::Performing))
            .step_by(19)
            .filter_map(|f| f.scene.as_ref())
            .max_by_key(|s| render_activity(s, 1).0.count_ink() / 64)
            .unwrap_or_else(|| panic!("{kind:?} has no scene"));
        for scale in 1..=4 {
            let (canvas, rect) = render_activity(best, scale);
            assert_clean(&canvas, rect, &format!("{kind:?} at {scale}x"));
            assert!(canvas.count_ink() > 40, "{kind:?} at {scale}x");
        }
    }
}

/// One scene with every prop there is.
fn everything(at: IVec2) -> ActivityScene {
    let mut scene = ActivityScene::new(ActivityKind::NightWatch, ActivityPhase::Performing);
    let hatch = HatchState {
        pos: at,
        half_w: 17,
        open: 0.7,
        seam: 1.0,
        site: HatchSite::Ship,
    };
    let up = |dx: i32, dy: i32| IVec2::new(at.x.saturating_add(dx), at.y.saturating_sub(dy));
    scene.hatch = Some(hatch);
    scene.carried_item = Some(CarriedItem::Lantern);
    scene.carried_at = up(20, 60);
    scene.rocky_clip_y = Some(at.y);
    scene.props = vec![
        ActivityProp::Crawlspace {
            lamp: Some(at),
            peek: Some(HatchState {
                half_w: 40,
                site: HatchSite::Taskbar,
                ..hatch
            }),
        },
        ActivityProp::Dominoes {
            dominoes: vec![Domino { pos: at, tilt: 0.4 }],
            bell: Some(Bell {
                pos: up(60, 0),
                swing: 0.3,
            }),
            rightwards: false,
        },
        ActivityProp::GiftCapsule {
            pos: up(0, 40),
            spin: 1.0,
            open: 0.5,
        },
        ActivityProp::BowlingPins {
            pins: vec![Pin {
                pos: at,
                angle: -0.5,
                standing: false,
            }],
        },
        ActivityProp::PressureBall {
            center: up(0, 76),
            angle: 9.0,
            inflate: 0.8,
        },
        ActivityProp::PrivacyScreen {
            base: at,
            panels: 2.4,
            wobble: 1.0,
            crumbs: vec![up(4, 130)],
        },
        ActivityProp::BaseSixClock {
            center: up(0, 20),
            text: "14:110".to_owned(),
            peel: 0.4,
        },
        ActivityProp::Jam {
            pads_at: at,
            spacing: 34,
            pads: [1.0, 0.5, 0.1, 0.0, 0.9],
            notes: vec![Note {
                pos: up(10, 70),
                age: 0.3,
                voice: 4,
            }],
        },
        ActivityProp::Sonar {
            center: up(0, 60),
            rings: vec![SonarRing {
                radius: 120,
                strength: 0.6,
            }],
            labels: vec![SonarLabel {
                pos: up(90, 120),
                text: "WARM HUMAN".to_owned(),
                strength: 1.0,
            }],
        },
        ActivityProp::FishingChain {
            tip: up(60, 100),
            grip: up(10, 64),
            hook: up(60, 10),
            caught: Some(Catch::Cursor),
            waterline: Some(at.y),
        },
        ActivityProp::Tether {
            anchor: up(0, 200),
            end: up(90, 100),
            slack: 30.0,
            bolts: vec![Bolt {
                pos: up(40, 150),
                tight: 0.5,
            }],
            sparks: vec![Spark {
                pos: up(44, 150),
                heat: 0.9,
            }],
        },
        ActivityProp::ValetWands {
            left: Wand {
                grip: up(-40, 120),
                angle: 0.6,
            },
            right: Wand {
                grip: up(30, 128),
                angle: -0.6,
            },
            glow: 1.0,
            signal: ValetSignal::Stop,
        },
        ActivityProp::TapeMeasure {
            from: at,
            to: up(0, 150),
            label: "3 PX".to_owned(),
        },
        ActivityProp::NightWatch {
            blanket: at,
            lantern: up(60, 0),
            spread: 0.6,
            glow: 0.7,
            sparks: vec![Spark {
                pos: up(-90, 90),
                heat: 0.4,
            }],
        },
    ];
    scene
}

#[test]
fn garbage_coordinates_are_harmless() {
    let far = [
        IVec2::new(500, 900),
        IVec2::new(i32::MAX, i32::MAX),
        IVec2::new(i32::MIN, i32::MIN),
        IVec2::new(-3_000_000, 40_000_000),
    ];
    for at in far {
        for stow in [0.0, 0.5, 1.0, f32::NAN] {
            let mut scene = everything(at);
            scene.stow = stow;
            for scale in [0, 2, 5] {
                let (canvas, rect) = render_activity(&scene, scale);
                assert_eq!(canvas.size(), IVec2::new(rect.width(), rect.height()));
                assert!(canvas.px.len() <= 4096 * 4096 * 4);
            }
        }
    }
    // Parts far apart: what does not fit on any screen is left out.
    let mut scene = everything(IVec2::new(500, 900));
    scene.props.push(ActivityProp::GiftCapsule {
        pos: IVec2::new(90_000, 900),
        spin: f32::NAN,
        open: f32::NAN,
    });
    scene.props.push(ActivityProp::Tether {
        anchor: IVec2::ZERO,
        end: IVec2::new(80_000, 80_000),
        slack: f32::INFINITY,
        bolts: Vec::new(),
        sparks: Vec::new(),
    });
    let (canvas, _) = render_activity(&scene, 2);
    assert!(canvas.px.len() <= 4096 * 4096 * 4);
}

#[test]
fn an_empty_scene_is_one_transparent_pixel() {
    let mut scene = ActivityScene::new(ActivityKind::SonarPing, ActivityPhase::Fetching);
    scene.carried_at = IVec2::new(30, 40);
    let (canvas, rect) = render_activity(&scene, 2);
    assert_eq!(rect, IRect::from_xywh(30, 40, 1, 1));
    assert_eq!((canvas.w, canvas.h, canvas.count_ink()), (1, 1, 0));
}

#[test]
fn every_item_has_an_icon_of_its_own() {
    let mut icons: Vec<Canvas> = Vec::new();
    for item in CarriedItem::ALL {
        let mut icon = Canvas::new(500, 3);
        render_carried_item(item, 2, &mut icon);
        assert!(icon.count_ink() > 100, "{item:?}");
        assert!(icon.w <= 48 && icon.h <= 48, "{item:?} fits his claw");
        let solid = |p: &[u8; 4]| p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3];
        assert!(icon.px.as_chunks::<4>().0.iter().all(solid), "{item:?}");
        assert!(icons.iter().all(|i| i.px != icon.px), "{item:?} is unique");
        icons.push(icon);
    }
}

#[test]
fn clipping_hides_what_is_below_the_floor() {
    let mut c = Canvas::new(4, 10);
    c.fill_rect(c.rect(), [9, 9, 9, 255]);
    let rect = IRect::from_xywh(100, 200, 4, 10);
    let full = c.clone();
    clip_below(&mut c, rect, None);
    clip_below(&mut c, rect, Some(400));
    assert_eq!(c, full);
    clip_below(&mut c, rect, Some(206));
    assert_eq!(c.ink_bounds(), Some(IRect::new(0, 0, 4, 6)));
    clip_below(&mut c, rect, Some(i32::MIN));
    assert_eq!(c.count_ink(), 0);
}

#[test]
fn scenes_survive_serialization() {
    let scene = everything(IVec2::new(500, 900));
    let json = serde_json::to_string(&scene).unwrap();
    let back: ActivityScene = serde_json::from_str(&json).unwrap();
    assert_eq!(back, scene);
}
