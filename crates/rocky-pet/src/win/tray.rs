//! The notification-area icon: `Shell_NotifyIconW` with `NOTIFYICON_VERSION_4`, icon id 1
//! from the exe's resources, balloon notifications (`NIF_INFO`), and re-adding itself when
//! Explorer restarts (the registered `TaskbarCreated` message).

use std::mem::{size_of, zeroed};
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::Controls::{LIM_SMALL, LoadIconMetric};
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIIF_INFO, NIIF_NOSOUND, NIM_ADD,
    NIM_DELETE, NIM_MODIFY, NIM_SETVERSION, NOTIFYICON_VERSION_4, NOTIFYICONDATAW,
    Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, HICON, IMAGE_ICON, LR_DEFAULTCOLOR, LoadImageW, RegisterWindowMessageW,
};
use windows_sys::core::w;

use super::util::{copy_wide, hinstance, int_resource};
use super::windows::WM_APP_TRAY;

/// Our only icon's id (`NOTIFYICONDATAW::uID`).
pub const TRAY_ID: u32 = 1;
/// Resource id of the icon in `rocky.rc`.
pub const ICON_RESOURCE: u16 = 1;

/// The message Explorer broadcasts after it (re)starts.
pub fn taskbar_created_message() -> u32 {
    // SAFETY: static string.
    unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) }
}

/// The exe icon at `cx` px (0 = system default size).
pub fn load_app_icon(cx: i32) -> HICON {
    // SAFETY: resource 1 is embedded by build.rs; a failed load returns null.
    unsafe {
        LoadImageW(
            hinstance(),
            int_resource(ICON_RESOURCE),
            IMAGE_ICON,
            cx,
            cx,
            LR_DEFAULTCOLOR,
        )
    }
}

#[derive(Debug)]
pub struct Tray {
    hwnd: HWND,
    icon: HICON,
    tip: String,
    pub added: bool,
}

impl Tray {
    /// Prepare (not yet add) the icon for `hwnd` (the controller).
    pub fn new(hwnd: HWND) -> Self {
        let mut icon = null_mut();
        // SAFETY: LoadIconMetric picks the DPI-correct small icon size; fall back to the
        // default-size resource on failure (e.g. comctl32 v5 under some wine prefixes).
        let hr = unsafe {
            LoadIconMetric(
                hinstance(),
                int_resource(ICON_RESOURCE),
                LIM_SMALL,
                &mut icon,
            )
        };
        if hr < 0 || icon.is_null() {
            icon = load_app_icon(0);
        }
        Self {
            hwnd,
            icon,
            tip: format!("Rocky {}", crate::release::VERSION),
            added: false,
        }
    }

    fn data(&self) -> NOTIFYICONDATAW {
        // SAFETY: NOTIFYICONDATAW is plain data; all-zero is a valid starting point.
        let mut nid: NOTIFYICONDATAW = unsafe { zeroed() };
        nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = self.hwnd;
        nid.uID = TRAY_ID;
        nid
    }

    /// `NIM_ADD` + `NIM_SETVERSION(4)`. Returns whether the shell accepted the icon (it
    /// does not when Explorer is not running yet; `TaskbarCreated` retries).
    pub fn add(&mut self) -> bool {
        let mut nid = self.data();
        nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
        nid.uCallbackMessage = WM_APP_TRAY;
        nid.hIcon = self.icon;
        copy_wide(&mut nid.szTip, &self.tip);
        // SAFETY: a fully initialised NOTIFYICONDATAW.
        unsafe {
            // A stale icon from a crashed run with the same (hwnd, id) cannot exist (the
            // hwnd is new), but after TaskbarCreated our own may: delete first.
            Shell_NotifyIconW(NIM_DELETE, &nid);
            self.added = Shell_NotifyIconW(NIM_ADD, &nid) != 0;
            if self.added {
                nid.Anonymous.uVersion = NOTIFYICON_VERSION_4;
                Shell_NotifyIconW(NIM_SETVERSION, &nid);
            }
        }
        self.added
    }

    /// Change the tooltip (kept for re-adds).
    pub fn set_tip(&mut self, tip: &str) {
        if tip == self.tip {
            return;
        }
        tip.clone_into(&mut self.tip);
        if !self.added {
            return;
        }
        let mut nid = self.data();
        nid.uFlags = NIF_TIP | NIF_SHOWTIP;
        copy_wide(&mut nid.szTip, &self.tip);
        // SAFETY: initialised NOTIFYICONDATAW.
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) };
    }

    /// Show a balloon / toast. Returns false if the shell refused (or no icon).
    pub fn balloon(&self, title: &str, body: &str) -> bool {
        if !self.added {
            return false;
        }
        let mut nid = self.data();
        nid.uFlags = NIF_INFO;
        nid.dwInfoFlags = NIIF_INFO | NIIF_NOSOUND;
        copy_wide(&mut nid.szInfoTitle, title);
        copy_wide(&mut nid.szInfo, if body.is_empty() { " " } else { body });
        // SAFETY: initialised NOTIFYICONDATAW.
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) != 0 }
    }

    pub fn remove(&mut self) {
        if self.added {
            let nid = self.data();
            // SAFETY: initialised NOTIFYICONDATAW.
            unsafe { Shell_NotifyIconW(NIM_DELETE, &nid) };
            self.added = false;
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        self.remove();
        if !self.icon.is_null() {
            // SAFETY: LoadIconMetric / LoadImageW icons are ours to destroy.
            unsafe { DestroyIcon(self.icon) };
        }
    }
}
