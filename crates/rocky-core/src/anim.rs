//! Animation and sound vocabulary shared by body (W1), mind (W2), gfx (W3) and the shell (W4).
//!
//! FROZEN in Phase 0.
//!
//! # Frame timing contract
//! The core decides *what* plays ([`AnimKey`]); the shell decides *which frame* by feeding
//! the key it got from `Output::MoveAndRender` into an [`AnimClock`] every frame:
//!
//! ```
//! use rocky_core::anim::{AnimClock, AnimKey, AnimState, Direction};
//! let mut clock = AnimClock::new();
//! let key = AnimKey::looping(AnimState::Run, Direction::SE);
//! assert_eq!(clock.tick(key, 1_000), 0); // a new animation starts at step 0
//! assert_eq!(clock.tick(key, 1_250), 3); // 250 ms at 12 fps = 3 frame steps
//! ```
//!
//! The returned *step* counts frames since the animation (re)started. `gfx::Sprites::frame`
//! wraps it for looping animations and holds the last frame for one-shots.
//!
//! # Sprite placement contract
//! Rocky's position everywhere in the protocol is his **foot anchor**: the point on the
//! floor under the middle of his feet. [`sprite_rect`] turns it into the on-screen
//! rectangle of the `TILE_PX * scale` square sprite window.

use serde::{Deserialize, Serialize};

use crate::geom::{IRect, IVec2};

/// Edge of one square frame in the sprite sheets, at 1x.
pub const TILE_PX: u32 = 96;

/// Transparent rows between the lowest opaque pixel and the bottom of a 1x tile.
///
/// The sheets are drawn for a camera 6 degrees above the floor, so every grounded frame of
/// every sheet stands on tile row 82 and the floor line is the top of row 83: the foot
/// anchor is `13 * scale` px above the tile bottom (see [`sprite_rect`]).
pub const FOOT_BOTTOM_PAD_1X: i32 = 13;

/// Transparent rows above a standing Rocky in a 1x tile: his idle frames top out at rows
/// 39-40, so he is 44 px tall. Use it to anchor the speech bubble just above him (raised
/// claws and jumps reach higher).
pub const HEAD_TOP_PAD_1X: i32 = 39;

/// The tile row where the cable runs through Rocky's claws in `zip.png` (at the tile's
/// middle column): 64 px above the floor line, well above [`HEAD_TOP_PAD_1X`] because he
/// hangs from stretched arms.
pub const ZIP_GRIP_ROW_1X: i32 = 19;

/// Walk-cycle speed (app.py `RUN_FPS`).
pub const RUN_FPS: u32 = 12;
/// Idle breathing speed (app.py `IDLE_FPS`).
pub const IDLE_FPS: u32 = 7;

/// How fast the ladder climb plays: its 8 frames climb 40 px, so 15 fps is the 75 px/s of
/// `body::props::CLIMB_SPEED_1X` and his claws stay put on the rails.
pub const CLIMB_FPS: u32 = 15;

/// Everything Rocky can look like. All but `Fall` have a sprite sheet in `assets/sprites/`;
/// `Climb`, `Zip` and `Fall` are physics poses (`gfx::Sprites` shows `Dragged` for `Fall`).
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum AnimState {
    #[default]
    Idle,
    Run,
    Happy,
    Excited,
    Curious,
    Sad,
    Sleep,
    Greeting,
    Thinking,
    Dragged,
    Climb,
    Zip,
    Fall,
}

impl AnimState {
    pub const COUNT: usize = 13;

    pub const ALL: [AnimState; Self::COUNT] = [
        Self::Idle,
        Self::Run,
        Self::Happy,
        Self::Excited,
        Self::Curious,
        Self::Sad,
        Self::Sleep,
        Self::Greeting,
        Self::Thinking,
        Self::Dragged,
        Self::Climb,
        Self::Zip,
        Self::Fall,
    ];

