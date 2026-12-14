//! Sprite sheets -> 1x premultiplied BGRA frames. **Owned by W3.**
//!
//! W3 ports `src/rocky_pet/sprites.py`: decode the 10 embedded sheets with `png`, slice the
//! 4-row directional sheets and the 1-row (or 3x3) front-facing ones, premultiply, skip
//! blank cells, fall back to Idle for states without frames, and map `Climb` / `Zip` /
//! `Fall` onto existing frames. Frames stay at 1x (about 6 MB); scaling happens at blit time.
//!
//! PHASE 0 STUB: `Sprites::load` returns one placeholder frame for every key so the shell
//! can show *something*; `render_rocky` is already a correct (if unoptimised) blit.

use crate::anim::{AnimKey, AnimState, FOOT_BOTTOM_PAD_1X, TILE_PX};
use crate::gfx::raster::Canvas;

/// One 1x frame: premultiplied BGRA8, tightly packed, top-down (same layout as [`Canvas`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Frame {
    pub w: u32,
    pub h: u32,
    pub px: Vec<u8>,
}

/// Every decoded animation frame.
#[derive(Clone, Debug)]
pub struct Sprites {
    placeholder: Frame,
}

impl Sprites {
    /// Decode every embedded sheet (`assets::sprite_bytes`). Expected cost ~13 ms.
    pub fn load() -> Self {
        // Placeholder: a 40x56 amber block standing on the foot line, so placement and
        // click-through can be checked before the real sheets are decoded.
        let (w, h) = (TILE_PX, TILE_PX);
        let mut px = vec![0u8; (w * h * 4) as usize];
        let feet = TILE_PX as i32 - FOOT_BOTTOM_PAD_1X;
        for y in (feet - 56).max(0)..feet {
            for x in 28..68 {
                let i = ((y as u32 * w + x) * 4) as usize;
                px[i..i + 4].copy_from_slice(&[0x30, 0x90, 0xE0, 0xFF]);
            }
        }
        Self {
            placeholder: Frame { w, h, px },
        }
    }

    /// The frame to draw for `key` at frame `step` (from `anim::AnimClock`): wraps for
    /// looping keys, holds the last frame for one-shots. Never panics.
    pub fn frame(&self, _key: AnimKey, _step: u32) -> &Frame {
        &self.placeholder
    }

    /// Frames loaded for `state` (after the Idle fallback).
    pub fn frame_count(&self, _state: AnimState) -> u32 {
        1
    }

    /// True once a one-shot (`looping == false`) key has shown its last frame.
    pub fn is_finished(&self, key: AnimKey, step: u32) -> bool {
        !key.looping && step + 1 >= self.frame_count(key.state)
    }
}

/// Draw `frame` into `dst` scaled `scale` x with nearest-neighbour sampling.
/// `dst` is reset to exactly `frame.w * scale` x `frame.h * scale`.
pub fn render_rocky(frame: &Frame, scale: u32, dst: &mut Canvas) {
    let scale = scale.max(1);
    dst.reset(frame.w * scale, frame.h * scale);
    let (fw, dw) = (frame.w as usize, dst.w as usize);
    for y in 0..dst.h as usize {
        let src_row = &frame.px[(y / scale as usize) * fw * 4..][..fw * 4];
        let dst_row = &mut dst.px[y * dw * 4..][..dw * 4];
        for (x, out) in dst_row.chunks_exact_mut(4).enumerate() {
            let s = (x / scale as usize) * 4;
            out.copy_from_slice(&src_row[s..s + 4]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anim::Direction;

    #[test]
    fn placeholder_frame_and_blit() {
        let sprites = Sprites::load();
        let key = AnimKey::looping(AnimState::Run, Direction::NE);
        let frame = sprites.frame(key, 123);
        assert_eq!((frame.w, frame.h), (TILE_PX, TILE_PX));
        let mut canvas = Canvas::default();
        render_rocky(frame, 2, &mut canvas);
        assert_eq!((canvas.w, canvas.h), (192, 192));
        assert_eq!(canvas.alpha(0, 0), 0, "corners are click-through");
        let foot_row = (TILE_PX as i32 - FOOT_BOTTOM_PAD_1X) * 2;
        assert_eq!(
            canvas.alpha(96, foot_row - 1),
            255,
            "opaque just above the feet"
        );
        assert_eq!(canvas.alpha(96, foot_row), 0, "transparent below the feet");
        assert!(!sprites.is_finished(key, 99));
        assert!(sprites.is_finished(
            AnimKey {
                looping: false,
                ..key
            },
            0
        ));
    }
}
