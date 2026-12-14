//! The panel's close badge: a small pixel-art "x" disc the shell adds at the panel's
//! top-right corner (half outside it, so it never covers W3's panel content), plus the
//! window layout that makes room for it. Platform-neutral and unit-tested.

use rocky_core::{Canvas, IRect, IVec2};

/// Badge size at 1x.
const BADGE_1X: i32 = 9;

/// 9x9 badge mask: `#` disc, `x` the cross, `.` transparent.
const BADGE: [&str; 9] = [
    "..#####..",
    ".#######.",
    "##x###x##",
    "###x#x###",
    "####x####",
    "###x#x###",
    "##x###x##",
    ".#######.",
    "..#####..",
];

/// Disc colour (Rocky's dark carapace brown) and cross colour, straight BGRA.
const DISC: [u8; 4] = [0x2c, 0x34, 0x46, 0xf0];
const DISC_HOT: [u8; 4] = [0x2a, 0x3c, 0xa8, 0xff];
const CROSS: [u8; 4] = [0xf2, 0xf6, 0xfa, 0xff];

fn premultiply([b, g, r, a]: [u8; 4]) -> [u8; 4] {
    let m = |c: u8| ((u16::from(c) * u16::from(a) + 127) / 255) as u8;
    [m(b), m(g), m(r), a]
}

/// Where everything goes inside the panel window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PanelChrome {
    /// The whole window, in window-local pixels (origin 0,0).
    pub window: IVec2,
    /// Where the panel canvas is drawn inside the window.
    pub panel_offset: IVec2,
    /// The close badge, window-local.
    pub badge: IRect,
}

impl PanelChrome {
    /// Layout for a panel canvas of `panel` px at integer `scale`.
    pub fn new(panel: IVec2, scale: u32) -> Self {
        let size = BADGE_1X * scale.max(1) as i32;
        let half = size / 2;
        Self {
            window: IVec2::new(panel.x + half, panel.y + half),
            panel_offset: IVec2::new(0, half),
            badge: IRect::from_xywh(panel.x - half, 0, size, size),
        }
    }

    /// Window rectangle on screen for a panel W3 placed at `panel_rect`, kept in `work`.
    pub fn screen_rect(&self, panel_rect: IRect, work: IRect) -> IRect {
        IRect::from_pos_size(panel_rect.top_left() - self.panel_offset, self.window)
            .clamp_inside(&work)
    }

    /// Window-local point -> panel-canvas-local point.
    pub fn panel_point(&self, p: IVec2) -> IVec2 {
        p - self.panel_offset
    }

    /// Is window-local `p` on the badge (inside its disc)?
    pub fn hits_badge(&self, p: IVec2) -> bool {
        if !self.badge.contains(p) {
            return false;
        }
        let scale = (self.badge.width() / BADGE_1X).max(1);
        let (x, y) = (
            ((p.x - self.badge.left) / scale) as usize,
            ((p.y - self.badge.top) / scale) as usize,
        );
        BADGE
            .get(y)
            .and_then(|row| row.as_bytes().get(x))
            .is_some_and(|&c| c != b'.')
    }

    /// Compose the window image: the panel canvas plus the badge (`hot` = hovered).
    pub fn compose(&self, panel: &Canvas, hot: bool, out: &mut Canvas) {
        out.reset(self.window.x.max(0) as u32, self.window.y.max(0) as u32);
        let (ox, oy) = (self.panel_offset.x as usize, self.panel_offset.y as usize);
        let row = panel.w as usize * 4;
        for y in 0..panel.h as usize {
            if oy + y >= out.h as usize || ox + panel.w as usize > out.w as usize {
                break;
            }
            let src = &panel.px[y * row..][..row];
            let start = ((oy + y) * out.w as usize + ox) * 4;
            out.px[start..start + row].copy_from_slice(src);
        }
        let scale = (self.badge.width() / BADGE_1X).max(1);
        let disc = premultiply(if hot { DISC_HOT } else { DISC });
        let cross = premultiply(CROSS);
        for (by, line) in BADGE.iter().enumerate() {
            for (bx, c) in line.bytes().enumerate() {
                let px = match c {
                    b'#' => disc,
                    b'x' => cross,
                    _ => continue,
                };
                for dy in 0..scale {
                    for dx in 0..scale {
                        out.put(
                            self.badge.left + bx as i32 * scale + dx,
                            self.badge.top + by as i32 * scale + dy,
                            px,
                        );
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_makes_room_above_and_right() {
        let c = PanelChrome::new(IVec2::new(200, 100), 2);
        assert_eq!(c.window, IVec2::new(209, 109));
        assert_eq!(c.panel_offset, IVec2::new(0, 9));
        assert_eq!(c.badge, IRect::from_xywh(191, 0, 18, 18));
        assert_eq!(c.panel_point(IVec2::new(10, 20)), IVec2::new(10, 11));
    }

    #[test]
    fn badge_hit_test_follows_the_disc() {
        let c = PanelChrome::new(IVec2::new(200, 100), 2);
        let centre = IVec2::new(c.badge.left + 9, c.badge.top + 9);
        assert!(c.hits_badge(centre));
        assert!(
            !c.hits_badge(IVec2::new(c.badge.left, c.badge.top)),
            "corner"
        );
        assert!(!c.hits_badge(IVec2::new(5, 50)), "panel body");
        assert!(!c.hits_badge(IVec2::new(-1, -1)));
    }

    #[test]
    fn screen_rect_keeps_the_window_in_the_work_area() {
        let c = PanelChrome::new(IVec2::new(200, 100), 2);
        let work = IRect::from_xywh(0, 0, 1920, 1032);
        let r = c.screen_rect(IRect::from_xywh(500, 400, 200, 100), work);
        assert_eq!(r, IRect::from_xywh(500, 391, 209, 109));
        // Panel flush against the top-right corner: the window is pushed back inside.
        let r = c.screen_rect(IRect::from_xywh(1720, 0, 200, 100), work);
        assert_eq!(r, IRect::from_xywh(1711, 0, 209, 109));
    }

    #[test]
    fn compose_copies_the_panel_and_draws_the_badge() {
        let mut panel = Canvas::new(40, 20);
        panel.put(0, 0, [1, 2, 3, 255]);
        panel.put(39, 19, [4, 5, 6, 255]);
        let c = PanelChrome::new(panel.size(), 1);
        let mut out = Canvas::default();
        c.compose(&panel, false, &mut out);
        assert_eq!((out.w, out.h), (44, 24));
        assert_eq!(out.pixel(0, 4), [1, 2, 3, 255]);
        assert_eq!(out.pixel(39, 23), [4, 5, 6, 255]);
        assert_eq!(out.alpha(43, 23), 0, "outside both is transparent");
        let centre = (c.badge.left + 4, c.badge.top + 4);
        assert_eq!(out.pixel(centre.0, centre.1), premultiply(CROSS));
        assert_eq!(out.alpha(c.badge.left + 4, c.badge.top), DISC[3]);
        assert_eq!(out.alpha(c.badge.left, c.badge.top), 0);
        let mut hot = Canvas::default();
        c.compose(&panel, true, &mut hot);
        assert_ne!(hot, out);
    }

    #[test]
    fn premultiply_rounds() {
        assert_eq!(premultiply([255, 128, 0, 255]), [255, 128, 0, 255]);
        assert_eq!(premultiply([255, 255, 255, 0]), [0, 0, 0, 0]);
        assert_eq!(premultiply([200, 100, 50, 128]), [100, 50, 25, 128]);
    }
}
