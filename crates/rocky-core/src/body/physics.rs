//! Gravity, fixed-timestep integration, floor segments and Free Roam. **Owned by W1.**
//!
//! Ports `src/rocky_pet/engine.py` (margins, diagonal speeds, edge bounce) and adds the
//! taskbar floor walker: every monitor's `work.bottom` is a floor segment, Rocky walks on
//! it, turns or falls at its ends, and lands on the next floor below.
//!
//! Everything here is plain data and pure functions of it, so [`super::Body`] stays a thin
//! state machine and the geometry and the engine.py port are unit-tested on their own.
//!
//! Units are physical pixels and seconds. Sizes and speeds are given for a 1x sprite
//! (`*_1X`) and multiplied by Rocky's integer sprite scale, so he looks and moves the same
//! at every DPI. engine.py's pixels were 2x pixels (its sprites were 192 px for a 96 px
//! tile), so one engine.py pixel is `scale / 2` physical pixels here.

use std::ops::RangeInclusive;

use fastrand::Rng;

use crate::anim::{
    Direction, FOOT_BOTTOM_PAD_1X, HEAD_TOP_PAD_1X, RUN_FPS, TILE_PX, ZIP_GRIP_ROW_1X,
};
use crate::geom::{IRect, Monitor, Vec2, nearest_monitor_index};

// --------------------------------------------------------------------------------------
// Timing
// --------------------------------------------------------------------------------------

/// Rocky's physics runs in fixed substeps of `1 / PHYSICS_HZ` s, whatever the tick rate.
pub const PHYSICS_HZ: u32 = 240;
/// One substep, in seconds.
pub const DT: f32 = 1.0 / PHYSICS_HZ as f32;
/// engine.py's tick rate (`QTimer` at ~30 Hz); Free Roam advances one engine tick every
/// [`SUBSTEPS_PER_ENGINE_TICK`] substeps, which keeps its integer speeds exact.
pub const ENGINE_HZ: u32 = 30;
pub const SUBSTEPS_PER_ENGINE_TICK: u32 = PHYSICS_HZ / ENGINE_HZ;
/// The most simulated time one `Body::step` call covers (the shell already clamps `dt` to
/// 250 ms; this only bounds the work if something passes more).
pub const MAX_STEP_MS: u32 = 1_000;

/// Whole substeps in `ms` milliseconds.
pub const fn substeps(ms: u32) -> u32 {
    ms * PHYSICS_HZ / 1_000
}

// --------------------------------------------------------------------------------------
// Sizes (1x sprite pixels)
// --------------------------------------------------------------------------------------

/// engine.py `MARGIN` (64 px at its 2x sprites): the foot anchor stays this far inside the
/// sides of the work area, and it is the half-width used for walls.
pub const MARGIN_1X: f32 = 32.0;
/// From the foot anchor up to the top of Rocky's head (96 - 13 - 39 = 44).
pub const HEAD_ROOM_1X: f32 = (TILE_PX as i32 - FOOT_BOTTOM_PAD_1X - HEAD_TOP_PAD_1X) as f32;
/// From the foot anchor up to the cable he hangs from (96 - 13 - 19 = 64).
pub const ZIP_HANG_1X: f32 = (TILE_PX as i32 - FOOT_BOTTOM_PAD_1X - ZIP_GRIP_ROW_1X) as f32;
/// Free Roam's top edge for the foot anchor: engine.py kept the sprite's *centre* `MARGIN`
/// below the top, and the centre is 48 - 13 = 35 px above the feet.
pub const ROAM_TOP_1X: f32 = MARGIN_1X + (TILE_PX as i32 / 2 - FOOT_BOTTOM_PAD_1X) as f32;
/// The tallest floor seam Rocky walks over (up or down) without climbing or falling.
pub const STEP_UP_1X: f32 = 3.0;

// --------------------------------------------------------------------------------------
// Speeds and forces (1x sprite pixels per second)
// --------------------------------------------------------------------------------------

/// Walking speed: engine.py's average diagonal speed (1.5 px/tick at 30 Hz, 2x pixels).
pub const WALK_SPEED_1X: f32 = 24.0;
pub const GRAVITY_1X: f32 = 900.0;
pub const TERMINAL_SPEED_1X: f32 = 1_400.0;
/// Throws faster than this are capped (a flick should not launch him into orbit).
pub const MAX_THROW_SPEED_1X: f32 = 1_600.0;
/// Horizontal air drag, per second.
pub const AIR_DRAG: f32 = 0.35;
/// Fraction of horizontal speed kept when bouncing off a wall.
pub const WALL_RESTITUTION: f32 = 0.5;
/// Fraction of vertical speed kept when bumping his head on the top of the screen.
pub const CEILING_RESTITUTION: f32 = 0.3;
/// Fraction of the impact speed he bounces back up with.
pub const BOUNCE_RESTITUTION: f32 = 0.25;
/// Fraction of horizontal speed kept through a bounce.
pub const BOUNCE_FRICTION: f32 = 0.55;
/// Impacts slower than this do not bounce.
pub const MIN_BOUNCE_SPEED_1X: f32 = 60.0;
/// At most this many bounces after a landing.
pub const MAX_BOUNCES: u8 = 2;
/// He stands still this long after landing before walking on.
pub const SETTLE_MS: u32 = 300;
/// A throw takes the cursor velocity over the last this many ms of the drag.
pub const THROW_WINDOW_MS: u64 = 100;
/// A footfall every 5 frames of the 10-frame, 12 fps run cycle (two per cycle).
pub const FOOTSTEP_SUBSTEPS: u32 = PHYSICS_HZ * 5 / RUN_FPS;

