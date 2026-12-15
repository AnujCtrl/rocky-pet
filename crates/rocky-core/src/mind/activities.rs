//! Rocky's activities: twelve little shows he puts on by himself, and the choreography that
//! keeps them believable.
//!
//! # The golden rule: no magic
//! Nothing appears out of thin air and nothing vanishes into it. Every activity runs the
//! same lifecycle ([`ActivityPhase`]):
//!
//! 1. **Fetching**: he goes and gets the thing. With *Blip-A* open he climbs a ladder to the
//!    hull, opens the cargo bay, lifts the item out and climbs back down. With the ship
//!    minimized he walks to a clear spot, opens a Xenonite floor hatch in the taskbar, takes
//!    the item out and shuts the lid. From then on he carries it
//!    ([`ActivityScene::carried_item`]).
//! 2. **Setup**: he unfolds, places, lights or clips it, piece by piece.
//! 3. **Performing**: the show, reacting to clicks, knocks and the cursor.
//! 4. **PackingUp**: everything is folded, reeled in or swept up, carried back where it came
//!    from, and the lid shut.
//!
//! Interrupted (a click, a drag, the settings window, a menu command), Rocky is free at
//! once and the props do a brisk stow of their own ([`BRISK_STOW_MS`]): a hatch opens under
//! them, they fold into it and the lid shuts. Only hiding Rocky, a fullscreen app and
//! quitting take the scene away instantly.
//!
//! # Who does what
//! * [`Director`] runs the choreography. It is pure: it gets [`Senses`] once per tick and
//!   answers with [`Cue`]s, and it knows neither `Pet` nor the shell.
//! * `Pet` decides when an activity may start, applies the cues and publishes
//!   [`ActivityScene`] with `Output::ShowActivity` / `Output::HideActivity`, on change only.
//! * `gfx::activity_view::render_activity` draws a scene. The shell shows that image in one
//!   click-through window **directly above Rocky's window** (the privacy screen and the
//!   hatch have to cover him) and below the speech bubble, and draws Rocky himself only
//!   above [`ActivityScene::rocky_clip_y`] while it is set.
//!
//! # Manners
//! * While the human focuses nothing starts except the quiet placing of a domino: no
//!   bubbles, no sounds. Break time is when the line falls.
//! * Nobody is ever scolded for not watching: every activity also works with no one there.

mod acts;
mod director;
pub mod lines;
pub mod sim;

use serde::{Deserialize, Serialize};

use crate::geom::IVec2;

pub use acts::MIMIC_DELAY_MS;
pub use director::{
    ACTIVITY_GAP_MS, Cue, DOMINO_EVERY_MS, Director, FIRST_DOMINO_MS, Interrupted, Senses,
};
pub use sim::{PINS, base_six_clock, base6, is_late_night, landing_precision};

/// How long an interrupted activity takes to fold itself away.
pub const BRISK_STOW_MS: u32 = 860;
/// A full domino line.
pub const MAX_DOMINOES: usize = 10;
/// Half the width of the hatch he takes tools out of (1x px).
pub const TOOL_HATCH_HALF_1X: i32 = 17;
/// Half the width of the hatch he climbs through himself (1x px).
pub const CRAWL_HATCH_HALF_1X: i32 = 40;
/// Bottom-centre to top of the folded-out privacy screen, and its full width (1x px).
pub const SCREEN_H_1X: i32 = 62;
pub const SCREEN_W_1X: i32 = 90;
/// Radius of the Xenonite pressure ball (1x px).
pub const BALL_R_1X: i32 = 38;
/// Size of the base-6 clock plate (1x px).
pub const CLOCK_W_1X: i32 = 54;
pub const CLOCK_H_1X: i32 = 17;

/// Everything Rocky does for fun.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActivityKind {
    /// Climbs into the taskbar through a floor hatch and pops up wherever you knock.
    CrawlspaceInspection,
    /// One glowing domino every few focus minutes; the break tips the line into a bell.
    DominoLine,
    /// Mimics the cursor, then tosses it a tiny gift capsule.
    CursorFirstContact,
    /// Six pins, one Eridian, one geodesic pressure ball.
    PressureBallBowling,
    /// Lunch behind a Xenonite privacy screen. No peeking.
    PrivateLunch,
    /// Corrects the taskbar clock to base six for a moment.
    BaseSixClock,
    /// A five-limb claw-tap solo that harmonizes with your clicks.
    TaskbarJam,
    /// Maps the desktop by echolocation.
    SonarPing,
    /// Lowers a Xenonite chain from the ship's roof (or into a hatch) and reels things up.
    ShipFishing,
    /// Tightens five bolts outside *Blip-A* on a tether.
    TetheredHullWalk,
    /// Marshals the ship after you moved it, and grades the landing.
    ValetParking,
    /// Blanket, lantern, and a quiet watch beside the idle cursor.
    NightWatch,
}

