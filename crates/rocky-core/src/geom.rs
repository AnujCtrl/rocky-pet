//! Plain geometry in virtual-desktop **physical** pixels (y grows downwards).
//!
//! FROZEN in Phase 0: shared by every worker.
//!
//! Conventions:
//! * [`IRect`] is half-open like a Win32 `RECT`: it covers `left..right` x `top..bottom`,
//!   so `right`/`bottom` are one past the last pixel and `width = right - left`.
//! * A [`Monitor`] is what `EnumDisplayMonitors` + `GetMonitorInfoW` + `GetDpiForMonitor`
//!   report: `bounds` = `rcMonitor`, `work` = `rcWork` (minus the taskbar), `dpi` = effective DPI.
//! * Rocky stands on `work.bottom` of the monitor he is on (see [`Monitor::floor_y`]).

use std::ops::{Add, AddAssign, Div, Mul, MulAssign, Neg, Sub, SubAssign};

use serde::{Deserialize, Serialize};

/// Windows' reference DPI (100 % scaling).
pub const BASE_DPI: u32 = 96;
/// Largest integer sprite scale (also the upper bound of `Settings::scale_override`).
pub const MAX_SPRITE_SCALE: u32 = 8;

/// Integer nearest-neighbour scale for Rocky's 1x pixel art on a monitor with `dpi`.
///
/// `max(1, round(2 * dpi / 96))`: 2x at 100 %, 3x at 125 % and 150 %, 4x at 200 %.
/// `scale_override` (from settings) wins when set, clamped to `1..=MAX_SPRITE_SCALE`.
/// Core and shell must both use this so Rocky's size never disagrees between them.
pub fn sprite_scale(dpi: u32, scale_override: Option<u32>) -> u32 {
    match scale_override {
        Some(s) => s.clamp(1, MAX_SPRITE_SCALE),
        None => ((2 * dpi + BASE_DPI / 2) / BASE_DPI).clamp(1, MAX_SPRITE_SCALE),
    }
}

// --------------------------------------------------------------------------------------
// Vec2
// --------------------------------------------------------------------------------------

/// A point or vector with `f32` components (physics positions, velocities, cursor).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Vec2 {
    pub x: f32,
    pub y: f32,
}

impl Vec2 {
    pub const ZERO: Self = Self::new(0.0, 0.0);

    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    pub fn dot(self, other: Self) -> f32 {
        self.x * other.x + self.y * other.y
    }

    pub fn length_sq(self) -> f32 {
        self.dot(self)
    }

    pub fn length(self) -> f32 {
        self.length_sq().sqrt()
    }

    pub fn distance(self, other: Self) -> f32 {
        (self - other).length()
    }

    /// Unit vector in the same direction; the zero vector stays zero.
    pub fn normalized(self) -> Self {
        let len = self.length();
        if len > f32::EPSILON {
            self / len
        } else {
            Self::ZERO
        }
    }

    /// The same direction, at most `max` long.
    pub fn clamp_length(self, max: f32) -> Self {
        let len = self.length();
        if len > max && len > f32::EPSILON {
            self * (max / len)
        } else {
            self
        }
    }

    /// Linear interpolation: `t = 0` gives `self`, `t = 1` gives `to`.
    pub fn lerp(self, to: Self, t: f32) -> Self {
        self + (to - self) * t
    }

    /// Round each component to the nearest pixel (halves away from zero).
    pub fn round(self) -> IVec2 {
        IVec2::new(self.x.round() as i32, self.y.round() as i32)
    }

    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }
}

impl Add for Vec2 {
    type Output = Self;
    fn add(self, o: Self) -> Self {
        Self::new(self.x + o.x, self.y + o.y)
    }
}

impl Sub for Vec2 {
    type Output = Self;
    fn sub(self, o: Self) -> Self {
        Self::new(self.x - o.x, self.y - o.y)
    }
}

impl Mul<f32> for Vec2 {
    type Output = Self;
    fn mul(self, k: f32) -> Self {
        Self::new(self.x * k, self.y * k)
    }
}

impl Div<f32> for Vec2 {
    type Output = Self;
    fn div(self, k: f32) -> Self {
        Self::new(self.x / k, self.y / k)
    }
}

