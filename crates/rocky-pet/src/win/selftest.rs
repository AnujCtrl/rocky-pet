//! `RockyPet.exe --selftest`: boots every OS surface the pet uses, prints one line per
//! probe and exits 0 when nothing failed (CI runs it on `windows-latest`; locally it runs
//! under wine + Xvfb).
//!
//! In-process probes cover the shell: AUMID, single-instance mutex, comctl32, data paths
//! and atomic saves, monitors + DPI, the fullscreen probe, window classes, the layered
//! windows (`UpdateLayeredWindow` for Rocky and every overlay surface), `waveOut`, the tray
//! icon, `RegisterHotKey`, the Run key and the headless rocky-core checks.
//!
//! Probes that need rocky-core code from W1-W3 (hotkey parser, bubble / panel / prop
//! renderers, a full `App` session through the real message loop) each run in a child
//! process (`--selftest-probe <name>`). A crash there cannot take the report down, and a
//! Phase 0 `todo!()` stub is reported as `skip` (exit code 77) instead of a failure.

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use rocky_core::gfx::{
    HitTarget, PanelView, place_bubble, render_prop, render_rocky, render_rocky_glow,
};
use rocky_core::mind::hotkey::{from_hotkey_control, to_hotkey_control, to_win32_hotkey};
use rocky_core::{
    AnimKey, Canvas, ChipItem, IRect, IVec2, Input, MenuCmd, Mixer, PanelModel, PersistedState,
    Prop, Settings, Sound, Sprites,
};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{MOD_CONTROL, MOD_SHIFT};
use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};

use super::app::{self, App, init_common_controls, with_app};
use super::audio_out::Device;
use super::single_instance::{self, Instance};
use super::tray::{self, Tray};
use super::util::exe_path;
use super::windows::{self as wins, Kind, Overlay};
use super::{autostart, fullscreen, hotkey, monitors, panic, paths};
use crate::persist::{self, DataPaths};
use crate::screen::FALLBACK_MONITOR;
use crate::selftest_core::{EXIT_CORE_STUB, Report, Status, core_checks};

/// Crash-isolated probes, in report order.
pub const PROBES: [&str; 5] = ["hotkey", "bubble", "panel", "prop", "session"];
/// Longest a probe may run before it is killed and reported as failed.
const PROBE_TIMEOUT: Duration = Duration::from_secs(30);

