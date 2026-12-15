//! The [`Director`]: one script per activity, played step by step.
//!
//! A run is a queue of [`Step`]s. Steps that take no time (say a line, strike a pose) chain
//! within one tick; the others (walk, climb, open a lid, an activity's own [`Beat`]) hold
//! the queue until they are done. Fetching and stowing are ordinary steps that replace
//! themselves by the route that exists at that moment: up to the ship's cargo bay, or into
//! a floor hatch. Every wait has a time limit, so a walk that never arrives (a wall, a
//! monitor unplugged) moves the script on instead of freezing Rocky.

use std::collections::VecDeque;
use std::ops::RangeInclusive;

use fastrand::Rng;

use super::acts::{Act, Beat, HELD_UP_1X};
use super::sim::{DOMINO_GAP_1X, DominoChain};
use super::{
    ActivityKind, ActivityPhase, ActivityProp, ActivityScene, BRISK_STOW_MS, Bell,
    CRAWL_HATCH_HALF_1X, CarriedItem, Domino, HatchSite, HatchState, MAX_DOMINOES,
    TOOL_HATCH_HALF_1X,
};
use crate::anim::{AnimState, Direction, Sound};
use crate::body::{BodyCommand, BodyEvent};
use crate::geom::{IRect, IVec2, Monitor, Vec2};

/// Time between two activities Rocky starts by himself (plus the wait for the next impulse).
pub const ACTIVITY_GAP_MS: RangeInclusive<u32> = 240_000..=420_000;
/// The first focus-mode domino goes down this long into the session...
pub const FIRST_DOMINO_MS: u32 = 90_000;
/// ...and one more this often (ten of them fill a 25-minute session).
pub const DOMINO_EVERY_MS: u32 = 150_000;

/// Walking speed for errands, as a multiple of his stroll.
pub(super) const ERRAND_PACE: f32 = 2.4;
/// From his foot to the middle of a tool hatch in front of him (1x px).
const HATCH_REACH_1X: f32 = 52.0;
const CRAWL_REACH_1X: f32 = 84.0;
const SEAM_MS: u32 = 260;
const LID_MS: u32 = 420;
const REACH_MS: u32 = 650;
const LIFT_MS: u32 = 480;
/// Give up on a step that waits for the body after this long.
const WALK_LIMIT_MS: u32 = 45_000;
const BOARD_LIMIT_MS: u32 = 45_000;
const DESCEND_LIMIT_MS: u32 = 20_000;
const SETTLE_LIMIT_MS: u32 = 6_000;

/// What the director may know about the world, once per tick.
#[derive(Clone, Copy, Debug)]
pub struct Senses<'a> {
    pub dt_ms: u32,
    pub now_ms: u64,
    /// Local time minus UTC, in minutes.
    pub utc_offset_min: i32,
    /// Rocky's foot anchor.
    pub foot: Vec2,
    pub dir: Direction,
    /// What his body is doing.
    pub mode: AnimState,
    pub scale: u32,
    /// He stands on the ship's hull roof.
    pub on_ship: bool,
    /// The ship is open and its roof within reach.
    pub can_board: bool,
    pub ship: Option<IRect>,
    /// The monitor he is on.
    pub monitor: Monitor,
    /// The cursor, if the shell ever reported it.
    pub cursor: Option<Vec2>,
    /// How long the cursor has rested.
    pub cursor_still_ms: u32,
    /// What his body did this tick.
    pub events: &'a [BodyEvent],
}

impl Senses<'_> {
    pub fn s(&self) -> f32 {
        self.scale.max(1) as f32
    }

    /// The taskbar's top edge.
    pub fn floor(&self) -> f32 {
        self.monitor.floor_y() as f32
    }

    /// Where his feet may go along the taskbar.
    pub fn walk_range(&self) -> (f32, f32) {
        crate::body::physics::walk_range(self.monitor.work, self.s())
    }

    /// `x` inside [`Senses::walk_range`], keeping `pad` px from its ends.
    pub fn clamp_x(&self, x: f32, pad: f32) -> f32 {
        let (lo, hi) = self.walk_range();
        crate::body::physics::clamp_or_mid(x, lo + pad, hi - pad)
    }

    /// The hull roof as `(left, right, y)`, kept inside the work area.
    pub fn roof(&self) -> Option<(f32, f32, f32)> {
        let r = self.ship?;
        let edge = crate::body::props::SHIP_EDGE_1X * self.s();
        let left = r.left.max(self.monitor.work.left) as f32 + edge;
        let right = r.right.min(self.monitor.work.right) as f32 - edge;
        (right > left).then_some((left, right, r.top as f32))
    }

    pub(super) fn happened(&self, f: impl Fn(&BodyEvent) -> bool) -> bool {
        self.events.iter().any(f)
    }
}

/// What the director asks `Pet` to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Cue {
    Body(BodyCommand),
    /// Show a speech bubble for this many ms.
    Say(String, u32),
    /// Play a clip at a gain.
    Sound(Sound, f32),
    /// The run is over; Rocky is free again.
    Done(ActivityKind),
}

/// How [`Director::interrupt`] went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Interrupted {
    /// Nothing holds Rocky any more (the props stow themselves).
    Free,
    /// He is inside the taskbar and needs a moment to climb out; a [`Cue::Done`] follows.
    ClimbingOut,
}

/// Where the props of a run come from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Source {
    #[default]
    Hatch,
    Ship,
}

