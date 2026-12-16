//! The twelve scripts and their hand-made beats: everything that is particular to one
//! activity. The shared errands (fetching, hatches, walking) live in [`super::director`].

use std::collections::VecDeque;
use std::f32::consts::TAU;

use fastrand::Rng;

use super::director::{
    Cue, DominoField, ERRAND_PACE, Goal, Run, Senses, Source, Step, ease_in, ease_in_out, ease_out,
    open_crawl_hatch, ramp,
};
use super::sim::{self, PinDeck, base_six_clock};
use super::{
    ActivityKind, ActivityPhase, ActivityProp, BALL_R_1X, Bolt, CLOCK_H_1X, CLOCK_W_1X,
    CRAWL_HATCH_HALF_1X, CarriedItem, Catch, HatchSite, HatchState, MAX_DOMINOES, Note, Pin,
    SCREEN_H_1X, SCREEN_W_1X, SonarLabel, SonarRing, Spark, ValetSignal, Wand, lines,
};
use crate::anim::{AnimState, Direction, Sound};
use crate::body::BodyCommand;
use crate::body::physics::HEAD_ROOM_1X;
use crate::geom::{IRect, Vec2};

/// What he holds up over his head shows this far above his claws (1x px).
pub(super) const HELD_UP_1X: i32 = 8;
/// ...and the waving wands of the parking valet this far.
const WANDS_UP_1X: i32 = 18;
/// How far under the floor line he has to be to be out of sight, with whatever he holds up
/// over his head (1x px).
const CRAWL_DEPTH_1X: f32 = 90.0;
/// Depth at which his carapace and raised claws show above the rim (1x px).
const PEEK_DEPTH_1X: f32 = 24.0;
/// A forgotten crawlspace inspection ends by itself.
const CRAWL_MS: u32 = 34_000;
/// He pops up by himself when nobody knocks for this long.
const CRAWL_ALONE_MS: u32 = 5_500;
/// The mimic copies the cursor this much later.
pub const MIMIC_DELAY_MS: u32 = 450;
const MIMIC_MS: u32 = 6_000;
/// Resting the cursor on the capsule opens it too.
const CAPSULE_HOVER_MS: u32 = 500;
const AIM_MS: u32 = 4_200;
/// Ball speeds, 1x px/s: his own roll, and a flick by the human.
const ROLL_SPEED_1X: f32 = 240.0;
const FLICK_SPEED_1X: f32 = 340.0;
const LUNCH_MS: u32 = 11_000;
const PEEK_HOVER_MS: u32 = 250;
const SCANDAL_MS: u32 = 2_800;
const CLOCK_MS: u32 = 7_500;
/// One sixteenth of the jam.
const JAM_STEP_MS: u32 = 150;
const JAM_STEPS: u32 = 88;
const ECHO_MS: u32 = 350;
const PING_MS: u32 = 1_700;
const PINGS: u32 = 3;
const RING_SPEED_1X: f32 = 150.0;
const RING_REACH_1X: f32 = 235.0;
const CAST_MS: u32 = 1_500;
const REEL_MS: u32 = 1_700;
/// Swimming the cursor over the hook this long hooks it.
const CURSOR_HOOK_MS: u32 = 400;
const DRIFT_MS: u32 = 1_300;
const TIGHTEN_MS: u32 = 1_000;
const SPIN_MS: u32 = 900;
/// Hull bolts as fractions of the ship (from the deck down to the keel, as wide as the
/// deck), in the order he visits them: the corners of the hub's frame, and the keel band in
/// between.
const BOLTS: [(f32, f32); 5] = [
    (0.024, 0.313),
    (0.018, 0.596),
    (0.582, 0.934),
    (0.982, 0.596),
    (0.971, 0.313),
];
const SIGNAL_MS: u32 = 1_400;
const TAPE_MS: u32 = 900;
/// The watch is over when the cursor moves this far (px).
const WAKE_PX: f32 = 8.0;
/// A watch nobody needed (the human never sat still) ends after this long.
const WATCH_UNARMED_MS: u32 = 25_000;

/// The hand-made parts of the scripts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Beat {
    CrawlIn,
    CrawlProwl,
    CrawlOut,
    DominoOne,
    DominoLineUp,
    DominoBell,
    DominoFall,
    DominoSweep,
    ContactApproach,
    ContactMimic,
    ContactToss,
    ContactOpen,
    ContactCollect,
    BowlLane,
    BowlPins,
    BowlInflate,
    BowlAim,
    BowlRoll,
    BowlDeflate,
    BowlSweep,
    LunchUnfold,
    LunchEat,
    LunchFold,
    ClockStick,
    ClockShow,
    ClockPeel,
    JamWarmUp,
    JamPlay,
    JamFade,
    SonarPing,
    SonarFade,
    FishCast,
    FishWait,
    FishReel,
    FishCoil,
    HullClip,
    HullWork,
    HullReturn,
    HullUnclip,
    ValetLight,
    ValetSignal,
    ValetMeasure,
    ValetStow,
    WatchSpot,
    WatchSetUp,
    WatchKeep,
    WatchPack,
}

// --------------------------------------------------------------------------------------
// Scripts
// --------------------------------------------------------------------------------------

fn say(text: &str, ms: u32) -> Step {
    Step::Say(text.to_owned(), ms)
}

/// The whole script of `kind`, from where Rocky stands now.
pub(super) fn script(kind: ActivityKind, s: &Senses, field: &DominoField) -> Vec<Step> {
    use ActivityPhase::{PackingUp, Performing, Setup};
    let fetch = |item| Step::Fetch {
        item,
        aboard: false,
    };
    let mut v = vec![
        Step::Phase(ActivityPhase::Fetching),
        Step::Pace(ERRAND_PACE),
    ];
    match kind {
        ActivityKind::CrawlspaceInspection => v.extend([
            Step::Descend,
            Step::Walk(Goal::Clear),
            Step::Look(Some(AnimState::Curious)),
            Step::Sound(Sound::Step, 1.0),
            Step::Wait(240),
            Step::Sound(Sound::Step, 1.0),
            Step::Wait(240),
            Step::Sound(Sound::Step, 1.0),
            Step::Wait(300),
            say(lines::CRAWL_KNOCK, 1_600),
            Step::Wait(1_000),
            open_crawl_hatch(),
            Step::Phase(Setup),
            Step::Beat(Beat::CrawlIn),
            Step::Phase(Performing),
            Step::Beat(Beat::CrawlProwl),
            Step::Phase(PackingUp),
            Step::Beat(Beat::CrawlOut),
            Step::PutIn,
            Step::Shut,
            say(lines::CRAWL_DONE, 2_800),
            Step::Look(Some(AnimState::Happy)),
            Step::Wait(1_800),
        ]),
        ActivityKind::DominoLine => {
            v.extend([
                say(lines::DOMINO_START, 2_800),
                fetch(CarriedItem::DominoBox),
                Step::Phase(Setup),
                Step::Pace(2.0),
                Step::Walk(Goal::X(field.slot(field.len()) - 34.0 * s.s())),
                Step::Beat(Beat::DominoLineUp),
            ]);
            v.extend(domino_show(field, s.s()));
        }
        ActivityKind::CursorFirstContact => v.extend([
            Step::Look(Some(AnimState::Curious)),
            say(lines::CONTACT_HELLO, 3_000),
            Step::Sound(Sound::Curious, 0.7),
            Step::Wait(1_800),
            Step::Look(None),
            say(lines::CONTACT_GIFT, 2_600),
            fetch(CarriedItem::GiftCapsule),
            Step::Phase(Setup),
            Step::Beat(Beat::ContactApproach),
            Step::Walk(Goal::Mark),
            Step::Phase(Performing),
            Step::Beat(Beat::ContactMimic),
            say(lines::CONTACT_TOSS, 3_000),
            Step::Beat(Beat::ContactToss),
            Step::Beat(Beat::ContactOpen),
            Step::Phase(PackingUp),
            say(lines::CONTACT_TIDY, 2_600),
            Step::Walk(Goal::Mark),
            Step::Beat(Beat::ContactCollect),
            Step::Stow,
        ]),
        ActivityKind::PressureBallBowling => v.extend([
            fetch(CarriedItem::BowlingKit),
            Step::Phase(Setup),
            Step::Beat(Beat::BowlLane),
            Step::Walk(Goal::Mark),
            Step::Beat(Beat::BowlPins),
            Step::Walk(Goal::Mark),
            say(lines::BOWL_BALL, 3_000),
            Step::Beat(Beat::BowlInflate),
            Step::Phase(Performing),
            Step::Beat(Beat::BowlAim),
            Step::Beat(Beat::BowlRoll),
            Step::Beat(Beat::BowlDeflate),
            Step::Phase(PackingUp),
            Step::Look(None),
            Step::Beat(Beat::BowlSweep),
            Step::Stow,
        ]),
        ActivityKind::PrivateLunch => v.extend([
            fetch(CarriedItem::PrivacyScreen),
            Step::Phase(Setup),
            Step::Walk(Goal::Clear),
            say(lines::LUNCH_START, 2_800),
            Step::Beat(Beat::LunchUnfold),
            Step::Phase(Performing),
            Step::Beat(Beat::LunchEat),
            Step::Phase(PackingUp),
            Step::Beat(Beat::LunchFold),
            Step::Stow,
        ]),
        ActivityKind::BaseSixClock => v.extend([
            fetch(CarriedItem::ClockPlate),
            Step::Phase(Setup),
            // Beside the clock, not in front of it.
            Step::Walk(Goal::X(s.monitor.work.right as f32 - 78.0 * s.s())),
            Step::Look(Some(AnimState::Curious)),
            say(lines::CLOCK_WRONG, 3_000),
            Step::Wait(1_800),
            Step::Beat(Beat::ClockStick),
            Step::Phase(Performing),
            Step::Beat(Beat::ClockShow),
            Step::Phase(PackingUp),
            Step::Beat(Beat::ClockPeel),
            Step::Stow,
            say(lines::CLOCK_DONE, 2_600),
        ]),
        ActivityKind::TaskbarJam => v.extend([
            Step::Descend,
            Step::Walk(Goal::Clear),
            Step::Phase(Setup),
            say(lines::JAM_START, 2_600),
            Step::Beat(Beat::JamWarmUp),
            Step::Phase(Performing),
            Step::Beat(Beat::JamPlay),
            Step::Phase(PackingUp),
            Step::Look(Some(AnimState::Greeting)),
            say(lines::JAM_BOW, 3_200),
            Step::Sound(Sound::Greeting, 0.8),
            Step::Beat(Beat::JamFade),
            Step::Wait(1_400),
        ]),
        ActivityKind::SonarPing => v.extend([
            Step::Descend,
            Step::Walk(Goal::Clear),
            Step::Phase(Setup),
            Step::Look(Some(AnimState::Curious)),
            say(lines::SONAR_START, 2_000),
            Step::Wait(1_300),
            Step::Phase(Performing),
            Step::Beat(Beat::SonarPing),
            Step::Phase(PackingUp),
            Step::Look(Some(AnimState::Happy)),
            say(lines::SONAR_DONE, 3_000),
            Step::Beat(Beat::SonarFade),
            Step::Wait(800),
        ]),
        ActivityKind::ShipFishing => v.extend([
            say(lines::FISH_START, 2_400),
            Step::Fetch {
                item: CarriedItem::ChainCoil,
                aboard: true,
            },
            Step::Phase(Setup),
            Step::Beat(Beat::FishCast),
            Step::Phase(Performing),
            Step::Beat(Beat::FishWait),
            Step::Beat(Beat::FishReel),
            Step::Beat(Beat::FishWait),
            Step::Beat(Beat::FishReel),
            Step::Phase(PackingUp),
            Step::Beat(Beat::FishCoil),
            Step::Stow,
            say(lines::FISH_DONE, 2_400),
        ]),
        ActivityKind::TetheredHullWalk => v.extend([
            Step::Fetch {
                item: CarriedItem::TetherKit,
                aboard: true,
            },
            Step::Phase(Setup),
            Step::Walk(Goal::Roof(0.45)),
            say(lines::HULL_START, 3_000),
            Step::Beat(Beat::HullClip),
            Step::Phase(Performing),
            Step::Beat(Beat::HullWork),
            Step::Phase(PackingUp),
            Step::Beat(Beat::HullReturn),
            Step::Beat(Beat::HullUnclip),
            Step::Stow,
        ]),
        ActivityKind::ValetParking => v.extend([
            say(lines::VALET_START, 2_800),
            fetch(CarriedItem::ValetKit),
            Step::Phase(Setup),
            Step::Beat(Beat::ValetLight),
            Step::Phase(Performing),
            Step::Beat(Beat::ValetSignal),
            Step::Beat(Beat::ValetMeasure),
            Step::Phase(PackingUp),
            Step::Beat(Beat::ValetStow),
            Step::Stow,
        ]),
        ActivityKind::NightWatch => v.extend([
            say(lines::WATCH_START, 2_600),
            fetch(CarriedItem::Lantern),
            Step::Phase(Setup),
            Step::Beat(Beat::WatchSpot),
            Step::Walk(Goal::Mark),
            Step::Beat(Beat::WatchSetUp),
            Step::Phase(Performing),
            Step::Beat(Beat::WatchKeep),
            Step::Phase(PackingUp),
            Step::Beat(Beat::WatchPack),
            Step::Stow,
        ]),
    }
    v
}

