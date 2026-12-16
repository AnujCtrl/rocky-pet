//! Hotkey strings <-> Win32 values. **Owned by W2** (port of `src/rocky_pet/hotkey.py`
//! and its 49 tests). The shell (W4) calls these to register the hotkey and to talk to the
//! native `msctls_hotkey32` control in the settings window.
//!
//! Gotcha: the hotkey control packs `HOTKEYF_SHIFT = 1` and `HOTKEYF_ALT = 4`, while
//! `RegisterHotKey` wants `MOD_ALT = 1` and `MOD_SHIFT = 4`; convert, never copy the bits.
//!
//! Spelling follows Qt's `QKeySequence::toString()` (what the Python app stored in
//! `settings.json`), so existing settings keep working: modifiers in the order
//! `Meta+Ctrl+Alt+Shift`, then one key such as `R`, `F12`, `Esc` or `PgDown`.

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

fn err<T>(message: impl Into<String>) -> Result<T, HotkeyError> {
    Err(HotkeyError(message.into()))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Modifiers {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    /// The Windows key (Qt's "Meta").
    pub meta: bool,
}

impl Modifiers {
    /// No modifier at all.
    pub const NONE: Self = Self {
        ctrl: false,
        alt: false,
        shift: false,
        meta: false,
    };

    pub const fn is_empty(&self) -> bool {
        !(self.ctrl || self.alt || self.shift || self.meta)
    }

    /// `RegisterHotKey` `fsModifiers` bits (without `MOD_NOREPEAT`).
    pub const fn win32(&self) -> u32 {
        let mut flags = 0;
        if self.alt {
            flags |= MOD_ALT;
        }
        if self.ctrl {
            flags |= MOD_CONTROL;
        }
        if self.shift {
            flags |= MOD_SHIFT;
        }
        if self.meta {
            flags |= MOD_WIN;
        }
        flags
    }

    /// Qt's display names in Qt's order: `Meta`, `Ctrl`, `Alt`, `Shift`.
    fn names(&self) -> impl Iterator<Item = &'static str> {
        [
            (self.meta, "Meta"),
            (self.ctrl, "Ctrl"),
            (self.alt, "Alt"),
            (self.shift, "Shift"),
        ]
        .into_iter()
        .filter_map(|(on, name)| on.then_some(name))
    }

    fn set(&mut self, modifier: Modifier) {
        match modifier {
            Modifier::Ctrl => self.ctrl = true,
            Modifier::Alt => self.alt = true,
            Modifier::Shift => self.shift = true,
            Modifier::Meta => self.meta = true,
        }
    }
}

#[derive(Clone, Copy)]
enum Modifier {
    Ctrl,
    Alt,
    Shift,
    Meta,
}

/// hotkey.py `_MODIFIER_ALIASES`.
fn modifier_alias(part: &str) -> Option<Modifier> {
    Some(match part {
        "ctrl" | "control" => Modifier::Ctrl,
        "shift" => Modifier::Shift,
        "alt" => Modifier::Alt,
        "meta" | "win" | "super" => Modifier::Meta,
        _ => return None,
    })
}

/// hotkey.py `_KEY_ALIASES`: Qt's short spellings -> key ids.
fn key_alias(part: &str) -> &str {
    match part {
        "esc" => "escape",
        "del" => "delete",
        "ins" => "insert",
        "pgup" => "pageup",
        "pgdown" => "pagedown",
        other => other,
    }
}

/// A supported non-character key: id, Qt display name, virtual-key code, and whether the
/// hotkey control needs `HOTKEYF_EXT` to name it (the grey navigation keys and numpad
/// Enter; without the flag the control would show their numpad twins).
struct NamedKey {
    id: &'static str,
    display: &'static str,
    vk: u8,
    extended: bool,
}

const fn named(id: &'static str, display: &'static str, vk: u8, extended: bool) -> NamedKey {
    NamedKey {
        id,
        display,
        vk,
        extended,
    }
}

/// hotkey.py `_build_key_table`, minus letters, digits and F-keys (computed below).
const NAMED_KEYS: [NamedKey; 18] = [
    named("space", "Space", 0x20, false),
    named("tab", "Tab", 0x09, false),
    named("return", "Return", 0x0D, false),
    named("enter", "Enter", 0x0D, true),
    named("escape", "Esc", 0x1B, false),
    named("backspace", "Backspace", 0x08, false),
    named("insert", "Ins", 0x2D, true),
    named("delete", "Del", 0x2E, true),
    named("home", "Home", 0x24, true),
    named("end", "End", 0x23, true),
    named("pageup", "PgUp", 0x21, true),
    named("pagedown", "PgDown", 0x22, true),
    named("left", "Left", 0x25, true),
    named("up", "Up", 0x26, true),
    named("right", "Right", 0x27, true),
    named("down", "Down", 0x28, true),
    named("print", "Print", 0x2C, false),
    named("pause", "Pause", 0x13, false),
];

const VK_F1: u8 = 0x70;
const VK_SHIFT: u8 = 0x10;
const VK_CONTROL: u8 = 0x11;
const VK_MENU: u8 = 0x12;
const VK_LWIN: u8 = 0x5B;
const VK_RWIN: u8 = 0x5C;