/// A scratch data directory for this selftest run, removed on drop.
struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("RockyPet-selftest-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `--selftest`.
pub fn run() -> i32 {
    let started = Instant::now();
    let scratch = Scratch::new();
    panic::install(scratch.0.join("crash.log"), false);
    let mut r = Report::default();

    let hr = single_instance::set_app_user_model_id();
    r.prefer(
        "aumid",
        hr >= 0,
        format!("AnujCtrl.RockyPet hr=0x{:08x}", hr as u32),
    );
    let _instance = match single_instance::acquire() {
        Instance::First(g) => {
            r.ok("single_instance", "created mutex RockyPet.SingleInstance");
            Some(g)
        }
        Instance::AlreadyRunning => {
            r.push(
                "single_instance",
                Status::Warn,
                "RockyPet.SingleInstance exists (another Rocky is running)",
            );
            None
        }
        Instance::Unknown(e) => {
            r.require("single_instance", false, format!("CreateMutexW error {e}"));
            None
        }
    };
    r.prefer(
        "comctl32",
        init_common_controls(),
        "InitCommonControlsEx(hotkey, trackbar, up-down)",
    );

    let real = paths::data_paths();
    r.ok(
        "paths",
        format!(
            "data={} legacy={}",
            real.dir.display(),
            real.legacy_settings
                .as_ref()
                .map_or_else(|| "-".into(), |p| p.display().to_string())
        ),
    );
    persistence_check(&mut r, &scratch.0);

    let mons = monitors::enumerate();
    let desc: Vec<String> = mons
        .iter()
        .map(|m| {
            format!(
                "{}x{}@({},{}) work_bottom={} dpi={}",
                m.bounds.width(),
                m.bounds.height(),
                m.bounds.left,
                m.bounds.top,
                m.work.bottom,
                m.dpi
            )
        })
        .collect();
    r.prefer(
        "monitors",
        !mons.is_empty(),
        format!("count={} [{}]", mons.len(), desc.join("; ")),
    );
    let primary = mons.first().copied().unwrap_or(FALLBACK_MONITOR);

    let fs = fullscreen::probe(&[]);
    r.ok(
        "fullscreen",
        format!(
            "fullscreen={} quns={:?} rect_rule={}",
            fs.fullscreen(),
            fs.quns,
            fs.rect_fullscreen
        ),
    );

    let classes = wins::register_classes(tray::load_app_icon(0));
    r.require(
        "window_classes",
        classes,
        "Controller, Rocky, Overlay, Settings",
    );
    let ctl = wins::create_controller();
    r.require(
        "controller",
        !ctl.is_null(),
        format!("hwnd_null={}", ctl.is_null()),
    );

    windows_check(&mut r, ctl, primary.work);
    audio_check(&mut r);

    let mut tray = Tray::new(ctl);
    let added = tray.add();
    tray.set_tip("Rocky selftest");
    r.prefer(
        "tray",
        added,
        format!("Shell_NotifyIconW(NIM_ADD, v4) added={added}"),
    );
    tray.remove();

    let (mods, vk) = (MOD_CONTROL | MOD_SHIFT, u32::from(b'R'));
    match hotkey::register(ctl, 99, mods, vk) {
        Ok(()) => {
            hotkey::unregister(ctl, 99);
            r.ok(
                "hotkey_os",
                "RegisterHotKey(Ctrl+Shift+R | MOD_NOREPEAT) ok",
            );
        }
        Err(e) => r.push(
            "hotkey_os",
            Status::Warn,
            format!("RegisterHotKey(Ctrl+Shift+R) error {e} (in use?)"),
        ),
    }

    r.require(
        "autostart",
        autostart::command().is_some(),
        format!(
            "command={} current={}",
            autostart::command().unwrap_or_default(),
            autostart::query().unwrap_or_else(|| "-".into())
        ),
    );

    core_checks(&mut r);

    for name in PROBES {
        child_probe(&mut r, name, &scratch.0);
    }

    // SAFETY: our controller.
    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::DestroyWindow(ctl) };
    r.ok("wall", format!("{} ms", started.elapsed().as_millis()));
    print!("{}", r.render());
    r.exit_code()
}

fn persistence_check(r: &mut Report, dir: &std::path::Path) {
    let p = DataPaths::in_dir(
        dir.join("data"),
        Some(dir.join("legacy").join("settings.json")),
    );
    let _ = std::fs::create_dir_all(dir.join("legacy"));
    let legacy = "{\n  \"hotkey\": \"Ctrl+Alt+P\",\n  \"volume\": 0.4,\n  \"first_run\": false,\n  \"interaction_interval\": 300\n}";
    let _ = std::fs::write(dir.join("legacy").join("settings.json"), legacy);
    let loaded = persist::load(&p);
    let migrated = loaded.migrated
        && loaded.settings.hotkey == "Ctrl+Alt+P"
        && loaded.settings.interaction_interval_s == 300
        && !loaded.state.first_run;
    let mut store = persist::Store::new(p.clone());
    let s = Settings {
        volume: 0.25,
        ..Default::default()
    };
    store.queue_settings(s.clone(), Instant::now());
    store.queue_state(PersistedState::default(), Instant::now());
    let written = store.flush();
    let reread = persist::load(&p);
    r.require(
        "persistence",
        migrated && written == 2 && reread.settings == s,
        format!(
            "legacy_migrated={migrated} atomic_writes={written} reread_ok={}",
            reread.settings == s
        ),
    );
}