/// Focus mode: one domino, then back to whatever he was doing. Nothing to hear, nothing
/// to read.
pub(super) fn one_domino_script(field: &DominoField) -> Vec<Step> {
    vec![
        Step::Phase(ActivityPhase::Fetching),
        Step::Pace(1.6),
        Step::Fetch {
            item: CarriedItem::Domino,
            aboard: false,
        },
        Step::Phase(ActivityPhase::Setup),
        Step::Walk(Goal::X(field.slot(field.len()) - 24.0 * field.scale)),
        Step::Beat(Beat::DominoOne),
    ]
}

/// The line stands: fetch the bell, then let it fall.
pub(super) fn cascade_script(field: &DominoField) -> Vec<Step> {
    let mut v = vec![
        Step::Phase(ActivityPhase::Fetching),
        Step::Pace(ERRAND_PACE),
        Step::Fetch {
            item: CarriedItem::Bell,
            aboard: false,
        },
        Step::Phase(ActivityPhase::Setup),
        Step::Walk(Goal::X(field.bell_x() - 24.0 * field.scale)),
        Step::Beat(Beat::DominoBell),
    ];
    v.extend(domino_show(field, field.scale));
    v
}

/// From a standing line with its bell to an empty taskbar.
fn domino_show(field: &DominoField, s: f32) -> Vec<Step> {
    vec![
        Step::Walk(Goal::X(field.x0 - 34.0 * s)),
        Step::Phase(ActivityPhase::Performing),
        Step::Beat(Beat::DominoFall),
        Step::Phase(ActivityPhase::PackingUp),
        Step::Look(None),
        Step::Pace(2.0),
        Step::Walk(Goal::X(field.x0 - 34.0 * s)),
        Step::Beat(Beat::DominoSweep),
        Step::Stow,
    ]
}

// --------------------------------------------------------------------------------------
// State
// --------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum CrawlStage {
    #[default]
    Prowl,
    Rise,
    Up,
    Sink,
}

#[derive(Clone, Debug, Default)]
pub(super) struct Crawl {
    /// Where he stood next to the entrance, the entrance, and where he is under the floor.
    home: f32,
    hole: f32,
    at: f32,
    /// Feet below the floor line, 1x px.
    depth: f32,
    /// The depth at which the current stage began.
    from_depth: f32,
    under: bool,
    stage: CrawlStage,
    ms: u32,
    total_ms: u32,
    alone_ms: u32,
    goal: Option<f32>,
    peek: Option<HatchState>,
    loot: Option<CarriedItem>,
    finds: Vec<CarriedItem>,
    muttered: usize,
    /// Column his voice last came from.
    voice_x: f32,
    hurry: bool,
    floor: f32,
    scale: f32,
}

#[derive(Clone, Debug, Default)]
pub(super) struct Dominoes {
    break_time: bool,
    arrived: bool,
    ms: u32,
}

#[derive(Clone, Copy, Debug, Default)]
struct Capsule {
    from: Vec2,
    to: Vec2,
    fly: f32,
    open: f32,
}

#[derive(Clone, Debug, Default)]
pub(super) struct Contact {
    clock: u32,
    trail: VecDeque<(u32, f32)>,
    cursor0: f32,
    home: f32,
    capsule: Option<Capsule>,
    hover_ms: u32,
    opened_ms: Option<u32>,
    /// Where he picks the empty capsule up.
    pick: Vec2,
}

#[derive(Clone, Debug, Default)]
pub(super) struct Bowling {
    dir: f32,
    lane_x: f32,
    start_x: f32,
    deck: PinDeck,
    next_ms: u32,
    inflate: f32,
    angle: f32,
    speed: f32,
    x: f32,
    thrown: bool,
    last_foot: Vec2,
    scored: bool,
    gathered: usize,
    /// Where he is going to pick up the next pin.
    stand: Option<f32>,
}

#[derive(Clone, Debug, Default)]
pub(super) struct Lunch {
    base: Option<Vec2>,
    panels: f32,
    wobble: f32,
    crumbs: Vec<(Vec2, Vec2)>,
    hover_ms: u32,
    scandal: Option<u32>,
    peeked: bool,
    munched: usize,
}

#[derive(Clone, Debug, Default)]
pub(super) struct Clock {
    center: Vec2,
    text: String,
    /// 0.0 in his claw ..= 1.0 on the taskbar.
    stuck: f32,
    up: bool,
}

#[derive(Clone, Debug, Default)]
pub(super) struct Jam {
    at: Option<Vec2>,
    scale: f32,
    pads: [f32; 5],
    notes: Vec<(Vec2, u32, u8)>,
    step: u32,
    echo: VecDeque<(u32, Vec2)>,
    echoes: u32,
    fade: f32,
}

#[derive(Clone, Debug, Default)]
pub(super) struct Sonar {
    center: Vec2,
    rings: Vec<f32>,
    targets: Vec<(Vec2, &'static str, u32)>,
    pinged: u32,
    scale: f32,
    fade: f32,
}

#[derive(Clone, Debug, Default)]
pub(super) struct Fishing {
    cast: bool,
    side: f32,
    /// How far the chain is let down, 0.0..=1.0.
    down: f32,
    reach: f32,
    caught: Option<Catch>,
    cursor_ms: u32,
    bite_ms: u32,
    sway_ms: u32,
    catches: u32,
    seen: Vec<Catch>,
    hole: Option<HatchState>,
    aboard: bool,
}

#[derive(Clone, Debug, Default)]
pub(super) struct HullWalk {
    out: bool,
    /// Relative to the ship window's top-left corner.
    anchor: Vec2,
    at: Vec2,
    from: Vec2,
    clipped: f32,
    tight: [f32; 5],
    next: usize,
    ms: u32,
    spin_ms: u32,
    sparks: Vec<(Vec2, Vec2, f32)>,
}

#[derive(Clone, Debug, Default)]
pub(super) struct Valet {
    glow: f32,
    signal: ValetSignal,
    shown: u32,
    said: Option<ValetSignal>,
    ms: u32,
    hull: Option<IRect>,
    tape: f32,
    /// Once measured.
    precision: Option<i32>,
    wave_ms: u32,
}

#[derive(Clone, Copy, Debug)]
struct Mote {
    pos: Vec2,
    vel: Vec2,
    heat: f32,
    shooed: bool,
}

#[derive(Clone, Debug, Default)]
pub(super) struct Watch {
    spot: Option<Vec2>,
    side: f32,
    spread: f32,
    glow: f32,
    motes: Vec<Mote>,
    next_mote_ms: u32,
    shooed: u32,
    kept_ms: u32,
    rest: Option<Vec2>,
    shoo_ms: u32,
    awake_ms: Option<u32>,
}

/// The state of the running activity.
#[derive(Clone, Debug)]
pub(super) enum Act {
    Crawl(Crawl),
    Dominoes(Dominoes),
    Contact(Contact),
    Bowling(Bowling),
    Lunch(Lunch),
    Clock(Clock),
    Jam(Jam),
    Sonar(Sonar),
    Fishing(Fishing),
    Hull(HullWalk),
    Valet(Valet),
    Watch(Watch),
}

impl Act {
    pub fn new(kind: ActivityKind, s: &Senses) -> Self {
        match kind {
            ActivityKind::CrawlspaceInspection => Self::Crawl(Crawl::default()),
            ActivityKind::DominoLine => Self::Dominoes(Dominoes::default()),
            ActivityKind::CursorFirstContact => Self::Contact(Contact::default()),
            ActivityKind::PressureBallBowling => Self::Bowling(Bowling {
                deck: PinDeck::new(s.s()),
                ..Bowling::default()
            }),
            ActivityKind::PrivateLunch => Self::Lunch(Lunch::default()),
            ActivityKind::BaseSixClock => Self::Clock(Clock::default()),
            ActivityKind::TaskbarJam => Self::Jam(Jam::default()),
            ActivityKind::SonarPing => Self::Sonar(Sonar::default()),
            ActivityKind::ShipFishing => Self::Fishing(Fishing::default()),
            ActivityKind::TetheredHullWalk => Self::Hull(HullWalk::default()),
            ActivityKind::ValetParking => Self::Valet(Valet::default()),
            ActivityKind::NightWatch => Self::Watch(Watch::default()),
        }
    }

    pub fn set_break_time(&mut self, on: bool) {
        if let Self::Dominoes(d) = self {
            d.break_time = on;
        }
    }

    /// Nothing moves for a long while: the quiet stretches of a night watch.
    pub fn is_resting(&self, phase: ActivityPhase) -> bool {
        matches!(self, Self::Watch(w) if phase == ActivityPhase::Performing
            && w.kept_ms > 60_000 && w.motes.is_empty() && w.awake_ms.is_none())
    }

    /// A click on Rocky is part of the fun right now (else it interrupts him).
    pub fn enjoys_clicks(&self, phase: ActivityPhase) -> bool {
        phase == ActivityPhase::Performing
            && !matches!(self, Self::Sonar(_) | Self::Valet(_) | Self::Contact(_))
    }

    pub fn welcomes_throw(&self, phase: ActivityPhase) -> bool {
        matches!(self, Self::Bowling(b) if phase == ActivityPhase::Performing
            && b.inflate >= 1.0 && b.speed == 0.0 && !b.scored)
    }

    pub fn thrown(&mut self) {
        if let Self::Bowling(b) = self {
            b.thrown = true;
        }
    }

    pub fn is_underground(&self) -> bool {
        matches!(self, Self::Crawl(c) if c.under)
    }

    pub fn hurry_out(&mut self) {
        if let Self::Crawl(c) = self {
            c.hurry = true;
        }
    }

    /// The second hatch, when he is peeking out of one.
    pub fn open_hatch(&self) -> Option<HatchState> {
        match self {
            Self::Crawl(c) => c.peek,
            Self::Fishing(f) => f.hole,
            _ => None,
        }
    }

    pub fn is_on_hull(&self) -> bool {
        match self {
            Self::Hull(h) => h.out || h.clipped > 0.0,
            Self::Fishing(f) => f.aboard,
            _ => false,
        }
    }

    /// The show makes no sense without the ship window.
    pub fn needs_hull(&self, phase: ActivityPhase) -> bool {
        let on_stage = matches!(phase, ActivityPhase::Setup | ActivityPhase::Performing);
        match self {
            Self::Valet(_) | Self::Hull(_) => on_stage || self.is_on_hull(),
            _ => self.is_on_hull(),
        }
    }

    /// How far the props in his raised claws reach above them (1x px).
    pub fn reach_1x(&self) -> i32 {
        match self {
            Self::Valet(v) if v.glow > 0.0 => WANDS_UP_1X,
            _ => 0,
        }
    }

    pub fn speaks_from(&self) -> Option<Vec2> {
        match self {
            // His voice comes out of the taskbar where he spoke, or from above the hatch he
            // pops out of: the bubble stays put while he moves under it.
            Self::Crawl(c) if c.under => {
                let above = if c.peek.is_some() {
                    // Above his raised claw, so that the souvenir stays in view.
                    HEAD_ROOM_1X + (AnimState::Excited.reach_1x() + HELD_UP_1X) as f32
                        - PEEK_DEPTH_1X
                } else {
                    6.0
                };
                Some(Vec2::new(c.voice_x, c.floor - above * c.scale))
            }
            _ => None,
        }
    }

