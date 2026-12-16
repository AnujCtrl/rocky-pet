//! The Xenonite stunt: ladder placement, building, climbing, zipline planning and riding.
//! **Owned by W1.**
//!
//! Props are plain data (`io::Prop`) so placement and traversal are unit-tested here;
//! `gfx::props_view` (W3) draws them and the shell shows them in a click-through window.
//!
//! A stunt has three stages, each with its own prop:
//! 1. **Build**: a ladder rises from the floor at Rocky's column (`progress` 0 -> 1) while
//!    he stands at its foot.
//! 2. **Climb**: he climbs the finished ladder to its top.
//! 3. **Zip**: a cable runs from just above the ladder top diagonally down across the
//!    monitor, sagging like a parabola ([`cable_point`]); he hangs from it by his claws,
//!    speeds up under gravity and lets go above the floor at the far end, where the body's
//!    ordinary gravity takes over (fall, land, micro-bounce).
//!
//! Climbing onto the ship ([`ShipClimbRun`]) reuses the ladder: Rocky walks under the hull
//! (**Approach**, driven by the body's floor walker), builds a ladder from the floor up to
//! the hull roof (**Build**) and climbs it (**Climb**); on arrival the ladder is cleared
//! and he stands on the roof.

use std::ops::RangeInclusive;

use fastrand::Rng;

use super::physics::{DT, GRAVITY_1X, MARGIN_1X, ZIP_HANG_1X, substeps, walking_direction};
use crate::anim::{AnimState, Direction};
use crate::geom::{IRect, IVec2, Vec2};
use crate::io::Prop;

/// The ladder is this fraction of the work area's height.
pub const LADDER_HEIGHT: RangeInclusive<f32> = 0.40..=0.65;
/// No stunt on a monitor too short for a ladder this tall (1x px).
pub const MIN_LADDER_1X: f32 = 48.0;
/// The cable's top end stays this far below the top of the work area (1x px).
pub const TOP_MARGIN_1X: f32 = 8.0;
/// The zipline spans at least this fraction of the work area's width.
pub const MIN_SPAN: f32 = 0.30;
/// ...and this fraction of the room towards the side it heads for.
pub const SPAN_OF_ROOM: RangeInclusive<f32> = 0.60..=0.95;
/// He lets go this fraction of the ladder height above the floor...
pub const DROP_OF_LADDER: RangeInclusive<f32> = 0.15..=0.30;
/// ...but at least this high (1x px), for a visible fall and bounce.
pub const MIN_DROP_1X: f32 = 16.0;
/// Cable sag at mid-span per px of cable length (kept below a quarter of the cable's
/// drop, so the cable runs downhill all the way and his lowest point is the far end).
pub const SAG_PER_LENGTH: f32 = 0.05;
/// Chance of heading for the roomier side when both sides have room.
pub const PREFER_ROOMIER: f32 = 0.75;
/// How long building the ladder takes.
pub const BUILD_MS: u32 = 1_500;
/// Climbing speed (1x px/s).
pub const CLIMB_SPEED_1X: f32 = 75.0;
/// Speed along the cable when he pushes off the ladder top (1x px/s).
pub const ZIP_START_SPEED_1X: f32 = 30.0;
pub const ZIP_MIN_SPEED_1X: f32 = 30.0;
pub const ZIP_MAX_SPEED_1X: f32 = 260.0;
/// Fraction of gravity's pull along the cable that survives the trolley's friction.
pub const ZIP_GRAVITY: f32 = 0.5;
/// Speed-proportional drag on the cable, per second.
pub const ZIP_DRAG: f32 = 0.6;

fn uniform(rng: &mut Rng, range: &RangeInclusive<f32>) -> f32 {
    range.start() + (range.end() - range.start()) * rng.f32()
}

/// Where a stunt happens, in screen pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StuntPlan {
    /// The ladder's column; Rocky's foot anchor while building and climbing.
    pub ladder_x: i32,
    /// The floor (`Monitor::floor_y`).
    pub bottom_y: i32,
    /// Where his feet are at the top of the ladder.
    pub top_y: i32,
    /// The cable's upper end: straight above the ladder top, at his raised claws.
    pub zip_from: IVec2,
    /// The cable's lower end, across the monitor.
    pub zip_to: IVec2,
    /// How far the cable sags below the straight line at mid-span.
    pub sag: f32,
}