/// Rocky's layered window with a real sprite frame, plus every overlay surface.
fn windows_check(r: &mut Report, ctl: HWND, work: IRect) {
    let t = Instant::now();
    let sprites = Sprites::load();
    let decode_ms = t.elapsed().as_secs_f64() * 1000.0;
    let mut rocky = Overlay::new(Kind::Rocky, ctl);
    let mut canvas = Canvas::default();
    let scale = 2;
    render_rocky(sprites.frame(AnimKey::default(), 0), scale, &mut canvas);
    let foot = work.bottom_center();
    let rect = rocky_core::anim::sprite_rect(foot, scale);
    let ulw = rocky.present(&canvas, rect.top_left());
    let moved = rocky.move_to(rect.top_left() + IVec2::new(-10, 0));
    r.require(
        "rocky_window",
        rocky.is_valid() && ulw && moved,
        format!(
            "UpdateLayeredWindow={ulw} move={moved} size={}x{} at=({},{}) feet_on_work_bottom={} corner_alpha={} decode_ms={decode_ms:.1}",
            canvas.w,
            canvas.h,
            rect.left,
            rect.top,
            rocky_core::anim::foot_of_sprite_rect(rect, scale) == foot,
            canvas.alpha(0, 0),
        ),
    );
    rocky.restack(None);
    rocky.destroy();

    // The other overlay kinds, painted with a plain translucent canvas (no W3 code).
    let mut plain = Canvas::new(120, 60);
    for y in 0..60 {
        for x in 0..120 {
            plain.put(x, y, [40, 60, 90, 200]);
        }
    }
    let mut results = Vec::new();
    for kind in [Kind::Bubble, Kind::Panel, Kind::Prop, Kind::Ghost] {
        let mut o = Overlay::new(kind, ctl);
        let ok = o.is_valid() && o.present(&plain, IVec2::new(work.left + 40, work.top + 40));
        results.push(format!("{kind:?}={ok}"));
        o.destroy();
        if !ok {
            r.require("overlay_windows", false, results.join(" "));
            return;
        }
    }
    r.ok("overlay_windows", results.join(" "));
}

fn audio_check(r: &mut Report) {
    match Device::open() {
        Ok(mut dev) => {
            let mut mixer = Mixer::new();
            mixer.set_master(0.0);
            mixer.play(Sound::Step, 0.0);
            let played = dev.play_one_block(&mut mixer, Duration::from_secs(3));
            r.prefer(
                "waveout",
                played,
                format!("waveOutOpen(44100 Hz mono s16, CALLBACK_EVENT) ok, block_done={played}"),
            );
        }
        Err(code) => r.push(
            "waveout",
            Status::Warn,
            format!("waveOutOpen failed: MMSYSERR {code} (no audio device)"),
        ),
    }
}

/// Run `--selftest-probe name` in a child process and record its outcome.
fn child_probe(r: &mut Report, name: &str, scratch: &std::path::Path) {
    let key = format!("probe.{name}");
    let Some(exe) = exe_path() else {
        r.require(&key, false, "cannot find RockyPet.exe");
        return;
    };
    let data = scratch.join(format!("probe-{name}"));
    let child = Command::new(exe)
        .arg("--selftest-probe")
        .arg(name)
        .env(paths::DATA_DIR_ENV, &data)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(e) => {
            r.require(&key, false, format!("spawn failed: {e}"));
            return;
        }
    };
    let deadline = Instant::now() + PROBE_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let mut stdout = String::new();
    let mut stderr = String::new();
    if let Some(mut o) = child.stdout.take() {
        let _ = o.read_to_string(&mut stdout);
    }
    if let Some(mut e) = child.stderr.take() {
        let _ = e.read_to_string(&mut stderr);
    }
    let last = |s: &str| {
        s.lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("")
            .trim()
            .to_owned()
    };
    match status.and_then(|s| s.code()) {
        Some(0) => r.ok(&key, last(&stdout)),
        Some(2) => r.push(&key, Status::Warn, last(&stdout)),
        Some(EXIT_CORE_STUB) => {
            let why = stderr
                .lines()
                .find(|l| l.contains("not yet implemented"))
                .unwrap_or("not yet implemented")
                .trim()
                .to_owned();
            r.push(&key, Status::Skip, format!("rocky-core stub: {why}"));
        }
        None if status.is_none() => r.require(&key, false, "timed out (killed)"),
        code => r.require(
            &key,
            false,
            format!(
                "exit={code:?} {} {}",
                last(&stdout),
                stderr
                    .lines()
                    .find(|l| l.contains("panicked"))
                    .unwrap_or("")
                    .trim()
            ),
        ),
    }
}

/// `--selftest-probe <name>`: exit 0 = ok, 2 = warn, 77 = core stub, else failure. The
/// last stdout line is the report detail.
pub fn run_probe(name: &str) -> i32 {
    let data = paths::data_paths();
    panic::install(data.crash_log.clone(), true);
    init_common_controls();
    if !wins::register_classes(tray::load_app_icon(0)) {
        println!("RegisterClassExW failed");
        return 1;
    }
    let work = monitors::enumerate()
        .first()
        .copied()
        .unwrap_or(FALLBACK_MONITOR)
        .work;
    let (code, detail) = match name {
        "hotkey" => probe_hotkey(),
        "bubble" => probe_bubble(work),
        "panel" => probe_panel(work),
        "prop" => probe_prop(work),
        "session" => probe_session(data),
        other => (1, format!("unknown probe {other:?}")),
    };
    println!("{detail}");
    code
}

