//! Where Rocky's ship *Blip-A* goes on screen (platform-neutral).
//!
//! On open the hull floats just above the taskbar with a walking lane under it, so Rocky
//! can scuttle along the taskbar without covering the action bar. It sits centred over
//! Rocky (or mid-screen while he is hidden), keeps enough room above its roof for him to
//! stand on it (the core's `roof_for` rule), and stays inside the work area. A dragged
//! hull is clamped into the work area of the monitor under the cursor.
//!
//! Everything here is about the whole window. The roof he stands on is the bronze deck
//! [`ROOF_Y_1X`] below its top edge (`ShipView::roof_rect_local`).

use rocky_core::body::physics::HEAD_ROOM_1X;
use rocky_core::gfx::ship::ROOF_Y_1X;
use rocky_core::{IRect, IVec2, Monitor};

/// Rocky's walking lane under the hull, 1x px: his height above his feet plus a little air.
pub const LANE_1X: i32 = HEAD_ROOM_1X as i32 + 8;

/// Room kept above the roof for Rocky's head, 1x px (`roof_for` needs `HEAD_ROOM_1X`).
pub const ROOF_HEAD_ROOM_1X: i32 = HEAD_ROOM_1X as i32 + 2;

/// The ship window's screen rectangle when it opens on `mon` at sprite `scale`.
///
/// * Horizontally centred on `near_x` (Rocky's feet), or on the work area while he is
///   hidden (`None`).
/// * Its bottom [`LANE_1X`] above the work area's floor (the taskbar), but never so high
///   that the roof loses Rocky's head room below the monitor's top.
/// * Always inside `mon.work` (aligned to its top-left when the hull is bigger).
pub fn open_rect(size: IVec2, near_x: Option<i32>, mon: &Monitor, scale: u32) -> IRect {
    let work = mon.work;
    let s = scale.max(1) as i32;
    let x = near_x.unwrap_or(work.left + work.width() / 2);
    let desired_top = work.bottom - LANE_1X * s - size.y;
    let highest_top = (mon.bounds.top + (ROOF_HEAD_ROOM_1X - ROOF_Y_1X) * s).max(work.top);
    let top = desired_top.max(highest_top);
    IRect::from_pos_size(IVec2::new(x - size.x / 2, top), size).clamp_inside(&work)
}

/// The hull dragged so its top-left lands at `top_left`, kept inside `work`.
pub fn dragged_rect(top_left: IVec2, size: IVec2, work: IRect) -> IRect {
    IRect::from_pos_size(top_left, size).clamp_inside(&work)
}

/// Where a hull last at `rect` re-opens: the same spot moved back inside `work` (the
/// monitor layout or the work area may have changed while it was tucked away).
pub fn reopen_rect(rect: IRect, work: IRect) -> IRect {
    rect.clamp_inside(&work)
}

#[cfg(test)]
mod tests {
    use rocky_core::gfx::ShipView;
    use rocky_core::gfx::ship::{SHIP_H_1X, SHIP_W_1X};

    use super::*;

    const FHD: Monitor = Monitor::with_bottom_taskbar(IRect::from_xywh(0, 0, 1920, 1080), 48, 96);

    fn hull(scale: u32) -> IVec2 {
        IVec2::new(SHIP_W_1X * scale as i32, SHIP_H_1X * scale as i32)
    }

    /// The core's `roof_for` head-room and above-the-floor rules, for the deck of window `r`.
    fn roof_usable(r: IRect, mon: &Monitor, scale: u32) -> bool {
        let s = scale as f32;
        let roof = (r.top + ShipView::new(scale).roof_rect_local().top) as f32;
        roof - HEAD_ROOM_1X * s >= mon.bounds.top as f32 && roof <= mon.floor_y() as f32 - 12.0 * s
    }

    #[test]
    fn opens_above_the_taskbar_centred_on_rocky_with_a_lane_under_it() {
        let r = open_rect(hull(2), Some(900), &FHD, 2);
        assert_eq!(r.size(), hull(2));
        assert_eq!(r.left + r.width() / 2, 900, "centred on Rocky");
        assert_eq!(
            r.bottom,
            FHD.work.bottom - LANE_1X * 2,
            "lane above the taskbar"
        );
        assert!(FHD.work.contains_rect(&r));
        assert!(roof_usable(r, &FHD, 2));
        // Rocky (88 px tall at 2x) fits under the hull.
        assert!(FHD.work.bottom - r.bottom > HEAD_ROOM_1X as i32 * 2);
    }

