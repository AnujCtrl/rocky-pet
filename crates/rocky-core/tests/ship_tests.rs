//! Rocky's ship *Blip-A*, the trophy shelf, tactile petting and the strict prop clean-up,
//! end to end through the `Pet` facade (with `ScriptedBody` for the mind, and the real
//! `Body` wherever physics or props matter).

use rocky_core::anim::Sound;
use rocky_core::body::{Body, BodyCommand, BodyEvent};
use rocky_core::geom::{IRect, Monitor, Vec2};
use rocky_core::io::{
    BondData, Input, MenuCmd, Output, PanelModel, PersistedState, Prop, ShipViewModel, TrophyId,
};
use rocky_core::mind::bond::{self, TIERS};
use rocky_core::mind::brain::{self, BrainState, lines};
use rocky_core::pet::{Pet, PetBody, SHIP_VISIT_MS, ScriptedBody};
use rocky_core::settings::Settings;

const T0: u64 = 1_765_000_000_000;
const FLOOR: f32 = 1032.0;
/// The ship window: 496 x 428 px with its roof at y = 500 on a 1080p screen.
const SHIP: IRect = IRect::new(600, 500, 1096, 928);

fn monitor() -> Monitor {
    Monitor::with_bottom_taskbar(IRect::from_xywh(0, 0, 1920, 1080), 48, 96)
}

fn calm() -> Settings {
    Settings {
        interaction_interval_s: 3600,
        sleep_timeout_s: 3600,
        hydration_enabled: false,
        ..Default::default()
    }
}

fn returning() -> PersistedState {
    PersistedState {
        first_run: false,
        ..Default::default()
    }
}

fn with_bond(bond: BondData) -> PersistedState {
    PersistedState {
        bond,
        ..returning()
    }
}

struct H<B: PetBody> {
    pet: Pet<B>,
    now_ms: u64,
}

impl H<ScriptedBody> {
    fn new() -> Self {
        Self::with(calm(), returning())
    }

    fn with(settings: Settings, state: PersistedState) -> Self {
        Self::from_pet(Pet::with_body(
            settings,
            state,
            4321,
            ScriptedBody::default(),
        ))
    }
}

impl H<Body> {
    fn real() -> Self {
        Self::real_with(calm(), returning())
    }

    fn real_with(settings: Settings, state: PersistedState) -> Self {
        Self::from_pet(Pet::new(settings, state, 99))
    }
}

impl<B: PetBody> H<B> {
    fn from_pet(pet: Pet<B>) -> Self {
        let mut h = Self { pet, now_ms: T0 };
        h.send(Input::MonitorsChanged(vec![monitor()]));
        h.tick();
        h
    }

    fn send(&mut self, input: Input) -> Vec<Output> {
        let mut out = Vec::new();
        self.pet.handle(input, &mut out);
        out
    }

    fn tick_by(&mut self, dt_ms: u32) -> Vec<Output> {
        self.now_ms += u64::from(dt_ms);
        let out = self.send(Input::Tick {
            dt_ms,
            now_ms: self.now_ms,
        });
        let renders = out
            .iter()
            .filter(|o| matches!(o, Output::MoveAndRender { .. }))
            .count();
        assert_eq!(renders, 1, "exactly one MoveAndRender per Tick");
        out
    }

    fn tick(&mut self) -> Vec<Output> {
        self.tick_by(33)
    }

    fn run_for(&mut self, ms: u64) -> Vec<Output> {
        let mut all = Vec::new();
        let end = self.now_ms + ms;
        while self.now_ms < end {
            all.extend(self.tick());
        }
        all
    }

    /// Tick until an output matches `pred` (panics after `max_ms`); returns everything up
    /// to and including that tick.
    fn run_until(&mut self, max_ms: u64, pred: impl Fn(&Output) -> bool) -> Vec<Output> {
        let mut all = Vec::new();
        let end = self.now_ms + max_ms;
        while self.now_ms < end {
            let out = self.tick();
            let hit = out.iter().any(&pred);
            all.extend(out);
            if hit {
                return all;
            }
        }
        panic!(
            "nothing matched in {max_ms} ms; last outputs: {:?}",
            &all[all.len().saturating_sub(8)..]
        );
    }

    fn menu(&mut self, cmd: MenuCmd) -> Vec<Output> {
        self.send(Input::MenuAction(cmd))
    }

