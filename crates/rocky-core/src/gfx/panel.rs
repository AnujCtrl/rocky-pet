//! The question / gift panel: layout, hover, hit-testing and the drag ghost.
//! **Owned by W3** (port of `src/rocky_pet/panel_widget.py` and its tests).
//!
//! Layout rules carried over from the Qt panel (including the Issue #2 overflow fix):
//! * Every chip claims the width its whole label needs (plus a pixel of slack for glyph
//!   overhang); a label wider than the panel's content width wraps onto more lines
//!   instead of being clipped or stretching the panel.
//! * Chips sit in a grid of equal-width cells, at most two columns, centred; the column
//!   count drops to one when two cells would not fit. A lone last chip is centred under
//!   the full row above it.
//! * The panel is between [`PANEL_MIN_W_1X`] and [`PANEL_MAX_W_1X`] wide and exactly as
//!   tall as its contents.
//!
//! Geometry is in 1x units and scaled by Rocky's integer scale; text is set at full
//! resolution. The title is wrapped narrower than the panel so it never runs under the
//! close button in the top-right corner.

use crate::anim::{FOOT_BOTTOM_PAD_1X, HEAD_TOP_PAD_1X, TILE_PX};
use crate::geom::{IRect, IVec2};
use crate::gfx::raster::{Canvas, Mask, Rgba};
use crate::gfx::text;
use crate::io::PanelModel;

/// Panel background `#FFFAEB`, slightly translucent.
pub const PANEL_FILL: Rgba = [0xFF, 0xFA, 0xEB, 0xEE];
/// Panel and chip border `#B4A078`.
pub const BORDER: Rgba = [0xB4, 0xA0, 0x78, 0xFF];
/// Title and chip text `#3C321E`.
pub const INK: Rgba = [0x3C, 0x32, 0x1E, 0xFF];
/// Hint text and the idle close cross `#8B7355`.
pub const HINT_INK: Rgba = [0x8B, 0x73, 0x55, 0xFF];
/// Chip fill (Qt: `rgba(255, 240, 200, 220)`).
pub const CHIP_FILL: Rgba = [0xFF, 0xF0, 0xC8, 0xE6];
/// Hovered chip fill (Qt: `rgba(255, 220, 150, 240)`).
pub const CHIP_HOVER_FILL: Rgba = [0xFF, 0xDC, 0x96, 0xF4];
/// Hovered chip border `#8B7355`.
pub const CHIP_HOVER_BORDER: Rgba = [0x8B, 0x73, 0x55, 0xFF];
const SHADOW: Rgba = [0x3C, 0x32, 0x1E, 0x46];

/// Hint shown when the model has none.
pub const DEFAULT_HINT: &str = "Click or drag to Rocky!";

/// Narrowest panel body, 1x (Qt `PANEL_WIDTH` 300 px at 2x).
pub const PANEL_MIN_W_1X: i32 = 150;
/// Widest panel body, 1x (Qt `MAX_PANEL_WIDTH` 420 px at 2x).
pub const PANEL_MAX_W_1X: i32 = 210;
/// Most chip columns.
pub const MAX_COLUMNS: i32 = 2;
const MARGIN: i32 = 8;
const SPACING: i32 = 4;
const CHIP_MIN_W: i32 = 35;
const CHIP_MIN_H: i32 = 16;
/// Chip padding and border in 1x units (Qt: `padding: 4px 10px; border: 2px` at 2x).
pub const CHIP_PAD_X: i32 = 5;
pub const CHIP_PAD_Y: i32 = 2;
pub const CHIP_BORDER: i32 = 1;
const CHIP_SLACK: i32 = 1;
const PANEL_RADIUS: u32 = 6;
/// Chip corner radius, 1x.
pub const CHIP_RADIUS: u32 = 3;
/// Close button edge, 1x.
pub const CLOSE_SIZE: i32 = 7;
const CLOSE_INSET: i32 = 3;
const SHADOW_OFFSET: i32 = 1;
/// Gap between the panel and the screen edge, 1x (Qt `SCREEN_MARGIN` 10 px at 2x).
pub const SCREEN_MARGIN_1X: i32 = 5;
const ANCHOR_GAP_1X: i32 = 4;
const BODY_SPAN_1X: i32 = TILE_PX as i32 - FOOT_BOTTOM_PAD_1X - HEAD_TOP_PAD_1X;