fn probe_hotkey() -> (i32, String) {
    let seq = Settings::DEFAULT_HOTKEY;
    let parsed = to_win32_hotkey(seq, true);
    let control = to_hotkey_control(seq);
    let back = control.clone().map(from_hotkey_control);
    let Ok((mods, vk)) = parsed else {
        return (1, format!("to_win32_hotkey({seq}) = {parsed:?}"));
    };
    let round_trip = matches!(&back, Ok(Ok(s)) if s == seq);
    let registered = hotkey::register(std::ptr::null_mut(), 98, mods, vk);
    if registered.is_ok() {
        hotkey::unregister(std::ptr::null_mut(), 98);
    }
    let detail = format!(
        "{seq} -> mods=0x{mods:04x} vk=0x{vk:02x} control=0x{:04x} round_trip={round_trip} registered={}",
        control.unwrap_or(0),
        registered.is_ok()
    );
    match (round_trip, registered) {
        (false, _) => (1, detail),
        (true, Ok(())) => (0, detail),
        (true, Err(_)) => (2, detail),
    }
}

/// The centre pixel of `r`.
fn centre(r: IRect) -> IVec2 {
    IVec2::new(r.left + r.width() / 2, r.top + r.height() / 2)
}

/// `place_bubble` the way the shell uses it: mid-screen the tail tip lands exactly on the
/// anchor; at the very top there is no room above Rocky and the bubble flips below him.
fn probe_bubble(work: IRect) -> (i32, String) {
    let text = "Hello! I am Rocky. Fist my bump!";
    let mid = IVec2::new(work.left + work.width() / 2, work.bottom - 200);
    let top = IVec2::new(mid.x, work.top + 4);
    let normal = place_bubble(text, 2, mid, work);
    let flipped = place_bubble(text, 2, top, work);
    let mut o = Overlay::new(Kind::Bubble, std::ptr::null_mut());
    let ok = o.present(&normal.image.canvas, normal.rect.top_left())
        && o.present(&flipped.image.canvas, flipped.rect.top_left());
    o.destroy();
    let on_anchor = !normal.tail_up && normal.rect.top_left() + normal.image.tail_tip == mid;
    let inside = work.contains_rect(&normal.rect) && work.contains_rect(&flipped.rect);
    let pass = ok && on_anchor && flipped.tail_up && inside;
    (
        i32::from(!pass),
        format!(
            "place_bubble {}x{} tip_on_anchor={on_anchor} flips_below_at_top={} in_work_area={inside} UpdateLayeredWindow={ok}",
            normal.image.canvas.w, normal.image.canvas.h, flipped.tail_up
        ),
    )
}

fn probe_panel(work: IRect) -> (i32, String) {
    let model = PanelModel {
        title: "What is your favourite Astrophage fact?".into(),
        hint: "Click an answer".into(),
        chips: vec![
            ChipItem::new("It eats light", ""),
            ChipItem::new("It breeds on Venus", "Petrova line"),
            ChipItem::new("Taumoeba eats it", ""),
        ],
        anchor: IVec2::new(work.left + work.width() / 2, work.bottom - 300),
    };
    let scale = 2;
    let view = PanelView::layout(&model, scale);
    let chip = view.chip_rect(0).map(|c| view.hit_target(centre(c)));
    let close = view.hit_target(centre(view.close_rect()));
    let mut canvas = Canvas::default();
    view.render_target(close, &mut canvas);
    let ghost = view.render_ghost(0);
    let rect = view.screen_rect(model.anchor, work);
    let mut o = Overlay::new(Kind::Panel, std::ptr::null_mut());
    let ok = o.present(&canvas, rect.top_left());
    o.destroy();

    // The golden glow Rocky gets while that chip is dragged over him.
    let sprites = Sprites::load();
    let frame = sprites.frame(AnimKey::default(), 0);
    let (mut plain, mut glow) = (Canvas::default(), Canvas::default());
    render_rocky(frame, scale, &mut plain);
    render_rocky_glow(frame, scale, true, &mut glow);
    let ring_px = glow
        .px
        .chunks_exact(4)
        .zip(plain.px.chunks_exact(4))
        .filter(|(a, b)| a != b)
        .count();
    let mut rocky = Overlay::new(Kind::Rocky, std::ptr::null_mut());
    let glow_ok = rocky.present(&glow, IVec2::new(work.left + 40, work.top + 40));
    rocky.destroy();

    let pass = ok
        && glow_ok
        && ring_px > 0
        && chip == Some(Some(HitTarget::Chip(0)))
        && close == Some(HitTarget::Close)
        && ghost.w > 0;
    (
        i32::from(!pass),
        format!(
            "layout {}x{} hit(chip0)={chip:?} hit(close)={close:?} ghost={}x{} glow_ring_px={ring_px} UpdateLayeredWindow(panel)={ok} UpdateLayeredWindow(glow)={glow_ok}",
            view.size().x,
            view.size().y,
            ghost.w,
            ghost.h
        ),
    )
}