/// The key number of a function-key id: "f1" -> 1 ... "f24" -> 24 (no leading zeros).
fn function_key_number(id: &str) -> Option<u8> {
    let digits = id.strip_prefix('f')?;
    if digits.starts_with('0') || digits.is_empty() || digits.len() > 2 {
        return None;
    }
    let n: u8 = digits.parse().ok()?;
    (1..=24).contains(&n).then_some(n)
}

/// `(Qt display name, virtual-key code, needs HOTKEYF_EXT)` of a lowercase key id.
fn key_info(id: &str) -> Option<(String, u8, bool)> {
    let mut chars = id.chars();
    if let (Some(c), None) = (chars.next(), chars.next())
        && (c.is_ascii_lowercase() || c.is_ascii_digit())
    {
        let upper = c.to_ascii_uppercase();
        return Some((upper.to_string(), upper as u8, false));
    }
    if let Some(n) = function_key_number(id) {
        return Some((format!("F{n}"), VK_F1 + n - 1, false));
    }
    NAMED_KEYS
        .iter()
        .find(|k| k.id == id)
        .map(|k| (k.display.to_owned(), k.vk, k.extended))
}

/// The lowercase key id for a virtual-key code (`extended` picks numpad Enter).
fn key_id_for_vk(vk: u8, extended: bool) -> Option<String> {
    match vk {
        b'A'..=b'Z' | b'0'..=b'9' => Some((vk as char).to_ascii_lowercase().to_string()),
        0x70..=0x87 => Some(format!("f{}", vk - VK_F1 + 1)),
        0x0D => Some(if extended { "enter" } else { "return" }.to_owned()),
        _ => NAMED_KEYS
            .iter()
            .find(|k| k.vk == vk)
            .map(|k| k.id.to_owned()),
    }
}

/// A single key combination such as Ctrl+Shift+R.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ParsedHotkey {
    pub modifiers: Modifiers,
    /// Lowercase key id: "r", "1", "f12", "space", "escape", ...
    pub key: String,
}

impl ParsedHotkey {
    /// The canonical (Qt) spelling, e.g. "Meta+Ctrl+Alt+Shift+F1".
    pub fn canonical(&self) -> String {
        self.to_string()
    }

    /// The Win32 virtual-key code of the key.
    pub fn vk(&self) -> u32 {
        key_info(&self.key).map_or(0, |(_, vk, _)| u32::from(vk))
    }

    /// True for F1-F24, the only keys that may be global hotkeys without a modifier.
    pub fn is_function_key(&self) -> bool {
        function_key_number(&self.key).is_some()
    }

    /// Refuse combinations that would swallow normal typing system-wide while Rocky runs
    /// (hotkey.py `_refuse_typing_hijack`): a bare "R" or "Shift+R" would stop the user
    /// typing that letter anywhere. Needs Ctrl, Alt or Meta, unless the key is F1-F24.
    pub fn check_not_typing_key(&self) -> Result<(), HotkeyError> {
        let m = self.modifiers;
        if !(m.ctrl || m.alt || m.meta || self.is_function_key()) {
            return err(format!(
                "{self} would block normal typing; add Ctrl, Alt or Meta \
                 (only F1-F24 can be used on their own)"
            ));
        }
        Ok(())
    }
}

impl fmt::Display for ParsedHotkey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for name in self.modifiers.names() {
            write!(f, "{name}+")?;
        }
        let display = key_info(&self.key).map_or_else(|| self.key.clone(), |(d, _, _)| d);
        f.write_str(&display)
    }
}

/// Split "Ctrl+Shift+R" (case and spaces ignored, aliases accepted) into modifiers + key.
/// Rejects empty, malformed and multi-chord ("Ctrl+K, Ctrl+C") sequences.
pub fn parse_hotkey(sequence: &str) -> Result<ParsedHotkey, HotkeyError> {
    let text = sequence.trim();
    if text.is_empty() {
        return err("the hotkey is empty");
    }
    if text.contains(", ") {
        return err(format!(
            "'{text}' is a multi-key sequence; use a single key combination"
        ));
    }
    let parts: Vec<String> = text.split('+').map(|p| p.trim().to_lowercase()).collect();
    let Some((key_part, modifier_parts)) = parts.split_last() else {
        return err("the hotkey is empty");
    };
    let mut modifiers = Modifiers::NONE;
    for part in modifier_parts {
        if let Some(m) = modifier_alias(part) {
            modifiers.set(m);
        } else if part.is_empty() {
            return err(format!("'{text}' has an empty part"));
        } else if key_info(key_alias(part)).is_some() {
            return err(format!(
                "'{text}' must be modifiers followed by exactly one key"
            ));
        } else {
            return err(format!("'{text}' has an unknown modifier '{part}'"));
        }
    }
    if key_part.is_empty() {
        return err(format!("'{text}' is missing a key"));
    }
    if modifier_alias(key_part).is_some() {
        return err(format!("'{text}' has modifiers but no key"));
    }
    let key = key_alias(key_part);
    if key_info(key).is_none() {
        return err(format!("'{text}' uses an unsupported key '{key_part}'"));
    }
    Ok(ParsedHotkey {
        modifiers,
        key: key.to_owned(),
    })
}

