//! `Pet`: the facade the shell talks to. **Owned by W2** (composes `body::Body` from W1
//! with `mind::*` and maps everything onto [`Output`]s).
//!
//! `Pet::handle` is the whole app minus the OS: it feeds `Tick`s to the body, the
//! [`Brain`], the [`CompanionManager`] and the [`FriendshipBond`], turns user and OS events
//! into behaviour, and answers with the protocol of [`crate::io`] (exactly one
//! `MoveAndRender` per `Tick`; startup state on the first `Tick`, changes after that).
//!
//! # Body seam
//! `Pet` drives its body through the [`PetBody`] trait, implemented by W1's [`Body`]. The
//! default type parameter keeps the shell's spelling unchanged (`Pet::new(...)`,
//! `struct App { pet: Pet }` mean `Pet<Body>`), while tests drive the exact same logic with
//! [`ScriptedBody`] via [`Pet::with_body`].
//!
//! # Timer rate
//! `SetTimerHz` asks for [`AWAKE_HZ`] while Rocky is awake and [`LOW_POWER_HZ`] while he
//! is hidden, behind a fullscreen app, paused or asleep. The low rate is 5 Hz, not 1 Hz:
//! the shell clamps `dt_ms` to 250 ms, so at 1 Hz every tick would lose 750 ms and a
//! Pomodoro running behind a hidden Rocky would take four times too long.
//!
//! # Rocky's ship *Blip-A*
//! `MenuCmd::OpenShip` sends [`Output::ShowShip`]; the shell reports the window with
//! `ShipOpened` / `ShipMoved` (forwarded to the body as its hull roof) and `ShipMinimized`
//! (the roof goes, a perched Rocky falls, the core answers `HideShip`). While it is open,
//! [`Output::UpdateShip`] carries every change of [`Pet::ship_model`] (bond, trophies, the
//! focus label, Rocky being aboard). "Call Rocky" (and, now and then, Rocky himself) runs a
//! climb onto the hull in [`BrainState::Stunt`].
//!
//! # Trophies
//! After every bond-changing moment (`celebrate`) the earned trophies are re-checked; each
//! new one is persisted and celebrated with a queued bubble, and an open ship updates.
//!
//! # Petting
//! `RockyPetStroke` (hover-rubbing) and the menu's "Pet Rocky" heat Rocky up (see
//! `mind::brain`): warm steps clap with a swelling chord, the climax is a big excited
//! reaction that earns the pet's bond credit, and [`Output::SetPetSparkle`] follows the heat.
//!
//! # Activities
//! [`Director`] plays Rocky's activities (`mind::activities`) while the brain is in
//! [`BrainState::Activity`]; `Pet` decides when one may start and publishes the stage with
//! [`Output::ShowActivity`]. They start
//! * when the human asks: "Do Something Fun!", a click on the domino line, or three quick
//!   knocks on the taskbar (a crawlspace inspection);
//! * by themselves: now and then instead of a spontaneous question, when the cursor rests
//!   nearby (first contact), when the human has been away for a while (night watch), and
//!   whenever the ship window was moved (valet parking);
//! * during focus only as the silent placing of one more domino; the break tips the line.
//!
//! Whatever needs Rocky more (a click, a drag, a menu item, the settings window, focus)
//! ends an activity at once; its props fold themselves away (see `leave_activity`).
//!
//! # Updates
//! The shell looks for new releases on its own and silently; `Pet` only passes on the menu's
//! wish for a check ([`Output::CheckForUpdates`]) and speaks for the answer. The happy line
//! after an update waits for a moment when Rocky has nothing else to do and nobody focuses.

use std::collections::VecDeque;
use std::ops::RangeInclusive;

use crate::anim::{AnimKey, AnimState, Sound, head_anchor};
use crate::body::{Body, BodyCommand, BodyEvent};
use crate::geom::{IRect, IVec2, Monitor, Vec2, monitor_index_at, nearest_monitor_index};
use crate::io::{
    ChipItem, Input, MenuCmd, Output, PanelModel, PersistedState, Prop, ShipViewModel, TrophyId,
};
use crate::mind::activities::{
    self, ActivityKind, ActivityPhase, ActivityScene, Cue, DOMINO_EVERY_MS, Director,
    FIRST_DOMINO_MS, Interrupted, MAX_DOMINOES, Senses,
};
use crate::mind::bond::{self, BondOutcome, FriendshipBond};
use crate::mind::brain::{
    self, Brain, BrainEvent, BrainState, FOOTSTEP_GAIN, Impulse, PetPulse, SLEEP_GAIN,
    SPONTANEOUS_GAIN, lines,
};
use crate::mind::companion::{CompanionEvent, CompanionManager, FocusPhase};
use crate::mind::content::{ContentDb, PresentedQuestion, QuestionCategory, Verdict};
use crate::mind::updates;
use crate::settings::Settings;
use crate::update::UpdateNews;

/// Tick rate while Rocky is awake and visible.
pub const AWAKE_HZ: u32 = 30;
/// Tick rate while hidden, fullscreen-paused, paused or asleep (see the module docs).
pub const LOW_POWER_HZ: u32 = 5;
/// Coming back after at least this long (by `Tick::now_ms`) gets a welcome-back greeting.
pub const WELCOME_BACK_AFTER_S: u64 = 6 * 60 * 60;
/// `SaveState` at least this often while running, so `last_seen_epoch_s` stays fresh.
pub const AUTOSAVE_MS: u32 = 5 * 60_000;
/// How long a released Rocky may fall before he is treated as landed anyway.
const LANDING_FALLBACK_MS: u32 = 4_000;
/// Landing faster than this (px/s) always gets the "Whoa! Zero-G!" line.
const HARD_LANDING_SPEED: f32 = 900.0;
/// Re-send `ShowBubble` when Rocky's head moved more than this (px, Manhattan).
const BUBBLE_FOLLOW_PX: i32 = 2;
/// Rocky's first visit to a newly opened ship comes this long after it opened...
pub const SHIP_FIRST_VISIT_MS: RangeInclusive<u32> = 8_000..=20_000;
/// ...and later ones this far apart while it stays open (only while he roams unattended).
pub const SHIP_VISIT_MS: RangeInclusive<u32> = 90_000..=240_000;
/// A pet stroke counts only if the cursor moved at least this far (px) since the last
/// counted one: rubbing, not resting.
pub const PET_STROKE_MIN_PX: f32 = 3.0;
/// The ship has been parked once it stayed put for this long...
pub const VALET_AFTER_MS: u32 = 700;
/// ...and moved at least this far (px, Manhattan).
pub const VALET_MIN_PX: i32 = 24;
/// Too busy to park it for this long: never mind.
const VALET_FORGET_MS: u32 = 10_000;
/// Rocky keeps watch when the cursor has rested this long...
pub const WATCH_IDLE_MS: u32 = 6 * 60_000;
/// ...or only this long late at night...
pub const WATCH_NIGHT_IDLE_MS: u32 = 2 * 60_000;
/// ...but not again right away.
const WATCH_GAP_MS: u32 = 20 * 60_000;
/// First contact needs a cursor that paused, but is still warm.
const CONTACT_PAUSE_MS: RangeInclusive<u32> = 1_500..=20_000;
/// The "lower desktop": this fraction of the work area above the taskbar.
const CONTACT_LOWER: f32 = 0.35;
const CONTACT_GAP_MS: u32 = 20 * 60_000;
/// Three knocks this close together (time and px) are an invitation.
const KNOCK_GAP_MS: u32 = 600;
const KNOCK_NEAR_PX: f32 = 48.0;
/// Update news are a little longer than most of what he says.
const UPDATE_LINE_MS: u32 = 6_000;
/// `SetPetSparkle` levels are sent in steps of this.
pub const SPARKLE_STEP: f32 = 0.05;

/// The body interface `Pet` drives: exactly the public API of W1's [`Body`].
pub trait PetBody {
    fn set_monitors(&mut self, monitors: &[Monitor]);
    fn set_free_roam(&mut self, on: bool);
    fn set_scale_override(&mut self, scale: Option<u32>);
    fn command(&mut self, cmd: BodyCommand);
    fn step(&mut self, dt_ms: u32, events: &mut Vec<BodyEvent>);
    fn pose(&self) -> (Vec2, AnimKey);
    fn active_prop(&self) -> Option<Prop>;
    fn scale(&self) -> u32;
    fn mode(&self) -> AnimState;
    /// Rocky stands on the ship's hull roof.
    fn is_on_ship(&self) -> bool;
    /// The open ship's roof is a floor Rocky can climb to (taskbar mode, in reach).
    fn can_board_ship(&self) -> bool;
}

impl PetBody for Body {
    fn set_monitors(&mut self, monitors: &[Monitor]) {
        Body::set_monitors(self, monitors);
    }
    fn set_free_roam(&mut self, on: bool) {
        Body::set_free_roam(self, on);
    }
    fn set_scale_override(&mut self, scale: Option<u32>) {
        Body::set_scale_override(self, scale);
    }
    fn command(&mut self, cmd: BodyCommand) {
        Body::command(self, cmd);
    }
    fn step(&mut self, dt_ms: u32, events: &mut Vec<BodyEvent>) {
        Body::step(self, dt_ms, events);
    }
    fn pose(&self) -> (Vec2, AnimKey) {
        Body::pose(self)
    }
    fn active_prop(&self) -> Option<Prop> {
        Body::active_prop(self)
    }
    fn scale(&self) -> u32 {
        Body::scale(self)
    }
    fn mode(&self) -> AnimState {
        Body::mode(self)
    }
    fn is_on_ship(&self) -> bool {
        Body::is_on_ship(self)
    }
    fn can_board_ship(&self) -> bool {
        Body::ship_roof(self).is_some()
    }
}

/// A deterministic stand-in body for tests and headless runs: it records every command,
/// follows drags exactly, drops to the floor of the first monitor on release (emitting
/// `Landed`), and emits whatever events are queued in `script` on the next `step`.
///
/// Ship: `SetShipRect` is remembered in `ship_rect`; `ClimbToShip` shows a full ladder up to
/// the roof (tests then script `ShipBoarded` and set `on_ship`); losing the ship while
/// `on_ship` drops him like a release (`Landed` on the next step). `DescendFromShip` puts
/// him on the floor (`ShipLeft` on the next step).
///
/// `WalkTo` arrives on the next step, and `Pose` is followed exactly.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScriptedBody {
    pub monitors: Vec<Monitor>,
    pub foot: Vec2,
    pub mode: AnimState,
    pub dir: crate::anim::Direction,
    pub free_roam: bool,
    pub scale_override: Option<u32>,
    pub prop: Option<Prop>,
    /// Every command received, in order.
    pub commands: Vec<BodyCommand>,
    /// Events to emit on the next `step`.
    pub script: Vec<BodyEvent>,
    /// Total simulated time.
    pub elapsed_ms: u64,
    /// The last `SetShipRect`.
    pub ship_rect: Option<IRect>,
    /// Standing on the ship's roof (set by tests).
    pub on_ship: bool,
    /// The column of the last `WalkTo`, until he is there.
    pub walk_to: Option<f32>,
}

impl ScriptedBody {
    fn floor_y(&self) -> f32 {
        self.monitors.first().map_or(0.0, |m| m.floor_y() as f32)
    }
}

