//! Rocky's speech bubble. **Owned by W3.**
//!
//! A warm parchment box with stepped pixel-art corners, a pointer tail and a soft drop
//! shadow, drawn at 1x and scaled by Rocky's integer scale; the text is set at the full
//! resolution on top so it stays crisp. The box and the tail are unioned into one
//! [`Mask`] before the border is traced, so the border runs around the combined outline
//! with no line across the tail's base.
//!
//! Two ways to use it:
//! * [`render_bubble`] + [`BubbleImage::screen_rect`]: tail centred and pointing down;
//!   the rect is clamped into the work area (the tip may then miss the anchor).
//! * [`place_bubble`]: also picks the tail's x offset so the tip lands exactly on the
//!   anchor even when the box is pushed sideways, and flips the bubble *below* Rocky
//!   (tail pointing up at his feet) when there is no room above his head.

use crate::anim::{FOOT_BOTTOM_PAD_1X, HEAD_TOP_PAD_1X, TILE_PX};
use crate::geom::{IRect, IVec2};
use crate::gfx::raster::{Canvas, Mask, Rgba};
use crate::gfx::text;

/// Bubble fill: parchment `#FFFAEB`, very slightly translucent.
pub const FILL: Rgba = [0xFF, 0xFA, 0xEB, 0xF4];
/// Border `#B4A078`.
pub const BORDER: Rgba = [0xB4, 0xA0, 0x78, 0xFF];
/// Text `#3C321E`.
pub const INK: Rgba = [0x3C, 0x32, 0x1E, 0xFF];
/// Drop shadow, one 1x pixel down and right.
pub const SHADOW: Rgba = [0x3C, 0x32, 0x1E, 0x46];

/// Text size in 1x units (15 px at 2x, i.e. ~11 pt at 100 % DPI like the Qt bubble).
pub const FONT_1X: f32 = 7.5;
/// Widest line of text, 1x (the Qt bubble's 280 px MAX_WIDTH at 2x, minus padding).
pub const MAX_TEXT_W_1X: u32 = 128;
const PAD_X: i32 = 6;
const PAD_Y: i32 = 4;
const BORDER_W: i32 = 1;
const MIN_BODY_W: i32 = 30;
const MIN_BODY_H: i32 = 16;
const RADIUS: u32 = 4;
/// Tail height and half-width at its base, 1x.
pub const TAIL_H_1X: i32 = 6;
const TAIL_HALF: i32 = 5;
const SHADOW_OFFSET: i32 = 1;
/// Head-anchor to feet distance in a 1x tile: a flipped bubble points here.
pub const ROCKY_BODY_SPAN_1X: i32 = TILE_PX as i32 - FOOT_BOTTOM_PAD_1X - HEAD_TOP_PAD_1X;
const FLIP_GAP_1X: i32 = 2;

/// A rendered bubble and where its tail tip is inside the canvas.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BubbleImage {
    pub canvas: Canvas,
    /// The canvas pixel that must land on `Output::ShowBubble::anchor`.
    pub tail_tip: IVec2,
}

impl BubbleImage {
    /// Screen rectangle for the bubble window: tail tip on `anchor`, then shifted to stay
    /// inside `work` (the tail moves along the body if needed).
    ///
    /// This keeps the already-rendered tail; use [`place_bubble`] to re-render the tail at
    /// the right offset (and flip it) so the tip always reaches the anchor.
    pub fn screen_rect(&self, anchor: IVec2, work: IRect) -> IRect {
        IRect::from_pos_size(anchor - self.tail_tip, self.canvas.size()).clamp_inside(&work)
    }
}

/// Where the tail sits: its tip column in 1x units from the body's left edge, and whether
/// it points up (bubble below the anchor) or down (bubble above it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tail {
    pub x_1x: i32,
    pub up: bool,
}

/// The text layout and 1x body size of a bubble (independent of the tail).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BubbleLayout {
    pub scale: u32,
    pub lines: Vec<String>,
    /// Body size in 1x units (without tail and shadow).
    pub body_w: i32,
    pub body_h: i32,
    text_h: i32,
}

