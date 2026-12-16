//! What Rocky notices of the mouse when it is *not* on him (platform-neutral).
//!
//! The shell installs no mouse hook. On every tick it reads the cursor position and, only
//! while the cursor is on a [`knock_spot`], the state of the primary button:
//!
//! * [`CursorWatch`] thins the positions out into `Input::CursorMoved`: at most one every
//!   [`CURSOR_INTERVAL_MS`], and only after [`CURSOR_MIN_MOVE_PX`] of movement.
//! * [`KnockDetector`] turns button states into `Input::TaskbarKnock`s: one per press that
//!   began on a knock spot. The click itself goes to whatever is under the cursor.

use rocky_core::{IRect, IVec2, Monitor};

/// At most one `CursorMoved` this often (ms).
pub const CURSOR_INTERVAL_MS: u64 = 100;
/// Smaller movements than this (px) are not worth telling.
pub const CURSOR_MIN_MOVE_PX: i32 = 3;

/// How far above the taskbar a click still counts as a knock during an activity (1x px): as
/// high as a domino or an open hatch lid.
pub const KNOCK_ABOVE_SHOW_1X: i32 = 30;
/// The same at any other time: the taskbar's edge only, so that clicking in the last line
/// of a maximized window never calls him.
pub const KNOCK_ABOVE_1X: i32 = 4;
/// Slack around the things on stage (1x px).
pub const KNOCK_SLACK_1X: i32 = 6;

/// Thins cursor positions out into the ones worth an `Input::CursorMoved`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CursorWatch {
    /// The last position told, and when (monotonic ms).
    told: Option<(IVec2, u64)>,
}

impl CursorWatch {
    pub const fn new() -> Self {
        Self { told: None }
    }

    /// The cursor is at `p` at `now_ms`. True when the core should hear about it.
    pub fn poll(&mut self, p: IVec2, now_ms: u64) -> bool {
        let news = self.told.is_none_or(|(q, t)| {
            now_ms.saturating_sub(t) >= CURSOR_INTERVAL_MS
                && p.distance_sq(q) >= i64::from(CURSOR_MIN_MOVE_PX * CURSOR_MIN_MOVE_PX)
        });
        if news {
            self.told = Some((p, now_ms));
        }
        news
    }
}

/// The primary mouse button as `GetAsyncKeyState` reports it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Button {
    /// It is down now.
    pub down: bool,
    /// It went down since the last time anyone asked (catches a click between two polls).
    pub pressed: bool,
}

/// Finds the presses that begin on a knock spot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KnockDetector {
    /// Whether the button was down at the last poll, if that was on a knock spot too.
    was_down: Option<bool>,
}

impl KnockDetector {
    pub const fn new() -> Self {
        Self { was_down: None }
    }

    /// One poll; `button` is only asked while the cursor is on a knock spot. The first poll
    /// after arriving there never counts: a button that is already down is a drag passing
    /// by, and `pressed` may be about a click elsewhere.
    pub fn poll(&mut self, on_spot: bool, button: impl FnOnce() -> Button) -> bool {
        if !on_spot {
            self.was_down = None;
            return false;
        }
        let b = button();
        let was_down = self.was_down.replace(b.down);
        was_down.is_some_and(|was| b.pressed || (b.down && !was))
    }
}

/// Is `p` on the taskbar of its monitor `mon`, on its edge, or on something of the current
/// activity scene (`stage`, its screen rectangle: dominoes may stand there without a
/// `show` going on)? `scale` is Rocky's pixel scale there.
pub fn knock_spot(p: IVec2, mon: &Monitor, scale: u32, stage: Option<IRect>, show: bool) -> bool {
    let s = scale.max(1) as i32;
    if let Some(r) = stage {
        let pad = KNOCK_SLACK_1X * s;
        if IRect::new(r.left - pad, r.top - pad, r.right + pad, r.bottom + pad).contains(p) {
            return true;
        }
    }
    let above = if show {
        KNOCK_ABOVE_SHOW_1X
    } else {
        KNOCK_ABOVE_1X
    };
    mon.bounds.contains(p) && p.y >= mon.floor_y() - above * s
}

#[cfg(test)]
mod tests {
    use super::*;

    const FHD: Monitor = Monitor::with_bottom_taskbar(IRect::from_xywh(0, 0, 1920, 1080), 48, 96);
    const UP: Button = Button {
        down: false,
        pressed: false,
    };
    const DOWN: Button = Button {
        down: true,
        pressed: false,
    };
    const NEWLY_DOWN: Button = Button {
        down: true,
        pressed: true,
    };
    const CLICKED_BETWEEN: Button = Button {
        down: false,
        pressed: true,
    };