impl ActivityKind {
    pub const ALL: [ActivityKind; 12] = [
        Self::CrawlspaceInspection,
        Self::DominoLine,
        Self::CursorFirstContact,
        Self::PressureBallBowling,
        Self::PrivateLunch,
        Self::BaseSixClock,
        Self::TaskbarJam,
        Self::SonarPing,
        Self::ShipFishing,
        Self::TetheredHullWalk,
        Self::ValetParking,
        Self::NightWatch,
    ];

    /// What he has to fetch first. `None` for the ones that need no prop: the crawlspace
    /// (the hatch itself is the point), the jam and the sonar (claws and carapace).
    pub const fn fetched_item(self) -> Option<CarriedItem> {
        match self {
            Self::CrawlspaceInspection | Self::TaskbarJam | Self::SonarPing => None,
            Self::DominoLine => Some(CarriedItem::DominoBox),
            Self::CursorFirstContact => Some(CarriedItem::GiftCapsule),
            Self::PressureBallBowling => Some(CarriedItem::BowlingKit),
            Self::PrivateLunch => Some(CarriedItem::PrivacyScreen),
            Self::BaseSixClock => Some(CarriedItem::ClockPlate),
            Self::ShipFishing => Some(CarriedItem::ChainCoil),
            Self::TetheredHullWalk => Some(CarriedItem::TetherKit),
            Self::ValetParking => Some(CarriedItem::ValetKit),
            Self::NightWatch => Some(CarriedItem::Lantern),
        }
    }

    /// Only possible while *Blip-A* is open and within reach.
    pub const fn needs_ship(self) -> bool {
        matches!(self, Self::TetheredHullWalk | Self::ValetParking)
    }
}

/// Where an activity is in its lifecycle (see the module docs).
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum ActivityPhase {
    #[default]
    Fetching,
    Setup,
    Performing,
    PackingUp,
}

/// Something in Rocky's claw. Each has an icon in `gfx::activity_view`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CarriedItem {
    Domino,
    DominoBox,
    Bell,
    GiftCapsule,
    EmptyCapsule,
    BowlingKit,
    FoldedBall,
    PrivacyScreen,
    ClockPlate,
    ChainCoil,
    TetherKit,
    ValetKit,
    Lantern,
    // Things he finds.
    Screw,
    Sock,
    Cookie,
    LostPixel,
    DustBunny,
    Wrench,
    Astrophage,
}

impl CarriedItem {
    pub const ALL: [CarriedItem; 20] = [
        Self::Domino,
        Self::DominoBox,
        Self::Bell,
        Self::GiftCapsule,
        Self::EmptyCapsule,
        Self::BowlingKit,
        Self::FoldedBall,
        Self::PrivacyScreen,
        Self::ClockPlate,
        Self::ChainCoil,
        Self::TetherKit,
        Self::ValetKit,
        Self::Lantern,
        Self::Screw,
        Self::Sock,
        Self::Cookie,
        Self::LostPixel,
        Self::DustBunny,
        Self::Wrench,
        Self::Astrophage,
    ];
}

/// Where a hatch is cut.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HatchSite {
    /// A Xenonite floor hatch in the taskbar.
    #[default]
    Taskbar,
    /// The cargo bay lid on *Blip-A*'s hull roof.
    Ship,
}

/// A hinged hatch lid.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct HatchState {
    /// The middle of the opening, on the floor line.
    pub pos: IVec2,
    /// Half the opening's width, 1x px. Wide hatches open in two leaves.
    pub half_w: i32,
    /// Lid angle: 0.0 shut ..= 1.0 wide open.
    pub open: f32,
    /// How much of the shut lid's glowing seam is drawn, 0.0 (no trace of a hatch) ..= 1.0.
    pub seam: f32,
    pub site: HatchSite,
}

/// One domino: the foot of its near edge, and its lean (0 = upright, pi/2 = flat) towards
/// the next one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Domino {
    /// Bottom centre while upright.
    pub pos: IVec2,
    pub tilt: f32,
}

/// The little Xenonite bell at the end of the line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Bell {
    /// Bottom centre of its stand.
    pub pos: IVec2,
    /// Swing angle in radians.
    pub swing: f32,
}

/// A bowling pin.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Pin {
    /// Its foot (bottom centre while upright).
    pub pos: IVec2,
    /// Lean in radians (0 = upright, clockwise positive).
    pub angle: f32,
    pub standing: bool,
}

/// One expanding echolocation ring.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SonarRing {
    /// Physical px.
    pub radius: i32,
    /// 0.0..=1.0.
    pub strength: f32,
}

/// What an echo came back from.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SonarLabel {
    /// Centre of the label.
    pub pos: IVec2,
    pub text: String,
    /// 0.0..=1.0.
    pub strength: f32,
}

/// What is on the fishing hook.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Catch {
    Wrench,
    LostPixel,
    Astrophage,
    /// You. (A drawn stand-in: the real cursor is never moved.)
    Cursor,
}

/// A loose or tightened hull bolt.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Bolt {
    pub pos: IVec2,
    /// How far it is screwed in: 0.0 loose ..= 1.0 tight.
    pub tight: f32,
}

/// A small glowing mote (a welding spark, or one drifting past the night watch).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Spark {
    pub pos: IVec2,
    /// Brightness 0.0..=1.0.
    pub heat: f32,
}

