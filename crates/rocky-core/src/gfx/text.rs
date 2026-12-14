//! Text layout and rasterisation with `ab_glyph` and the embedded Noto Sans subset
//! (`assets::FONT_TTF`). **Owned by W3.** Measuring and word-wrapping live here so they are
//! unit-tested and identical on every Windows version (and under wine).
//!
//! The baseline sits on a whole pixel; glyphs keep their fractional x positions (rounding
//! each origin made spacing visibly uneven, e.g. "Wh eee"), and the line's start is a
//! whole pixel. [`measure`], [`wrap`] and [`draw_text`] share one layout routine, so text measured to
//! fit a box always draws inside it: the measured width covers both the advance and the
//! ink (glyph overhang), and a negative left bearing shifts the line right instead of
//! leaking out of the box.

use std::sync::OnceLock;

use ab_glyph::{Font, FontRef, Glyph, GlyphId, PxScale, ScaleFont, point};

use crate::assets::FONT_TTF;
use crate::gfx::raster::{Canvas, Rgba};

fn font() -> &'static FontRef<'static> {
    static FONT: OnceLock<FontRef<'static>> = OnceLock::new();
    FONT.get_or_init(|| FontRef::try_from_slice(FONT_TTF).expect("embedded font parses"))
}

/// Pixel height of one line of text at `px_size` (ascent + descent + line gap, rounded up).
pub fn line_height(px_size: f32) -> u32 {
    let f = font().as_scaled(PxScale::from(sanitize(px_size)));
    (f.ascent() - f.descent() + f.line_gap()).ceil().max(1.0) as u32
}

/// Distance from the top of a line box to its baseline at `px_size`, in whole pixels.
pub fn baseline(px_size: f32) -> i32 {
    let f = font().as_scaled(PxScale::from(sanitize(px_size)));
    (f.ascent() + f.line_gap() * 0.5).round() as i32
}

fn sanitize(px_size: f32) -> f32 {
    if px_size.is_finite() {
        px_size.clamp(1.0, 512.0)
    } else {
        12.0
    }
}

/// One laid-out line: positioned glyphs plus the horizontal extent of advance and ink.
struct Line {
    glyphs: Vec<Glyph>,
    /// Leftmost ink x (may be negative for a glyph with a negative left bearing).
    ink_min: i32,
    /// One past the rightmost covered pixel: max(advance, ink).
    right: i32,
}

impl Line {
    /// Pixels the line needs: from min(0, ink) to max(advance, ink).
    fn width(&self) -> u32 {
        (self.right - self.ink_min.min(0)).max(0) as u32
    }
}

fn glyph_for(c: char) -> GlyphId {
    let f = font();
    let id = f.glyph_id(c);
    if id.0 != 0 {
        return id;
    }
    // Not in the Latin subset (emoji, CJK, ...): show a '?' rather than a tofu box.
    f.glyph_id('?')
}

fn lay_out(text: &str, px_size: f32) -> Line {
    let px = sanitize(px_size);
    let scale = PxScale::from(px);
    let f = font().as_scaled(scale);
    let base = baseline(px) as f32;
    let mut glyphs = Vec::with_capacity(text.len());
    let (mut caret, mut ink_min, mut right) = (0.0f32, 0i32, 0i32);
    let mut prev: Option<GlyphId> = None;
    for c in text.chars() {
        let c = match c {
            '\t' => ' ',
            c if c.is_control() => continue,
            c => c,
        };
        let id = glyph_for(c);
        if let Some(p) = prev {
            caret += f.kern(p, id);
        }
        let glyph = id.with_scale_and_position(scale, point(caret, base));
        if let Some(outlined) = font().outline_glyph(glyph.clone()) {
            let b = outlined.px_bounds();
            ink_min = ink_min.min(b.min.x.floor() as i32);
            right = right.max(b.max.x.ceil() as i32);
        }
        caret += f.h_advance(id);
        glyphs.push(glyph);
        prev = Some(id);
    }
    right = right.max(caret.ceil() as i32);
    Line {
        glyphs,
        ink_min,
        right,
    }
}

fn line_width(text: &str, px_size: f32) -> u32 {
    lay_out(text, px_size).width()
}