    /// What this activity has on stage (dominoes come from the [`DominoField`]).
    pub fn props(&self, s: &Senses) -> Vec<ActivityProp> {
        let sc = s.s();
        match self {
            Self::Crawl(c) if c.under => vec![ActivityProp::Crawlspace {
                lamp: (c.depth > 40.0).then(|| Vec2::new(c.at, c.floor + 9.0 * sc).round()),
                peek: c.peek,
            }],
            Self::Crawl(_) | Self::Dominoes(_) => Vec::new(),
            Self::Contact(c) => c
                .capsule
                .map(|cap| {
                    let at = cap.from.lerp(cap.to, cap.fly);
                    let arc = 4.0 * 44.0 * sc * cap.fly * (1.0 - cap.fly);
                    ActivityProp::GiftCapsule {
                        pos: (at - Vec2::new(0.0, arc)).round(),
                        spin: if cap.fly < 1.0 {
                            cap.fly * TAU * 1.5
                        } else {
                            0.0
                        },
                        open: cap.open,
                    }
                })
                .into_iter()
                .collect(),
            Self::Bowling(b) => {
                let mut v = Vec::new();
                if b.deck.pins.len() > b.gathered {
                    v.push(ActivityProp::BowlingPins {
                        pins: b.deck.pins[b.gathered..]
                            .iter()
                            .map(|p| Pin {
                                pos: p.pos.round(),
                                angle: p.angle,
                                standing: p.standing,
                            })
                            .collect(),
                    });
                }
                if b.inflate > 0.0 {
                    let r = BALL_R_1X as f32 * sc;
                    v.push(ActivityProp::PressureBall {
                        center: (s.foot - Vec2::new(0.0, r)).round(),
                        angle: b.angle,
                        inflate: b.inflate,
                    });
                }
                v
            }
            Self::Lunch(l) => l
                .base
                .filter(|_| l.panels > 0.0)
                .map(|base| ActivityProp::PrivacyScreen {
                    base: base.round(),
                    panels: l.panels,
                    wobble: l.wobble,
                    crumbs: l.crumbs.iter().map(|(p, _)| p.round()).collect(),
                })
                .into_iter()
                .collect(),
            Self::Clock(c) if c.up => {
                let held = s.foot + Vec2::new(24.0, -34.0) * sc;
                vec![ActivityProp::BaseSixClock {
                    center: held.lerp(c.center, c.stuck).round(),
                    text: c.text.clone(),
                    peel: 1.0 - c.stuck,
                }]
            }
            Self::Clock(_) => Vec::new(),
            Self::Jam(j) => {
                j.at.filter(|_| j.fade > 0.0)
                    .map(|at| ActivityProp::Jam {
                        pads_at: at.round(),
                        spacing: (17.0 * sc).round() as i32,
                        pads: j.pads.map(|p| (p * j.fade).clamp(0.0, 1.0)),
                        notes: j
                            .notes
                            .iter()
                            .map(|&(pos, ms, voice)| Note {
                                pos: pos.round(),
                                age: ramp(ms, NOTE_MS),
                                voice,
                            })
                            .collect(),
                    })
                    .into_iter()
                    .collect()
            }
            Self::Sonar(so) if so.pinged > 0 && so.fade > 0.0 => {
                let reach = RING_REACH_1X * so.scale;
                vec![ActivityProp::Sonar {
                    center: so.center.round(),
                    rings: so
                        .rings
                        .iter()
                        .filter(|&&r| r > 0.0 && r < reach)
                        .map(|&r| SonarRing {
                            radius: r.round() as i32,
                            strength: (1.0 - r / reach) * so.fade,
                        })
                        .collect(),
                    labels: so
                        .targets
                        .iter()
                        .filter(|t| t.2 > 0)
                        .map(|&(pos, text, ms)| SonarLabel {
                            pos: pos.round(),
                            text: text.to_owned(),
                            strength: ramp(ms, 260) * so.fade,
                        })
                        .collect(),
                }]
            }
            Self::Sonar(_) => Vec::new(),
            Self::Fishing(f) if f.cast && f.reach > 0.0 => {
                let (tip, hook) = f.line(s);
                vec![ActivityProp::FishingChain {
                    tip: tip.round(),
                    grip: (s.foot + Vec2::new(10.0 * f.side, -32.0) * sc).round(),
                    hook: hook.round(),
                    caught: f.caught,
                    waterline: (!f.aboard).then(|| s.floor().round() as i32),
                }]
            }
            Self::Fishing(_) => Vec::new(),
            Self::Hull(h) => {
                let Some(ship) = s.ship.filter(|_| h.clipped > 0.0) else {
                    return Vec::new();
                };
                let o = ship.top_left().as_vec2();
                let anchor = o + h.anchor;
                let harness = s.foot - Vec2::new(0.0, 34.0 * sc);
                let end = anchor.lerp(harness, h.clipped);
                let bolts = BOLTS
                    .iter()
                    .zip(h.tight)
                    .map(|(&at, tight)| Bolt {
                        pos: bolt_at(ship, at).round(),
                        tight,
                    })
                    .collect();
                vec![ActivityProp::Tether {
                    anchor: anchor.round(),
                    end: end.round(),
                    slack: (70.0 * sc - anchor.distance(end) * 0.2).max(6.0 * sc),
                    bolts,
                    sparks: h
                        .sparks
                        .iter()
                        .map(|&(p, _, heat)| Spark {
                            pos: (o + p).round(),
                            heat: heat.clamp(0.0, 1.0),
                        })
                        .collect(),
                }]
            }
            Self::Valet(v) => {
                let mut out = Vec::new();
                if let Some(hull) = v.hull.filter(|_| v.tape > 0.0) {
                    let from = s.foot + Vec2::new(30.0, 0.0) * sc;
                    let keel = (hull.bottom as f32).min(from.y - 20.0 * sc);
                    out.push(ActivityProp::TapeMeasure {
                        from: from.round(),
                        to: from.lerp(Vec2::new(from.x, keel), v.tape).round(),
                        label: v
                            .precision
                            .map_or_else(String::new, |px| format!("{px} PX")),
                    });
                }
                if v.glow > 0.0 {
                    let (a, b) = v.angles();
                    out.push(ActivityProp::ValetWands {
                        left: Wand {
                            grip: (s.foot + Vec2::new(-24.0, -64.0) * sc).round(),
                            angle: a,
                        },
                        right: Wand {
                            grip: (s.foot + Vec2::new(17.0, -72.0) * sc).round(),
                            angle: b,
                        },
                        glow: v.glow,
                        signal: v.signal,
                    });
                }
                out
            }
            Self::Watch(w) => {
                let Some(spot) = w.spot.filter(|_| w.spread > 0.0) else {
                    return Vec::new();
                };
                vec![ActivityProp::NightWatch {
                    blanket: (spot + Vec2::new(-w.side * 4.0, 0.0) * sc).round(),
                    lantern: (spot + Vec2::new(w.side * 30.0, 0.0) * sc).round(),
                    spread: w.spread,
                    glow: w.glow,
                    sparks: w
                        .motes
                        .iter()
                        .map(|m| Spark {
                            pos: m.pos.round(),
                            heat: m.heat,
                        })
                        .collect(),
                }]
            }
        }
    }
}

/// How long a jam note floats.
const NOTE_MS: u32 = 1_500;

fn bolt_at(ship: IRect, (u, v): (f32, f32)) -> Vec2 {
    Vec2::new(
        ship.left as f32 + u * ship.width() as f32,
        ship.top as f32 + v * ship.height() as f32,
    )
}

// --------------------------------------------------------------------------------------
// Beats
// --------------------------------------------------------------------------------------

fn pose(foot: Vec2, mode: AnimState, dir: Direction) -> Cue {
    Cue::Body(BodyCommand::Pose { foot, mode, dir })
}

fn front(right: bool) -> Direction {
    crate::body::physics::walking_direction(right)
}

/// Move `x` towards `to` by at most `step`.
fn approach(x: f32, to: f32, step: f32) -> f32 {
    x + (to - x).clamp(-step, step)
}

/// One tick of `beat`; true when it is over.
pub(super) fn play(
    run: &mut Run,
    beat: Beat,
    s: &Senses,
    field: &mut DominoField,
    rng: &mut Rng,
    cues: &mut Vec<Cue>,
) -> bool {
    // The state is taken out of the run for the beat, so both can be used freely.
    let mut act = std::mem::replace(&mut run.act, Act::Dominoes(Dominoes::default()));
    let done = match &mut act {
        Act::Crawl(c) => c.play(beat, run, s, rng, cues),
        Act::Dominoes(d) => d.play(beat, run, s, field, cues),
        Act::Contact(c) => c.play(beat, run, s, cues),
        Act::Bowling(b) => b.play(beat, run, s, rng, cues),
        Act::Lunch(l) => l.play(beat, run, s, rng, cues),
        Act::Clock(c) => c.play(beat, run, s, cues),
        Act::Jam(j) => j.play(beat, run, s, cues),
        Act::Sonar(so) => so.play(beat, run, s, cues),
        Act::Fishing(f) => f.play(beat, run, s, rng, cues),
        Act::Hull(h) => h.play(beat, run, s, rng, cues),
        Act::Valet(v) => v.play(beat, run, s, cues),
        Act::Watch(w) => w.play(beat, run, s, rng, cues),
    };
    run.act = act;
    done
}

impl Crawl {
    const HOP_MS: u32 = 480;
    const SINK_MS: u32 = 520;
    const FINDS: [CarriedItem; 5] = [
        CarriedItem::Screw,
        CarriedItem::Sock,
        CarriedItem::Cookie,
        CarriedItem::LostPixel,
        CarriedItem::DustBunny,
    ];

    fn foot(&self) -> Vec2 {
        Vec2::new(self.at, self.floor + self.depth * self.scale)
    }

    fn clip(&self) -> i32 {
        (self.floor + 3.0 * self.scale).round() as i32
    }

    fn play(
        &mut self,
        beat: Beat,
        run: &mut Run,
        s: &Senses,
        rng: &mut Rng,
        cues: &mut Vec<Cue>,
    ) -> bool {
        match beat {
            Beat::CrawlIn => self.climb_in(run, s, rng, cues),
            Beat::CrawlProwl => self.prowl(run, s, rng, cues),
            Beat::CrawlOut => self.climb_out(run, s, cues),
            _ => true,
        }
    }

    fn climb_in(&mut self, run: &mut Run, s: &Senses, rng: &mut Rng, cues: &mut Vec<Cue>) -> bool {
        if run.fresh {
            self.home = s.foot.x;
            self.floor = s.floor();
            self.scale = s.s();
            self.hole = run.hatch.map_or(s.foot.x, |h| h.pos.x as f32);
            self.finds = Self::FINDS.to_vec();
            rng.shuffle(&mut self.finds);
            run.look = None;
        }
        let right = self.hole >= self.home;
        if run.t < Self::HOP_MS {
            let k = ramp(run.t, Self::HOP_MS);
            self.at = self.home + (self.hole - self.home) * ease_in_out(k);
            let hop = 4.0 * 24.0 * self.scale * k * (1.0 - k);
            let foot = Vec2::new(self.at, self.floor - hop);
            cues.push(pose(foot, AnimState::Fall, front(right)));
            return false;
        }
        self.at = self.hole;
        self.voice_x = self.at;
        self.under = true;
        run.clip = Some(self.clip());
        let t = run.t - Self::HOP_MS;
        self.depth = CRAWL_DEPTH_1X * ease_in_out(ramp(t, Self::SINK_MS));
        cues.push(pose(self.foot(), AnimState::Climb, front(right)));
        if t < Self::SINK_MS {
            return false;
        }
        run.inside = true;
        let t = t - Self::SINK_MS;
        if let Some(h) = &mut run.hatch {
            h.open = 1.0 - ease_in(ramp(t, 300));
            h.seam = 1.0 - ramp(t.saturating_sub(300), 200);
        }
        if t < 500 {
            return false;
        }
        run.hatch = None;
        true
    }

