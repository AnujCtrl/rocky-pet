//! Rocky's body: where he is and how he moves. **Owned by W1.**
//!
//! Phase 0 fixed the public API below (`Pet` in W2 drives it); everything behind it is W1's:
//! gravity + fixed-timestep integration, the multi-monitor taskbar floor walker (feet flush
//! on `Monitor::floor_y`), turning / falling at monitor edges, Free Roam (port of
//! engine.py's diagonal bounce), drag / drop / throw, and the ladder + zipline stunt.
//!
//! Positions are Rocky's **foot anchor** (see `anim::sprite_rect`), in physical pixels.

pub mod physics;
pub mod props;

use crate::anim::{AnimKey, AnimState};
use crate::geom::{IRect, Monitor, Vec2};
use crate::io::Prop;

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
    /// Abandon a stunt in progress: drop the prop and fall back to the floor.
    CancelStunt,
}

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
}

/// Rocky's physical state.
#[derive(Clone, Debug)]
pub struct Body {
    // W1: replace with the real state (position, velocity, mode, rng, props, ...).
    _todo: (),
}

impl Body {
    /// A body with no monitors yet; `step` does nothing until [`Body::set_monitors`].
    /// `seed` drives every random choice (walk targets, pauses, stunt placement).
    pub fn new(_seed: u64) -> Self {
        todo!("W1: Body::new")
    }

    /// Replace the monitor list; keeps Rocky on a valid floor (re-homes him if his monitor
    /// disappeared).
    pub fn set_monitors(&mut self, _monitors: &[Monitor]) {
        todo!("W1: Body::set_monitors")
    }

    /// Floor walker (`false`, the default) or engine.py's diagonal Free Roam (`true`).
    pub fn set_free_roam(&mut self, _on: bool) {
        todo!("W1: Body::set_free_roam")
    }

    /// `Settings::scale_override`; the size used for edges and collisions follows
    /// `geom::sprite_scale` of the monitor Rocky is on.
    pub fn set_scale_override(&mut self, _scale: Option<u32>) {
        todo!("W1: Body::set_scale_override")
    }

    pub fn command(&mut self, _cmd: BodyCommand) {
        todo!("W1: Body::command")
    }

    /// Advance `dt_ms` of simulated time (fixed internal timestep), appending events.
    pub fn step(&mut self, _dt_ms: u32, _events: &mut Vec<BodyEvent>) {
        todo!("W1: Body::step")
    }

    /// The foot anchor and the locomotion animation (Idle / Run / Climb / Zip / Fall /
    /// Dragged with the facing `Direction` and fps). The mind may override the animation.
    pub fn pose(&self) -> (Vec2, AnimKey) {
        todo!("W1: Body::pose")
    }

    /// The prop to show (ladder while building / climbing, zipline while riding), if any.
    pub fn active_prop(&self) -> Option<Prop> {
        todo!("W1: Body::active_prop")
    }

    /// Rocky's current integer sprite scale (see `geom::sprite_scale`).
    pub fn scale(&self) -> u32 {
        todo!("W1: Body::scale")
    }

    /// Rocky's on-screen sprite rectangle (`anim::sprite_rect` of the rounded foot anchor).
    pub fn rect(&self) -> IRect {
        todo!("W1: Body::rect")
    }

    /// The physics mode as an animation state: `Run` while walking, `Fall` in the air,
    /// `Dragged` while held, `Climb` / `Zip` during the stunt, else `Idle`.
    pub fn mode(&self) -> AnimState {
        todo!("W1: Body::mode")
    }
}