/// Canonical spelling, e.g. "shift+ctrl+r" -> "Ctrl+Shift+R".
pub fn normalize_hotkey(sequence: &str) -> Result<String, HotkeyError> {
    parse_hotkey(sequence).map(|p| p.canonical())
}

/// The canonical spelling of a hotkey that is safe to register globally: it parses and it
/// does not hijack normal typing (see [`ParsedHotkey::check_not_typing_key`]).
/// `Settings::clamp` uses this to keep `settings.json` registrable.
pub fn validate_hotkey(sequence: &str) -> Result<String, HotkeyError> {
    let parsed = parse_hotkey(sequence)?;
    parsed.check_not_typing_key()?;
    Ok(parsed.canonical())
}

/// `(fsModifiers, vk)` for `RegisterHotKey`; `norepeat` adds `MOD_NOREPEAT`.
///
/// Refuses keys that would hijack typing ("R", "Shift+R", "Space", "Esc", ...): a global
/// hotkey swallows its keys system-wide. F1-F24 may be used on their own.
pub fn to_win32_hotkey(sequence: &str, norepeat: bool) -> Result<(u32, u32), HotkeyError> {
    let parsed = parse_hotkey(sequence)?;
    parsed.check_not_typing_key()?;
    let repeat = if norepeat { MOD_NOREPEAT } else { 0 };
    Ok((parsed.modifiers.win32() | repeat, parsed.vk()))
}

/// The canonical string for a `HKM_GETHOTKEY` value (low byte = vk, high byte =
/// `HOTKEYF_*`).
pub fn from_hotkey_control(packed: u16) -> Result<String, HotkeyError> {
    let [vk, flags] = packed.to_le_bytes();
    if vk == 0 {
        return err("no key was pressed");
    }
    if matches!(vk, VK_SHIFT | VK_CONTROL | VK_MENU | VK_LWIN | VK_RWIN) {
        return err("the hotkey has modifiers but no key");
    }
    let Some(key) = key_id_for_vk(vk, flags & HOTKEYF_EXT != 0) else {
        return err(format!("key code 0x{vk:02X} cannot be used as a hotkey"));
    };
    let modifiers = Modifiers {
        ctrl: flags & HOTKEYF_CONTROL != 0,
        alt: flags & HOTKEYF_ALT != 0,
        shift: flags & HOTKEYF_SHIFT != 0,
        meta: false,
    };
    Ok(ParsedHotkey { modifiers, key }.canonical())
}

/// The `HKM_SETHOTKEY` value for a hotkey string (the Win key cannot be shown by the
/// control, so a Meta hotkey is an error here).
pub fn to_hotkey_control(sequence: &str) -> Result<u16, HotkeyError> {
    let parsed = parse_hotkey(sequence)?;
    if parsed.modifiers.meta {
        return err(format!(
            "{parsed} uses the Windows key, which the hotkey box cannot show"
        ));
    }
    let Some((_, vk, extended)) = key_info(&parsed.key) else {
        return err(format!("'{sequence}' uses an unsupported key"));
    };
    let m = parsed.modifiers;
    let mut flags = 0u8;
    if m.shift {
        flags |= HOTKEYF_SHIFT;
    }
    if m.ctrl {
        flags |= HOTKEYF_CONTROL;
    }
    if m.alt {
        flags |= HOTKEYF_ALT;
    }
    if extended {
        flags |= HOTKEYF_EXT;
    }
    Ok(u16::from_le_bytes([vk, flags]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_supported_key_round_trips_through_its_vk() {
        let mut ids: Vec<String> = ('a'..='z').chain('0'..='9').map(String::from).collect();
        ids.extend((1..=24).map(|n| format!("f{n}")));
        ids.extend(NAMED_KEYS.iter().map(|k| k.id.to_owned()));
        for id in ids {
            let (_, vk, ext) = key_info(&id).unwrap();
            assert_eq!(key_id_for_vk(vk, ext).as_deref(), Some(id.as_str()), "{id}");
        }
    }

    #[test]
    fn function_key_ids_are_strict() {
        assert_eq!(function_key_number("f1"), Some(1));
        assert_eq!(function_key_number("f24"), Some(24));
        for bad in ["f0", "f25", "f01", "f", "f1a", "fx", "f100"] {
            assert_eq!(function_key_number(bad), None, "{bad}");
        }
    }

    #[test]
    fn modifiers_win32_bits() {
        assert_eq!(Modifiers::NONE.win32(), 0);
        assert!(Modifiers::NONE.is_empty());
        let all = Modifiers {
            ctrl: true,
            alt: true,
            shift: true,
            meta: true,
        };
        assert_eq!(all.win32(), MOD_ALT | MOD_CONTROL | MOD_SHIFT | MOD_WIN);
        assert!(!all.is_empty());
    }
}
