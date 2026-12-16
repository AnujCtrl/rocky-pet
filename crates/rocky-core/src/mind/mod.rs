//! Rocky's mind: what he wants to do next, what he says, and what he remembers.
//! **Owned by W2** (together with `pet.rs`, `settings.rs` rules and `assets/content.json`).

pub mod activities;
pub mod bond;
pub mod brain;
pub mod companion;
pub mod content;
pub mod hotkey;
pub mod updates;

pub use activities::{
    ActivityKind, ActivityPhase, ActivityProp, ActivityScene, CarriedItem, HatchSite, HatchState,
};
pub use bond::{BondOutcome, FriendshipBond};
pub use brain::{Brain, BrainEvent, BrainState, Impulse};
pub use companion::{CompanionEvent, CompanionManager, FocusPhase};
pub use content::{ContentDb, Graded, PresentedQuestion, Verdict};
pub use hotkey::{
    HotkeyError, ParsedHotkey, normalize_hotkey, parse_hotkey, to_win32_hotkey, validate_hotkey,
};
