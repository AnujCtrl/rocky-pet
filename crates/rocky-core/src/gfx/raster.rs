//! The pixel buffer every renderer draws into, plus pixel-art primitives. **Owned by W3.**
//!
//! `Canvas`'s fields and layout are the contract with the shell (W4 copies `px` into a
//! DIB section as-is). W3 adds the primitives: N x nearest blit, stepped-corner rounded
//! rect, outline, Bresenham line, "over" compositing and a 1-bit [`Mask`] for building
//! shapes whose border is derived from their union (so joined shapes never show a seam).
//!
//! Colours passed to drawing calls are **straight** (non-premultiplied) `[r, g, b, a]`
//! ([`Rgba`]); pixels stored in a canvas are **premultiplied** `[b, g, r, a]`. [`premul`]
//! converts one to the other. All maths is integer and exactly rounded, so a fully
//! transparent pixel is always exactly `[0, 0, 0, 0]` (click-through).

use crate::geom::{IRect, IVec2};

/// Premultiplied BGRA8, row-major, top-down, tightly packed (stride = `w * 4` bytes): the
/// exact byte layout of a top-down 32-bpp DIB section that `UpdateLayeredWindow` wants.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Canvas {
    pub w: u32,
    pub h: u32,
    pub px: Vec<u8>,
}

/// A straight-alpha colour, `[r, g, b, a]`.
pub type Rgba = [u8; 4];

/// `round(a * b / 255)` for `a, b` in `0..=255`, exact for every input pair.
#[inline]
pub const fn mul255(a: u32, b: u32) -> u32 {
    let t = a * b + 128;
    (t + (t >> 8)) >> 8
}

/// Straight `[r, g, b, a]` -> premultiplied `[b, g, r, a]`.
#[inline]
pub const fn premul(rgba: Rgba) -> [u8; 4] {
    let a = rgba[3] as u32;
    [
        mul255(rgba[2] as u32, a) as u8,
        mul255(rgba[1] as u32, a) as u8,
        mul255(rgba[0] as u32, a) as u8,
        rgba[3],
    ]
}

/// Premultiplied `[b, g, r, a]` -> straight `[r, g, b, a]` (for PNG export and tests).
pub fn unpremul(bgra: [u8; 4]) -> Rgba {
    let a = u32::from(bgra[3]);
    if a == 0 {
        return [0; 4];
    }
    let un = |c: u8| ((u32::from(c) * 255 + a / 2) / a).min(255) as u8;
    [un(bgra[2]), un(bgra[1]), un(bgra[0]), bgra[3]]
}

/// Scale a straight colour's alpha by `k / 255`.
#[inline]
pub const fn with_alpha(rgba: Rgba, k: u8) -> Rgba {
    [
        rgba[0],
        rgba[1],
        rgba[2],
        mul255(rgba[3] as u32, k as u32) as u8,
    ]
}

/// Porter-Duff "over" of one premultiplied pixel onto another.
#[inline]
pub fn over(dst: [u8; 4], src: [u8; 4]) -> [u8; 4] {
    match src[3] {
        255 => src,
        0 if src == [0; 4] => dst,
        sa => {
            let inv = 255 - u32::from(sa);
            let mut out = [0u8; 4];
            for i in 0..4 {
                out[i] = (u32::from(src[i]) + mul255(u32::from(dst[i]), inv)).min(255) as u8;
            }
            out
        }
    }
}

/// Transparent rows/columns cut off each stepped pixel-art corner of radius `radius`:
/// `insets[i]` is how far row `i` (counted from the outer edge) starts inside the rect.
///
/// `inset(i) = r - isqrt(r^2 - (r - i)^2)`, e.g. r=2 -> [2, 1], r=3 -> [3, 1, 1],
/// r=4 -> [4, 2, 1, 1]: the classic hand-drawn staircase.
pub fn corner_insets(radius: u32) -> Vec<i32> {
    let r = radius as i64;
    (0..r)
        .map(|i| {
            let d = r - i;
            (r - isqrt(r * r - d * d)) as i32
        })
        .collect()
}

fn isqrt(v: i64) -> i64 {
    if v <= 0 {
        return 0;
    }
    let mut x = (v as f64).sqrt() as i64;
    while x * x > v {
        x -= 1;
    }
    while (x + 1) * (x + 1) <= v {
        x += 1;
    }
    x
}

