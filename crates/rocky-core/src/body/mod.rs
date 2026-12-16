//! Rocky's body: where he is and how he moves. **Owned by W1.**
//!
//! Phase 0 fixed the public API below (`Pet` in W2 drives it); everything behind it is W1's:
//! gravity + fixed-timestep integration, the multi-monitor taskbar floor walker (feet flush
//! on `Monitor::floor_y`), turning / falling at monitor edges, Free Roam (port of
//! engine.py's diagonal bounce), drag / drop / throw, and the ladder + zipline stunt.
//!
//! Positions are Rocky's **foot anchor** (see `anim::sprite_rect`), in physical pixels.
//!
//! # How it works
//! * Time: [`Body::step`] integrates in fixed `1 / 240` s substeps (`physics::PHYSICS_HZ`)
//!   with an integer accumulator, so the same inputs give the same life at any tick rate,
//!   and it never reads a clock. Every random choice comes from the seed given to
//!   [`Body::new`].
//! * What the mind wants (`Roam`, `Stop`, `WalkTo`) is kept apart from what the body is
//!   physically doing (standing, flying, held, stunting, free-roaming): a stopped Rocky
//!   thrown in the air still falls, and a roaming one resumes walking when he lands.
//! * Taskbar mode: each monitor's `work.bottom` is a floor. Rocky walks it at a constant
//!   speed facing SE or SW, pauses on engine.py's rhythm, turns at walls (outer edges, a
//!   side taskbar, a higher neighbour), steps over seams of at most a few px, and walks
//!   off ledges onto lower neighbours. In the air he follows gravity, bounces off walls and
//!   the top of the screen, and lands with a damped micro-bounce.
//! * Free Roam: `physics::FreeRoam`, a tick-exact port of engine.py, at 30 Hz.
//! * Stunt: `props::StuntRun` (build a ladder, climb it, ride a zipline), after which the
//!   ordinary gravity code drops him onto the floor.
//! * Ship: while Rocky's ship window is open ([`BodyCommand::SetShipRect`]) its top edge is
//!   a one-way floor in taskbar mode (`physics::Platform`): he lands on the hull roof from
//!   above, wanders on it (turning at its ends a few times, then walking off and falling
//!   back to the taskbar), rides along when the window moves, and drops when it is
//!   minimized. [`BodyCommand::ClimbToShip`] walks him under the hull, builds a ladder up to
//!   the roof and climbs aboard (`props::ShipClimbRun`).
//!   [`BodyCommand::DescendFromShip`] is the way back: a ladder unrolls from the roof and he
//!   climbs down it to the taskbar (`props::ShipDescentRun`).
//! * Activities (`mind::activities`): [`BodyCommand::Pose`] lets the mind place him exactly
//!   (sinking through a floor hatch, rolling in his pressure ball, drifting on a tether)
//!   with gravity off; [`BodyCommand::EndPose`], or any locomotion command, gives him back
//!   to physics where he is. [`BodyCommand::SetPace`] makes him walk briskly.
//! * Props never outlive what they are for: every interruption (a drag, `Stop`,
//!   `CancelStunt`, a teleport, Free Roam, new monitors, the ship going away) ends the stunt
//!   or climb, and [`Body::active_prop`] is `None` from that moment.

pub mod physics;
pub mod props;

use fastrand::Rng;

use crate::anim::{AnimKey, AnimState, Direction, sprite_rect};
use crate::geom::{BASE_DPI, IRect, IVec2, Monitor, Vec2, monitor_index_at, sprite_scale};
use crate::io::Prop;

use physics::{
    BOUNCE_FRICTION, BOUNCE_RESTITUTION, Bounds, FOOTSTEP_SUBSTEPS, FreeRoam, HEAD_ROOM_1X,
    IDLE_TICKS, MARGIN_1X, MAX_BOUNCES, MAX_STEP_MS, MAX_THROW_SPEED_1X, MIN_BOUNCE_SPEED_1X,
    PHYSICS_HZ, Platform, ROAM_TICKS, SETTLE_MS, STEP_UP_1X, SUBSTEPS_PER_ENGINE_TICK,
    THROW_WINDOW_MS, ThrowTracker, WALK_SPEED_1X, World, clamp_or_mid, roam_bounds, substeps,
    walk_range, walking_direction,
};
use props::{
    MIN_SHIP_CLIMB_1X, SHIP_EDGE_1X, ShipClimbRun, ShipClimbStage, ShipClimbStep, ShipDescentRun,
    ShipDescentStage, ShipDescentStep, StuntRun, StuntStep,
};

/// Chance that a roaming Rocky turns around when he resumes walking after a pause.
const TURN_AFTER_PAUSE: f32 = 0.3;
/// Chance that a roaming Rocky starts a stunt on his own instead of pausing.
const AUTO_STUNT_CHANCE: f32 = 0.05;
/// No autonomous stunt in the first half minute...
const FIRST_AUTO_STUNT_MS: u32 = 30_000;
/// ...nor within a minute of the last stunt.
const AUTO_STUNT_COOLDOWN_MS: u32 = 60_000;
/// Horizontal speeds below this (px/s) keep his facing.
const FACING_SPEED: f32 = 1.0;
/// After boarding (or landing on) the ship, a wandering Rocky turns at the hull's ends this
/// many times before he walks off one.
const SHIP_TURNS: std::ops::RangeInclusive<u8> = 1..=3;

/// What the mind asks the body to do.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BodyCommand {
    /// Wander on his own: walk the taskbar floor (or bounce around in Free Roam).
    Roam,
    /// Stand still where he is (gravity still applies), e.g. while talking or sleeping.
    Stop,
    /// Walk along the current floor until the foot anchor reaches `x`, then stop
    /// (emits [`BodyEvent::Arrived`]).
    WalkTo {
        x: i32,
    },
    /// Put the foot anchor at `foot` immediately (start-up, "show Rocky", tests).
    Teleport {
        foot: Vec2,
    },
    /// The user grabbed Rocky; `cursor` is where. He hangs from the grab point.
    DragStart {
        cursor: Vec2,
    },
    DragMove {
        cursor: Vec2,
    },
    /// The user let go; he keeps the recent cursor velocity (a throw) and falls.
    DragEnd {
        cursor: Vec2,
    },
    /// Build a Xenonite ladder, climb it, then ride a zipline back down to the floor.
    BuildStunt,
    /// Abandon a stunt (or a climb onto the ship) in progress: drop the prop and fall back
    /// to the floor.
    CancelStunt,
    /// The ship window's screen rectangle (`Some`), or `None` once it is minimized. In
    /// taskbar mode its top edge is a floor; a Rocky standing on it rides along when it
    /// moves and falls when it goes away.
    SetShipRect(Option<IRect>),
    /// Walk under the ship, build a Xenonite ladder up to its roof and climb aboard
    /// ([`BodyEvent::ShipBoarded`]), or [`BodyEvent::ShipClimbCancelled`] when there is no
    /// way up (no ship, Free Roam, held) or the climb is interrupted.
    ClimbToShip,
    /// Let a Xenonite ladder down from the hull roof and climb down it to the taskbar
    /// ([`BodyEvent::ShipLeft`]). Nothing happens unless he stands on the roof.
    DescendFromShip,
    /// Walking speed as a multiple of the usual stroll ([`PACE`] limits it), for errands.
    SetPace(f32),
    /// Put the foot anchor exactly at `foot`, weightless, looking like `mode` / `dir`, until
    /// the next `Pose` or [`BodyCommand::EndPose`]. Ignored while he is held.
    Pose {
        foot: Vec2,
        mode: AnimState,
        dir: Direction,
    },
    /// Give him back to physics where he is: he stands, or falls to the floor below.
    EndPose,
}