// --------------------------------------------------------------------------------------
// engine.py roaming rhythm (in 30 Hz engine ticks)
// --------------------------------------------------------------------------------------

/// engine.py `_SPEEDS`: per-axis speeds, never 0, so movement is always diagonal.
pub const SPEEDS: [i32; 4] = [-2, -1, 1, 2];
/// engine.py: chance per tick of wandering off in a new direction.
pub const TURN_CHANCE: f32 = 0.01;
/// engine.py `_idle_threshold`: roam this many ticks before pausing.
pub const ROAM_TICKS: RangeInclusive<u32> = 100..=300;
/// engine.py `_idle_max` on entering IDLE: pause this many ticks.
pub const IDLE_TICKS: RangeInclusive<u32> = 40..=80;
/// engine.py's initial `_idle_max`.
pub const FIRST_IDLE_TICKS: u32 = 60;

// --------------------------------------------------------------------------------------
// Ranges and bounds
// --------------------------------------------------------------------------------------

/// engine.py `_clamp`: clamp into `lo..=hi`, or the middle when the range is inverted
/// (a screen narrower than two margins).
pub fn clamp_or_mid(v: f32, lo: f32, hi: f32) -> f32 {
    if hi < lo {
        (lo + hi) * 0.5
    } else {
        v.clamp(lo, hi)
    }
}

/// An inclusive box of allowed foot-anchor positions.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Bounds {
    pub fn clamp(&self, p: Vec2) -> Vec2 {
        Vec2::new(
            clamp_or_mid(p.x, self.left, self.right),
            clamp_or_mid(p.y, self.top, self.bottom),
        )
    }

    pub fn contains(&self, p: Vec2) -> bool {
        self.clamp(p) == p
    }
}

/// Where Free Roam (and a drag) may put the foot anchor on a monitor with work area
/// `work`: engine.py's margins, with his head inside the top and his feet never below
/// the floor.
pub fn roam_bounds(work: IRect, scale: f32) -> Bounds {
    Bounds {
        left: work.left as f32 + MARGIN_1X * scale,
        top: work.top as f32 + ROAM_TOP_1X * scale,
        right: work.right as f32 - MARGIN_1X * scale,
        bottom: work.bottom as f32,
    }
}

/// The columns the floor walker uses on one monitor (engine.py's side margins).
pub fn walk_range(work: IRect, scale: f32) -> (f32, f32) {
    (
        work.left as f32 + MARGIN_1X * scale,
        work.right as f32 - MARGIN_1X * scale,
    )
}

/// app.py `_direction_from_velocity` (including its quirk: `vy == 0` gives NW).
pub fn direction_from_velocity(vx: i32, vy: i32) -> Direction {
    if vx >= 0 && vy < 0 {
        Direction::NE
    } else if vx >= 0 && vy > 0 {
        Direction::SE
    } else if vx < 0 && vy > 0 {
        Direction::SW
    } else {
        Direction::NW
    }
}

/// The floor walker's facing for horizontal travel: towards the viewer, SE or SW.
pub fn walking_direction(rightwards: bool) -> Direction {
    if rightwards {
        Direction::SE
    } else {
        Direction::SW
    }
}

// --------------------------------------------------------------------------------------
// Free Roam: engine.py's PetEngine movement
// --------------------------------------------------------------------------------------

fn pick_speed(rng: &mut Rng) -> i32 {
    SPEEDS[rng.usize(..SPEEDS.len())]
}

/// engine.py's ROAMING / IDLE movement, tick for tick. Velocities are in engine.py pixels
/// per tick; [`FreeRoam::tick`] scales them by `px` (physical pixels per engine pixel).
#[derive(Clone, Debug, PartialEq)]
pub struct FreeRoam {
    pub vx: i32,
    pub vy: i32,
    /// engine.py `State.IDLE` (a pause) rather than `State.ROAMING`.
    pub idle: bool,
    pub idle_counter: u32,
    pub idle_threshold: u32,
    pub idle_duration: u32,
    pub idle_max: u32,
    /// Chance per moving tick of a new random direction ([`TURN_CHANCE`]).
    pub turn_chance: f32,
}

impl FreeRoam {
    /// engine.py `PetEngine.__init__`.
    pub fn new(rng: &mut Rng) -> Self {
        let vx = pick_speed(rng);
        let vy = pick_speed(rng);
        Self {
            vx,
            vy,
            idle: false,
            idle_counter: 0,
            idle_threshold: rng.u32(ROAM_TICKS),
            idle_duration: 0,
            idle_max: FIRST_IDLE_TICKS,
            turn_chance: TURN_CHANCE,
        }
    }

    /// engine.py `set_state(ROAMING)` from another state.
    pub fn start_roaming(&mut self, rng: &mut Rng) {
        self.idle = false;
        self.idle_counter = 0;
        self.idle_threshold = rng.u32(ROAM_TICKS);
    }

    /// engine.py `set_state(IDLE)` from another state.
    pub fn start_idle(&mut self, rng: &mut Rng) {
        self.idle = true;
        self.idle_duration = 0;
        self.idle_max = rng.u32(IDLE_TICKS);
    }