fn probe_prop(work: IRect) -> (i32, String) {
    let ladder = Prop::Ladder {
        x: work.left + 300,
        bottom_y: work.bottom,
        top_y: work.bottom - 400,
        progress: 1.0,
    };
    let zip = Prop::Zipline {
        from: IVec2::new(work.left + 300, work.bottom - 400),
        to: IVec2::new(work.left + 900, work.bottom - 100),
        sag: 40.0,
        progress: 0.5,
    };
    let mut o = Overlay::new(Kind::Prop, std::ptr::null_mut());
    let mut parts = Vec::new();
    let mut pass = true;
    for (name, prop) in [("ladder", ladder), ("zipline", zip)] {
        let (canvas, rect) = render_prop(&prop, 2);
        let ok = o.present(&canvas, rect.top_left());
        pass &= ok && canvas.size() == rect.size();
        parts.push(format!("{name} {}x{} ULW={ok}", canvas.w, canvas.h));
    }
    o.destroy();
    (i32::from(!pass), parts.join(", "))
}

/// A real `App` on the real message loop: ticks, hide/show, mute, the settings window,
/// then `WM_CLOSE` -> `QuitRequested` -> `SaveState` + `Exit`.
fn probe_session(data: DataPaths) -> (i32, String) {
    let state_path = data.state.clone();
    let app = match App::create(data) {
        Ok(a) => a,
        Err(e) => return (1, format!("App::create: {e}")),
    };
    let ctl = app.ctl;
    let tray_added = app.tray.added;
    app::install(app);
    let _ = with_app(App::start);
    let _ = with_app(|a| {
        a.feed(Input::HotkeyPressed);
        a.feed(Input::HotkeyPressed);
        a.feed(Input::MenuAction(MenuCmd::ToggleMute));
        a.feed(Input::MenuAction(MenuCmd::ToggleMute));
        a.feed(Input::MenuAction(MenuCmd::OpenSettings));
    });
    let dialog = with_app(|a| {
        let opened = a.settings_dlg.as_ref().map(|d| d.read_back());
        a.close_settings();
        opened
    })
    .ok()
    .flatten();
    // Let the 30 Hz timer run for a moment, then quit the way Windows would.
    let ctl_bits = ctl as isize;
    let closer = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(900));
        // SAFETY: posting to the controller of this process (or to a dead HWND, which fails).
        unsafe { PostMessageW(ctl_bits as HWND, WM_CLOSE, 0, 0) };
    });
    app::message_loop();
    let _ = closer.join();
    let Some(app) = app::uninstall() else {
        return (1, "app vanished".into());
    };
    let stats = app.stats;
    let exited = app.is_exiting();
    let hotkey = app.hotkeys.current.clone();
    let tray_removed = !app.tray.added;
    drop(app);
    let saved = std::fs::read_to_string(&state_path)
        .map(|s| PersistedState::from_json_lossy(&s).last_seen_epoch_s > 0)
        .unwrap_or(false);
    let detail = format!(
        "ticks={} frames_presented={} present_failures={} hotkey={hotkey:?} settings_dialog={} exit={exited} state_saved={saved} tray_added={tray_added} tray_removed={tray_removed}",
        stats.ticks,
        stats.presents,
        stats.present_failures,
        match &dialog {
            Some(Ok(_)) => "ok".to_owned(),
            Some(Err(e)) => format!("error({e})"),
            None => "not-opened".to_owned(),
        },
    );
    let pass = stats.ticks > 0
        && stats.presents > 0
        && stats.present_failures == 0
        && exited
        && saved
        && tray_removed
        && matches!(dialog, Some(Ok(_)));
    (i32::from(!pass), detail)
}
