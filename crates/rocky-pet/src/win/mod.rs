//! The native Win32 shell around `rocky_core::Pet`: pure Win32 through `windows-sys`, no
//! GUI framework. See `app.rs` for how the pieces fit together.
//!
//! | Module | What |
//! |---|---|
//! | [`app`] | `App`: owns every window and subsystem, feeds `Input`s to `Pet`, applies `Output`s; the message loop |
//! | [`windows`] | window classes, the controller window, `Overlay` (a layered popup + its surface) |
//! | [`surface`] | `LayeredSurface`: a top-down 32-bpp premultiplied DIB section + `UpdateLayeredWindow` |
//! | [`input`] | Rocky's click / drag / right-click / hover-petting, the panel's hover / pick / drag-to-Rocky / close |
//! | [`ship_win`] | Rocky's ship *Blip-A*: the movable, minimizable, ship-shaped trophy window |
//! | [`tray`], [`menu`] | `Shell_NotifyIconW` v4 icon + balloons; the shared `TrackPopupMenuEx` menu |
//! | [`settings_dlg`] | the modeless native Settings window (common controls) |
//! | [`hotkey`], [`autostart`] | `RegisterHotKey`; the `HKCU\...\Run` entry |
//! | [`monitors`], [`fullscreen`] | `EnumDisplayMonitors` + DPI; the fullscreen-app probe |
//! | [`audio_out`] | the `waveOut` thread driven by `rocky_core::Mixer` |
//! | [`single_instance`], [`paths`], [`panic`] | mutex + AUMID; `%APPDATA%\RockyPet`; `crash.log` |
//! | [`update`] | self-update: the worker thread, the helper process, the uninstall key |
//! | [`http`], [`process`] | what it needs: WinHTTP GETs, silent `CreateProcessW` |
//! | [`selftest`], [`update_probe`] | `--selftest` |

pub mod app;
pub mod audio_out;
pub mod autostart;
pub mod fullscreen;
pub mod hotkey;
pub mod http;
pub mod input;
pub mod menu;
pub mod monitors;
pub mod panic;
pub mod paths;
pub mod process;
pub mod selftest;
pub mod settings_dlg;
pub mod ship_win;
pub mod single_instance;
pub mod surface;
pub mod tray;
pub mod update;
pub mod update_probe;
pub mod util;
pub mod windows;

use crate::cli::{Opts, USAGE};

/// Entry point on Windows; returns the process exit code.
pub fn main(opts: Opts) -> i32 {
    if opts.is_report() {
        util::attach_parent_console();
    }
    if opts.version {
        println!("{}", crate::release::version_line(crate::release::VERSION));
        return 0;
    }
    if opts.help {
        println!("{USAGE}");
        return 0;
    }
    if opts.finish_update {
        return update::run_helper(&paths::data_paths());
    }
    if let Some(name) = &opts.probe {
        if let Some(code) = update_probe::run(name) {
            return code;
        }
        return selftest::run_probe(name);
    }
    if opts.selftest {
        return selftest::run();
    }
    app::run(&opts)
}