    /// engine.py `end_drag`: keep a valid diagonal velocity (or pick one) and roam.
    pub fn end_drag(&mut self, rng: &mut Rng) {
        if self.vx == 0 || self.vy == 0 {
            self.vx = pick_speed(rng);
            self.vy = pick_speed(rng);
        }
        self.start_roaming(rng);
    }

    /// One engine.py `tick` in ROAMING or IDLE (sleep timing lives in the mind).
    /// Returns true when Rocky bounced off an edge.
    pub fn tick(&mut self, pos: &mut Vec2, bounds: &Bounds, px: f32, rng: &mut Rng) -> bool {
        if self.idle {
            self.idle_duration += 1;
            if self.idle_duration >= self.idle_max {
                self.start_roaming(rng);
            }
            return false;
        }
        let bounced = self.move_once(pos, bounds, px, rng);
        self.idle_counter += 1;
        if self.idle_counter >= self.idle_threshold {
            self.start_idle(rng);
        }
        bounced
    }

    /// engine.py `_move`: step, bounce off the edges, and now and then pick a new
    /// direction, but never on a bounce tick (that could point him back into the wall).
    pub fn move_once(&mut self, pos: &mut Vec2, bounds: &Bounds, px: f32, rng: &mut Rng) -> bool {
        pos.x += self.vx as f32 * px;
        pos.y += self.vy as f32 * px;
        let mut bounced = false;

        if pos.x <= bounds.left {
            pos.x = bounds.left;
            self.vx = self.vx.abs();
            bounced = true;
        } else if pos.x >= bounds.right {
            pos.x = bounds.right;
            self.vx = -self.vx.abs();
            bounced = true;
        }

        if pos.y <= bounds.top {
            pos.y = bounds.top;
            self.vy = self.vy.abs();
            bounced = true;
        } else if pos.y >= bounds.bottom {
            pos.y = bounds.bottom;
            self.vy = -self.vy.abs();
            bounced = true;
        }

        // A box narrower than nothing (a tiny screen) centres him, like engine.py `_clamp`.
        *pos = bounds.clamp(*pos);

        if !bounced && rng.f32() < self.turn_chance {
            self.vx = pick_speed(rng);
            self.vy = pick_speed(rng);
        }
        bounced
    }

    /// The isometric facing for the current velocity (app.py).
    pub fn direction(&self) -> Direction {
        direction_from_velocity(self.vx, self.vy)
    }

    /// The current velocity in physical px/s.
    pub fn velocity(&self, px: f32) -> Vec2 {
        Vec2::new(self.vx as f32, self.vy as f32) * (px * ENGINE_HZ as f32)
    }
}

// --------------------------------------------------------------------------------------
// The world: floors, walls and ceilings made of monitors
// --------------------------------------------------------------------------------------

const EPS: f32 = 1e-3;

/// An extra one-way floor above the taskbar: the top edge of Rocky's ship window. He lands
/// on it from above and walks on it, passes through it from below, and walks off its ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Platform {
    /// Columns `left..right` (half-open, like monitor floors) carry him.
    pub left: f32,
    pub right: f32,
    /// The roof's height (where his feet stand).
    pub y: f32,
    /// The monitor the platform is on (reported as the floor's monitor).
    pub monitor: usize,
}

impl Platform {
    /// Column `x` is over the roof.
    pub fn spans(&self, x: f32) -> bool {
        x >= self.left && x < self.right
    }

    /// Feet at (`x`, `y`) stand on the roof.
    pub fn carries(&self, x: f32, y: f32) -> bool {
        self.spans(x) && (y - self.y).abs() < 0.5
    }
}

/// The monitors as Rocky's terrain: each work area's bottom edge is a floor segment, plus
/// an optional [`Platform`] (the ship's hull roof).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct World {
    monitors: Vec<Monitor>,
    platform: Option<Platform>,
}

impl World {
    pub fn new(monitors: &[Monitor]) -> Self {
        Self {
            monitors: monitors.to_vec(),
            platform: None,
        }
    }

    /// Add (or remove) the one-way platform.
    pub fn set_platform(&mut self, platform: Option<Platform>) {
        self.platform = platform;
    }

    pub fn platform(&self) -> Option<Platform> {
        self.platform
    }

    pub fn monitors(&self) -> &[Monitor] {
        &self.monitors
    }

    pub fn is_empty(&self) -> bool {
        self.monitors.is_empty()
    }

    pub fn get(&self, index: usize) -> Option<Monitor> {
        self.monitors.get(index).copied()
    }

    /// The monitor containing `p`, else the nearest (`MONITOR_DEFAULTTONEAREST`).
    pub fn nearest(&self, p: Vec2) -> Option<usize> {
        nearest_monitor_index(&self.monitors, p.round())
    }

    /// The floor Rocky lands on falling straight down from `(x, y)`: the highest floor at
    /// or below `y` whose work area spans column `x` (half-open, so a seam between two
    /// monitors belongs to the right one), or the platform if it is higher still. Returns
    /// `(monitor index, floor y)`.
    pub fn floor_under(&self, x: f32, y: f32) -> Option<(usize, f32)> {
        let mut best: Option<(usize, f32)> = None;
        for (i, m) in self.monitors.iter().enumerate() {
            let floor = m.floor_y() as f32;
            let spans = x >= m.work.left as f32 && x < m.work.right as f32;
            if !m.work.is_empty()
                && spans
                && floor >= y - EPS
                && best.is_none_or(|(_, b)| floor < b)
            {
                best = Some((i, floor));
            }
        }
        if let Some(p) = self.platform
            && p.spans(x)
            && p.y >= y - EPS
            && best.is_none_or(|(_, b)| p.y < b)
        {
            best = Some((p.monitor, p.y));
        }
        best
    }

