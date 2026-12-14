//! Rocky's speech bubble. **Owned by W3.**

use crate::geom::{IRect, IVec2};
use crate::gfx::raster::Canvas;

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
    pub fn screen_rect(&self, _anchor: IVec2, _work: IRect) -> IRect {
        todo!("W3: BubbleImage::screen_rect")
    }
}

/// Render `text` (word-wrapped, `\n` honoured) in a pixel-art bubble at integer `scale`.
pub fn render_bubble(_text: &str, _scale: u32) -> BubbleImage {
    todo!("W3: render_bubble")
}
