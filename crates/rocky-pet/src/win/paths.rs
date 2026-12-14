//! Where RockyPet keeps its files: `%APPDATA%\RockyPet\` (settings.json, state.json,
//! crash.log), plus the Python app's legacy `%USERPROFILE%\.rocky-pet\settings.json`.
//! Reading, migrating and atomic writing live in `crate::persist`.

use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::ptr::null_mut;

use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::UI::Shell::{
    FOLDERID_Profile, FOLDERID_RoamingAppData, SHGetKnownFolderPath,
};
use windows_sys::core::GUID;

use crate::persist::DataPaths;

/// Override the data directory (tests, portable runs, the selftest's session probe).
pub const DATA_DIR_ENV: &str = "ROCKYPET_DATA_DIR";

/// The data paths for this user.
pub fn data_paths() -> DataPaths {
    if let Some(dir) = std::env::var_os(DATA_DIR_ENV).filter(|d| !d.is_empty()) {
        return DataPaths::in_dir(PathBuf::from(dir), None);
    }
    let appdata = known_folder(&FOLDERID_RoamingAppData)
        .or_else(|| std::env::var_os("APPDATA").map(PathBuf::from))
        .unwrap_or_else(std::env::temp_dir);
    let legacy = known_folder(&FOLDERID_Profile)
        .or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from))
        .map(|home| home.join(".rocky-pet").join("settings.json"));
    DataPaths::in_dir(appdata.join("RockyPet"), legacy)
}

/// `SHGetKnownFolderPath(id)`.
pub fn known_folder(id: &GUID) -> Option<PathBuf> {
    let mut p = null_mut();
    // SAFETY: `p` receives a CoTaskMem string that we free below on every path.
    unsafe {
        let hr = SHGetKnownFolderPath(id, 0, null_mut(), &mut p);
        let result = if hr >= 0 && !p.is_null() {
            let len = (0..).take_while(|&i| *p.add(i) != 0).count();
            Some(PathBuf::from(OsString::from_wide(
                std::slice::from_raw_parts(p, len),
            )))
        } else {
            None
        };
        if !p.is_null() {
            CoTaskMemFree(p as *const _);
        }
        result
    }
}