impl StuntPlan {
    pub fn zips_right(&self) -> bool {
        self.zip_to.x > self.zip_from.x
    }

    pub fn ladder(&self, progress: f32) -> Prop {
        Prop::Ladder {
            x: self.ladder_x,
            bottom_y: self.bottom_y,
            top_y: self.top_y,
            progress: progress.clamp(0.0, 1.0),
        }
    }

    pub fn zipline(&self) -> Prop {
        Prop::Zipline {
            from: self.zip_from,
            to: self.zip_to,
            sag: self.sag,
            progress: 1.0,
        }
    }

    pub fn cable_point(&self, u: f32) -> Vec2 {
        cable_point(self.zip_from, self.zip_to, self.sag, u)
    }

    pub fn cable_tangent(&self, u: f32) -> Vec2 {
        cable_tangent(self.zip_from, self.zip_to, self.sag, u)
    }
}

/// The point at parameter `u` (0 = `from`, 1 = `to`) of a cable that sags `sag` px below
/// the straight line at mid-span: `lerp(from, to, u) + (0, 4 * sag * u * (1 - u))`.
/// Renderers should draw `Prop::Zipline` with this same curve.
pub fn cable_point(from: IVec2, to: IVec2, sag: f32, u: f32) -> Vec2 {
    from.as_vec2().lerp(to.as_vec2(), u) + Vec2::new(0.0, 4.0 * sag * u * (1.0 - u))
}

/// `d cable_point / du`.
pub fn cable_tangent(from: IVec2, to: IVec2, sag: f32, u: f32) -> Vec2 {
    (to - from).as_vec2() + Vec2::new(0.0, 4.0 * sag * (1.0 - 2.0 * u))
}

/// Plan a stunt on a monitor whose work area is `work`, for Rocky standing at column
/// `foot_x` at sprite scale `scale`. `None` when the monitor is too small.
///
/// The ladder goes up where he stands (clamped inside the side margins); the zipline heads
/// for the side with room (usually the roomier one), so it always crosses a good part of
/// the screen, and ends low enough that his feet hang `drop` px above the floor.
pub fn plan_stunt(work: IRect, foot_x: f32, scale: u32, rng: &mut Rng) -> Option<StuntPlan> {
    let s = scale.max(1) as f32;
    let margin = MARGIN_1X * s;
    let hang = ZIP_HANG_1X * s;
    let floor = work.bottom as f32;
    let (lo, hi) = (
        (work.left as f32 + margin).ceil(),
        (work.right as f32 - margin).floor(),
    );
    let usable = hi - lo;
    if usable < 4.0 * margin {
        return None;
    }
    let max_height = floor - (work.top as f32 + TOP_MARGIN_1X * s + hang);
    let height = (uniform(rng, &LADDER_HEIGHT) * work.height() as f32)
        .min(max_height)
        .round();
    if height < MIN_LADDER_1X * s {
        return None;
    }

    let x = if foot_x.is_finite() {
        foot_x.round().clamp(lo, hi)
    } else {
        ((lo + hi) * 0.5).round()
    };
    // At least one side always has `min_span` of room: it is at most half the usable width.
    let min_span = (MIN_SPAN * work.width() as f32).min(usable * 0.5);
    let (room_left, room_right) = (x - lo, hi - x);
    let right = if room_left >= min_span && room_right >= min_span {
        let roomier_is_right = room_right >= room_left;
        if rng.f32() < PREFER_ROOMIER {
            roomier_is_right
        } else {
            !roomier_is_right
        }
    } else {
        room_right >= min_span
    };
    let room = if right { room_right } else { room_left };
    let span = (room * uniform(rng, &SPAN_OF_ROOM))
        .clamp(min_span, room)
        .floor();

    let top_y = floor - height;
    let drop = (height * uniform(rng, &DROP_OF_LADDER))
        .max(MIN_DROP_1X * s)
        .min(height * 0.6)
        .round();
    let zip_from = IVec2::new(x as i32, (top_y - hang) as i32);
    let end_x = if right { x + span } else { x - span };
    let zip_to = IVec2::new(end_x as i32, (floor - drop - hang) as i32);
    let fall = (zip_to.y - zip_from.y) as f32;
    let length = zip_from.as_vec2().distance(zip_to.as_vec2());
    let sag = (SAG_PER_LENGTH * length).min(0.2 * fall).max(0.0);

    Some(StuntPlan {
        ladder_x: x as i32,
        bottom_y: work.bottom,
        top_y: top_y as i32,
        zip_from,
        zip_to,
        sag,
    })
}

