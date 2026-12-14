//! The question / gift panel: layout, hover, hit-testing and the drag ghost.
//! **Owned by W3** (port of `src/rocky_pet/panel_widget.py` and its 25 tests).

use crate::geom::{IRect, IVec2};
use crate::gfx::raster::Canvas;
use crate::io::PanelModel;

/// A laid-out panel; re-render it whenever the hovered chip changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PanelView {
    // W3: replace with the real layout (chip rects, wrapped title, ...).
    _todo: (),
}

impl PanelView {
    /// Lay out `model` at integer `scale` (chips wrap into columns that fit the screen).
    pub fn layout(_model: &PanelModel, _scale: u32) -> Self {
        todo!("W3: PanelView::layout")
    }

    /// Canvas size in px.
    pub fn size(&self) -> IVec2 {
        todo!("W3: PanelView::size")
    }

    /// Draw the panel into `canvas` (reset to `size()`), highlighting chip `hover`.
    pub fn render(&self, _hover: Option<usize>, _canvas: &mut Canvas) {
        todo!("W3: PanelView::render")
    }

    /// The chip under canvas-local point `p`.
    pub fn hit(&self, _p: IVec2) -> Option<usize> {
        todo!("W3: PanelView::hit")
    }

    /// Canvas-local rectangle of chip `index`.
    pub fn chip_rect(&self, _index: usize) -> Option<IRect> {
        todo!("W3: PanelView::chip_rect")
    }

    /// The translucent chip image that follows the cursor while dragging chip `index`.
    pub fn render_ghost(&self, _index: usize) -> Canvas {
        todo!("W3: PanelView::render_ghost")
    }

    /// Screen rectangle for the panel window: placed against `anchor`, kept inside `work`.
    pub fn screen_rect(&self, _anchor: IVec2, _work: IRect) -> IRect {
        todo!("W3: PanelView::screen_rect")
    }
}
