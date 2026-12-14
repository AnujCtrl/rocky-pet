//! "Is a fullscreen app (game, video, presentation) in front?"
//!
//! Two signals, either one is enough:
//! 1. `SHQueryUserNotificationState`: `QUNS_RUNNING_D3D_FULL_SCREEN`, `QUNS_BUSY`
//!    (fullscreen app or presentation settings) or `QUNS_PRESENTATION_MODE`.
//! 2. The foreground window's rect covers its whole monitor, ignoring the desktop
//!    (`GetShellWindow`, `GetDesktopWindow`, `Progman`, `WorkerW`), cloaked / minimised /
//!    invisible windows and every Rocky window.

use std::mem::{size_of, zeroed};

use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows_sys::Win32::UI::Shell::{
    QUERY_USER_NOTIFICATION_STATE, QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
    SHQueryUserNotificationState,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GA_ROOT, GetAncestor, GetClassNameW, GetDesktopWindow, GetForegroundWindow, GetShellWindow,
    GetWindowRect, IsIconic, IsWindowVisible,
};

use super::util::{from_wide, irect};
use crate::screen::covers_monitor;

/// One probe result, with its reasons (for the selftest report).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Probe {
    /// The raw `QUERY_USER_NOTIFICATION_STATE` (None if the call failed).
    pub quns: Option<QUERY_USER_NOTIFICATION_STATE>,
    pub quns_fullscreen: bool,
    pub rect_fullscreen: bool,
}

impl Probe {
    pub fn fullscreen(&self) -> bool {
        self.quns_fullscreen || self.rect_fullscreen
    }
}

/// Probe now; `own` are Rocky's windows (never count as "another app").
pub fn probe(own: &[HWND]) -> Probe {
    let mut state: QUERY_USER_NOTIFICATION_STATE = 0;
    // SAFETY: valid out pointer.
    let quns = (unsafe { SHQueryUserNotificationState(&mut state) } >= 0).then_some(state);
    Probe {
        quns,
        quns_fullscreen: matches!(
            quns,
            Some(QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_BUSY | QUNS_PRESENTATION_MODE)
        ),
        rect_fullscreen: foreground_covers_monitor(own),
    }
}

fn foreground_covers_monitor(own: &[HWND]) -> bool {
    // SAFETY: read-only window queries with valid out pointers; a stale HWND just fails.
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_null() {
            return false;
        }
        let root = GetAncestor(fg, GA_ROOT);
        let fg = if root.is_null() { fg } else { root };
        if fg == GetShellWindow() || fg == GetDesktopWindow() || own.contains(&fg) {
            return false;
        }
        if IsWindowVisible(fg) == 0 || IsIconic(fg) != 0 {
            return false;
        }
        let mut class = [0u16; 64];
        let n = GetClassNameW(fg, class.as_mut_ptr(), class.len() as i32);
        if n > 0 && matches!(from_wide(&class).as_str(), "Progman" | "WorkerW") {
            return false;
        }
        let mut cloaked: u32 = 0;
        if DwmGetWindowAttribute(
            fg,
            DWMWA_CLOAKED as u32,
            (&mut cloaked as *mut u32).cast(),
            size_of::<u32>() as u32,
        ) >= 0
            && cloaked != 0
        {
            return false;
        }
        let mut wr: RECT = zeroed();
        if GetWindowRect(fg, &mut wr) == 0 {
            return false;
        }
        let mut mi: MONITORINFO = zeroed();
        mi.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST), &mut mi) == 0 {
            return false;
        }
        covers_monitor(irect(&wr), irect(&mi.rcMonitor))
    }
}