/// Where a [`Step::Walk`] goes, worked out when it starts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Goal {
    /// A spot with room for a hatch in front of him.
    Clear,
    X(f32),
    /// A fraction of the hull roof, from its left end.
    Roof(f32),
    /// Wherever the activity wants him next.
    Mark,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Step {
    /// Wait until his feet are on a floor.
    Settle,
    Phase(ActivityPhase),
    Say(String, u32),
    Sound(Sound, f32),
    /// Hold this expression until told otherwise (`None`: his body's own).
    Look(Option<AnimState>),
    Wait(u32),
    Pace(f32),
    Walk(Goal),
    /// Bring the item: expands to the route via the ship or via a hatch.
    Fetch {
        item: CarriedItem,
        /// Stay on the hull with it.
        aboard: bool,
    },
    /// Take what he carries home: the same routes backwards.
    Stow,
    Board,
    Descend,
    /// Cut a hatch and open its lid (in the taskbar, or the ship's bay when aboard).
    Open {
        half_w: i32,
        reach: f32,
    },
    /// Shut the lid; the seam fades and the hatch is gone.
    Shut,
    TakeOut(CarriedItem),
    PutIn,
    Beat(Beat),
}

/// The line of dominoes. It outlives a run: during focus it grows one by one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DominoField {
    pub(super) chain: DominoChain,
    /// Column of the first domino, and the floor it stands on.
    pub(super) x0: f32,
    pub(super) floor: f32,
    pub(super) scale: f32,
    /// How high each domino still is above the floor while he puts it down (1x px).
    pub(super) lift: Vec<f32>,
    /// Swept up so far, from the first one.
    pub(super) swept: usize,
    pub(super) bell: bool,
    pub(super) bell_swing_ms: Option<u32>,
}

impl DominoField {
    pub fn len(&self) -> usize {
        self.chain.len()
    }

    pub fn is_empty(&self) -> bool {
        self.chain.is_empty()
    }

    pub(super) fn slot(&self, i: usize) -> f32 {
        self.x0 + i as f32 * DOMINO_GAP_1X * self.scale
    }

    /// Where the bell stands: just past the last domino.
    pub(super) fn bell_x(&self) -> f32 {
        let last = self.len().saturating_sub(1);
        self.slot(last) + (DOMINO_GAP_1X + 5.0) * self.scale
    }

    /// Lay the line out so that a full one fits, starting near `x`.
    pub(super) fn plan(&mut self, s: &Senses) {
        let length = (MAX_DOMINOES as f32 * DOMINO_GAP_1X + 60.0) * s.s();
        let (lo, hi) = s.walk_range();
        *self = Self {
            x0: crate::body::physics::clamp_or_mid(s.foot.x, lo + 44.0 * s.s(), hi - length)
                .round(),
            floor: s.floor(),
            scale: s.s(),
            ..Self::default()
        };
    }

    pub(super) fn place(&mut self, lift: f32) {
        self.chain.push();
        self.lift.push(lift);
    }

    pub(super) fn span(&self) -> Option<(f32, f32)> {
        (!self.is_empty() || self.bell).then(|| (self.slot(self.swept), self.bell_x()))
    }

    /// A knock at `p` touches one of them.
    pub fn touched(&self, p: Vec2) -> bool {
        let s = self.scale.max(1.0);
        self.span().is_some_and(|(a, b)| {
            p.x >= a - 10.0 * s
                && p.x <= b + 10.0 * s
                && p.y >= self.floor - 30.0 * s
                && p.y <= self.floor + 10.0 * s
        })
    }

    pub(super) fn prop(&self) -> Option<ActivityProp> {
        if self.is_empty() && !self.bell {
            return None;
        }
        let dominoes = (self.swept..self.len())
            .map(|i| Domino {
                pos: Vec2::new(self.slot(i), self.floor - self.lift[i] * self.scale).round(),
                tilt: self.chain.tilt[i],
            })
            .collect();
        let bell = self.bell.then(|| {
            let t = self.bell_swing_ms.map_or(0.0, |ms| ms as f32 / 1000.0);
            Bell {
                pos: Vec2::new(self.bell_x(), self.floor).round(),
                swing: if self.bell_swing_ms.is_some() {
                    0.6 * (-1.6 * t).exp() * (t * 14.0).sin()
                } else {
                    0.0
                },
            }
        });
        Some(ActivityProp::Dominoes {
            dominoes,
            bell,
            rightwards: true,
        })
    }
}

/// One activity in progress.
#[derive(Clone, Debug)]
pub(super) struct Run {
    pub kind: ActivityKind,
    pub phase: ActivityPhase,
    /// Loudest sound (1.0 when the human asked for it).
    pub gain: f32,
    /// No bubbles and no sounds at all.
    pub quiet: bool,
    pub steps: VecDeque<Step>,
    pub step: Option<Step>,
    /// The current step has not been played yet.
    pub fresh: bool,
    /// Time in the current step.
    pub t: u32,
    pub source: Source,
    pub carried: Option<CarriedItem>,
    /// Where the item is on its way from the hatch (0.0) to his claw (1.0).
    pub lift: f32,
    /// Overrides the claw position (an item lying or flying somewhere).
    pub carried_at: Option<Vec2>,
    pub hatch: Option<HatchState>,
    pub look: Option<AnimState>,
    /// Overrides his facing (spinning).
    pub facing: Option<Direction>,
    pub clip: Option<i32>,
    /// He is completely inside the taskbar.
    pub inside: bool,
    /// Where the next [`Goal::Mark`] is.
    pub mark: f32,
    pub act: Act,
    /// The human clicked Rocky / knocked at these points since the last tick.
    pub clicked: bool,
    pub knocks: Vec<Vec2>,
}

