//! Click-versus-drag detection for a captured left button (Rocky's window and panel chips).
//! Platform-neutral: the Win32 layer feeds it screen points and `SM_CXDRAG`/`SM_CYDRAG`.

use rocky_core::IVec2;

/// What one mouse event meant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GestureEvent {
    /// Released without ever leaving the drag threshold.
    Click,
    /// The cursor left the threshold box around the press point (first time only).
    DragStart(IVec2),
    /// Another move while dragging.
    DragMove(IVec2),
    /// Released (or capture lost) while dragging.
    DragEnd(IVec2),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum State {
    #[default]
    Idle,
    Pressed {
        origin: IVec2,
        threshold: IVec2,
    },
    Dragging {
        last: IVec2,
    },
}

/// One press-move-release gesture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Gesture {
    state: State,
}

impl Gesture {
    pub const fn new() -> Self {
        Self { state: State::Idle }
    }

    /// The button went down at `p`. `threshold` is (`SM_CXDRAG`, `SM_CYDRAG`): the number
    /// of pixels on either side of the press point the cursor may move and still click.
    pub fn press(&mut self, p: IVec2, threshold: IVec2) {
        self.state = State::Pressed {
            origin: p,
            threshold: IVec2::new(threshold.x.max(1), threshold.y.max(1)),
        };
    }

    /// The cursor moved to `p` while the button is held.
    pub fn motion(&mut self, p: IVec2) -> Option<GestureEvent> {
        match self.state {
            State::Idle => None,
            State::Pressed { origin, threshold } => {
                let d = p - origin;
                if d.x.abs() > threshold.x || d.y.abs() > threshold.y {
                    self.state = State::Dragging { last: p };
                    Some(GestureEvent::DragStart(p))
                } else {
                    None
                }
            }
            State::Dragging { last } if last == p => None,
            State::Dragging { .. } => {
                self.state = State::Dragging { last: p };
                Some(GestureEvent::DragMove(p))
            }
        }
    }

    /// The button came up at `p`.
    pub fn release(&mut self, p: IVec2) -> Option<GestureEvent> {
        let event = match self.state {
            State::Idle => None,
            State::Pressed { .. } => Some(GestureEvent::Click),
            State::Dragging { .. } => Some(GestureEvent::DragEnd(p)),
        };
        self.state = State::Idle;
        event
    }

    /// Capture was taken away (`WM_CAPTURECHANGED`, Esc, window hidden): a drag ends where
    /// it last was; a pending click is dropped.
    pub fn cancel(&mut self) -> Option<GestureEvent> {
        let event = match self.state {
            State::Dragging { last } => Some(GestureEvent::DragEnd(last)),
            _ => None,
        };
        self.state = State::Idle;
        event
    }

    pub fn is_active(&self) -> bool {
        self.state != State::Idle
    }

    #[cfg(test)]
    pub fn is_dragging(&self) -> bool {
        matches!(self.state, State::Dragging { .. })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: IVec2 = IVec2::new(4, 4);

    #[test]
    fn small_wobble_is_a_click() {
        let mut g = Gesture::new();
        g.press(IVec2::new(100, 100), T);
        assert!(g.is_active() && !g.is_dragging());
        assert_eq!(
            g.motion(IVec2::new(104, 96)),
            None,
            "exactly on the threshold"
        );
        assert_eq!(g.release(IVec2::new(103, 97)), Some(GestureEvent::Click));
        assert!(!g.is_active());
    }

    #[test]
    fn leaving_the_box_starts_a_drag_once() {
        let mut g = Gesture::new();
        g.press(IVec2::new(100, 100), T);
        assert_eq!(
            g.motion(IVec2::new(105, 100)),
            Some(GestureEvent::DragStart(IVec2::new(105, 100)))
        );
        assert!(g.is_dragging());
        assert_eq!(
            g.motion(IVec2::new(90, 140)),
            Some(GestureEvent::DragMove(IVec2::new(90, 140)))
        );
        assert_eq!(g.motion(IVec2::new(90, 140)), None, "no duplicate moves");
        // Coming back near the origin is still a drag.
        assert_eq!(
            g.motion(IVec2::new(100, 100)),
            Some(GestureEvent::DragMove(IVec2::new(100, 100)))
        );
        assert_eq!(
            g.release(IVec2::new(101, 100)),
            Some(GestureEvent::DragEnd(IVec2::new(101, 100)))
        );
        assert_eq!(g.release(IVec2::ZERO), None);
    }

    #[test]
    fn vertical_threshold_is_separate() {
        let mut g = Gesture::new();
        g.press(IVec2::ZERO, IVec2::new(10, 2));
        assert_eq!(g.motion(IVec2::new(9, 0)), None);
        assert!(matches!(
            g.motion(IVec2::new(0, 3)),
            Some(GestureEvent::DragStart(_))
        ));
    }

    #[test]
    fn zero_threshold_is_treated_as_one_pixel() {
        let mut g = Gesture::new();
        g.press(IVec2::ZERO, IVec2::ZERO);
        assert_eq!(g.motion(IVec2::new(1, 1)), None);
        assert!(g.motion(IVec2::new(2, 0)).is_some());
    }

    #[test]
    fn cancel_ends_drags_and_drops_clicks() {
        let mut g = Gesture::new();
        assert_eq!(g.motion(IVec2::new(50, 50)), None, "idle ignores moves");
        g.press(IVec2::ZERO, T);
        assert_eq!(g.cancel(), None);
        assert!(!g.is_active());
        g.press(IVec2::ZERO, T);
        g.motion(IVec2::new(20, 0));
        g.motion(IVec2::new(30, 5));
        assert_eq!(g.cancel(), Some(GestureEvent::DragEnd(IVec2::new(30, 5))));
        assert_eq!(g.cancel(), None);
    }
}