    /// Some floor at or below `y` spans column `x`, its end columns included.
    fn floor_spans(&self, x: f32, y: f32) -> bool {
        self.monitors.iter().any(|m| {
            !m.work.is_empty()
                && x >= m.work.left as f32
                && x <= m.work.right as f32
                && m.floor_y() as f32 >= y - EPS
        })
    }

    /// The air just above height `y` in column `x` is on some screen (sides included).
    fn on_screen(&self, x: f32, y: f32) -> bool {
        let y = y - 0.5;
        self.monitors.iter().any(|m| {
            x >= m.bounds.left as f32
                && x <= m.bounds.right as f32
                && y >= m.bounds.top as f32
                && y < m.bounds.bottom as f32
        })
    }

    /// Can Rocky stand at column `x`, height `y`, heading `dir` (negative is left, anything
    /// else right)? His centre and leading side (`margin` px ahead) must both be over a
    /// floor at most `step_up` px above his feet; `walking` also needs that space on a
    /// screen, so he never walks into the dead zone between monitors of different heights.
    ///
    /// Only the leading side is probed, so Rocky can always walk *away* from a wall even
    /// when his trailing side overhangs it (e.g. just after falling past a ledge).
    pub fn fits(&self, x: f32, y: f32, dir: f32, margin: f32, step_up: f32, walking: bool) -> bool {
        let lead = x + if dir < 0.0 { -margin } else { margin };
        [x, lead]
            .into_iter()
            .all(|px| self.floor_spans(px, y - step_up) && (!walking || self.on_screen(px, y)))
    }

    /// [`World::fits`] facing both ways: his whole body is over floors.
    pub fn fits_both(&self, x: f32, y: f32, margin: f32, step_up: f32, walking: bool) -> bool {
        self.fits(x, y, -1.0, margin, step_up, walking)
            && self.fits(x, y, 1.0, margin, step_up, walking)
    }

    /// The smallest y his feet may reach in column `x` with his head (`head_room` px
    /// above the feet) still on screen: below the top of the highest monitor spanning `x`.
    pub fn ceiling_at(&self, x: f32, head_room: f32) -> f32 {
        let spanning = self
            .monitors
            .iter()
            .filter(|m| x >= m.bounds.left as f32 && x <= m.bounds.right as f32)
            .map(|m| m.bounds.top)
            .min();
        let top = spanning.or_else(|| self.monitors.iter().map(|m| m.bounds.top).min());
        top.map_or(f32::MIN, |t| t as f32 + head_room)
    }
}

// --------------------------------------------------------------------------------------
// Flight
// --------------------------------------------------------------------------------------

/// What one [`air_substep`] did.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AirStep {
    /// He hit a wall; `vel.x` was reflected (and damped).
    pub hit_wall: bool,
    /// He reached a floor: `(monitor, impact speed in px/s)`; `pos.y` is on that floor.
    pub touchdown: Option<(usize, f32)>,
    /// The monitor whose floor is below him, if any.
    pub monitor: Option<usize>,
}

/// One semi-implicit Euler substep of ballistic flight at sprite scale `scale`: gravity
/// and air drag, walls (no floor beyond, or a higher floor in the way), the top of the
/// screen, and the floor below.
pub fn air_substep(world: &World, pos: &mut Vec2, vel: &mut Vec2, scale: f32) -> AirStep {
    let margin = MARGIN_1X * scale;
    vel.y = (vel.y + GRAVITY_1X * scale * DT).min(TERMINAL_SPEED_1X * scale);
    vel.x *= 1.0 - AIR_DRAG * DT;
    let mut out = AirStep::default();

    if vel.x != 0.0 {
        let nx = pos.x + vel.x * DT;
        if world.fits(nx, pos.y, vel.x, margin, 0.0, false) {
            pos.x = nx;
        } else {
            vel.x = -vel.x * WALL_RESTITUTION;
            out.hit_wall = true;
        }
    }

    let floor = world.floor_under(pos.x, pos.y);
    let ceiling = world.ceiling_at(pos.x, HEAD_ROOM_1X * scale);
    let mut ny = pos.y + vel.y * DT;
    if ny < ceiling {
        ny = ceiling;
        if vel.y < 0.0 {
            vel.y = -vel.y * CEILING_RESTITUTION;
        }
    }
    match floor {
        Some((i, f)) if ny >= f => {
            pos.y = f;
            out.touchdown = Some((i, vel.y.max(0.0)));
            out.monitor = Some(i);
        }
        Some((i, _)) => {
            pos.y = ny;
            out.monitor = Some(i);
        }
        None => pos.y = ny,
    }
    out
}

// --------------------------------------------------------------------------------------
// Throws
// --------------------------------------------------------------------------------------

const MAX_THROW_SAMPLES: usize = 16;

/// Recent drag positions, to throw Rocky with the cursor's velocity on release.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ThrowTracker {
    /// `(time ms, position)`, oldest first, at most one per timestamp.
    samples: Vec<(u64, Vec2)>,
}