impl Run {
    pub fn say(&self, text: impl Into<String>, ms: u32, cues: &mut Vec<Cue>) {
        if !self.quiet {
            cues.push(Cue::Say(text.into(), ms));
        }
    }

    pub fn sound(&self, sound: Sound, gain: f32, cues: &mut Vec<Cue>) {
        if !self.quiet {
            cues.push(Cue::Sound(sound, (gain * self.gain).clamp(0.0, 1.0)));
        }
    }

    /// Where his claw is, for what he currently looks like.
    pub fn claw(&self, foot: Vec2, mode: AnimState, dir: Direction, s: f32) -> Vec2 {
        let look = self.look.unwrap_or(mode);
        foot + claw_offset(look, dir) * s
    }

    fn next_phase_at(&self, phase: ActivityPhase) -> usize {
        self.steps
            .iter()
            .position(|st| *st == Step::Phase(phase))
            .unwrap_or(self.steps.len())
    }

    /// Put `steps` in front of everything that is still to come.
    fn insert(&mut self, steps: Vec<Step>) {
        for st in steps.into_iter().rev() {
            self.steps.push_front(st);
        }
    }
}

/// Rocky's claw relative to his foot anchor, 1x px, measured on the sprite sheets.
pub(super) fn claw_offset(look: AnimState, dir: Direction) -> Vec2 {
    let side = if dir.faces_right() { 1.0 } else { -1.0 };
    match look {
        // All of his legs walk: it rides on his front shoulder.
        AnimState::Run | AnimState::Idle => Vec2::new(24.0 * side, -38.0),
        AnimState::Climb => Vec2::new(24.0 * side, -44.0),
        AnimState::Excited => Vec2::new(16.0, -74.0),
        AnimState::Greeting => Vec2::new(22.0, -60.0),
        AnimState::Dragged | AnimState::Fall => Vec2::new(18.0, -14.0),
        // The only sheet that is mirrored to face left.
        AnimState::Zip => Vec2::new(16.0 * side, -14.0),
        // Between the claws he claps over his head.
        AnimState::Happy => Vec2::new(0.0, -62.0),
        AnimState::Curious | AnimState::Thinking | AnimState::Sad | AnimState::Sleep => {
            Vec2::new(24.0, -24.0)
        }
    }
}

/// Props folding themselves away after an interruption.
#[derive(Clone, Debug, PartialEq)]
struct Ghost {
    kind: ActivityKind,
    props: Vec<ActivityProp>,
    carried: Option<(CarriedItem, Vec2)>,
    hatch: HatchState,
    /// How far the lid already was when it started.
    opened: f32,
    t: u32,
}

impl Ghost {
    const OPEN_MS: u32 = 220;
    const FOLD_MS: u32 = 360;

    fn tick(&mut self, dt_ms: u32) -> bool {
        self.t = self.t.saturating_add(dt_ms);
        let t = self.t;
        let shut_at = Self::OPEN_MS + Self::FOLD_MS;
        self.hatch.seam = if t < shut_at {
            1.0
        } else {
            1.0 - ramp(t - shut_at, BRISK_STOW_MS - shut_at)
        };
        self.hatch.open = if t < Self::OPEN_MS {
            self.opened.max(ease_out(ramp(t, Self::OPEN_MS)))
        } else if t < shut_at {
            1.0
        } else {
            1.0 - ease_in(ramp(t - shut_at, (BRISK_STOW_MS - shut_at) * 3 / 4))
        };
        t < BRISK_STOW_MS
    }

    fn fold(&self) -> f32 {
        ease_in(ramp(self.t.saturating_sub(Self::OPEN_MS), Self::FOLD_MS))
    }

    fn scene(&self) -> ActivityScene {
        let mut scene = ActivityScene::new(self.kind, ActivityPhase::PackingUp);
        let k = self.fold();
        scene.hatch = Some(self.hatch);
        scene.stow = k;
        if k < 1.0 {
            scene.props.clone_from(&self.props);
            if let Some((item, at)) = self.carried {
                // Dropped in: it falls behind the lid, clipped at the floor line.
                let mouth = self.hatch.pos.as_vec2() + Vec2::new(0.0, 14.0);
                scene.carried_item = Some(item);
                scene.carried_at = at.lerp(mouth, k).round();
            }
        }
        scene
    }
}

/// `t / total`, 0.0..=1.0.
pub(super) fn ramp(t: u32, total: u32) -> f32 {
    if total == 0 {
        1.0
    } else {
        (t as f32 / total as f32).clamp(0.0, 1.0)
    }
}

pub(super) fn ease_out(k: f32) -> f32 {
    1.0 - (1.0 - k) * (1.0 - k)
}

pub(super) fn ease_in(k: f32) -> f32 {
    k * k
}

pub(super) fn ease_in_out(k: f32) -> f32 {
    k * k * (3.0 - 2.0 * k)
}

/// Runs one activity at a time (see the module docs).
#[derive(Clone, Debug)]
pub struct Director {
    rng: Rng,
    run: Option<Run>,
    ghost: Option<Ghost>,
    field: DominoField,
    recent: VecDeque<ActivityKind>,
    /// Time until he may start something by himself.
    gap_ms: u32,
    /// The ship window at the last tick: hatches on its roof move with it.
    hull: Option<IRect>,
}