/// The range [`BodyCommand::SetPace`] accepts.
pub const PACE: std::ops::RangeInclusive<f32> = 0.25..=6.0;

/// What happened during a [`Body::step`], for the mind to react to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BodyEvent {
    /// Touched a floor after falling or being thrown; `speed` is the impact speed in px/s.
    Landed { speed: f32 },
    /// A `WalkTo` target was reached.
    Arrived,
    /// A foot touched the floor in the walk cycle (for `Sound::Step`).
    Footstep,
    /// Turned around at a screen or monitor edge.
    Turned,
    /// Moved onto another monitor (index into the last `set_monitors` list).
    MonitorChanged { index: usize },
    /// The stunt started climbing the finished ladder.
    ClimbStarted,
    /// The stunt left the ladder top on the zipline.
    ZipStarted,
    /// The stunt is over and Rocky is back on a floor.
    StuntFinished,
    /// The stunt's zipline ride ended normally (he let go at the far end); not sent for an
    /// abandoned stunt. `StuntFinished` follows once he lands.
    StuntCompleted,
    /// He climbed the ladder onto the ship's hull roof (the ladder is gone), or was already
    /// standing there when asked to climb.
    ShipBoarded,
    /// A `ClimbToShip` ended without boarding.
    ShipClimbCancelled,
    /// He climbed down from the ship and stands on the taskbar (the ladder is gone).
    ShipLeft,
}

/// What the mind last asked for.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Intent {
    Roam,
    Stop,
    WalkTo(f32),
}

/// What the body is physically doing.
#[derive(Clone, Debug, PartialEq)]
enum Phase {
    /// On a floor (taskbar mode, or between the stages of a stunt in Free Roam).
    Ground,
    /// In ballistic flight. `touched`: this flight already landed once (now bouncing).
    Air { bounces: u8, touched: bool },
    /// Held by the cursor; the foot anchor is `cursor + offset`.
    Dragged { offset: Vec2 },
    /// The Xenonite stunt.
    Stunt(StuntRun),
    /// Walking under the ship, building a ladder to it and climbing it.
    ShipClimb(ShipClimbRun),
    /// Letting a ladder down from the ship's roof and climbing down it.
    ShipDescent(ShipDescentRun),
    /// Placed by the mind ([`BodyCommand::Pose`]); gravity is off.
    Posed { mode: AnimState },
    /// engine.py's gravity-free diagonal roaming.
    Free,
}

/// The floor walker's engine.py rhythm: walk for a while, pause for a while.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Wander {
    paused: bool,
    /// Substeps left in this walk or pause.
    left: u32,
}

impl Wander {
    fn walking(rng: &mut Rng) -> Self {
        Self {
            paused: false,
            left: rng.u32(ROAM_TICKS) * SUBSTEPS_PER_ENGINE_TICK,
        }
    }

    fn pausing(rng: &mut Rng) -> Self {
        Self {
            paused: true,
            left: rng.u32(IDLE_TICKS) * SUBSTEPS_PER_ENGINE_TICK,
        }
    }
}

/// Result of trying to take one walking substep.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Walk {
    Moved,
    Blocked,
}

/// Rocky's physical state.
#[derive(Clone, Debug)]
pub struct Body {
    world: World,
    /// Index of the monitor Rocky is on (whose floor he stands on or falls towards).
    mon: usize,
    /// The monitor index last reported with `MonitorChanged` (or known to the mind).
    reported: Option<usize>,
    /// Has Rocky been put anywhere yet (first `set_monitors` or a `Teleport`)?
    placed: bool,
    scale_override: Option<u32>,
    free_roam: bool,
    rng: Rng,
    pos: Vec2,
    /// Velocity in px/s while flying.
    vel: Vec2,
    facing: Direction,
    intent: Intent,
    phase: Phase,
    /// Fixed-timestep accumulator in ms * `PHYSICS_HZ` (one substep per 1000).
    acc: u32,
    /// Simulated ms since `new` (timestamps for throw estimation).
    clock_ms: u64,
    wander: Wander,
    roam: FreeRoam,
    /// Substeps since the last Free Roam engine tick.
    engine_phase: u32,
    /// Substeps left standing still after a landing.
    settle: u32,
    /// Substeps into the current footfall.
    footstep: u32,
    throw: ThrowTracker,
    /// A stunt was requested and starts once he stands on a floor.
    stunt_pending: bool,
    /// A stunt was requested or started and `StuntFinished` is still to be sent.
    stunt_owed: bool,
    /// Substeps until an autonomous stunt is allowed.
    stunt_cooldown: u32,
    /// The ship window, as last set by `SetShipRect`.
    ship: Option<IRect>,
    /// Hull-end turnarounds left while wandering on the ship's roof.
    ship_turns: u8,
    /// A `ClimbToShip` waits for him to stand on a floor.
    ship_climb_pending: bool,
    /// Walking speed multiplier ([`BodyCommand::SetPace`]).
    pace: f32,
    /// Events caused by commands, sent at the start of the next `step`.
    owed: Vec<BodyEvent>,
}

impl Body {
    /// A body with no monitors yet; `step` does nothing until [`Body::set_monitors`].
    /// `seed` drives every random choice (walk targets, pauses, stunt placement).
    pub fn new(seed: u64) -> Self {
        let mut rng = Rng::with_seed(seed);
        let roam = FreeRoam::new(&mut rng);
        let wander = Wander::walking(&mut rng);
        Self {
            world: World::default(),
            mon: 0,
            reported: None,
            placed: false,
            scale_override: None,
            free_roam: false,
            rng,
            pos: Vec2::ZERO,
            vel: Vec2::ZERO,
            facing: Direction::SE,
            intent: Intent::Roam,
            phase: Phase::Ground,
            acc: 0,
            clock_ms: 0,
            wander,
            roam,
            engine_phase: 0,
            settle: 0,
            footstep: FOOTSTEP_SUBSTEPS / 2,
            throw: ThrowTracker::default(),
            stunt_pending: false,
            stunt_owed: false,
            stunt_cooldown: substeps(FIRST_AUTO_STUNT_MS),
            ship: None,
            ship_turns: 0,
            ship_climb_pending: false,
            pace: 1.0,
            owed: Vec::new(),
        }
    }

