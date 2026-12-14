//! The pixel buffer every renderer draws into, plus pixel-art primitives. **Owned by W3.**
//!
//! `Canvas`'s fields and layout are the contract with the shell (W4 copies `px` into a
//! DIB section as-is). W3 adds the primitives: N x nearest blit, stepped-corner rounded
//! rect, 9-slice, outline, cable line, "over" compositing.

use crate::geom::IVec2;

/// Premultiplied BGRA8, row-major, top-down, tightly packed (stride = `w * 4` bytes): the
/// exact byte layout of a top-down 32-bpp DIB section that `UpdateLayeredWindow` wants.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Canvas {
    pub w: u32,
    pub h: u32,
    pub px: Vec<u8>,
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
}