impl Director {
    pub fn new(seed: u64) -> Self {
        let mut rng = Rng::with_seed(seed);
        let gap_ms = rng.u32(ACTIVITY_GAP_MS);
        Self {
            rng,
            run: None,
            ghost: None,
            field: DominoField::default(),
            recent: VecDeque::new(),
            gap_ms,
            hull: None,
        }
    }

    /// The activity Rocky is busy with.
    pub fn current(&self) -> Option<(ActivityKind, ActivityPhase)> {
        self.run.as_ref().map(|r| (r.kind, r.phase))
    }

    pub fn is_running(&self) -> bool {
        self.run.is_some()
    }

    /// Interrupted props are still folding themselves away.
    pub fn is_stowing(&self) -> bool {
        self.ghost.is_some()
    }

    /// Something on stage moves, so the shell should tick at full rate.
    pub fn is_animating(&self) -> bool {
        self.ghost.is_some()
            || self
                .run
                .as_ref()
                .is_some_and(|r| !r.act.is_resting(r.phase))
    }

    /// Dominoes standing on the taskbar.
    pub fn dominoes(&self) -> usize {
        self.field.len() - self.field.swept
    }

    pub fn field(&self) -> &DominoField {
        &self.field
    }

    /// He has been patient long enough to start something by himself.
    pub fn is_rested(&self) -> bool {
        self.gap_ms == 0 && self.run.is_none() && self.ghost.is_none()
    }

    /// Count down to the next activity of his own.
    pub fn rest(&mut self, dt_ms: u32) {
        if self.run.is_none() {
            self.gap_ms = self.gap_ms.saturating_sub(dt_ms);
        }
    }

    /// Pick an activity that is possible right now and was not on lately. `invited` adds
    /// the ones that only make sense when asked for.
    pub fn pick(&mut self, ship_in_reach: bool, invited: bool) -> ActivityKind {
        let possible: Vec<ActivityKind> = ActivityKind::ALL
            .into_iter()
            .filter(|k| ship_in_reach || !k.needs_ship())
            // These have triggers of their own; unasked they would come out of nowhere.
            .filter(|k| {
                invited
                    || !matches!(
                        k,
                        ActivityKind::ValetParking
                            | ActivityKind::NightWatch
                            | ActivityKind::CursorFirstContact
                    )
            })
            .collect();
        let fresh: Vec<ActivityKind> = possible
            .iter()
            .copied()
            .filter(|k| !self.recent.contains(k))
            .collect();
        let pool = if fresh.is_empty() { &possible } else { &fresh };
        pool[self.rng.usize(..pool.len())]
    }

    /// Start `kind`. `gain` caps its sounds. Ignored while another one runs or stows.
    pub fn start(&mut self, kind: ActivityKind, gain: f32, s: &Senses) -> bool {
        if self.run.is_some() || self.ghost.is_some() {
            return false;
        }
        self.recent.push_back(kind);
        while self.recent.len() > 5 {
            self.recent.pop_front();
        }
        if self.field.is_empty() && kind == ActivityKind::DominoLine {
            self.field.plan(s);
        }
        let steps = super::acts::script(kind, s, &self.field);
        self.begin(kind, gain, false, steps, Act::new(kind, s));
        true
    }

    /// Quietly add one domino to the line (focus mode). False when the line is full.
    pub fn place_domino(&mut self, s: &Senses) -> bool {
        if self.run.is_some() || self.ghost.is_some() || self.field.len() >= MAX_DOMINOES {
            return false;
        }
        if self.field.is_empty() {
            self.field.plan(s);
        }
        let steps = super::acts::one_domino_script(&self.field);
        let act = Act::new(ActivityKind::DominoLine, s);
        self.begin(ActivityKind::DominoLine, 0.0, true, steps, act);
        true
    }

    /// Tip the line that stands on the taskbar.
    pub fn tip_dominoes(&mut self, gain: f32, break_time: bool, s: &Senses) -> bool {
        if self.run.is_some() || self.ghost.is_some() || self.field.is_empty() {
            return false;
        }
        let steps = super::acts::cascade_script(&self.field);
        let mut act = Act::new(ActivityKind::DominoLine, s);
        act.set_break_time(break_time);
        self.begin(ActivityKind::DominoLine, gain, false, steps, act);
        true
    }

    fn begin(&mut self, kind: ActivityKind, gain: f32, quiet: bool, steps: Vec<Step>, act: Act) {
        let mut steps = VecDeque::from(steps);
        steps.push_front(Step::Settle);
        self.run = Some(Run {
            kind,
            phase: ActivityPhase::Fetching,
            gain,
            quiet,
            steps,
            step: None,
            fresh: true,
            t: 0,
            source: Source::Hatch,
            carried: None,
            lift: 1.0,
            carried_at: None,
            hatch: None,
            look: None,
            facing: None,
            clip: None,
            inside: false,
            mark: 0.0,
            act,
            clicked: false,
            knocks: Vec::new(),
        });
    }

    /// The human clicked Rocky. True when the activity makes something of it.
    pub fn poke(&mut self) -> bool {
        match &mut self.run {
            Some(run) if run.act.enjoys_clicks(run.phase) => {
                run.clicked = true;
                true
            }
            _ => false,
        }
    }

    /// The human knocked on (or clicked) the desktop near the taskbar.
    pub fn knock(&mut self, at: Vec2) {
        if let Some(run) = &mut self.run
            && run.knocks.len() < 8
        {
            run.knocks.push(at);
        }
    }