impl BubbleLayout {
    pub fn new(text: &str, scale: u32) -> Self {
        let s = scale.max(1);
        let px = font_px(s);
        let lines = text::wrap(text.trim(), px, MAX_TEXT_W_1X * s);
        let lh = text::line_height(px) as i32;
        let text_w = lines
            .iter()
            .map(|l| text::measure(l, px).0 as i32)
            .max()
            .unwrap_or(0);
        let text_h = lh * lines.len() as i32;
        let frame = 2 * (PAD_X + BORDER_W);
        Self {
            scale: s,
            body_w: (ceil_div(text_w, s as i32) + frame).max(MIN_BODY_W),
            body_h: (ceil_div(text_h, s as i32) + 2 * (PAD_Y + BORDER_W)).max(MIN_BODY_H),
            lines,
            text_h,
        }
    }

    /// Canvas size in px (body + tail + shadow, scaled).
    pub fn canvas_size(&self) -> IVec2 {
        let s = self.scale as i32;
        IVec2::new(
            (self.body_w + SHADOW_OFFSET) * s,
            (self.body_h + TAIL_H_1X + SHADOW_OFFSET) * s,
        )
    }

    /// Allowed tail columns (1x): clear of the rounded corners.
    pub fn tail_range(&self) -> (i32, i32) {
        let lo = RADIUS as i32 + TAIL_HALF + 1;
        let hi = self.body_w - 1 - lo;
        (lo, hi.max(lo))
    }

    /// The centred tail.
    pub fn centered_tail(&self, up: bool) -> Tail {
        Tail {
            x_1x: self.body_w / 2,
            up,
        }
    }

    /// The tail tip pixel in canvas px for `tail`.
    pub fn tail_tip(&self, tail: Tail) -> IVec2 {
        let s = self.scale as i32;
        let x = self.clamp_tail(tail.x_1x) * s + s / 2;
        let y = if tail.up {
            0
        } else {
            (self.body_h + TAIL_H_1X) * s - 1
        };
        IVec2::new(x, y)
    }

    fn clamp_tail(&self, x: i32) -> i32 {
        let (lo, hi) = self.tail_range();
        x.clamp(lo, hi)
    }

    /// The bubble's 1x shape: body + tail, in a canvas with room for the shadow.
    fn shape(&self, tail: Tail) -> Mask {
        let w = self.body_w + SHADOW_OFFSET;
        let h = self.body_h + TAIL_H_1X + SHADOW_OFFSET;
        let mut mask = Mask::new(w as u32, h as u32);
        let body_top = if tail.up { TAIL_H_1X } else { 0 };
        mask.fill_rounded_rect(
            IRect::from_xywh(0, body_top, self.body_w, self.body_h),
            RADIUS,
        );
        let tx = self.clamp_tail(tail.x_1x);
        for k in 0..TAIL_H_1X {
            let hw = TAIL_HALF * (TAIL_H_1X - 1 - k) / (TAIL_H_1X - 1);
            let y = if tail.up {
                TAIL_H_1X - 1 - k
            } else {
                self.body_h + k
            };
            mask.fill_span(y, tx - hw, tx + hw + 1);
        }
        mask
    }

    /// Draw the bubble with `tail`.
    pub fn render(&self, tail: Tail) -> BubbleImage {
        let s = self.scale;
        let si = s as i32;
        let shape = self.shape(tail);
        let edge = shape.outline();
        let mut inside = shape.clone();
        inside.subtract(&edge);
        let mut shadow = shape.shifted(IVec2::new(SHADOW_OFFSET, SHADOW_OFFSET));
        shadow.subtract(&shape);

        let mut small = Canvas::new(shape.w, shape.h);
        shadow.paint(&mut small, IVec2::ZERO, SHADOW);
        inside.paint(&mut small, IVec2::ZERO, FILL);
        edge.paint(&mut small, IVec2::ZERO, BORDER);
        let mut canvas = small.scaled(s);

        let px = font_px(s);
        let lh = text::line_height(px) as i32;
        let body_top = if tail.up { TAIL_H_1X } else { 0 };
        let inner_x = (BORDER_W + PAD_X) * si;
        let inner_w = (self.body_w - 2 * (BORDER_W + PAD_X)) * si;
        let inner_h = (self.body_h - 2 * (BORDER_W + PAD_Y)) * si;
        let top = (body_top + BORDER_W + PAD_Y) * si + (inner_h - self.text_h) / 2;
        for (i, line) in self.lines.iter().enumerate() {
            text::draw_text_centered(
                &mut canvas,
                line,
                inner_x,
                inner_w,
                top + i as i32 * lh,
                px,
                INK,
            );
        }
        BubbleImage {
            canvas,
            tail_tip: self.tail_tip(tail),
        }
    }
}