    #[test]
    fn hidden_rocky_opens_it_mid_screen() {
        let r = open_rect(hull(2), None, &FHD, 2);
        assert_eq!(r.left + r.width() / 2, 960);
    }

    #[test]
    fn stays_inside_the_work_area_near_the_edges() {
        let left = open_rect(hull(2), Some(10), &FHD, 2);
        assert_eq!(left.left, 0);
        let right = open_rect(hull(2), Some(1915), &FHD, 2);
        assert_eq!(right.right, 1920);
        // A monitor to the left of the primary, with a taskbar at its top.
        let side = Monitor::new(
            IRect::from_xywh(-1280, 0, 1280, 1024),
            IRect::new(-1280, 40, 0, 1024),
            96,
        );
        let r = open_rect(hull(2), Some(-5), &side, 2);
        assert!(side.work.contains_rect(&r), "{r:?}");
        assert_eq!(r.right, 0);
    }

    #[test]
    fn short_screens_trade_the_lane_for_roof_head_room() {
        // 1280x720 with a 40 px taskbar still has room for everything.
        let laptop = Monitor::with_bottom_taskbar(IRect::from_xywh(0, 0, 1280, 720), 40, 96);
        let r = open_rect(hull(2), Some(640), &laptop, 2);
        assert_eq!(r.bottom, laptop.work.bottom - LANE_1X * 2);
        assert!(roof_usable(r, &laptop, 2), "{r:?}");
        // 1024x600: the full lane would push the roof too close to the top.
        let netbook = Monitor::with_bottom_taskbar(IRect::from_xywh(0, 0, 1024, 600), 40, 96);
        let r = open_rect(hull(2), Some(512), &netbook, 2);
        assert!(netbook.work.contains_rect(&r));
        assert!(roof_usable(r, &netbook, 2), "{r:?}");
        assert_eq!(r.top + ROOF_Y_1X * 2, ROOF_HEAD_ROOM_1X * 2);
        assert!(r.bottom < netbook.work.bottom, "still above the taskbar");
    }

    #[test]
    fn a_hull_bigger_than_the_screen_aligns_to_the_work_area() {
        let tiny = Monitor::with_bottom_taskbar(IRect::from_xywh(0, 0, 640, 480), 0, 96);
        let r = open_rect(hull(1), Some(320), &tiny, 1);
        assert!(tiny.work.contains_rect(&r), "{r:?}");
        let huge = open_rect(hull(2), Some(320), &tiny, 2);
        assert_eq!(huge.size(), hull(2));
        assert_eq!(
            huge.top_left(),
            IVec2::ZERO,
            "top-left aligned when too big"
        );
    }

    #[test]
    fn high_dpi_scales_the_lane() {
        let uhd = Monitor::with_bottom_taskbar(IRect::from_xywh(0, 0, 3840, 2160), 96, 192);
        let r = open_rect(hull(4), Some(1920), &uhd, 4);
        assert_eq!(r.bottom, uhd.work.bottom - LANE_1X * 4);
        assert!(roof_usable(r, &uhd, 4));
    }

    #[test]
    fn dragging_and_reopening_keep_the_hull_on_screen() {
        let size = hull(2);
        let work = FHD.work;
        let free = dragged_rect(IVec2::new(300, 200), size, work);
        assert_eq!(free.top_left(), IVec2::new(300, 200));
        let off = dragged_rect(IVec2::new(-400, 2000), size, work);
        assert!(work.contains_rect(&off));
        assert_eq!(off.left, 0);
        assert_eq!(off.bottom, work.bottom);
        // The monitor it was left on is gone: it comes back inside the remaining one.
        let lost = IRect::from_pos_size(IVec2::new(2500, 300), size);
        let back = reopen_rect(lost, work);
        assert!(work.contains_rect(&back));
        assert_eq!(back.top, 300, "only moved as far as needed");
    }
}