    /// The human may grab and throw Rocky without spoiling the activity (bowling).
    pub fn welcomes_throw(&self) -> bool {
        self.run
            .as_ref()
            .is_some_and(|r| r.act.welcomes_throw(r.phase))
    }

    /// He was let go after [`Director::welcomes_throw`].
    pub fn thrown(&mut self) {
        if let Some(run) = &mut self.run {
            run.act.thrown();
        }
    }

    /// Stop now, tidily: Rocky is free and the props stow themselves briskly. Inside the
    /// taskbar he first climbs out (quickly).
    pub fn interrupt(&mut self, s: &Senses, cues: &mut Vec<Cue>) -> Interrupted {
        let Some(run) = &mut self.run else {
            return Interrupted::Free;
        };
        if run.act.is_underground() {
            run.act.hurry_out();
            // A souvenir he was showing comes along and is put back first.
            run.steps = VecDeque::from([Step::Beat(Beat::CrawlOut), Step::PutIn, Step::Shut]);
            if run.carried.is_none() {
                run.steps.remove(1);
            }
            run.step = None;
            run.t = 0;
            run.phase = ActivityPhase::PackingUp;
            return Interrupted::ClimbingOut;
        }
        self.drop_run(s, cues);
        Interrupted::Free
    }

    /// Like [`Director::interrupt`], but the human's hand already has him.
    pub fn snatch(&mut self, s: &Senses, cues: &mut Vec<Cue>) {
        self.drop_run(s, cues);
    }

    fn drop_run(&mut self, s: &Senses, cues: &mut Vec<Cue>) {
        let Some(run) = self.run.take() else {
            return;
        };
        self.gap_ms = self.rng.u32(ACTIVITY_GAP_MS);
        // His lamp goes out with him; the hole he was peeking out of is shut below.
        let mut props = match run.kind {
            ActivityKind::CrawlspaceInspection => Vec::new(),
            _ => run.act.props(s),
        };
        // A domino he was just putting down stands now.
        for lift in &mut self.field.lift {
            *lift = 0.0;
        }
        let own_line = run.kind == ActivityKind::DominoLine && !run.quiet;
        if own_line {
            props.extend(self.field.prop());
            self.field = DominoField::default();
        }
        let carried = run.carried.map(|item| (item, carried_point(&run, s)));
        let aboard = matches!(run.hatch, Some(h) if h.site == HatchSite::Ship)
            || s.on_ship
            || run.act.is_on_hull();
        // The old lid if one is open (a bay lid left with its ship), else a new hatch under
        // the things.
        let old = run.act.open_hatch().or(run.hatch);
        let old = old.filter(|h| h.site == HatchSite::Taskbar || s.ship.is_some());
        if !props.is_empty() || carried.is_some() || old.is_some() {
            let hatch = old.unwrap_or_else(|| {
                let half_w = TOOL_HATCH_HALF_1X;
                match s.roof() {
                    Some((l, r, y)) if aboard => HatchState {
                        pos: Vec2::new(s.foot.x.clamp(l, r), y).round(),
                        half_w,
                        site: HatchSite::Ship,
                        ..HatchState::default()
                    },
                    _ => {
                        let x = props
                            .iter()
                            .find_map(prop_x)
                            .or(carried.map(|(_, at)| at.x))
                            .unwrap_or(s.foot.x);
                        HatchState {
                            pos: Vec2::new(s.clamp_x(x, 0.0), s.floor()).round(),
                            half_w,
                            site: HatchSite::Taskbar,
                            ..HatchState::default()
                        }
                    }
                }
            });
            self.ghost = Some(Ghost {
                kind: run.kind,
                props,
                carried,
                opened: hatch.open,
                hatch,
                t: 0,
            });
        }
        cues.push(Cue::Body(BodyCommand::EndPose));
        cues.push(Cue::Body(BodyCommand::SetPace(1.0)));
    }

    /// Take everything off the stage this instant (Rocky is hidden, or the app quits).
    /// Dominoes put down during focus stay where they are for when he is back.
    pub fn clear(&mut self, cues: &mut Vec<Cue>) {
        self.ghost = None;
        let Some(run) = self.run.take() else {
            return;
        };
        self.gap_ms = self.rng.u32(ACTIVITY_GAP_MS);
        if run.kind == ActivityKind::DominoLine && !run.quiet {
            self.field = DominoField::default();
        }
        cues.push(Cue::Body(BodyCommand::EndPose));
        cues.push(Cue::Body(BodyCommand::SetPace(1.0)));
    }

    /// The monitors changed: forget a line whose floor is gone.
    pub fn check_floor(&mut self, monitors: &[Monitor]) {
        if let Some((a, b)) = self.field.span() {
            let stands = monitors.iter().any(|m| {
                m.floor_y() as f32 == self.field.floor
                    && m.work.left as f32 <= a
                    && m.work.right as f32 >= b
            });
            if !stands {
                self.field = DominoField::default();
            }
        }
    }