    /// States with their own `assets/sprites/<name>.png` sheet, in `ALL` order.
    pub const WITH_SHEET: [AnimState; 12] = [
        Self::Idle,
        Self::Run,
        Self::Happy,
        Self::Excited,
        Self::Curious,
        Self::Sad,
        Self::Sleep,
        Self::Greeting,
        Self::Thinking,
        Self::Dragged,
        Self::Climb,
        Self::Zip,
    ];

    /// Reactions (sprites.py `EMOTION_STATES`); the `emotion` field of content.json.
    pub const EMOTIONS: [AnimState; 4] = [Self::Happy, Self::Excited, Self::Curious, Self::Sad];

    /// Position in [`AnimState::ALL`], for array-indexed tables.
    pub const fn index(self) -> usize {
        self as usize
    }

    /// Lowercase name: the serde spelling and, for sheet states, the PNG file stem.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Run => "run",
            Self::Happy => "happy",
            Self::Excited => "excited",
            Self::Curious => "curious",
            Self::Sad => "sad",
            Self::Sleep => "sleep",
            Self::Greeting => "greeting",
            Self::Thinking => "thinking",
            Self::Dragged => "dragged",
            Self::Climb => "climb",
            Self::Zip => "zip",
            Self::Fall => "fall",
        }
    }

    /// Inverse of [`AnimState::name`] (exact lowercase match).
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.name() == name)
    }

    /// True when `assets/sprites/<name>.png` exists for this state.
    pub const fn has_sheet(self) -> bool {
        !matches!(self, Self::Fall)
    }

    /// True for the 4-direction isometric sheets (one row per [`Direction`]); every other
    /// sheet is a single strip that ignores the direction (`Zip` is mirrored to go left).
    pub const fn is_directional(self) -> bool {
        matches!(self, Self::Idle | Self::Run)
    }

    /// Natural playback speed, ported from app.py (`RUN_FPS`, `IDLE_FPS`, `EMOTION_FPS`).
    pub const fn default_fps(self) -> u32 {
        match self {
            Self::Idle => IDLE_FPS,
            Self::Run => RUN_FPS,
            Self::Happy => 10,
            Self::Excited => 12,
            Self::Curious => 8,
            Self::Sad => 6,
            Self::Sleep => 4,
            Self::Greeting => 10,
            Self::Thinking => 8,
            Self::Dragged => 12,
            Self::Climb => CLIMB_FPS,
            Self::Zip => 12,
            Self::Fall => 12,
        }
    }

    /// How far above [`HEAD_TOP_PAD_1X`] this pose reaches at its highest (1x px): his
    /// raised claws, or his carapace when he is carried. A speech bubble leaves that room.
    pub const fn reach_1x(self) -> i32 {
        match self {
            Self::Climb => 36,
            Self::Excited => 35,
            Self::Zip => 26,
            Self::Greeting => 22,
            Self::Happy => 20,
            Self::Dragged | Self::Fall => 15,
            Self::Curious => 3,
            Self::Idle | Self::Run | Self::Sad | Self::Sleep | Self::Thinking => 0,
        }
    }

    /// Rocky's voice clip for this state, if it has one.
    pub const fn sound(self) -> Option<Sound> {
        match self {
            Self::Happy => Some(Sound::Happy),
            Self::Excited => Some(Sound::Excited),
            Self::Curious => Some(Sound::Curious),
            Self::Sad => Some(Sound::Sad),
            Self::Sleep => Some(Sound::Sleep),
            Self::Greeting => Some(Sound::Greeting),
            Self::Thinking => Some(Sound::Thinking),
            Self::Dragged => Some(Sound::Dragged),
            Self::Idle | Self::Run | Self::Climb | Self::Zip | Self::Fall => None,
        }
    }
}

/// Isometric facing; the row order of `idle.png` / `run.png`.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    /// Walking up-right, away from the viewer.
    NE,
    /// Walking down-right, towards the viewer (the default, front-facing pose).
    #[default]
    SE,
    /// Walking down-left, towards the viewer.
    SW,
    /// Walking up-left, away from the viewer.
    NW,
}

