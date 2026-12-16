//! Small Win32 helpers: UTF-16 strings, `LPARAM` unpacking, cursor, rect conversion.

use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::ptr::null;

use rocky_core::{IRect, IVec2};
use windows_sys::Win32::Foundation::{GetLastError, HINSTANCE, LPARAM, POINT, RECT};
use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
use windows_sys::Win32::System::Diagnostics::Debug::OutputDebugStringW;
use windows_sys::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW};
use windows_sys::Win32::System::Time::{
    GetTimeZoneInformation, TIME_ZONE_ID_INVALID, TIME_ZONE_INFORMATION,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetSystemMetrics, SM_SWAPBUTTON};

use crate::pointer::Button;
use crate::timing::{Season, utc_offset_minutes};

/// `s` as a NUL-terminated UTF-16 string.
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Copy `s` into a fixed UTF-16 buffer (e.g. `szTip`), truncated, always NUL-terminated.
pub fn copy_wide(dst: &mut [u16], s: &str) {
    let Some(max) = dst.len().checked_sub(1) else {
        return;
    };
    let src = crate::menu_model::truncate_utf16(s, max);
    let mut n = 0;
    for (d, c) in dst.iter_mut().zip(src.encode_utf16()) {
        *d = c;
        n += 1;
    }
    dst[n] = 0;
}

/// The UTF-16 text in `buf` up to its first NUL.
pub fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

pub fn hinstance() -> HINSTANCE {
    // SAFETY: a null name asks for the exe's own module handle; never fails.
    unsafe { GetModuleHandleW(null()) }
}

pub fn last_error() -> u32 {
    // SAFETY: reads thread-local state only.
    unsafe { GetLastError() }
}

/// The full path of `RockyPet.exe` (`GetModuleFileNameW`, long paths supported).
pub fn exe_path() -> Option<PathBuf> {
    let mut buf = vec![0u16; 260];
    loop {
        // SAFETY: `buf` is writable for `buf.len()` units.
        let n =
            unsafe { GetModuleFileNameW(std::ptr::null_mut(), buf.as_mut_ptr(), buf.len() as u32) }
                as usize;
        if n == 0 {
            return None;
        }
        if n < buf.len() {
            return Some(PathBuf::from(OsString::from_wide(&buf[..n])));
        }
        if buf.len() >= 32_768 {
            return None;
        }
        buf.resize(buf.len() * 2, 0);
    }
}

/// Signed client/screen coordinates packed in an `LPARAM` (`GET_X_LPARAM`/`GET_Y_LPARAM`).
pub fn lparam_point(lp: LPARAM) -> IVec2 {
    IVec2::new(lp as u16 as i16 as i32, (lp >> 16) as u16 as i16 as i32)
}

/// Same packing in a `WPARAM` (tray v4 callbacks put the anchor point there).
pub fn wparam_point(wp: usize) -> IVec2 {
    lparam_point(wp as LPARAM)
}

pub const fn loword(v: usize) -> u16 {
    v as u16
}

pub const fn hiword(v: usize) -> u16 {
    (v >> 16) as u16
}

/// The cursor in physical screen pixels.
pub fn cursor_pos() -> IVec2 {
    cursor_if_known().unwrap_or(IVec2::ZERO)
}

/// Like [`cursor_pos`], but `None` while Windows will not say (the lock screen and the UAC
/// desktop).
pub fn cursor_if_known() -> Option<IVec2> {
    let mut p = POINT { x: 0, y: 0 };
    // SAFETY: `p` is a valid out pointer.
    (unsafe { GetCursorPos(&mut p) } != 0).then(|| IVec2::new(p.x, p.y))
}

/// The primary mouse button (the right one for left-handed settings), wherever the cursor
/// is. A plain state query: no hook, and the click goes where it was meant to go.
pub fn primary_button() -> Button {
    // SAFETY: state queries without pointers.
    let state = unsafe {
        let swapped = GetSystemMetrics(SM_SWAPBUTTON) != 0;
        GetAsyncKeyState(i32::from(if swapped { VK_RBUTTON } else { VK_LBUTTON }))
    };
    Button {
        down: state < 0,
        pressed: state & 1 != 0,
    }
}

/// Windows' local time minus UTC in minutes, daylight saving included (None if unknown).
pub fn utc_offset_min() -> Option<i32> {
    let mut tz = TIME_ZONE_INFORMATION::default();
    // SAFETY: a valid out pointer.
    let season = match unsafe { GetTimeZoneInformation(&mut tz) } {
        TIME_ZONE_ID_INVALID => return None,
        1 => Season::Standard, // TIME_ZONE_ID_STANDARD
        2 => Season::Daylight, // TIME_ZONE_ID_DAYLIGHT
        _ => Season::Fixed,    // TIME_ZONE_ID_UNKNOWN
    };
    let offset = utc_offset_minutes(season, tz.Bias, tz.StandardBias, tz.DaylightBias);
    Some(offset)
}

pub fn irect(r: &RECT) -> IRect {
    IRect::new(r.left, r.top, r.right, r.bottom)
}

/// `MAKEINTRESOURCEW(id)`.
pub const fn int_resource(id: u16) -> windows_sys::core::PCWSTR {
    id as usize as windows_sys::core::PCWSTR
}

/// A line for DebugView / a debugger (`OutputDebugStringW`).
pub fn debug_log(msg: &str) {
    let w = wide(&format!("RockyPet: {msg}\n"));
    // SAFETY: `w` is NUL-terminated.
    unsafe { OutputDebugStringW(w.as_ptr()) };
}

/// A GUI-subsystem exe started from a console has no stdout: attach to the parent's
/// console so `--version` / `--selftest` print there. Redirected output (pipes, files)
/// already works and is left alone.
pub fn attach_parent_console() {
    use windows_sys::Win32::System::Console::{GetStdHandle, STD_OUTPUT_HANDLE};
    // SAFETY: plain handle queries; AttachConsole fails harmlessly without a console.
    unsafe {
        let h = GetStdHandle(STD_OUTPUT_HANDLE);
        if h.is_null() || h as isize == -1 {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}