    /// Advance the script (and any stowing props) by one tick.
    pub fn tick(&mut self, s: &Senses, cues: &mut Vec<Cue>) {
        if let (Some(a), Some(b)) = (self.hull, s.ship)
            && a != b
        {
            let by = b.top_left() - a.top_left();
            let hatches = [
                self.run.as_mut().and_then(|r| r.hatch.as_mut()),
                self.ghost.as_mut().map(|g| &mut g.hatch),
            ];
            for h in hatches.into_iter().flatten() {
                if h.site == HatchSite::Ship {
                    h.pos += by;
                }
            }
        }
        self.hull = s.ship;
        if let Some(ghost) = &mut self.ghost {
            // A lid on a hull that is gone has nothing left to shut.
            let adrift = ghost.hatch.site == HatchSite::Ship && s.ship.is_none();
            if adrift || !ghost.tick(s.dt_ms) {
                self.ghost = None;
            }
        }
        let Some(mut run) = self.run.take() else {
            return;
        };
        let bay_open = matches!(run.hatch, Some(h) if h.site == HatchSite::Ship);
        if (bay_open || run.act.needs_hull(run.phase)) && s.ship.is_none() {
            // The ship was minimized under the show: what is left goes into the taskbar.
            let kind = run.kind;
            self.run = Some(run);
            self.drop_run(s, cues);
            cues.push(Cue::Done(kind));
            return;
        }
        run.t = run.t.saturating_add(s.dt_ms);
        // Instant steps chain; the bound only guards against a script that never waits.
        for _ in 0..64 {
            let Some(step) = run.step.clone() else {
                match run.steps.pop_front() {
                    Some(next) => {
                        run.step = Some(next);
                        run.fresh = true;
                        run.t = 0;
                        continue;
                    }
                    None => {
                        self.gap_ms = self.rng.u32(ACTIVITY_GAP_MS);
                        cues.push(Cue::Body(BodyCommand::EndPose));
                        cues.push(Cue::Body(BodyCommand::SetPace(1.0)));
                        cues.push(Cue::Done(run.kind));
                        return;
                    }
                }
            };
            let done = self.play(&mut run, &step, s, cues);
            run.fresh = false;
            if !done {
                break;
            }
            run.step = None;
        }
        run.clicked = false;
        run.knocks.clear();
        self.run = Some(run);
    }

    /// Play one step for this tick; true when it is finished.
    fn play(&mut self, run: &mut Run, step: &Step, s: &Senses, cues: &mut Vec<Cue>) -> bool {
        let first = run.fresh;
        // An errand starts from a standstill: a beat may end before the walk it ordered, and
        // the rest of that walk would lead him off the hull while the bay is open.
        if first && matches!(step, Step::Board | Step::Descend | Step::Open { .. }) {
            cues.push(Cue::Body(BodyCommand::Stop));
        }
        match step {
            Step::Settle => {
                !matches!(s.mode, AnimState::Fall | AnimState::Dragged) || run.t >= SETTLE_LIMIT_MS
            }
            Step::Phase(phase) => {
                run.phase = *phase;
                true
            }
            Step::Say(text, ms) => {
                run.say(text.clone(), *ms, cues);
                true
            }
            Step::Sound(sound, gain) => {
                run.sound(*sound, *gain, cues);
                true
            }
            Step::Look(look) => {
                run.look = *look;
                true
            }
            Step::Wait(ms) => run.t >= *ms,
            Step::Pace(pace) => {
                cues.push(Cue::Body(BodyCommand::SetPace(*pace)));
                true
            }
            Step::Walk(goal) => self.walk(run, *goal, first, s, cues),
            Step::Fetch { item, aboard } => {
                let route = if s.can_board || s.on_ship {
                    run.source = Source::Ship;
                    let mut route = Vec::new();
                    if !s.on_ship {
                        route.push(Step::Board);
                    }
                    route.extend(take_out(*item));
                    if !aboard {
                        route.push(Step::Descend);
                    }
                    route
                } else {
                    run.source = Source::Hatch;
                    hatch_route(take_out(*item))
                };
                run.insert(route);
                true
            }
            Step::Stow => {
                let route = if run.carried.is_none() {
                    Vec::new()
                } else if run.source == Source::Ship && (s.can_board || s.on_ship) {
                    let mut route = Vec::new();
                    if !s.on_ship {
                        route.push(Step::Board);
                    }
                    route.extend(put_in());
                    route
                } else {
                    run.source = Source::Hatch;
                    hatch_route(put_in())
                };
                run.insert(route);
                true
            }
            Step::Board => {
                if first {
                    run.look = None;
                    cues.push(Cue::Body(BodyCommand::ClimbToShip));
                }
                if s.happened(|e| *e == BodyEvent::ShipBoarded) || (s.on_ship && run.t > 200) {
                    return true;
                }
                let failed = !first && s.happened(|e| *e == BodyEvent::ShipClimbCancelled);
                if failed || run.t >= BOARD_LIMIT_MS || (!first && !s.can_board) {
                    self.reroute(run, cues);
                    return true;
                }
                false
            }
            Step::Descend => {
                if first {
                    run.look = None;
                    if !s.on_ship {
                        return true;
                    }
                    cues.push(Cue::Body(BodyCommand::DescendFromShip));
                }
                // `ShipLeft`, or knocked off the ladder and back on his feet.
                s.happened(|e| matches!(e, BodyEvent::ShipLeft | BodyEvent::Landed { .. }))
                    || run.t >= DESCEND_LIMIT_MS
            }
            Step::Open { half_w, reach } => {
                if first {
                    run.hatch = Some(self.cut_hatch(*half_w, *reach, s));
                }
                let Some(h) = &mut run.hatch else {
                    return true;
                };
                h.seam = ramp(run.t, SEAM_MS);
                let lid = run.t.saturating_sub(SEAM_MS);
                let was = h.open;
                h.open = ease_out(ramp(lid, LID_MS));
                if was == 0.0 && h.open > 0.0 {
                    run.sound(Sound::Step, 0.5, cues);
                }
                lid >= LID_MS
            }
            Step::Shut => {
                let Some(h) = &mut run.hatch else {
                    return true;
                };
                h.open = h.open.min(1.0 - ease_in(ramp(run.t, LID_MS)));
                let faded = ramp(run.t.saturating_sub(LID_MS), SEAM_MS);
                h.seam = 1.0 - faded;
                if h.open <= 0.0 && faded >= 1.0 {
                    run.hatch = None;
                    run.sound(Sound::Step, 0.5, cues);
                    return true;
                }
                false
            }
            Step::TakeOut(item) => {
                run.look = Some(if run.t < REACH_MS / 2 {
                    AnimState::Thinking
                } else {
                    AnimState::Curious
                });
                if run.t < REACH_MS {
                    return false;
                }
                run.carried = Some(*item);
                run.lift = ease_out(ramp(run.t - REACH_MS, LIFT_MS));
                if run.t < REACH_MS + LIFT_MS {
                    return false;
                }
                run.lift = 1.0;
                run.look = None;
                true
            }
            Step::PutIn => {
                run.look = Some(AnimState::Curious);
                run.lift = 1.0 - ease_in(ramp(run.t, LIFT_MS));
                if run.t < LIFT_MS {
                    return false;
                }
                run.carried = None;
                run.lift = 1.0;
                run.look = None;
                true
            }
            Step::Beat(beat) => {
                super::acts::play(run, *beat, s, &mut self.field, &mut self.rng, cues)
            }
        }
    }