/// Which part of the stunt is running.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StuntStage {
    Build,
    Climb,
    Zip,
}

/// What one [`StuntRun::advance`] substep did.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StuntStep {
    Continue,
    /// The ladder is built; he starts climbing.
    ClimbStarted,
    /// He reached the ladder top and pushed off on the zipline.
    ZipStarted,
    /// He let go at the far end of the cable with this velocity (px/s).
    Detached {
        vel: Vec2,
    },
}

/// A stunt in progress.
#[derive(Clone, Debug, PartialEq)]
pub struct StuntRun {
    plan: StuntPlan,
    stage: StuntStage,
    /// Substeps spent building.
    built: u32,
    /// Pixels climbed.
    climbed: f32,
    /// Position along the cable, 0..=1.
    u: f32,
    /// Speed along the cable, px/s.
    speed: f32,
}

impl StuntRun {
    pub fn new(plan: StuntPlan) -> Self {
        Self {
            plan,
            stage: StuntStage::Build,
            built: 0,
            climbed: 0.0,
            u: 0.0,
            speed: 0.0,
        }
    }

    pub fn plan(&self) -> &StuntPlan {
        &self.plan
    }

    pub fn stage(&self) -> StuntStage {
        self.stage
    }

    /// Rocky's foot anchor at sprite scale `scale`.
    pub fn foot(&self, scale: f32) -> Vec2 {
        let x = self.plan.ladder_x as f32;
        match self.stage {
            StuntStage::Build => Vec2::new(x, self.plan.bottom_y as f32),
            StuntStage::Climb => Vec2::new(x, self.plan.bottom_y as f32 - self.climbed),
            StuntStage::Zip => self.plan.cable_point(self.u) + Vec2::new(0.0, ZIP_HANG_1X * scale),
        }
    }

    /// His velocity in px/s (what he keeps if the stunt is abandoned mid-air).
    pub fn velocity(&self, scale: f32) -> Vec2 {
        match self.stage {
            StuntStage::Build => Vec2::ZERO,
            StuntStage::Climb => Vec2::new(0.0, -CLIMB_SPEED_1X * scale),
            StuntStage::Zip => self.plan.cable_tangent(self.u).normalized() * self.speed,
        }
    }

    /// The prop to show: the ladder while building and climbing, then the zipline.
    pub fn prop(&self) -> Prop {
        match self.stage {
            StuntStage::Build => self
                .plan
                .ladder(self.built as f32 / substeps(BUILD_MS) as f32),
            StuntStage::Climb => self.plan.ladder(1.0),
            StuntStage::Zip => self.plan.zipline(),
        }
    }

    /// Facing: towards the zip direction, away from the viewer while climbing.
    pub fn facing(&self) -> Direction {
        let walk = walking_direction(self.plan.zips_right());
        match self.stage {
            StuntStage::Climb => match walk {
                Direction::SE => Direction::NE,
                _ => Direction::NW,
            },
            StuntStage::Build | StuntStage::Zip => walk,
        }
    }

    /// The locomotion pose: standing while building, then `Climb` and `Zip`.
    pub fn mode(&self) -> AnimState {
        match self.stage {
            StuntStage::Build => AnimState::Idle,
            StuntStage::Climb => AnimState::Climb,
            StuntStage::Zip => AnimState::Zip,
        }
    }