impl PetBody for ScriptedBody {
    fn set_monitors(&mut self, monitors: &[Monitor]) {
        self.monitors = monitors.to_vec();
    }
    fn set_free_roam(&mut self, on: bool) {
        self.free_roam = on;
    }
    fn set_scale_override(&mut self, scale: Option<u32>) {
        self.scale_override = scale;
    }
    fn command(&mut self, cmd: BodyCommand) {
        self.commands.push(cmd);
        if !matches!(cmd, BodyCommand::SetPace(_) | BodyCommand::SetShipRect(_)) {
            self.walk_to = None;
        }
        match cmd {
            BodyCommand::Roam => self.mode = AnimState::Run,
            BodyCommand::Stop => self.mode = AnimState::Idle,
            BodyCommand::WalkTo { x } => {
                self.mode = AnimState::Run;
                self.walk_to = Some(x as f32);
            }
            BodyCommand::Teleport { foot } => self.foot = foot,
            BodyCommand::DragStart { cursor } | BodyCommand::DragMove { cursor } => {
                self.foot = cursor;
                self.mode = AnimState::Dragged;
                self.on_ship = false;
            }
            BodyCommand::DragEnd { cursor } => {
                self.foot = cursor;
                self.mode = AnimState::Fall;
            }
            BodyCommand::BuildStunt => self.mode = AnimState::Climb,
            BodyCommand::CancelStunt => {
                self.mode = AnimState::Idle;
                self.prop = None;
            }
            BodyCommand::SetShipRect(rect) => {
                self.ship_rect = rect;
                if rect.is_none() {
                    if self.mode == AnimState::Climb {
                        self.prop = None;
                        self.mode = AnimState::Idle;
                    }
                    if self.on_ship {
                        self.on_ship = false;
                        self.mode = AnimState::Fall;
                    }
                }
            }
            BodyCommand::ClimbToShip => {
                if let Some(r) = self.ship_rect {
                    self.mode = AnimState::Climb;
                    self.prop = Some(Prop::Ladder {
                        x: self.foot.x.round() as i32,
                        bottom_y: self.floor_y() as i32,
                        top_y: r.top,
                        progress: 1.0,
                    });
                }
            }
            BodyCommand::DescendFromShip => {
                if self.on_ship {
                    self.on_ship = false;
                    self.foot.y = self.floor_y();
                    self.mode = AnimState::Idle;
                    self.script.push(BodyEvent::ShipLeft);
                }
            }
            BodyCommand::SetPace(_) => {}
            BodyCommand::Pose { foot, mode, dir } => {
                self.foot = foot;
                self.mode = mode;
                self.dir = dir;
            }
            BodyCommand::EndPose => {
                let on_floor = self.on_ship || self.foot.y >= self.floor_y();
                if !on_floor {
                    self.mode = AnimState::Fall;
                } else if !self.on_ship {
                    self.foot.y = self.floor_y();
                    self.mode = AnimState::Idle;
                }
            }
        }
    }
    fn step(&mut self, dt_ms: u32, events: &mut Vec<BodyEvent>) {
        self.elapsed_ms += u64::from(dt_ms);
        if self.mode == AnimState::Fall && !self.monitors.is_empty() {
            let speed = (self.floor_y() - self.foot.y).abs() * 2.0;
            self.foot.y = self.floor_y();
            self.mode = AnimState::Idle;
            events.push(BodyEvent::Landed { speed });
        }
        if let Some(x) = self.walk_to.take() {
            self.foot.x = x;
            self.mode = AnimState::Idle;
            events.push(BodyEvent::Arrived);
        }
        events.append(&mut self.script);
    }
    fn pose(&self) -> (Vec2, AnimKey) {
        (self.foot, AnimKey::looping(self.mode, self.dir))
    }
    fn active_prop(&self) -> Option<Prop> {
        self.prop
    }
    fn scale(&self) -> u32 {
        self.scale_override.unwrap_or(2)
    }
    fn mode(&self) -> AnimState {
        self.mode
    }
    fn is_on_ship(&self) -> bool {
        self.on_ship
    }
    fn can_board_ship(&self) -> bool {
        self.ship_rect.is_some() && !self.free_roam
    }
}

/// The open panel and how to read its chips.
#[derive(Clone, Debug)]
enum Panel {
    Question(PresentedQuestion),
    /// Indices into `ContentDb::gifts`, in chip order.
    Gifts(Vec<usize>),
}

impl Panel {
    fn len(&self) -> usize {
        match self {
            Panel::Question(p) => p.choices.len(),
            Panel::Gifts(g) => g.len(),
        }
    }
}

#[derive(Clone, Debug)]
struct Bubble {
    text: String,
    anchor: IVec2,
    /// How far above his head it floats (1x px): it makes room for raised claws, and does
    /// not bob up and down with them.
    lift: i32,
    /// Time left before the core hides it; `None` = until replaced or hidden.
    ms_left: Option<u32>,
}

/// One thing Rocky says with an emotion, now or after the current episode.
#[derive(Clone, Debug)]
struct Line {
    text: String,
    emotion: AnimState,
    gain: f32,
    ms: u32,
}

impl Line {
    fn new(text: impl Into<String>, emotion: AnimState, gain: f32, ms: u32) -> Self {
        Self {
            text: text.into(),
            emotion,
            gain,
            ms,
        }
    }
}

/// Something the human wanted while Rocky was still climbing out of the taskbar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Errand {
    Click,
    Menu(MenuCmd),
    CallToShip,
}

/// The ship window on the move.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ShipMove {
    from: IRect,
    /// Time since it last moved.
    quiet_ms: u32,
}

/// Knocks in a row on the same spot of the taskbar.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Knocks {
    count: u8,
    at: Vec2,
    since_ms: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Locomotion {
    Roam,
    Stop,
}

/// Rocky as the shell sees him.
#[derive(Clone, Debug)]
pub struct Pet<B = Body> {
    settings: Settings,
    state: PersistedState,
    body: B,
    brain: Brain,
    content: ContentDb,
    bond: FriendshipBond,
    companion: CompanionManager,
    rng: fastrand::Rng,

    /// The startup outputs went out (first `Tick`).
    started: bool,
    /// Monitors are known and the intro / first frame happened.
    awake: bool,
    has_monitors: bool,
    placed: bool,
    user_hidden: bool,
    fullscreen: bool,
    /// The mouse button is down on Rocky.
    held: bool,
    /// Time since a drag was released while waiting to land.
    landing_ms: Option<u32>,
    quitting: bool,
    panel: Option<Panel>,
    bubble: Option<Bubble>,
    queue: VecDeque<Line>,
    welcome_pending: Option<u64>,
    wellness_turn: usize,

    // What the shell was last told, to send only changes.
    prop_shown: Option<Prop>,
    locomotion: Option<Locomotion>,
    tray_sent: Option<Output>,
    hz_sent: Option<u32>,
    volume_sent: Option<f32>,
    state_dirty: bool,
    autosave_ms: u32,

    // Rocky's ship, trophies and petting.
    /// The ship window is open (`ShowShip` was sent, or the shell reported it on screen).
    ship_open: bool,
    /// Its screen rectangle, once the shell reported it.
    ship_rect: Option<IRect>,
    /// The model last sent with `ShowShip` / `UpdateShip` (while open).
    ship_sent: Option<ShipViewModel>,
    /// A climb onto the ship is running (in `BrainState::Stunt`), at this reaction gain.
    ship_climb: Option<f32>,
    /// Time until Rocky visits his open ship by himself.
    ship_visit_ms: u32,
    /// The ship was minimized under him: react when he lands.
    ship_drop_pending: bool,
    /// Favourite gifts in the content.
    favorites_total: u32,
    /// Where the last counted pet stroke was.
    last_stroke: Option<Vec2>,
    /// The `SetPetSparkle` level last sent.
    sparkle_sent: f32,

    // Activities.
    director: Director,
    monitors: Vec<Monitor>,
    /// The scene last sent with `ShowActivity`.
    scene_sent: Option<ActivityScene>,
    now_ms: u64,
    utc_offset_min: i32,
    cursor: Option<Vec2>,
    cursor_still_ms: u32,
    knocks: Knocks,
    ship_move: Option<ShipMove>,
    /// He came down from Free Roam for an activity and floats again afterwards.
    grounded: bool,
    /// The monitor he performs on (under its taskbar he is outside of any).
    stage: Option<Monitor>,
    /// He got up from a nap for this activity and goes back to it afterwards.
    nap_after: bool,
    /// The human sent him to bed: no getting up for dominoes.
    bedtime: bool,
    /// Start a random activity as soon as the stage is clear.
    fun_pending: bool,
    errand: Option<Errand>,
    /// Focus time until the next domino.
    domino_ms: u32,
    /// The line falls next; `true` when it is break time.
    cascade_due: Option<bool>,
    contact_gap_ms: u32,
    watch_gap_ms: u32,

    /// [`UpdateNews::Updated`], until there is a good moment to say it.
    update_pending: Option<UpdateNews>,
}

impl Pet {
    /// `settings` / `state` as loaded from disk (defaults on first run); `seed` drives every
    /// random choice (the shell passes something time-based, tests a constant).
    pub fn new(settings: Settings, state: PersistedState, seed: u64) -> Self {
        Self::with_body(settings, state, seed, Body::new(seed))
    }
}