    fn prowl(&mut self, run: &mut Run, s: &Senses, rng: &mut Rng, cues: &mut Vec<Cue>) -> bool {
        self.total_ms += s.dt_ms;
        self.ms += s.dt_ms;
        // A knock is always worth a visit, also while he is already up somewhere.
        if let Some(k) = run.knocks.last() {
            let x = s.clamp_x(k.x, 12.0 * self.scale);
            self.alone_ms = 0;
            if self.stage != CrawlStage::Prowl && (x - self.at).abs() > 30.0 * self.scale {
                self.goal = Some(x);
                if self.stage != CrawlStage::Sink {
                    self.enter(CrawlStage::Sink);
                }
            } else if self.stage == CrawlStage::Prowl {
                if self.goal.is_none() {
                    self.voice_x = self.at;
                    run.say(lines::CRAWL_COMING, 1_400, cues);
                }
                self.goal = Some(x);
            }
        }
        match self.stage {
            CrawlStage::Prowl => {
                if let Some(x) = self.goal {
                    self.at = approach(self.at, x, 270.0 * self.scale * s.dt_ms as f32 / 1000.0);
                    if (self.at - x).abs() < 1.0 {
                        self.goal = None;
                        self.voice_x = self.at;
                        self.loot = self.finds.get(run_pops(&self.finds, self.loot)).copied();
                        self.peek = Some(HatchState {
                            pos: Vec2::new(self.at, self.floor).round(),
                            half_w: CRAWL_HATCH_HALF_1X,
                            site: HatchSite::Taskbar,
                            ..HatchState::default()
                        });
                        self.enter(CrawlStage::Rise);
                        run.sound(Sound::Step, 0.7, cues);
                    }
                } else {
                    self.alone_ms += s.dt_ms;
                    // Pottering about: the lamp wanders a little.
                    let drift = (self.total_ms as f32 / 900.0).sin() * 16.0 * self.scale;
                    let x = s.clamp_x(self.at + drift * s.dt_ms as f32 / 1000.0, 0.0);
                    self.at = x;
                    let say_at = 1_800 + 4_000 * self.muttered as u32;
                    if self.alone_ms >= 1_800 && self.total_ms >= say_at {
                        let text = lines::CRAWL_MUFFLED[self.muttered % lines::CRAWL_MUFFLED.len()];
                        self.muttered += 1;
                        self.voice_x = self.at;
                        run.say(text, 2_400, cues);
                    }
                    if self.alone_ms >= CRAWL_ALONE_MS {
                        self.alone_ms = 0;
                        if self.finds.len() <= 2 || self.total_ms >= CRAWL_MS {
                            return true;
                        }
                        let away = (90.0 + 130.0 * rng.f32()) * self.scale;
                        let side = if rng.bool() { 1.0 } else { -1.0 };
                        self.goal = Some(s.clamp_x(self.at + side * away, 12.0 * self.scale));
                    }
                    if self.finds.len() <= 1 {
                        return true;
                    }
                }
                cues.push(pose(self.foot(), AnimState::Idle, Direction::SE));
            }
            CrawlStage::Rise => {
                let k = ease_out(ramp(self.ms, 420));
                self.lid(ramp(self.ms, 200));
                self.depth = self.from_depth + (PEEK_DEPTH_1X - self.from_depth) * k;
                run.inside = false;
                run.look = Some(AnimState::Excited);
                run.carried = self.loot;
                cues.push(pose(self.foot(), AnimState::Idle, Direction::SE));
                if self.ms >= 420 {
                    if let Some(item) = self.loot {
                        run.say(lines::souvenir(item), 2_600, cues);
                        run.sound(Sound::Happy, 0.7, cues);
                    }
                    self.enter(CrawlStage::Up);
                }
            }
            CrawlStage::Up => {
                if run.clicked {
                    run.say(lines::CRAWL_POKE, 1_800, cues);
                    run.sound(Sound::Excited, 0.7, cues);
                    self.ms = self.ms.min(1_200);
                }
                if self.ms >= 2_700 {
                    self.enter(CrawlStage::Sink);
                }
            }
            CrawlStage::Sink => {
                let k = ease_in(ramp(self.ms, 340));
                self.depth = self.from_depth + (CRAWL_DEPTH_1X - self.from_depth) * k;
                cues.push(pose(self.foot(), AnimState::Idle, Direction::SE));
                if self.ms >= 340 {
                    run.inside = true;
                    run.look = None;
                    run.carried = None;
                    // He may have turned back before the lid was all the way up.
                    let open = self.peek.map_or(0.0, |h| h.open);
                    self.lid(open.min(1.0 - ramp(self.ms - 340, 260)));
                }
                if self.ms >= 600 {
                    self.peek = None;
                    if let Some(item) = self.loot {
                        self.finds.retain(|&f| f != item);
                    }
                    self.enter(CrawlStage::Prowl);
                }
            }
        }
        false
    }

    fn enter(&mut self, stage: CrawlStage) {
        self.stage = stage;
        self.ms = 0;
        self.from_depth = self.depth;
    }

    fn lid(&mut self, open: f32) {
        if let Some(h) = &mut self.peek {
            h.open = open;
            h.seam = open.min(1.0);
        }
    }

    fn climb_out(&mut self, run: &mut Run, s: &Senses, cues: &mut Vec<Cue>) -> bool {
        const TRAVEL: u32 = 0;
        const OPEN: u32 = 1;
        const RISE: u32 = 2;
        const HOP: u32 = 3;
        if run.fresh {
            self.ms = 0;
            self.alone_ms = TRAVEL;
            self.voice_x = self.at;
            run.look = None;
            if self.hurry {
                // Out through the nearest hole: the one he is in, or a new one right here.
                self.hole = self.at;
                let side = if self.hole < (s.monitor.work.left + s.monitor.work.right) as f32 / 2.0
                {
                    1.0
                } else {
                    -1.0
                };
                self.home = s.clamp_x(self.hole + side * 84.0 * self.scale, 0.0);
                run.hatch = self.peek.or(run.hatch);
                if run.inside {
                    run.say(lines::CRAWL_COMING, 1_200, cues);
                }
            }
            self.peek = None;
        }
        self.ms += s.dt_ms;
        // Reuses `alone_ms` as the stage of the way out.
        match self.alone_ms {
            TRAVEL => {
                let step = 300.0 * self.scale * s.dt_ms as f32 / 1000.0;
                self.at = approach(self.at, self.hole, step);
                cues.push(pose(self.foot(), AnimState::Idle, Direction::SE));
                if (self.at - self.hole).abs() < 1.0 {
                    self.alone_ms = OPEN;
                    self.ms = 0;
                    if run.hatch.is_none() {
                        run.hatch = Some(HatchState {
                            pos: Vec2::new(self.hole, self.floor).round(),
                            half_w: CRAWL_HATCH_HALF_1X,
                            ..HatchState::default()
                        });
                    }
                }
            }
            OPEN => {
                let k = ramp(self.ms, if self.hurry { 160 } else { 320 });
                if let Some(h) = &mut run.hatch {
                    h.open = h.open.max(ease_out(k));
                    h.seam = h.seam.max(k);
                }
                cues.push(pose(self.foot(), AnimState::Idle, Direction::SE));
                if k >= 1.0 {
                    self.alone_ms = RISE;
                    self.ms = 0;
                    run.inside = false;
                    run.sound(Sound::Step, 0.6, cues);
                    if !self.hurry {
                        // The best find comes along for one last look.
                        run.carried = self.finds.first().copied();
                    }
                }
            }
            RISE => {
                let speed = CRAWL_DEPTH_1X / if self.hurry { 0.26 } else { 0.5 };
                self.depth = (self.depth - speed * s.dt_ms as f32 / 1000.0).max(0.0);
                cues.push(pose(
                    self.foot(),
                    AnimState::Climb,
                    front(self.home >= self.hole),
                ));
                if self.depth <= 0.0 {
                    self.alone_ms = HOP;
                    self.ms = 0;
                }
            }
            _ => {
                run.clip = None;
                self.under = false;
                let k = ramp(self.ms, if self.hurry { 260 } else { 420 });
                self.at = self.hole + (self.home - self.hole) * ease_in_out(k);
                let hop = 4.0 * 22.0 * self.scale * k * (1.0 - k);
                let foot = Vec2::new(self.at, self.floor - hop);
                cues.push(pose(foot, AnimState::Fall, front(self.home >= self.hole)));
                if k >= 1.0 {
                    cues.push(Cue::Body(BodyCommand::EndPose));
                    return true;
                }
            }
        }
        false
    }
}

/// The next find that is not the one he just showed.
fn run_pops(finds: &[CarriedItem], last: Option<CarriedItem>) -> usize {
    finds
        .iter()
        .position(|f| Some(*f) != last)
        .unwrap_or_default()
}

impl Dominoes {
    fn play(
        &mut self,
        beat: Beat,
        run: &mut Run,
        s: &Senses,
        field: &mut DominoField,
        cues: &mut Vec<Cue>,
    ) -> bool {
        if run.fresh {
            self.ms = 0;
            self.arrived = false;
        }
        self.ms += s.dt_ms;
        let dt = s.dt_ms as f32 / 1000.0;
        match beat {
            Beat::DominoOne => {
                run.look = Some(AnimState::Curious);
                let claw = run.claw(s.foot, s.mode, s.dir, s.s());
                let slot = Vec2::new(field.slot(field.len()), field.floor - 8.0 * s.s());
                let k = ease_in_out(ramp(self.ms.saturating_sub(350), 650));
                run.carried_at = Some(claw.lerp(slot, k));
                if k < 1.0 {
                    return false;
                }
                field.place(0.0);
                run.carried = None;
                run.carried_at = None;
                run.look = None;
                true
            }
            Beat::DominoLineUp => {
                if run.fresh {
                    let last = field.slot(MAX_DOMINOES) + 4.0 * s.s();
                    cues.push(walk(s, last));
                    return false;
                }
                if s.happened(|e| *e == crate::body::BodyEvent::Arrived) || self.ms > 20_000 {
                    self.arrived = true;
                }
                let claw = s.foot.x + 27.0 * s.s();
                while field.len() < MAX_DOMINOES
                    && (claw >= field.slot(field.len()) || self.arrived)
                {
                    field.place(9.0);
                    run.sound(Sound::Step, 0.45, cues);
                }
                for lift in &mut field.lift {
                    *lift = (*lift - 60.0 * dt).max(0.0);
                }
                if field.len() < MAX_DOMINOES || !self.arrived {
                    return false;
                }
                field.bell = true;
                run.carried = None;
                field.lift.iter().all(|&l| l <= 0.0)
            }
            Beat::DominoBell => {
                run.look = Some(AnimState::Curious);
                let claw = run.claw(s.foot, s.mode, s.dir, s.s());
                let stand = Vec2::new(field.bell_x(), field.floor - 9.0 * s.s());
                let k = ease_in_out(ramp(self.ms, 600));
                run.carried_at = Some(claw.lerp(stand, k));
                if k < 1.0 {
                    return false;
                }
                field.bell = true;
                run.carried = None;
                run.carried_at = None;
                run.look = None;
                true
            }
            Beat::DominoFall => {
                if run.fresh {
                    run.look = Some(AnimState::Thinking);
                    run.say(lines::DOMINO_READY, 2_200, cues);
                }
                if run.clicked {
                    self.ms = self.ms.max(1_500);
                }
                if !field.chain.is_tipped() && self.ms >= 1_500 {
                    run.look = None;
                    field.chain.tip();
                }
                let was = field.chain.fallen();
                // Small steps keep the cascade the same at any tick rate.
                let mut left = s.dt_ms;
                while left > 0 && field.chain.is_tipped() {
                    let ms = left.min(4);
                    left -= ms;
                    if field.chain.step(ms as f32 / 1000.0) {
                        field.bell_swing_ms = Some(0);
                        self.ms = 10_000;
                        run.look = Some(AnimState::Excited);
                        let text = if self.break_time {
                            lines::DOMINO_BREAK
                        } else {
                            lines::DOMINO_DING
                        };
                        run.say(text, 3_200, cues);
                        run.sound(Sound::Excited, 0.9, cues);
                    }
                }
                if field.chain.fallen() > was {
                    run.sound(Sound::Step, 0.5, cues);
                }
                if let Some(ms) = &mut field.bell_swing_ms {
                    *ms += s.dt_ms;
                }
                // Cheer for a moment; a line without a working bell just settles.
                (field.chain.has_rung() && self.ms >= 13_000)
                    || (!field.chain.has_rung() && field.chain.is_settled())
                    || field.is_empty()
            }
            Beat::DominoSweep => {
                if run.fresh {
                    cues.push(walk(s, field.bell_x() + 6.0 * s.s()));
                    return false;
                }
                self.arrived |=
                    s.happened(|e| *e == crate::body::BodyEvent::Arrived) || self.ms > 20_000;
                let claw = s.foot.x + 27.0 * s.s();
                while field.swept < field.len() && (claw >= field.slot(field.swept) || self.arrived)
                {
                    field.swept += 1;
                    run.carried = Some(CarriedItem::DominoBox);
                    run.sound(Sound::Step, 0.4, cues);
                }
                if field.bell && field.swept == field.len() && claw >= field.bell_x() {
                    field.bell = false;
                }
                if !self.arrived {
                    return false;
                }
                *field = DominoField::default();
                run.carried = Some(CarriedItem::DominoBox);
                true
            }
            _ => true,
        }
    }
}

fn walk(s: &Senses, x: f32) -> Cue {
    Cue::Body(BodyCommand::WalkTo {
        x: s.clamp_x(x, 0.0).round() as i32,
    })
}

impl Contact {
    /// Where the cursor is, or a polite guess beside him.
    fn cursor(&self, s: &Senses) -> Vec2 {
        s.cursor.unwrap_or_else(|| {
            let mid = (s.monitor.work.left + s.monitor.work.right) as f32 / 2.0;
            let side = if s.foot.x < mid { 1.0 } else { -1.0 };
            let x = if self.trail.is_empty() {
                s.foot.x + side * 100.0 * s.s()
            } else {
                self.cursor0
            };
            Vec2::new(x, s.floor() - 40.0 * s.s())
        })
    }

