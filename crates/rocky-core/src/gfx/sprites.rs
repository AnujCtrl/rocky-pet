//! Sprite sheets -> 1x premultiplied BGRA frames. **Owned by W3.**
//!
//! Port of `src/rocky_pet/sprites.py`: decode the 12 embedded sheets with `png`, slice the
//! 4-row directional sheets (`idle`, `run`: one row per [`Direction`]) and the single strips
//! (`N x 1`, or a 3x3 grid), premultiply, skip blank cells, and fall back to Idle for states
//! without frames. Frames stay at 1x (`96 x 96`, about 7 MB for all 186); scaling happens
//! at blit time.
//!
//! The physics states (see [`Sprites::source_state`]):
//!
//! | State | Shows | Why |
//! |---|---|---|
//! | `Climb` | `climb.png`, whatever the direction | he climbs with his back to the viewer |
//! | `Zip` | `zip.png`, mirrored when facing left | it is drawn for a cable that falls to the right |
//! | `Fall` | `Dragged` | the same flailing pose as being carried |

use crate::anim::{AnimKey, AnimState, Direction, FOOT_BOTTOM_PAD_1X, TILE_PX};
use crate::assets;
use crate::geom::{IRect, IVec2};
use crate::gfx::raster::{Canvas, Mask, premul, scale_into};

/// One 1x frame: premultiplied BGRA8, tightly packed, top-down (same layout as [`Canvas`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Frame {
    pub w: u32,
    pub h: u32,
    pub px: Vec<u8>,
}

impl Frame {
    /// Alpha at (`x`, `y`); 0 outside the frame.
    pub fn alpha(&self, x: i32, y: i32) -> u8 {
        if x < 0 || y < 0 || x as u32 >= self.w || y as u32 >= self.h {
            return 0;
        }
        self.px[(y as usize * self.w as usize + x as usize) * 4 + 3]
    }

    /// True when every pixel is fully transparent.
    pub fn is_blank(&self) -> bool {
        self.px.as_chunks::<4>().0.iter().all(|p| p[3] == 0)
    }

    /// The frame flipped left to right.
    pub fn mirrored(&self) -> Self {
        let row = (self.w as usize * 4).max(4);
        let mut px = Vec::with_capacity(self.px.len());
        for line in self.px.chunks_exact(row) {
            for p in line.as_chunks::<4>().0.iter().rev() {
                px.extend_from_slice(p);
            }
        }
        Self { px, ..*self }
    }

    /// The frame as a [`Canvas`] (same bytes).
    pub fn to_canvas(&self) -> Canvas {
        Canvas {
            w: self.w,
            h: self.h,
            px: self.px.clone(),
        }
    }
}

/// How a sheet is cut into frames: `cols x rows` tiles of `tile_w x tile_h`, read row-major.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SheetLayout {
    pub cols: u32,
    pub rows: u32,
    pub tile_w: u32,
    pub tile_h: u32,
}

/// Layout of a 4-row directional sheet of square tiles (sprites.py `directional_layout`):
/// the tile is `height / 4` px and there are `width / tile` frames per row (remainder
/// pixels ignored; a sheet narrower than one tile yields one narrower frame).
pub fn directional_layout(w: u32, h: u32) -> Option<SheetLayout> {
    let tile_h = h / 4;
    if tile_h == 0 || w == 0 {
        return None;
    }
    Some(SheetLayout {
        cols: (w / tile_h).max(1),
        rows: 4,
        tile_w: tile_h.min(w),
        tile_h,
    })
}

/// Layout of a front-facing sheet (sprites.py `emotion_layout`): a strip of square frames
/// when it is exactly one tile tall or at least twice as wide as tall, else a 3x3 grid.
pub fn strip_layout(w: u32, h: u32) -> Option<SheetLayout> {
    if w == 0 || h == 0 {
        return None;
    }
    if h == TILE_PX || w >= 2 * h {
        return Some(SheetLayout {
            cols: (w / h).max(1),
            rows: 1,
            tile_w: h.min(w),
            tile_h: h,
        });
    }
    let (tile_w, tile_h) = (w / 3, h / 3);
    (tile_w > 0 && tile_h > 0).then_some(SheetLayout {
        cols: 3,
        rows: 3,
        tile_w,
        tile_h,
    })
}

