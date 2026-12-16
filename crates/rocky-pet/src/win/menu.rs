//! The shared popup menu (tray icon and Rocky's right-click) as a native `HMENU`.
//!
//! KB135788: a popup menu owned by a window that is not in the foreground does not close
//! when the user clicks elsewhere. So: `SetForegroundWindow(owner)` first (the hidden
//! controller, so Rocky himself is never activated), `TrackPopupMenuEx`, then post
//! `WM_NULL` so the menu's modal loop sees one more message and unwinds cleanly.

use rocky_core::{IVec2, MenuCmd};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetSystemMetrics, HMENU, MF_CHECKED, MF_GRAYED,
    MF_SEPARATOR, MF_STRING, PostMessageW, SM_MENUDROPALIGNMENT, SetForegroundWindow,
    SetMenuDefaultItem, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_NONOTIFY, TPM_RETURNCMD,
    TPM_RIGHTALIGN, TPM_RIGHTBUTTON, TrackPopupMenuEx, WM_NULL,
};

use super::util::wide;
use crate::menu_model::Entry;

/// Build an `HMENU` for `entries` (caller destroys it).
pub fn build(entries: &[Entry]) -> HMENU {
    // SAFETY: a fresh popup menu; strings are copied by AppendMenuW.
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return menu;
        }
        for e in entries {
            match e {
                Entry::Header(text) => {
                    let w = wide(text);
                    AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, w.as_ptr());
                }
                Entry::Separator => {
                    AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
                }
                Entry::Item {
                    cmd,
                    label,
                    checked,
                    default,
                } => {
                    let w = wide(label);
                    let flags = MF_STRING | if *checked { MF_CHECKED } else { 0 };
                    AppendMenuW(menu, flags, usize::from(cmd.id()), w.as_ptr());
                    if *default {
                        SetMenuDefaultItem(menu, u32::from(cmd.id()), 0);
                    }
                }
            }
        }
        menu
    }
}

/// Show `entries` at screen point `at` and return the chosen command (modal; call it
/// with no `App` borrow held, since timers keep firing inside the menu loop).
pub fn track(owner: HWND, entries: &[Entry], at: IVec2) -> Option<MenuCmd> {
    let menu = build(entries);
    if menu.is_null() {
        return None;
    }
    // SAFETY: `menu` is ours and destroyed below; `owner` is the controller.
    unsafe {
        let align = if GetSystemMetrics(SM_MENUDROPALIGNMENT) != 0 {
            TPM_RIGHTALIGN
        } else {
            TPM_LEFTALIGN
        };
        SetForegroundWindow(owner);
        let id = TrackPopupMenuEx(
            menu,
            align | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY,
            at.x,
            at.y,
            owner,
            std::ptr::null(),
        );
        PostMessageW(owner, WM_NULL, 0, 0);
        DestroyMenu(menu);
        u16::try_from(id).ok().and_then(MenuCmd::from_id)
    }
}