impl<B: PetBody> Pet<B> {
    /// [`Pet::new`] with a given body (e.g. [`ScriptedBody`] in tests).
    pub fn with_body(settings: Settings, state: PersistedState, seed: u64, mut body: B) -> Self {
        let settings = settings.clamped();
        body.set_free_roam(settings.free_roam);
        body.set_scale_override(settings.scale_override);
        let mut brain = Brain::new(
            state.first_run,
            seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xB7A1,
        );
        brain.apply_settings(&settings);
        let content = ContentDb::load();
        let favorites_total = content.gifts.iter().filter(|g| g.is_favorite).count() as u32;
        let mut pet = Self {
            companion: CompanionManager::new(&settings),
            bond: FriendshipBond::new(state.bond.clone()),
            content,
            rng: fastrand::Rng::with_seed(seed ^ 0xD1B5_4A32_D192_ED03),
            settings,
            state,
            body,
            brain,
            started: false,
            awake: false,
            has_monitors: false,
            placed: false,
            user_hidden: false,
            fullscreen: false,
            held: false,
            landing_ms: None,
            quitting: false,
            panel: None,
            bubble: None,
            queue: VecDeque::new(),
            welcome_pending: None,
            wellness_turn: 0,
            prop_shown: None,
            locomotion: None,
            tray_sent: None,
            hz_sent: None,
            volume_sent: None,
            state_dirty: false,
            autosave_ms: 0,
            ship_open: false,
            ship_rect: None,
            ship_sent: None,
            ship_climb: None,
            ship_visit_ms: 0,
            ship_drop_pending: false,
            favorites_total,
            last_stroke: None,
            sparkle_sent: 0.0,
            director: Director::new(seed ^ 0xAC71_F17E_0000_0012),
            monitors: Vec::new(),
            scene_sent: None,
            now_ms: 0,
            utc_offset_min: 0,
            cursor: None,
            cursor_still_ms: 0,
            knocks: Knocks::default(),
            ship_move: None,
            grounded: false,
            stage: None,
            nap_after: false,
            bedtime: false,
            fun_pending: false,
            errand: None,
            domino_ms: FIRST_DOMINO_MS,
            cascade_due: None,
            contact_gap_ms: CONTACT_GAP_MS / 4,
            watch_gap_ms: 0,
            update_pending: None,
        };
        // Trophies earned before they existed (or lost from state.json) come back quietly.
        if !pet.newly_earned_trophies().is_empty() {
            pet.state_dirty = true;
        }
        pet
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    pub fn persisted_state(&self) -> &PersistedState {
        &self.state
    }

    pub fn brain_state(&self) -> BrainState {
        self.brain.state()
    }

    pub fn bond(&self) -> &FriendshipBond {
        &self.bond
    }

    pub fn companion(&self) -> &CompanionManager {
        &self.companion
    }

    pub fn content(&self) -> &ContentDb {
        &self.content
    }

    pub fn body(&self) -> &B {
        &self.body
    }

    pub fn body_mut(&mut self) -> &mut B {
        &mut self.body
    }

    /// Paused from the menu (Rocky stands still and keeps quiet).
    pub fn is_paused(&self) -> bool {
        self.brain.is_paused()
    }

    /// Rocky's window is shown (not hidden by the user or a fullscreen app).
    pub fn is_visible(&self) -> bool {
        self.has_monitors && !self.hidden_any()
    }

    /// The ship window is open (as far as the core knows).
    pub fn is_ship_open(&self) -> bool {
        self.ship_open
    }

    /// The activity Rocky is busy with, and how far along it is.
    pub fn activity(&self) -> Option<(ActivityKind, ActivityPhase)> {
        self.director.current()
    }

    /// His speech bubble belongs over his head and moves with him. Not while he talks from
    /// inside the taskbar: then it stays where his voice came from.
    pub fn bubble_follows(&self) -> bool {
        self.director.speaks_from().is_none()
    }

    /// Dominoes standing on the taskbar.
    pub fn dominoes(&self) -> usize {
        self.director.dominoes()
    }

    /// Local time minus UTC in minutes (e.g. 330 for UTC+5:30). `Tick::now_ms` is UTC and the
    /// core never asks the OS, so the shell sets this at start and when the time zone
    /// changes; until then the base-6 clock and the night watch go by UTC.
    pub fn set_utc_offset_minutes(&mut self, minutes: i32) {
        self.utc_offset_min = minutes.clamp(-14 * 60, 14 * 60);
    }

    /// `(found, total)` favourite gifts, for the gift panel and the ship.
    pub fn favorites_progress(&self) -> (u32, u32) {
        let found = self
            .content
            .gifts
            .iter()
            .filter(|g| g.is_favorite && self.bond.has_found_favorite(&g.id))
            .count() as u32;
        (found, self.favorites_total)
    }

    /// What the ship window shows right now.
    pub fn ship_model(&self) -> ShipViewModel {
        let data = self.bond.data();
        let (favorites_found, favorites_total) = self.favorites_progress();
        ShipViewModel {
            bond_title: self.bond.title().to_owned(),
            bond_points: self.bond.points(),
            next_tier_points: self.bond.next_tier_points(),
            favorites_found,
            favorites_total,
            best_streak: data.best_streak,
            focus_sessions: data.focus_sessions,
            focus_label: self.companion.status_label(),
            trophies: bond::trophy_shelf(&self.state.unlocked_trophies),
            rocky_on_ship: self.body.is_on_ship(),
        }
    }

    /// React to one input, appending the outputs to apply (in order) to `out`.
    pub fn handle(&mut self, input: Input, out: &mut Vec<Output>) {
        if self.quitting {
            return;
        }
        match input {
            Input::Tick { dt_ms, now_ms } => self.tick(dt_ms, now_ms, out),
            Input::MonitorsChanged(monitors) => self.monitors_changed(monitors, out),
            Input::FullscreenChanged(on) => {
                self.fullscreen = on;
                self.sync_visibility(out);
            }
            Input::RockyClick => self.click(out),
            Input::RockyDragStart { cursor } => self.drag_start(cursor, out),
            Input::RockyDragMove { cursor } => {
                if self.held {
                    self.body.command(BodyCommand::DragMove { cursor });
                }
            }
            Input::RockyDragEnd { cursor } => self.drag_end(cursor),
            Input::PanelHover(_) => {
                self.brain.note_activity();
                if self.brain.state() == BrainState::Asking {
                    self.brain.extend(brain::QUESTION_TIMEOUT_MS);
                }
            }
            Input::PanelPick(i) | Input::PanelDropOnRocky(i) => self.panel_choice(i, out),
            Input::PanelDismiss => {
                self.brain.note_activity();
                self.close_panel(out);
                if self.brain.state() == BrainState::Asking {
                    self.brain.roam();
                }
            }
            Input::BubbleDismiss => self.bubble_dismiss(out),
            Input::MenuAction(cmd) => self.menu(cmd, out),
            Input::HotkeyPressed => {
                self.brain.note_activity();
                self.user_hidden = !self.user_hidden;
                self.sync_visibility(out);
            }
            Input::SettingsApplied(settings) => self.apply_settings(settings, out),
            Input::ShowRequested => self.show_requested(out),
            Input::QuitRequested => self.quit(out),
            Input::ShipOpened { rect } => self.ship_shown(rect, true),
            Input::ShipMoved { rect } => self.ship_shown(rect, false),
            Input::ShipMinimized => self.ship_minimized(out),
            Input::ShipTrophyClicked(id) => self.trophy_clicked(id, out),
            Input::ShipCallRocky => self.call_rocky(out),
            Input::RockyPetStroke { cursor } => self.pet_stroke(cursor, out),
            Input::CursorMoved { pos } => self.cursor_moved(pos),
            Input::TaskbarKnock { pos } => self.knock(pos, out),
            Input::UpdateNews(news) => self.update_news(news, out),
        }
        if !self.quitting {
            self.sync(out);
        }
    }

    // ---------------------------------------------------------------- ticking --------

    fn tick(&mut self, dt_ms: u32, now_ms: u64, out: &mut Vec<Output>) {
        if !self.started {
            self.started = true;
            self.send_startup(out);
        }
        self.now_ms = now_ms;
        self.note_wall_clock(now_ms / 1000);
        if !self.has_monitors {
            out.push(Output::MoveAndRender {
                pos: IVec2::ZERO,
                anim: AnimKey::default(),
                visible: false,
            });
            return;
        }
        if !self.awake {
            self.awake = true;
            if self.brain.state() == BrainState::Intro {
                self.start_intro(out);
            }
        }
        self.maybe_welcome_back(out);

        let mut body_events = Vec::new();
        self.body.step(dt_ms, &mut body_events);
        for &event in &body_events {
            self.body_event(event, out);
        }
        self.check_landing(dt_ms, out);

        let mut brain_events = Vec::new();
        self.brain.tick(dt_ms, &mut brain_events);
        for event in brain_events {
            self.brain_event(event, out);
        }
        self.maybe_visit_ship(dt_ms, out);

        self.companion.set_quiet(self.is_quiet());
        let mut companion_events = Vec::new();
        self.companion.tick(dt_ms, &mut companion_events);
        for event in companion_events {
            self.companion_event(event, out);
        }

        self.direct(dt_ms, &body_events, out);
        self.bond.tick(dt_ms);
        self.play_queue(out);
        self.maybe_tell_update(out);
        self.maybe_start_activity(out);
        self.tick_bubble(dt_ms, out);
        self.sync_prop(out);
        self.autosave_ms = self.autosave_ms.saturating_add(dt_ms);
        if self.autosave_ms >= AUTOSAVE_MS {
            self.autosave_ms = 0;
            self.state_dirty = true;
        }
        self.sync_body();
        self.sync_scene(out);
        out.push(self.render());
    }

    fn send_startup(&mut self, out: &mut Vec<Output>) {
        let volume = self.settings.effective_volume();
        out.push(Output::SetMasterVolume(volume));
        self.volume_sent = Some(volume);
        out.push(Output::ApplyHotkey(self.settings.hotkey.clone()));
        out.push(Output::ApplyAutostart(self.settings.launch_on_startup));
        let tray = self.tray();
        out.push(tray.clone());
        self.tray_sent = Some(tray);
        let hz = self.desired_hz();
        out.push(Output::SetTimerHz(hz));
        self.hz_sent = Some(hz);
    }

    /// Calendar logic only: notice a long absence (between runs, or a suspended PC) and
    /// remember when Rocky was last seen.
    fn note_wall_clock(&mut self, now_s: u64) {
        if now_s == 0 {
            return;
        }
        let last = self.state.last_seen_epoch_s;
        if !self.state.first_run && last > 0 {
            let away = now_s.saturating_sub(last);
            if away >= WELCOME_BACK_AFTER_S {
                self.welcome_pending = Some(away);
            }
        }
        self.state.last_seen_epoch_s = now_s;
    }

    fn maybe_welcome_back(&mut self, out: &mut Vec<Output>) {
        let Some(away) = self.welcome_pending else {
            return;
        };
        let state = self.brain.state();
        if !(state.is_free() || state == BrainState::Sleeping) {
            return; // greet once the current episode is over
        }
        self.welcome_pending = None;
        self.brain.note_activity();
        self.brain
            .enter(BrainState::Greeting, Some(brain::WELCOME_BACK_MS));
        let text = lines::welcome_back(away, self.bond.title());
        self.show_bubble(text, Some(brain::WELCOME_BACK_MS - 500), out);
        self.play(Sound::Greeting, 1.0, out);
    }

    fn start_intro(&mut self, out: &mut Vec<Output>) {
        self.show_bubble(lines::INTRO, Some(5_000), out);
        self.play(Sound::Greeting, 1.0, out);
    }

    /// What Rocky looks like right now.
    fn shown(&self) -> AnimKey {
        let (_, body_anim) = self.body.pose();
        let dir = body_anim.dir;
        let looping = |s| AnimKey::looping(s, dir);
        match self.brain.state() {
            BrainState::Intro | BrainState::Greeting => looping(AnimState::Greeting),
            BrainState::Asking | BrainState::Thinking => looping(AnimState::Thinking),
            BrainState::Sleeping => looping(AnimState::Sleep),
            BrainState::Reacting | BrainState::Quoting => {
                looping(self.brain.emotion().unwrap_or(AnimState::Happy))
            }
            BrainState::Activity => {
                let dir = self.director.facing().unwrap_or(dir);
                let state = self.director.look().unwrap_or(body_anim.state);
                AnimKey::looping(state, dir)
            }
            BrainState::Dragged if self.held => looping(AnimState::Dragged),
            BrainState::Dragged
            | BrainState::Roaming
            | BrainState::Idle
            | BrainState::Stunt
            | BrainState::Hidden => body_anim,
        }
    }

    fn render(&self) -> Output {
        let (foot, _) = self.body.pose();
        Output::MoveAndRender {
            pos: foot.round(),
            anim: self.shown(),
            visible: self.is_visible() && !self.director.hides_rocky(),
        }
    }

    // ------------------------------------------------------------ body + brain -------

    fn monitors_changed(&mut self, monitors: Vec<Monitor>, out: &mut Vec<Output>) {
        if monitors != self.monitors {
            // The stage itself changed shape: everything on it folds up where it was.
            self.snatch_from_activity(out);
            self.director.check_floor(&monitors);
        }
        self.body.set_monitors(&monitors);
        self.monitors = monitors;
        let monitors = &self.monitors;
        self.has_monitors = !monitors.is_empty();
        if self.has_monitors && !self.placed {
            self.placed = true;
            let primary = monitor_index_at(monitors, IVec2::ZERO).unwrap_or(0);
            let foot = monitors[primary].work.bottom_center().as_vec2();
            self.body.command(BodyCommand::Teleport { foot });
        }
        self.find_stage();
    }

    fn body_event(&mut self, event: BodyEvent, out: &mut Vec<Output>) {
        let stunt = self.brain.state() == BrainState::Stunt;
        match event {
            BodyEvent::Footstep if self.settings.footstep_sounds => {
                self.play(Sound::Step, FOOTSTEP_GAIN, out);
            }
            BodyEvent::Landed { speed }
                if self.brain.state() == BrainState::Dragged && !self.held =>
            {
                self.ship_drop_pending = false;
                self.land(speed, out);
            }
            BodyEvent::Landed { .. } if self.ship_drop_pending => {
                self.ship_drop_pending = false;
                self.ship_drop(out);
            }
            BodyEvent::ClimbStarted if stunt => {
                self.show_bubble(lines::STUNT_CLIMB, Some(2_500), out);
            }
            BodyEvent::ZipStarted if stunt => {
                self.show_bubble(lines::STUNT_ZIP, Some(2_500), out);
                self.play(Sound::Excited, 1.0, out);
            }
            BodyEvent::StuntCompleted => {
                let outcome = self.bond.record_stunt();
                self.celebrate(outcome, out);
            }
            BodyEvent::StuntFinished if stunt && self.ship_climb.is_none() => {
                self.perform(
                    Line::new(lines::STUNT_DONE, AnimState::Happy, 1.0, brain::REACT_MS),
                    out,
                );
            }
            BodyEvent::ShipBoarded => {
                if let Some(gain) = self.ship_climb.take() {
                    let line =
                        Line::new(lines::SHIP_BOARDED, AnimState::Happy, gain, brain::REACT_MS);
                    self.perform(line, out);
                    let outcome = self.bond.record_stunt();
                    self.celebrate(outcome, out);
                }
            }
            BodyEvent::ShipClimbCancelled => {
                // The climb is over either way; only a climb still in charge hands back.
                let was_climbing = self.ship_climb.take().is_some();
                if was_climbing && self.brain.state() == BrainState::Stunt {
                    self.brain.roam();
                }
            }
            _ => {}
        }
    }

    /// Land after a drag even if the body never reported `Landed`.
    fn check_landing(&mut self, dt_ms: u32, out: &mut Vec<Output>) {
        let Some(ms) = self.landing_ms else {
            return;
        };
        if self.brain.state() != BrainState::Dragged || self.held {
            self.landing_ms = None;
            return;
        }
        let ms = ms.saturating_add(dt_ms);
        self.landing_ms = Some(ms);
        let airborne = matches!(self.body.mode(), AnimState::Fall | AnimState::Dragged);
        if !airborne || ms >= LANDING_FALLBACK_MS {
            self.land(0.0, out);
        }
    }

    fn land(&mut self, speed: f32, out: &mut Vec<Output>) {
        self.landing_ms = None;
        let text = if speed >= HARD_LANDING_SPEED {
            lines::DROP[0]
        } else {
            lines::DROP[self.rng.usize(..lines::DROP.len())]
        };
        self.brain.react(AnimState::Happy, brain::DROP_REACT_MS);
        self.show_bubble(text, Some(brain::DROP_REACT_MS), out);
    }

    fn brain_event(&mut self, event: BrainEvent, out: &mut Vec<Output>) {
        match event {
            BrainEvent::Finished(BrainState::Intro) => {
                self.state.first_run = false;
                self.state_dirty = true;
            }
            BrainEvent::Finished(BrainState::Asking) => self.close_panel(out),
            BrainEvent::Finished(BrainState::Stunt) => self.cancel_stunt(),
            BrainEvent::Finished(_) => {}
            BrainEvent::FellAsleep => {
                self.close_panel(out);
                if self.companion.is_focusing() {
                    // A quiet nap while the human works: no bubble, no snore.
                    self.hide_bubble(out);
                } else {
                    self.show_bubble(lines::SLEEP, Some(4_000), out);
                    self.play(Sound::Sleep, SLEEP_GAIN, out);
                }
            }
            BrainEvent::Impulse(_) if self.companion.is_focusing() => {
                // Focus mode: tinker without a word or a sound, never ask.
                self.brain
                    .enter(BrainState::Thinking, Some(brain::TINKER_MS));
            }
            BrainEvent::Impulse(_) if self.is_playful() => {
                let kind = self.director.pick(self.ship_in_reach(), false);
                self.begin(kind, SPONTANEOUS_GAIN, out);
            }
            BrainEvent::Impulse(Impulse::AskQuestion) => self.ask_question(false, out),
            BrainEvent::Impulse(Impulse::SayQuote) => self.say_quote(out),
            BrainEvent::Impulse(Impulse::Tinker) => {
                self.brain
                    .enter(BrainState::Thinking, Some(brain::TINKER_MS));
                let text = lines::TINKER[self.brain.choose(lines::TINKER.len())];
                self.show_bubble(text, Some(brain::TINKER_MS - 500), out);
                self.play(Sound::Thinking, SPONTANEOUS_GAIN, out);
            }
        }
    }

    fn companion_event(&mut self, event: CompanionEvent, out: &mut Vec<Output>) {
        match event {
            CompanionEvent::FocusStarted { minutes } => {
                // The human gets to work: whatever Rocky was playing is put away.
                self.leave_activity(out);
                self.domino_ms = FIRST_DOMINO_MS;
                self.cascade_due = None;
                let line = Line::new(
                    lines::focus_start(minutes),
                    AnimState::Happy,
                    1.0,
                    brain::GREETING_MS,
                );
                self.announce(line, out);
            }
            CompanionEvent::FocusFinished => {
                out.push(Output::Notify {
                    title: "Focus complete!".to_owned(),
                    body: format!(
                        "Break time: {} min. Stretch and drink water!",
                        self.settings.pomodoro_break_min
                    ),
                });
                let line = Line::new(
                    lines::FOCUS_DONE,
                    AnimState::Excited,
                    1.0,
                    brain::REACT_MS + 1_000,
                );
                self.announce(line, out);
                self.cascade_due = Some(true);
                let outcome = self.bond.record_focus_session();
                self.celebrate(outcome, out);
            }
            CompanionEvent::BreakFinished => {
                out.push(Output::Notify {
                    title: "Break over".to_owned(),
                    body: "Ready for another focus session?".to_owned(),
                });
                let line = Line::new(lines::BREAK_DONE, AnimState::Happy, 1.0, brain::REACT_MS);
                self.announce(line, out);
            }
            CompanionEvent::DrinkWater => {
                let text = lines::WELLNESS[self.wellness_turn % lines::WELLNESS.len()];
                self.wellness_turn = self.wellness_turn.wrapping_add(1);
                out.push(Output::Notify {
                    title: "Rocky check-in".to_owned(),
                    body: text.to_owned(),
                });
                let line = Line::new(text, AnimState::Curious, SPONTANEOUS_GAIN, brain::REACT_MS);
                self.announce(line, out);
            }
        }
    }

    // ------------------------------------------------------------ user input ---------

    fn click(&mut self, out: &mut Vec<Output>) {
        if self.hidden_any() {
            return;
        }
        self.brain.note_activity();
        if self.brain.state() == BrainState::Activity
            && (self.director.poke() || !self.leave_for(Errand::Click, out))
        {
            return;
        }
        match self.brain.state() {
            BrainState::Sleeping => self.wake(out),
            BrainState::Roaming | BrainState::Idle => {
                if self.rng.bool() {
                    self.ask_question(true, out);
                } else {
                    self.offer_gifts(out);
                }
            }
            BrainState::Asking => {
                self.close_panel(out);
                self.hide_bubble(out);
                self.brain.roam();
            }
            _ => {}
        }
    }

    fn wake(&mut self, out: &mut Vec<Output>) {
        self.brain
            .enter(BrainState::Greeting, Some(brain::GREETING_MS));
        self.show_bubble(lines::WAKE, Some(brain::GREETING_MS), out);
        self.play(Sound::Greeting, 1.0, out);
    }

    fn drag_start(&mut self, cursor: Vec2, out: &mut Vec<Output>) {
        if self.hidden_any() || !self.has_monitors {
            return;
        }
        self.brain.note_activity();
        if self.director.welcomes_throw() {
            // Curled up in his ball he wants to be flung at the pins.
            self.held = true;
            self.body.command(BodyCommand::DragStart { cursor });
            self.play(Sound::Dragged, 1.0, out);
            return;
        }
        self.snatch_from_activity(out);
        if self.brain.state() == BrainState::Stunt {
            self.cancel_stunt();
        }
        // Whatever Rocky was doing is over; its timers must not fire mid-air.
        self.close_panel(out);
        self.hide_bubble(out);
        self.held = true;
        self.landing_ms = None;
        self.brain.enter(BrainState::Dragged, None);
        self.locomotion = None;
        self.body.command(BodyCommand::DragStart { cursor });
        self.play(Sound::Dragged, 1.0, out);
    }

    fn drag_end(&mut self, cursor: Vec2) {
        if !self.held {
            return;
        }
        self.held = false;
        self.brain.note_activity();
        self.body.command(BodyCommand::DragEnd { cursor });
        if self.brain.state() == BrainState::Activity {
            self.director.thrown();
            return;
        }
        self.landing_ms = Some(0);
    }

    fn panel_choice(&mut self, chip: usize, out: &mut Vec<Output>) {
        if self.panel.as_ref().is_none_or(|p| chip >= p.len()) {
            return;
        }
        let Some(panel) = self.panel.take() else {
            return;
        };
        out.push(Output::HidePanel);
        self.brain.note_activity();
        match panel {
            Panel::Question(presented) => self.answer(&presented, chip, out),
            Panel::Gifts(gifts) => self.receive_gift(gifts[chip], out),
        }
    }

    fn answer(&mut self, presented: &PresentedQuestion, chip: usize, out: &mut Vec<Output>) {
        let Some(graded) = self.content.grade(presented, chip) else {
            return;
        };
        let (line, outcome) = match graded.verdict {
            Verdict::Correct => {
                let text = graded.reaction.map_or_else(
                    || lines::CORRECT[self.rng.usize(..lines::CORRECT.len())].to_owned(),
                    |r| r.text,
                );
                let line = Line::new(text, AnimState::Excited, 1.0, brain::REACT_MS);
                (line, self.bond.record_trivia(true))
            }
            Verdict::Wrong { answer } => {
                // Kind, not sad: a wrong answer is a chance to learn.
                let line = Line::new(
                    lines::wrong_answer(&answer),
                    AnimState::Curious,
                    1.0,
                    brain::REACT_MS,
                );
                (line, self.bond.record_trivia(false))
            }
            Verdict::Shared => {
                let line = match graded.reaction {
                    Some(r) => Line::new(r.text, r.emotion, 1.0, brain::REACT_MS),
                    None => Line::new(
                        lines::SHARED[self.rng.usize(..lines::SHARED.len())],
                        AnimState::Happy,
                        1.0,
                        brain::REACT_MS,
                    ),
                };
                (line, self.bond.record_answer())
            }
        };
        self.perform(line, out);
        self.celebrate(outcome, out);
    }

    fn receive_gift(&mut self, gift_index: usize, out: &mut Vec<Output>) {
        let Some(gift) = self.content.gifts.get(gift_index).cloned() else {
            return;
        };
        let outcome = self.bond.record_gift(&gift.id, gift.is_favorite);
        let line = if outcome.favorite_discovered {
            Line::new(
                format!("{}\n{}", gift.reaction_text, lines::FAVORITE_FOUND),
                AnimState::Excited,
                1.0,
                brain::REACT_MS + 1_500,
            )
        } else {
            Line::new(
                gift.reaction_text,
                gift.reaction_emotion,
                1.0,
                brain::REACT_MS,
            )
        };
        self.perform(line, out);
        self.celebrate(outcome, out);
    }

    fn bubble_dismiss(&mut self, out: &mut Vec<Output>) {
        self.brain.note_activity();
        self.hide_bubble(out);
        if matches!(
            self.brain.state(),
            BrainState::Reacting
                | BrainState::Quoting
                | BrainState::Greeting
                | BrainState::Thinking
        ) {
            self.brain.roam();
        }
    }

    fn menu(&mut self, cmd: MenuCmd, out: &mut Vec<Output>) {
        match cmd {
            MenuCmd::ToggleMute => {
                self.settings.muted = !self.settings.muted;
                out.push(Output::SaveSettings(self.settings.clone()));
            }
            MenuCmd::OpenSettings => {
                self.leave_activity(out);
                out.push(Output::OpenSettingsDialog);
            }
            MenuCmd::ToggleHide => {
                self.brain.note_activity();
                self.user_hidden = !self.user_hidden;
                self.sync_visibility(out);
            }
            MenuCmd::Quit => self.quit(out),
            MenuCmd::TogglePause => self.toggle_pause(out),
            MenuCmd::ToggleRoamMode => {
                if self.brain.state() == BrainState::Stunt {
                    // The switch ends any stunt or climb (and its prop) on the spot.
                    self.cancel_stunt();
                    self.brain.roam();
                }
                self.settings.free_roam = !self.settings.free_roam;
                self.change_roam_mode(out);
                out.push(Output::SaveSettings(self.settings.clone()));
                if !self.hidden_any() && self.brain.state().is_free() {
                    let text = if self.settings.free_roam {
                        lines::FREE_ROAM_ON
                    } else {
                        lines::FREE_ROAM_OFF
                    };
                    self.show_bubble(text, Some(2_500), out);
                }
            }
            MenuCmd::ToggleFocus => {
                let was_running = self.companion.phase() != FocusPhase::Idle;
                let mut events = Vec::new();
                self.companion.toggle_focus(&mut events);
                for event in events {
                    self.companion_event(event, out);
                }
                if was_running {
                    self.cascade_due = Some(false);
                    let line = Line::new(
                        lines::FOCUS_STOP,
                        AnimState::Happy,
                        SPONTANEOUS_GAIN,
                        brain::GREETING_MS,
                    );
                    self.announce(line, out);
                }
            }
            MenuCmd::OpenShip => self.open_ship(out),
            MenuCmd::CheckForUpdates => self.check_for_updates(out),
            MenuCmd::InstallUpdate => out.push(Output::InstallUpdate),
            MenuCmd::Pet
            | MenuCmd::AskQuestion
            | MenuCmd::GiveGift
            | MenuCmd::JazzHands
            | MenuCmd::BuildStunt
            | MenuCmd::TakeNap
            | MenuCmd::RandomActivity => self.interact(cmd, out),
        }
    }

    /// Menu items that are about Rocky himself: bring him back if the user hid him.
    fn interact(&mut self, cmd: MenuCmd, out: &mut Vec<Output>) {
        if self.held || !self.has_monitors {
            return;
        }
        self.brain.note_activity();
        if self.user_hidden {
            self.user_hidden = false;
            self.sync_visibility(out);
        }
        if self.hidden_any() {
            return; // behind a fullscreen app
        }
        if !self.leave_for(Errand::Menu(cmd), out) {
            return;
        }
        if self.brain.state() == BrainState::Stunt {
            if cmd == MenuCmd::BuildStunt {
                return; // already building
            }
            self.cancel_stunt();
        }
        self.close_panel(out);
        match cmd {
            MenuCmd::Pet => {
                if self.brain.pet_menu() == Some(PetPulse::Climax) {
                    self.pet_climax(out);
                } else {
                    let gain = brain::pet_chord_gain(self.brain.pet_heat());
                    let text = lines::PET[self.rng.usize(..lines::PET.len())];
                    self.perform(
                        Line::new(text, AnimState::Happy, gain, brain::REACT_MS),
                        out,
                    );
                    let outcome = self.bond.record_pet();
                    self.celebrate(outcome, out);
                }
            }
            MenuCmd::AskQuestion => self.ask_question(true, out),
            MenuCmd::GiveGift => self.offer_gifts(out),
            MenuCmd::JazzHands => {
                self.brain
                    .enter(BrainState::Greeting, Some(brain::GREETING_MS));
                let text = lines::JAZZ_HANDS[self.rng.usize(..lines::JAZZ_HANDS.len())];
                self.show_bubble(text, Some(brain::GREETING_MS), out);
                self.play(Sound::Greeting, 1.0, out);
            }
            MenuCmd::BuildStunt => {
                self.brain
                    .enter(BrainState::Stunt, Some(brain::STUNT_TIMEOUT_MS));
                self.locomotion = None;
                self.body.command(BodyCommand::BuildStunt);
                self.show_bubble(lines::STUNT_START, Some(3_000), out);
                self.play(Sound::Thinking, 1.0, out);
            }
            MenuCmd::TakeNap => {
                self.brain.enter(BrainState::Sleeping, None);
                self.bedtime = true;
                self.show_bubble(lines::SLEEP, Some(4_000), out);
                self.play(Sound::Sleep, SLEEP_GAIN, out);
            }
            MenuCmd::RandomActivity => {
                // What he had on stage folds up first; then the new one starts.
                self.brain.roam();
                self.hide_bubble(out);
                self.fun_pending = true;
                self.start_fun(out);
            }
            _ => {}
        }
    }

    fn toggle_pause(&mut self, out: &mut Vec<Output>) {
        let paused = !self.brain.is_paused();
        self.brain.set_paused(paused);
        if paused && self.brain.state() == BrainState::Stunt {
            self.cancel_stunt();
            self.brain.roam();
        }
        if paused {
            self.leave_activity(out);
            self.fun_pending = false;
            self.queue.clear();
            if self.brain.state() == BrainState::Idle {
                self.hide_bubble(out);
            }
        }
    }

    fn show_requested(&mut self, out: &mut Vec<Output>) {
        self.brain.note_activity();
        if self.user_hidden {
            self.user_hidden = false;
            self.sync_visibility(out);
        } else if self.brain.state() == BrainState::Sleeping {
            self.wake(out);
        }
    }

    fn apply_settings(&mut self, settings: Settings, out: &mut Vec<Output>) {
        let new = settings.clamped();
        let old = std::mem::replace(&mut self.settings, new.clone());
        out.push(Output::SaveSettings(new.clone()));
        if new.hotkey != old.hotkey {
            out.push(Output::ApplyHotkey(new.hotkey.clone()));
        }
        if new.launch_on_startup != old.launch_on_startup {
            out.push(Output::ApplyAutostart(new.launch_on_startup));
        }
        if new.free_roam != old.free_roam {
            if self.brain.state() == BrainState::Stunt {
                // Like the menu's toggle: the switch ends any stunt or climb at once.
                self.cancel_stunt();
                self.brain.roam();
            }
            self.change_roam_mode(out);
        }
        if new.scale_override != old.scale_override {
            self.leave_activity(out);
            self.body.set_scale_override(new.scale_override);
        }
        self.brain.apply_settings(&new);
        self.companion.apply_settings(&new);
        self.sync_visibility(out);
    }

    fn quit(&mut self, out: &mut Vec<Output>) {
        self.quitting = true;
        self.state.bond = self.bond.data().clone();
        out.push(Output::SaveState(self.state.clone()));
        out.push(Output::SaveSettings(self.settings.clone()));
        if self.scene_sent.take().is_some() {
            out.push(Output::HideActivity);
        }
        out.push(Output::Exit);
    }

    // ------------------------------------------------------------ episodes -----------

    fn ask_question(&mut self, user_initiated: bool, out: &mut Vec<Output>) {
        if self.content.questions.is_empty() {
            return;
        }
        let index = self
            .content
            .pick_question(&mut self.rng, &self.state.recent_questions);
        self.content
            .remember_question(&mut self.state.recent_questions, index);
        self.state_dirty = true;
        let presented = self.content.present_question(index, &mut self.rng);
        let hint = if presented.category == QuestionCategory::Trivia {
            lines::TRIVIA_HINT
        } else {
            lines::QUESTION_HINT
        };
        let model = PanelModel {
            title: presented.text.clone(),
            hint: hint.to_owned(),
            chips: presented
                .choices
                .iter()
                .map(|c| ChipItem::new(c.clone(), ""))
                .collect(),
            anchor: self.above_head(0),
        };
        self.open_panel(model, Panel::Question(presented), out);
        let gain = if user_initiated {
            1.0
        } else {
            SPONTANEOUS_GAIN
        };
        self.play(Sound::Curious, gain, out);
    }

    fn offer_gifts(&mut self, out: &mut Vec<Output>) {
        let gifts = self.content.pick_gifts(&mut self.rng);
        if gifts.is_empty() {
            return;
        }
        let (found, total) = self.favorites_progress();
        let model = PanelModel {
            title: lines::gift_panel_title(found, total),
            hint: lines::GIFT_PANEL_HINT.to_owned(),
            chips: gifts
                .iter()
                .map(|&i| {
                    let g = &self.content.gifts[i];
                    ChipItem::new(g.name.clone(), g.description.clone())
                })
                .collect(),
            anchor: self.above_head(0),
        };
        self.open_panel(model, Panel::Gifts(gifts), out);
        self.play(Sound::Curious, 1.0, out);
    }

    fn open_panel(&mut self, model: PanelModel, panel: Panel, out: &mut Vec<Output>) {
        self.brain
            .enter(BrainState::Asking, Some(brain::QUESTION_TIMEOUT_MS));
        // The panel sits above Rocky's head, where the bubble would be.
        self.hide_bubble(out);
        out.push(Output::ShowPanel(model));
        self.panel = Some(panel);
    }

    fn say_quote(&mut self, out: &mut Vec<Output>) {
        if self.content.quotes.is_empty() {
            return;
        }
        let index = self
            .content
            .pick_quote(&mut self.rng, &self.state.recent_quotes);
        self.content
            .remember_quote(&mut self.state.recent_quotes, index);
        self.state_dirty = true;
        let quote = self.content.quotes[index].clone();
        self.brain.quote(quote.emotion);
        self.show_bubble(quote.text, Some(brain::QUOTE_MS - 500), out);
        if let Some(sound) = quote.emotion.sound() {
            self.play(sound, SPONTANEOUS_GAIN, out);
        }
    }

    /// Say `line` now, waking Rocky if needed.
    fn perform(&mut self, line: Line, out: &mut Vec<Output>) {
        self.brain.react(line.emotion, line.ms);
        self.show_bubble(line.text, Some(line.ms.saturating_sub(500).max(1)), out);
        if let Some(sound) = line.emotion.sound() {
            self.play(sound, line.gain, out);
        }
    }

    /// Say `line` now unless Rocky is busy with the user (then right after); nothing while
    /// he is hidden (the shell's `Notify` carries the news).
    fn announce(&mut self, line: Line, out: &mut Vec<Output>) {
        if self.hidden_any() || !self.has_monitors {
            return;
        }
        match self.brain.state() {
            BrainState::Asking
            | BrainState::Dragged
            | BrainState::Intro
            | BrainState::Stunt
            | BrainState::Activity => {
                self.queue.push_back(line);
            }
            _ => self.perform(line, out),
        }
    }

    /// Queue the bond's celebrations (streak, level-up, new trophies) after the reaction
    /// that earned them.
    fn celebrate(&mut self, outcome: BondOutcome, out: &mut Vec<Output>) {
        self.state.bond = self.bond.data().clone();
        self.state_dirty = true;
        if let Some(n) = outcome.streak {
            self.queue.push_back(Line::new(
                lines::streak(n),
                AnimState::Excited,
                1.0,
                brain::REACT_MS,
            ));
        }
        if let Some(level) = outcome.level_up {
            out.push(Output::Notify {
                title: "Friendship level up!".to_owned(),
                body: format!("You and Rocky: {}", self.bond.tray_title()),
            });
            self.queue.push_back(Line::new(
                FriendshipBond::level_up_message(level),
                AnimState::Excited,
                1.0,
                brain::REACT_MS + 1_000,
            ));
        }
        for id in self.newly_earned_trophies() {
            self.queue.push_back(Line::new(
                lines::trophy_unlocked(bond::trophy_name(id)),
                AnimState::Excited,
                1.0,
                brain::REACT_MS,
            ));
        }
    }

    /// Mark (and persist) every trophy the bond earned that is not unlocked yet; returns
    /// the new ones in shelf order.
    fn newly_earned_trophies(&mut self) -> Vec<TrophyId> {
        let new: Vec<TrophyId> = bond::earned_trophies(self.bond.data(), self.favorites_total)
            .into_iter()
            .filter(|id| !self.state.unlocked_trophies.contains(id))
            .collect();
        if !new.is_empty() {
            self.state.unlocked_trophies.extend(&new);
            self.state_dirty = true;
        }
        new
    }

    /// End a stunt or a climb onto the ship (the body drops the prop at once).
    fn cancel_stunt(&mut self) {
        self.ship_climb = None;
        self.body.command(BodyCommand::CancelStunt);
    }

    // ------------------------------------------------------------ the ship -----------

    fn open_ship(&mut self, out: &mut Vec<Output>) {
        self.brain.note_activity();
        let model = self.ship_model();
        out.push(Output::ShowShip(model.clone()));
        if !self.ship_open {
            self.ship_open = true;
            self.ship_visit_ms = self.rng.u32(SHIP_FIRST_VISIT_MS);
        }
        self.ship_sent = Some(model);
    }

    /// The shell reports the ship window at `rect`: `opened` (shown or restored) or moved.
    /// A move of a ship the core thinks is closed is ignored (a minimized window moves
    /// off-screen on Windows).
    fn ship_shown(&mut self, rect: IRect, opened: bool) {
        if !opened && !self.ship_open {
            return;
        }
        if !self.ship_open {
            self.ship_open = true;
            self.ship_visit_ms = self.rng.u32(SHIP_FIRST_VISIT_MS);
        }
        if self.ship_rect != Some(rect) {
            if let Some(from) = self.ship_rect.filter(|_| !opened) {
                let from = self.ship_move.map_or(from, |m| m.from);
                self.ship_move = Some(ShipMove { from, quiet_ms: 0 });
            }
            self.ship_rect = Some(rect);
            self.body.command(BodyCommand::SetShipRect(Some(rect)));
        }
    }

    fn ship_minimized(&mut self, out: &mut Vec<Output>) {
        if !self.ship_open && self.ship_rect.is_none() {
            return;
        }
        let was_on = self.body.is_on_ship();
        self.ship_open = false;
        self.ship_rect = None;
        self.ship_sent = None;
        self.ship_move = None;
        self.body.command(BodyCommand::SetShipRect(None));
        if self.ship_climb.take().is_some() && self.brain.state() == BrainState::Stunt {
            self.brain.roam();
        }
        self.ship_drop_pending = was_on;
        out.push(Output::HideShip);
    }

    /// He fell back to the taskbar because the ship was minimized under him.
    fn ship_drop(&mut self, out: &mut Vec<Output>) {
        let state = self.brain.state();
        let calm = state.is_free()
            || matches!(
                state,
                BrainState::Sleeping
                    | BrainState::Reacting
                    | BrainState::Quoting
                    | BrainState::Greeting
                    | BrainState::Thinking
            );
        if calm && !self.hidden_any() {
            self.brain.react(AnimState::Happy, brain::DROP_REACT_MS);
            self.show_bubble(lines::SHIP_DROP, Some(brain::DROP_REACT_MS), out);
        }
    }

    /// "Call Rocky": climb aboard, or wave when already there.
    fn call_rocky(&mut self, out: &mut Vec<Output>) {
        if self.held || !self.has_monitors {
            return;
        }
        self.brain.note_activity();
        if self.user_hidden {
            self.user_hidden = false;
            self.sync_visibility(out);
        }
        if self.hidden_any() || !self.leave_for(Errand::CallToShip, out) {
            return;
        }
        if self.body.is_on_ship() {
            if self.brain.state() == BrainState::Stunt {
                self.cancel_stunt();
            }
            self.close_panel(out);
            self.brain
                .enter(BrainState::Greeting, Some(brain::GREETING_MS));
            self.show_bubble(lines::SHIP_ALREADY_ABOARD, Some(brain::GREETING_MS), out);
            self.play(Sound::Greeting, 1.0, out);
        } else if self.ship_climb.is_some() {
            self.show_bubble(lines::SHIP_ON_THE_WAY, Some(2_500), out);
        } else if self.settings.free_roam {
            self.show_bubble(lines::SHIP_FREE_ROAM, Some(4_000), out);
            self.play(Sound::Curious, 1.0, out);
        } else if self.ship_open && self.body.can_board_ship() {
            self.start_ship_climb(1.0, out);
        } else if self.ship_open {
            self.show_bubble(lines::SHIP_OUT_OF_REACH, Some(4_000), out);
            self.play(Sound::Curious, 1.0, out);
        }
    }

    /// Head for the ship: walk under it, build a ladder and climb aboard.
    fn start_ship_climb(&mut self, gain: f32, out: &mut Vec<Output>) {
        if self.brain.state() == BrainState::Stunt {
            self.cancel_stunt();
        }
        self.close_panel(out);
        self.brain
            .enter(BrainState::Stunt, Some(brain::SHIP_CLIMB_TIMEOUT_MS));
        self.locomotion = None;
        self.ship_climb = Some(gain);
        self.body.command(BodyCommand::ClimbToShip);
        let text = if gain >= 1.0 {
            lines::SHIP_COMING
        } else {
            lines::SHIP_VISIT
        };
        self.show_bubble(text, Some(3_000), out);
        self.play(Sound::Thinking, gain, out);
    }

    /// Now and then a roaming Rocky visits his open ship by himself (not while the human
    /// focuses, and never in Free Roam).
    fn maybe_visit_ship(&mut self, dt_ms: u32, out: &mut Vec<Output>) {
        let ready = self.ship_open
            && self.ship_rect.is_some()
            && !self.settings.free_roam
            && !self.hidden_any()
            && !self.companion.is_focusing()
            && self.brain.state() == BrainState::Roaming
            && !self.body.is_on_ship()
            && self.body.can_board_ship();
        if !ready {
            return;
        }
        self.ship_visit_ms = self.ship_visit_ms.saturating_sub(dt_ms);
        if self.ship_visit_ms == 0 {
            self.ship_visit_ms = self.rng.u32(SHIP_VISIT_MS);
            self.start_ship_climb(SPONTANEOUS_GAIN, out);
        }
    }

    /// A trophy alcove was clicked: Rocky's proud quote and a happy chord (a wave from the
    /// taskbar if he is not aboard), or a curious hint for a locked one.
    fn trophy_clicked(&mut self, id: TrophyId, out: &mut Vec<Output>) {
        if self.held || !self.has_monitors {
            return;
        }
        self.brain.note_activity();
        if self.user_hidden {
            self.user_hidden = false;
            self.sync_visibility(out);
        }
        if self.hidden_any() {
            return;
        }
        let ms = brain::REACT_MS + 1_000;
        let (text, emotion, sound) = if self.state.unlocked_trophies.contains(&id) {
            let emotion = if self.body.is_on_ship() {
                AnimState::Happy
            } else {
                AnimState::Greeting
            };
            (bond::trophy_quote(id).to_owned(), emotion, Sound::Happy)
        } else {
            let hint = lines::trophy_locked(bond::trophy_hint(id));
            (hint, AnimState::Curious, Sound::Curious)
        };
        if !matches!(self.brain.state(), BrainState::Stunt | BrainState::Activity) {
            // Mid-stunt, mid-climb or mid-show he answers without letting go.
            self.close_panel(out);
            self.brain.react(emotion, ms);
        }
        self.show_bubble(text, Some(ms - 500), out);
        self.play(sound, 1.0, out);
    }

    // ------------------------------------------------------------ activities ---------

    /// Play `kind` now, because the human asked for it. False when it cannot start: Rocky
    /// is hidden, held or still putting something away, or it needs his ship and the ship
    /// is not open within reach.
    pub fn start_activity(&mut self, kind: ActivityKind, out: &mut Vec<Output>) -> bool {
        if self.quitting || (kind.needs_ship() && !self.ship_in_reach()) {
            return false;
        }
        self.brain.note_activity();
        let started = self.begin(kind, 1.0, out);
        self.sync(out);
        started
    }

    /// Rocky can get to his ship (or is there already).
    fn ship_in_reach(&self) -> bool {
        let roof = self.ship_open && self.ship_rect.is_some();
        roof && (self.body.is_on_ship() || self.body.can_board_ship() || self.settings.free_roam)
    }

    /// What the director gets to know. `events` are this tick's.
    fn senses<'a>(&self, dt_ms: u32, events: &'a [BodyEvent]) -> Senses<'a> {
        let (foot, anim) = self.body.pose();
        Senses {
            dt_ms,
            now_ms: self.now_ms,
            utc_offset_min: self.utc_offset_min,
            foot,
            dir: anim.dir,
            mode: self.body.mode(),
            scale: self.body.scale().max(1),
            on_ship: self.body.is_on_ship(),
            can_board: self.body.can_board_ship(),
            ship: self.ship_rect,
            // Without monitors nothing is ever played.
            monitor: self
                .stage
                .unwrap_or_else(|| Monitor::with_bottom_taskbar(IRect::default(), 0, 96)),
            cursor: self.cursor,
            cursor_still_ms: self.cursor_still_ms,
            events,
        }
    }

    /// Note which monitor Rocky is on. Inside its taskbar he is below its edge, where the
    /// next monitor may begin: he still belongs to the one above.
    fn find_stage(&mut self) {
        let (foot, _) = self.body.pose();
        let depth = 96.0 * self.body.scale().max(1) as f32;
        let sunk = self.director.is_running()
            && self.stage.is_some_and(|m| {
                let (b, floor) = (m.bounds, m.floor_y() as f32);
                let inside = foot.x >= b.left as f32 && foot.x <= b.right as f32;
                inside && foot.y >= floor && foot.y <= floor + depth
            });
        if !sunk {
            self.stage =
                nearest_monitor_index(&self.monitors, foot.round()).map(|i| self.monitors[i]);
        }
    }

    /// The stage is free: Rocky is visible, in nobody's hand, and nothing of the last
    /// activity is left.
    fn is_stage_clear(&self) -> bool {
        self.is_visible()
            && !self.held
            && !self.director.is_running()
            && !self.director.is_stowing()
    }

    /// He may turn this impulse into an activity.
    fn is_playful(&self) -> bool {
        self.director.is_rested() && !self.settings.free_roam && self.is_stage_clear()
    }

    /// Start `kind` now, whatever calm thing Rocky is doing.
    fn begin(&mut self, kind: ActivityKind, gain: f32, out: &mut Vec<Output>) -> bool {
        self.stage_with(|director, s| director.start(kind, gain, s), out)
    }

    fn stage_with(
        &mut self,
        start: impl FnOnce(&mut Director, &Senses) -> bool,
        out: &mut Vec<Output>,
    ) -> bool {
        if !self.is_stage_clear() {
            return false;
        }
        self.find_stage();
        if self.settings.free_roam {
            self.body.set_free_roam(false);
            self.grounded = true;
        }
        let s = self.senses(0, &[]);
        if !start(&mut self.director, &s) {
            self.float_again();
            return false;
        }
        if self.brain.state() == BrainState::Stunt {
            self.cancel_stunt();
        }
        self.close_panel(out);
        self.brain.enter(BrainState::Activity, None);
        self.body.command(BodyCommand::Stop);
        self.locomotion = None;
        true
    }

    /// Back to Free Roam after an activity that needed the floor.
    fn float_again(&mut self) {
        if std::mem::take(&mut self.grounded) {
            self.body.set_free_roam(self.settings.free_roam);
        }
    }

    /// `settings.free_roam` was switched.
    fn change_roam_mode(&mut self, out: &mut Vec<Output>) {
        if self.leave_activity(out) {
            self.body.set_free_roam(self.settings.free_roam);
        } else {
            self.grounded = true; // once he is out of the taskbar
        }
    }

    /// Advance the running activity and whatever is still being put away.
    fn direct(&mut self, dt_ms: u32, events: &[BodyEvent], out: &mut Vec<Output>) {
        self.cursor_still_ms = self.cursor_still_ms.saturating_add(dt_ms);
        self.knocks.since_ms = self.knocks.since_ms.saturating_add(dt_ms);
        self.contact_gap_ms = self.contact_gap_ms.saturating_sub(dt_ms);
        self.watch_gap_ms = self.watch_gap_ms.saturating_sub(dt_ms);
        self.director.rest(dt_ms);
        if self.companion.is_focusing() {
            self.domino_ms = self.domino_ms.saturating_sub(dt_ms);
        }
        if let Some(m) = &mut self.ship_move {
            m.quiet_ms = m.quiet_ms.saturating_add(dt_ms);
            if m.quiet_ms >= VALET_FORGET_MS {
                self.ship_move = None;
            }
        }
        self.find_stage();
        let s = self.senses(dt_ms, events);
        let mut cues = Vec::new();
        self.director.tick(&s, &mut cues);
        self.follow(cues, out);
    }

    fn follow(&mut self, cues: Vec<Cue>, out: &mut Vec<Output>) {
        for cue in cues {
            match cue {
                Cue::Body(cmd) => self.body.command(cmd),
                Cue::Say(text, ms) => self.show_bubble(text, Some(ms), out),
                Cue::Sound(sound, gain) => self.play(sound, gain, out),
                Cue::Done(kind) => self.activity_done(kind, out),
            }
        }
    }

    /// The director is through with Rocky.
    fn activity_done(&mut self, kind: ActivityKind, out: &mut Vec<Output>) {
        if kind == ActivityKind::ValetParking {
            // Moves during the show were part of it.
            self.ship_move = None;
        }
        self.float_again();
        self.locomotion = None;
        let nap = std::mem::take(&mut self.nap_after);
        if self.brain.state() == BrainState::Activity {
            if self.held {
                self.brain.enter(BrainState::Dragged, None);
            } else if nap && self.errand.is_none() && self.companion.is_focusing() {
                self.brain.enter(BrainState::Sleeping, None);
            } else {
                self.brain.roam();
            }
        }
        match self.errand.take() {
            Some(Errand::Click) => self.click(out),
            Some(Errand::Menu(cmd)) => self.menu(cmd, out),
            Some(Errand::CallToShip) => self.call_rocky(out),
            None => {}
        }
    }

    /// End the running activity; its props fold themselves away. False while Rocky still
    /// has to climb out of the taskbar (`activity_done` follows).
    fn leave_activity(&mut self, out: &mut Vec<Output>) -> bool {
        if !self.director.is_running() {
            return true;
        }
        self.hide_bubble(out);
        let s = self.senses(0, &[]);
        let mut cues = Vec::new();
        let how = self.director.interrupt(&s, &mut cues);
        self.follow(cues, out);
        if how == Interrupted::ClimbingOut {
            self.nap_after = false;
            return false;
        }
        self.release();
        true
    }

    /// [`Pet::leave_activity`] to do `errand` next: now (true), or once he climbed out.
    fn leave_for(&mut self, errand: Errand, out: &mut Vec<Output>) -> bool {
        let free = self.leave_activity(out);
        self.errand = (!free).then_some(errand);
        free
    }

    /// The human's hand (or a new monitor layout) takes Rocky out of his activity.
    fn snatch_from_activity(&mut self, out: &mut Vec<Output>) {
        if !self.director.is_running() {
            return;
        }
        let s = self.senses(0, &[]);
        let mut cues = Vec::new();
        self.director.snatch(&s, &mut cues);
        self.follow(cues, out);
        self.release();
    }

    /// Nothing is played and nothing is shown any more, at once (hidden, fullscreen).
    fn clear_stage(&mut self, out: &mut Vec<Output>) {
        let mut cues = Vec::new();
        self.director.clear(&mut cues);
        self.follow(cues, out);
        self.fun_pending = false;
        self.release();
    }

    /// Rocky is nobody's actor any more.
    fn release(&mut self) {
        self.nap_after = false;
        self.errand = None;
        self.float_again();
        self.locomotion = None;
        if self.brain.state() == BrainState::Activity {
            if self.held {
                self.brain.enter(BrainState::Dragged, None);
            } else {
                self.brain.roam();
            }
        }
    }

    /// Start whatever is due: first what the human asked for, then Rocky's own ideas.
    fn maybe_start_activity(&mut self, out: &mut Vec<Output>) {
        let state = self.brain.state();
        if state != BrainState::Sleeping {
            self.bedtime = false;
        }
        if !self.is_stage_clear() || !self.queue.is_empty() {
            return;
        }
        if state.is_free() {
            if self.start_fun(out) {
                return;
            }
            if let Some(break_time) = self.cascade_due.take()
                && self.stage_with(|d, s| d.tip_dominoes(1.0, break_time, s), out)
            {
                return;
            }
        }
        // A nap he took by himself ends for something worth getting up for.
        let napping = state == BrainState::Sleeping && !self.bedtime;
        if !(state == BrainState::Roaming || napping) || self.settings.free_roam {
            return;
        }
        if self.companion.is_focusing() {
            if self.domino_ms == 0 && self.director.dominoes() < MAX_DOMINOES {
                self.domino_ms = DOMINO_EVERY_MS;
                if self.stage_with(|d, s| d.place_domino(s), out) {
                    self.nap_after = napping;
                }
            }
            return;
        }
        if self.ship_was_parked() && self.ship_in_reach() {
            self.ship_move = None;
            self.begin(ActivityKind::ValetParking, SPONTANEOUS_GAIN, out);
        } else if self.human_is_away() {
            self.watch_gap_ms = WATCH_GAP_MS;
            self.begin(ActivityKind::NightWatch, SPONTANEOUS_GAIN, out);
        } else if state == BrainState::Roaming && self.cursor_invites() {
            self.contact_gap_ms = CONTACT_GAP_MS;
            self.begin(ActivityKind::CursorFirstContact, SPONTANEOUS_GAIN, out);
        }
    }

    /// "Do Something Fun!": surprise the human, if they asked for it.
    fn start_fun(&mut self, out: &mut Vec<Output>) -> bool {
        if !self.fun_pending || !self.is_stage_clear() {
            return false;
        }
        self.fun_pending = false;
        let kind = self.director.pick(self.ship_in_reach(), true);
        self.begin(kind, 1.0, out)
    }

    /// The ship window moved a good way and has come to rest.
    fn ship_was_parked(&self) -> bool {
        match (self.ship_move, self.ship_rect) {
            (Some(m), Some(now)) => {
                let by = now.top_left() - m.from.top_left();
                m.quiet_ms >= VALET_AFTER_MS && by.x.abs() + by.y.abs() >= VALET_MIN_PX
            }
            _ => false,
        }
    }

    fn human_is_away(&self) -> bool {
        let late = activities::is_late_night(self.now_ms, self.utc_offset_min);
        let idle = if late {
            WATCH_NIGHT_IDLE_MS
        } else {
            WATCH_IDLE_MS
        };
        self.cursor.is_some() && self.cursor_still_ms >= idle && self.watch_gap_ms == 0
    }

    /// The cursor just came to rest in the lower part of Rocky's monitor.
    fn cursor_invites(&self) -> bool {
        let (Some(at), Some(m)) = (self.cursor, self.stage) else {
            return false;
        };
        let low = m.work.bottom as f32 - m.work.height() as f32 * CONTACT_LOWER;
        let (x, y) = (at.x.round() as i32, at.y.round() as i32);
        self.director.is_rested()
            && self.contact_gap_ms == 0
            && CONTACT_PAUSE_MS.contains(&self.cursor_still_ms)
            && m.bounds.contains(IVec2::new(x, y))
            && at.y >= low
    }

    fn cursor_moved(&mut self, pos: Vec2) {
        if pos.is_finite() && self.cursor != Some(pos) {
            self.cursor = Some(pos);
            self.cursor_still_ms = 0;
        }
    }

    /// A knock on (or just above) the taskbar: part of the show, a push for the dominoes,
    /// or, three times in a row, an invitation to have a look inside.
    fn knock(&mut self, pos: Vec2, out: &mut Vec<Output>) {
        if !pos.is_finite() || !self.is_visible() || self.held {
            return;
        }
        if self.director.is_running() {
            self.director.knock(pos);
            return;
        }
        let state = self.brain.state();
        let reachable = state.is_free() || state == BrainState::Sleeping;
        if self.director.field().touched(pos) {
            self.brain.note_activity();
            if !(reachable && self.stage_with(|d, s| d.tip_dominoes(1.0, false, s), out)) {
                self.cascade_due = Some(false);
            }
            return;
        }
        let k = &mut self.knocks;
        let again = k.since_ms <= KNOCK_GAP_MS && k.at.distance(pos) <= KNOCK_NEAR_PX;
        k.count = if again { k.count + 1 } else { 1 };
        (k.at, k.since_ms) = (pos, 0);
        if k.count >= 3 {
            k.count = 0;
            if reachable && !self.companion.is_focusing() {
                self.brain.note_activity();
                self.begin(ActivityKind::CrawlspaceInspection, 1.0, out);
            }
        }
    }

    /// Show what is on stage now, if it changed.
    fn sync_scene(&mut self, out: &mut Vec<Output>) {
        let scene = if self.is_visible() {
            self.director.scene(&self.senses(0, &[]))
        } else {
            None
        };
        if scene != self.scene_sent {
            out.push(
                scene
                    .clone()
                    .map_or(Output::HideActivity, Output::ShowActivity),
            );
            self.scene_sent = scene;
        }
    }

    // ------------------------------------------------------------ petting ------------

    /// The cursor rubbed across Rocky.
    fn pet_stroke(&mut self, cursor: Vec2, out: &mut Vec<Output>) {
        if self.held || !self.has_monitors || self.hidden_any() || !cursor.is_finite() {
            return;
        }
        let pettable = matches!(
            self.brain.state(),
            BrainState::Roaming
                | BrainState::Idle
                | BrainState::Reacting
                | BrainState::Quoting
                | BrainState::Greeting
                | BrainState::Thinking
                | BrainState::Sleeping
        );
        if !pettable || !self.brain.stroke_ready() {
            return;
        }
        if self
            .last_stroke
            .is_some_and(|last| last.distance(cursor) < PET_STROKE_MIN_PX)
        {
            return;
        }
        self.last_stroke = Some(cursor);
        self.brain.note_activity();
        match self.brain.pet_stroke() {
            Some(PetPulse::Climax) => self.pet_climax(out),
            Some(PetPulse::Warm { step: 1, gain }) => {
                let text = lines::PET[self.rng.usize(..lines::PET.len())];
                self.perform(
                    Line::new(text, AnimState::Happy, gain, brain::REACT_MS),
                    out,
                );
            }
            Some(PetPulse::Warm { gain, .. }) => {
                // The swell: clap on, a little louder each step.
                self.brain.react(AnimState::Happy, brain::REACT_MS);
                self.play(Sound::Happy, gain, out);
            }
            None => {}
        }
    }

    /// The petting climax: a big excited reaction and the pet's bond credit (cooldown
    /// permitting).
    fn pet_climax(&mut self, out: &mut Vec<Output>) {
        let line = Line::new(
            lines::PET_CLIMAX,
            AnimState::Excited,
            brain::PET_CLIMAX_GAIN,
            brain::REACT_MS + brain::PET_GLOW_HOLD_MS,
        );
        self.perform(line, out);
        let outcome = self.bond.record_pet();
        self.celebrate(outcome, out);
    }

    fn play_queue(&mut self, out: &mut Vec<Output>) {
        if self.hidden_any() || !self.brain.state().is_free() {
            return;
        }
        if let Some(line) = self.queue.pop_front() {
            self.perform(line, out);
        }
    }

    // ------------------------------------------------------------ updates ------------

    /// "Check for updates": the human asked, so Rocky shows up to answer.
    fn check_for_updates(&mut self, out: &mut Vec<Output>) {
        out.push(Output::CheckForUpdates);
        self.brain.note_activity();
        if self.user_hidden {
            self.user_hidden = false;
            self.sync_visibility(out);
        }
        self.leave_activity(out);
        self.close_panel(out);
        if self.brain.state() == BrainState::Asking {
            self.brain.roam();
        }
        self.say_update(updates::CHECKING.to_owned(), AnimState::Curious, 0.6, out);
    }

    fn update_news(&mut self, news: UpdateNews, out: &mut Vec<Output>) {
        if matches!(news, UpdateNews::Updated { .. }) {
            self.update_pending = Some(news);
            return;
        }
        let (text, emotion) = updates::line(&news);
        self.say_update(text, emotion, 1.0, out);
    }

    fn say_update(&mut self, text: String, emotion: AnimState, gain: f32, out: &mut Vec<Output>) {
        self.announce(Line::new(text, emotion, gain, UPDATE_LINE_MS), out);
    }

    /// The one line after an update, said when it disturbs nobody.
    fn maybe_tell_update(&mut self, out: &mut Vec<Output>) {
        if self.update_pending.is_none()
            || self.is_quiet()
            || self.companion.is_focusing()
            || self.bubble.is_some()
            || !self.queue.is_empty()
            || !self.brain.state().is_free()
        {
            return;
        }
        if let Some(news) = self.update_pending.take() {
            let (text, emotion) = updates::line(&news);
            self.say_update(text, emotion, SPONTANEOUS_GAIN, out);
        }
    }

    // ------------------------------------------------------------ outputs ------------

    /// `lift` 1x px above the head of a standing Rocky (or wherever his voice comes from).
    fn above_head(&self, lift: i32) -> IVec2 {
        if let Some(at) = self.director.speaks_from() {
            return at.round();
        }
        let (foot, _) = self.body.pose();
        let scale = self.body.scale().max(1);
        head_anchor(foot.round(), scale) - IVec2::new(0, lift * scale as i32)
    }

    /// How far his pose, and whatever he holds up, reaches above his head (1x px).
    fn lift(&self) -> i32 {
        self.shown().state.reach_1x() + self.director.bubble_lift()
    }

    fn show_bubble(&mut self, text: impl Into<String>, ms: Option<u32>, out: &mut Vec<Output>) {
        if self.hidden_any() || !self.has_monitors {
            return;
        }
        let text = text.into();
        let lift = self.lift();
        let anchor = self.above_head(lift);
        out.push(Output::ShowBubble {
            text: text.clone(),
            anchor,
        });
        self.bubble = Some(Bubble {
            text,
            anchor,
            lift,
            ms_left: ms,
        });
    }

    fn hide_bubble(&mut self, out: &mut Vec<Output>) {
        if self.bubble.take().is_some() {
            out.push(Output::HideBubble);
        }
    }

    fn close_panel(&mut self, out: &mut Vec<Output>) {
        if self.panel.take().is_some() {
            out.push(Output::HidePanel);
        }
    }

    fn tick_bubble(&mut self, dt_ms: u32, out: &mut Vec<Output>) {
        let Some(lift) = self.bubble.as_ref().map(|b| b.lift.max(self.lift())) else {
            return;
        };
        let head = self.above_head(lift);
        let Some(bubble) = &mut self.bubble else {
            return;
        };
        bubble.lift = lift;
        if let Some(ms) = bubble.ms_left {
            let left = ms.saturating_sub(dt_ms);
            if left == 0 {
                self.bubble = None;
                out.push(Output::HideBubble);
                return;
            }
            bubble.ms_left = Some(left);
        }
        let moved = (head.x - bubble.anchor.x).abs() + (head.y - bubble.anchor.y).abs();
        if moved > BUBBLE_FOLLOW_PX {
            bubble.anchor = head;
            out.push(Output::ShowBubble {
                text: bubble.text.clone(),
                anchor: head,
            });
        }
    }

    fn play(&mut self, sound: Sound, gain: f32, out: &mut Vec<Output>) {
        if self.settings.muted || self.hidden_any() {
            return;
        }
        out.push(Output::PlaySound {
            sound,
            gain: gain.clamp(0.0, 1.0),
        });
    }

    fn hidden_any(&self) -> bool {
        self.user_hidden || (self.fullscreen && self.settings.fullscreen_auto_hide)
    }

    /// Hold check-ins: asleep, hidden, paused or behind a fullscreen app.
    fn is_quiet(&self) -> bool {
        self.hidden_any() || self.brain.is_paused() || self.brain.state() == BrainState::Sleeping
    }

    /// Enter or leave `Hidden` when the user or a fullscreen app changed visibility.
    fn sync_visibility(&mut self, out: &mut Vec<Output>) {
        let hide = self.hidden_any();
        let hidden = self.brain.state() == BrainState::Hidden;
        if hide && !hidden {
            if self.held {
                self.held = false;
                let (foot, _) = self.body.pose();
                self.body.command(BodyCommand::DragEnd { cursor: foot });
            }
            if self.brain.state() == BrainState::Stunt {
                self.cancel_stunt();
            }
            self.clear_stage(out);
            self.landing_ms = None;
            self.close_panel(out);
            self.hide_bubble(out);
            self.brain.enter(BrainState::Hidden, None);
            self.sync_prop(out);
            self.sync_scene(out);
        } else if !hide && hidden {
            self.brain.note_activity();
            if self.state.first_run {
                // The intro never got its turn (hidden at start): play it now.
                self.brain.enter(BrainState::Intro, Some(brain::INTRO_MS));
                if self.awake {
                    self.start_intro(out);
                }
            } else {
                self.brain.roam();
            }
        }
    }

    fn sync_prop(&mut self, out: &mut Vec<Output>) {
        let want = if self.hidden_any() {
            None
        } else {
            self.body.active_prop()
        };
        if want != self.prop_shown {
            out.push(want.map_or(Output::HideProp, Output::ShowProp));
            self.prop_shown = want;
        }
    }

    /// Roam while roaming, stand still while talking, sleeping, paused or hidden; drags and
    /// stunts run the body themselves.
    fn sync_body(&mut self) {
        if !self.has_monitors {
            return;
        }
        let want = match self.brain.state() {
            BrainState::Roaming => Some(Locomotion::Roam),
            BrainState::Dragged | BrainState::Stunt | BrainState::Activity => None,
            _ => Some(Locomotion::Stop),
        };
        match want {
            Some(w) if self.locomotion != Some(w) => {
                self.body.command(match w {
                    Locomotion::Roam => BodyCommand::Roam,
                    Locomotion::Stop => BodyCommand::Stop,
                });
                self.locomotion = Some(w);
            }
            Some(_) => {}
            None => self.locomotion = None,
        }
    }

    fn tray(&self) -> Output {
        Output::UpdateTray {
            visible: !self.user_hidden,
            muted: self.settings.muted,
            paused: self.brain.is_paused(),
            focus_label: self.companion.focus_label(),
            bond_title: self.bond.tray_title(),
            hotkey: self.settings.hotkey.clone(),
        }
    }

    fn desired_hz(&self) -> u32 {
        // In the quiet stretches of a night watch nothing moves either.
        let resting = !self.director.is_animating()
            && matches!(
                self.brain.state(),
                BrainState::Sleeping | BrainState::Idle | BrainState::Activity
            );
        if self.has_monitors && (self.hidden_any() || resting) {
            LOW_POWER_HZ
        } else {
            AWAKE_HZ
        }
    }

    /// Send what changed since the shell was last told: body mode, the prop, volume, tray,
    /// timer rate, the petting sparkle, the open ship, and a `SaveState` when something
    /// worth keeping changed.
    fn sync(&mut self, out: &mut Vec<Output>) {
        if self.brain.state() != BrainState::Activity && self.director.is_running() {
            // Something else took Rocky: nobody is left to play this.
            self.snatch_from_activity(out);
            self.locomotion = None;
        }
        self.sync_body();
        // Whatever ended a stunt or a climb (a drag, a nap, a hidden Rocky, Free Roam, the
        // ship going away) takes its prop down in the same breath.
        self.sync_prop(out);
        self.sync_scene(out);
        let sparkle = if self.hidden_any() {
            0.0
        } else {
            quantize_sparkle(self.brain.pet_sparkle())
        };
        if sparkle != self.sparkle_sent {
            out.push(Output::SetPetSparkle(sparkle));
            self.sparkle_sent = sparkle;
        }
        if self.ship_open {
            let model = self.ship_model();
            if self.ship_sent.as_ref() != Some(&model) {
                out.push(Output::UpdateShip(model.clone()));
                self.ship_sent = Some(model);
            }
        }
        if self.started {
            let volume = self.settings.effective_volume();
            if self.volume_sent != Some(volume) {
                out.push(Output::SetMasterVolume(volume));
                self.volume_sent = Some(volume);
            }
            let tray = self.tray();
            if self.tray_sent.as_ref() != Some(&tray) {
                out.push(tray.clone());
                self.tray_sent = Some(tray);
            }
            let hz = self.desired_hz();
            if self.hz_sent != Some(hz) {
                out.push(Output::SetTimerHz(hz));
                self.hz_sent = Some(hz);
            }
        }
        if self.state_dirty {
            self.state_dirty = false;
            self.state.bond = self.bond.data().clone();
            out.push(Output::SaveState(self.state.clone()));
        }
    }
}