/// The horizontal span `[x0, x1)` row `y` of a `w` x `h` stepped rounded rect covers.
fn rounded_row_span(w: i32, h: i32, insets: &[i32], y: i32) -> (i32, i32) {
    let r = insets.len() as i32;
    let inset = if y < r {
        insets[y as usize]
    } else if y >= h - r {
        insets[(h - 1 - y) as usize]
    } else {
        0
    };
    (inset, w - inset)
}

/// Radius clamped so the corners of a `w` x `h` rect never overlap.
fn clamp_radius(radius: u32, w: i32, h: i32) -> u32 {
    radius.min((w.min(h).max(0) / 2) as u32)
}

impl Canvas {
    /// A fully transparent `w` x `h` canvas.
    pub fn new(w: u32, h: u32) -> Self {
        Self {
            w,
            h,
            px: vec![0; w as usize * h as usize * 4],
        }
    }

    pub fn size(&self) -> IVec2 {
        IVec2::new(self.w as i32, self.h as i32)
    }

    /// Bytes per row.
    pub fn stride(&self) -> usize {
        self.w as usize * 4
    }

    /// Make every pixel transparent.
    pub fn clear(&mut self) {
        self.px.fill(0);
    }

    /// Resize to `w` x `h` (reusing the allocation) and clear.
    pub fn reset(&mut self, w: u32, h: u32) {
        self.w = w;
        self.h = h;
        self.px.clear();
        self.px.resize(w as usize * h as usize * 4, 0);
    }

    /// `[b, g, r, a]` at (`x`, `y`); transparent black outside the canvas.
    pub fn pixel(&self, x: i32, y: i32) -> [u8; 4] {
        if x < 0 || y < 0 || x as u32 >= self.w || y as u32 >= self.h {
            return [0; 4];
        }
        let i = (y as usize * self.w as usize + x as usize) * 4;
        [self.px[i], self.px[i + 1], self.px[i + 2], self.px[i + 3]]
    }

    /// Alpha at (`x`, `y`); 0 (click-through) outside the canvas.
    pub fn alpha(&self, x: i32, y: i32) -> u8 {
        self.pixel(x, y)[3]
    }

    /// Write one already-premultiplied `[b, g, r, a]` pixel; ignored outside the canvas.
    pub fn put(&mut self, x: i32, y: i32, bgra: [u8; 4]) {
        if x < 0 || y < 0 || x as u32 >= self.w || y as u32 >= self.h {
            return;
        }
        let i = (y as usize * self.w as usize + x as usize) * 4;
        self.px[i..i + 4].copy_from_slice(&bgra);
    }

    /// The whole canvas as a rectangle at the origin.
    pub fn rect(&self) -> IRect {
        IRect::new(0, 0, self.w as i32, self.h as i32)
    }

    /// Composite one premultiplied pixel "over" (`x`, `y`); ignored outside the canvas.
    #[inline]
    pub fn blend(&mut self, x: i32, y: i32, src: [u8; 4]) {
        if x < 0 || y < 0 || x as u32 >= self.w || y as u32 >= self.h {
            return;
        }
        let i = (y as usize * self.w as usize + x as usize) * 4;
        let dst = [self.px[i], self.px[i + 1], self.px[i + 2], self.px[i + 3]];
        self.px[i..i + 4].copy_from_slice(&over(dst, src));
    }

    /// Composite straight colour `rgba` at `coverage` (0..=255, e.g. a glyph's AA) over
    /// (`x`, `y`).
    #[inline]
    pub fn blend_rgba(&mut self, x: i32, y: i32, rgba: Rgba, coverage: u8) {
        if coverage == 0 || rgba[3] == 0 {
            return;
        }
        self.blend(x, y, premul(with_alpha(rgba, coverage)));
    }

    /// Composite `rgba` over every pixel of `r` (clipped to the canvas).
    pub fn fill_rect(&mut self, r: IRect, rgba: Rgba) {
        let Some(r) = r.intersection(&self.rect()) else {
            return;
        };
        let src = premul(rgba);
        for y in r.top..r.bottom {
            for x in r.left..r.right {
                self.blend(x, y, src);
            }
        }
    }

    /// Overwrite every pixel of `r` (clipped) with premultiplied `bgra`.
    pub fn set_rect(&mut self, r: IRect, bgra: [u8; 4]) {
        let Some(r) = r.intersection(&self.rect()) else {
            return;
        };
        for y in r.top..r.bottom {
            let row = y as usize * self.stride();
            for x in r.left..r.right {
                let i = row + x as usize * 4;
                self.px[i..i + 4].copy_from_slice(&bgra);
            }
        }
    }

