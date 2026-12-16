//! "Launch on startup": the `RockyPet` value under
//! `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, holding the quoted exe path plus
//! `--autostart`. Inno Setup's "startup" task writes the same value.

use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};
use windows_sys::core::{PCWSTR, w};

use super::util::{exe_path, from_wide, wide};
use crate::cli::autostart_command;

const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const VALUE: PCWSTR = w!("RockyPet");

/// The command line for this exe.
pub fn command() -> Option<String> {
    exe_path().map(|p| autostart_command(&p.to_string_lossy()))
}

/// Add (pointing at this exe) or remove the Run entry.
pub fn set(enable: bool) -> Result<(), String> {
    // SAFETY: static key/value names; `data` outlives the call.
    let status = unsafe {
        if enable {
            let cmd = command().ok_or("cannot find RockyPet.exe's own path")?;
            let data = wide(&cmd);
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                RUN_KEY,
                VALUE,
                REG_SZ,
                data.as_ptr().cast(),
                (data.len() * 2) as u32,
            )
        } else {
            match RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, VALUE) {
                ERROR_FILE_NOT_FOUND => ERROR_SUCCESS,
                other => other,
            }
        }
    };
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(format!("registry error {status}"))
    }
}

/// The current Run entry, if any.
pub fn query() -> Option<String> {
    let mut buf = vec![0u16; 1024];
    let mut bytes = (buf.len() * 2) as u32;
    // SAFETY: `buf` is writable for `bytes` bytes.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            VALUE,
            RRF_RT_REG_SZ,
            null_mut(),
            buf.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    (status == ERROR_SUCCESS).then(|| from_wide(&buf))
}
