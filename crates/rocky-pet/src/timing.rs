//! The shell's clocks: monotonic `dt_ms` for `Input::Tick` (clamped so a suspended PC does
//! not teleport Rocky), wall-clock `now_ms`, and timer intervals. Platform-neutral.

use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// The largest `dt_ms` ever sent in one `Input::Tick` (see `rocky_core::io::Input::Tick`).
pub const MAX_DT_MS: u32 = 250;

/// The tick rate before the core's first `Output::SetTimerHz`.
pub const DEFAULT_TICK_HZ: u32 = 30;

/// Period of the shell's own housekeeping timer (fullscreen probe, debounced saves,
/// topmost re-assertion).
pub const POLL_MS: u32 = 1000;

/// How often the overlay windows re-assert `HWND_TOPMOST`.
pub const TOPMOST_EVERY_POLLS: u32 = 2;

/// Monotonic tick deltas from `Instant`s.
#[derive(Clone, Copy, Debug, Default)]
pub struct TickClock {
    last: Option<Instant>,
}

impl TickClock {
    pub const fn new() -> Self {
        Self { last: None }
    }

    /// Milliseconds since the previous call (0 for the first), clamped to [`MAX_DT_MS`].
    pub fn advance(&mut self, now: Instant) -> u32 {
        let dt = self
            .last
            .map_or(0, |last| now.saturating_duration_since(last).as_millis());
        self.last = Some(now);
        u32::try_from(dt).unwrap_or(u32::MAX).min(MAX_DT_MS)
    }

    /// Forget the previous tick (e.g. after the timer was stopped), so the next delta is 0.
    pub fn reset(&mut self) {
        self.last = None;
    }
}

/// `SetTimer` period for a tick rate: 30 Hz -> 33 ms, 1 Hz -> 1000 ms; 0 Hz is treated
/// as 1 Hz (the core never stops the clock entirely).
pub const fn interval_ms(hz: u32) -> u32 {
    if hz == 0 {
        1000
    } else if hz >= 1000 {
        1
    } else {
        1000 / hz
    }
}

/// Unix time in ms (0 before 1970, which only a broken clock reports).
pub fn unix_ms(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// A seed for `Pet::new` that differs between runs.
pub fn seed(t: SystemTime, pid: u32) -> u64 {
    let ns = t
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64);
    // splitmix64 finaliser so close start times still give unrelated seeds.
    let mut z = ns ^ (u64::from(pid) << 32) ^ 0x9E37_79B9_7F4A_7C15;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn first_tick_is_zero_then_deltas_are_clamped() {
        let t0 = Instant::now();
        let mut c = TickClock::new();
        assert_eq!(c.advance(t0), 0);
        assert_eq!(c.advance(t0 + Duration::from_millis(33)), 33);
        assert_eq!(c.advance(t0 + Duration::from_millis(66)), 33);
        // Resume from sleep: one long gap is clamped.
        assert_eq!(c.advance(t0 + Duration::from_secs(3600)), MAX_DT_MS);
        // A clock that goes backwards (it cannot with Instant, but be safe) gives 0.
        assert_eq!(c.advance(t0), 0);
        c.reset();
        assert_eq!(c.advance(t0 + Duration::from_secs(9)), 0);
    }

    #[test]
    fn intervals() {
        assert_eq!(interval_ms(30), 33);
        assert_eq!(interval_ms(DEFAULT_TICK_HZ), 33);
        assert_eq!(interval_ms(1), 1000);
        assert_eq!(interval_ms(0), 1000);
        assert_eq!(interval_ms(60), 16);
        assert_eq!(interval_ms(5000), 1);
    }

    #[test]
    fn unix_ms_and_seed() {
        assert_eq!(unix_ms(UNIX_EPOCH), 0);
        assert_eq!(unix_ms(UNIX_EPOCH + Duration::from_millis(1234)), 1234);
        assert_eq!(unix_ms(UNIX_EPOCH - Duration::from_secs(1)), 0);
        let t = UNIX_EPOCH + Duration::from_secs(1_765_000_000);
        assert_ne!(seed(t, 1), seed(t, 2));
        assert_ne!(seed(t, 1), seed(t + Duration::from_nanos(1), 1));
        assert_eq!(seed(t, 7), seed(t, 7));
    }
}