impl Neg for Vec2 {
    type Output = Self;
    fn neg(self) -> Self {
        Self::new(-self.x, -self.y)
    }
}

impl AddAssign for Vec2 {
    fn add_assign(&mut self, o: Self) {
        *self = *self + o;
    }
}

impl SubAssign for Vec2 {
    fn sub_assign(&mut self, o: Self) {
        *self = *self - o;
    }
}

impl MulAssign<f32> for Vec2 {
    fn mul_assign(&mut self, k: f32) {
        *self = *self * k;
    }
}

impl From<IVec2> for Vec2 {
    fn from(p: IVec2) -> Self {
        Self::new(p.x as f32, p.y as f32)
    }
}

// --------------------------------------------------------------------------------------
// IVec2
// --------------------------------------------------------------------------------------

/// An integer pixel position or size.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct IVec2 {
    pub x: i32,
    pub y: i32,
}

impl IVec2 {
    pub const ZERO: Self = Self::new(0, 0);

    pub const fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }

    pub fn as_vec2(self) -> Vec2 {
        Vec2::from(self)
    }

    /// Squared Euclidean distance (exact, no overflow for screen coordinates).
    pub fn distance_sq(self, other: Self) -> i64 {
        let dx = i64::from(self.x) - i64::from(other.x);
        let dy = i64::from(self.y) - i64::from(other.y);
        dx * dx + dy * dy
    }
}

impl Add for IVec2 {
    type Output = Self;
    fn add(self, o: Self) -> Self {
        Self::new(self.x + o.x, self.y + o.y)
    }
}

impl Sub for IVec2 {
    type Output = Self;
    fn sub(self, o: Self) -> Self {
        Self::new(self.x - o.x, self.y - o.y)
    }
}

impl Mul<i32> for IVec2 {
    type Output = Self;
    fn mul(self, k: i32) -> Self {
        Self::new(self.x * k, self.y * k)
    }
}

impl Neg for IVec2 {
    type Output = Self;
    fn neg(self) -> Self {
        Self::new(-self.x, -self.y)
    }
}

impl AddAssign for IVec2 {
    fn add_assign(&mut self, o: Self) {
        *self = *self + o;
    }
}

impl SubAssign for IVec2 {
    fn sub_assign(&mut self, o: Self) {
        *self = *self - o;
    }
}

// --------------------------------------------------------------------------------------
// IRect
// --------------------------------------------------------------------------------------