/// Which way the valet waves the ship.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ValetSignal {
    Left,
    Right,
    #[default]
    Stop,
}

/// A glowing parking wand: where he grips it and where it points (radians, 0 = up,
/// clockwise positive).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Wand {
    pub grip: IVec2,
    pub angle: f32,
}

/// A musical note floating up from the jam.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub pos: IVec2,
    /// 0.0 fresh ..= 1.0 gone.
    pub age: f32,
    /// Picks the glyph and its colour.
    pub voice: u8,
}

/// The things on stage. Positions are screen px; sizes follow Rocky's integer scale.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActivityProp {
    /// He is inside the taskbar: his lamp shines through it, and a second hatch opens where
    /// he pops up.
    Crawlspace {
        lamp: Option<IVec2>,
        peek: Option<HatchState>,
    },
    Dominoes {
        dominoes: Vec<Domino>,
        bell: Option<Bell>,
        /// The line falls to the right (else to the left).
        rightwards: bool,
    },
    GiftCapsule {
        /// Its centre.
        pos: IVec2,
        /// Radians, while it tumbles.
        spin: f32,
        /// 0.0 shut ..= 1.0 open.
        open: f32,
    },
    BowlingPins {
        pins: Vec<Pin>,
    },
    PressureBall {
        center: IVec2,
        /// How far it has rolled, radians.
        angle: f32,
        /// 0.0 folded flat ..= 1.0 inflated.
        inflate: f32,
    },
    PrivacyScreen {
        /// Bottom centre.
        base: IVec2,
        /// Panels folded out, 0.0..=3.0: the middle one first, then left, then right.
        panels: f32,
        /// Munching wobble, 1x px.
        wobble: f32,
        /// Crumbs flying over the top.
        crumbs: Vec<IVec2>,
    },
    BaseSixClock {
        /// Centre of the plate.
        center: IVec2,
        /// "HH:MMM" in base six.
        text: String,
        /// 0.0 flat on the taskbar ..= 1.0 peeled off.
        peel: f32,
    },
    Jam {
        /// Left-most pad's centre on the floor line, and the distance between pads (px).
        pads_at: IVec2,
        spacing: i32,
        /// How bright each of the five pads glows, 0.0..=1.0.
        pads: [f32; 5],
        notes: Vec<Note>,
    },
    Sonar {
        center: IVec2,
        rings: Vec<SonarRing>,
        labels: Vec<SonarLabel>,
    },
    FishingChain {
        /// Rod tip the chain hangs from, and Rocky's grip on the rod.
        tip: IVec2,
        grip: IVec2,
        hook: IVec2,
        caught: Option<Catch>,
        /// Fishing into a hatch: nothing below this line is visible.
        waterline: Option<i32>,
    },
    Tether {
        anchor: IVec2,
        end: IVec2,
        /// Sag at mid-span, px.
        slack: f32,
        bolts: Vec<Bolt>,
        sparks: Vec<Spark>,
    },
    ValetWands {
        left: Wand,
        right: Wand,
        /// 0.0 dark ..= 1.0 glowing.
        glow: f32,
        signal: ValetSignal,
    },
    TapeMeasure {
        /// The case on the floor and the tape's hooked end.
        from: IVec2,
        to: IVec2,
        label: String,
    },
    NightWatch {
        /// Bottom centres.
        blanket: IVec2,
        lantern: IVec2,
        /// 0.0 rolled up ..= 1.0 spread out.
        spread: f32,
        /// 0.0 unlit ..= 1.0.
        glow: f32,
        sparks: Vec<Spark>,
    },
}

/// Everything there is to draw for an activity right now.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ActivityScene {
    pub kind: ActivityKind,
    pub phase: ActivityPhase,
    pub carried_item: Option<CarriedItem>,
    /// Centre of the carried item, at Rocky's claw (or on its way between claw and hatch).
    pub carried_at: IVec2,
    pub hatch: Option<HatchState>,
    /// Back to front. Dominoes standing around during another activity are in here too.
    pub props: Vec<ActivityProp>,
    /// While `Some`, Rocky is climbing through a floor hatch: draw his sprite only above
    /// this screen row (`gfx::activity_view::clip_below` does it).
    pub rocky_clip_y: Option<i32>,
    /// A brisk stow: 0.0 as they stood ..= 1.0 folded into `hatch`. Applies to the props of
    /// `kind` itself, not to dominoes standing around during another activity.
    pub stow: f32,
}

impl ActivityScene {
    pub fn new(kind: ActivityKind, phase: ActivityPhase) -> Self {
        Self {
            kind,
            phase,
            carried_item: None,
            carried_at: IVec2::ZERO,
            hatch: None,
            props: Vec::new(),
            rocky_clip_y: None,
            stow: 0.0,
        }
    }

    /// The hatch he pops out of during a crawlspace inspection, if one is cut.
    pub fn peek_hatch(&self) -> Option<HatchState> {
        self.props.iter().find_map(|p| match p {
            ActivityProp::Crawlspace { peek, .. } => *peek,
            _ => None,
        })
    }
}