impl Direction {
    pub const ALL: [Direction; 4] = [Self::NE, Self::SE, Self::SW, Self::NW];

    /// Row index in the directional sheets (NE=0, SE=1, SW=2, NW=3).
    pub const fn row(self) -> usize {
        self as usize
    }

    pub const fn from_row(row: usize) -> Option<Self> {
        match row {
            0 => Some(Self::NE),
            1 => Some(Self::SE),
            2 => Some(Self::SW),
            3 => Some(Self::NW),
            _ => None,
        }
    }

    /// True for NE and SE (moving towards +x on screen).
    pub const fn faces_right(self) -> bool {
        matches!(self, Self::NE | Self::SE)
    }

    /// The same depth facing the other horizontal way (NE<->NW, SE<->SW).
    pub const fn mirrored(self) -> Self {
        match self {
            Self::NE => Self::NW,
            Self::SE => Self::SW,
            Self::SW => Self::SE,
            Self::NW => Self::NE,
        }
    }
}

/// Rocky's nine voice clips (`assets/sounds/<name>.wav`, 44.1 kHz mono s16).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sound {
    Happy,
    Excited,
    Curious,
    Sad,
    Greeting,
    Thinking,
    Sleep,
    Dragged,
    /// A short granite claw tap for footsteps.
    Step,
}

impl Sound {
    pub const COUNT: usize = 9;

    pub const ALL: [Sound; Self::COUNT] = [
        Self::Happy,
        Self::Excited,
        Self::Curious,
        Self::Sad,
        Self::Greeting,
        Self::Thinking,
        Self::Sleep,
        Self::Dragged,
        Self::Step,
    ];

    /// Position in [`Sound::ALL`].
    pub const fn index(self) -> usize {
        self as usize
    }

    /// Lowercase name: the serde spelling and the WAV file stem.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Happy => "happy",
            Self::Excited => "excited",
            Self::Curious => "curious",
            Self::Sad => "sad",
            Self::Greeting => "greeting",
            Self::Thinking => "thinking",
            Self::Sleep => "sleep",
            Self::Dragged => "dragged",
            Self::Step => "step",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.name() == name)
    }
}

/// What to show: a state, a facing, a speed and whether it loops.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct AnimKey {
    pub state: AnimState,
    /// Ignored by the single-strip (non-[`AnimState::is_directional`]) sheets, except that
    /// `Zip` is mirrored when it faces left.
    pub dir: Direction,
    /// Frames per second; 0 freezes on the first frame.
    pub fps: u32,
    /// `false` = play once and hold the last frame.
    pub looping: bool,
}

impl AnimKey {
    pub const fn new(state: AnimState, dir: Direction, fps: u32, looping: bool) -> Self {
        Self {
            state,
            dir,
            fps,
            looping,
        }
    }

    /// Loop `state` at its [`AnimState::default_fps`].
    pub const fn looping(state: AnimState, dir: Direction) -> Self {
        Self::new(state, dir, state.default_fps(), true)
    }

    /// Play `state` once at its default speed, then hold the last frame.
    pub const fn once(state: AnimState, dir: Direction) -> Self {
        Self::new(state, dir, state.default_fps(), false)
    }

    /// The same key at another speed.
    pub const fn with_fps(self, fps: u32) -> Self {
        Self::new(self.state, self.dir, fps, self.looping)
    }
}

impl Default for AnimKey {
    /// Idle, facing the viewer (SE), looping at `IDLE_FPS`.
    fn default() -> Self {
        Self::looping(AnimState::Idle, Direction::SE)
    }
}

/// Turns a stream of [`AnimKey`]s into frame steps (see the module docs).
///
/// The animation restarts at step 0 whenever `state` or `looping` changes. Changing `dir`
/// keeps the step (a turning walker keeps its stride); changing `fps` keeps the current
/// frame and only changes how fast later steps come. Feed it any monotonic ms clock.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AnimClock {
    current: Option<(AnimState, bool)>,
    last_ms: u64,
    /// Elapsed time weighted by fps, in frame-milliseconds (1000 = one frame step).
    phase: u64,
}

