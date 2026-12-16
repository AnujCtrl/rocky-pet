//! Xenonite ladder and zipline renderers. **Owned by W3.**
//!
//! Both are drawn at 1x in Rocky's pixel-art style (crisp dark outlines, faceted
//! highlights) and scaled by his integer scale. Xenonite is drawn as translucent teal
//! crystal with warm amber light: the ladder's rungs glow amber, the zipline's anchors are
//! faceted hexagonal crystals. While a prop is still being built (`progress < 1`) a small
//! sparkle marks the build front.
//!
//! Ladder rungs are spaced from the floor up, so they stay put while the ladder grows.
//! The zipline's window covers the whole span from the start (its size does not change
//! while it is built), only the cable grows.

use crate::geom::{IRect, IVec2};
use crate::gfx::raster::{Canvas, Mask, Rgba, for_line, premul};
use crate::io::Prop;

/// Crystal body: translucent teal.
pub const XENONITE: Rgba = [0x48, 0xDC, 0xCD, 0xC8];
/// Lit facet of the crystal.
pub const XENONITE_LIGHT: Rgba = [0xB4, 0xFF, 0xF2, 0xE6];
/// Shaded facet of the crystal.
pub const XENONITE_SHADE: Rgba = [0x20, 0x96, 0x90, 0xD2];
/// Crisp dark pixel outline.
pub const OUTLINE: Rgba = [0x0C, 0x2C, 0x34, 0xE6];
/// Glowing amber (ladder rungs, crystal veins).
pub const AMBER: Rgba = [0xFF, 0xBE, 0x46, 0xF0];
/// Hot centre of the amber glow.
pub const AMBER_HOT: Rgba = [0xFF, 0xEC, 0xAA, 0xFF];
/// Soft amber halo around the rungs.
pub const AMBER_HALO: Rgba = [0xFF, 0xB4, 0x3C, 0x46];

/// Ladder width in 1x units (rails, rungs, outline and halo).
pub const LADDER_W_1X: i32 = 2 * (RAIL_OFFSET_1X + 4);
/// The middle of each two-pixel rail is this far from the ladder's centre, 1x: right where
/// the claws of the climbing Rocky grip.
pub const RAIL_OFFSET_1X: i32 = 9;
/// Rung spacing in 1x units (16 px at 2x: one of Rocky's climbing steps).
pub const RUNG_SPACING_1X: i32 = 8;
/// Room above the rails for the build sparkle, 1x.
const LADDER_HEAD_1X: i32 = 4;
/// Room around the zipline for the anchor crystals and sparkle, 1x.
const ZIP_PAD_1X: i32 = 6;
/// Largest side of a prop canvas in physical px (an 8K screen), so garbage coordinates
/// cannot allocate gigabytes; anything beyond it is clipped.
pub const MAX_SIDE_PX: i64 = 8192;
/// Largest prop canvas area in physical px (4096 x 4096 = 64 MiB of BGRA).
pub const MAX_AREA_PX: i64 = 4096 * 4096;

const NEIGHBOURS_8: [(i32, i32); 8] = [
    (-1, -1),
    (0, -1),
    (1, -1),
    (-1, 0),
    (1, 0),
    (-1, 1),
    (0, 1),
    (1, 1),
];

/// [`MAX_SIDE_PX`] in 1x units at scale `s`.
fn max_1x(s: u32) -> i64 {
    MAX_SIDE_PX / i64::from(s.max(1))
}

/// Render `prop` at integer `scale`; returns the canvas and the screen rectangle to show it
/// at (same size as the canvas). Translucent, drawn in Rocky's pixel-art style.
pub fn render_prop(prop: &Prop, scale: u32) -> (Canvas, IRect) {
    let s = scale.max(1);
    match *prop {
        Prop::Ladder {
            x,
            bottom_y,
            top_y,
            progress,
        } => render_ladder(x, bottom_y, top_y, unit(progress), s),
        Prop::Zipline {
            from,
            to,
            sag,
            progress,
        } => {
            let sag = if sag.is_finite() { sag } else { 0.0 };
            render_zipline(from, to, sag, unit(progress), s)
        }
    }
}

/// `progress` clamped to `0..=1` (NaN = 0).
fn unit(p: f32) -> f32 {
    if p.is_nan() { 0.0 } else { p.clamp(0.0, 1.0) }
}

fn ceil_div(a: i64, b: i64) -> i64 {
    (a + b - 1).div_euclid(b)
}

/// The built rail length in 1x units for a ladder of `len` px at `progress`.
pub fn ladder_rail_h_1x(len: i64, progress: f32, scale: u32) -> i32 {
    let built = (len.max(0) as f64 * f64::from(progress)).round() as i64;
    ceil_div(built, i64::from(scale.max(1))).clamp(0, max_1x(scale) - i64::from(LADDER_HEAD_1X))
        as i32
}