    /// Replace the monitor list; keeps Rocky on a valid floor (re-homes him if his monitor
    /// disappeared).
    pub fn set_monitors(&mut self, monitors: &[Monitor]) {
        let old = self.monitor();
        let old_was_reported = self.reported == Some(self.mon);
        let was_on_ship = self.is_on_ship();
        self.world = World::new(monitors);
        if monitors.is_empty() {
            return;
        }
        self.update_platform();
        if !self.placed {
            self.place_initially();
            return;
        }
        let same = old.and_then(|o| monitors.iter().position(|m| *m == o));
        let resized = old.and_then(|o| monitors.iter().position(|m| m.bounds == o.bounds));
        match same.or(resized) {
            Some(i) => {
                // Renumbered or resized, but the same screen: not a move.
                self.mon = i;
                self.reported = old_was_reported.then_some(i);
                if same.is_none() {
                    self.abort_stunt();
                }
            }
            None => {
                self.mon = self.world.nearest(self.pos).unwrap_or(0);
                self.reported = None;
                self.abort_stunt();
            }
        }
        if was_on_ship && !self.is_on_ship() && self.phase == Phase::Ground {
            self.fall_from_here();
        }
        self.reclamp();
    }

    /// Floor walker (`false`, the default) or engine.py's diagonal Free Roam (`true`).
    pub fn set_free_roam(&mut self, on: bool) {
        if on == self.free_roam {
            return;
        }
        self.free_roam = on;
        self.update_platform();
        if !self.placed || matches!(self.phase, Phase::Dragged { .. }) {
            return; // applied on placement / release
        }
        if on {
            self.abort_stunt();
            self.stunt_pending = false;
            self.enter_free();
        } else if self.phase == Phase::Free {
            // Let go wherever he floats, keeping his drift.
            let moving = self.intent == Intent::Roam && !self.roam.idle;
            self.vel = if moving {
                self.roam.velocity(self.scale_f() / 2.0)
            } else {
                Vec2::ZERO
            };
            self.facing = walking_direction(self.facing.faces_right());
            self.drop_or_stand();
        }
    }

    /// `Settings::scale_override`; the size used for edges and collisions follows
    /// `geom::sprite_scale` of the monitor Rocky is on.
    pub fn set_scale_override(&mut self, scale: Option<u32>) {
        let was_on_ship = self.is_on_ship();
        self.scale_override = scale;
        self.update_platform();
        if self.placed {
            if was_on_ship && !self.is_on_ship() {
                self.fall_from_here();
            }
            self.reclamp();
        }
    }

    pub fn command(&mut self, cmd: BodyCommand) {
        if matches!(
            cmd,
            BodyCommand::Roam
                | BodyCommand::Stop
                | BodyCommand::WalkTo { .. }
                | BodyCommand::BuildStunt
                | BodyCommand::CancelStunt
                | BodyCommand::ClimbToShip
        ) {
            self.end_pose();
        }
        match cmd {
            BodyCommand::Roam => {
                if self.intent != Intent::Roam {
                    self.intent = Intent::Roam;
                    self.wander = Wander::walking(&mut self.rng);
                    self.roam.start_roaming(&mut self.rng);
                }
            }
            BodyCommand::Stop => {
                self.intent = Intent::Stop;
                self.abort_stunt();
                self.stunt_pending = false;
            }
            BodyCommand::WalkTo { x } => self.intent = Intent::WalkTo(x as f32),
            BodyCommand::Teleport { foot } => {
                if foot.is_finite() {
                    self.teleport(foot);
                }
            }
            BodyCommand::DragStart { cursor } => {
                if cursor.is_finite() && self.placed {
                    self.drag_start(cursor);
                }
            }
            BodyCommand::DragMove { cursor } => {
                if cursor.is_finite() {
                    self.drag_move(cursor);
                }
            }
            BodyCommand::DragEnd { cursor } => self.drag_end(cursor),
            BodyCommand::BuildStunt => self.build_stunt(),
            BodyCommand::CancelStunt => {
                self.abort_stunt();
                self.stunt_pending = false;
            }
            BodyCommand::SetShipRect(rect) => self.set_ship_rect(rect),
            BodyCommand::ClimbToShip => self.climb_to_ship(),
            BodyCommand::DescendFromShip => self.descend_from_ship(),
            BodyCommand::SetPace(pace) => {
                if pace.is_finite() {
                    self.pace = pace.clamp(*PACE.start(), *PACE.end());
                }
            }
            BodyCommand::Pose { foot, mode, dir } => self.pose_at(foot, mode, dir),
            BodyCommand::EndPose => self.end_pose(),
        }
    }

    /// Advance `dt_ms` of simulated time (fixed internal timestep), appending events.
    pub fn step(&mut self, dt_ms: u32, events: &mut Vec<BodyEvent>) {
        events.append(&mut self.owed);
        if self.world.is_empty() || !self.placed {
            return;
        }
        let dt_ms = dt_ms.min(MAX_STEP_MS);
        self.clock_ms += u64::from(dt_ms);
        self.acc += dt_ms * PHYSICS_HZ;
        while self.acc >= 1_000 {
            self.acc -= 1_000;
            self.substep(events);
        }
    }

    /// The foot anchor and the locomotion animation (Idle / Run / Climb / Zip / Fall /
    /// Dragged with the facing `Direction` and fps). The mind may override the animation.
    pub fn pose(&self) -> (Vec2, AnimKey) {
        (self.pos, AnimKey::looping(self.mode(), self.facing))
    }

    /// The prop to show (ladder while building / climbing, zipline while riding), if any.
    pub fn active_prop(&self) -> Option<Prop> {
        match &self.phase {
            Phase::Stunt(run) => Some(run.prop()),
            Phase::ShipClimb(run) => run.prop(),
            Phase::ShipDescent(run) => run.prop(),
            _ => None,
        }
    }

    /// Rocky stands on the ship's hull roof.
    pub fn is_on_ship(&self) -> bool {
        self.phase == Phase::Ground
            && self
                .world
                .platform()
                .is_some_and(|p| p.carries(self.pos.x, self.pos.y))
    }

    /// The ship's hull roof as a floor, while the ship is open and usable (taskbar mode,
    /// room for his head above it, clearly above the taskbar).
    pub fn ship_roof(&self) -> Option<Platform> {
        self.world.platform()
    }

    /// Rocky's current integer sprite scale (see `geom::sprite_scale`).
    pub fn scale(&self) -> u32 {
        match self.monitor() {
            Some(m) => m.sprite_scale(self.scale_override),
            None => sprite_scale(BASE_DPI, self.scale_override),
        }
    }

    /// Rocky's on-screen sprite rectangle (`anim::sprite_rect` of the rounded foot anchor).
    pub fn rect(&self) -> IRect {
        sprite_rect(self.pos.round(), self.scale())
    }