    fn open_ship(&mut self) -> Vec<Output> {
        let mut out = self.menu(MenuCmd::OpenShip);
        out.extend(self.send(Input::ShipOpened { rect: SHIP }));
        out
    }

    fn unlocked(&self) -> &[TrophyId] {
        &self.pet.persisted_state().unlocked_trophies
    }
}

fn bubbles(out: &[Output]) -> Vec<&str> {
    out.iter()
        .filter_map(|o| match o {
            Output::ShowBubble { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

fn sounds(out: &[Output]) -> Vec<(Sound, f32)> {
    out.iter()
        .filter_map(|o| match o {
            Output::PlaySound { sound, gain } => Some((*sound, *gain)),
            _ => None,
        })
        .collect()
}

fn ship_updates(out: &[Output]) -> Vec<&ShipViewModel> {
    out.iter()
        .filter_map(|o| match o {
            Output::ShowShip(m) | Output::UpdateShip(m) => Some(m),
            _ => None,
        })
        .collect()
}

fn sparkles(out: &[Output]) -> Vec<f32> {
    out.iter()
        .filter_map(|o| match o {
            Output::SetPetSparkle(v) => Some(*v),
            _ => None,
        })
        .collect()
}

fn count(out: &[Output], pred: impl Fn(&Output) -> bool) -> usize {
    out.iter().filter(|o| pred(o)).count()
}

fn is_hide_prop(o: &Output) -> bool {
    matches!(o, Output::HideProp)
}

fn is_show_prop(o: &Output) -> bool {
    matches!(o, Output::ShowProp(_))
}

fn unlocked_line(id: TrophyId) -> String {
    lines::trophy_unlocked(bond::trophy_name(id))
}

fn panels(out: &[Output]) -> Vec<PanelModel> {
    out.iter()
        .filter_map(|o| match o {
            Output::ShowPanel(p) => Some(p.clone()),
            _ => None,
        })
        .collect()
}

/// Offer gifts until `label` is among them, then give it; returns the outputs of giving.
fn give<B: PetBody>(h: &mut H<B>, label: &str) -> Vec<Output> {
    for _ in 0..200 {
        let panel = panels(&h.menu(MenuCmd::GiveGift))
            .pop()
            .expect("a gift panel");
        if let Some(chip) = panel.chips.iter().position(|c| c.label == label) {
            let mut out = h.send(Input::PanelPick(chip));
            out.extend(h.run_for(12_000));
            return out;
        }
        h.send(Input::PanelDismiss);
    }
    panic!("{label} never offered");
}

// =====================================================================================
// The ship window protocol
// =====================================================================================

#[test]
fn open_ship_shows_the_model_and_minimize_hides_it_once() {
    let mut h = H::new();
    let out = h.menu(MenuCmd::OpenShip);
    let shown: Vec<_> = out
        .iter()
        .filter_map(|o| match o {
            Output::ShowShip(m) => Some(m.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(shown.len(), 1, "{out:?}");
    let m = &shown[0];
    assert_eq!(m.bond_title, "Strange Alien");
    assert_eq!(m.next_tier_points, Some(15));
    assert_eq!((m.favorites_found, m.favorites_total), (0, 4));
    assert_eq!(m.trophies.len(), 6);
    assert_eq!(m.unlocked_count(), 0);
    assert!(m.focus_label.is_empty());
    assert!(!m.rocky_on_ship);
    assert!(h.pet.is_ship_open());

    h.send(Input::ShipOpened { rect: SHIP });
    assert_eq!(h.pet.body().ship_rect, Some(SHIP));
    let moved = IRect::new(640, 480, 1136, 908);
    h.send(Input::ShipMoved { rect: moved });
    assert_eq!(
        h.pet.body().commands.last(),
        Some(&BodyCommand::SetShipRect(Some(moved)))
    );

    let out = h.send(Input::ShipMinimized);
    assert_eq!(count(&out, |o| matches!(o, Output::HideShip)), 1);
    assert_eq!(h.pet.body().ship_rect, None);
    assert!(!h.pet.is_ship_open());
    let again = h.send(Input::ShipMinimized);
    assert!(!again.contains(&Output::HideShip), "idempotent");
    // A minimized window still "moves" off-screen on Windows: ignored.
    let commands = h.pet.body().commands.len();
    h.send(Input::ShipMoved { rect: moved });
    assert_eq!(h.pet.body().commands.len(), commands);
    // Restoring it brings the roof back.
    h.send(Input::ShipOpened { rect: SHIP });
    assert!(h.pet.is_ship_open());
    assert_eq!(h.pet.body().ship_rect, Some(SHIP));
}

#[test]
fn the_open_ship_follows_every_change_and_is_quiet_otherwise() {
    let mut h = H::new();
    h.open_ship();
    let idle = h.run_for(3_000);
    assert!(ship_updates(&idle).is_empty(), "nothing changed");
    let out = h.menu(MenuCmd::Pet);
    let updates = ship_updates(&out);
    assert_eq!(updates.len(), 1, "{out:?}");
    assert_eq!(updates[0].bond_points, bond::PET_POINTS);
    let out = h.menu(MenuCmd::ToggleFocus);
    let focus = ship_updates(&out);
    assert_eq!(focus.last().unwrap().focus_label, "Focus 25:00");
    let out = h.run_for(2_000);
    assert!(
        ship_updates(&out)
            .iter()
            .all(|m| m.focus_label.starts_with("Focus 24:5"))
    );
    // Closed: no updates at all.
    h.send(Input::ShipMinimized);
    let out = h.menu(MenuCmd::Pet);
    assert!(ship_updates(&out).is_empty());
}

// =====================================================================================
// Call Rocky, visits, trophies on the shelf
// =====================================================================================

#[test]
fn call_rocky_climbs_aboard_then_celebrates_the_xenonite_prism() {
    let mut h = H::new();
    h.open_ship();
    let out = h.send(Input::ShipCallRocky);
    assert_eq!(
        h.pet.body().commands.last(),
        Some(&BodyCommand::ClimbToShip)
    );
    assert_eq!(h.pet.brain_state(), BrainState::Stunt);
    assert!(bubbles(&out).contains(&lines::SHIP_COMING), "{out:?}");
    assert!(out.iter().any(is_show_prop), "the ladder goes up: {out:?}");

    let out = h.send(Input::ShipCallRocky);
    assert_eq!(bubbles(&out), [lines::SHIP_ON_THE_WAY]);
    let climbs = h
        .pet
        .body()
        .commands
        .iter()
        .filter(|c| **c == BodyCommand::ClimbToShip)
        .count();
    assert_eq!(climbs, 1, "one climb at a time");

    // He arrives: the body reports it and drops the ladder.
    let body = h.pet.body_mut();
    body.on_ship = true;
    body.prop = None;
    body.script.push(BodyEvent::ShipBoarded);
    let mut out = h.tick();
    assert!(bubbles(&out).contains(&lines::SHIP_BOARDED), "{out:?}");
    assert!(out.iter().any(is_hide_prop));
    assert_eq!(h.pet.bond().data().stunts_completed, 1);
    out.extend(h.run_for(12_000));
    assert!(bubbles(&out).contains(&unlocked_line(TrophyId::XenonitePrism).as_str()));
    let last = ship_updates(&out).pop().cloned().expect("the ship updates");
    assert!(last.rocky_on_ship);
    assert!(last.trophy(TrophyId::XenonitePrism).unwrap().unlocked);
    assert_eq!(h.unlocked(), [TrophyId::XenonitePrism]);

    // Called again while aboard: a wave from the roof.
    let out = h.send(Input::ShipCallRocky);
    assert_eq!(bubbles(&out), [lines::SHIP_ALREADY_ABOARD]);
    assert_eq!(h.pet.brain_state(), BrainState::Greeting);
}

#[test]
fn call_rocky_in_free_roam_explains_instead_of_climbing() {
    let mut h = H::with(
        Settings {
            free_roam: true,
            ..calm()
        },
        returning(),
    );
    h.open_ship();
    let out = h.send(Input::ShipCallRocky);
    assert_eq!(bubbles(&out), [lines::SHIP_FREE_ROAM]);
    assert!(!h.pet.body().commands.contains(&BodyCommand::ClimbToShip));
    assert_ne!(h.pet.brain_state(), BrainState::Stunt);
}

#[test]
fn minimizing_under_rocky_drops_him_and_he_shrugs_it_off() {
    let mut h = H::new();
    h.open_ship();
    h.pet.body_mut().on_ship = true;
    let out = h.send(Input::ShipMinimized);
    assert!(out.contains(&Output::HideShip));
    assert_eq!(
        h.pet.body().commands.last(),
        Some(&BodyCommand::SetShipRect(None))
    );
    let out = h.tick();
    assert_eq!(bubbles(&out), [lines::SHIP_DROP]);
    assert!(!h.pet.body().on_ship);
}

#[test]
fn minimizing_mid_climb_ends_the_climb_and_its_ladder() {
    let mut h = H::new();
    h.open_ship();
    h.send(Input::ShipCallRocky);
    let out = h.send(Input::ShipMinimized);
    assert!(out.iter().any(is_hide_prop), "{out:?}");
    assert!(out.contains(&Output::HideShip));
    assert_eq!(h.pet.body().active_prop(), None);
    assert_eq!(h.pet.brain_state(), BrainState::Roaming);
}

#[test]
fn rocky_visits_his_open_ship_now_and_then() {
    let mut h = H::new();
    h.open_ship();
    let out = h.run_until(
        21_000,
        |o| matches!(o, Output::ShowBubble { text, .. } if text == lines::SHIP_VISIT),
    );
    assert!(h.pet.body().commands.contains(&BodyCommand::ClimbToShip));
    // Autonomous visits are quieter than a call.
    let gain = sounds(&out).last().unwrap().1;
    assert!(gain < 1.0, "{gain}");
    assert!(*SHIP_VISIT_MS.start() >= 60_000, "visits stay rare");
}

#[test]
fn no_visits_while_the_human_focuses_or_in_free_roam() {
    let mut h = H::new();
    h.menu(MenuCmd::ToggleFocus);
    h.open_ship();
    h.run_for(30_000);
    assert!(!h.pet.body().commands.contains(&BodyCommand::ClimbToShip));

    let mut h = H::with(
        Settings {
            free_roam: true,
            ..calm()
        },
        returning(),
    );
    h.open_ship();
    h.run_for(30_000);
    assert!(!h.pet.body().commands.contains(&BodyCommand::ClimbToShip));
}

#[test]
fn trophy_clicks_get_a_proud_quote_or_a_curious_hint() {
    let mut h = H::with(
        calm(),
        PersistedState {
            unlocked_trophies: vec![TrophyId::TapeMeasure],
            ..with_bond(BondData {
                favorite_gifts_found: vec!["tape_measure".to_owned()],
                ..Default::default()
            })
        },
    );
    h.open_ship();
    let out = h.send(Input::ShipTrophyClicked(TrophyId::TapeMeasure));
    assert_eq!(bubbles(&out), [bond::trophy_quote(TrophyId::TapeMeasure)]);
    assert!(sounds(&out).contains(&(Sound::Happy, 1.0)));
    assert_eq!(h.pet.brain_state(), BrainState::Reacting);

    h.run_for(5_000);
    let out = h.send(Input::ShipTrophyClicked(TrophyId::EridianStarChart));
    let hint = lines::trophy_locked(bond::trophy_hint(TrophyId::EridianStarChart));
    assert_eq!(bubbles(&out), [hint.as_str()]);
    assert!(sounds(&out).contains(&(Sound::Curious, 1.0)));
    assert!(hint.contains("all 4 favorite gifts"), "{hint}");
}

// =====================================================================================
// Every unlock route
// =====================================================================================

#[test]
fn astrophage_unlocks_the_vial() {
    let mut h = H::new();
    let out = give(&mut h, "Astrophage");
    assert!(bubbles(&out).contains(&unlocked_line(TrophyId::AstrophageVial).as_str()));
    assert_eq!(h.unlocked(), [TrophyId::AstrophageVial]);
    let saved = out.iter().rev().find_map(|o| match o {
        Output::SaveState(s) => Some(s),
        _ => None,
    });
    assert!(
        saved
            .unwrap()
            .unlocked_trophies
            .contains(&TrophyId::AstrophageVial)
    );
}

#[test]
fn any_first_favourite_unlocks_the_vial() {
    let mut h = H::new();
    give(&mut h, "Xenonite");
    assert_eq!(h.unlocked(), [TrophyId::AstrophageVial]);
}

#[test]
fn the_tape_measure_gift_unlocks_the_tape_measure() {
    let mut h = H::new();
    let out = give(&mut h, "Tape Measure");
    let said = bubbles(&out);
    assert!(
        said.contains(&unlocked_line(TrophyId::TapeMeasure).as_str()),
        "{said:?}"
    );
    assert!(h.unlocked().contains(&TrophyId::TapeMeasure));
    assert!(
        h.unlocked().contains(&TrophyId::AstrophageVial),
        "also a first favourite"
    );
}

#[test]
fn the_friendship_badge_gift_unlocks_the_badge() {
    let mut h = H::new();
    give(&mut h, "Friendship Badge");
    assert!(h.unlocked().contains(&TrophyId::FriendshipBadge));
}

#[test]
fn three_trivia_answers_in_a_row_unlock_the_tape_measure() {
    let bond = BondData {
        trivia_streak: 2,
        best_streak: 2,
        ..Default::default()
    };
    let mut h = H::with(calm(), with_bond(bond));
    // One more right answer makes three.
    let out = loop {
        let panel = panels(&h.menu(MenuCmd::AskQuestion)).pop().unwrap();
        let q = h
            .pet
            .content()
            .questions
            .iter()
            .find(|q| q.text == panel.title)
            .unwrap()
            .clone();
        let Some(answer) = q.correct_answer() else {
            h.send(Input::PanelDismiss);
            continue;
        };
        let chip = panel.chips.iter().position(|c| c.label == answer).unwrap();
        let mut out = h.send(Input::PanelPick(chip));
        out.extend(h.run_for(15_000));
        break out;
    };
    assert_eq!(h.pet.bond().data().best_streak, 3);
    assert!(bubbles(&out).contains(&unlocked_line(TrophyId::TapeMeasure).as_str()));
    assert_eq!(h.unlocked(), [TrophyId::TapeMeasure]);
}

#[test]
fn a_finished_focus_sprint_unlocks_the_hail_mary_model() {
    let mut h = H::with(
        Settings {
            pomodoro_focus_min: 1,
            pomodoro_break_min: 1,
            ..calm()
        },
        returning(),
    );
    h.open_ship();
    h.menu(MenuCmd::ToggleFocus);
    let out = h.run_for(75_000);
    assert!(bubbles(&out).contains(&lines::FOCUS_DONE));
    assert!(bubbles(&out).contains(&unlocked_line(TrophyId::HailMaryModel).as_str()));
    assert_eq!(h.unlocked(), [TrophyId::HailMaryModel]);
    let last = ship_updates(&out).pop().unwrap().clone();
    assert!(last.trophy(TrophyId::HailMaryModel).unwrap().unlocked);
    assert_eq!(last.focus_sessions, 1);
}

#[test]
fn a_finished_stunt_unlocks_the_xenonite_prism() {
    let mut h = H::new();
    h.pet.body_mut().script.push(BodyEvent::StuntCompleted);
    let mut out = h.tick();
    out.extend(h.run_for(8_000));
    assert_eq!(h.pet.bond().data().stunts_completed, 1);
    assert!(bubbles(&out).contains(&unlocked_line(TrophyId::XenonitePrism).as_str()));
    assert_eq!(h.unlocked(), [TrophyId::XenonitePrism]);
}

#[test]
fn each_tier_up_unlocks_its_trophy() {
    for (level, id) in [
        (bond::QUESTION_FRIEND_LEVEL, TrophyId::XenonitePrism),
        (bond::LAB_PARTNER_LEVEL, TrophyId::HailMaryModel),
        (bond::BEST_HUMAN_LEVEL, TrophyId::FriendshipBadge),
        (bond::MAX_LEVEL, TrophyId::EridianStarChart),
    ] {
        let threshold = TIERS[level as usize - 1].0;
        let below = BondData {
            points: threshold - bond::PET_POINTS,
            ..Default::default()
        };
        let mut h = H::with(calm(), with_bond(below));
        let before = h.unlocked().to_vec();
        assert!(!before.contains(&id), "{id:?} not yet");
        let mut out = h.menu(MenuCmd::Pet);
        out.extend(h.run_for(15_000));
        assert_eq!(h.pet.bond().level(), level);
        assert!(h.unlocked().contains(&id), "{id:?} at level {level}");
        assert!(
            bubbles(&out).contains(&unlocked_line(id).as_str()),
            "{id:?}: {:?}",
            bubbles(&out)
        );
    }
}

#[test]
fn all_four_favourites_unlock_the_star_chart() {
    let three = BondData {
        favorite_gifts_found: vec![
            "astrophage".to_owned(),
            "xenonite".to_owned(),
            "tape_measure".to_owned(),
        ],
        ..Default::default()
    };
    let mut h = H::with(calm(), with_bond(three));
    assert!(!h.unlocked().contains(&TrophyId::EridianStarChart));
    let out = give(&mut h, "Friendship Badge");
    assert!(h.unlocked().contains(&TrophyId::EridianStarChart));
    assert!(bubbles(&out).contains(&unlocked_line(TrophyId::EridianStarChart).as_str()));
    assert_eq!(h.pet.favorites_progress(), (4, 4));
}

#[test]
fn trophies_earned_before_the_shelf_existed_come_back_quietly() {
    let mut h = H::with(
        calm(),
        with_bond(BondData {
            points: 90,
            ..Default::default()
        }),
    );
    assert_eq!(
        h.unlocked(),
        [
            TrophyId::XenonitePrism,
            TrophyId::HailMaryModel,
            TrophyId::FriendshipBadge
        ]
    );
    let out = h.run_for(5_000);
    assert!(
        !bubbles(&out).iter().any(|b| b.contains("NEW TROPHY")),
        "no fanfare for old news"
    );
}

#[test]
fn the_gift_panel_counts_favourites_found() {
    let mut h = H::new();
    let panel = panels(&h.menu(MenuCmd::GiveGift)).pop().unwrap();
    assert_eq!(panel.title, "Give Rocky a gift! (0/4 favorites found)");
    h.send(Input::PanelDismiss);
    give(&mut h, "Astrophage");
    let panel = panels(&h.menu(MenuCmd::GiveGift)).pop().unwrap();
    assert_eq!(panel.title, lines::gift_panel_title(1, 4));
    assert_eq!(panel.title, "Give Rocky a gift! (1/4 favorites found)");
}

// =====================================================================================
// Tactile petting
// =====================================================================================

/// Stroke Rocky `n` times, `gap_ms` apart, the cursor moving 10 px each time.
fn stroke<B: PetBody>(h: &mut H<B>, n: usize, gap_ms: u32) -> Vec<Output> {
    let mut out = Vec::new();
    for i in 0..n {
        out.extend(h.send(Input::RockyPetStroke {
            cursor: Vec2::new(400.0 + 10.0 * i as f32, 980.0),
        }));
        out.extend(h.tick_by(gap_ms));
    }
    out
}

#[test]
fn stroking_swells_to_a_climax() {
    let mut h = H::new();
    // About a second of brisk rubbing (heat cools 0.18/s between strokes).
    let out = stroke(&mut h, 8, 150);
    let happy: Vec<f32> = sounds(&out)
        .into_iter()
        .filter(|(s, _)| *s == Sound::Happy)
        .map(|(_, g)| g)
        .collect();
    assert_eq!(happy.len(), 3, "three warm steps: {:?}", sounds(&out));
    assert!(
        happy.windows(2).all(|w| w[0] < w[1]),
        "the chord swells: {happy:?}"
    );
    assert!(happy.iter().all(|g| (0.55..=0.85).contains(g)), "{happy:?}");
    assert!(
        bubbles(&out).contains(&lines::PET_CLIMAX),
        "{:?}",
        bubbles(&out)
    );
    assert!(sounds(&out).contains(&(Sound::Excited, brain::PET_CLIMAX_GAIN)));
    assert_eq!(h.pet.bond().data().pets_count, 1, "the climax is the pet");
    assert_eq!(h.pet.bond().points(), bond::PET_POINTS);
    // The sparkle follows the heat: it starts at the warm threshold, cools a little
    // between strokes, and peaks at the climax.
    let glow = sparkles(&out);
    let peak = glow.iter().copied().fold(0.0f32, f32::max);
    assert!((glow[0] - brain::PET_WARM_HEAT).abs() < 0.05, "{glow:?}");
    assert_eq!(glow.last().copied(), Some(peak), "{glow:?}");
    assert!(peak >= brain::PET_CLIMAX_HEAT, "{glow:?}");
}

#[test]
fn the_glow_fades_after_petting() {
    let mut h = H::new();
    stroke(&mut h, 8, 150);
    let out = h.run_for(8_000);
    let glow = sparkles(&out);
    assert_eq!(glow.last(), Some(&0.0), "{glow:?}");
    assert!(
        glow.windows(2).all(|w| w[0] >= w[1]),
        "fades monotonically: {glow:?}"
    );
}

#[test]
fn strokes_need_a_moving_cursor_and_are_throttled() {
    let mut h = H::new();
    let mut out = Vec::new();
    for _ in 0..20 {
        out.extend(h.send(Input::RockyPetStroke {
            cursor: Vec2::new(400.0, 980.0),
        }));
        out.extend(h.tick_by(150));
    }
    assert!(sounds(&out).is_empty(), "a resting cursor is not petting");
    // A burst within one throttle window counts once.
    let mut h = H::new();
    let mut out = Vec::new();
    for i in 0..20 {
        out.extend(h.send(Input::RockyPetStroke {
            cursor: Vec2::new(400.0 + 10.0 * i as f32, 980.0),
        }));
    }
    assert!(sounds(&out).is_empty(), "{out:?}");
}

#[test]
fn a_second_climax_inside_the_cooldown_earns_no_extra_points() {
    let mut h = H::new();
    stroke(&mut h, 8, 150);
    h.run_for(8_000);
    let out = stroke(&mut h, 8, 150);
    assert!(bubbles(&out).contains(&lines::PET_CLIMAX));
    assert_eq!(h.pet.bond().data().pets_count, 2);
    assert_eq!(
        h.pet.bond().points(),
        bond::PET_POINTS,
        "cooldown respected"
    );
}

#[test]
fn menu_pets_swell_too_and_the_third_quick_one_is_the_climax() {
    let mut h = H::new();
    let first = h.menu(MenuCmd::Pet);
    h.tick();
    let second = h.menu(MenuCmd::Pet);
    h.tick();
    let third = h.menu(MenuCmd::Pet);
    let gain = |out: &[Output]| {
        sounds(out)
            .into_iter()
            .find(|(s, _)| *s == Sound::Happy)
            .map(|(_, g)| g)
            .unwrap()
    };
    assert!(gain(&first) < gain(&second), "{first:?} {second:?}");
    assert_eq!(bubbles(&third), [lines::PET_CLIMAX]);
    assert!(sounds(&third).contains(&(Sound::Excited, brain::PET_CLIMAX_GAIN)));
}

#[test]
fn no_petting_while_hidden_or_held() {
    let mut h = H::new();
    h.menu(MenuCmd::ToggleHide);
    let out = stroke(&mut h, 8, 150);
    assert!(sounds(&out).is_empty());
    assert!(sparkles(&out).iter().all(|v| *v == 0.0));
    let mut h = H::new();
    h.send(Input::RockyDragStart {
        cursor: Vec2::new(500.0, 900.0),
    });
    let out = stroke(&mut h, 8, 150);
    assert!(!bubbles(&out).contains(&lines::PET_CLIMAX));
}

#[test]
fn hiding_turns_the_sparkle_off() {
    let mut h = H::new();
    stroke(&mut h, 3, 150);
    let out = h.menu(MenuCmd::ToggleHide);
    assert_eq!(sparkles(&out), [0.0]);
}

// =====================================================================================
// Strict prop clean-up with the real body
// =====================================================================================

/// A real-body Pet mid-stunt with its ladder on screen.
fn mid_stunt() -> H<Body> {
    let mut h = H::real();
    h.menu(MenuCmd::BuildStunt);
    h.run_until(20_000, is_show_prop);
    assert!(h.pet.body().active_prop().is_some());
    h
}

/// `interrupt` must take the prop down in the same breath: `HideProp` in its own
/// outputs, and no prop left in the body.
fn assert_cleans_up(what: &str, h: &mut H<Body>, interrupt: Input) {
    let out = h.send(interrupt);
    assert!(
        out.iter().any(is_hide_prop),
        "{what}: no HideProp in {out:?}"
    );
    assert_eq!(h.pet.body().active_prop(), None, "{what}");
    let later = h.run_for(3_000);
    assert!(
        !later.iter().any(is_show_prop),
        "{what}: the prop came back"
    );
    assert_eq!(h.pet.body().active_prop(), None, "{what}");
}

#[test]
fn every_interruption_takes_the_stunt_prop_down_at_once() {
    let cases: [(&str, Input); 6] = [
        (
            "drag start",
            Input::RockyDragStart {
                cursor: Vec2::new(900.0, 700.0),
            },
        ),
        ("nap", Input::MenuAction(MenuCmd::TakeNap)),
        ("hide", Input::MenuAction(MenuCmd::ToggleHide)),
        ("fullscreen", Input::FullscreenChanged(true)),
        ("free roam", Input::MenuAction(MenuCmd::ToggleRoamMode)),
        ("pause", Input::MenuAction(MenuCmd::TogglePause)),
    ];
    for (what, input) in cases {
        let mut h = mid_stunt();
        assert_cleans_up(what, &mut h, input);
    }
}

#[test]
fn free_roam_from_the_settings_dialog_ends_the_stunt_too() {
    let mut h = mid_stunt();
    let settings = Settings {
        free_roam: true,
        ..calm()
    };
    assert_cleans_up(
        "settings free roam",
        &mut h,
        Input::SettingsApplied(settings),
    );
    assert_eq!(h.pet.brain_state(), BrainState::Roaming);
}

#[test]
fn a_finished_stunt_takes_its_prop_down_and_counts() {
    let mut h = mid_stunt();
    let out = h.run_until(60_000, is_hide_prop);
    assert_eq!(h.pet.body().active_prop(), None);
    let mut out = out;
    out.extend(h.run_for(10_000));
    assert!(
        bubbles(&out).contains(&lines::STUNT_DONE),
        "{:?}",
        bubbles(&out)
    );
    assert_eq!(h.pet.bond().data().stunts_completed, 1);
    assert!(h.unlocked().contains(&TrophyId::XenonitePrism));
}

#[test]
fn rocky_climbs_the_real_ladder_onto_the_ship_and_it_disappears() {
    let mut h = H::real();
    h.open_ship();
    let mut out = h.send(Input::ShipCallRocky);
    out.extend(h.run_until(30_000, is_show_prop));
    let ladder = out
        .iter()
        .find_map(|o| match o {
            Output::ShowProp(p @ Prop::Ladder { .. }) => Some(*p),
            _ => None,
        })
        .expect("a ladder");
    let Prop::Ladder {
        x, bottom_y, top_y, ..
    } = ladder
    else {
        unreachable!()
    };
    assert_eq!(top_y, SHIP.top, "up to the hull roof");
    assert_eq!(bottom_y as f32, FLOOR);
    assert!((SHIP.left..SHIP.right).contains(&x));
    let out = h.run_until(30_000, is_hide_prop);
    assert_eq!(h.pet.body().active_prop(), None);
    assert!(h.pet.body().is_on_ship());
    assert_eq!(h.pet.body().pose().0.y, SHIP.top as f32);
    assert!(
        bubbles(&out).contains(&lines::SHIP_BOARDED),
        "{:?}",
        bubbles(&out)
    );
    h.run_for(1_000);
    assert!(h.pet.ship_model().rocky_on_ship);
}

#[test]
fn minimizing_the_ship_mid_climb_takes_the_ladder_down() {
    let mut h = H::real();
    h.open_ship();
    h.send(Input::ShipCallRocky);
    h.run_until(30_000, is_show_prop);
    assert_cleans_up("ship minimize", &mut h, Input::ShipMinimized);
    assert!(!h.pet.body().is_on_ship());
}

#[test]
fn dragging_rocky_off_his_ladder_to_the_ship_takes_it_down() {
    let mut h = H::real();
    h.open_ship();
    h.send(Input::ShipCallRocky);
    h.run_until(30_000, is_show_prop);
    assert_cleans_up(
        "drag mid-climb",
        &mut h,
        Input::RockyDragStart {
            cursor: Vec2::new(700.0, 800.0),
        },
    );
}

#[test]
fn minimizing_with_rocky_aboard_drops_him_to_the_taskbar() {
    let mut h = H::real();
    h.open_ship();
    h.send(Input::ShipCallRocky);
    h.run_until(30_000, is_show_prop);
    h.run_until(30_000, is_hide_prop);
    assert!(h.pet.body().is_on_ship());
    let out = h.send(Input::ShipMinimized);
    assert!(out.contains(&Output::HideShip));
    h.run_until(
        5_000,
        |o| matches!(o, Output::ShowBubble { text, .. } if text == lines::SHIP_DROP),
    );
    h.run_for(2_000);
    assert_eq!(h.pet.body().pose().0.y, FLOOR);
    assert!(!h.pet.body().is_on_ship());
}