    /// Advance one physics substep at sprite scale `scale`.
    pub fn advance(&mut self, scale: f32) -> StuntStep {
        match self.stage {
            StuntStage::Build => {
                self.built += 1;
                if self.built >= substeps(BUILD_MS) {
                    self.stage = StuntStage::Climb;
                    return StuntStep::ClimbStarted;
                }
            }
            StuntStage::Climb => {
                let height = (self.plan.bottom_y - self.plan.top_y) as f32;
                self.climbed = (self.climbed + CLIMB_SPEED_1X * scale * DT).min(height);
                if self.climbed >= height {
                    self.stage = StuntStage::Zip;
                    self.u = 0.0;
                    self.speed = ZIP_START_SPEED_1X * scale;
                    return StuntStep::ZipStarted;
                }
            }
            StuntStage::Zip => {
                let tangent = self.plan.cable_tangent(self.u);
                let length = tangent.length().max(1.0);
                let downhill = tangent.y / length;
                let accel = ZIP_GRAVITY * GRAVITY_1X * scale * downhill - ZIP_DRAG * self.speed;
                self.speed = (self.speed + accel * DT)
                    .clamp(ZIP_MIN_SPEED_1X * scale, ZIP_MAX_SPEED_1X * scale);
                self.u += self.speed * DT / length;
                if self.u >= 1.0 {
                    self.u = 1.0;
                    return StuntStep::Detached {
                        vel: self.velocity(scale),
                    };
                }
            }
        }
        StuntStep::Continue
    }
}

// --------------------------------------------------------------------------------------
// Climbing onto the ship
// --------------------------------------------------------------------------------------

/// How long building the ladder up to the ship takes.
pub const SHIP_BUILD_MS: u32 = 1_200;
/// The ladder stands, and a wandering Rocky turns, this far inside the hull's ends (1x px).
pub const SHIP_EDGE_1X: f32 = 12.0;
/// The hull roof must be at least this far above the floor for a ladder (1x px).
pub const MIN_SHIP_CLIMB_1X: f32 = 12.0;

/// Which part of a climb onto the ship is running.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShipClimbStage {
    /// Walking along the floor to the ladder's column (no prop yet).
    Approach,
    Build,
    Climb,
}

/// What one [`ShipClimbRun::advance`] substep did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShipClimbStep {
    Continue,
    /// The ladder is built; he starts climbing.
    ClimbStarted,
    /// His feet reached the hull roof.
    Arrived,
}

/// A climb from the floor onto the ship's hull roof.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShipClimbRun {
    /// The ladder's column (where he builds and climbs).
    pub ladder_x: i32,
    /// The floor at the ladder's foot.
    pub bottom_y: i32,
    /// The hull roof: where his feet end up.
    pub top_y: i32,
    stage: ShipClimbStage,
    /// Substeps spent building.
    built: u32,
    /// Pixels climbed.
    climbed: f32,
}

impl ShipClimbRun {
    /// A climb that first walks to `ladder_x` on the floor at `bottom_y`.
    pub fn new(ladder_x: i32, bottom_y: i32, top_y: i32) -> Self {
        Self {
            ladder_x,
            bottom_y,
            top_y,
            stage: ShipClimbStage::Approach,
            built: 0,
            climbed: 0.0,
        }
    }

    pub fn stage(&self) -> ShipClimbStage {
        self.stage
    }

    /// He reached the ladder's column, standing on the floor at `floor_y`: start building.
    pub fn start_build(&mut self, floor_y: i32) {
        self.bottom_y = floor_y;
        self.stage = ShipClimbStage::Build;
        self.built = 0;
        self.climbed = 0.0;
    }

    /// The ladder (growing while building, complete while climbing); none while walking.
    pub fn prop(&self) -> Option<Prop> {
        let ladder = |progress: f32| Prop::Ladder {
            x: self.ladder_x,
            bottom_y: self.bottom_y,
            top_y: self.top_y,
            progress: progress.clamp(0.0, 1.0),
        };
        match self.stage {
            ShipClimbStage::Approach => None,
            ShipClimbStage::Build => {
                Some(ladder(self.built as f32 / substeps(SHIP_BUILD_MS) as f32))
            }
            ShipClimbStage::Climb => Some(ladder(1.0)),
        }
    }

    /// His foot anchor while building or climbing (`None` while walking: the body moves him).
    pub fn foot(&self) -> Option<Vec2> {
        let x = self.ladder_x as f32;
        match self.stage {
            ShipClimbStage::Approach => None,
            ShipClimbStage::Build => Some(Vec2::new(x, self.bottom_y as f32)),
            ShipClimbStage::Climb => Some(Vec2::new(x, self.bottom_y as f32 - self.climbed)),
        }
    }

    /// The locomotion pose: walking, standing while building, then climbing.
    pub fn mode(&self) -> AnimState {
        match self.stage {
            ShipClimbStage::Approach => AnimState::Run,
            ShipClimbStage::Build => AnimState::Idle,
            ShipClimbStage::Climb => AnimState::Climb,
        }
    }