/// Half-open integer rectangle `left..right` x `top..bottom` (Win32 `RECT` convention).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct IRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl IRect {
    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    pub const fn from_xywh(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self::new(x, y, x + w, y + h)
    }

    pub const fn from_pos_size(pos: IVec2, size: IVec2) -> Self {
        Self::from_xywh(pos.x, pos.y, size.x, size.y)
    }

    pub const fn width(&self) -> i32 {
        self.right - self.left
    }

    pub const fn height(&self) -> i32 {
        self.bottom - self.top
    }

    pub const fn size(&self) -> IVec2 {
        IVec2::new(self.width(), self.height())
    }

    pub const fn top_left(&self) -> IVec2 {
        IVec2::new(self.left, self.top)
    }

    /// Exact centre (may be a half pixel).
    pub fn center(&self) -> Vec2 {
        Vec2::new(
            (self.left as f32 + self.right as f32) * 0.5,
            (self.top as f32 + self.bottom as f32) * 0.5,
        )
    }

    /// Bottom-centre pixel position: `(left + width / 2, bottom)`.
    pub const fn bottom_center(&self) -> IVec2 {
        IVec2::new(self.left + self.width() / 2, self.bottom)
    }

    /// True when the rectangle covers no pixels.
    pub const fn is_empty(&self) -> bool {
        self.right <= self.left || self.bottom <= self.top
    }

    pub fn area(&self) -> i64 {
        if self.is_empty() {
            0
        } else {
            i64::from(self.width()) * i64::from(self.height())
        }
    }

    /// Pixel `p` lies inside (half-open: `right`/`bottom` are outside).
    pub const fn contains(&self, p: IVec2) -> bool {
        p.x >= self.left && p.x < self.right && p.y >= self.top && p.y < self.bottom
    }

    /// Continuous point `p` lies inside (`left <= x < right`, `top <= y < bottom`).
    pub fn contains_point(&self, p: Vec2) -> bool {
        p.x >= self.left as f32
            && p.x < self.right as f32
            && p.y >= self.top as f32
            && p.y < self.bottom as f32
    }

    /// `other` lies entirely inside `self` (an empty `other` is always contained).
    pub const fn contains_rect(&self, other: &IRect) -> bool {
        other.is_empty()
            || (other.left >= self.left
                && other.right <= self.right
                && other.top >= self.top
                && other.bottom <= self.bottom)
    }

    pub const fn intersects(&self, other: &IRect) -> bool {
        !self.is_empty()
            && !other.is_empty()
            && self.left < other.right
            && other.left < self.right
            && self.top < other.bottom
            && other.top < self.bottom
    }

    pub fn intersection(&self, other: &IRect) -> Option<IRect> {
        let r = IRect::new(
            self.left.max(other.left),
            self.top.max(other.top),
            self.right.min(other.right),
            self.bottom.min(other.bottom),
        );
        (!r.is_empty()).then_some(r)
    }

    /// Smallest rectangle covering both; an empty side is ignored.
    pub fn union(&self, other: &IRect) -> IRect {
        if self.is_empty() {
            return *other;
        }
        if other.is_empty() {
            return *self;
        }
        IRect::new(
            self.left.min(other.left),
            self.top.min(other.top),
            self.right.max(other.right),
            self.bottom.max(other.bottom),
        )
    }

    pub const fn offset(&self, d: IVec2) -> IRect {
        IRect::new(
            self.left + d.x,
            self.top + d.y,
            self.right + d.x,
            self.bottom + d.y,
        )
    }

    /// Grow by `dx` on the left and right and `dy` on the top and bottom (negative shrinks).
    pub const fn inflate(&self, dx: i32, dy: i32) -> IRect {
        IRect::new(
            self.left - dx,
            self.top - dy,
            self.right + dx,
            self.bottom + dy,
        )
    }

    /// The nearest pixel inside the rectangle (`left..=right-1`, `top..=bottom-1`).
    /// An empty rectangle returns its top-left.
    pub fn clamp_point(&self, p: IVec2) -> IVec2 {
        if self.is_empty() {
            return self.top_left();
        }
        IVec2::new(
            p.x.clamp(self.left, self.right - 1),
            p.y.clamp(self.top, self.bottom - 1),
        )
    }

    /// Move (not resize) `self` the least distance needed to lie inside `bounds`.
    /// If `self` is bigger than `bounds` on an axis, it is aligned to `bounds`' left/top edge.
    pub fn clamp_inside(&self, bounds: &IRect) -> IRect {
        let dx = if self.width() >= bounds.width() || self.left < bounds.left {
            bounds.left - self.left
        } else if self.right > bounds.right {
            bounds.right - self.right
        } else {
            0
        };
        let dy = if self.height() >= bounds.height() || self.top < bounds.top {
            bounds.top - self.top
        } else if self.bottom > bounds.bottom {
            bounds.bottom - self.bottom
        } else {
            0
        };
        self.offset(IVec2::new(dx, dy))
    }

    /// Squared distance from `p` to the nearest pixel of the rectangle (0 when inside).
    pub fn distance_sq_to(&self, p: IVec2) -> i64 {
        p.distance_sq(self.clamp_point(p))
    }
}

// --------------------------------------------------------------------------------------
// Monitor
// --------------------------------------------------------------------------------------

/// One display, in virtual-desktop physical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Monitor {
    /// The whole monitor (`MONITORINFO::rcMonitor`).
    pub bounds: IRect,
    /// The work area: the monitor minus the taskbar and app bars (`rcWork`).
    pub work: IRect,
    /// Effective DPI (`GetDpiForMonitor(MDT_EFFECTIVE_DPI)`); 96 = 100 %.
    pub dpi: u32,
}

impl Monitor {
    pub const fn new(bounds: IRect, work: IRect, dpi: u32) -> Self {
        Self { bounds, work, dpi }
    }