/// `level` rounded to [`SPARKLE_STEP`] and clamped into 0.0..=1.0.
fn quantize_sparkle(level: f32) -> f32 {
    if !level.is_finite() || level <= 0.0 {
        return 0.0;
    }
    ((level / SPARKLE_STEP).round() * SPARKLE_STEP).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor() -> Monitor {
        Monitor::with_bottom_taskbar(IRect::from_xywh(0, 0, 1920, 1080), 48, 96)
    }

    fn pet(first_run: bool) -> Pet<ScriptedBody> {
        let state = PersistedState {
            first_run,
            ..Default::default()
        };
        Pet::with_body(Settings::default(), state, 7, ScriptedBody::default())
    }

    fn run(pet: &mut Pet<ScriptedBody>, input: Input) -> Vec<Output> {
        let mut out = Vec::new();
        pet.handle(input, &mut out);
        out
    }

    fn tick(pet: &mut Pet<ScriptedBody>, now_ms: u64) -> Vec<Output> {
        run(pet, Input::Tick { dt_ms: 33, now_ms })
    }

    #[test]
    fn follows_the_protocol() {
        let mut pet = pet(false);
        assert!(run(&mut pet, Input::MonitorsChanged(vec![monitor()])).is_empty());
        let first = tick(&mut pet, 1_765_000_000_000);
        assert!(first.contains(&Output::ApplyHotkey("Ctrl+Shift+R".into())));
        assert!(first.contains(&Output::ApplyAutostart(false)));
        assert!(first.contains(&Output::SetMasterVolume(0.7)));
        assert!(first.contains(&Output::SetTimerHz(AWAKE_HZ)));
        let moves: Vec<_> = first
            .iter()
            .filter(|o| matches!(o, Output::MoveAndRender { .. }))
            .collect();
        assert_eq!(moves.len(), 1);
        assert!(matches!(
            moves[0],
            Output::MoveAndRender { pos, visible: true, .. } if *pos == IVec2::new(960, 1032)
        ));
        let second = tick(&mut pet, 1_765_000_000_033);
        assert_eq!(second.len(), 1, "startup outputs are sent once: {second:?}");

        run(&mut pet, Input::HotkeyPressed);
        let hidden = tick(&mut pet, 1_765_000_000_066);
        assert!(
            hidden
                .iter()
                .any(|o| matches!(o, Output::MoveAndRender { visible: false, .. }))
        );

        let quit = run(&mut pet, Input::QuitRequested);
        assert_eq!(quit.last(), Some(&Output::Exit));
        assert!(matches!(&quit[0], Output::SaveState(s) if s.last_seen_epoch_s == 1_765_000_000));
        assert!(
            run(&mut pet, Input::RockyClick).is_empty(),
            "nothing after Exit"
        );
    }

    #[test]
    fn sparkle_levels_are_quantized() {
        assert_eq!(quantize_sparkle(0.0), 0.0);
        assert_eq!(quantize_sparkle(-1.0), 0.0);
        assert_eq!(quantize_sparkle(f32::NAN), 0.0);
        assert_eq!(quantize_sparkle(2.0), 1.0);
        assert!((quantize_sparkle(0.28) - 0.30).abs() < 1e-6);
        assert!((quantize_sparkle(0.84) - 0.85).abs() < 1e-6);
    }

    #[test]
    fn first_tick_without_monitors_is_invisible() {
        let mut pet = pet(true);
        let out = tick(&mut pet, 1_000);
        assert!(out.contains(&Output::MoveAndRender {
            pos: IVec2::ZERO,
            anim: AnimKey::default(),
            visible: false
        }));
        assert_eq!(pet.brain_state(), BrainState::Intro);
    }
}