    /// The physics mode as an animation state: `Run` while walking, `Fall` in the air,
    /// `Dragged` while held, `Climb` / `Zip` during the stunt, else `Idle`.
    pub fn mode(&self) -> AnimState {
        if !self.placed || self.world.is_empty() {
            return AnimState::Idle;
        }
        let walking = match self.intent {
            Intent::Stop => false,
            Intent::WalkTo(_) => true,
            Intent::Roam => match self.phase {
                Phase::Free => !self.roam.idle,
                _ => !self.wander.paused,
            },
        };
        match &self.phase {
            Phase::Dragged { .. } => AnimState::Dragged,
            Phase::Air { .. } => AnimState::Fall,
            Phase::Stunt(run) => run.mode(),
            Phase::ShipClimb(run) => run.mode(),
            Phase::ShipDescent(run) => run.mode(),
            Phase::Posed { mode } => *mode,
            Phase::Ground if self.settle > 0 || self.stunt_pending => AnimState::Idle,
            Phase::Ground | Phase::Free if walking => AnimState::Run,
            Phase::Ground | Phase::Free => AnimState::Idle,
        }
    }

    // ----------------------------------------------------------------------------------
    // Helpers
    // ----------------------------------------------------------------------------------

    fn monitor(&self) -> Option<Monitor> {
        self.world.get(self.mon)
    }

    fn scale_f(&self) -> f32 {
        self.scale() as f32
    }

    fn margin(&self) -> f32 {
        MARGIN_1X * self.scale_f()
    }

    fn step_up(&self) -> f32 {
        STEP_UP_1X * self.scale_f()
    }

    fn walk_step(&self) -> f32 {
        self.walk_speed() * physics::DT
    }

    fn walk_speed(&self) -> f32 {
        WALK_SPEED_1X * self.scale_f() * self.pace
    }

    /// Free Roam / drag bounds on the current monitor.
    fn roam_box(&self) -> Option<Bounds> {
        self.monitor().map(|m| roam_bounds(m.work, self.scale_f()))
    }

    /// The first placement: the bottom centre of the primary monitor's work area.
    fn place_initially(&mut self) {
        let primary = monitor_index_at(self.world.monitors(), IVec2::ZERO).unwrap_or(0);
        let Some(m) = self.world.get(primary) else {
            return;
        };
        self.placed = true;
        self.mon = primary;
        self.reported = Some(primary);
        self.pos = m.work.bottom_center().as_vec2();
        self.facing = walking_direction(self.rng.bool());
        if self.free_roam {
            self.enter_free();
        } else {
            self.phase = Phase::Ground;
        }
    }

    /// Keep Rocky somewhere legal after the monitors or the scale changed.
    fn reclamp(&mut self) {
        let Some(m) = self.monitor() else {
            return;
        };
        match self.phase {
            Phase::Free | Phase::Dragged { .. } => {
                if let Some(b) = self.roam_box() {
                    self.pos = b.clamp(self.pos);
                }
            }
            Phase::Ground => {
                if self.is_on_ship() {
                    return; // the hull roof is his floor
                }
                // Docked, undocked or the taskbar moved: his feet follow the floor.
                let floor = m.floor_y() as f32;
                self.pos.y = floor;
                let (margin, step_up) = (self.margin(), self.step_up());
                if !self
                    .world
                    .fits_both(self.pos.x, floor, margin, step_up, true)
                {
                    let (lo, hi) = walk_range(m.work, self.scale_f());
                    self.pos.x = clamp_or_mid(self.pos.x, lo, hi);
                }
            }
            Phase::Air { .. } => self.place_legally(),
            Phase::Stunt(_) | Phase::ShipClimb(_) | Phase::ShipDescent(_) | Phase::Posed { .. } => {
            }
        }
    }

    /// Put Rocky over a floor of the nearest monitor, not below that floor and with his
    /// head on screen; he stands if his feet touch the floor, else he flies (keeping an
    /// ongoing flight's state).
    fn place_legally(&mut self) {
        let Some(i) = self.world.nearest(self.pos) else {
            return;
        };
        let Some(m) = self.world.get(i) else {
            return;
        };
        self.mon = i;
        let s = self.scale_f();
        let floor = m.floor_y() as f32;
        let margin = self.margin();
        if !self
            .world
            .fits_both(self.pos.x, self.pos.y.min(floor), margin, 0.0, false)
        {
            let (lo, hi) = walk_range(m.work, s);
            self.pos.x = clamp_or_mid(self.pos.x, lo, hi);
        }
        // Below every floor in this column (inside a taskbar, say): onto this monitor's.
        let (fi, f) = self
            .world
            .floor_under(self.pos.x, self.pos.y)
            .unwrap_or((i, floor));
        self.mon = fi;
        let ceiling = self
            .world
            .ceiling_at(self.pos.x, physics::HEAD_ROOM_1X * s)
            .min(f);
        self.pos.y = self.pos.y.clamp(ceiling, f);
        if !matches!(self.phase, Phase::Air { .. }) {
            self.drop_or_stand();
        }
    }

    /// Stand if his feet are on the floor below and he is not moving up, else fly.
    fn drop_or_stand(&mut self) {
        match self.world.floor_under(self.pos.x, self.pos.y) {
            Some((i, f)) if f - self.pos.y < 0.5 && self.vel.y >= 0.0 => {
                self.mon = i;
                self.pos.y = f;
                self.vel = Vec2::ZERO;
                self.phase = Phase::Ground;
            }
            found => {
                if let Some((i, _)) = found {
                    self.mon = i;
                }
                self.phase = Phase::Air {
                    bounces: 0,
                    touched: false,
                };
            }
        }
    }

    /// Switch to Free Roam movement where he is.
    fn enter_free(&mut self) {
        self.phase = Phase::Free;
        self.vel = Vec2::ZERO;
        self.settle = 0;
        self.engine_phase = 0;
        if let Some(b) = self.roam_box() {
            self.pos = b.clamp(self.pos);
        }
        if self.intent == Intent::Roam && !self.roam.idle {
            self.facing = self.roam.direction();
        }
    }

    fn teleport(&mut self, foot: Vec2) {
        self.abort_stunt();
        self.pos = foot;
        self.vel = Vec2::ZERO;
        self.settle = 0;
        self.throw.clear();
        self.placed = true;
        if self.world.is_empty() {
            self.phase = Phase::Air {
                bounces: 0,
                touched: false,
            };
            return;
        }
        self.mon = self.world.nearest(foot).unwrap_or(0);
        if self.free_roam {
            self.enter_free();
        } else {
            self.phase = Phase::Ground;
            self.place_legally();
        }
    }

    fn drag_start(&mut self, cursor: Vec2) {
        self.abort_stunt();
        self.stunt_pending = false;
        self.phase = Phase::Dragged {
            offset: self.pos - cursor,
        };
        self.vel = Vec2::ZERO;
        self.settle = 0;
        self.throw.clear();
        self.throw.push(self.clock_ms, self.pos);
    }