/// Decode a PNG (any colour type / bit depth) into one premultiplied BGRA [`Frame`].
pub fn decode_png(bytes: &[u8]) -> Result<Frame, String> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    let size = reader
        .output_buffer_size()
        .ok_or_else(|| "PNG too large".to_owned())?;
    let mut buf = vec![0; size];
    let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
    let (w, h) = (info.width, info.height);
    let channels = match info.color_type {
        png::ColorType::Rgba => 4,
        png::ColorType::Rgb => 3,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Grayscale => 1,
        other => return Err(format!("unsupported PNG colour type {other:?}")),
    };
    if info.bit_depth != png::BitDepth::Eight {
        return Err(format!("unsupported PNG bit depth {:?}", info.bit_depth));
    }
    let mut px = Vec::with_capacity(w as usize * h as usize * 4);
    for y in 0..h as usize {
        let row = &buf[y * info.line_size..][..w as usize * channels];
        for p in row.chunks_exact(channels) {
            let rgba = match channels {
                4 => [p[0], p[1], p[2], p[3]],
                3 => [p[0], p[1], p[2], 255],
                2 => [p[0], p[0], p[0], p[1]],
                _ => [p[0], p[0], p[0], 255],
            };
            // Pixel art is almost all fully opaque or fully clear: skip the multiplies.
            let bgra = match rgba[3] {
                0 => [0; 4],
                255 => [rgba[2], rgba[1], rgba[0], 255],
                _ => premul(rgba),
            };
            px.extend_from_slice(&bgra);
        }
    }
    Ok(Frame { w, h, px })
}

/// Cut tile (`col`, `row`) out of `sheet` and fit it into a `TILE_PX` square: copied as-is
/// when it already is one, otherwise nearest-scaled to fit (aspect kept), centred
/// horizontally and standing on the bottom edge (sprites.py `_fit_to_sprite`).
fn cut_tile(sheet: &Frame, layout: SheetLayout, col: u32, row: u32) -> Frame {
    let (tw, th) = (layout.tile_w, layout.tile_h);
    let (x0, y0) = (col * tw, row * th);
    let src = |x: u32, y: u32| -> [u8; 4] {
        let (sx, sy) = (x0 + x, y0 + y);
        if sx >= sheet.w || sy >= sheet.h {
            return [0; 4];
        }
        let i = (sy as usize * sheet.w as usize + sx as usize) * 4;
        [
            sheet.px[i],
            sheet.px[i + 1],
            sheet.px[i + 2],
            sheet.px[i + 3],
        ]
    };
    let t = TILE_PX;
    let mut px = vec![0u8; (t * t * 4) as usize];
    if (tw, th) == (t, t) && x0 + t <= sheet.w && y0 + t <= sheet.h {
        // The common case: copy whole rows.
        let row = t as usize * 4;
        for y in 0..t as usize {
            let at = ((y0 as usize + y) * sheet.w as usize + x0 as usize) * 4;
            px[y * row..(y + 1) * row].copy_from_slice(&sheet.px[at..at + row]);
        }
    } else {
        // Fit (tw, th) into (t, t) keeping the aspect ratio.
        let (fw, fh) = if tw >= th {
            (t, (th * t / tw).max(1))
        } else {
            ((tw * t / th).max(1), t)
        };
        let (ox, oy) = ((t - fw) / 2, t - fh);
        for y in 0..fh {
            for x in 0..fw {
                let i = (((oy + y) * t + ox + x) * 4) as usize;
                px[i..i + 4].copy_from_slice(&src(x * tw / fw, y * th / fh));
            }
        }
    }
    Frame { w: t, h: t, px }
}

/// The frames of one sheet state: one list per direction (single-strip sheets use the same
/// list for all four, `Zip` one per side).
#[derive(Clone, Debug, Default)]
struct Clip {
    rows: [Vec<usize>; 4],
}

impl Clip {
    fn is_empty(&self) -> bool {
        self.rows.iter().all(Vec::is_empty)
    }

    fn frames(&self, dir: Direction) -> &[usize] {
        let row = &self.rows[dir.row()];
        if row.is_empty() {
            // A directional sheet with an empty row: borrow any other direction.
            self.rows.iter().find(|r| !r.is_empty()).map_or(&[], |r| r)
        } else {
            row
        }
    }
}