    /// Facing while climbing: away from the viewer, on the side he was facing.
    pub fn climb_facing(facing: Direction) -> Direction {
        if facing.faces_right() {
            Direction::NE
        } else {
            Direction::NW
        }
    }

    /// Advance one physics substep at sprite scale `scale` (nothing while approaching).
    pub fn advance(&mut self, scale: f32) -> ShipClimbStep {
        match self.stage {
            ShipClimbStage::Approach => {}
            ShipClimbStage::Build => {
                self.built += 1;
                if self.built >= substeps(SHIP_BUILD_MS) {
                    self.stage = ShipClimbStage::Climb;
                    return ShipClimbStep::ClimbStarted;
                }
            }
            ShipClimbStage::Climb => {
                let height = (self.bottom_y - self.top_y).max(0) as f32;
                self.climbed = (self.climbed + CLIMB_SPEED_1X * scale * DT).min(height);
                if self.climbed >= height {
                    return ShipClimbStep::Arrived;
                }
            }
        }
        ShipClimbStep::Continue
    }
}

// --------------------------------------------------------------------------------------
// Climbing down from the ship
// --------------------------------------------------------------------------------------

/// How long letting the ladder down from the hull roof takes.
pub const SHIP_UNROLL_MS: u32 = 700;

/// Which part of a climb down from the ship is running.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShipDescentStage {
    /// Walking along the roof to the ladder's column (no prop yet).
    Approach,
    /// The ladder unrolls from the roof down to the floor.
    Unroll,
    Climb,
}

/// What one [`ShipDescentRun::advance`] substep did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShipDescentStep {
    Continue,
    /// His feet reached the floor.
    Arrived,
}

/// A climb from the ship's hull roof down to the taskbar: the mirror of [`ShipClimbRun`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShipDescentRun {
    pub ladder_x: i32,
    /// The hull roof he starts from.
    pub top_y: i32,
    /// The taskbar floor.
    pub bottom_y: i32,
    stage: ShipDescentStage,
    /// Substeps spent unrolling.
    unrolled: u32,
    /// Pixels climbed down.
    climbed: f32,
}

impl ShipDescentRun {
    pub fn new(ladder_x: i32, top_y: i32, bottom_y: i32) -> Self {
        Self {
            ladder_x,
            top_y,
            bottom_y,
            stage: ShipDescentStage::Approach,
            unrolled: 0,
            climbed: 0.0,
        }
    }

    pub fn stage(&self) -> ShipDescentStage {
        self.stage
    }

    /// He stands at the ladder's column: let it down.
    pub fn start_unroll(&mut self) {
        self.stage = ShipDescentStage::Unroll;
        self.unrolled = 0;
        self.climbed = 0.0;
    }

    /// The ladder, growing downwards from the roof while it unrolls.
    pub fn prop(&self) -> Option<Prop> {
        let len = (self.bottom_y - self.top_y).max(0) as f32;
        let down = match self.stage {
            ShipDescentStage::Approach => return None,
            ShipDescentStage::Unroll => self.unrolled as f32 / substeps(SHIP_UNROLL_MS) as f32,
            ShipDescentStage::Climb => 1.0,
        };
        Some(Prop::Ladder {
            x: self.ladder_x,
            bottom_y: self.top_y + (len * down.clamp(0.0, 1.0)).round() as i32,
            top_y: self.top_y,
            progress: 1.0,
        })
    }

    /// His foot anchor (`None` while walking: the body moves him).
    pub fn foot(&self) -> Option<Vec2> {
        let x = self.ladder_x as f32;
        match self.stage {
            ShipDescentStage::Approach => None,
            ShipDescentStage::Unroll => Some(Vec2::new(x, self.top_y as f32)),
            ShipDescentStage::Climb => Some(Vec2::new(x, self.top_y as f32 + self.climbed)),
        }
    }

    pub fn mode(&self) -> AnimState {
        match self.stage {
            ShipDescentStage::Approach => AnimState::Run,
            ShipDescentStage::Unroll => AnimState::Idle,
            ShipDescentStage::Climb => AnimState::Climb,
        }
    }