impl ThrowTracker {
    pub fn clear(&mut self) {
        self.samples.clear();
    }

    /// Record where he is at `t_ms`; a later sample at the same time replaces it.
    pub fn push(&mut self, t_ms: u64, p: Vec2) {
        if let Some(last) = self.samples.last_mut()
            && last.0 >= t_ms
        {
            *last = (last.0, p);
            return;
        }
        if self.samples.len() == MAX_THROW_SAMPLES {
            self.samples.remove(0);
        }
        self.samples.push((t_ms, p));
    }

    /// Average velocity (px/s) from the oldest sample within `window_ms` of the newest
    /// one (or, if the cursor rested longer than that, from the newest older sample).
    pub fn velocity(&self, window_ms: u64) -> Vec2 {
        let Some((&(t1, p1), earlier)) = self.samples.split_last() else {
            return Vec2::ZERO;
        };
        let reference = earlier
            .iter()
            .find(|(t, _)| t1 - t <= window_ms)
            .or_else(|| earlier.last());
        match reference {
            Some(&(t0, p0)) if t1 > t0 => (p1 - p0) / ((t1 - t0) as f32 / 1_000.0),
            _ => Vec2::ZERO,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::IRect;

    /// engine.py's centre box on a 1920x1080 screen (`MARGIN` = 64), 1 engine px = 1 px.
    fn engine_box() -> Bounds {
        Bounds {
            left: 64.0,
            top: 64.0,
            right: 1856.0,
            bottom: 1016.0,
        }
    }

    fn engine(rng: &mut Rng) -> (FreeRoam, Vec2) {
        (FreeRoam::new(rng), Vec2::new(960.0, 540.0))
    }

    fn hd() -> Monitor {
        Monitor::with_bottom_taskbar(IRect::from_xywh(0, 0, 1920, 1080), 48, 96)
    }

    // -- engine.py port (tests/test_engine.py) ---------------------------------------

    #[test]
    fn engine_movement_updates_position() {
        let mut rng = Rng::with_seed(1);
        let (mut e, mut p) = engine(&mut rng);
        let old = p;
        e.tick(&mut p, &engine_box(), 1.0, &mut rng);
        assert_ne!(p, old);
        assert_eq!(p, old + Vec2::new(e.vx as f32, e.vy as f32));
    }

    #[test]
    fn engine_bounce_off_right_edge() {
        let mut rng = Rng::with_seed(2);
        let (mut e, mut p) = engine(&mut rng);
        p.x = 1919.0;
        e.vx = 5;
        assert!(e.tick(&mut p, &engine_box(), 1.0, &mut rng));
        assert!(e.vx < 0);
        assert_eq!(p.x, 1856.0);
    }

    #[test]
    fn engine_bounce_off_left_edge() {
        let mut rng = Rng::with_seed(3);
        let (mut e, mut p) = engine(&mut rng);
        p.x = 1.0;
        e.vx = -5;
        e.tick(&mut p, &engine_box(), 1.0, &mut rng);
        assert!(e.vx > 0);
        assert_eq!(p.x, 64.0);
    }

    #[test]
    fn engine_bounce_off_bottom_edge() {
        let mut rng = Rng::with_seed(4);
        let (mut e, mut p) = engine(&mut rng);
        p.y = 1079.0;
        e.vy = 5;
        e.tick(&mut p, &engine_box(), 1.0, &mut rng);
        assert!(e.vy < 0);
    }

    #[test]
    fn engine_bounce_off_top_edge() {
        let mut rng = Rng::with_seed(5);
        let (mut e, mut p) = engine(&mut rng);
        p.y = 1.0;
        e.vy = -5;
        e.tick(&mut p, &engine_box(), 1.0, &mut rng);
        assert!(e.vy > 0);
    }

    #[test]
    fn engine_bounce_is_never_undone_by_random_turn() {
        let mut rng = Rng::with_seed(6);
        let (mut e, mut p) = engine(&mut rng);
        e.turn_chance = 1.0; // engine.py test: random.random() always "turns"
        p.x = 1919.0;
        e.vx = 5;
        e.tick(&mut p, &engine_box(), 1.0, &mut rng);
        assert!(e.vx < 0);
    }

    #[test]
    fn engine_random_turn_picks_a_new_diagonal() {
        let mut rng = Rng::with_seed(7);
        let (mut e, _) = engine(&mut rng);
        e.turn_chance = 1.0;
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..200 {
            e.idle = false;
            e.idle_counter = 0;
            let mut p = Vec2::new(960.0, 540.0);
            e.tick(&mut p, &engine_box(), 1.0, &mut rng);
            assert!(SPEEDS.contains(&e.vx) && SPEEDS.contains(&e.vy));
            seen.insert((e.vx, e.vy));
        }
        assert_eq!(seen.len(), 16, "every diagonal speed pair occurs");
    }

    #[test]
    fn engine_idle_transition() {
        let mut rng = Rng::with_seed(8);
        let (mut e, mut p) = engine(&mut rng);
        e.idle_counter = e.idle_threshold;
        e.tick(&mut p, &engine_box(), 1.0, &mut rng);
        assert!(e.idle);
        assert!(IDLE_TICKS.contains(&e.idle_max));
    }

    #[test]
    fn engine_idle_holds_still_then_resumes_roaming() {
        let mut rng = Rng::with_seed(9);
        let (mut e, mut p) = engine(&mut rng);
        e.start_idle(&mut rng);
        let max = e.idle_max;
        let old = p;
        for _ in 0..max - 1 {
            assert!(!e.tick(&mut p, &engine_box(), 1.0, &mut rng));
            assert!(e.idle);
        }
        assert_eq!(p, old);
        e.tick(&mut p, &engine_box(), 1.0, &mut rng);
        assert!(!e.idle);
        assert_eq!(e.idle_counter, 0);
        assert!(ROAM_TICKS.contains(&e.idle_threshold));
    }

    #[test]
    fn engine_roams_for_threshold_ticks_then_pauses() {
        let mut rng = Rng::with_seed(10);
        let (mut e, mut p) = engine(&mut rng);
        let threshold = e.idle_threshold;
        assert!(ROAM_TICKS.contains(&threshold));
        for _ in 0..threshold - 1 {
            e.tick(&mut p, &engine_box(), 1.0, &mut rng);
            assert!(!e.idle);
        }
        e.tick(&mut p, &engine_box(), 1.0, &mut rng);
        assert!(e.idle);
    }

    #[test]
    fn engine_new_velocity_is_always_diagonal() {
        for seed in 0..64 {
            let e = FreeRoam::new(&mut Rng::with_seed(seed));
            assert!(SPEEDS.contains(&e.vx) && SPEEDS.contains(&e.vy));
            assert_eq!(e.idle_max, FIRST_IDLE_TICKS);
            assert!(!e.idle);
        }
    }

    #[test]
    fn engine_end_drag_resumes_roaming_with_diagonal_velocity() {
        let mut rng = Rng::with_seed(11);
        let (mut e, _) = engine(&mut rng);
        e.vx = 0;
        e.vy = 0;
        e.start_idle(&mut rng);
        e.end_drag(&mut rng);
        assert!(SPEEDS.contains(&e.vx) && SPEEDS.contains(&e.vy));
        assert!(!e.idle);
        assert_eq!(e.idle_counter, 0);
    }

    #[test]
    fn engine_end_drag_keeps_valid_velocity() {
        let mut rng = Rng::with_seed(12);
        let (mut e, _) = engine(&mut rng);
        e.vx = -1;
        e.vy = 2;
        e.end_drag(&mut rng);
        assert_eq!((e.vx, e.vy), (-1, 2));
    }

    #[test]
    fn engine_clamp_centres_on_a_tiny_screen() {
        assert_eq!(clamp_or_mid(5.0, 64.0, 40.0), 52.0);
        assert_eq!(clamp_or_mid(5.0, 10.0, 40.0), 10.0);
        let tiny = Bounds {
            left: 64.0,
            top: 64.0,
            right: 36.0,
            bottom: 36.0,
        };
        let mut rng = Rng::with_seed(13);
        let (mut e, mut p) = engine(&mut rng);
        e.tick(&mut p, &tiny, 1.0, &mut rng);
        assert_eq!(p, Vec2::new(50.0, 50.0));
    }

    #[test]
    fn app_direction_from_velocity() {
        assert_eq!(direction_from_velocity(1, -1), Direction::NE);
        assert_eq!(direction_from_velocity(2, 1), Direction::SE);
        assert_eq!(direction_from_velocity(-1, 2), Direction::SW);
        assert_eq!(direction_from_velocity(-2, -2), Direction::NW);
        assert_eq!(direction_from_velocity(0, -1), Direction::NE);
        assert_eq!(walking_direction(true), Direction::SE);
        assert_eq!(walking_direction(false), Direction::SW);
    }

    #[test]
    fn free_roam_velocity_scales_engine_pixels() {
        let mut e = FreeRoam::new(&mut Rng::with_seed(1));
        e.vx = 2;
        e.vy = -1;
        // 2 engine px/tick at 30 Hz = 60 px/s at 2x, 90 px/s at 3x.
        assert_eq!(e.velocity(1.0), Vec2::new(60.0, -30.0));
        assert_eq!(e.velocity(1.5), Vec2::new(90.0, -45.0));
    }

    // -- sizes ------------------------------------------------------------------------

    #[test]
    fn sizes_follow_the_sprite_contract() {
        assert_eq!(HEAD_ROOM_1X, 44.0);
        assert_eq!(ZIP_HANG_1X, 64.0);
        assert_eq!(ROAM_TOP_1X, 67.0);
        assert_eq!(FOOTSTEP_SUBSTEPS, 100);
        assert_eq!(substeps(1_000), PHYSICS_HZ);
        assert_eq!(SUBSTEPS_PER_ENGINE_TICK, 8);
        let work = IRect::new(0, 0, 1920, 1032);
        assert_eq!(walk_range(work, 2.0), (64.0, 1856.0));
        assert_eq!(
            roam_bounds(work, 2.0),
            Bounds {
                left: 64.0,
                top: 134.0,
                right: 1856.0,
                bottom: 1032.0
            }
        );
        assert_eq!(walk_range(work, 3.0), (96.0, 1824.0));
    }

    // -- world ------------------------------------------------------------------------

    #[test]
    fn floor_under_picks_the_first_floor_below() {
        let w = World::new(&[
            hd(),
            Monitor::with_bottom_taskbar(IRect::from_xywh(0, 1080, 1920, 1080), 40, 96),
            Monitor::with_bottom_taskbar(IRect::from_xywh(1920, 200, 1920, 1080), 48, 96),
        ]);
        assert_eq!(w.floor_under(500.0, 100.0), Some((0, 1032.0)));
        assert_eq!(w.floor_under(500.0, 1032.0), Some((0, 1032.0)));
        assert_eq!(
            w.floor_under(500.0, 1040.0),
            Some((1, 2120.0)),
            "the monitor below"
        );
        assert_eq!(
            w.floor_under(1920.0, 0.0),
            Some((2, 1232.0)),
            "seams go right"
        );
        assert_eq!(w.floor_under(1919.9, 0.0), Some((0, 1032.0)));
        assert_eq!(w.floor_under(500.0, 2200.0), None);
        assert_eq!(w.floor_under(-1.0, 0.0), None);
    }

    #[test]
    fn walls_at_outer_edges_and_higher_neighbours() {
        let higher = Monitor::with_bottom_taskbar(IRect::from_xywh(1920, -400, 1920, 1080), 48, 96);
        let w = World::new(&[hd(), higher]);
        let fits = |x, dir| w.fits(x, 1032.0, dir, 64.0, 6.0, true);
        assert!(fits(1856.0, 1.0), "the walkable edge itself");
        assert!(!fits(1856.5, 1.0), "the higher floor is a wall");
        assert!(fits(1856.5, -1.0), "but he can walk away from it");
        assert!(fits(64.0, -1.0));
        assert!(!fits(63.5, -1.0), "the outer edge");
    }

    #[test]
    fn a_lower_neighbour_is_open_unless_out_of_sight() {
        let lower = Monitor::with_bottom_taskbar(IRect::from_xywh(1920, 200, 1920, 1080), 48, 96);
        let w = World::new(&[hd(), lower]);
        assert!(w.fits(1900.0, 1032.0, 1.0, 64.0, 6.0, true));
        // Entirely below his floor: walking there would cross the dead zone.
        let far_below =
            Monitor::with_bottom_taskbar(IRect::from_xywh(1920, 1200, 1920, 1080), 48, 96);
        let w = World::new(&[hd(), far_below]);
        assert!(!w.fits(1900.0, 1032.0, 1.0, 64.0, 6.0, true));
        assert!(
            w.fits(1900.0, 1032.0, 1.0, 64.0, 0.0, false),
            "but a throw flies over"
        );
    }

    #[test]
    fn ceiling_keeps_his_head_on_the_highest_screen() {
        let tall = Monitor::with_bottom_taskbar(IRect::from_xywh(1920, -200, 2560, 1440), 60, 144);
        let w = World::new(&[hd(), tall]);
        assert_eq!(w.ceiling_at(500.0, 128.0), 128.0);
        assert_eq!(w.ceiling_at(2500.0, 128.0), -72.0);
        assert_eq!(w.ceiling_at(1920.0, 128.0), -72.0);
        assert_eq!(
            w.ceiling_at(-500.0, 128.0),
            -72.0,
            "off every monitor: the desktop top"
        );
        assert_eq!(World::default().ceiling_at(0.0, 128.0), f32::MIN);
    }

    #[test]
    fn the_platform_is_a_one_way_floor() {
        let mut w = World::new(&[hd()]);
        w.set_platform(Some(Platform {
            left: 400.0,
            right: 1000.0,
            y: 600.0,
            monitor: 0,
        }));
        assert_eq!(w.floor_under(500.0, 100.0), Some((0, 600.0)), "from above");
        assert_eq!(
            w.floor_under(500.0, 600.0),
            Some((0, 600.0)),
            "standing on it"
        );
        assert_eq!(w.floor_under(500.0, 700.0), Some((0, 1032.0)), "from below");
        assert_eq!(w.floor_under(1000.0, 100.0), Some((0, 1032.0)), "half-open");
        assert_eq!(w.floor_under(399.9, 100.0), Some((0, 1032.0)));
        let p = w.platform().unwrap();
        assert!(p.carries(400.0, 600.2) && !p.carries(400.0, 601.0) && !p.carries(1000.0, 600.0));
        w.set_platform(None);
        assert_eq!(w.floor_under(500.0, 100.0), Some((0, 1032.0)));
    }

    #[test]
    fn falling_onto_the_platform_touches_down_on_it() {
        let mut w = World::new(&[hd()]);
        w.set_platform(Some(Platform {
            left: 400.0,
            right: 1000.0,
            y: 600.0,
            monitor: 0,
        }));
        let (mut p, mut v) = (Vec2::new(500.0, 590.0), Vec2::new(0.0, 900.0));
        let mut touched = None;
        for _ in 0..PHYSICS_HZ {
            if let Some(t) = air_substep(&w, &mut p, &mut v, 2.0).touchdown {
                touched = Some(t);
                break;
            }
        }
        assert_eq!(touched.map(|t| t.0), Some(0));
        assert_eq!(p.y, 600.0);
        // Thrown up from below, he flies straight through it, then lands on it from above.
        let (mut p, mut v) = (Vec2::new(500.0, 1000.0), Vec2::new(0.0, -1500.0));
        let (mut highest, mut landed) = (p.y, None);
        for _ in 0..PHYSICS_HZ * 3 {
            let out = air_substep(&w, &mut p, &mut v, 2.0);
            highest = highest.min(p.y);
            if out.touchdown.is_some() {
                landed = Some(p.y);
                break;
            }
        }
        assert!(highest < 600.0, "passed the roof: {highest}");
        assert_eq!(landed, Some(600.0), "and came down on it");
    }

    // -- flight -----------------------------------------------------------------------

    #[test]
    fn free_fall_follows_half_g_t_squared() {
        let w = World::new(&[Monitor::with_bottom_taskbar(
            IRect::from_xywh(0, 0, 1920, 4000),
            0,
            96,
        )]);
        let (mut p, mut v) = (Vec2::new(500.0, 200.0), Vec2::ZERO);
        for _ in 0..PHYSICS_HZ / 2 {
            assert_eq!(air_substep(&w, &mut p, &mut v, 2.0).touchdown, None);
        }
        let expected = 0.5 * GRAVITY_1X * 2.0 * 0.25; // 225 px in 0.5 s at 2x
        assert!(
            (p.y - 200.0 - expected).abs() < expected * 0.01,
            "fell {}",
            p.y - 200.0
        );
        assert!((v.y - GRAVITY_1X).abs() < 1.0, "v = g t");
        assert_eq!(p.x, 500.0);
    }

    #[test]
    fn touchdown_reports_the_impact_and_lands_flush() {
        let w = World::new(&[hd()]);
        let (mut p, mut v) = (Vec2::new(500.0, 1031.0), Vec2::new(0.0, 600.0));
        let out = air_substep(&w, &mut p, &mut v, 2.0);
        let (m, impact) = out.touchdown.expect("touched down");
        assert_eq!(m, 0);
        assert!((impact - 607.5).abs() < 0.01, "{impact}");
        assert_eq!(p.y, 1032.0);
    }

    #[test]
    fn walls_reflect_and_damp_horizontal_speed() {
        let w = World::new(&[hd()]);
        let (mut p, mut v) = (Vec2::new(1856.0, 500.0), Vec2::new(800.0, 0.0));
        let out = air_substep(&w, &mut p, &mut v, 2.0);
        assert!(out.hit_wall);
        assert_eq!(p.x, 1856.0);
        assert!(v.x < 0.0 && v.x > -800.0 * WALL_RESTITUTION);
    }

    #[test]
    fn the_top_of_the_screen_bounces_him_down() {
        let w = World::new(&[hd()]);
        let (mut p, mut v) = (Vec2::new(500.0, 90.0), Vec2::new(0.0, -2000.0));
        air_substep(&w, &mut p, &mut v, 2.0);
        assert_eq!(p.y, 88.0, "head at y = 0");
        assert!(v.y > 0.0 && v.y < 2000.0 * CEILING_RESTITUTION);
    }

    #[test]
    fn falling_terminal_speed_is_capped() {
        let w = World::new(&[Monitor::with_bottom_taskbar(
            IRect::from_xywh(0, 0, 1920, 100_000),
            0,
            96,
        )]);
        let (mut p, mut v) = (Vec2::new(500.0, 200.0), Vec2::ZERO);
        for _ in 0..PHYSICS_HZ * 5 {
            air_substep(&w, &mut p, &mut v, 2.0);
        }
        assert_eq!(v.y, TERMINAL_SPEED_1X * 2.0);
    }

    // -- throws -----------------------------------------------------------------------

    fn assert_close(v: Vec2, want: Vec2) {
        assert!(v.distance(want) < 0.01, "{v:?} != {want:?}");
    }

    #[test]
    fn throw_velocity_uses_the_recent_window() {
        let mut t = ThrowTracker::default();
        t.push(0, Vec2::new(0.0, 0.0));
        t.push(500, Vec2::new(10.0, 0.0)); // a slow start, outside the window
        for i in 1..=6u64 {
            t.push(
                500 + 16 * i,
                Vec2::new(10.0 + 16.0 * i as f32, -8.0 * i as f32),
            );
        }
        assert_close(t.velocity(THROW_WINDOW_MS), Vec2::new(1000.0, -500.0));
    }

    #[test]
    fn throw_samples_at_the_same_time_collapse() {
        let mut t = ThrowTracker::default();
        t.push(100, Vec2::new(900.0, 900.0)); // where the drag started
        t.push(100, Vec2::new(0.0, 0.0)); // the first move, in the same tick
        t.push(150, Vec2::new(50.0, 0.0));
        assert_close(t.velocity(THROW_WINDOW_MS), Vec2::new(1000.0, 0.0));
    }

    #[test]
    fn a_rested_cursor_throws_nothing() {
        let mut t = ThrowTracker::default();
        assert_eq!(t.velocity(THROW_WINDOW_MS), Vec2::ZERO);
        t.push(0, Vec2::new(5.0, 5.0));
        assert_eq!(t.velocity(THROW_WINDOW_MS), Vec2::ZERO);
        t.push(800, Vec2::new(5.0, 5.0));
        assert_eq!(t.velocity(THROW_WINDOW_MS), Vec2::ZERO);
        t.clear();
        assert_eq!(t.velocity(THROW_WINDOW_MS), Vec2::ZERO);
    }

    #[test]
    fn throw_history_is_bounded() {
        let mut t = ThrowTracker::default();
        for i in 0..1_000u64 {
            t.push(i, Vec2::new(i as f32, 0.0));
        }
        assert_eq!(t.samples.len(), MAX_THROW_SAMPLES);
        assert_close(t.velocity(THROW_WINDOW_MS), Vec2::new(1000.0, 0.0));
    }
}