    fn drag_move(&mut self, cursor: Vec2) {
        let Phase::Dragged { offset } = self.phase else {
            return;
        };
        let target = cursor + offset;
        if let Some(i) = self.world.nearest(target) {
            self.mon = i;
        }
        self.pos = match self.roam_box() {
            Some(b) => b.clamp(target),
            None => target,
        };
        self.throw.push(self.clock_ms, self.pos);
    }

    fn drag_end(&mut self, cursor: Vec2) {
        if !matches!(self.phase, Phase::Dragged { .. }) {
            return;
        }
        if cursor.is_finite() {
            self.drag_move(cursor);
        }
        let max = MAX_THROW_SPEED_1X * self.scale_f();
        let throw = self.throw.velocity(THROW_WINDOW_MS).clamp_length(max);
        self.throw.clear();
        // engine.py `end_drag`: a released Rocky roams again.
        self.intent = Intent::Roam;
        self.wander = Wander::walking(&mut self.rng);
        if self.free_roam {
            self.roam.end_drag(&mut self.rng);
            self.enter_free();
            return;
        }
        self.vel = if throw.is_finite() { throw } else { Vec2::ZERO };
        if self.vel.x.abs() > FACING_SPEED {
            self.facing = walking_direction(self.vel.x > 0.0);
        }
        self.drop_or_stand();
    }

    fn build_stunt(&mut self) {
        if !self.placed
            || self.stunt_pending
            || self.ship_climb_pending
            || matches!(
                self.phase,
                Phase::Stunt(_) | Phase::ShipClimb(_) | Phase::ShipDescent(_)
            )
        {
            return;
        }
        self.stunt_owed = true;
        self.stunt_pending = true;
        if self.phase == Phase::Free {
            // A ladder needs a floor: gravity takes him there first.
            self.vel = Vec2::ZERO;
            self.facing = walking_direction(self.facing.faces_right());
            self.drop_or_stand();
        }
    }

    /// Plan and start a stunt where he stands; false when the monitor has no room.
    fn start_stunt(&mut self) -> bool {
        let Some(m) = self.monitor() else {
            return false;
        };
        let scale = self.scale();
        let Some(plan) = props::plan_stunt(m.work, self.pos.x, scale, &mut self.rng) else {
            return false;
        };
        let run = StuntRun::new(plan);
        self.pos = run.foot(scale as f32);
        self.facing = run.facing();
        self.vel = Vec2::ZERO;
        self.phase = Phase::Stunt(run);
        self.stunt_owed = true;
        true
    }

    /// Abandon a running stunt or climb onto the ship: the prop goes, and he drops from
    /// wherever he is (`StuntFinished` follows once he is back on a floor after a stunt,
    /// `ShipClimbCancelled` with the next step after a climb).
    fn abort_stunt(&mut self) {
        if self.ship_climb_pending {
            self.ship_climb_pending = false;
            self.owed.push(BodyEvent::ShipClimbCancelled);
        }
        if let Phase::ShipClimb(run) = &self.phase {
            let on_floor = run.stage() != ShipClimbStage::Climb;
            self.owed.push(BodyEvent::ShipClimbCancelled);
            if on_floor {
                self.phase = Phase::Ground;
            } else {
                self.facing = walking_direction(self.facing.faces_right());
                self.fall_from_here();
            }
            return;
        }
        if let Phase::ShipDescent(run) = &self.phase {
            if run.stage() == ShipDescentStage::Climb {
                self.facing = walking_direction(self.facing.faces_right());
                self.fall_from_here();
            } else {
                self.phase = Phase::Ground;
            }
            return;
        }
        let Phase::Stunt(run) = &self.phase else {
            return;
        };
        let s = self.scale_f();
        let (on_floor, vel) = (run.stage() == props::StuntStage::Build, run.velocity(s));
        self.stunt_cooldown = substeps(AUTO_STUNT_COOLDOWN_MS);
        if on_floor {
            self.phase = Phase::Ground;
        } else {
            self.vel = vel;
            self.facing = walking_direction(self.facing.faces_right());
            self.phase = Phase::Air {
                bounces: 0,
                touched: false,
            };
        }
    }

    /// Start falling from where he is (the floor under him went away).
    fn fall_from_here(&mut self) {
        self.vel = Vec2::ZERO;
        self.settle = 0;
        self.phase = Phase::Air {
            bounces: 0,
            touched: false,
        };
    }

    // ----------------------------------------------------------------------------------
    // The ship
    // ----------------------------------------------------------------------------------

    /// Recompute the hull roof floor from the ship rect, the monitors and the mode.
    fn update_platform(&mut self) {
        let roof = self.ship.and_then(|r| self.roof_for(r));
        self.world.set_platform(roof);
    }

    /// The hull roof of a ship window at `r`, if Rocky can use it: taskbar mode, the roof's
    /// middle on a monitor, room for his head above it, clearly above that monitor's floor,
    /// and wide enough to stand on (clipped to the work area).
    fn roof_for(&self, r: IRect) -> Option<Platform> {
        if self.free_roam || r.is_empty() {
            return None;
        }
        let top_mid = IVec2::new(r.left + r.width() / 2, r.top);
        let i = monitor_index_at(self.world.monitors(), top_mid)?;
        let m = self.world.get(i)?;
        let s = m.sprite_scale(self.scale_override) as f32;
        let y = r.top as f32;
        let (left, right) = (
            r.left.max(m.work.left) as f32,
            r.right.min(m.work.right) as f32,
        );
        let head_room = y - HEAD_ROOM_1X * s >= m.bounds.top as f32;
        let above_floor = y <= m.floor_y() as f32 - MIN_SHIP_CLIMB_1X * s;
        let roomy = right - left >= 4.0 * SHIP_EDGE_1X * s;
        (head_room && above_floor && roomy).then_some(Platform {
            left,
            right,
            y,
            monitor: i,
        })
    }

    fn set_ship_rect(&mut self, rect: Option<IRect>) {
        let rect = rect.filter(|r| !r.is_empty());
        let old = self.ship;
        let was_on = self.is_on_ship();
        self.ship = rect;
        self.update_platform();
        let roof = self.world.platform();
        // A climb heads for the moved roof, or ends when there is none.
        if let Phase::ShipClimb(run) = self.phase {
            match roof.and_then(|p| self.retarget_climb(run, p)) {
                Some(run) => self.phase = Phase::ShipClimb(run),
                None => self.abort_stunt(),
            }
        }
        // Climbing down, the ladder hangs from the roof: it follows while it still can.
        if let Phase::ShipDescent(mut run) = self.phase {
            let edge = SHIP_EDGE_1X * self.scale_f();
            let x = run.ladder_x as f32;
            match roof {
                Some(p) if x >= p.left + edge && x <= p.right - edge => {
                    run.top_y = p.y.round() as i32;
                    self.phase = Phase::ShipDescent(run);
                }
                _ => {
                    self.abort_stunt();
                    if self.phase == Phase::Ground {
                        self.fall_from_here();
                    }
                }
            }
        }
        if roof.is_none() && self.ship_climb_pending {
            self.ship_climb_pending = false;
            self.owed.push(BodyEvent::ShipClimbCancelled);
        }
        if !was_on {
            return;
        }
        match (old, rect, roof) {
            (Some(o), Some(n), Some(p)) => {
                // He rides along on the hull.
                self.pos.x += (n.left - o.left) as f32;
                self.pos.y = p.y;
                if p.spans(self.pos.x) {
                    self.mon = p.monitor;
                } else {
                    self.fall_from_here();
                }
            }
            // The hull is gone from under his feet.
            _ => self.fall_from_here(),
        }
    }