/// Text sizes in 1x units (doubled at 100 % DPI).
pub const TITLE_FONT_1X: f32 = 7.0;
pub const CHIP_FONT_1X: f32 = 6.5;
pub const HINT_FONT_1X: f32 = 5.5;

/// What the cursor is over.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HitTarget {
    /// Chip `i` of the model.
    Chip(usize),
    /// The `x` close button in the top-right corner.
    Close,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ChipBox {
    /// 1x rectangle inside the panel canvas.
    rect: IRect,
    lines: Vec<String>,
}

/// A laid-out panel; re-render it whenever the hovered chip changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PanelView {
    scale: u32,
    /// Panel body (without shadow), 1x.
    body: IRect,
    columns: i32,
    title_lines: Vec<String>,
    title_top: i32,
    chips: Vec<ChipBox>,
    hint_lines: Vec<String>,
    hint_top: i32,
    close: IRect,
}

fn ceil_div(a: i32, b: i32) -> i32 {
    (a + b - 1).div_euclid(b)
}

fn px(font_1x: f32, scale: u32) -> f32 {
    font_1x * scale as f32
}

/// Text block height in 1x units.
fn block_h_1x(lines: usize, font_1x: f32, s: u32) -> i32 {
    ceil_div(
        lines as i32 * text::line_height(px(font_1x, s)) as i32,
        s as i32,
    )
}

fn widest_1x(lines: &[String], font_1x: f32, s: u32) -> i32 {
    let w = lines
        .iter()
        .map(|l| text::measure(l, px(font_1x, s)).0 as i32)
        .max()
        .unwrap_or(0);
    ceil_div(w, s as i32)
}

impl PanelView {
    /// Lay out `model` at integer `scale` (chips wrap into columns that fit the screen).
    pub fn layout(model: &PanelModel, scale: u32) -> Self {
        let s = scale.max(1);
        let si = s as i32;
        let max_item_w = PANEL_MAX_W_1X - 2 * MARGIN;
        let frame_w = 2 * (CHIP_PAD_X + CHIP_BORDER) + CHIP_SLACK;

        // 1. Chips: natural width, wrapping only labels wider than the content width.
        let mut chips: Vec<(i32, i32, Vec<String>)> = model
            .chips
            .iter()
            .map(|chip| {
                let lines = text::wrap(
                    chip.label.trim(),
                    px(CHIP_FONT_1X, s),
                    ((max_item_w - frame_w) * si) as u32,
                );
                let w =
                    (widest_1x(&lines, CHIP_FONT_1X, s) + frame_w).clamp(CHIP_MIN_W, max_item_w);
                let h = (block_h_1x(lines.len(), CHIP_FONT_1X, s) + 2 * (CHIP_PAD_Y + CHIP_BORDER))
                    .max(CHIP_MIN_H);
                (w, h, lines)
            })
            .collect();
        let count = chips.len() as i32;
        let cell_w = chips.iter().map(|c| c.0).max().unwrap_or(0);
        let mut columns = count.clamp(1, MAX_COLUMNS);
        while columns > 1 && columns * cell_w + (columns - 1) * SPACING > max_item_w {
            columns -= 1;
        }
        let grid_w = if count == 0 {
            0
        } else {
            columns * cell_w + (columns - 1) * SPACING
        };

        // 2. Panel width and title.
        let body_w = (grid_w + 2 * MARGIN).clamp(PANEL_MIN_W_1X, PANEL_MAX_W_1X);
        let inner_w = body_w - 2 * MARGIN;
        let title_lines = if model.title.trim().is_empty() {
            Vec::new()
        } else {
            text::wrap(
                model.title.trim(),
                px(TITLE_FONT_1X, s),
                ((inner_w - CLOSE_SIZE - 1) * si) as u32,
            )
        };
        let mut y = MARGIN;
        let title_top = y;
        if !title_lines.is_empty() {
            y += block_h_1x(title_lines.len(), TITLE_FONT_1X, s) + SPACING;
        }
        // Never let the first chip row run under the close button.
        y = y.max(CLOSE_INSET + CLOSE_SIZE + 1);

        // 3. The grid, rows as tall as their tallest chip.
        let grid_left = (body_w - grid_w) / 2;
        let mut boxes = Vec::with_capacity(chips.len());
        for (row_index, row) in chips.chunks_mut(columns as usize).enumerate() {
            let row_h = row.iter().map(|c| c.1).max().unwrap_or(0);
            let lone = row.len() == 1 && columns > 1 && row_index > 0;
            for (col, (_, _, lines)) in row.iter_mut().enumerate() {
                let x = if lone {
                    grid_left + (grid_w - cell_w) / 2
                } else {
                    grid_left + col as i32 * (cell_w + SPACING)
                };
                boxes.push(ChipBox {
                    rect: IRect::from_xywh(x, y, cell_w, row_h),
                    lines: std::mem::take(lines),
                });
            }
            y += row_h + SPACING;
        }

        // 4. Hint under the grid.
        let hint = if model.hint.trim().is_empty() {
            DEFAULT_HINT
        } else {
            model.hint.trim()
        };
        let hint_lines = text::wrap(hint, px(HINT_FONT_1X, s), (inner_w * si) as u32);
        let hint_top = y;
        y += block_h_1x(hint_lines.len(), HINT_FONT_1X, s);
        let body_h = y + MARGIN;

        Self {
            scale: s,
            body: IRect::new(0, 0, body_w, body_h),
            columns,
            title_lines,
            title_top,
            chips: boxes,
            hint_lines,
            hint_top,
            close: IRect::from_xywh(
                body_w - CLOSE_INSET - CLOSE_SIZE,
                CLOSE_INSET,
                CLOSE_SIZE,
                CLOSE_SIZE,
            ),
        }
    }

