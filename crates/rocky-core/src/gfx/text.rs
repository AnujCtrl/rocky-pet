//! Text layout and rasterisation with `ab_glyph` and the embedded Noto Sans subset
//! (`assets::FONT_TTF`). **Owned by W3.** Measuring and word-wrapping live here so they are
//! unit-tested and identical on every Windows version (and under wine).

use crate::gfx::raster::Canvas;

/// Width and height in px of `text` set at `px_size` on one line.
pub fn measure(_text: &str, _px_size: f32) -> (u32, u32) {
    todo!("W3: text::measure")
}

/// Break `text` into lines no wider than `max_width` px (explicit `\n` always breaks).
pub fn wrap(_text: &str, _px_size: f32, _max_width: u32) -> Vec<String> {
    todo!("W3: text::wrap")
}

/// Draw one line with its top-left at (`x`, `y`) in straight-alpha `rgba`.
pub fn draw_text(
    _canvas: &mut Canvas,
    _text: &str,
    _x: i32,
    _y: i32,
    _px_size: f32,
    _rgba: [u8; 4],
) {
    todo!("W3: text::draw_text")
}