    /// A running climb adjusted to a moved roof `p`; `None` when its ladder no longer
    /// reaches the hull.
    fn retarget_climb(&self, mut run: ShipClimbRun, p: Platform) -> Option<ShipClimbRun> {
        let s = self.scale_f();
        let edge = SHIP_EDGE_1X * s;
        let (lo, hi) = (p.left + edge, p.right - edge);
        let x = run.ladder_x as f32;
        if run.stage() == ShipClimbStage::Approach {
            run.ladder_x = clamp_or_mid(x, lo, hi).round() as i32;
        } else if x < lo || x > hi || p.y > run.bottom_y as f32 - MIN_SHIP_CLIMB_1X * s {
            return None;
        }
        run.top_y = p.y.round() as i32;
        Some(run)
    }

    fn climb_to_ship(&mut self) {
        let able = self.placed
            && !self.free_roam
            && self.world.platform().is_some()
            && !matches!(self.phase, Phase::Dragged { .. });
        if !able {
            self.owed.push(BodyEvent::ShipClimbCancelled);
            return;
        }
        if self.ship_climb_pending || matches!(self.phase, Phase::ShipClimb(_)) {
            return; // already on the way
        }
        if self.is_on_ship() {
            self.owed.push(BodyEvent::ShipBoarded);
            return;
        }
        // A stunt in progress gives way: he drops from it, then heads for the ship.
        self.abort_stunt();
        self.stunt_pending = false;
        self.ship_climb_pending = true;
    }

    /// Start a pending climb where he stands; false (with an event) when there is nothing
    /// to climb, or he already stands on the roof.
    fn start_ship_climb(&mut self, events: &mut Vec<BodyEvent>) -> bool {
        let Some(p) = self.world.platform() else {
            events.push(BodyEvent::ShipClimbCancelled);
            return false;
        };
        if p.carries(self.pos.x, self.pos.y) {
            self.board_ship(events);
            return false;
        }
        let s = self.scale_f();
        if self.pos.y - p.y < MIN_SHIP_CLIMB_1X * s {
            // He stands on a floor level with or above the roof: no ladder to build.
            events.push(BodyEvent::ShipClimbCancelled);
            return false;
        }
        let edge = SHIP_EDGE_1X * s;
        let x = clamp_or_mid(self.pos.x, p.left + edge, p.right - edge).round();
        let run = ShipClimbRun::new(x as i32, self.pos.y.round() as i32, p.y.round() as i32);
        self.vel = Vec2::ZERO;
        self.phase = Phase::ShipClimb(run);
        true
    }

    /// Plan the way down where he stands on the roof (inside the hull's ends).
    fn descend_from_ship(&mut self) {
        if !self.is_on_ship() {
            return;
        }
        let Some((p, floor)) = self
            .world
            .platform()
            .and_then(|p| Some((p, self.world.get(p.monitor)?.floor_y())))
        else {
            return;
        };
        let edge = SHIP_EDGE_1X * self.scale_f();
        let x = clamp_or_mid(self.pos.x, p.left + edge, p.right - edge).round();
        self.settle = 0;
        self.vel = Vec2::ZERO;
        self.phase = Phase::ShipDescent(ShipDescentRun::new(x as i32, p.y.round() as i32, floor));
    }

    fn ship_descent_substep(&mut self, events: &mut Vec<BodyEvent>) {
        let Phase::ShipDescent(mut run) = self.phase else {
            return;
        };
        if run.stage() == ShipDescentStage::Approach {
            let dx = run.ladder_x as f32 - self.pos.x;
            let step = self.walk_step();
            if dx.abs() <= step {
                self.pos.x = run.ladder_x as f32;
                run.start_unroll();
            } else {
                self.facing = walking_direction(dx > 0.0);
                self.pos.x += dx.signum() * step;
                self.footstep_tick(events);
            }
            self.phase = Phase::ShipDescent(run);
            return;
        }
        let step = run.advance(self.scale_f());
        if let Some(foot) = run.foot() {
            self.pos = foot;
        }
        if run.stage() == ShipDescentStage::Climb {
            self.facing = ShipClimbRun::climb_facing(self.facing);
        }
        self.phase = Phase::ShipDescent(run);
        if step == ShipDescentStep::Arrived {
            self.phase = Phase::Ground;
            self.intent = Intent::Stop;
            self.vel = Vec2::ZERO;
            self.facing = walking_direction(self.facing.faces_right());
            self.footstep = FOOTSTEP_SUBSTEPS / 2;
            events.push(BodyEvent::ShipLeft);
        }
    }

    // ----------------------------------------------------------------------------------
    // Poses (activities)
    // ----------------------------------------------------------------------------------

    fn pose_at(&mut self, foot: Vec2, mode: AnimState, dir: Direction) {
        if !foot.is_finite() || !self.placed || matches!(self.phase, Phase::Dragged { .. }) {
            return;
        }
        if !matches!(self.phase, Phase::Posed { .. }) {
            self.abort_stunt();
            self.stunt_pending = false;
        }
        self.intent = Intent::Stop;
        self.vel = Vec2::ZERO;
        self.settle = 0;
        self.facing = dir;
        self.pos = foot;
        // Under the floor he still belongs to the monitor whose taskbar he is inside.
        let floor = self.monitor().map_or(foot.y, |m| m.floor_y() as f32);
        if let Some(i) = self
            .world
            .nearest(Vec2::new(foot.x, foot.y.min(floor - 1.0)))
        {
            self.mon = i;
        }
        self.phase = Phase::Posed { mode };
    }

    fn end_pose(&mut self) {
        if !matches!(self.phase, Phase::Posed { .. }) {
            return;
        }
        self.vel = Vec2::ZERO;
        self.facing = walking_direction(self.facing.faces_right());
        if self.free_roam {
            self.enter_free();
            return;
        }
        self.phase = Phase::Ground;
        if !self.is_on_ship() {
            self.place_legally();
        }
    }

