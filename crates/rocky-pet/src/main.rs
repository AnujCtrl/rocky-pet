//! RockyPet.exe: Rocky from Project Hail Mary as a tiny native Windows desktop pet.
//! **Owned by W4.**
//!
//! `rocky-core` is the pet (physics, mind, rendering, mixing); this crate is the pure Win32
//! shell around it (`win/`), plus platform-neutral helpers that are unit-tested on Linux:
//!
//! | Module | What |
//! |---|---|
//! | [`cli`] | flags: `--autostart`, `--selftest`, `--version`, `--help`; the Run-key command |
//! | [`persist`] | settings/state JSON on disk: atomic writes, debounced saves, legacy migration |
//! | [`timing`] | tick deltas (clamped), timer periods, wall clock, time zone offset, run seed |
//! | [`gesture`] | click-versus-drag with the `SM_CXDRAG` threshold |
//! | [`menu_model`] | the shared tray / right-click menu and the tray tooltip |
//! | [`screen`] | monitor lookup, per-monitor sprite scale, the fullscreen rect rule |
//! | [`bubble_place`] | speech-bubble placement (W3's `place_bubble`, memoised while following) |
//! | [`ship_place`] | where the *Blip-A* ship window opens and how a drag keeps it on screen |
//! | [`petting`] | hover-petting: cursor travel over Rocky -> throttled `RockyPetStroke`s |
//! | [`pointer`] | the cursor elsewhere: throttled `CursorMoved`s, `TaskbarKnock`s |
//! | [`crashlog`] | `crash.log` entry format |
//! | [`selftest_core`] | the `--selftest` report and headless rocky-core checks |
//! | [`release`] | which release this exe is (decided by `build.rs`) |
//! | [`update`] | self-update: checks, downloads, the swap and its way back |
//!
//! Release builds use the GUI subsystem (no console window); debug builds keep the
//! console so `println!` debugging works.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

// Platform-neutral helpers; only the Windows shell uses most of them outside tests.
#[cfg_attr(not(windows), allow(dead_code))]
mod bubble_place;
#[cfg_attr(not(windows), allow(dead_code))]
mod cli;
#[cfg_attr(not(windows), allow(dead_code))]
mod crashlog;
#[cfg_attr(not(windows), allow(dead_code))]
mod gesture;
#[cfg_attr(not(windows), allow(dead_code))]
mod menu_model;
#[cfg_attr(not(windows), allow(dead_code))]
mod persist;
#[cfg_attr(not(windows), allow(dead_code))]
mod petting;
#[cfg_attr(not(windows), allow(dead_code))]
mod pointer;
#[cfg_attr(not(windows), allow(dead_code))]
mod release;
#[cfg_attr(not(windows), allow(dead_code))]
mod screen;
#[cfg_attr(not(windows), allow(dead_code))]
mod selftest_core;
#[cfg_attr(not(windows), allow(dead_code))]
mod ship_place;
#[cfg_attr(not(windows), allow(dead_code))]
mod timing;
#[cfg_attr(not(windows), allow(dead_code))]
mod update;

#[cfg(windows)]
mod win;

fn main() {
    let opts = cli::parse(std::env::args().skip(1));
    #[cfg(windows)]
    let code = win::main(opts);
    #[cfg(not(windows))]
    let code = headless_main(&opts);
    std::process::exit(code);
}

/// Everything but Windows: `--version`, `--help` and the headless rocky-core part of the
/// selftest work; the pet itself needs Windows (or wine).
#[cfg(not(windows))]
fn headless_main(opts: &cli::Opts) -> i32 {
    if opts.version {
        println!("{}", release::version_line(release::VERSION));
        return 0;
    }
    if opts.help {
        println!("{}", cli::USAGE);
        return 0;
    }
    if opts.selftest {
        let mut report = selftest_core::Report::default();
        selftest_core::core_checks(&mut report);
        report.push(
            "win32",
            selftest_core::Status::Skip,
            "not Windows: run the .exe under wine for the full selftest",
        );
        print!("{}", report.render());
        return report.exit_code();
    }
    eprintln!(
        "RockyPet is a Windows app. Build it with `just win` (x86_64-pc-windows-gnu) and run it \
         under wine, or run `RockyPet --selftest` here for the headless core checks."
    );
    2
}