    fn play(&mut self, beat: Beat, run: &mut Run, s: &Senses, cues: &mut Vec<Cue>) -> bool {
        let sc = s.s();
        self.clock += s.dt_ms;
        let cursor = self.cursor(s);
        match beat {
            Beat::ContactApproach => {
                // Not too close: first contact needs manners.
                let side = if s.foot.x <= cursor.x { -1.0 } else { 1.0 };
                let mut x = s.clamp_x(cursor.x + side * 105.0 * sc, 0.0);
                if (x - cursor.x).abs() < 60.0 * sc {
                    x = s.clamp_x(cursor.x - side * 105.0 * sc, 0.0);
                }
                run.mark = x;
                true
            }
            Beat::ContactMimic => {
                if run.fresh {
                    self.home = s.foot.x;
                    self.cursor0 = cursor.x;
                    self.trail.clear();
                    run.say(lines::CONTACT_MIMIC, 2_600, cues);
                    cues.push(Cue::Body(BodyCommand::SetPace(4.5)));
                }
                self.trail.push_back((self.clock, cursor.x));
                while self.trail.len() > 1 && self.trail[1].0 + MIMIC_DELAY_MS <= self.clock {
                    self.trail.pop_front();
                }
                let (at, x) = self.trail[0];
                let then = if at + MIMIC_DELAY_MS <= self.clock {
                    x
                } else {
                    self.cursor0
                };
                // Copy its sideways moves, creeping closer all the while.
                let towards = (cursor.x - self.home).signum();
                let creep = 38.0 * sc * ramp(run.t, MIMIC_MS);
                let copy = (then - self.cursor0).clamp(-130.0 * sc, 130.0 * sc);
                let goal = s.clamp_x(self.home + copy + towards * creep, 0.0);
                if (goal - s.foot.x).abs() > 3.0 * sc {
                    cues.push(walk(s, goal));
                    run.look = None;
                } else if s.mode == AnimState::Idle {
                    run.look = Some(AnimState::Curious);
                }
                if run.t < MIMIC_MS {
                    return false;
                }
                cues.push(Cue::Body(BodyCommand::SetPace(ERRAND_PACE)));
                cues.push(walk(s, s.foot.x));
                true
            }
            Beat::ContactToss => {
                if run.fresh {
                    run.look = Some(AnimState::Greeting);
                    let from = run.claw(s.foot, s.mode, s.dir, sc);
                    // It lands on the taskbar below the cursor, never on his own feet.
                    let mut x = s.clamp_x(cursor.x, -20.0 * sc);
                    if (x - s.foot.x).abs() < 50.0 * sc {
                        let side = if x >= s.foot.x { 1.0 } else { -1.0 };
                        x = s.foot.x + side * 50.0 * sc;
                        if (s.clamp_x(x, -20.0 * sc) - x).abs() > 1.0 {
                            x = s.foot.x - side * 50.0 * sc;
                        }
                    }
                    self.capsule = Some(Capsule {
                        from,
                        to: Vec2::new(x, s.floor() - 6.0 * sc),
                        ..Capsule::default()
                    });
                    run.carried = None;
                    run.sound(Sound::Curious, 0.8, cues);
                }
                let k = ramp(run.t, 800);
                if let Some(cap) = &mut self.capsule {
                    cap.fly = k;
                }
                if k < 1.0 {
                    return false;
                }
                run.sound(Sound::Step, 0.6, cues);
                true
            }
            Beat::ContactOpen => {
                let Some(cap) = &mut self.capsule else {
                    return true;
                };
                if run.fresh {
                    run.look = Some(AnimState::Curious);
                }
                if let Some(ms) = &mut self.opened_ms {
                    *ms += s.dt_ms;
                    cap.open = ease_out(ramp(*ms, 350));
                    if *ms < 3_600 {
                        return false;
                    }
                    // Walk over to it next (it waits in front of his claw).
                    let side = if s.foot.x <= cap.to.x { -1.0 } else { 1.0 };
                    run.mark = s.clamp_x(cap.to.x + side * 26.0 * sc, 0.0);
                    run.look = None;
                    return true;
                }
                let near = |p: Vec2, r: f32| p.distance(cap.to) <= r * sc;
                let clicked = run.knocks.iter().any(|&k| near(k, 22.0));
                if s.cursor.is_some_and(|c| near(c, 14.0)) {
                    self.hover_ms += s.dt_ms;
                } else {
                    self.hover_ms = 0;
                }
                let by_human = clicked || self.hover_ms >= CAPSULE_HOVER_MS;
                if by_human || run.t >= 12_000 {
                    self.opened_ms = Some(0);
                    run.look = Some(AnimState::Excited);
                    let text = if by_human {
                        lines::CONTACT_OPENED
                    } else {
                        lines::CONTACT_SELF_OPEN
                    };
                    run.say(text, 3_400, cues);
                    run.sound(Sound::Excited, 0.9, cues);
                }
                false
            }
            Beat::ContactCollect => {
                run.look = Some(AnimState::Curious);
                if let Some(cap) = &mut self.capsule {
                    cap.open = 1.0 - ramp(run.t, 300);
                    if run.t < 300 {
                        return false;
                    }
                    self.pick = cap.to;
                    self.capsule = None;
                    run.carried = Some(CarriedItem::EmptyCapsule);
                }
                // From the floor up into his claw.
                let claw = run.claw(s.foot, s.mode, s.dir, sc);
                let k = ease_in_out(ramp(run.t.saturating_sub(300), 350));
                run.carried_at = Some(self.pick.lerp(claw, k));
                if k < 1.0 {
                    return false;
                }
                run.carried_at = None;
                run.look = None;
                true
            }
            _ => true,
        }
    }
}

impl Bowling {
    fn play(
        &mut self,
        beat: Beat,
        run: &mut Run,
        s: &Senses,
        rng: &mut Rng,
        cues: &mut Vec<Cue>,
    ) -> bool {
        let sc = s.s();
        let radius = BALL_R_1X as f32 * sc;
        match beat {
            Beat::BowlLane => {
                let (lo, hi) = s.walk_range();
                self.dir = if hi - s.foot.x >= s.foot.x - lo {
                    1.0
                } else {
                    -1.0
                };
                // Room for the approach, the pins and the run-out behind them.
                let lane = (190.0 * sc).min((hi - lo) * 0.45);
                let out = 95.0 * sc;
                self.start_x = if self.dir > 0.0 {
                    s.foot.x.clamp(lo, (hi - lane - out).max(lo))
                } else {
                    s.foot.x.clamp((lo + lane + out).min(hi), hi)
                };
                self.lane_x = self.start_x + self.dir * lane;
                run.mark = self.lane_x - self.dir * 30.0 * sc;
                true
            }
            Beat::BowlPins => {
                if run.fresh {
                    run.look = Some(AnimState::Curious);
                }
                self.next_ms += s.dt_ms;
                if self.next_ms >= 170 {
                    self.next_ms = 0;
                    if !self.deck.stand(self.lane_x, self.dir, s.floor(), rng) {
                        run.carried = Some(CarriedItem::FoldedBall);
                        run.mark = self.start_x;
                        run.look = None;
                        return true;
                    }
                    run.sound(Sound::Step, 0.45, cues);
                }
                false
            }
            Beat::BowlInflate => {
                self.inflate = ease_out(ramp(run.t, 800)).max(0.02);
                run.look = Some(AnimState::Sleep);
                // The folded ball is now the thing around him.
                run.carried = None;
                if run.fresh {
                    run.sound(Sound::Thinking, 0.6, cues);
                }
                run.t >= 800
            }
            Beat::BowlAim => {
                if self.thrown {
                    return self.fly(run, s, cues);
                }
                // A little rocking back and forth while he lines it up.
                self.angle = 0.18 * (run.t as f32 / 260.0).sin();
                let power = if run.clicked {
                    FLICK_SPEED_1X
                } else if run.t >= AIM_MS {
                    ROLL_SPEED_1X
                } else {
                    return false;
                };
                self.speed = self.dir * power * sc;
                run.sound(Sound::Excited, 0.8, cues);
                true
            }
            Beat::BowlRoll => {
                if run.fresh {
                    self.x = s.foot.x;
                    run.look = Some(AnimState::Dragged);
                }
                let mut left = s.dt_ms;
                let (lo, hi) = s.walk_range();
                while left > 0 {
                    let ms = left.min(4);
                    left -= ms;
                    let h = ms as f32 / 1000.0;
                    self.x += self.speed * h;
                    self.angle += self.speed * h / radius;
                    let past = (self.x - self.lane_x) * self.dir - 40.0 * sc;
                    let drag = if past > 0.0 { 420.0 } else { 14.0 };
                    self.speed = approach(self.speed, 0.0, drag * sc * h);
                    if self.x <= lo || self.x >= hi {
                        self.x = self.x.clamp(lo, hi);
                        self.speed *= -0.35;
                    }
                    let hit = self.deck.step(h, Some((self.x, radius, self.speed)), rng);
                    if hit > 0 {
                        run.sound(Sound::Step, 1.0, cues);
                    }
                }
                cues.push(pose(
                    Vec2::new(self.x, s.floor()),
                    AnimState::Dragged,
                    front(self.speed >= 0.0),
                ));
                if (self.speed.abs() > 4.0 * sc || !self.deck.is_settled()) && run.t < 12_000 {
                    return false;
                }
                self.speed = 0.0;
                self.scored = true;
                run.say(lines::bowling_score(self.deck.down()), 3_400, cues);
                let sound = if self.deck.down() == sim::PINS {
                    Sound::Excited
                } else {
                    Sound::Happy
                };
                run.sound(sound, 1.0, cues);
                true
            }
            Beat::BowlDeflate => {
                self.inflate = 1.0 - ease_in(ramp(run.t, 600));
                run.look = Some(AnimState::Sleep);
                if run.t < 600 {
                    return false;
                }
                self.inflate = 0.0;
                if run.carried.is_none() {
                    cues.push(Cue::Body(BodyCommand::EndPose));
                    run.carried = Some(CarriedItem::FoldedBall);
                }
                run.look = Some(AnimState::Excited);
                run.t >= 2_600
            }
            Beat::BowlSweep => {
                // Collect the pins from the near end to the far end.
                if run.fresh {
                    self.deck
                        .pins
                        .sort_by(|a, b| (a.pos.x * self.dir).total_cmp(&(b.pos.x * self.dir)));
                    self.stand = None;
                }
                self.next_ms += s.dt_ms;
                let claw = s.foot.x + if s.dir.faces_right() { 27.0 } else { -27.0 } * sc;
                let there = self.stand.is_some_and(|x| {
                    (x - s.foot.x).abs() < 3.0
                        || s.happened(|e| *e == crate::body::BodyEvent::Arrived)
                        || self.next_ms > 15_000
                });
                let before = self.gathered;
                while let Some(pin) = self.deck.pins.get(self.gathered) {
                    let in_reach = (claw - pin.pos.x).abs() <= 14.0 * sc;
                    if !(in_reach || (there && self.gathered == before)) {
                        break;
                    }
                    self.gathered += 1;
                    run.sound(Sound::Step, 0.4, cues);
                }
                let Some(pin) = self.deck.pins.get(self.gathered) else {
                    run.carried = Some(CarriedItem::BowlingKit);
                    return true;
                };
                if self.stand.is_none() || self.gathered > before {
                    // Stand so that the claw ends up over the pin.
                    let side = if pin.pos.x >= s.foot.x { 1.0 } else { -1.0 };
                    let stand = s.clamp_x(pin.pos.x - side * 27.0 * sc, 0.0);
                    self.stand = Some(stand);
                    self.next_ms = 0;
                    cues.push(walk(s, stand));
                }
                false
            }
            _ => true,
        }
    }

    /// The human threw him, ball and all: roll on from wherever he lands.
    fn fly(&mut self, run: &mut Run, s: &Senses, cues: &mut Vec<Cue>) -> bool {
        let sc = s.s();
        let dt = (s.dt_ms as f32 / 1000.0).max(0.001);
        let v = (s.foot.x - self.last_foot.x) / dt;
        let moving = self.last_foot != Vec2::ZERO;
        self.last_foot = s.foot;
        if matches!(s.mode, AnimState::Dragged | AnimState::Fall) {
            if moving && s.mode == AnimState::Fall {
                self.x = v; // the last speed in the air
                self.angle += v * dt / (BALL_R_1X as f32 * sc);
            }
            return false;
        }
        // Down again. He always heads for the pins; a good throw makes him faster.
        self.dir = if self.lane_x >= s.foot.x { 1.0 } else { -1.0 };
        let speed = self.x.abs().clamp(ROLL_SPEED_1X * sc, 620.0 * sc);
        self.speed = self.dir * speed;
        run.sound(Sound::Excited, 1.0, cues);
        true
    }
}

impl Lunch {
    fn screen(&self, sc: f32) -> Option<IRect> {
        let base = self.base?.round();
        let (w, h) = (SCREEN_W_1X as f32 * sc, SCREEN_H_1X as f32 * sc);
        Some(IRect::new(
            base.x - (w / 2.0) as i32,
            base.y - h as i32,
            base.x + (w / 2.0) as i32,
            base.y,
        ))
    }