    /// Canvas size in px.
    pub fn size(&self) -> IVec2 {
        let s = self.scale as i32;
        IVec2::new(
            (self.body.width() + SHADOW_OFFSET) * s,
            (self.body.height() + SHADOW_OFFSET) * s,
        )
    }

    /// The integer scale this panel was laid out at.
    pub fn scale(&self) -> u32 {
        self.scale
    }

    /// Chip columns in the grid (1 or 2).
    pub fn columns(&self) -> usize {
        self.columns as usize
    }

    /// Number of chips.
    pub fn chip_count(&self) -> usize {
        self.chips.len()
    }

    /// The title as wrapped.
    pub fn title_lines(&self) -> &[String] {
        &self.title_lines
    }

    /// Chip `index`'s label as wrapped (one entry unless it needed wrapping).
    pub fn chip_lines(&self, index: usize) -> Option<&[String]> {
        self.chips.get(index).map(|c| c.lines.as_slice())
    }

    /// The hint as wrapped.
    pub fn hint_lines(&self) -> &[String] {
        &self.hint_lines
    }

    /// Canvas-local rectangle of the panel body (the shadow lies outside it).
    pub fn body_rect(&self) -> IRect {
        self.scaled(self.body)
    }

    /// Canvas-local rectangle of the close button.
    pub fn close_rect(&self) -> IRect {
        self.scaled(self.close)
    }

    /// Canvas-local rectangle of the content area (body minus margins): every chip lies
    /// inside it.
    pub fn content_rect(&self) -> IRect {
        self.scaled(self.body.inflate(-MARGIN, -MARGIN))
    }

    fn scaled(&self, r: IRect) -> IRect {
        let s = self.scale as i32;
        IRect::new(r.left * s, r.top * s, r.right * s, r.bottom * s)
    }

    /// Draw the panel into `canvas` (reset to `size()`), highlighting chip `hover`.
    pub fn render(&self, hover: Option<usize>, canvas: &mut Canvas) {
        self.render_target(hover.map(HitTarget::Chip), canvas);
    }