/// Width and height in px of `text` set at `px_size` on one line.
///
/// Text containing `\n` is measured as its lines stacked: the widest line by
/// `lines * line_height`.
pub fn measure(text: &str, px_size: f32) -> (u32, u32) {
    let mut w = 0;
    let mut n = 0;
    for line in text.split('\n') {
        w = w.max(line_width(line, px_size));
        n += 1;
    }
    (w, n * line_height(px_size))
}

/// Break `text` into lines no wider than `max_width` px (explicit `\n` always breaks).
///
/// Words are split on whitespace and greedily packed; runs of spaces collapse to one. A
/// single word wider than `max_width` is broken between characters (at least one
/// character per line, so this always terminates). Empty paragraphs stay as empty lines.
pub fn wrap(text: &str, px_size: f32, max_width: u32) -> Vec<String> {
    let mut lines = Vec::new();
    for para in text.split('\n') {
        let mut line = String::new();
        for word in para.split_whitespace() {
            let candidate = if line.is_empty() {
                word.to_owned()
            } else {
                format!("{line} {word}")
            };
            if line_width(&candidate, px_size) <= max_width {
                line = candidate;
                continue;
            }
            if !line.is_empty() {
                lines.push(std::mem::take(&mut line));
            }
            if line_width(word, px_size) <= max_width {
                line = word.to_owned();
                continue;
            }
            // Hard-break an over-long word.
            for c in word.chars() {
                let mut next = line.clone();
                next.push(c);
                if !line.is_empty() && line_width(&next, px_size) > max_width {
                    lines.push(std::mem::take(&mut line));
                    line.push(c);
                } else {
                    line = next;
                }
            }
        }
        lines.push(line);
    }
    lines
}

/// Draw one line with its top-left at (`x`, `y`) in straight-alpha `rgba`.
///
/// `y` is the top of the line box ([`line_height`] tall). Text containing `\n` draws its
/// lines one under the other.
pub fn draw_text(canvas: &mut Canvas, text: &str, x: i32, y: i32, px_size: f32, rgba: [u8; 4]) {
    let lh = line_height(px_size) as i32;
    for (i, line) in text.split('\n').enumerate() {
        draw_line(canvas, line, x, y + i as i32 * lh, px_size, rgba);
    }
}

fn draw_line(canvas: &mut Canvas, text: &str, x: i32, y: i32, px_size: f32, rgba: Rgba) {
    if rgba[3] == 0 || text.is_empty() {
        return;
    }
    let line = lay_out(text, px_size);
    let shift = -line.ink_min.min(0);
    for glyph in line.glyphs {
        let Some(outlined) = font().outline_glyph(glyph) else {
            continue;
        };
        let b = outlined.px_bounds();
        let (ox, oy) = (x + shift + b.min.x as i32, y + b.min.y as i32);
        outlined.draw(|gx, gy, c| {
            let cov = (c.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            canvas.blend_rgba(ox + gx as i32, oy + gy as i32, rgba, cov);
        });
    }
}

/// Draw `text` (one line) horizontally centred in the span `x..x + width`.
pub fn draw_text_centered(
    canvas: &mut Canvas,
    text: &str,
    x: i32,
    width: i32,
    y: i32,
    px_size: f32,
    rgba: Rgba,
) {
    let w = line_width(text, px_size) as i32;
    draw_line(canvas, text, x + (width - w) / 2, y, px_size, rgba);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measure_grows_with_text_and_size() {
        let (w1, h1) = measure("Rocky", 14.0);
        let (w2, _) = measure("Rocky Rocky", 14.0);
        let (w3, h3) = measure("Rocky", 28.0);
        assert!(w1 > 20 && w2 > w1 && w3 > w1);
        assert!(h3 > h1 && h1 >= 14);
        assert_eq!(measure("", 14.0).0, 0);
    }

    #[test]
    fn wrap_breaks_long_words_and_terminates() {
        let lines = wrap("Amaze amaze amaze", 14.0, 1);
        assert!(lines.iter().all(|l| l.chars().count() == 1));
        assert_eq!(lines.concat(), "Amazeamazeamaze");
    }

    #[test]
    fn missing_glyphs_fall_back_to_question_mark() {
        assert_eq!(measure("\u{1F680}", 14.0), measure("?", 14.0));
    }
}
