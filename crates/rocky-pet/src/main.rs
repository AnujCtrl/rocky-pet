//! RockyPet.exe. **Owned by W4.**
//!
//! PHASE 0 STUB: `--version` and a headless `--selftest` that drives `rocky-core` end to
//! end (pet -> sprites -> canvas, mixer). W4 replaces `run()` on Windows with the Win32
//! shell: controller window + message loop, layered windows, tray, hotkey, settings window,
//! waveOut thread, single instance, autostart, persistence, `--selftest` probes.

#![cfg_attr(windows, windows_subsystem = "windows")]

use rocky_core::gfx::render_rocky;
use rocky_core::{
    AnimClock, Canvas, IRect, Input, Mixer, Monitor, Output, PersistedState, Pet, Settings,
    Sprites, VERSION,
};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version") {
        println!("RockyPet {VERSION}");
        return;
    }
    if args.iter().any(|a| a == "--selftest") {
        println!("{}", selftest());
        return;
    }
    run();
}

#[cfg(windows)]
fn run() {
    // W4: the Win32 shell goes here.
}

#[cfg(not(windows))]
fn run() {
    eprintln!(
        "RockyPet is a Windows app. Build it with `cargo build --release --target \
         x86_64-pc-windows-gnu` and run it under wine, or run `RockyPet --selftest` here."
    );
    std::process::exit(2);
}

/// One monitor, three ticks, every `MoveAndRender` drawn at 2x, one mixer block.
fn selftest() -> String {
    let mut pet = Pet::new(Settings::default(), PersistedState::default(), 1);
    let mut out = Vec::new();
    let monitor = Monitor::with_bottom_taskbar(IRect::from_xywh(0, 0, 1920, 1080), 48, 96);
    pet.handle(Input::MonitorsChanged(vec![monitor]), &mut out);
    for i in 0..3u64 {
        pet.handle(
            Input::Tick {
                dt_ms: 33,
                now_ms: 1_765_000_000_000 + i * 33,
            },
            &mut out,
        );
    }

    let sprites = Sprites::load();
    let (mut canvas, mut clock, mut frames) = (Canvas::default(), AnimClock::new(), 0);
    for (i, o) in out.iter().enumerate() {
        if let Output::MoveAndRender { anim, .. } = o {
            let step = clock.tick(*anim, i as u64 * 33);
            render_rocky(sprites.frame(*anim, step), 2, &mut canvas);
            frames += 1;
        }
    }

    let mut mixer = Mixer::new();
    let mut block = [0i16; 1024];
    let playing = mixer.render(&mut block);
    format!(
        "rocky-core {VERSION}: outputs={} frames={frames} canvas={}x{} mixer_playing={playing} \
         settings_json_bytes={}",
        out.len(),
        canvas.w,
        canvas.h,
        Settings::default().to_json_pretty().len(),
    )
}