    /// The ship cannot be reached after all: the same errand through a floor hatch.
    fn reroute(&mut self, run: &mut Run, cues: &mut Vec<Cue>) {
        cues.push(Cue::Body(BodyCommand::CancelStunt));
        run.source = Source::Hatch;
        if run.kind.needs_ship() && run.phase == ActivityPhase::Fetching {
            run.say("Ship too far! Rocky try later. Is okay!", 2_500, cues);
            run.steps.clear();
            return;
        }
        if run.phase == ActivityPhase::Fetching {
            let until = run.next_phase_at(ActivityPhase::Setup);
            let item = run.steps.iter().take(until).find_map(|st| match st {
                Step::TakeOut(item) => Some(*item),
                _ => None,
            });
            run.steps.drain(..until);
            if let Some(item) = item {
                run.insert(hatch_route(take_out(item)));
            }
        } else {
            let until = run
                .steps
                .iter()
                .position(|st| *st == Step::Shut)
                .map_or(0, |i| i + 1);
            run.steps.drain(..until);
            run.insert(hatch_route(put_in()));
        }
    }

    fn walk(
        &mut self,
        run: &mut Run,
        goal: Goal,
        first: bool,
        s: &Senses,
        cues: &mut Vec<Cue>,
    ) -> bool {
        if first {
            run.look = None;
            let x = match goal {
                Goal::X(x) => s.clamp_x(x, 0.0),
                Goal::Mark => s.clamp_x(run.mark, 0.0),
                Goal::Clear => self.clear_spot(s),
                Goal::Roof(u) => match s.roof() {
                    Some((l, r, _)) => l + (r - l) * u,
                    None => return true,
                },
            };
            run.mark = x;
            if (x - s.foot.x).abs() < 1.0 {
                return true;
            }
            cues.push(Cue::Body(BodyCommand::WalkTo {
                x: x.round() as i32,
            }));
            return false;
        }
        s.happened(|e| *e == BodyEvent::Arrived) || run.t >= WALK_LIMIT_MS
    }

    /// A few steps away with room for a hatch in front of him, clear of the dominoes.
    fn clear_spot(&mut self, s: &Senses) -> f32 {
        let pad = HATCH_REACH_1X * s.s() + 20.0 * s.s();
        let (lo, hi) = s.walk_range();
        let (lo, hi) = (lo + pad, hi - pad);
        let mid = (lo + hi) * 0.5;
        let away = (50.0 + 50.0 * self.rng.f32()) * s.s();
        let mut x = if s.foot.x < mid {
            s.foot.x + away
        } else {
            s.foot.x - away
        };
        if let Some((a, b)) = self.field.span() {
            let keep = (HATCH_REACH_1X + 30.0) * s.s();
            if x > a - keep && x < b + keep {
                // Past the nearer end that has room.
                let (left, right) = (a - keep, b + keep);
                x = if right <= hi && (x - left > right - x || left < lo) {
                    right
                } else {
                    left
                };
            }
        }
        crate::body::physics::clamp_or_mid(x, lo, hi)
    }

    /// A shut hatch in front of him: in the taskbar, or the cargo bay when he is aboard.
    fn cut_hatch(&self, half_w: i32, reach: f32, s: &Senses) -> HatchState {
        let reach = reach * s.s();
        let (lo, hi, y, site) = match s.roof() {
            Some((l, r, y)) if s.on_ship => (l, r, y, HatchSite::Ship),
            _ => {
                let (l, r) = s.walk_range();
                (l, r, s.floor(), HatchSite::Taskbar)
            }
        };
        let side = if s.dir.faces_right() { 1.0 } else { -1.0 };
        let free = |x: f32| {
            let clear_of_line = self.field.span().is_none_or(|(a, b)| {
                let w = half_w as f32 * s.s();
                site == HatchSite::Ship || x + w < a - 4.0 || x - w > b + 4.0
            });
            x >= lo && x <= hi && clear_of_line
        };
        let x = [s.foot.x + side * reach, s.foot.x - side * reach]
            .into_iter()
            .find(|&x| free(x))
            .unwrap_or_else(|| crate::body::physics::clamp_or_mid(s.foot.x + side * reach, lo, hi));
        HatchState {
            pos: Vec2::new(x, y).round(),
            half_w,
            open: 0.0,
            seam: 0.0,
            site,
        }
    }