    /// A monitor whose work area is `bounds` minus a bottom taskbar `taskbar_h` px tall.
    /// Handy in tests: `Monitor::with_bottom_taskbar(IRect::from_xywh(0, 0, 1920, 1080), 48, 96)`.
    pub const fn with_bottom_taskbar(bounds: IRect, taskbar_h: i32, dpi: u32) -> Self {
        let work = IRect::new(
            bounds.left,
            bounds.top,
            bounds.right,
            bounds.bottom - taskbar_h,
        );
        Self::new(bounds, work, dpi)
    }

    /// The y of the floor Rocky walks on: the bottom of the work area, i.e. the top of a
    /// bottom taskbar (or the screen bottom when the taskbar is elsewhere or auto-hidden).
    pub const fn floor_y(&self) -> i32 {
        self.work.bottom
    }

    /// DPI scaling factor relative to 96 DPI (1.0, 1.25, 1.5, 2.0, ...).
    pub fn scale_factor(&self) -> f32 {
        self.dpi as f32 / BASE_DPI as f32
    }

    /// Rocky's integer sprite scale on this monitor; see [`sprite_scale`].
    pub fn sprite_scale(&self, scale_override: Option<u32>) -> u32 {
        sprite_scale(self.dpi, scale_override)
    }
}

/// Index of the monitor whose `bounds` contain `p`.
pub fn monitor_index_at(monitors: &[Monitor], p: IVec2) -> Option<usize> {
    monitors.iter().position(|m| m.bounds.contains(p))
}

/// Index of the monitor containing `p`, else the one whose `bounds` are nearest to it
/// (the `MonitorFromPoint(MONITOR_DEFAULTTONEAREST)` rule). `None` only when empty.
pub fn nearest_monitor_index(monitors: &[Monitor], p: IVec2) -> Option<usize> {
    monitor_index_at(monitors, p).or_else(|| {
        monitors
            .iter()
            .enumerate()
            .min_by_key(|(_, m)| m.bounds.distance_sq_to(p))
            .map(|(i, _)| i)
    })
}