impl AnimClock {
    pub const fn new() -> Self {
        Self {
            current: None,
            last_ms: 0,
            phase: 0,
        }
    }

    /// Show `key` at `now_ms`; returns the frame step to draw.
    pub fn tick(&mut self, key: AnimKey, now_ms: u64) -> u32 {
        let id = (key.state, key.looping);
        if self.current != Some(id) {
            self.current = Some(id);
            self.last_ms = now_ms;
            self.phase = 0;
            return 0;
        }
        let dt = now_ms.saturating_sub(self.last_ms);
        self.last_ms = now_ms;
        self.phase = self
            .phase
            .saturating_add(dt.saturating_mul(u64::from(key.fps)));
        self.step()
    }

    /// The step returned by the last [`AnimClock::tick`].
    pub fn step(&self) -> u32 {
        u32::try_from(self.phase / 1000).unwrap_or(u32::MAX)
    }

    /// Make the next `tick` start its animation from step 0, even if the key is unchanged
    /// (e.g. to replay a finished one-shot).
    pub fn restart(&mut self) {
        self.current = None;
    }
}

/// The on-screen rectangle of Rocky's `TILE_PX * scale` sprite whose foot anchor is `foot`.
///
/// The foot anchor sits `FOOT_BOTTOM_PAD_1X * scale` px above the tile bottom, centred
/// horizontally (left = `foot.x - size / 2`).
pub const fn sprite_rect(foot: IVec2, scale: u32) -> IRect {
    let s = scale as i32;
    let size = TILE_PX as i32 * s;
    let left = foot.x - size / 2;
    let bottom = foot.y + FOOT_BOTTOM_PAD_1X * s;
    IRect::new(left, bottom - size, left + size, bottom)
}

/// Inverse of [`sprite_rect`]: the foot anchor of a sprite drawn at `rect`.
pub const fn foot_of_sprite_rect(rect: IRect, scale: u32) -> IVec2 {
    let size = TILE_PX as i32 * scale as i32;
    IVec2::new(
        rect.left + size / 2,
        rect.bottom - FOOT_BOTTOM_PAD_1X * scale as i32,
    )
}