/// Every decoded animation frame.
#[derive(Clone, Debug)]
pub struct Sprites {
    frames: Vec<Frame>,
    /// Indexed by `AnimState::index()`; only sheet states are filled.
    clips: Vec<Clip>,
    /// Shown when even Idle has no frames (never for the embedded sheets).
    placeholder: Frame,
}

impl Sprites {
    /// Decode every embedded sheet (`assets::sprite_bytes`). Expected cost ~15 ms.
    pub fn load() -> Self {
        Self::load_with(assets::sprite_bytes)
    }

    /// Decode the sheets `sheet` returns (`None` = missing). A missing, corrupt or empty
    /// sheet makes that state fall back to Idle; it never panics.
    pub fn load_with<'a>(sheet: impl Fn(AnimState) -> Option<&'a [u8]>) -> Self {
        let mut frames = Vec::new();
        let mut clips = vec![Clip::default(); AnimState::COUNT];
        for state in AnimState::WITH_SHEET {
            let Some(bytes) = sheet(state) else { continue };
            let Ok(img) = decode_png(bytes) else { continue };
            let layout = if state.is_directional() {
                directional_layout(img.w, img.h)
            } else {
                strip_layout(img.w, img.h)
            };
            let Some(layout) = layout else { continue };
            let clip = &mut clips[state.index()];
            if state.is_directional() {
                for dir in Direction::ALL {
                    let mut row: Vec<Frame> = (0..layout.cols)
                        .map(|c| cut_tile(&img, layout, c, dir.row() as u32))
                        .collect();
                    // Drop trailing blank cells (keep at least one frame per row).
                    while row.len() > 1 && row.last().is_some_and(Frame::is_blank) {
                        row.pop();
                    }
                    if row.iter().all(Frame::is_blank) {
                        continue;
                    }
                    for f in row {
                        clip.rows[dir.row()].push(frames.len());
                        frames.push(f);
                    }
                }
            } else {
                let mut ids = Vec::new();
                for r in 0..layout.rows {
                    for c in 0..layout.cols {
                        let f = cut_tile(&img, layout, c, r);
                        // Never flash a blank cell (AI-made sheets sometimes leave gaps).
                        if !f.is_blank() {
                            ids.push(frames.len());
                            frames.push(f);
                        }
                    }
                }
                let left = if state == AnimState::Zip {
                    // The sheet's cable falls to the right; going left it is the mirror.
                    let first = frames.len();
                    for &id in &ids {
                        frames.push(frames[id].mirrored());
                    }
                    (first..frames.len()).collect()
                } else {
                    ids.clone()
                };
                for dir in Direction::ALL {
                    let row = if dir.faces_right() { &ids } else { &left };
                    clip.rows[dir.row()].clone_from(row);
                }
            }
        }
        Self {
            frames,
            clips,
            placeholder: placeholder_frame(),
        }
    }

    /// The sheet state whose frames `state` shows: `Fall` has no sheet and shows `Dragged`,
    /// and anything without frames shows Idle.
    pub fn source_state(&self, state: AnimState) -> AnimState {
        let mapped = match state {
            AnimState::Fall => AnimState::Dragged,
            s => s,
        };
        if !self.clips[mapped.index()].is_empty() {
            mapped
        } else {
            AnimState::Idle
        }
    }

    fn frame_ids(&self, state: AnimState, dir: Direction) -> &[usize] {
        self.clips[self.source_state(state).index()].frames(dir)
    }

    /// The frame to draw for `key` at frame `step` (from `anim::AnimClock`): wraps for
    /// looping keys, holds the last frame for one-shots. Never panics.
    pub fn frame(&self, key: AnimKey, step: u32) -> &Frame {
        let ids = self.frame_ids(key.state, key.dir);
        if ids.is_empty() {
            return &self.placeholder;
        }
        let n = ids.len();
        let i = if key.looping {
            step as usize % n
        } else {
            (step as usize).min(n - 1)
        };
        &self.frames[ids[i]]
    }

    /// Frames loaded for `state` (after the Idle fallback), facing SE.
    pub fn frame_count(&self, state: AnimState) -> u32 {
        self.frame_count_dir(state, Direction::SE)
    }

    /// Frames loaded for `state` facing `dir` (single-strip sheets ignore `dir`).
    pub fn frame_count_dir(&self, state: AnimState, dir: Direction) -> u32 {
        (self.frame_ids(state, dir).len() as u32).max(1)
    }

    /// Total frames held (186 for the embedded sheets: 178 drawn, and `Zip`'s 8 mirrored).
    pub fn total_frames(&self) -> usize {
        self.frames.len()
    }

    /// True when `state` has frames of its own (before any fallback).
    pub fn has_frames(&self, state: AnimState) -> bool {
        !self.clips[state.index()].is_empty()
    }

    /// True once a one-shot (`looping == false`) key has shown its last frame.
    pub fn is_finished(&self, key: AnimKey, step: u32) -> bool {
        !key.looping && step + 1 >= self.frame_count_dir(key.state, key.dir)
    }
}