    /// Advance one physics substep at sprite scale `scale` (nothing while approaching).
    pub fn advance(&mut self, scale: f32) -> ShipDescentStep {
        match self.stage {
            ShipDescentStage::Approach => {}
            ShipDescentStage::Unroll => {
                self.unrolled += 1;
                if self.unrolled >= substeps(SHIP_UNROLL_MS) {
                    self.stage = ShipDescentStage::Climb;
                }
            }
            ShipDescentStage::Climb => {
                let height = (self.bottom_y - self.top_y).max(0) as f32;
                self.climbed = (self.climbed + CLIMB_SPEED_1X * scale * DT).min(height);
                if self.climbed >= height {
                    return ShipDescentStep::Arrived;
                }
            }
        }
        ShipDescentStep::Continue
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 1080p work area above a 48 px taskbar.
    const WORK: IRect = IRect::new(0, 0, 1920, 1032);

    fn plan(seed: u64, foot_x: f32) -> StuntPlan {
        plan_stunt(WORK, foot_x, 2, &mut Rng::with_seed(seed)).expect("room for a stunt")
    }

    /// Run a stunt to the end, returning every foot position and the steps that happened.
    fn ride(plan: StuntPlan) -> (Vec<Vec2>, Vec<StuntStep>) {
        let mut run = StuntRun::new(plan);
        let (mut feet, mut steps) = (vec![run.foot(2.0)], Vec::new());
        for _ in 0..100_000 {
            let step = run.advance(2.0);
            feet.push(run.foot(2.0));
            if step != StuntStep::Continue {
                steps.push(step);
            }
            if matches!(step, StuntStep::Detached { .. }) {
                return (feet, steps);
            }
        }
        panic!("the stunt never ended");
    }

    #[test]
    fn ladder_height_is_40_to_65_percent_of_the_work_area() {
        let (mut lowest, mut highest) = (f32::MAX, f32::MIN);
        for seed in 0..200 {
            let p = plan(seed, 960.0);
            assert_eq!(p.bottom_y, 1032);
            let h = (p.bottom_y - p.top_y) as f32 / 1032.0;
            assert!((0.399..=0.651).contains(&h), "seed {seed}: {h}");
            lowest = lowest.min(h);
            highest = highest.max(h);
        }
        assert!(lowest < 0.43 && highest > 0.62, "the whole range is used");
    }

    #[test]
    fn ladder_stands_where_rocky_stands_inside_the_margins() {
        assert_eq!(plan(1, 700.0).ladder_x, 700);
        assert_eq!(plan(1, 700.4).ladder_x, 700);
        assert_eq!(plan(1, 10.0).ladder_x, 64);
        assert_eq!(plan(1, 5000.0).ladder_x, 1856);
        assert_eq!(plan(1, f32::NAN).ladder_x, 960);
    }

    #[test]
    fn zipline_heads_for_the_side_with_room() {
        for seed in 0..50 {
            assert!(plan(seed, 100.0).zips_right(), "seed {seed}");
            assert!(!plan(seed, 1800.0).zips_right(), "seed {seed}");
        }
        let rightwards = (0..200).filter(|&s| plan(s, 700.0).zips_right()).count();
        assert!(
            (120..=180).contains(&rightwards),
            "mostly towards the roomier right: {rightwards}"
        );
    }

    #[test]
    fn zipline_crosses_the_monitor_downhill_and_stays_on_it() {
        for seed in 0..200 {
            for foot_x in [64.0, 500.0, 960.0, 1400.0, 1856.0] {
                let p = plan(seed, foot_x);
                assert_eq!(p.zip_from, IVec2::new(p.ladder_x, p.top_y - 128));
                assert!(p.zip_from.y >= 16, "cable top stays below the top margin");
                let span = (p.zip_to.x - p.zip_from.x).abs();
                assert!(
                    span as f32 >= 0.3 * 1920.0 - 1.0,
                    "seed {seed}: span {span}"
                );
                assert!((64..=1856).contains(&p.zip_to.x), "seed {seed}: {p:?}");
                let fall = (p.zip_to.y - p.zip_from.y) as f32;
                assert!(fall > 0.0, "downhill");
                assert!(p.sag > 0.0 && 4.0 * p.sag < fall, "gentle, monotonic sag");
                // His feet hang 128 px under the cable and end above the floor.
                let end_feet = p.zip_to.y + 128;
                assert!((1032 - 310..=1032 - 32).contains(&end_feet), "seed {seed}");
            }
        }
    }

    #[test]
    fn small_monitors_get_no_stunt() {
        let mut rng = Rng::with_seed(1);
        let short = IRect::new(0, 0, 1920, 180); // 180 - 16 - 128 = 36 px of ladder at most
        assert_eq!(plan_stunt(short, 900.0, 2, &mut rng), None);
        let narrow = IRect::new(0, 0, 300, 1032); // 300 - 128 = 172 < 4 margins
        assert_eq!(plan_stunt(narrow, 150.0, 2, &mut rng), None);
        assert!(plan_stunt(IRect::new(0, 0, 640, 480), 320.0, 2, &mut rng).is_some());
    }

    #[test]
    fn short_monitors_cap_the_ladder_below_the_top() {
        let work = IRect::new(0, 100, 1920, 400); // 300 px tall
        for seed in 0..50 {
            let p = plan_stunt(work, 900.0, 2, &mut Rng::with_seed(seed)).unwrap();
            assert!(p.zip_from.y >= 100 + 16, "{p:?}");
            assert!(p.top_y < p.bottom_y);
        }
    }

    #[test]
    fn plans_scale_with_the_sprite() {
        let p = plan_stunt(
            IRect::new(0, 0, 3840, 2100),
            10.0,
            4,
            &mut Rng::with_seed(3),
        )
        .unwrap();
        assert_eq!(p.ladder_x, 128, "4x margin");
        assert_eq!(p.zip_from.y, p.top_y - 256, "he hangs 64 px below it, 4x");
    }

    #[test]
    fn cable_shape() {
        let (from, to) = (IVec2::new(100, 200), IVec2::new(900, 600));
        assert_eq!(cable_point(from, to, 30.0, 0.0), Vec2::new(100.0, 200.0));
        assert_eq!(cable_point(from, to, 30.0, 1.0), Vec2::new(900.0, 600.0));
        // `sag` px below the straight line at mid-span.
        assert_eq!(cable_point(from, to, 30.0, 0.5), Vec2::new(500.0, 430.0));
        // The tangent is the derivative.
        for u in [0.0, 0.3, 0.77] {
            let h = 1e-3;
            let numeric = (cable_point(from, to, 30.0, u + h) - cable_point(from, to, 30.0, u)) / h;
            assert!(
                numeric.distance(cable_tangent(from, to, 30.0, u)) < 1.0,
                "u={u}"
            );
        }
    }

    #[test]
    fn build_raises_the_ladder_over_build_ms() {
        let p = plan(4, 960.0);
        let mut run = StuntRun::new(p);
        assert_eq!(run.prop(), p.ladder(0.0));
        assert_eq!(run.mode(), AnimState::Idle);
        let mut last = 0.0;
        for _ in 1..substeps(BUILD_MS) {
            assert_eq!(run.advance(2.0), StuntStep::Continue);
            let progress = run.prop().progress();
            assert!(progress > last);
            last = progress;
            assert_eq!(run.foot(2.0), Vec2::new(960.0, 1032.0));
        }
        assert_eq!(run.advance(2.0), StuntStep::ClimbStarted);
        assert_eq!(run.prop(), p.ladder(1.0));
        assert_eq!(run.stage(), StuntStage::Climb);
    }

    #[test]
    fn climb_then_zip_then_detach_in_order() {
        let p = plan(5, 960.0);
        let (feet, steps) = ride(p);
        assert_eq!(steps.len(), 3);
        assert_eq!(steps[0], StuntStep::ClimbStarted);
        assert_eq!(steps[1], StuntStep::ZipStarted);
        let StuntStep::Detached { vel } = steps[2] else {
            panic!("{steps:?}")
        };
        assert!(vel.y > 0.0, "still going downhill when he lets go");
        assert_eq!(vel.x > 0.0, p.zips_right());
        // Continuous path: no foot jumps more than a few px per substep.
        for w in feet.windows(2) {
            assert!(w[0].distance(w[1]) < 3.0, "{w:?}");
        }
        assert_eq!(
            *feet.last().unwrap(),
            Vec2::new(p.zip_to.x as f32, p.zip_to.y as f32 + 128.0)
        );
    }

    #[test]
    fn climbing_takes_height_over_climb_speed() {
        let p = plan(6, 960.0);
        let mut run = StuntRun::new(p);
        while run.advance(2.0) != StuntStep::ClimbStarted {}
        let mut n = 0;
        while run.advance(2.0) != StuntStep::ZipStarted {
            n += 1;
            assert_eq!(run.mode(), AnimState::Climb);
            assert!(matches!(run.facing(), Direction::NE | Direction::NW));
        }
        let seconds = (n + 1) as f32 / 240.0;
        let expected = (p.bottom_y - p.top_y) as f32 / (CLIMB_SPEED_1X * 2.0);
        assert!((seconds - expected).abs() < 0.01, "{seconds} vs {expected}");
    }

    #[test]
    fn ship_climb_builds_then_climbs_to_the_roof() {
        let mut run = ShipClimbRun::new(700, 1032, 600);
        assert_eq!(run.prop(), None, "no ladder while walking over");
        assert_eq!(run.foot(), None);
        assert_eq!(run.mode(), AnimState::Run);
        assert_eq!(run.advance(2.0), ShipClimbStep::Continue);
        run.start_build(1032);
        assert_eq!(run.foot(), Some(Vec2::new(700.0, 1032.0)));
        let mut last = -1.0;
        let mut steps = 0;
        loop {
            steps += 1;
            match run.advance(2.0) {
                ShipClimbStep::Continue => {
                    let p = run.prop().unwrap().progress();
                    assert!(p > last);
                    last = p;
                }
                ShipClimbStep::ClimbStarted => break,
                ShipClimbStep::Arrived => panic!("arrived while building"),
            }
        }
        assert_eq!(steps, substeps(SHIP_BUILD_MS));
        assert_eq!(
            run.prop(),
            Some(Prop::Ladder {
                x: 700,
                bottom_y: 1032,
                top_y: 600,
                progress: 1.0
            })
        );
        let mut n = 0;
        while run.advance(2.0) != ShipClimbStep::Arrived {
            n += 1;
            assert_eq!(run.mode(), AnimState::Climb);
        }
        let seconds = (n + 1) as f32 / 240.0;
        let expected = 432.0 / (CLIMB_SPEED_1X * 2.0);
        assert!((seconds - expected).abs() < 0.01, "{seconds} vs {expected}");
        assert_eq!(run.foot(), Some(Vec2::new(700.0, 600.0)));
        assert_eq!(ShipClimbRun::climb_facing(Direction::SE), Direction::NE);
        assert_eq!(ShipClimbRun::climb_facing(Direction::SW), Direction::NW);
    }

    #[test]
    fn ship_descent_unrolls_downwards_then_climbs_to_the_floor() {
        let mut run = ShipDescentRun::new(700, 600, 1032);
        assert_eq!(run.prop(), None, "no ladder while walking over");
        assert_eq!(run.foot(), None);
        run.start_unroll();
        let mut reach = 600;
        while run.stage() == ShipDescentStage::Unroll {
            let Some(Prop::Ladder {
                top_y, bottom_y, ..
            }) = run.prop()
            else {
                panic!("a ladder while unrolling")
            };
            assert_eq!(top_y, 600, "it hangs from the roof");
            assert!(bottom_y >= reach);
            reach = bottom_y;
            assert_eq!(run.advance(2.0), ShipDescentStep::Continue);
        }
        let mut last = 600.0;
        while run.advance(2.0) != ShipDescentStep::Arrived {
            let y = run.foot().unwrap().y;
            assert!(y >= last && y - last < 2.0, "smoothly down");
            last = y;
            assert_eq!(run.mode(), AnimState::Climb);
        }
        assert_eq!(run.foot(), Some(Vec2::new(700.0, 1032.0)));
    }

    #[test]
    fn zipping_speeds_up_and_faces_the_far_end() {
        let p = plan(7, 400.0);
        let mut run = StuntRun::new(p);
        while run.advance(2.0) != StuntStep::ZipStarted {}
        assert_eq!(run.prop(), p.zipline());
        assert_eq!(run.facing(), walking_direction(p.zips_right()));
        let start = run.velocity(2.0).length();
        let mut fastest = start;
        while let StuntStep::Continue = run.advance(2.0) {
            assert_eq!(run.mode(), AnimState::Zip);
            fastest = fastest.max(run.velocity(2.0).length());
        }
        assert!(fastest > start * 4.0, "{start} -> {fastest}");
        assert!(fastest <= ZIP_MAX_SPEED_1X * 2.0 + 1e-3);
    }
}
