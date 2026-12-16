//! Hover-petting: turning mouse moves over Rocky into `Input::RockyPetStroke`s
//! (platform-neutral).
//!
//! The shell feeds every button-free `WM_MOUSEMOVE` over Rocky's opaque pixels to a
//! [`StrokeDetector`] as a screen point. A stroke is sent once the cursor has *travelled*
//! [`STROKE_MIN_TRAVEL_PX`] since the last one (so a resting cursor, or Rocky walking
//! under a still one, never pets him) and at most every [`STROKE_INTERVAL_MS`]: rubbing
//! back and forth ramps his petting heat at a steady pace however fast the mouse reports.
//! A pause of [`STROKE_GAP_MS`] starts a new rub (re-entering from far away is not travel).

use rocky_core::IVec2;

/// Cursor travel (px, summed along its path) that makes one stroke.
pub const STROKE_MIN_TRAVEL_PX: f32 = 8.0;
/// At most one stroke this often (ms).
pub const STROKE_INTERVAL_MS: u64 = 110;
/// Moves further apart than this (ms) start a new rub.
pub const STROKE_GAP_MS: u64 = 300;

/// Turns cursor motion over Rocky into throttled pet strokes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StrokeDetector {
    /// The previous point and when it was seen.
    last: Option<(IVec2, u64)>,
    /// Distance travelled since the last stroke (or the start of this rub).
    travel: f32,
    /// When the last stroke was sent.
    last_stroke_ms: Option<u64>,
}

impl StrokeDetector {
    pub const fn new() -> Self {
        Self {
            last: None,
            travel: 0.0,
            last_stroke_ms: None,
        }
    }

    /// The cursor is at screen point `p` at monotonic time `now_ms` (no button held).
    /// True when this move completes a stroke to send.
    pub fn motion(&mut self, p: IVec2, now_ms: u64) -> bool {
        match self.last {
            Some((q, t)) if now_ms.saturating_sub(t) <= STROKE_GAP_MS => {
                self.travel += (q.distance_sq(p) as f32).sqrt();
            }
            _ => self.travel = 0.0,
        }
        self.last = Some((p, now_ms));
        let rested = self
            .last_stroke_ms
            .is_none_or(|s| now_ms.saturating_sub(s) >= STROKE_INTERVAL_MS);
        if self.travel >= STROKE_MIN_TRAVEL_PX && rested {
            self.travel = 0.0;
            self.last_stroke_ms = Some(now_ms);
            true
        } else {
            false
        }
    }

    /// Forget the current rub (a button went down, Rocky was hidden).
    pub fn reset(&mut self) {
        self.last = None;
        self.travel = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rub left and right by `step` px every `every_ms`, `n` moves; the stroke times.
    fn rub(d: &mut StrokeDetector, start_ms: u64, step: i32, every_ms: u64, n: u32) -> Vec<u64> {
        let mut strokes = Vec::new();
        for i in 0..n {
            let x = if i % 2 == 0 { 500 } else { 500 + step };
            let t = start_ms + u64::from(i) * every_ms;
            if d.motion(IVec2::new(x, 700), t) {
                strokes.push(t);
            }
        }
        strokes
    }

    #[test]
    fn rubbing_strokes_at_a_throttled_pace() {
        let mut d = StrokeDetector::new();
        // 16 ms mouse reports, 12 px swings, for 1.6 s.
        let strokes = rub(&mut d, 10_000, 12, 16, 100);
        assert!(strokes.len() >= 10, "{strokes:?}");
        for pair in strokes.windows(2) {
            assert!(pair[1] - pair[0] >= STROKE_INTERVAL_MS, "{strokes:?}");
            assert!(pair[1] - pair[0] <= STROKE_INTERVAL_MS + 16, "{strokes:?}");
        }
        assert_eq!(
            strokes[0], 10_016,
            "the first swing already travelled 12 px"
        );
    }

    #[test]
    fn a_resting_or_jittering_cursor_never_pets() {
        let mut d = StrokeDetector::new();
        // Rocky walks under a still cursor: same point over and over.
        assert!(rub(&mut d, 0, 0, 33, 200).is_empty());
        // Sensor jitter of 1 px, but only for a moment at a time.
        let mut d = StrokeDetector::new();
        let mut sent = 0;
        for i in 0..50u64 {
            // 1 px jitter then a long pause: travel never accumulates.
            sent += u32::from(d.motion(IVec2::new(300 + (i % 2) as i32, 300), i * 400));
        }
        assert_eq!(sent, 0);
    }

    #[test]
    fn slow_travel_accumulates_until_it_counts() {
        let mut d = StrokeDetector::new();
        let mut t = 0;
        let mut first = None;
        for x in 0..20 {
            t += 40;
            if d.motion(IVec2::new(100 + x, 100), t) && first.is_none() {
                first = Some(x);
            }
        }
        assert_eq!(first, Some(8), "8 one-pixel steps make 8 px of travel");
    }

    #[test]
    fn a_pause_or_a_reset_starts_a_new_rub() {
        let mut d = StrokeDetector::new();
        assert!(!d.motion(IVec2::new(0, 0), 1_000));
        // Re-entering far away after a pause is not travel.
        assert!(!d.motion(IVec2::new(400, 0), 1_000 + STROKE_GAP_MS + 1));
        assert!(!d.motion(IVec2::new(404, 0), 1_000 + STROKE_GAP_MS + 20));
        assert!(d.motion(IVec2::new(408, 0), 1_000 + STROKE_GAP_MS + 40));
        d.reset();
        assert!(
            !d.motion(IVec2::new(0, 0), 2_000),
            "a reset forgets the last point"
        );
        // Diagonal travel counts by its length: 6-8-10.
        assert!(d.motion(IVec2::new(6, 8), 2_200));
    }
}