fn render_ladder(x: i32, bottom_y: i32, top_y: i32, progress: f32, s: u32) -> (Canvas, IRect) {
    let si = s as i32;
    let len = i64::from(bottom_y) - i64::from(top_y);
    let rail_h = ladder_rail_h_1x(len, progress, s);
    let (w, h) = (LADDER_W_1X, rail_h + LADDER_HEAD_1X);
    let rails_top = h - rail_h;

    let mut rails = Mask::new(w as u32, h as u32);
    let mut rungs = Mask::new(w as u32, h as u32);
    let rail = |centre: i32| centre - 1..centre + 1;
    let (left_rail, right_rail) = (rail(w / 2 - RAIL_OFFSET_1X), rail(w / 2 + RAIL_OFFSET_1X));
    for y in rails_top..h {
        rails.fill_span(y, left_rail.start, left_rail.end);
        rails.fill_span(y, right_rail.start, right_rail.end);
    }
    let mut y = h - RUNG_SPACING_1X / 2;
    while y > rails_top {
        rungs.fill_span(y, left_rail.end, right_rail.start);
        y -= RUNG_SPACING_1X;
    }
    let mut solid = rails.clone();
    solid.union(&rungs);
    let grown = solid.dilate();
    let mut outline = grown.clone();
    outline.subtract(&solid);
    // A one-pixel amber halo just outside the rungs' outline.
    let mut halo = rungs.dilate().dilate();
    halo.subtract(&grown);

    let mut small = Canvas::new(w as u32, h as u32);
    halo.paint(&mut small, IVec2::ZERO, AMBER_HALO);
    outline.paint(&mut small, IVec2::ZERO, OUTLINE);
    for yy in rails_top..h {
        let from_floor = h - 1 - yy;
        for rail in [left_rail.clone(), right_rail.clone()] {
            for xx in rail.clone() {
                // Lit left column, shaded right column, plus a diagonal glint every few rows.
                let glint = (from_floor + xx) % 7 == 0;
                let vein = (from_floor + 3 * xx) % 23 == 0;
                let c = if vein {
                    AMBER
                } else if glint {
                    XENONITE_LIGHT
                } else if xx == rail.start {
                    XENONITE
                } else {
                    XENONITE_SHADE
                };
                small.blend_rgba(xx, yy, c, 255);
            }
        }
    }
    for yy in rails_top..h {
        for xx in 0..w {
            if rungs.get(xx, yy) {
                let c = if (xx - left_rail.end) % 3 == 1 {
                    AMBER_HOT
                } else {
                    AMBER
                };
                small.blend_rgba(xx, yy, c, 255);
            }
        }
    }
    if progress < 1.0 {
        sparkle(&mut small, IVec2::new(w / 2, (rails_top - 2).max(2)));
    }

    let canvas = small.scaled(s);
    let rect = IRect::from_xywh(x - (w * si) / 2, bottom_y - h * si, w * si, h * si);
    (canvas, rect)
}

/// A point on the zipline at `t`: straight from `from` to `to`, sagging `4 * sag * t * (1 - t)`.
pub fn zipline_point(from: IVec2, to: IVec2, sag: f32, t: f32) -> (f32, f32) {
    let (fx, fy) = (from.x as f32, from.y as f32);
    let (tx, ty) = (to.x as f32, to.y as f32);
    (
        fx + (tx - fx) * t,
        fy + (ty - fy) * t + 4.0 * sag * t * (1.0 - t),
    )
}