/// The bounding box of every monitor (the virtual desktop); empty when there are none.
pub fn virtual_bounds(monitors: &[Monitor]) -> IRect {
    monitors
        .iter()
        .fold(IRect::default(), |acc, m| acc.union(&m.bounds))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn two_monitors() -> Vec<Monitor> {
        vec![
            Monitor::with_bottom_taskbar(IRect::from_xywh(0, 0, 1920, 1080), 48, 96),
            Monitor::with_bottom_taskbar(IRect::from_xywh(1920, -200, 2560, 1440), 60, 144),
        ]
    }

    #[test]
    fn sprite_scale_follows_dpi_and_override() {
        assert_eq!(sprite_scale(96, None), 2);
        assert_eq!(sprite_scale(120, None), 3); // 125 %: 2.5 rounds up
        assert_eq!(sprite_scale(144, None), 3);
        assert_eq!(sprite_scale(192, None), 4);
        assert_eq!(sprite_scale(24, None), 1);
        assert_eq!(sprite_scale(10_000, None), MAX_SPRITE_SCALE);
        assert_eq!(sprite_scale(96, Some(5)), 5);
        assert_eq!(sprite_scale(96, Some(0)), 1);
        assert_eq!(sprite_scale(96, Some(99)), MAX_SPRITE_SCALE);
    }

    #[test]
    fn vec2_math() {
        let v = Vec2::new(3.0, 4.0);
        assert_eq!(v.length(), 5.0);
        assert_eq!(v.normalized(), Vec2::new(0.6, 0.8));
        assert_eq!(Vec2::ZERO.normalized(), Vec2::ZERO);
        assert_eq!(v.clamp_length(2.5), Vec2::new(1.5, 2.0));
        assert_eq!(v.clamp_length(10.0), v);
        assert_eq!(Vec2::ZERO.lerp(v, 0.5), Vec2::new(1.5, 2.0));
        assert_eq!((v - Vec2::new(1.0, 1.0)) * 2.0, Vec2::new(4.0, 6.0));
        assert_eq!(-v, Vec2::new(-3.0, -4.0));
        assert_eq!(Vec2::new(1.5, -1.5).round(), IVec2::new(2, -2));
        assert_eq!(Vec2::from(IVec2::new(7, -3)), Vec2::new(7.0, -3.0));
        assert!(!Vec2::new(f32::NAN, 0.0).is_finite());
    }

    #[test]
    fn irect_is_half_open() {
        let r = IRect::from_xywh(10, 20, 30, 40);
        assert_eq!((r.right, r.bottom, r.width(), r.height()), (40, 60, 30, 40));
        assert!(r.contains(IVec2::new(10, 20)));
        assert!(r.contains(IVec2::new(39, 59)));
        assert!(!r.contains(IVec2::new(40, 59)));
        assert!(!r.contains(IVec2::new(39, 60)));
        assert!(r.contains_point(Vec2::new(39.9, 59.9)));
        assert!(!r.contains_point(Vec2::new(40.0, 30.0)));
        assert_eq!(r.bottom_center(), IVec2::new(25, 60));
        assert_eq!(r.center(), Vec2::new(25.0, 40.0));
        assert_eq!(r.area(), 1200);
        assert!(IRect::new(5, 5, 5, 9).is_empty());
    }

    #[test]
    fn irect_set_operations() {
        let a = IRect::new(0, 0, 10, 10);
        let b = IRect::new(5, 5, 15, 15);
        let c = IRect::new(10, 0, 20, 10); // touches `a` only along an edge
        assert!(a.intersects(&b));
        assert!(!a.intersects(&c));
        assert_eq!(a.intersection(&b), Some(IRect::new(5, 5, 10, 10)));
        assert_eq!(a.intersection(&c), None);
        assert_eq!(a.union(&b), IRect::new(0, 0, 15, 15));
        assert_eq!(IRect::default().union(&b), b);
        assert!(a.contains_rect(&IRect::new(2, 2, 10, 10)));
        assert!(!a.contains_rect(&b));
        assert_eq!(a.offset(IVec2::new(3, -2)), IRect::new(3, -2, 13, 8));
        assert_eq!(a.inflate(2, 1), IRect::new(-2, -1, 12, 11));
    }

    #[test]
    fn irect_clamping() {
        let bounds = IRect::new(0, 0, 100, 50);
        assert_eq!(bounds.clamp_point(IVec2::new(-5, 70)), IVec2::new(0, 49));
        assert_eq!(bounds.distance_sq_to(IVec2::new(103, 54)), 4 * 4 + 5 * 5);
        assert_eq!(bounds.distance_sq_to(IVec2::new(50, 25)), 0);
        let panel = IRect::from_xywh(90, -10, 20, 20);
        assert_eq!(panel.clamp_inside(&bounds), IRect::from_xywh(80, 0, 20, 20));
        let inside = IRect::from_xywh(10, 10, 5, 5);
        assert_eq!(inside.clamp_inside(&bounds), inside);
        let huge = IRect::from_xywh(-30, 5, 300, 10);
        assert_eq!(huge.clamp_inside(&bounds).left, 0);
    }

    #[test]
    fn monitor_lookup_and_floor() {
        let ms = two_monitors();
        assert_eq!(ms[0].floor_y(), 1032);
        assert_eq!(ms[1].floor_y(), 1180);
        assert_eq!(ms[1].scale_factor(), 1.5);
        assert_eq!(ms[1].sprite_scale(None), 3);
        assert_eq!(monitor_index_at(&ms, IVec2::new(100, 100)), Some(0));
        assert_eq!(monitor_index_at(&ms, IVec2::new(2000, -100)), Some(1));
        assert_eq!(monitor_index_at(&ms, IVec2::new(100, -100)), None);
        // In the dead zone above monitor 0, monitor 0 is nearer (100 px vs 1820 px).
        assert_eq!(nearest_monitor_index(&ms, IVec2::new(100, -100)), Some(0));
        assert_eq!(nearest_monitor_index(&ms, IVec2::new(5000, 0)), Some(1));
        assert_eq!(nearest_monitor_index(&[], IVec2::ZERO), None);
        assert_eq!(virtual_bounds(&ms), IRect::new(0, -200, 4480, 1240));
        assert!(virtual_bounds(&[]).is_empty());
    }
}