    /// Standing on the roof after a climb (or a pending climb that found him there).
    fn board_ship(&mut self, events: &mut Vec<BodyEvent>) {
        self.phase = Phase::Ground;
        self.vel = Vec2::ZERO;
        self.settle = substeps(SETTLE_MS);
        self.footstep = FOOTSTEP_SUBSTEPS / 2;
        self.wander = Wander::walking(&mut self.rng);
        self.ship_turns = self.rng.u8(SHIP_TURNS);
        if let Some(p) = self.world.platform() {
            // Face along the roof, towards its middle.
            self.facing = walking_direction(self.pos.x < (p.left + p.right) * 0.5);
        }
        events.push(BodyEvent::ShipBoarded);
    }

    /// A stunt needs the taskbar: walk off the nearer end of the hull first.
    fn walk_off_ship(&mut self, events: &mut Vec<BodyEvent>) {
        let Some(p) = self.world.platform() else {
            return;
        };
        let right = self.pos.x - p.left >= p.right - self.pos.x;
        let dir = if right { 1.0 } else { -1.0 };
        self.facing = walking_direction(right);
        if self.try_walk(dir, events) == Walk::Blocked {
            // The hull's end is against a wall (a screen edge): no stunt from here.
            self.stunt_pending = false;
        }
    }

    // ----------------------------------------------------------------------------------
    // Simulation
    // ----------------------------------------------------------------------------------

    fn substep(&mut self, events: &mut Vec<BodyEvent>) {
        self.stunt_cooldown = self.stunt_cooldown.saturating_sub(1);
        match self.phase {
            Phase::Ground => self.ground_substep(events),
            Phase::Air { .. } => self.air_substep(events),
            Phase::Dragged { .. } => {}
            Phase::Stunt(_) => self.stunt_substep(events),
            Phase::ShipClimb(_) => self.ship_climb_substep(events),
            Phase::ShipDescent(_) => self.ship_descent_substep(events),
            Phase::Posed { .. } => {}
            Phase::Free => self.free_substep(events),
        }
        if self.stunt_owed
            && !self.stunt_pending
            && matches!(self.phase, Phase::Ground | Phase::Free)
        {
            self.stunt_owed = false;
            events.push(BodyEvent::StuntFinished);
        }
        if !self.pos.is_finite() || !self.vel.is_finite() {
            self.recover();
        }
        if self.reported != Some(self.mon) {
            self.reported = Some(self.mon);
            events.push(BodyEvent::MonitorChanged { index: self.mon });
        }
    }

    /// Never seen, but a NaN must not get stuck in the state: start over on the floor.
    fn recover(&mut self) {
        self.vel = Vec2::ZERO;
        if let Some(m) = self.monitor() {
            self.pos = m.work.bottom_center().as_vec2();
        }
        self.phase = Phase::Ground;
        self.reclamp();
    }

    fn ground_substep(&mut self, events: &mut Vec<BodyEvent>) {
        // Still standing on something? (A floor may vanish under him, or he may stand
        // on a seam.)
        let step_up = self.step_up();
        match self.world.floor_under(self.pos.x, self.pos.y - step_up) {
            Some((i, f)) if f <= self.pos.y + step_up => {
                self.pos.y = f;
                self.mon = i;
            }
            _ => {
                self.phase = Phase::Air {
                    bounces: 0,
                    touched: false,
                };
                return;
            }
        }
        if self.settle > 0 {
            self.settle -= 1;
            self.footstep = FOOTSTEP_SUBSTEPS / 2;
            return;
        }
        if self.ship_climb_pending {
            self.ship_climb_pending = false;
            if self.start_ship_climb(events) {
                return;
            }
        }
        if self.stunt_pending {
            if self.is_on_ship() {
                self.walk_off_ship(events);
                return;
            }
            self.stunt_pending = false;
            if self.start_stunt() {
                return;
            }
        }
        if self.free_roam {
            self.enter_free();
            return;
        }
        match self.intent {
            Intent::Stop => self.footstep = FOOTSTEP_SUBSTEPS / 2,
            Intent::WalkTo(x) => self.walk_toward(x, events),
            Intent::Roam => self.wander_substep(events),
        }
    }

    /// One walking substep in direction `dir` (+1 right, -1 left) along the floor.
    fn try_walk(&mut self, dir: f32, events: &mut Vec<BodyEvent>) -> Walk {
        let (margin, step_up) = (self.margin(), self.step_up());
        let speed = self.walk_speed();
        let (x, y) = (self.pos.x, self.pos.y);
        let nx = x + dir * speed * physics::DT;
        if !self.world.fits(nx, y, dir, margin, step_up, true) {
            return Walk::Blocked;
        }
        self.pos.x = nx;
        match self.world.floor_under(nx, y - step_up) {
            Some((i, f)) if f > y + step_up => {
                // Walked off a ledge onto a lower monitor.
                self.mon = i;
                self.vel = Vec2::new(dir * speed, 0.0);
                self.phase = Phase::Air {
                    bounces: 0,
                    touched: false,
                };
                return Walk::Moved;
            }
            Some((i, f)) => {
                self.mon = i;
                self.pos.y = f;
            }
            None => {
                self.phase = Phase::Air {
                    bounces: 0,
                    touched: false,
                };
                return Walk::Moved;
            }
        }
        self.footstep_tick(events);
        Walk::Moved
    }

    fn arrive(&mut self, events: &mut Vec<BodyEvent>) {
        events.push(BodyEvent::Arrived);
        self.intent = Intent::Stop;
        self.footstep = FOOTSTEP_SUBSTEPS / 2;
    }

    fn walk_toward(&mut self, target: f32, events: &mut Vec<BodyEvent>) {
        let Some(m) = self.monitor() else {
            return;
        };
        let (lo, hi) = walk_range(m.work, self.scale_f());
        let x = self.pos.x;
        // Along the current floor only (a spot he already stands past the margin is fine).
        let target = clamp_or_mid(target, lo.min(x), hi.max(x));
        let dx = target - x;
        if dx.abs() <= self.walk_step() {
            self.pos.x = target;
            self.arrive(events);
            return;
        }
        let dir = dx.signum();
        self.facing = walking_direction(dir > 0.0);
        if self.try_walk(dir, events) == Walk::Blocked {
            self.arrive(events);
        }
    }