    #[test]
    fn cursor_moves_are_throttled_and_still_end_at_the_resting_place() {
        let mut w = CursorWatch::new();
        let mut told = Vec::new();
        // 33 ms ticks: a quick 10-tick sweep, then the cursor rests.
        for i in 0..60u64 {
            let x = 100 + 40 * i.min(10) as i32;
            if w.poll(IVec2::new(x, 500), i * 33) {
                told.push((x, i * 33));
            }
        }
        assert_eq!(told[0], (100, 0), "the first position is news");
        for pair in told.windows(2) {
            assert!(pair[1].1 - pair[0].1 >= CURSOR_INTERVAL_MS, "{told:?}");
        }
        assert_eq!(told.last().unwrap().0, 500, "{told:?}");
        assert!(told.len() <= 5, "silent once it rests: {told:?}");
    }

    #[test]
    fn jitter_is_not_a_move_but_slow_drift_adds_up() {
        let mut w = CursorWatch::new();
        assert!(w.poll(IVec2::new(100, 100), 0));
        assert!(!w.poll(IVec2::new(102, 101), 1_000));
        assert!(!w.poll(IVec2::new(98, 100), 2_000));
        assert!(w.poll(IVec2::new(103, 100), 3_000));
        // 1 px a second: told each time it got 3 px away from the last told position.
        let n = (1..=30)
            .filter(|&i| w.poll(IVec2::new(103 + i, 100), 3_000 + i as u64 * 1_000))
            .count();
        assert_eq!(n, 10);
    }

    #[test]
    fn one_knock_per_press() {
        let mut k = KnockDetector::new();
        let polls = [UP, NEWLY_DOWN, DOWN, DOWN, UP, UP, DOWN, UP];
        let knocks: Vec<bool> = polls.iter().map(|&b| k.poll(true, || b)).collect();
        assert_eq!(
            knocks,
            [false, true, false, false, false, false, true, false]
        );
        // A click shorter than a tick, and one released and repeated between two polls.
        assert!(k.poll(true, || CLICKED_BETWEEN));
        assert!(k.poll(true, || NEWLY_DOWN));
        assert!(k.poll(true, || NEWLY_DOWN));
    }

    #[test]
    fn drags_and_clicks_from_elsewhere_do_not_knock() {
        let mut k = KnockDetector::new();
        // The button is not even looked at away from the taskbar.
        assert!(!k.poll(false, || panic!("asked for the button")));
        // Dragging something down onto the taskbar, then letting go.
        assert!(!k.poll(true, || NEWLY_DOWN));
        assert!(!k.poll(true, || DOWN));
        assert!(!k.poll(true, || UP));
        // Leaving and coming back with a stale "pressed".
        assert!(!k.poll(false, || UP));
        assert!(!k.poll(true, || CLICKED_BETWEEN));
        assert!(k.poll(true, || DOWN), "and now a real one");
    }

    #[test]
    fn knock_spots() {
        let at = |x, y| IVec2::new(x, y);
        let spot = |p, stage| knock_spot(p, &FHD, 2, stage, false);
        assert!(spot(at(500, 1050), None), "on the taskbar");
        assert!(spot(at(500, 1030), None), "on its edge");
        assert!(!spot(at(500, 1020), None), "a status bar of some window");
        assert!(!spot(at(500, 1090), None), "below the screen");
        assert!(!spot(at(-5, 1050), None));
        // Dominoes are standing around: their whole height counts, but only theirs.
        let line = Some(IRect::new(300, 980, 700, 1032));
        assert!(spot(at(500, 985), line));
        assert!(!spot(at(900, 985), line));
        // He is listening for knocks from inside the taskbar.
        assert!(knock_spot(at(900, 985), &FHD, 2, None, true));
        assert!(!knock_spot(at(900, 960), &FHD, 2, None, true));
        // A lunch screen or a gift capsule reaches higher.
        let screen = Some(IRect::new(300, 800, 420, 1032));
        assert!(spot(at(360, 810), screen));
        assert!(spot(at(425, 810), screen), "a little slack");
        assert!(!spot(at(460, 810), screen));
        // No taskbar (hidden): only the last rows of the screen.
        let bare = Monitor::with_bottom_taskbar(IRect::from_xywh(0, 0, 1280, 720), 0, 96);
        assert!(knock_spot(at(10, 715), &bare, 2, None, false));
        assert!(!knock_spot(at(10, 700), &bare, 2, None, false));
    }
}