/// Where a speech-bubble tail should point: just above Rocky's head, centred on him
/// ([`AnimState::reach_1x`] higher when he raises his claws).
pub const fn head_anchor(foot: IVec2, scale: u32) -> IVec2 {
    let r = sprite_rect(foot, scale);
    IVec2::new(foot.x, r.top + HEAD_TOP_PAD_1X * scale as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip_and_match_serde() {
        for s in AnimState::ALL {
            assert_eq!(AnimState::from_name(s.name()), Some(s));
            assert_eq!(
                serde_json::to_string(&s).unwrap(),
                format!("\"{}\"", s.name())
            );
        }
        for s in Sound::ALL {
            assert_eq!(Sound::from_name(s.name()), Some(s));
            assert_eq!(
                serde_json::to_string(&s).unwrap(),
                format!("\"{}\"", s.name())
            );
        }
        assert_eq!(AnimState::from_name("Idle"), None);
        let dirs: Vec<_> = Direction::ALL
            .iter()
            .map(|d| serde_json::to_string(d).unwrap())
            .collect();
        assert_eq!(dirs, ["\"ne\"", "\"se\"", "\"sw\"", "\"nw\""]);
    }

    #[test]
    fn indices_follow_all_order() {
        for (i, s) in AnimState::ALL.into_iter().enumerate() {
            assert_eq!(s.index(), i);
        }
        for (i, s) in Sound::ALL.into_iter().enumerate() {
            assert_eq!(s.index(), i);
        }
        for d in Direction::ALL {
            assert_eq!(Direction::from_row(d.row()), Some(d));
            assert_eq!(d.mirrored().mirrored(), d);
            assert_ne!(d.faces_right(), d.mirrored().faces_right());
        }
        assert_eq!(Direction::from_row(4), None);
    }

    #[test]
    fn sheets_sounds_and_fps() {
        let with_sheet: Vec<_> = AnimState::ALL
            .into_iter()
            .filter(|s| s.has_sheet())
            .collect();
        assert_eq!(with_sheet, AnimState::WITH_SHEET);
        assert!(AnimState::Idle.is_directional() && AnimState::Run.is_directional());
        assert!(!AnimState::Happy.is_directional());
        assert_eq!(AnimState::Run.default_fps(), 12);
        assert_eq!(AnimState::Idle.default_fps(), 7);
        assert_eq!(AnimState::Sleep.default_fps(), 4);
        assert_eq!(AnimState::Climb.default_fps(), 15);
        // Every voice clip except the footstep belongs to exactly one state.
        let voiced: Vec<_> = AnimState::ALL
            .into_iter()
            .filter_map(|s| s.sound())
            .collect();
        assert_eq!(voiced.len(), Sound::COUNT - 1);
        assert!(!voiced.contains(&Sound::Step));
        assert_eq!(
            AnimKey::default(),
            AnimKey::new(AnimState::Idle, Direction::SE, 7, true)
        );
    }

    #[test]
    fn clock_restarts_only_on_state_or_looping_change() {
        let mut c = AnimClock::new();
        let run_se = AnimKey::looping(AnimState::Run, Direction::SE);
        assert_eq!(c.tick(run_se, 5_000), 0);
        assert_eq!(c.tick(run_se, 5_083), 0); // 83 ms * 12 fps < 1000
        assert_eq!(c.tick(run_se, 5_084), 1);
        // Turning keeps the stride.
        assert_eq!(
            c.tick(
                AnimKey {
                    dir: Direction::SW,
                    ..run_se
                },
                5_500
            ),
            6
        );
        // Slowing down keeps the frame, then advances at the new speed.
        let slow = run_se.with_fps(1);
        assert_eq!(c.tick(slow, 5_500), 6);
        assert_eq!(c.tick(slow, 6_500), 7);
        // A new state restarts.
        let happy = AnimKey::looping(AnimState::Happy, Direction::SE);
        assert_eq!(c.tick(happy, 7_000), 0);
        // So does switching the same state to one-shot.
        assert_eq!(
            c.tick(
                AnimKey {
                    looping: false,
                    ..happy
                },
                8_000
            ),
            0
        );
        assert_eq!(c.step(), 0);
    }

    #[test]
    fn clock_survives_clock_quirks() {
        let mut c = AnimClock::new();
        let k = AnimKey::looping(AnimState::Idle, Direction::SE);
        c.tick(k, 1_000);
        assert_eq!(c.tick(k, 900), 0, "a clock going backwards never rewinds");
        assert_eq!(c.tick(k.with_fps(0), 60_000), 0, "fps 0 freezes");
        c.restart();
        assert_eq!(c.tick(k, u64::MAX), 0);
        assert_eq!(c.tick(k.with_fps(u32::MAX), u64::MAX), 0);
    }

    #[test]
    fn sprite_rect_puts_feet_on_the_anchor() {
        let foot = IVec2::new(500, 1032); // a 1080p work area's floor
        let r = sprite_rect(foot, 2);
        assert_eq!(r.size(), IVec2::new(192, 192));
        assert_eq!(r.bottom, 1032 + 26);
        assert_eq!(r.left, 500 - 96);
        assert_eq!(foot_of_sprite_rect(r, 2), foot);
        for scale in 1..=8 {
            assert_eq!(foot_of_sprite_rect(sprite_rect(foot, scale), scale), foot);
        }
        assert_eq!(head_anchor(foot, 2), IVec2::new(500, r.top + 78));
        assert_eq!(head_anchor(foot, 2).y, foot.y - 88, "he is 44 px tall");
        assert!(head_anchor(foot, 3).y < foot.y);
    }
}
