//! Xenonite ladder and zipline renderers. **Owned by W3.**

use crate::geom::IRect;
use crate::gfx::raster::Canvas;
use crate::io::Prop;

/// Render `prop` at integer `scale`; returns the canvas and the screen rectangle to show it
/// at (same size as the canvas). Translucent, drawn in Rocky's pixel-art style.
pub fn render_prop(_prop: &Prop, _scale: u32) -> (Canvas, IRect) {
    todo!("W3: render_prop")
}