    /// Like [`PanelView::render`], but can also highlight the close button.
    pub fn render_target(&self, hover: Option<HitTarget>, canvas: &mut Canvas) {
        let s = self.scale;
        let si = s as i32;
        let size_1x = IVec2::new(
            self.body.width() + SHADOW_OFFSET,
            self.body.height() + SHADOW_OFFSET,
        );
        let mut small = Canvas::new(size_1x.x as u32, size_1x.y as u32);
        let mut shape = Mask::new(small.w, small.h);
        shape.fill_rounded_rect(self.body, PANEL_RADIUS);
        let edge = shape.outline();
        let mut inside = shape.clone();
        inside.subtract(&edge);
        let mut shadow = shape.shifted(IVec2::new(SHADOW_OFFSET, SHADOW_OFFSET));
        shadow.subtract(&shape);
        shadow.paint(&mut small, IVec2::ZERO, SHADOW);
        inside.paint(&mut small, IVec2::ZERO, PANEL_FILL);
        edge.paint(&mut small, IVec2::ZERO, BORDER);
        for (i, chip) in self.chips.iter().enumerate() {
            draw_chip_1x(&mut small, chip.rect, hover == Some(HitTarget::Chip(i)));
        }
        draw_close_1x(&mut small, self.close, hover == Some(HitTarget::Close));

        canvas.reset(small.w * s, small.h * s);
        canvas.blit_scaled(&small, IVec2::ZERO, s);

        let tpx = px(TITLE_FONT_1X, s);
        let tlh = text::line_height(tpx) as i32;
        for (i, line) in self.title_lines.iter().enumerate() {
            text::draw_text(
                canvas,
                line,
                MARGIN * si,
                self.title_top * si + i as i32 * tlh,
                tpx,
                INK,
            );
        }
        for chip in &self.chips {
            draw_chip_text(canvas, &self.scaled(chip.rect), &chip.lines, s);
        }
        let hpx = px(HINT_FONT_1X, s);
        let hlh = text::line_height(hpx) as i32;
        for (i, line) in self.hint_lines.iter().enumerate() {
            text::draw_text_centered(
                canvas,
                line,
                0,
                self.body.width() * si,
                self.hint_top * si + i as i32 * hlh,
                hpx,
                HINT_INK,
            );
        }
    }

    /// The chip under canvas-local point `p`.
    pub fn hit(&self, p: IVec2) -> Option<usize> {
        match self.hit_target(p) {
            Some(HitTarget::Chip(i)) => Some(i),
            _ => None,
        }
    }

    /// The chip or close button under canvas-local point `p`. The close button's hit area
    /// is one 1x unit larger than it looks, so it is easy to hit.
    pub fn hit_target(&self, p: IVec2) -> Option<HitTarget> {
        let s = self.scale as i32;
        if self.close_rect().inflate(s, s).contains(p) {
            return Some(HitTarget::Close);
        }
        (0..self.chips.len())
            .find(|&i| self.chip_rect(i).is_some_and(|r| r.contains(p)))
            .map(HitTarget::Chip)
    }

    /// Canvas-local rectangle of chip `index`.
    pub fn chip_rect(&self, index: usize) -> Option<IRect> {
        self.chips.get(index).map(|c| self.scaled(c.rect))
    }

    /// The translucent chip image that follows the cursor while dragging chip `index`.
    /// It is the hovered chip with a drop shadow, at about 80 % opacity; empty for an
    /// unknown index.
    pub fn render_ghost(&self, index: usize) -> Canvas {
        let Some(chip) = self.chips.get(index) else {
            return Canvas::default();
        };
        let s = self.scale;
        let (w, h) = (chip.rect.width(), chip.rect.height());
        let mut small = Canvas::new((w + SHADOW_OFFSET) as u32, (h + SHADOW_OFFSET) as u32);
        let mut shape = Mask::new(small.w, small.h);
        shape.fill_rounded_rect(IRect::new(0, 0, w, h), CHIP_RADIUS);
        let mut shadow = shape.shifted(IVec2::new(SHADOW_OFFSET, SHADOW_OFFSET));
        shadow.subtract(&shape);
        shadow.paint(&mut small, IVec2::ZERO, SHADOW);
        draw_chip_1x(&mut small, IRect::new(0, 0, w, h), true);
        let mut canvas = small.scaled(s);
        let r = IRect::new(0, 0, w * s as i32, h * s as i32);
        draw_chip_text(&mut canvas, &r, &chip.lines, s);
        canvas.fade(205);
        canvas
    }