    /// A 1 px border just inside `r`.
    pub fn outline_rect(&mut self, r: IRect, rgba: Rgba) {
        if r.is_empty() {
            return;
        }
        self.fill_rect(IRect::new(r.left, r.top, r.right, r.top + 1), rgba);
        if r.height() > 1 {
            self.fill_rect(IRect::new(r.left, r.bottom - 1, r.right, r.bottom), rgba);
        }
        if r.height() > 2 {
            self.fill_rect(
                IRect::new(r.left, r.top + 1, r.left + 1, r.bottom - 1),
                rgba,
            );
            if r.width() > 1 {
                self.fill_rect(
                    IRect::new(r.right - 1, r.top + 1, r.right, r.bottom - 1),
                    rgba,
                );
            }
        }
    }

    /// A pixel-art rounded rectangle with stepped corners of `radius` px: `fill` inside
    /// and, if given, a 1 px `border` that follows the staircase exactly.
    pub fn rounded_rect(&mut self, r: IRect, radius: u32, fill: Rgba, border: Option<Rgba>) {
        if r.is_empty() {
            return;
        }
        let mut mask = Mask::new(r.width() as u32, r.height() as u32);
        mask.fill_rounded_rect(IRect::new(0, 0, r.width(), r.height()), radius);
        match border {
            Some(border) => {
                let edge = mask.outline();
                mask.subtract(&edge);
                mask.paint(self, r.top_left(), fill);
                edge.paint(self, r.top_left(), border);
            }
            None => mask.paint(self, r.top_left(), fill),
        }
    }

    /// A 1 px Bresenham line from `a` to `b`, both ends included.
    pub fn draw_line(&mut self, a: IVec2, b: IVec2, rgba: Rgba) {
        let src = premul(rgba);
        for_line(a, b, |x, y| self.blend(x, y, src));
    }

    /// Composite `src` over this canvas with `src`'s top-left at `at` (clipped).
    pub fn alpha_over(&mut self, src: &Canvas, at: IVec2) {
        let Some(r) = src.rect().offset(at).intersection(&self.rect()) else {
            return;
        };
        for y in r.top..r.bottom {
            for x in r.left..r.right {
                let s = src.pixel(x - at.x, y - at.y);
                if s[3] != 0 {
                    self.blend(x, y, s);
                }
            }
        }
    }

    /// Copy `src` scaled `scale` x (nearest neighbour) with its top-left at `at`, replacing
    /// the pixels underneath (clipped to this canvas).
    pub fn blit_scaled(&mut self, src: &Canvas, at: IVec2, scale: u32) {
        let s = scale.max(1) as i32;
        let dst_rect = IRect::from_xywh(at.x, at.y, src.w as i32 * s, src.h as i32 * s);
        let Some(r) = dst_rect.intersection(&self.rect()) else {
            return;
        };
        let stride = self.stride();
        for y in r.top..r.bottom {
            let sy = ((y - at.y) / s) as usize;
            let src_row = &src.px[sy * src.stride()..][..src.stride()];
            let row = y as usize * stride;
            for x in r.left..r.right {
                let sx = ((x - at.x) / s) as usize * 4;
                let i = row + x as usize * 4;
                self.px[i..i + 4].copy_from_slice(&src_row[sx..sx + 4]);
            }
        }
    }

    /// This canvas scaled `scale` x with nearest-neighbour sampling.
    pub fn scaled(&self, scale: u32) -> Canvas {
        let s = scale.max(1);
        let mut out = Canvas::default();
        scale_into(&self.px, self.w, self.h, s, &mut out);
        out
    }

    /// Multiply every pixel (all four premultiplied channels) by `k / 255`: a uniform fade.
    pub fn fade(&mut self, k: u8) {
        if k == 255 {
            return;
        }
        for c in &mut self.px {
            *c = mul255(u32::from(*c), u32::from(k)) as u8;
        }
    }

    /// The tightest rectangle containing every pixel with alpha > 0, if any.
    pub fn ink_bounds(&self) -> Option<IRect> {
        let (mut l, mut t, mut r, mut b) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
        for y in 0..self.h as i32 {
            let row = &self.px[y as usize * self.stride()..][..self.stride()];
            for (x, p) in row.as_chunks::<4>().0.iter().enumerate() {
                if p[3] != 0 {
                    let x = x as i32;
                    l = l.min(x);
                    r = r.max(x + 1);
                    t = t.min(y);
                    b = b.max(y + 1);
                }
            }
        }
        (l <= r).then(|| IRect::new(l, t, r, b))
    }

    /// Number of pixels with alpha > 0.
    pub fn count_ink(&self) -> usize {
        self.px
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[3] != 0)
            .count()
    }
}

