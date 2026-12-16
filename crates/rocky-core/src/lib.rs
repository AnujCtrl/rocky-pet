//! `rocky-core`: everything in RockyPet that does not touch Win32.
//!
//! The Windows shell (`crates/rocky-pet`) feeds [`Input`]s into a [`Pet`] and applies the
//! [`Output`]s it gets back (see [`io`] for the protocol). Everything visual is rendered
//! here into premultiplied-BGRA [`gfx::Canvas`]es and everything audible is mixed here by
//! [`audio::Mixer`], so the whole app except the OS glue is unit-tested on Linux.
//!
//! FROZEN in Phase 0: this file, the crate manifest, [`geom`], [`anim`], [`io`] and
//! [`assets`]. Module ownership for the parallel phase:
//!
//! | Module | Owner |
//! |---|---|
//! | [`body`] (physics, floor walker, free roam, drag/throw, ladder, zipline) | W1 |
//! | [`mind`], [`pet`] (the facade), [`settings`] defaults and rules, `assets/content.json` | W2 |
//! | [`gfx`] (sprites, raster, text, bubble, panel, props), [`audio`] (WAV + mixer) | W3 |
//! | `crates/rocky-pet` (the Win32 shell, installer, CI) | W4 |

#![deny(unsafe_code)]

pub mod anim;
pub mod assets;
pub mod audio;
pub mod body;
pub mod geom;
pub mod gfx;
pub mod io;
pub mod mind;
pub mod pet;
pub mod settings;
pub mod update;

pub use anim::{
    AnimClock, AnimKey, AnimState, Direction, FOOT_BOTTOM_PAD_1X, HEAD_TOP_PAD_1X, Sound, TILE_PX,
    ZIP_GRIP_ROW_1X,
};
pub use audio::Mixer;
pub use geom::{IRect, IVec2, Monitor, Vec2};
pub use gfx::{Canvas, Frame, Sprites};
pub use io::{BondData, ChipItem, Input, MenuCmd, Output, PanelModel, PersistedState, Prop};
pub use mind::activities::{
    ActivityKind, ActivityPhase, ActivityProp, ActivityScene, CarriedItem, HatchState,
};
pub use pet::Pet;
pub use settings::Settings;
pub use update::UpdateNews;

/// The crate version, e.g. for `RockyPet.exe --version` and the tray tooltip.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