fn font_px(scale: u32) -> f32 {
    FONT_1X * scale as f32
}

fn ceil_div(a: i32, b: i32) -> i32 {
    (a + b - 1).div_euclid(b)
}

/// Render `text` (word-wrapped, `\n` honoured) in a pixel-art bubble at integer `scale`.
///
/// The tail is centred and points down; `tail_tip` is its lowest pixel.
pub fn render_bubble(text: &str, scale: u32) -> BubbleImage {
    let layout = BubbleLayout::new(text, scale);
    layout.render(layout.centered_tail(false))
}

/// A bubble rendered for a specific spot on screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlacedBubble {
    pub image: BubbleImage,
    /// Where to show the window (same size as `image.canvas`), inside `work` when it fits.
    pub rect: IRect,
    /// True when the bubble sits below Rocky with its tail pointing up.
    pub tail_up: bool,
}

/// Render `text` for a bubble whose tail points at `anchor` (Rocky's
/// [`crate::anim::head_anchor`]) and place it inside `work`.
///
/// * Normally the bubble sits above the anchor, tail down, centred on it.
/// * Pushed sideways by a screen edge, the tail slides along the body so its tip still
///   lands exactly on `anchor.x` (as far as the rounded corners allow).
/// * With no room above (Rocky near the top of the screen), it flips below him: tail up,
///   pointing at his feet ([`ROCKY_BODY_SPAN_1X`] below the head anchor).
pub fn place_bubble(text: &str, scale: u32, anchor: IVec2, work: IRect) -> PlacedBubble {
    let span = ROCKY_BODY_SPAN_1X * scale.max(1) as i32;
    place_bubble_over(text, scale, anchor, span, work)
}

/// [`place_bubble`] for an anchor higher than his head (because he raises his claws): his
/// feet are `span` px below it, and that is where a flipped bubble goes.
pub fn place_bubble_over(
    text: &str,
    scale: u32,
    anchor: IVec2,
    span: i32,
    work: IRect,
) -> PlacedBubble {
    let layout = BubbleLayout::new(text, scale);
    let s = layout.scale as i32;
    let size = layout.canvas_size();

    let down_top = anchor.y - layout.tail_tip(layout.centered_tail(false)).y;
    let feet = IVec2::new(anchor.x, anchor.y + span + FLIP_GAP_1X * s);
    let room_above = down_top - work.top;
    let room_below = work.bottom - (feet.y + size.y);
    let up = room_above < 0 && room_below > room_above;
    let target = if up { feet } else { anchor };
    let top = if up { feet.y } else { down_top };

    // Centre the body on the target, then keep it on screen.
    let mut left = target.x - layout.body_w * s / 2;
    left = clamp_low(left, work.left, work.right - size.x);
    let (lo, hi) = layout.tail_range();
    let col = (target.x - left).div_euclid(s);
    let x_1x = col.clamp(lo, hi);
    let tail = Tail { x_1x, up };
    let mut tip = layout.tail_tip(tail);
    if col == x_1x {
        // The tip column is `s` px wide: report the pixel of it that is on the target.
        tip.x = target.x - left;
    } else {
        // Stopped by a rounded corner: move the box instead, if it still fits on screen.
        let exact = target.x - tip.x;
        if exact >= work.left && exact + size.x <= work.right {
            left = exact;
        }
    }
    let rect = IRect::from_xywh(left, top, size.x, size.y).clamp_inside(&work);
    let mut image = layout.render(tail);
    image.tail_tip = tip;
    PlacedBubble {
        image,
        rect,
        tail_up: up,
    }
}

/// Clamp into `[low, high]`; an empty range prefers `low`.
fn clamp_low(v: i32, low: i32, high: i32) -> i32 {
    v.min(high).max(low)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn body_span_is_head_to_feet() {
        assert_eq!(ROCKY_BODY_SPAN_1X, 44);
    }

    #[test]
    fn tail_tip_is_on_an_opaque_pixel() {
        for s in 1..=4 {
            let b = render_bubble("Amaze!", s);
            assert!(b.canvas.alpha(b.tail_tip.x, b.tail_tip.y) > 0, "scale {s}");
            assert_eq!(b.tail_tip.y, b.canvas.h as i32 - 1 - s as i32);
        }
    }
}