    fn play(
        &mut self,
        beat: Beat,
        run: &mut Run,
        s: &Senses,
        rng: &mut Rng,
        cues: &mut Vec<Cue>,
    ) -> bool {
        let sc = s.s();
        match beat {
            Beat::LunchUnfold => {
                if run.fresh {
                    self.base = Some(Vec2::new(s.foot.x, s.floor()));
                }
                // The middle panel comes out of his claw, then the wings swing open.
                run.look = Some(AnimState::Curious);
                run.carried = None;
                let before = self.panels;
                self.panels = 3.0 * ramp(run.t, 1_350);
                if before.ceil() < self.panels.ceil() {
                    run.sound(Sound::Step, 0.5, cues);
                }
                self.panels = self.panels.max(0.05);
                run.t >= 1_500
            }
            Beat::LunchEat => {
                run.look = Some(AnimState::Happy);
                let Some(screen) = self.screen(sc) else {
                    return true;
                };
                let dt = s.dt_ms as f32 / 1000.0;
                for (p, v) in &mut self.crumbs {
                    v.y += 420.0 * sc * dt;
                    *p += *v * dt;
                }
                let floor = s.floor();
                self.crumbs.retain(|(p, _)| p.y < floor);
                if let Some(ms) = &mut self.scandal {
                    // Up over the top of the screen, outraged, and down again.
                    *ms += s.dt_ms;
                    let ms = *ms;
                    let up = if ms < 260 {
                        ease_out(ramp(ms, 260))
                    } else {
                        1.0 - ease_in_out(ramp(ms.saturating_sub(SCANDAL_MS - 400), 400))
                    };
                    run.look = Some(AnimState::Excited);
                    self.wobble = if ms < 900 {
                        2.5 * (ms as f32 / 35.0).sin()
                    } else {
                        0.0
                    };
                    let foot = Vec2::new(s.foot.x, floor - 34.0 * sc * up);
                    cues.push(pose(foot, AnimState::Idle, Direction::SE));
                    if ms >= SCANDAL_MS {
                        cues.push(Cue::Body(BodyCommand::EndPose));
                        self.scandal = None;
                        self.hover_ms = 0;
                        return true; // no appetite any more
                    }
                    return false;
                }
                let inside = |p: Vec2| screen.contains(p.round());
                if s.cursor.is_some_and(inside) {
                    self.hover_ms += s.dt_ms;
                } else {
                    self.hover_ms = 0;
                }
                let caught = run.clicked
                    || run.knocks.iter().any(|&k| inside(k))
                    || self.hover_ms >= PEEK_HOVER_MS;
                if caught && run.t >= 700 {
                    self.peeked = true;
                    self.scandal = Some(0);
                    run.say(lines::LUNCH_SCANDAL, SCANDAL_MS, cues);
                    run.sound(Sound::Excited, 1.0, cues);
                    return false;
                }
                // Munch, munch, pause.
                let bite = run.t % 1_900;
                let chewing = bite < 1_200;
                self.wobble = if chewing {
                    0.9 * (run.t as f32 / 55.0).sin()
                } else {
                    0.0
                };
                if chewing && self.crumbs.len() < 10 && rng.f32() < 9.0 * dt {
                    let from = Vec2::new(
                        s.foot.x + (rng.f32() - 0.5) * 40.0 * sc,
                        screen.top as f32 + 4.0 * sc,
                    );
                    let vel = Vec2::new((rng.f32() - 0.5) * 70.0, -60.0 - 60.0 * rng.f32());
                    self.crumbs.push((from, vel * sc));
                }
                if run.t / 3_600 > self.munched as u32 {
                    let text = lines::LUNCH_MUNCH[self.munched % lines::LUNCH_MUNCH.len()];
                    self.munched += 1;
                    run.say(text, 2_000, cues);
                }
                run.t >= LUNCH_MS
            }
            Beat::LunchFold => {
                if run.fresh {
                    self.crumbs.clear();
                    self.wobble = 0.0;
                    run.look = Some(AnimState::Curious);
                    let text = if self.peeked {
                        lines::LUNCH_PEEKED
                    } else {
                        lines::LUNCH_POLITE
                    };
                    run.say(text, 2_800, cues);
                }
                self.panels = 3.0 * (1.0 - ramp(run.t, 1_200));
                if run.t < 1_200 {
                    return false;
                }
                self.base = None;
                run.carried = Some(CarriedItem::PrivacyScreen);
                run.look = None;
                true
            }
            _ => true,
        }
    }
}

impl Clock {
    fn play(&mut self, beat: Beat, run: &mut Run, s: &Senses, cues: &mut Vec<Cue>) -> bool {
        let sc = s.s();
        self.text = base_six_clock(s.now_ms, s.utc_offset_min);
        match beat {
            Beat::ClockStick => {
                if run.fresh {
                    let m = s.monitor;
                    let bar = (m.bounds.bottom - m.work.bottom) as f32;
                    let half = CLOCK_H_1X as f32 * sc / 2.0;
                    // Over the taskbar clock, or just above the floor when there is no bar.
                    let y = if bar >= half {
                        s.floor() + bar / 2.0
                    } else {
                        s.floor() - half - 2.0 * sc
                    };
                    let x = m.work.right as f32 - (CLOCK_W_1X as f32 / 2.0 + 3.0) * sc;
                    self.center = Vec2::new(x, y);
                    self.up = true;
                    run.carried = None;
                    run.look = Some(AnimState::Curious);
                }
                self.stuck = ease_in_out(ramp(run.t, 700));
                if run.t < 700 {
                    return false;
                }
                run.sound(Sound::Step, 0.7, cues);
                true
            }
            Beat::ClockShow => {
                if run.fresh {
                    run.look = Some(AnimState::Happy);
                    run.say(lines::CLOCK_FIXED, 3_000, cues);
                    run.sound(Sound::Happy, 0.8, cues);
                }
                if run.clicked {
                    return true;
                }
                run.t >= CLOCK_MS
            }
            Beat::ClockPeel => {
                if run.fresh {
                    run.look = Some(AnimState::Thinking);
                    run.say(lines::CLOCK_PEEL, 3_000, cues);
                }
                if run.t < 1_100 {
                    return false;
                }
                let k = ease_in_out(ramp(run.t - 1_100, 700));
                self.stuck = 1.0 - k;
                if k < 1.0 {
                    return false;
                }
                self.up = false;
                run.carried = Some(CarriedItem::ClockPlate);
                run.look = None;
                true
            }
            _ => true,
        }
    }
}

impl Jam {
    /// Which limb hits on each sixteenth (9 = rest), and which steps get a chord.
    const GROOVE: [u8; 16] = [0, 9, 2, 1, 4, 9, 3, 9, 0, 2, 9, 1, 4, 3, 2, 1];
    const CHORDS: [(u32, Sound); 5] = [
        (16, Sound::Happy),
        (32, Sound::Curious),
        (48, Sound::Greeting),
        (64, Sound::Happy),
        (80, Sound::Excited),
    ];

    fn hit(&mut self, limb: usize, voice: u8) {
        let Some(at) = self.at else {
            return;
        };
        self.pads[limb] = 1.0;
        let x = at.x + limb as f32 * 17.0 * self.scale;
        if self.notes.len() < 14 {
            self.notes
                .push((Vec2::new(x, at.y - 16.0 * self.scale), 0, voice));
        }
    }

    fn glow_down(&mut self, dt_ms: u32) {
        let dt = dt_ms as f32 / 1000.0;
        for p in &mut self.pads {
            *p = (*p - 3.2 * dt).max(0.12);
        }
        for (i, n) in self.notes.iter_mut().enumerate() {
            n.1 += dt_ms;
            n.0.y -= 34.0 * self.scale * dt;
            n.0.x += (n.1 as f32 / 170.0 + i as f32).sin() * 12.0 * self.scale * dt;
        }
        self.notes.retain(|n| n.1 < NOTE_MS);
    }

    fn play(&mut self, beat: Beat, run: &mut Run, s: &Senses, cues: &mut Vec<Cue>) -> bool {
        self.glow_down(s.dt_ms);
        match beat {
            Beat::JamWarmUp => {
                if run.fresh {
                    self.scale = s.s();
                    self.at = Some(Vec2::new(s.foot.x - 34.0 * s.s(), s.floor()));
                    run.look = Some(AnimState::Greeting);
                }
                // The five pads light up one limb at a time.
                self.fade = ramp(run.t, 1_500);
                let lit = (run.t / 300).min(5) as usize;
                while (self.step as usize) < lit {
                    let limb = self.step as usize;
                    self.hit(limb, limb as u8);
                    self.step += 1;
                    run.sound(Sound::Step, 0.6, cues);
                }
                if run.t < 1_900 {
                    return false;
                }
                self.step = 0;
                true
            }
            Beat::JamPlay => {
                run.look = Some(if (self.step / 16).is_multiple_of(2) {
                    AnimState::Happy
                } else {
                    AnimState::Excited
                });
                while self.step < JAM_STEPS && run.t >= self.step * JAM_STEP_MS {
                    let limb = Self::GROOVE[(self.step % 16) as usize];
                    if limb < 5 {
                        self.hit(usize::from(limb), limb);
                        let accent = if self.step.is_multiple_of(4) {
                            0.8
                        } else {
                            0.5
                        };
                        run.sound(Sound::Step, accent, cues);
                    }
                    if let Some((_, chord)) = Self::CHORDS.iter().find(|c| c.0 == self.step) {
                        run.sound(*chord, 0.75, cues);
                    }
                    self.step += 1;
                }
                // Clicks come back in harmony.
                for &k in &run.knocks {
                    self.echo.push_back((run.t + ECHO_MS, k));
                }
                if run.clicked {
                    self.echo.push_back((run.t + ECHO_MS, s.foot));
                }
                while self.echo.front().is_some_and(|e| e.0 <= run.t) {
                    let at = self.echo.pop_front().map_or(s.foot, |e| e.1);
                    self.echoes += 1;
                    let limb = (self.echoes as usize * 2) % 5;
                    self.hit(limb, 5);
                    self.hit((limb + 2) % 5, 6);
                    if self.notes.len() < 18 {
                        // The chord floats up from where the human clicked.
                        for (dx, voice) in [(-5.0, 5), (6.0, 6)] {
                            let up = Vec2::new(dx, -10.0 - dx.abs()) * self.scale;
                            self.notes.push((at + up, 0, voice));
                        }
                    }
                    let chord =
                        [Sound::Happy, Sound::Curious, Sound::Greeting][self.echoes as usize % 3];
                    run.sound(Sound::Step, 0.9, cues);
                    run.sound(chord, 0.7, cues);
                    match self.echoes {
                        1 => run.say(lines::JAM_ECHO, 2_400, cues),
                        4 => run.say(lines::JAM_BAND, 2_600, cues),
                        _ => {}
                    }
                }
                self.step >= JAM_STEPS && self.echo.is_empty()
            }
            Beat::JamFade => {
                self.fade = 1.0 - ramp(run.t, 900);
                if run.t < 900 {
                    return false;
                }
                self.notes.clear();
                true
            }
            _ => true,
        }
    }
}

impl Sonar {
    fn play(&mut self, beat: Beat, run: &mut Run, s: &Senses, cues: &mut Vec<Cue>) -> bool {
        let grow = RING_SPEED_1X * self.scale * s.dt_ms as f32 / 1000.0;
        for r in &mut self.rings {
            *r += grow;
        }
        let front = self.rings.iter().copied().fold(0.0, f32::max);
        for t in &mut self.targets {
            if t.2 > 0 || front >= t.0.distance(self.center) {
                t.2 += s.dt_ms.max(1);
            }
        }
        match beat {
            Beat::SonarPing => {
                if run.fresh {
                    self.scale = s.s();
                    self.fade = 1.0;
                    self.center = s.foot - Vec2::new(0.0, 46.0 * s.s());
                    self.targets = self.echoes(s);
                }
                if self.pinged < PINGS && run.t >= self.pinged * PING_MS {
                    self.pinged += 1;
                    self.rings.push(4.0 * self.scale);
                    // A trailing pair makes the wavefront read as concentric.
                    self.rings.push(-9.0 * self.scale);
                    self.rings.push(-18.0 * self.scale);
                    run.look = Some(AnimState::Curious);
                    run.sound(Sound::Curious, 0.45 + 0.1 * self.pinged as f32, cues);
                    if self.pinged == PINGS {
                        run.say(lines::SONAR_HEART, 2_600, cues);
                    }
                }
                let reach = RING_REACH_1X * self.scale;
                self.rings.retain(|&r| r < reach);
                run.t >= PINGS * PING_MS + 900
            }
            Beat::SonarFade => {
                self.fade = 1.0 - ramp(run.t, 1_200);
                run.t >= 1_200
            }
            _ => true,
        }
    }