    // -------------------------------------------------------------- what to show -------

    /// What Rocky looks like, when the activity overrides his body's animation.
    pub fn look(&self) -> Option<AnimState> {
        self.run.as_ref()?.look
    }

    /// Where he faces, when the activity overrides it (spinning in zero-G).
    pub fn facing(&self) -> Option<Direction> {
        self.run.as_ref()?.facing
    }

    /// He is completely inside the taskbar, so there is nothing of him to see.
    pub fn hides_rocky(&self) -> bool {
        self.run.as_ref().is_some_and(|r| r.inside)
    }

    /// Where his voice comes from when he is not where his body is (under the floor).
    pub fn speaks_from(&self) -> Option<Vec2> {
        self.run.as_ref()?.act.speaks_from()
    }

    /// How much higher than his raised claws his speech bubble has to be (1x px), because he
    /// holds something up over his head.
    pub fn bubble_lift(&self) -> i32 {
        let raised = self.run.as_ref().is_some_and(|r| {
            let raises = matches!(
                r.look,
                Some(AnimState::Excited | AnimState::Happy | AnimState::Greeting)
            );
            r.carried.is_some() && raises
        });
        let act = self.run.as_ref().map_or(0, |r| r.act.reach_1x());
        if raised { HELD_UP_1X } else { act }
    }

    /// Everything on stage, or `None` for an empty one. `s` must hold Rocky's final position
    /// of this tick, so that what he carries stays in his claw.
    pub fn scene(&self, s: &Senses) -> Option<ActivityScene> {
        let line = self.field.prop();
        let mut scene = match (&self.run, &self.ghost) {
            (Some(run), _) => {
                let mut scene = ActivityScene::new(run.kind, run.phase);
                scene.hatch = run.hatch;
                scene.rocky_clip_y = run.clip;
                scene.props = run.act.props(s);
                if let Some(item) = run.carried {
                    scene.carried_item = Some(item);
                    scene.carried_at = carried_point(run, s).round();
                }
                scene
            }
            (None, Some(ghost)) => ghost.scene(),
            (None, None) => {
                line.as_ref()?;
                ActivityScene::new(ActivityKind::DominoLine, ActivityPhase::Setup)
            }
        };
        scene.props.extend(line);
        Some(scene)
    }
}

fn carried_point(run: &Run, s: &Senses) -> Vec2 {
    if let Some(at) = run.carried_at {
        return at;
    }
    let claw = run.claw(s.foot, s.mode, s.dir, s.s());
    match run.hatch {
        Some(h) if run.lift < 1.0 => {
            let inside = h.pos.as_vec2() + Vec2::new(0.0, 14.0 * s.s());
            inside.lerp(claw, run.lift)
        }
        _ => claw,
    }
}

/// A column that belongs to `prop`, for the hatch it is stowed into.
fn prop_x(prop: &ActivityProp) -> Option<f32> {
    let at = |p: IVec2| Some(p.x as f32);
    match prop {
        ActivityProp::Crawlspace { lamp, .. } => lamp.and_then(at),
        ActivityProp::Dominoes { dominoes, bell, .. } => dominoes
            .get(dominoes.len() / 2)
            .map(|d| d.pos)
            .or(bell.map(|b| b.pos))
            .and_then(at),
        ActivityProp::GiftCapsule { pos, .. } => at(*pos),
        ActivityProp::BowlingPins { pins } => pins.get(pins.len() / 2).and_then(|p| at(p.pos)),
        ActivityProp::PressureBall { center, .. } => at(*center),
        ActivityProp::PrivacyScreen { base, .. } => at(*base),
        ActivityProp::BaseSixClock { center, .. } => at(*center),
        ActivityProp::FishingChain { grip, .. } => at(*grip),
        ActivityProp::Tether { anchor, .. } => at(*anchor),
        ActivityProp::TapeMeasure { from, .. } => at(*from),
        ActivityProp::NightWatch { lantern, .. } => at(*lantern),
        ActivityProp::ValetWands { left, .. } => at(left.grip),
        ActivityProp::Jam { .. } | ActivityProp::Sonar { .. } => None,
    }
}

const fn open_tool_hatch() -> Step {
    Step::Open {
        half_w: TOOL_HATCH_HALF_1X,
        reach: HATCH_REACH_1X,
    }
}

/// The wide hatch he climbs through himself.
pub(super) const fn open_crawl_hatch() -> Step {
    Step::Open {
        half_w: CRAWL_HATCH_HALF_1X,
        reach: CRAWL_REACH_1X,
    }
}

/// At the bay or hatch: open, reach in, lift it out, shut.
fn take_out(item: CarriedItem) -> Vec<Step> {
    vec![open_tool_hatch(), Step::TakeOut(item), Step::Shut]
}

fn put_in() -> Vec<Step> {
    vec![open_tool_hatch(), Step::PutIn, Step::Shut]
}

/// The floor-hatch errand: a clear spot first.
fn hatch_route(at_the_hatch: Vec<Step>) -> Vec<Step> {
    let mut route = vec![Step::Walk(Goal::Clear)];
    route.extend(at_the_hatch);
    route
}