/// A 40x56 amber block standing on the foot line: shown only if no sheet decodes at all.
fn placeholder_frame() -> Frame {
    let (w, h) = (TILE_PX, TILE_PX);
    let mut px = vec![0u8; (w * h * 4) as usize];
    let feet = TILE_PX as i32 - FOOT_BOTTOM_PAD_1X;
    for y in (feet - 56).max(0)..feet {
        for x in 28..68 {
            let i = ((y as u32 * w + x) * 4) as usize;
            px[i..i + 4].copy_from_slice(&[0x30, 0x90, 0xE0, 0xFF]);
        }
    }
    Frame { w, h, px }
}

/// Draw `frame` into `dst` scaled `scale` x with nearest-neighbour sampling.
/// `dst` is reset to exactly `frame.w * scale` x `frame.h * scale`.
///
/// Fully transparent source pixels stay exactly `[0, 0, 0, 0]`, so everything outside
/// Rocky is click-through in the layered window.
pub fn render_rocky(frame: &Frame, scale: u32, dst: &mut Canvas) {
    scale_into(&frame.px, frame.w, frame.h, scale.max(1), dst);
}

/// Warm golden highlight ring drawn around Rocky while a chip is dragged over him.
pub const GLOW_INNER: [u8; 4] = [255, 214, 92, 230];
/// The softer outer ring of the drop-hover glow.
pub const GLOW_OUTER: [u8; 4] = [255, 186, 60, 110];

/// [`render_rocky`], plus (when `drop_hover_glow`) a two-pixel warm golden pixel-art ring
/// around his silhouette, drawn at 1x so it scales with him. Only pixels outside Rocky
/// are touched; his own pixels are bit-identical to [`render_rocky`].
pub fn render_rocky_glow(frame: &Frame, scale: u32, drop_hover_glow: bool, dst: &mut Canvas) {
    render_rocky(frame, scale, dst);
    if !drop_hover_glow {
        return;
    }
    let mut body = Mask::new(frame.w, frame.h);
    for y in 0..frame.h as i32 {
        for x in 0..frame.w as i32 {
            if frame.alpha(x, y) >= 96 {
                body.set(x, y, true);
            }
        }
    }
    let ring1 = body.dilate();
    let ring2 = ring1.dilate();
    let s = scale.max(1) as i32;
    for y in 0..frame.h as i32 {
        for x in 0..frame.w as i32 {
            if frame.alpha(x, y) != 0 {
                continue;
            }
            let color = if ring1.get(x, y) {
                GLOW_INNER
            } else if ring2.get(x, y) {
                GLOW_OUTER
            } else {
                continue;
            };
            let block = IRect::from_pos_size(IVec2::new(x * s, y * s), IVec2::new(s, s));
            dst.set_rect(block, premul(color));
        }
    }
}

/// Gold petting sparkle `#FFD65C`.
pub const SPARKLE_GOLD: [u8; 4] = [0xFF, 0xD6, 0x5C, 0xFF];
/// Verdigris petting sparkle `#3DA58A`.
pub const SPARKLE_VERDIGRIS: [u8; 4] = [0x3D, 0xA5, 0x8A, 0xFF];
/// The bright verdigris used at a sparkle's peak `#5FC7A8`.
pub const SPARKLE_VERDIGRIS_LIGHT: [u8; 4] = [0x5F, 0xC7, 0xA8, 0xFF];
/// How long one sparkle takes to twinkle on and off, ms.
pub const SPARKLE_PERIOD_MS: u64 = 900;
/// How far (1x px) the sparkles rise before they wrap, and how fast (1x px per second).
const SPARKLE_RISE_1X: u64 = 14;
const SPARKLE_RISE_PER_S: u64 = 9;

