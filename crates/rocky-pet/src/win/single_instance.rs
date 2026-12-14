//! One Rocky per user session: the AppUserModelID, the named mutex (shared with Inno
//! Setup's `AppMutex=`) and waking the running instance.

use std::ptr::null;

use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE};
use windows_sys::Win32::System::Threading::{CreateMutexW, Sleep};
use windows_sys::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW};
use windows_sys::core::{HRESULT, PCWSTR, w};

use super::windows::{CONTROLLER_CLASS, WM_APP_SHOW};

/// Must equal `AppMutex=` in `installer/RockyPet.iss`.
pub const MUTEX_NAME: PCWSTR = w!("RockyPet.SingleInstance");
/// Must equal `AppUserModelID:` in `installer/RockyPet.iss`.
pub const APP_USER_MODEL_ID: PCWSTR = w!("AnujCtrl.RockyPet");

/// Set the AUMID; call before creating any window. Returns the `HRESULT`.
pub fn set_app_user_model_id() -> HRESULT {
    // SAFETY: a static NUL-terminated string.
    unsafe { SetCurrentProcessExplicitAppUserModelID(APP_USER_MODEL_ID) }
}

/// Owns the mutex handle for the life of the process.
#[derive(Debug)]
pub struct InstanceGuard(HANDLE);

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        // SAFETY: we own the handle.
        unsafe { CloseHandle(self.0) };
    }
}

#[derive(Debug)]
pub enum Instance {
    /// We are the only Rocky; keep the guard alive.
    First(InstanceGuard),
    /// Another Rocky owns the mutex.
    AlreadyRunning,
    /// `CreateMutexW` failed (Win32 error); run anyway rather than never start.
    Unknown(u32),
}

/// Create (or open) the session-wide mutex.
pub fn acquire() -> Instance {
    // SAFETY: plain kernel object creation; the handle is owned by the returned guard.
    unsafe {
        let h = CreateMutexW(null(), 0, MUTEX_NAME);
        let err = GetLastError();
        if h.is_null() {
            return Instance::Unknown(err);
        }
        if err == ERROR_ALREADY_EXISTS {
            CloseHandle(h);
            return Instance::AlreadyRunning;
        }
        Instance::First(InstanceGuard(h))
    }
}

/// Ask the running instance to show Rocky (it may still be starting: retry for ~2 s).
pub fn wake_running_instance() -> bool {
    for _ in 0..20 {
        // SAFETY: FindWindowW/PostMessageW with static strings and no pointers.
        unsafe {
            let hwnd = FindWindowW(CONTROLLER_CLASS, null());
            if !hwnd.is_null() && PostMessageW(hwnd, WM_APP_SHOW, 0, 0) != 0 {
                return true;
            }
            Sleep(100);
        }
    }
    false
}
