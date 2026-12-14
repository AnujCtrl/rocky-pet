//! Hotkey strings <-> Win32 values. **Owned by W2** (port of `src/rocky_pet/hotkey.py`
//! and its 49 tests). The shell (W4) calls these to register the hotkey and to talk to the
//! native `msctls_hotkey32` control in the settings window.
//!
//! Gotcha: the hotkey control packs `HOTKEYF_SHIFT = 1` and `HOTKEYF_ALT = 4`, while
//! `RegisterHotKey` wants `MOD_ALT = 1` and `MOD_SHIFT = 4`; convert, never copy the bits.

use std::fmt;

// `RegisterHotKey` fsModifiers.
pub const MOD_ALT: u32 = 0x0001;
pub const MOD_CONTROL: u32 = 0x0002;
pub const MOD_SHIFT: u32 = 0x0004;
pub const MOD_WIN: u32 = 0x0008;
pub const MOD_NOREPEAT: u32 = 0x4000;

// `HKM_GETHOTKEY` / `HKM_SETHOTKEY` modifier flags (the high byte of the packed value).
pub const HOTKEYF_SHIFT: u8 = 0x01;
pub const HOTKEYF_CONTROL: u8 = 0x02;
pub const HOTKEYF_ALT: u8 = 0x04;
pub const HOTKEYF_EXT: u8 = 0x08;

/// Why a hotkey string was rejected (shown to the user).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HotkeyError(pub String);

impl fmt::Display for HotkeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for HotkeyError {}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Modifiers {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    /// The Windows key (Qt's "Meta").
    pub meta: bool,
}

/// A single key combination such as Ctrl+Shift+R.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ParsedHotkey {
    pub modifiers: Modifiers,
    /// Lowercase key id: "r", "1", "f12", "space", "escape", ...
    pub key: String,
}

/// Split "Ctrl+Shift+R" (case and spaces ignored, aliases accepted) into modifiers + key.
/// Rejects empty, malformed and multi-chord ("Ctrl+K, Ctrl+C") sequences.
pub fn parse_hotkey(_sequence: &str) -> Result<ParsedHotkey, HotkeyError> {
    todo!("W2: parse_hotkey")
}

/// Canonical spelling, e.g. "shift+ctrl+r" -> "Ctrl+Shift+R".
pub fn normalize_hotkey(_sequence: &str) -> Result<String, HotkeyError> {
    todo!("W2: normalize_hotkey")
}

/// `(fsModifiers, vk)` for `RegisterHotKey`; `norepeat` adds `MOD_NOREPEAT`.
pub fn to_win32_hotkey(_sequence: &str, _norepeat: bool) -> Result<(u32, u32), HotkeyError> {
    todo!("W2: to_win32_hotkey")
}

/// The canonical string for a `HKM_GETHOTKEY` value (low byte = vk, high byte =
/// `HOTKEYF_*`).
pub fn from_hotkey_control(_packed: u16) -> Result<String, HotkeyError> {
    todo!("W2: from_hotkey_control")
}

/// The `HKM_SETHOTKEY` value for a hotkey string (the Win key cannot be shown by the
/// control, so a Meta hotkey is an error here).
pub fn to_hotkey_control(_sequence: &str) -> Result<u16, HotkeyError> {
    todo!("W2: to_hotkey_control")
}