    fn wander_substep(&mut self, events: &mut Vec<BodyEvent>) {
        if self.wander.paused {
            self.footstep = FOOTSTEP_SUBSTEPS / 2;
            self.wander.left = self.wander.left.saturating_sub(1);
            if self.wander.left == 0 {
                self.wander = Wander::walking(&mut self.rng);
                if self.rng.f32() < TURN_AFTER_PAUSE {
                    self.facing = self.facing.mirrored();
                }
            }
            return;
        }
        let dir = if self.facing.faces_right() { 1.0 } else { -1.0 };
        if self.ship_turns > 0
            && let Some(p) = self.world.platform()
            && self.is_on_ship()
        {
            let edge = SHIP_EDGE_1X * self.scale_f();
            let nx = self.pos.x + dir * self.walk_step();
            if nx < p.left + edge || nx >= p.right - edge {
                // The end of the hull: turn back (a few times; then he walks off it).
                self.ship_turns -= 1;
                self.facing = self.facing.mirrored();
                events.push(BodyEvent::Turned);
                return;
            }
        }
        if self.try_walk(dir, events) == Walk::Blocked {
            let (margin, step_up) = (self.margin(), self.step_up());
            let back = self.pos.x - dir * self.walk_step();
            if self
                .world
                .fits(back, self.pos.y, -dir, margin, step_up, true)
            {
                self.facing = self.facing.mirrored();
                events.push(BodyEvent::Turned);
            } else {
                // Boxed in (a monitor narrower than Rocky): stand instead of spinning.
                self.wander = Wander::pausing(&mut self.rng);
                return;
            }
        }
        if self.phase != Phase::Ground {
            return; // walked off a ledge
        }
        self.wander.left = self.wander.left.saturating_sub(1);
        if self.wander.left == 0 {
            let fancy = self.stunt_cooldown == 0
                && !self.is_on_ship()
                && self.rng.f32() < AUTO_STUNT_CHANCE;
            if !(fancy && self.start_stunt()) {
                self.wander = Wander::pausing(&mut self.rng);
            }
        }
    }

    fn air_substep(&mut self, events: &mut Vec<BodyEvent>) {
        let Phase::Air { bounces, touched } = self.phase else {
            return;
        };
        let s = self.scale_f();
        let out = physics::air_substep(&self.world, &mut self.pos, &mut self.vel, s);
        if let Some(i) = out.monitor {
            self.mon = i;
        }
        if self.vel.x.abs() > FACING_SPEED {
            self.facing = walking_direction(self.vel.x > 0.0);
        }
        match out.touchdown {
            Some((_, impact)) => {
                if !touched {
                    events.push(BodyEvent::Landed { speed: impact });
                }
                if impact >= MIN_BOUNCE_SPEED_1X * s && bounces < MAX_BOUNCES {
                    self.vel.y = -impact * BOUNCE_RESTITUTION;
                    self.vel.x *= BOUNCE_FRICTION;
                    self.phase = Phase::Air {
                        bounces: bounces + 1,
                        touched: true,
                    };
                } else {
                    self.land();
                }
            }
            None if out.monitor.is_none() => {
                // Nothing below him (the monitors changed under him): back to safety.
                self.place_legally();
            }
            None => {}
        }
    }

    /// Back on his feet after a flight.
    fn land(&mut self) {
        self.vel = Vec2::ZERO;
        self.phase = Phase::Ground;
        self.settle = substeps(SETTLE_MS);
        self.facing = walking_direction(self.facing.faces_right());
        self.wander = Wander::walking(&mut self.rng);
        self.footstep = FOOTSTEP_SUBSTEPS / 2;
        if self.is_on_ship() {
            self.ship_turns = self.rng.u8(SHIP_TURNS);
        }
    }

    fn stunt_substep(&mut self, events: &mut Vec<BodyEvent>) {
        let s = self.scale_f();
        let Phase::Stunt(run) = &mut self.phase else {
            return;
        };
        let step = run.advance(s);
        self.pos = run.foot(s);
        self.facing = run.facing();
        match step {
            StuntStep::Continue => {}
            StuntStep::ClimbStarted => events.push(BodyEvent::ClimbStarted),
            StuntStep::ZipStarted => events.push(BodyEvent::ZipStarted),
            StuntStep::Detached { vel } => {
                self.vel = vel;
                self.stunt_cooldown = substeps(AUTO_STUNT_COOLDOWN_MS);
                self.phase = Phase::Air {
                    bounces: 0,
                    touched: false,
                };
                events.push(BodyEvent::StuntCompleted);
            }
        }
    }

    fn ship_climb_substep(&mut self, events: &mut Vec<BodyEvent>) {
        let Phase::ShipClimb(mut run) = self.phase else {
            return;
        };
        if run.stage() == ShipClimbStage::Approach {
            let target = run.ladder_x as f32;
            let dx = target - self.pos.x;
            if dx.abs() <= self.walk_step() {
                self.pos.x = target;
                run.start_build(self.pos.y.round() as i32);
                self.footstep = FOOTSTEP_SUBSTEPS / 2;
                self.phase = Phase::ShipClimb(run);
                return;
            }
            let dir = dx.signum();
            self.facing = walking_direction(dir > 0.0);
            let walked = self.try_walk(dir, events);
            if walked == Walk::Blocked {
                self.phase = Phase::Ground; // a wall between him and the ship
                events.push(BodyEvent::ShipClimbCancelled);
            } else if !matches!(self.phase, Phase::ShipClimb(_)) {
                events.push(BodyEvent::ShipClimbCancelled); // walked off a ledge
            }
            return;
        }
        let step = run.advance(self.scale_f());
        if let Some(foot) = run.foot() {
            self.pos = foot;
        }
        if run.stage() == ShipClimbStage::Climb {
            self.facing = ShipClimbRun::climb_facing(self.facing);
        }
        match step {
            ShipClimbStep::Continue => self.phase = Phase::ShipClimb(run),
            ShipClimbStep::ClimbStarted => {
                self.phase = Phase::ShipClimb(run);
                events.push(BodyEvent::ClimbStarted);
            }
            ShipClimbStep::Arrived => {
                self.pos = Vec2::new(run.ladder_x as f32, run.top_y as f32);
                self.stunt_cooldown = substeps(AUTO_STUNT_COOLDOWN_MS);
                self.board_ship(events);
            }
        }
    }

    fn free_substep(&mut self, events: &mut Vec<BodyEvent>) {
        let Some(bounds) = self.roam_box() else {
            return;
        };
        match self.intent {
            Intent::Stop => self.footstep = FOOTSTEP_SUBSTEPS / 2,
            Intent::WalkTo(target) => {
                let target = clamp_or_mid(target, bounds.left, bounds.right);
                let dx = target - self.pos.x;
                let step = self.walk_step();
                if dx.abs() <= step {
                    self.pos.x = target;
                    self.arrive(events);
                } else {
                    self.pos.x += dx.signum() * step;
                    self.facing = walking_direction(dx > 0.0);
                    self.footstep_tick(events);
                }
            }
            Intent::Roam => {
                self.engine_phase += 1;
                if self.engine_phase >= SUBSTEPS_PER_ENGINE_TICK {
                    self.engine_phase = 0;
                    let px = self.scale_f() / 2.0;
                    if self.roam.tick(&mut self.pos, &bounds, px, &mut self.rng) {
                        events.push(BodyEvent::Turned);
                    }
                    if !self.roam.idle {
                        self.facing = self.roam.direction();
                    }
                }
                if self.roam.idle {
                    self.footstep = FOOTSTEP_SUBSTEPS / 2;
                } else {
                    self.footstep_tick(events);
                }
            }
        }
    }

    fn footstep_tick(&mut self, events: &mut Vec<BodyEvent>) {
        self.footstep += 1;
        if self.footstep >= FOOTSTEP_SUBSTEPS {
            self.footstep = 0;
            events.push(BodyEvent::Footstep);
        }
    }
}