/// Scale a tightly packed BGRA buffer `w` x `h` by `s` into `out` (reset to the new size),
/// building each output row once and copying it for the `s - 1` repeats.
pub(crate) fn scale_into(src: &[u8], w: u32, h: u32, s: u32, out: &mut Canvas) {
    out.reset(w * s, h * s);
    let (sw, dw) = (w as usize * 4, out.stride());
    if dw == 0 {
        return;
    }
    for y in 0..h as usize {
        let src_row = &src[y * sw..][..sw];
        let first = y * s as usize * dw;
        {
            let dst_row = &mut out.px[first..first + dw];
            if s == 1 {
                dst_row.copy_from_slice(src_row);
            } else {
                for (x, chunk) in src_row.as_chunks::<4>().0.iter().enumerate() {
                    let at = x * s as usize * 4;
                    for k in 0..s as usize {
                        dst_row[at + k * 4..at + k * 4 + 4].copy_from_slice(chunk);
                    }
                }
            }
        }
        for k in 1..s as usize {
            out.px.copy_within(first..first + dw, first + k * dw);
        }
    }
}

/// Visit every pixel of the Bresenham line `a`..=`b`.
pub fn for_line(a: IVec2, b: IVec2, mut plot: impl FnMut(i32, i32)) {
    let (mut x, mut y) = (a.x, a.y);
    let dx = (b.x - a.x).abs();
    let dy = -(b.y - a.y).abs();
    let sx = if a.x < b.x { 1 } else { -1 };
    let sy = if a.y < b.y { 1 } else { -1 };
    let mut err = dx + dy;
    loop {
        plot(x, y);
        if x == b.x && y == b.y {
            break;
        }
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x += sx;
        }
        if e2 <= dx {
            err += dx;
            y += sy;
        }
    }
}

/// A 1-bit shape mask (row-major, `w` x `h`). Shapes are built by union, then painted;
/// [`Mask::outline`] gives the border of the *union*, so a speech-bubble body and its tail
/// share one seamless border.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Mask {
    pub w: u32,
    pub h: u32,
    bits: Vec<bool>,
}

impl Mask {
    pub fn new(w: u32, h: u32) -> Self {
        Self {
            w,
            h,
            bits: vec![false; w as usize * h as usize],
        }
    }

    /// Set at (`x`, `y`); `false` outside.
    #[inline]
    pub fn get(&self, x: i32, y: i32) -> bool {
        x >= 0
            && y >= 0
            && (x as u32) < self.w
            && (y as u32) < self.h
            && self.bits[y as usize * self.w as usize + x as usize]
    }

    /// Set or clear (`x`, `y`); ignored outside.
    #[inline]
    pub fn set(&mut self, x: i32, y: i32, on: bool) {
        if x >= 0 && y >= 0 && (x as u32) < self.w && (y as u32) < self.h {
            self.bits[y as usize * self.w as usize + x as usize] = on;
        }
    }

    /// Set every pixel of row `y` in `x0..x1`.
    pub fn fill_span(&mut self, y: i32, x0: i32, x1: i32) {
        for x in x0..x1 {
            self.set(x, y, true);
        }
    }

    pub fn fill_rect(&mut self, r: IRect) {
        for y in r.top..r.bottom {
            self.fill_span(y, r.left, r.right);
        }
    }

    /// Union a stepped-corner rounded rect (see [`corner_insets`]).
    pub fn fill_rounded_rect(&mut self, r: IRect, radius: u32) {
        if r.is_empty() {
            return;
        }
        let (w, h) = (r.width(), r.height());
        let insets = corner_insets(clamp_radius(radius, w, h));
        for y in 0..h {
            let (x0, x1) = rounded_row_span(w, h, &insets, y);
            self.fill_span(r.top + y, r.left + x0, r.left + x1);
        }
    }

    /// Union a Bresenham line.
    pub fn line(&mut self, a: IVec2, b: IVec2) {
        for_line(a, b, |x, y| self.set(x, y, true));
    }

    /// Clear every pixel set in `other`.
    pub fn subtract(&mut self, other: &Mask) {
        for (a, &b) in self.bits.iter_mut().zip(&other.bits) {
            *a &= !b;
        }
    }

    /// Set every pixel set in `other` (same size).
    pub fn union(&mut self, other: &Mask) {
        for (a, &b) in self.bits.iter_mut().zip(&other.bits) {
            *a |= b;
        }
    }