    /// Where the echoes come from: the human's cursor, the ship (or the middle of the
    /// screen), and a heartbeat next to the human.
    fn echoes(&self, s: &Senses) -> Vec<(Vec2, &'static str, u32)> {
        let sc = s.s();
        let work = s.monitor.work;
        let keep = |p: Vec2| {
            // Near enough for a ring to reach, and fully on screen.
            let d = p - self.center;
            let max = 190.0 * sc;
            let p = if d.length() > max {
                self.center + d.normalized() * max
            } else {
                p
            };
            let half = 56.0 * sc;
            let (lo, hi) = (work.left as f32 + half, work.right as f32 - half);
            // His speech bubble takes the space right above him.
            let aside = 122.0 * sc;
            let mut x = p.x;
            if p.y < self.center.y && (x - self.center.x).abs() < aside {
                let right = x >= self.center.x;
                let right = if right {
                    self.center.x + aside <= hi
                } else {
                    self.center.x - aside < lo
                };
                x = self.center.x + if right { aside } else { -aside };
            }
            Vec2::new(
                crate::body::physics::clamp_or_mid(x, lo, hi),
                p.y.clamp(work.top as f32 + 10.0 * sc, work.bottom as f32 - 12.0 * sc),
            )
        };
        let mid = (work.left + work.right) as f32 / 2.0;
        let side = if s.foot.x < mid { 1.0 } else { -1.0 };
        let human = keep(
            s.cursor
                .unwrap_or(self.center + Vec2::new(side * 120.0, -70.0) * sc),
        );
        let rectangle = keep(
            s.ship
                .map_or(self.center + Vec2::new(-side * 110.0, -95.0) * sc, |r| {
                    r.center()
                }),
        );
        let rectangle = if (rectangle.y - human.y).abs() < 28.0 * sc
            && (rectangle.x - human.x).abs() < 110.0 * sc
        {
            // Labels never sit on top of each other.
            keep(human + Vec2::new(0.0, -34.0 * sc))
        } else {
            rectangle
        };
        let [warm, loud, heart] = lines::SONAR_LABELS;
        vec![
            (human, warm, 0),
            (rectangle, loud, 0),
            (human + Vec2::new(0.0, 12.0 * sc), heart, 0),
        ]
    }
}

impl Fishing {
    const CATCHES: [Catch; 3] = [Catch::Wrench, Catch::LostPixel, Catch::Astrophage];

    /// The rod's tip and the hook.
    fn line(&self, s: &Senses) -> (Vec2, Vec2) {
        let sc = s.s();
        let full = Vec2::new(s.foot.x + self.side * 36.0 * sc, s.foot.y - 40.0 * sc);
        let grip = s.foot + Vec2::new(10.0 * self.side, -32.0) * sc;
        let tip = match self.hole {
            Some(h) if !self.aboard => Vec2::new(h.pos.x as f32, full.y),
            _ => full,
        };
        let tip = grip.lerp(tip, self.reach);
        let deep = if self.aboard {
            s.floor() - 18.0 * sc
        } else {
            s.floor() + 34.0 * sc
        };
        let top = tip.y + 10.0 * sc;
        let sway = (self.sway_ms as f32 / 620.0).sin() * 3.0 * sc * self.down;
        let hook = Vec2::new(tip.x + sway, top + (deep - top).max(0.0) * self.down);
        (tip, hook)
    }

    fn play(
        &mut self,
        beat: Beat,
        run: &mut Run,
        s: &Senses,
        rng: &mut Rng,
        cues: &mut Vec<Cue>,
    ) -> bool {
        self.sway_ms += s.dt_ms;
        let sc = s.s();
        match beat {
            Beat::FishCast => self.cast(run, s, cues),
            Beat::FishWait => {
                if run.fresh {
                    self.cursor_ms = 0;
                    self.down = 1.0;
                    self.bite_ms = 4_500 + rng.u32(..4_000);
                    run.look = Some(AnimState::Curious);
                }
                let (_, hook) = self.line(s);
                // In hatch mode the hook is out of sight, so the hole is the bait.
                let bait = if self.aboard {
                    hook
                } else {
                    Vec2::new(hook.x, s.floor() - 4.0 * sc)
                };
                if s.cursor.is_some_and(|c| c.distance(bait) <= 22.0 * sc) {
                    self.cursor_ms += s.dt_ms;
                } else {
                    self.cursor_ms = 0;
                }
                let you = self.cursor_ms >= CURSOR_HOOK_MS;
                if !(you || run.clicked || run.t >= self.bite_ms) {
                    return false;
                }
                let left: Vec<Catch> = Self::CATCHES
                    .into_iter()
                    .filter(|c| !self.seen.contains(c))
                    .collect();
                let catch = if you || left.is_empty() {
                    Catch::Cursor
                } else {
                    left[rng.usize(..left.len())]
                };
                self.seen.push(catch);
                self.caught = Some(catch);
                run.say(lines::FISH_BITE, 1_600, cues);
                run.sound(Sound::Excited, 0.8, cues);
                true
            }
            Beat::FishReel => {
                // A tug, then up it comes, hand over hand over hand.
                let tug = 0.05 * (run.t as f32 / 45.0).sin() * (1.0 - ramp(run.t, 400));
                let k = ease_in_out(ramp(run.t.saturating_sub(300), REEL_MS));
                self.down = (1.0 - k + tug).clamp(0.0, 1.0);
                run.look = Some(AnimState::Excited);
                if run.t < 300 + REEL_MS {
                    return false;
                }
                self.down = 0.0;
                let shown = run.t - 300 - REEL_MS;
                if shown < s.dt_ms.max(1)
                    && let Some(c) = self.caught
                {
                    run.say(lines::catch(c), 3_000, cues);
                    run.sound(Sound::Happy, 0.9, cues);
                }
                if shown < 2_800 {
                    run.look = Some(AnimState::Happy);
                    return false;
                }
                self.catches += 1;
                // Astrophage and friends go back in; the line goes down again.
                let last = self.catches >= 2;
                let k = ease_in_out(ramp(shown - 2_800, CAST_MS / 2));
                if last {
                    self.caught = None;
                    return true;
                }
                self.down = k;
                if k < 1.0 {
                    return false;
                }
                self.caught = None;
                true
            }
            Beat::FishCoil => {
                if run.fresh {
                    run.look = Some(AnimState::Curious);
                }
                self.down = 0.0;
                self.reach = 1.0 - ease_in(ramp(run.t, 500));
                if let Some(h) = &mut self.hole {
                    // Keep the lid in `run.hatch`, so it is shut like any other.
                    h.open = 1.0 - ease_in(ramp(run.t.saturating_sub(300), 400));
                    h.seam = 1.0 - ramp(run.t.saturating_sub(700), 200);
                    run.hatch = Some(*h);
                }
                // Rod in, chain coiled in his claw; then the lid shuts behind it.
                if run.t >= 500 {
                    self.cast = false;
                    run.carried = Some(CarriedItem::ChainCoil);
                    let grip = s.foot + Vec2::new(10.0 * self.side, -32.0) * sc;
                    let claw = run.claw(s.foot, s.mode, s.dir, sc);
                    let k = ease_in_out(ramp(run.t - 500, 350));
                    run.carried_at = Some(grip.lerp(claw, k));
                }
                if run.t < 900 {
                    return false;
                }
                run.carried_at = None;
                self.hole = None;
                run.hatch = None;
                run.look = None;
                true
            }
            _ => true,
        }
    }

    /// Find the spot, put the rod out and let the chain down. Over the hull's end when
    /// aboard, else into a floor hatch.
    fn cast(&mut self, run: &mut Run, s: &Senses, cues: &mut Vec<Cue>) -> bool {
        let sc = s.s();
        if run.fresh {
            self.aboard = run.source == Source::Ship && s.on_ship;
            self.bite_ms = 0;
            if let Some((l, r, _)) = s.roof().filter(|_| self.aboard) {
                // The end with more desktop beside it.
                let work = s.monitor.work;
                let right = work.right as f32 - r >= l - work.left as f32;
                self.side = if right { 1.0 } else { -1.0 };
                let x = if right { r } else { l };
                cues.push(Cue::Body(BodyCommand::WalkTo {
                    x: x.round() as i32,
                }));
                run.look = None;
            } else {
                self.aboard = false;
                self.side = if s.dir.faces_right() { 1.0 } else { -1.0 };
                let room = s.clamp_x(s.foot.x + self.side * 60.0 * sc, 0.0);
                if (room - s.foot.x).abs() < 50.0 * sc {
                    self.side = -self.side;
                }
            }
            return false;
        }
        if !self.cast {
            // Wait for him to reach the end of the hull (or open the fishing hole).
            let ready = if self.aboard {
                s.happened(|e| *e == crate::body::BodyEvent::Arrived)
                    || (run.t > 400 && s.mode == AnimState::Idle)
                    || run.t > 20_000
            } else {
                let h = run.hatch.get_or_insert_with(|| HatchState {
                    pos: Vec2::new(s.foot.x + self.side * 52.0 * sc, s.floor()).round(),
                    half_w: super::TOOL_HATCH_HALF_1X,
                    ..HatchState::default()
                });
                h.seam = ramp(run.t, 260);
                h.open = ease_out(ramp(run.t.saturating_sub(260), 420));
                h.open >= 1.0
            };
            if ready {
                self.cast = true;
                self.reach = 0.05;
                self.bite_ms = run.t;
                self.hole = run.hatch;
                run.carried = None;
                run.look = Some(AnimState::Greeting);
                run.say(lines::FISH_CAST, 2_000, cues);
                run.sound(Sound::Curious, 0.6, cues);
            }
            return false;
        }
        // `bite_ms` doubles as the moment the rod went out.
        let t = run.t - self.bite_ms.min(run.t);
        self.reach = ease_out(ramp(t, 400)).max(0.05);
        self.down = ease_in_out(ramp(t.saturating_sub(400), CAST_MS));
        t >= 400 + CAST_MS
    }
}

impl HullWalk {
    /// Where his feet float so that his claw is on bolt `i` (ship-relative).
    fn station(&self, i: usize, ship: IRect, s: &Senses) -> Vec2 {
        let o = ship.top_left().as_vec2();
        let sc = s.s();
        let foot = bolt_at(ship, BOLTS[i]) - Vec2::new(18.0, -14.0) * sc;
        let b = s.monitor.bounds;
        let x = crate::body::physics::clamp_or_mid(
            foot.x,
            b.left as f32 + 30.0 * sc,
            b.right as f32 - 30.0 * sc,
        );
        let y = foot.y.clamp(b.top as f32 + 66.0 * sc, s.floor());
        Vec2::new(x, y) - o
    }

