//! Every monitor with its work area and effective DPI (`EnumDisplayMonitors` +
//! `GetMonitorInfoW` + `GetDpiForMonitor`), primary first. Re-read on `WM_DISPLAYCHANGE`,
//! `WM_SETTINGCHANGE(SPI_SETWORKAREA)` and `WM_DPICHANGED`.

use std::mem::size_of;
use std::ptr::null;

use rocky_core::Monitor;
use windows_sys::Win32::Foundation::{LPARAM, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
};
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::WindowsAndMessaging::MONITORINFOF_PRIMARY;
use windows_sys::core::BOOL;

use super::util::irect;

struct Found {
    monitor: Monitor,
    primary: bool,
}

unsafe extern "system" fn collect(hmon: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
    // SAFETY: `data` is the `&mut Vec<Found>` passed by `enumerate` for this call only.
    let found = unsafe { &mut *(data as *mut Vec<Found>) };
    let mut mi: MONITORINFO = unsafe { std::mem::zeroed() };
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    // SAFETY: `mi` is a properly sized MONITORINFO.
    if unsafe { GetMonitorInfoW(hmon, &mut mi) } == 0 {
        return 1;
    }
    let (mut dx, mut dy) = (0u32, 0u32);
    // SAFETY: valid out pointers; fails on pre-8.1 or odd drivers, then 96 DPI is used.
    let hr = unsafe { GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) };
    let dpi = if hr >= 0 && dx > 0 { dx } else { 96 };
    found.push(Found {
        monitor: Monitor::new(irect(&mi.rcMonitor), irect(&mi.rcWork), dpi),
        primary: mi.dwFlags & MONITORINFOF_PRIMARY != 0,
    });
    1
}

/// All monitors, primary first (enumeration order otherwise). Empty only when Windows
/// reports none; callers fall back to `screen::FALLBACK_MONITOR`.
pub fn enumerate() -> Vec<Monitor> {
    let mut found: Vec<Found> = Vec::new();
    // SAFETY: `collect` only runs during this call and casts `data` back to `found`.
    unsafe {
        EnumDisplayMonitors(
            std::ptr::null_mut(),
            null(),
            Some(collect),
            &mut found as *mut Vec<Found> as LPARAM,
        );
    }
    found.sort_by_key(|f| !f.primary);
    found.into_iter().map(|f| f.monitor).collect()
}
