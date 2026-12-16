//! Screen geometry rules the shell applies on top of rocky-core (platform-neutral).

use rocky_core::geom::nearest_monitor_index;
use rocky_core::{IRect, IVec2, Monitor};

/// A stand-in monitor when Windows reports none (headless session, broken driver):
/// 1920x1080 at 100 % with a 48 px bottom taskbar.
pub const FALLBACK_MONITOR: Monitor =
    Monitor::with_bottom_taskbar(IRect::from_xywh(0, 0, 1920, 1080), 48, 96);

/// The monitor under (or nearest to) `p`.
pub fn monitor_at(monitors: &[Monitor], p: IVec2) -> Monitor {
    nearest_monitor_index(monitors, p)
        .map(|i| monitors[i])
        .unwrap_or(FALLBACK_MONITOR)
}

/// Rocky's integer pixel scale at `p` (DPI of the monitor there, or the user's override).
pub fn scale_at(monitors: &[Monitor], p: IVec2, scale_override: Option<u32>) -> u32 {
    monitor_at(monitors, p).sprite_scale(scale_override)
}

/// The fullscreen heuristic: the foreground window's rect covers the whole monitor.
/// Borderless-fullscreen games and F11 browsers often overhang by a few pixels, so
/// "covers" means "contains", not "equals".
pub fn covers_monitor(window: IRect, monitor: IRect) -> bool {
    !monitor.is_empty() && window.contains_rect(&monitor)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn two() -> Vec<Monitor> {
        vec![
            Monitor::with_bottom_taskbar(IRect::from_xywh(0, 0, 1920, 1080), 48, 96),
            Monitor::with_bottom_taskbar(IRect::from_xywh(1920, 0, 2560, 1440), 60, 192),
        ]
    }

    #[test]
    fn monitor_and_scale_lookup() {
        let m = two();
        assert_eq!(monitor_at(&m, IVec2::new(10, 10)), m[0]);
        assert_eq!(monitor_at(&m, IVec2::new(2000, 10)), m[1]);
        assert_eq!(
            monitor_at(&m, IVec2::new(9000, 10)),
            m[1],
            "nearest when off-screen"
        );
        assert_eq!(monitor_at(&[], IVec2::ZERO), FALLBACK_MONITOR);
        assert_eq!(scale_at(&m, IVec2::new(10, 10), None), 2);
        assert_eq!(scale_at(&m, IVec2::new(2000, 10), None), 4);
        assert_eq!(scale_at(&m, IVec2::new(2000, 10), Some(3)), 3);
        assert_eq!(scale_at(&[], IVec2::ZERO, None), 2);
    }

    #[test]
    fn fullscreen_cover_rule() {
        let mon = IRect::from_xywh(0, 0, 1920, 1080);
        assert!(covers_monitor(mon, mon));
        assert!(covers_monitor(IRect::new(-8, -8, 1928, 1088), mon));
        assert!(
            !covers_monitor(IRect::new(0, 0, 1920, 1032), mon),
            "maximised"
        );
        assert!(!covers_monitor(IRect::from_xywh(100, 100, 800, 600), mon));
        assert!(!covers_monitor(mon, IRect::default()));
    }
}