/// Sparkles shown at petting heat `level` (0 at 0, about 12 at full heat).
pub fn sparkle_count(level: f32) -> usize {
    if !level.is_finite() || level <= 0.0 {
        return 0;
    }
    (3.0 + 9.0 * level.min(1.0)).round() as usize
}

/// A small integer hash (lowbias32) for deterministic sparkle placement.
const fn hash32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7FEB_352D);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846C_A68B);
    x ^= x >> 16;
    x
}

/// [`render_rocky_glow`], plus Rocky's petting sparkles: at `sparkle` > 0, a few 1 px
/// glints and 2 px-armed crosses in gold and verdigris twinkle around his silhouette and
/// drift upward with `phase_ms` (more of them as `sparkle` approaches 1).
///
/// Everything is drawn at 1x so it scales with him, deterministically (same inputs, same
/// pixels), and only on pixels outside Rocky: his own pixels are bit-identical to
/// [`render_rocky`], and with `sparkle` 0 the result equals [`render_rocky_glow`].
pub fn render_rocky_fx(
    frame: &Frame,
    scale: u32,
    drop_glow: bool,
    sparkle: f32,
    phase_ms: u64,
    dst: &mut Canvas,
) {
    render_rocky_glow(frame, scale, drop_glow, dst);
    let count = sparkle_count(sparkle);
    if count == 0 {
        return;
    }
    // Rocky's bounding box at 1x, grown by a few pixels for the sparkles to live in.
    let (mut l, mut t, mut r, mut b) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    for y in 0..frame.h as i32 {
        for x in 0..frame.w as i32 {
            if frame.alpha(x, y) != 0 {
                l = l.min(x);
                t = t.min(y);
                r = r.max(x);
                b = b.max(y);
            }
        }
    }
    if l > r {
        return;
    }
    let margin = 4;
    let area = IRect::new(l - margin, t - margin, r + margin + 1, b + 1).intersection(&IRect::new(
        0,
        0,
        frame.w as i32,
        frame.h as i32,
    ));
    let Some(area) = area else {
        return;
    };
    let s = scale.max(1) as i32;
    let level = sparkle.clamp(0.0, 1.0);
    let rise_ms = 1_000 / SPARKLE_RISE_PER_S;
    for i in 0..count as u32 {
        // Up to four candidate spots per sparkle: the first one off Rocky's body wins, so
        // most sparkles show instead of hiding behind him.
        let mut h = 0;
        for attempt in 0..4u32 {
            h = hash32(i.wrapping_mul(0x9E37_79B9) ^ attempt.wrapping_mul(0x85EB_CA6B) ^ 0x5EED);
            let (x, y) = (
                area.left + (h % area.width().max(1) as u32) as i32,
                area.top + ((h >> 8) % area.height().max(1) as u32) as i32,
            );
            if frame.alpha(x, y) == 0 {
                break;
            }
        }
        let x = area.left + (h % area.width().max(1) as u32) as i32;
        let base_y = (h >> 8) % area.height().max(1) as u32;
        let offset = u64::from(h >> 20);
        // Drift up, wrapping within the box.
        let drift = ((phase_ms + offset * 37) / rise_ms) % SPARKLE_RISE_1X;
        let y = area.top
            + ((i64::from(base_y) - drift as i64).rem_euclid(i64::from(area.height().max(1))))
                as i32;
        // Twinkle: a triangle wave 0..1..0 over the period, offset per sparkle.
        let t_ms = (phase_ms + offset * 113) % SPARKLE_PERIOD_MS;
        let half = SPARKLE_PERIOD_MS / 2;
        let tw = if t_ms < half {
            t_ms
        } else {
            SPARKLE_PERIOD_MS - t_ms
        } as f32
            / half as f32;
        if tw < 0.2 {
            continue;
        }
        let gold = i % 2 == 0;
        let base = if gold {
            SPARKLE_GOLD
        } else if tw > 0.75 {
            SPARKLE_VERDIGRIS_LIGHT
        } else {
            SPARKLE_VERDIGRIS
        };
        let alpha = (110.0 + 145.0 * tw * (0.5 + 0.5 * level)).min(255.0) as u8;
        let color = premul([base[0], base[1], base[2], alpha]);
        let arm = if tw > 0.7 && level > 0.35 {
            2
        } else if tw > 0.45 {
            1
        } else {
            0
        };
        let mut dots = vec![(0, 0)];
        for d in 1..=arm {
            dots.extend([(d, 0), (-d, 0), (0, d), (0, -d)]);
        }
        for (dx, dy) in dots {
            let (px, py) = (x + dx, y + dy);
            if px < 0 || py < 0 || px >= frame.w as i32 || py >= frame.h as i32 {
                continue;
            }
            if frame.alpha(px, py) != 0 {
                continue; // never over Rocky
            }
            let block = IRect::from_pos_size(IVec2::new(px * s, py * s), IVec2::new(s, s));
            dst.set_rect(block, color);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anim::Direction;

    #[test]
    fn sparkles_never_touch_rocky_and_vanish_at_zero() {
        let sprites = Sprites::load();
        let frame = sprites.frame(AnimKey::looping(AnimState::Idle, Direction::SE), 0);
        let mut plain = Canvas::default();
        render_rocky(frame, 2, &mut plain);
        let mut glow = Canvas::default();
        render_rocky_glow(frame, 2, true, &mut glow);
        let mut fx = Canvas::default();
        render_rocky_fx(frame, 2, true, 0.0, 1_234, &mut fx);
        assert_eq!(fx, glow, "no sparkle: exactly the glow render");
        let mut changed_any = false;
        for phase in [0u64, 150, 450, 700, 1_300] {
            let mut fx = Canvas::default();
            render_rocky_fx(frame, 2, false, 1.0, phase, &mut fx);
            assert_eq!(fx.size(), plain.size());
            let mut changed = 0;
            for y in 0..fx.h as i32 {
                for x in 0..fx.w as i32 {
                    if frame.alpha(x / 2, y / 2) != 0 {
                        assert_eq!(fx.pixel(x, y), plain.pixel(x, y), "Rocky's pixel {x},{y}");
                    } else if fx.pixel(x, y) != plain.pixel(x, y) {
                        changed += 1;
                    }
                }
            }
            assert_eq!(changed % 4, 0, "whole 2x2 blocks");
            changed_any |= changed > 0;
        }
        assert!(changed_any, "sparkles show at full heat");
    }

    #[test]
    fn sparkles_are_deterministic_and_move_with_the_phase() {
        let sprites = Sprites::load();
        let frame = sprites.frame(AnimKey::looping(AnimState::Happy, Direction::SE), 0);
        let render = |phase| {
            let mut c = Canvas::default();
            render_rocky_fx(frame, 1, false, 0.8, phase, &mut c);
            c
        };
        assert_eq!(render(500), render(500));
        assert_ne!(render(0), render(400));
        assert_eq!(sparkle_count(0.0), 0);
        assert_eq!(sparkle_count(f32::NAN), 0);
        assert!(sparkle_count(0.25) < sparkle_count(1.0));
        assert_eq!(sparkle_count(5.0), 12);
    }

    #[test]
    fn real_frames_and_blit() {
        let sprites = Sprites::load();
        let key = AnimKey::looping(AnimState::Run, Direction::NE);
        let frame = sprites.frame(key, 123);
        assert_eq!((frame.w, frame.h), (TILE_PX, TILE_PX));
        let mut canvas = Canvas::default();
        render_rocky(frame, 2, &mut canvas);
        assert_eq!((canvas.w, canvas.h), (192, 192));
        assert_eq!(canvas.alpha(0, 0), 0, "corners are click-through");
        assert!(!sprites.is_finished(key, 99));
        assert!(sprites.is_finished(
            AnimKey {
                looping: false,
                ..key
            },
            9
        ));
    }

    #[test]
    fn layouts_match_sprites_py() {
        assert_eq!(
            directional_layout(768, 384),
            Some(SheetLayout {
                cols: 8,
                rows: 4,
                tile_w: 96,
                tile_h: 96
            })
        );
        assert_eq!(strip_layout(1152, 96).map(|l| l.cols), Some(12));
        assert_eq!(strip_layout(96, 96).map(|l| (l.cols, l.rows)), Some((1, 1)));
        assert_eq!(
            strip_layout(288, 288).map(|l| (l.cols, l.rows)),
            Some((3, 3))
        );
        assert_eq!(directional_layout(10, 3), None);
        assert_eq!(strip_layout(0, 96), None);
    }
}
