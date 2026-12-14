//! Everything Rocky's windows show, rendered into premultiplied BGRA [`Canvas`]es.
//! **Owned by W3.**
//!
//! The shell copies a `Canvas` into a top-down 32-bpp DIB section and calls
//! `UpdateLayeredWindow(ULW_ALPHA)`; pixels with alpha 0 are click-through. UI is drawn at
//! 1x in a pixel-art style and scaled by the same integer factor as Rocky.
//!
//! | Module | Draws |
//! |---|---|
//! | [`sprites`] | Rocky: 162 decoded 1x frames, N x nearest blit, drop-hover glow |
//! | [`raster`] | the [`Canvas`] and pixel-art primitives |
//! | [`text`] | measuring, wrapping and drawing Noto Sans text |
//! | [`bubble`] | the speech bubble (with tail placement and flipping) |
//! | [`panel`] | the question / gift panel, hit-testing and the drag ghost |
//! | [`props_view`] | the Xenonite ladder and zipline |
//! | [`ship`] | Rocky's ship *Blip-A*: the app window with its trophy shelf |

pub mod bubble;
pub mod panel;
pub mod props_view;
pub mod raster;
pub mod ship;
pub mod sprites;
pub mod text;

pub use bubble::{BubbleImage, PlacedBubble, place_bubble, render_bubble};
pub use panel::{HitTarget, PanelView};
pub use props_view::render_prop;
pub use raster::Canvas;
pub use ship::{ShipHit, ShipView};
pub use sprites::{Frame, Sprites, render_rocky, render_rocky_fx, render_rocky_glow};
