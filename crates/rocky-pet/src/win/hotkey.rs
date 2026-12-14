//! Global hotkeys on the controller window: the show/hide hotkey from settings (parsed by
//! `rocky_core::mind::hotkey::to_win32_hotkey`, always with `MOD_NOREPEAT`) and a bare
//! `Esc` registered only while the question / gift panel is open.

use rocky_core::mind::hotkey::to_win32_hotkey;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey, VK_ESCAPE,
};

use super::util::last_error;

/// `WM_HOTKEY` ids.
pub const ID_TOGGLE: i32 = 1;
pub const ID_PANEL_ESCAPE: i32 = 2;

/// The registered hotkeys of one window.
#[derive(Debug, Default)]
pub struct Hotkeys {
    toggle: Option<(u32, u32)>,
    escape: bool,
    /// The hotkey string last applied (canonical, from the core).
    pub current: String,
}

impl Hotkeys {
    /// Register `sequence` as the show/hide hotkey, replacing the previous one. On failure
    /// the previous hotkey is restored and a user-facing reason is returned.
    pub fn apply(&mut self, hwnd: HWND, sequence: &str) -> Result<(u32, u32), String> {
        let (mods, vk) = to_win32_hotkey(sequence, true).map_err(|e| e.to_string())?;
        let previous = self.toggle.take();
        // SAFETY: our window and id; unregistering an unregistered id just fails.
        unsafe { UnregisterHotKey(hwnd, ID_TOGGLE) };
        if let Err(code) = register(hwnd, ID_TOGGLE, mods, vk) {
            if let Some((m, v)) = previous
                && register(hwnd, ID_TOGGLE, m, v).is_ok()
            {
                self.toggle = previous;
            }
            return Err(format!(
                "{sequence} is already used by another app (error {code})"
            ));
        }
        self.toggle = Some((mods, vk));
        sequence.clone_into(&mut self.current);
        Ok((mods, vk))
    }

    /// Grab or release `Esc` (while the panel is open it dismisses the panel).
    pub fn set_escape(&mut self, hwnd: HWND, on: bool) {
        if on == self.escape {
            return;
        }
        if on {
            self.escape =
                register(hwnd, ID_PANEL_ESCAPE, MOD_NOREPEAT, u32::from(VK_ESCAPE)).is_ok();
        } else {
            // SAFETY: our window and id.
            unsafe { UnregisterHotKey(hwnd, ID_PANEL_ESCAPE) };
            self.escape = false;
        }
    }

    pub fn unregister_all(&mut self, hwnd: HWND) {
        // SAFETY: our window and ids.
        unsafe {
            UnregisterHotKey(hwnd, ID_TOGGLE);
            UnregisterHotKey(hwnd, ID_PANEL_ESCAPE);
        }
        self.toggle = None;
        self.escape = false;
    }
}

/// `RegisterHotKey`, returning the Win32 error on failure.
pub fn register(hwnd: HWND, id: i32, mods: u32, vk: u32) -> Result<(), u32> {
    // SAFETY: plain registration on our own window.
    if unsafe { RegisterHotKey(hwnd, id, mods | MOD_NOREPEAT, vk) } != 0 {
        Ok(())
    } else {
        Err(last_error())
    }
}

pub fn unregister(hwnd: HWND, id: i32) {
    // SAFETY: our window and id.
    unsafe { UnregisterHotKey(hwnd, id) };
}
