//! Rocky's mind: what he wants to do next, what he says, and what he remembers.
//! **Owned by W2** (together with `pet.rs`, `settings.rs` rules and `assets/content.json`).

pub mod bond;
pub mod brain;
pub mod companion;
pub mod content;
pub mod hotkey;

pub use bond::FriendshipBond;
pub use brain::{Brain, BrainState};
pub use companion::{CompanionEvent, CompanionManager};
pub use content::ContentDb;
pub use hotkey::{HotkeyError, ParsedHotkey, normalize_hotkey, parse_hotkey, to_win32_hotkey};