fn render_zipline(from: IVec2, to: IVec2, sag: f32, progress: f32, s: u32) -> (Canvas, IRect) {
    let si = s as i32;
    let sf = s as f32;
    let span = ((to.x - from.x) as f32).hypot((to.y - from.y) as f32) + 2.0 * sag.abs();
    let samples = ((span / sf).ceil() as usize).clamp(8, MAX_SIDE_PX as usize);
    let pts: Vec<(f32, f32)> = (0..=samples)
        .map(|i| zipline_point(from, to, sag, i as f32 / samples as f32))
        .collect();
    let (mut min_x, mut min_y) = (f32::MAX, f32::MAX);
    let (mut max_x, mut max_y) = (f32::MIN, f32::MIN);
    for &(px, py) in &pts {
        min_x = min_x.min(px);
        min_y = min_y.min(py);
        max_x = max_x.max(px);
        max_y = max_y.max(py);
    }
    let pad = ZIP_PAD_1X * si;
    let origin = IVec2::new(min_x.floor() as i32 - pad, min_y.floor() as i32 - pad);
    let w = (ceil_div((max_x - min_x).ceil() as i64, i64::from(s)) + 2 * i64::from(ZIP_PAD_1X) + 1)
        .clamp(1, max_1x(s)) as i32;
    let h = (ceil_div((max_y - min_y).ceil() as i64, i64::from(s)) + 2 * i64::from(ZIP_PAD_1X) + 1)
        .clamp(1, max_1x(s)) as i32;
    // Bound the area too: a huge diagonal is clipped at the bottom rather than allocating
    // hundreds of megabytes.
    let h = h.min((MAX_AREA_PX / (i64::from(w) * i64::from(s) * i64::from(s))).max(1) as i32);
    let to_1x = |(px, py): (f32, f32)| {
        IVec2::new(
            ((px - origin.x as f32) / sf).floor() as i32,
            ((py - origin.y as f32) / sf).floor() as i32,
        )
    };

    // The built part of the cable as a list of distinct in-canvas 1x pixels, so painting
    // costs O(cable length) rather than O(bounding box).
    let built = (progress * samples as f32).round() as usize;
    let mut prev = to_1x(pts[0]);
    let mut path = vec![prev];
    for &p in &pts[1..=built.min(samples)] {
        let q = to_1x(p);
        for_line(prev, q, |x, y| path.push(IVec2::new(x, y)));
        prev = q;
    }
    let inside = |x: i32, y: i32| x >= 0 && y >= 0 && x < w && y < h;
    let mut cable = Mask::new(w as u32, h as u32);
    path.retain(|p| {
        let fresh = inside(p.x, p.y) && !cable.get(p.x, p.y);
        if fresh {
            cable.set(p.x, p.y, true);
        }
        fresh
    });

    let mut small = Canvas::new(w as u32, h as u32);
    // A crisp 1 px dark outline around the cable, each pixel painted once.
    let mut ring = Mask::new(w as u32, h as u32);
    let outline = premul(OUTLINE);
    for p in &path {
        for (dx, dy) in NEIGHBOURS_8 {
            let (x, y) = (p.x + dx, p.y + dy);
            if inside(x, y) && !cable.get(x, y) && !ring.get(x, y) {
                ring.set(x, y, true);
                small.blend(x, y, outline);
            }
        }
    }
    for p in &path {
        let c = if (p.x + 2 * p.y) % 9 == 0 {
            XENONITE_LIGHT
        } else if (p.x + p.y) % 13 == 0 {
            AMBER
        } else {
            XENONITE
        };
        small.blend_rgba(p.x, p.y, c, 255);
    }
    hex_crystal(&mut small, to_1x(pts[0]));
    hex_crystal(&mut small, to_1x(pts[samples]));
    if progress < 1.0 {
        let front = zipline_point(from, to, sag, progress);
        sparkle(&mut small, to_1x(front));
    }

    let canvas = small.scaled(s);
    let rect = IRect::from_xywh(origin.x, origin.y, w * si, h * si);
    (canvas, rect)
}

/// Rows of the flat-topped hexagon anchor crystal, as `(x0, x1)` half-open spans relative
/// to its centre column, from top to bottom.
const HEX_ROWS: [(i32, i32); 7] = [
    (-2, 3),
    (-3, 4),
    (-4, 5),
    (-4, 5),
    (-4, 5),
    (-3, 4),
    (-2, 3),
];

fn hex_crystal(canvas: &mut Canvas, c: IVec2) {
    // A local 11 x 9 mask (the crystal plus its outline ring) with its origin at c - (5, 4).
    let o = IVec2::new(c.x - 5, c.y - 4);
    let mut shape = Mask::new(11, 9);
    for (i, &(x0, x1)) in HEX_ROWS.iter().enumerate() {
        shape.fill_span(1 + i as i32, 5 + x0, 5 + x1);
    }
    let mut ring = shape.dilate();
    ring.subtract(&shape);
    ring.paint(canvas, o, OUTLINE);
    for y in 0..9 {
        for x in 0..11 {
            if !shape.get(x, y) {
                continue;
            }
            let (dx, dy) = (x - 5, y - 4);
            // Three facets: lit top-left, shaded bottom-right, an amber heart.
            let color = if dx.abs() <= 1 && dy.abs() <= 1 {
                if dx == 0 && dy == 0 { AMBER_HOT } else { AMBER }
            } else if dx + dy < 0 {
                XENONITE_LIGHT
            } else if dx + dy > 1 {
                XENONITE_SHADE
            } else {
                XENONITE
            };
            canvas.blend_rgba(o.x + x, o.y + y, color, 255);
        }
    }
}

/// A small four-pointed pixel sparkle centred on `c`.
fn sparkle(canvas: &mut Canvas, c: IVec2) {
    let white: Rgba = [0xFF, 0xFF, 0xFF, 0xFF];
    let arm: Rgba = [0xFF, 0xF0, 0xB4, 0xD2];
    let faint: Rgba = [0xFF, 0xE6, 0xA0, 0x64];
    canvas.blend_rgba(c.x, c.y, white, 255);
    for d in 1..=2 {
        let a = if d == 1 { arm } else { faint };
        for (dx, dy) in [(d, 0), (-d, 0), (0, d), (0, -d)] {
            canvas.blend_rgba(c.x + dx, c.y + dy, a, 255);
        }
    }
    for (dx, dy) in [(1, 1), (1, -1), (-1, 1), (-1, -1)] {
        canvas.blend_rgba(c.x + dx, c.y + dy, faint, 255);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_is_sanitised() {
        assert_eq!(unit(f32::NAN), 0.0);
        assert_eq!(unit(-1.0), 0.0);
        assert_eq!(unit(2.0), 1.0);
        assert_eq!(unit(0.25), 0.25);
    }

    #[test]
    fn zipline_sags_at_mid_span() {
        let (x, y) = zipline_point(IVec2::new(0, 100), IVec2::new(200, 100), 30.0, 0.5);
        assert_eq!((x, y), (100.0, 130.0));
    }
}