    fn play(
        &mut self,
        beat: Beat,
        run: &mut Run,
        s: &Senses,
        rng: &mut Rng,
        cues: &mut Vec<Cue>,
    ) -> bool {
        let Some(ship) = s.ship else {
            return true;
        };
        let o = ship.top_left().as_vec2();
        let sc = s.s();
        let dt = s.dt_ms as f32 / 1000.0;
        for (p, v, heat) in &mut self.sparks {
            *p += *v * dt;
            *v *= (1.0 - 1.5 * dt).max(0.0);
            *heat -= 1.7 * dt;
        }
        self.sparks.retain(|sp| sp.2 > 0.0);
        self.ms += s.dt_ms;
        match beat {
            Beat::HullClip => {
                if run.fresh {
                    self.anchor = s.foot + Vec2::new(-26.0 * sc, 0.0) - o;
                    self.at = s.foot - o;
                    self.from = self.at;
                    run.look = Some(AnimState::Curious);
                }
                // The kit comes apart: wrench in the claw, tether on the hull.
                self.clipped = ease_out(ramp(run.t, 600)).max(0.02);
                run.carried = Some(CarriedItem::Wrench);
                if run.t < 900 {
                    return false;
                }
                run.sound(Sound::Step, 0.8, cues);
                run.look = None;
                self.out = true;
                self.ms = 0;
                true
            }
            Beat::HullWork => {
                if run.clicked && self.spin_ms == 0 {
                    self.spin_ms = SPIN_MS;
                    run.say(lines::HULL_SPIN, 1_600, cues);
                    run.sound(Sound::Excited, 0.9, cues);
                }
                run.facing = None;
                if self.spin_ms > 0 {
                    // Round and round: the four facings in turn.
                    self.spin_ms = self.spin_ms.saturating_sub(s.dt_ms);
                    run.facing = Some(Direction::ALL[(self.spin_ms / 90) as usize % 4]);
                    run.look = Some(AnimState::Idle);
                    self.ms = self.ms.saturating_sub(s.dt_ms);
                } else {
                    run.look = None;
                }
                let Some(i) = (self.next < BOLTS.len()).then_some(self.next) else {
                    return true;
                };
                let goal = self.station(i, ship, s);
                let k = ease_in_out(ramp(self.ms, DRIFT_MS));
                // Drift outwards a little on the way, away from the middle of the hull.
                let mid = Vec2::new(ship.width() as f32, ship.height() as f32) * 0.5;
                let out = (self.from.lerp(goal, 0.5) - mid).normalized();
                let bulge = 4.0 * k * (1.0 - k) * 14.0 * sc;
                let bob = Vec2::new(
                    (run.t as f32 / 700.0).sin() * 2.0,
                    (run.t as f32 / 520.0).cos() * 2.5,
                ) * sc;
                self.at = self.from.lerp(goal, k) + out * bulge;
                let foot = o + self.at + bob * ramp(run.t, 600);
                cues.push(pose(foot, AnimState::Fall, Direction::SE));
                if self.ms < DRIFT_MS {
                    return false;
                }
                let work = ramp(self.ms - DRIFT_MS, TIGHTEN_MS);
                let before = self.tight[i];
                self.tight[i] = work;
                if (before * 4.0).floor() < (work * 4.0).floor() {
                    run.sound(Sound::Step, 0.7, cues);
                    let at = bolt_at(ship, BOLTS[i]) - o;
                    for _ in 0..5 {
                        let a = rng.f32() * TAU;
                        let v = Vec2::new(a.cos(), a.sin()) * ((30.0 + 50.0 * rng.f32()) * sc);
                        self.sparks.push((at, v, 1.0));
                    }
                }
                if work >= 1.0 {
                    run.say(lines::HULL_BOLTS[i], 1_900, cues);
                    self.from = self.at;
                    self.next += 1;
                    self.ms = 0;
                }
                false
            }
            Beat::HullReturn => {
                if run.fresh {
                    self.from = s.foot - o;
                    run.say(lines::HULL_DONE, 3_000, cues);
                    run.sound(Sound::Happy, 0.9, cues);
                    run.facing = None;
                    run.look = None;
                }
                // The tether reels him in over the edge, then down onto the roof.
                let home = self.anchor + Vec2::new(26.0 * sc, 0.0);
                let k = ease_in_out(ramp(run.t, 1_700));
                let over = Vec2::new(0.0, -30.0 * sc) * (4.0 * k * (1.0 - k));
                let foot = o + self.from.lerp(home, k) + over;
                cues.push(pose(foot, AnimState::Fall, Direction::SE));
                if run.t < 1_700 {
                    return false;
                }
                self.out = false;
                cues.push(pose(o + home, AnimState::Idle, Direction::SE));
                cues.push(Cue::Body(BodyCommand::EndPose));
                run.sound(Sound::Step, 0.8, cues);
                true
            }
            Beat::HullUnclip => {
                if run.fresh {
                    run.look = Some(AnimState::Curious);
                }
                self.clipped = 1.0 - ease_in(ramp(run.t, 600));
                if run.t < 600 {
                    return false;
                }
                self.clipped = 0.0;
                run.carried = Some(CarriedItem::TetherKit);
                run.look = None;
                true
            }
            _ => true,
        }
    }
}

impl Valet {
    /// Wand angles for the current signal, waving.
    fn angles(&self) -> (f32, f32) {
        let wave = (self.wave_ms as f32 / 130.0).sin();
        match self.signal {
            // Both wands sweep the way the ship should go.
            ValetSignal::Left => (-1.2 + 0.45 * wave, -0.9 + 0.45 * wave),
            ValetSignal::Right => (0.9 + 0.45 * wave, 1.2 + 0.45 * wave),
            // Crossed over his head.
            ValetSignal::Stop => (0.62 + 0.05 * wave, -0.62 - 0.05 * wave),
        }
    }

    fn play(&mut self, beat: Beat, run: &mut Run, s: &Senses, cues: &mut Vec<Cue>) -> bool {
        self.wave_ms += s.dt_ms;
        // Minimized while he packs up: what he holds is still his to stow.
        let Some(ship) = s.ship.or(self.hull) else {
            return true;
        };
        let work = s.monitor.work;
        match beat {
            Beat::ValetLight => {
                if run.fresh {
                    self.hull = Some(ship);
                    run.look = Some(AnimState::Excited);
                    self.signal = ValetSignal::Stop;
                }
                run.carried = None;
                self.glow = ramp(run.t, 500).max(0.05);
                run.t >= 700
            }
            Beat::ValetSignal => {
                run.look = Some(AnimState::Excited);
                self.ms += s.dt_ms;
                if let Some(seen) = self.hull
                    && seen != ship
                {
                    // It moves again: wave it along and start over.
                    self.signal = if ship.left < seen.left {
                        ValetSignal::Left
                    } else {
                        ValetSignal::Right
                    };
                    self.hull = Some(ship);
                    self.shown = 1;
                    self.ms = 0;
                    self.call(run, cues);
                } else if run.fresh || self.ms >= SIGNAL_MS {
                    self.ms = 0;
                    let in_lane = sim::lane_is_right(ship, work);
                    self.signal = match self.shown {
                        0 if in_lane => ValetSignal::Right,
                        0 => ValetSignal::Left,
                        1 if in_lane => ValetSignal::Left,
                        1 => ValetSignal::Right,
                        2 => ValetSignal::Stop,
                        _ => return true,
                    };
                    self.shown += 1;
                    self.call(run, cues);
                }
                false
            }
            Beat::ValetMeasure => {
                if run.fresh {
                    run.say(lines::VALET_MEASURE, 1_800, cues);
                    run.look = Some(AnimState::Curious);
                    self.tape = 0.0;
                    self.precision = None;
                }
                // Wands down while he measures.
                self.glow = 1.0 - ramp(run.t, 300);
                self.hull = Some(ship);
                self.tape = ease_out(ramp(run.t.saturating_sub(300), TAPE_MS));
                if self.precision.is_none() && run.t >= 300 + TAPE_MS + 400 {
                    let px = sim::landing_precision(ship, work);
                    self.precision = Some(px);
                    run.say(lines::landing(px), 3_800, cues);
                    run.look = Some(AnimState::Excited);
                    run.sound(Sound::Excited, 0.9, cues);
                }
                run.t >= 300 + TAPE_MS + 400 + 3_000
            }
            Beat::ValetStow => {
                run.look = Some(AnimState::Curious);
                self.tape = 1.0 - ease_in(ramp(run.t, 450));
                if run.t < 450 {
                    return false;
                }
                self.tape = 0.0;
                self.glow = 0.0;
                run.carried = Some(CarriedItem::ValetKit);
                run.look = None;
                run.sound(Sound::Step, 0.6, cues);
                true
            }
            _ => true,
        }
    }

    fn call(&mut self, run: &Run, cues: &mut Vec<Cue>) {
        if self.said == Some(self.signal) {
            return;
        }
        self.said = Some(self.signal);
        let text = match self.signal {
            ValetSignal::Left => lines::VALET_LEFT,
            ValetSignal::Right => lines::VALET_RIGHT,
            ValetSignal::Stop => lines::VALET_STOP,
        };
        run.say(text, 1_700, cues);
        run.sound(Sound::Curious, 0.6, cues);
    }
}

impl Watch {
    fn play(
        &mut self,
        beat: Beat,
        run: &mut Run,
        s: &Senses,
        rng: &mut Rng,
        cues: &mut Vec<Cue>,
    ) -> bool {
        let sc = s.s();
        match beat {
            Beat::WatchSpot => {
                let x = s.cursor.map_or(s.foot.x, |c| c.x);
                self.side = if s.foot.x <= x { 1.0 } else { -1.0 };
                run.mark = s.clamp_x(x - self.side * 46.0 * sc, 34.0 * sc);
                true
            }
            Beat::WatchSetUp => {
                if run.fresh {
                    self.spot = Some(Vec2::new(s.foot.x, s.floor()));
                    run.look = Some(AnimState::Curious);
                }
                run.carried = None;
                self.spread = ease_out(ramp(run.t, 700)).max(0.02);
                self.glow = ramp(run.t.saturating_sub(800), 600);
                if run.t < 1_500 {
                    return false;
                }
                run.say(lines::WATCH_SETTLED, 3_000, cues);
                run.look = None;
                true
            }
            Beat::WatchKeep => self.keep(run, s, rng, cues),
            Beat::WatchPack => {
                if run.fresh {
                    run.look = Some(AnimState::Curious);
                    self.motes.clear();
                }
                self.glow = 1.0 - ramp(run.t, 350);
                self.spread = 1.0 - ease_in(ramp(run.t.saturating_sub(350), 600));
                if run.t < 950 {
                    return false;
                }
                self.spot = None;
                run.carried = Some(CarriedItem::Lantern);
                run.look = None;
                true
            }
            _ => true,
        }
    }

    fn keep(&mut self, run: &mut Run, s: &Senses, rng: &mut Rng, cues: &mut Vec<Cue>) -> bool {
        let sc = s.s();
        let dt = s.dt_ms as f32 / 1000.0;
        self.kept_ms = self.kept_ms.saturating_add(s.dt_ms);
        let Some(spot) = self.spot else {
            return true;
        };
        if run.fresh {
            self.next_mote_ms = 3_000 + rng.u32(..3_000);
        }
        if let Some(ms) = &mut self.awake_ms {
            *ms += s.dt_ms;
            self.motes.retain(|m| m.heat > 0.05);
            for m in &mut self.motes {
                m.heat -= 1.5 * dt;
            }
            return *ms >= 4_200;
        }
        // The human is back: the cursor moved (or they tapped Rocky).
        match (self.rest, s.cursor) {
            (None, Some(c)) if s.cursor_still_ms >= 2_500 => self.rest = Some(c),
            _ => {}
        }
        let moved = match (self.rest, s.cursor) {
            (Some(rest), Some(c)) => rest.distance(c) > WAKE_PX,
            _ => false,
        };
        let nobody = self.rest.is_none() && self.kept_ms >= WATCH_UNARMED_MS;
        if moved || run.clicked || nobody {
            self.awake_ms = Some(0);
            run.look = Some(AnimState::Happy);
            run.say(
                lines::watch_report(self.shooed, self.kept_ms / 1000),
                6_000,
                cues,
            );
            run.sound(Sound::Happy, 0.8, cues);
            return false;
        }
        // Sparks drift in from the dark; the lantern's circle is off limits.
        self.next_mote_ms = self.next_mote_ms.saturating_sub(s.dt_ms);
        if self.next_mote_ms == 0 {
            // The longer the night, the rarer the visitors.
            let calm = 6_000 + (self.kept_ms / 20).min(60_000);
            self.next_mote_ms = calm + rng.u32(..6_000);
            let side = if rng.bool() { 1.0 } else { -1.0 };
            let from = Vec2::new(side * 130.0, -50.0 - 40.0 * rng.f32()) * sc;
            let aim = Vec2::new(0.0, -26.0 * sc) - from;
            self.motes.push(Mote {
                pos: spot + from,
                vel: aim.normalized() * (26.0 * sc),
                heat: 0.1,
                shooed: false,
            });
        }
        self.shoo_ms = self.shoo_ms.saturating_sub(s.dt_ms);
        for m in &mut self.motes {
            m.pos += m.vel * dt;
            m.pos.y += (self.kept_ms as f32 / 310.0).sin() * 5.0 * sc * dt;
            if m.shooed {
                m.heat -= 0.7 * dt;
            } else {
                m.heat = (m.heat + 0.8 * dt).min(1.0);
                if m.pos.distance(spot - Vec2::new(0.0, 30.0 * sc)) < 62.0 * sc {
                    m.shooed = true;
                    let away = (m.pos - spot).normalized();
                    m.vel = Vec2::new(away.x * 95.0, -55.0) * sc;
                    self.shoo_ms = 1_300;
                    let n = self.shooed as usize;
                    self.shooed += 1;
                    // Whisper the first few; after that he works in silence.
                    if n < lines::WATCH_SHOO.len() {
                        run.say(lines::WATCH_SHOO[n], 1_800, cues);
                    }
                }
            }
        }
        self.motes.retain(|m| m.heat > 0.0);
        run.look = (self.shoo_ms > 0).then_some(AnimState::Greeting);
        false
    }
}