    /// Screen rectangle for the panel window: placed against `anchor`, kept inside `work`.
    ///
    /// Centred on `anchor.x` just above `anchor` (the point above Rocky's head); if it
    /// would poke above the work area it goes below Rocky's feet instead. Finally it is
    /// kept [`SCREEN_MARGIN_1X`] (scaled) inside `work`, pinned to the top-left when it is
    /// bigger than the screen.
    pub fn screen_rect(&self, anchor: IVec2, work: IRect) -> IRect {
        let s = self.scale as i32;
        let size = self.size();
        let m = SCREEN_MARGIN_1X * s;
        let gap = ANCHOR_GAP_1X * s;
        let mut area = work.inflate(-m, -m);
        if area.is_empty() {
            area = work;
        }
        let above = anchor.y - gap - size.y;
        let top = if above >= area.top {
            above
        } else {
            anchor.y + BODY_SPAN_1X * s + gap
        };
        IRect::from_xywh(anchor.x - size.x / 2, top, size.x, size.y).clamp_inside(&area)
    }
}

fn draw_chip_1x(canvas: &mut Canvas, r: IRect, hover: bool) {
    let (fill, border) = if hover {
        (CHIP_HOVER_FILL, CHIP_HOVER_BORDER)
    } else {
        (CHIP_FILL, BORDER)
    };
    let mut shape = Mask::new(canvas.w, canvas.h);
    shape.fill_rounded_rect(r, CHIP_RADIUS);
    let edge = shape.outline();
    let mut inside = shape;
    inside.subtract(&edge);
    inside.paint(canvas, IVec2::ZERO, fill);
    edge.paint(canvas, IVec2::ZERO, border);
    // A one-pixel highlight along the top inner edge gives the chip a pixel-art bevel.
    let bevel: Rgba = [0xFF, 0xFF, 0xF4, if hover { 0xB0 } else { 0x90 }];
    let y = r.top + CHIP_BORDER;
    for x in r.left + CHIP_BORDER + 1..r.right - CHIP_BORDER - 1 {
        if inside.get(x, y) {
            canvas.blend_rgba(x, y, bevel, 255);
        }
    }
}

fn draw_close_1x(canvas: &mut Canvas, r: IRect, hover: bool) {
    if hover {
        canvas.rounded_rect(r, 2, CHIP_HOVER_FILL, Some(CHIP_HOVER_BORDER));
    }
    let ink = if hover { INK } else { HINT_INK };
    let (a, b) = (r.left + 2, r.right - 3);
    let (t, u) = (r.top + 2, r.bottom - 3);
    canvas.draw_line(IVec2::new(a, t), IVec2::new(b, u), ink);
    canvas.draw_line(IVec2::new(b, t), IVec2::new(a, u), ink);
}

fn draw_chip_text(canvas: &mut Canvas, r: &IRect, lines: &[String], s: u32) {
    let cpx = px(CHIP_FONT_1X, s);
    let lh = text::line_height(cpx) as i32;
    let block = lh * lines.len() as i32;
    let top = r.top + (r.height() - block) / 2;
    for (i, line) in lines.iter().enumerate() {
        text::draw_text_centered(
            canvas,
            line,
            r.left,
            r.width(),
            top + i as i32 * lh,
            cpx,
            INK,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::io::ChipItem;

    fn model(chips: &[&str]) -> PanelModel {
        PanelModel {
            title: "What is your favourite?".into(),
            hint: String::new(),
            chips: chips.iter().map(|c| ChipItem::new(*c, "")).collect(),
            anchor: IVec2::new(500, 500),
        }
    }

    #[test]
    fn default_hint_and_close_button() {
        let v = PanelView::layout(&model(&["Yes", "No"]), 2);
        assert_eq!(v.hint_lines(), [DEFAULT_HINT]);
        let c = v.close_rect();
        assert_eq!(
            v.hit_target(IVec2::new(c.left + 1, c.top + 1)),
            Some(HitTarget::Close)
        );
        assert_eq!(v.hit(IVec2::new(c.left + 1, c.top + 1)), None);
    }
}