    /// Pixels of the mask that touch the outside through one of their 4 neighbours (or the
    /// mask edge): a 1 px inner border.
    pub fn outline(&self) -> Mask {
        let mut out = Mask::new(self.w, self.h);
        for y in 0..self.h as i32 {
            for x in 0..self.w as i32 {
                if self.get(x, y)
                    && !(self.get(x - 1, y)
                        && self.get(x + 1, y)
                        && self.get(x, y - 1)
                        && self.get(x, y + 1))
                {
                    out.set(x, y, true);
                }
            }
        }
        out
    }

    /// Grow by one pixel in all 8 directions.
    pub fn dilate(&self) -> Mask {
        let mut out = self.clone();
        for y in 0..self.h as i32 {
            for x in 0..self.w as i32 {
                if !self.get(x, y) {
                    let near = (-1..=1).any(|dy| (-1..=1).any(|dx| self.get(x + dx, y + dy)));
                    if near {
                        out.set(x, y, true);
                    }
                }
            }
        }
        out
    }

    /// The same shape moved by `d` (pixels pushed off the edge are lost).
    pub fn shifted(&self, d: IVec2) -> Mask {
        let mut out = Mask::new(self.w, self.h);
        for y in 0..self.h as i32 {
            for x in 0..self.w as i32 {
                if self.get(x, y) {
                    out.set(x + d.x, y + d.y, true);
                }
            }
        }
        out
    }

    pub fn count(&self) -> usize {
        self.bits.iter().filter(|&&b| b).count()
    }

    /// Composite `rgba` over every set pixel, with the mask's origin at `at` in `canvas`.
    pub fn paint(&self, canvas: &mut Canvas, at: IVec2, rgba: Rgba) {
        if rgba[3] == 0 {
            return;
        }
        let src = premul(rgba);
        for y in 0..self.h as i32 {
            for x in 0..self.w as i32 {
                if self.get(x, y) {
                    canvas.blend(at.x + x, at.y + y, src);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canvas_layout_is_tight_bgra() {
        let mut c = Canvas::new(3, 2);
        assert_eq!((c.px.len(), c.stride()), (24, 12));
        c.put(2, 1, [1, 2, 3, 4]);
        assert_eq!(&c.px[20..24], &[1, 2, 3, 4]);
        assert_eq!(c.pixel(2, 1), [1, 2, 3, 4]);
        assert_eq!(c.alpha(2, 1), 4);
        assert_eq!(c.alpha(-1, 0), 0);
        c.put(3, 0, [9; 4]); // outside: ignored
        assert_eq!(c.px.iter().filter(|&&b| b != 0).count(), 4);
        c.reset(1, 1);
        assert_eq!((c.w, c.h, c.px.as_slice()), (1, 1, &[0u8; 4][..]));
    }

    #[test]
    fn mul255_is_exact_rounding() {
        for a in 0..=255u32 {
            for b in 0..=255u32 {
                let exact = ((a * b) as f64 / 255.0).round() as u32;
                assert_eq!(mul255(a, b), exact, "{a} * {b}");
            }
        }
    }

    #[test]
    fn premul_round_trips_opaque_and_zero() {
        assert_eq!(premul([10, 20, 30, 255]), [30, 20, 10, 255]);
        assert_eq!(premul([10, 20, 30, 0]), [0, 0, 0, 0]);
        assert_eq!(unpremul(premul([200, 100, 50, 255])), [200, 100, 50, 255]);
        assert_eq!(premul([255, 255, 255, 128]), [128, 128, 128, 128]);
    }

    #[test]
    fn corner_profiles_are_stepped() {
        assert!(corner_insets(0).is_empty());
        assert_eq!(corner_insets(1), vec![1]);
        assert_eq!(corner_insets(2), vec![2, 1]);
        assert_eq!(corner_insets(3), vec![3, 1, 1]);
        assert_eq!(corner_insets(4), vec![4, 2, 1, 1]);
        for r in 1..20 {
            let ins = corner_insets(r);
            assert!(ins.windows(2).all(|w| w[0] >= w[1]), "r={r}: {ins:?}");
        }
    }

    #[test]
    fn bresenham_hits_both_ends_without_gaps() {
        let mut pts = Vec::new();
        for_line(IVec2::new(0, 0), IVec2::new(7, -3), |x, y| pts.push((x, y)));
        assert_eq!(pts.first(), Some(&(0, 0)));
        assert_eq!(pts.last(), Some(&(7, -3)));
        assert_eq!(pts.len(), 8);
        for w in pts.windows(2) {
            assert!((w[0].0 - w[1].0).abs() <= 1 && (w[0].1 - w[1].1).abs() <= 1);
        }
    }
}
