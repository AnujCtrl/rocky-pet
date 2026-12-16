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
//! renderers, a full `App` session through the real message loop, the *Blip-A* ship window
//! and Rocky's activities driven end to end) each run in a child process
//! (`--selftest-probe <name>`). A crash there cannot take the report down, and a Phase 0
//! `todo!()` stub is reported as `skip` (exit code 77) instead of a failure.

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use rocky_core::gfx::{
    HitTarget, PanelView, ShipHit, place_bubble, render_prop, render_rocky, render_rocky_glow,
};
use rocky_core::io::TrophyId;
use rocky_core::mind::hotkey::{from_hotkey_control, to_hotkey_control, to_win32_hotkey};
use rocky_core::{
    ActivityKind, AnimKey, AnimState, Canvas, ChipItem, Direction, IRect, IVec2, Input, MenuCmd,
    Mixer, Output, PanelModel, PersistedState, Prop, Settings, Sound, Sprites,
};
use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{MOD_CONTROL, MOD_SHIFT, VK_ESCAPE};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GW_HWNDPREV, GetWindow, GetWindowRect, IsWindow, PostMessageW, SendMessageW, WM_CLOSE,
    WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
};

use super::app::{self, App, init_common_controls, with_app};
use super::audio_out::Device;
use super::single_instance::{self, Instance};
use super::tray::{self, Tray};
use super::util::{exe_path, irect, utc_offset_min};
use super::windows::{self as wins, Kind, Overlay};
use super::{autostart, fullscreen, hotkey, monitors, panic, paths};
use crate::persist::{self, DataPaths};
use crate::pointer::Button;
use crate::screen::{FALLBACK_MONITOR, monitor_at};
use crate::selftest_core::{EXIT_CORE_STUB, Report, Status, core_checks};

/// Crash-isolated probes, in report order.
pub const PROBES: [&str; 7] = [
    "hotkey", "bubble", "panel", "prop", "session", "ship", "activity",
];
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

    let offset = utc_offset_min();
    r.prefer(
        "time_zone",
        offset.is_some_and(|m| m.abs() <= 14 * 60),
        format!("GetTimeZoneInformation utc_offset_min={offset:?}"),
    );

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
    child_probe(&mut r, "update", &scratch.0);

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
    let rocky_style = style_check(Kind::Rocky, rocky.ex_style());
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
    let mut styles_ok = rocky_style.0;
    let mut styles = vec![rocky_style.1];
    for kind in [
        Kind::Bubble,
        Kind::Panel,
        Kind::Prop,
        Kind::Ghost,
        Kind::Ship,
        Kind::Activity,
    ] {
        let mut o = Overlay::new(kind, ctl);
        let ok = o.is_valid() && o.present(&plain, IVec2::new(work.left + 40, work.top + 40));
        results.push(format!("{kind:?}={ok}"));
        let (good, style) = style_check(kind, o.ex_style());
        styles_ok &= good;
        styles.push(style);
        o.destroy();
        if !ok {
            r.require("overlay_windows", false, results.join(" "));
            return;
        }
    }
    r.ok("overlay_windows", results.join(" "));
    r.require("window_styles", styles_ok, styles.join(" "));
}

/// Does a live window of `kind` have the extended styles it needs? Bubble, prop, activity
/// and drag ghost are fully click-through (`TRANSPARENT`) and never take the focus; the
/// panel takes clicks; Blip-A is a plain layered tool window (not topmost, so Rocky stays
/// above it, and activatable for `Esc`).
fn style_check(kind: Kind, ex: u32) -> (bool, String) {
    let has = |bit: u32| ex & bit != 0;
    let layered = has(WS_EX_LAYERED) && has(WS_EX_TOOLWINDOW);
    let good = layered
        && match kind {
            Kind::Bubble | Kind::Prop | Kind::Ghost | Kind::Activity => {
                has(WS_EX_TRANSPARENT) && has(WS_EX_TOPMOST) && has(WS_EX_NOACTIVATE)
            }
            Kind::Rocky | Kind::Panel => !has(WS_EX_TRANSPARENT) && has(WS_EX_TOPMOST),
            Kind::Ship => !has(WS_EX_TRANSPARENT) && !has(WS_EX_TOPMOST) && !has(WS_EX_NOACTIVATE),
            Kind::Controller | Kind::Settings => true,
        };
    let flag = |name: &str, bit: u32| {
        if has(bit) {
            format!("+{name}")
        } else {
            String::new()
        }
    };
    (
        good,
        format!(
            "{kind:?}=0x{ex:x}{}{}",
            flag("click_through", WS_EX_TRANSPARENT),
            flag("topmost", WS_EX_TOPMOST)
        ),
    )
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
        "ship" => in_session(data, ship_steps),
        "activity" => in_session(data, activity_steps),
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
        .as_chunks::<4>()
        .0
        .iter()
        .zip(plain.px.as_chunks::<4>().0)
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
        // Ladders and ziplines must never eat a click: the OS passes every one through.
        let click_through = o.ex_style() & WS_EX_TRANSPARENT != 0;
        let shown = o.os_visible();
        o.hide();
        let hidden = !o.os_visible();
        pass &= ok && canvas.size() == rect.size() && click_through && shown && hidden;
        parts.push(format!(
            "{name} {}x{} ULW={ok} click_through={click_through} hides={hidden}",
            canvas.w, canvas.h
        ));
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

/// Window-local `p` packed into a mouse message's `LPARAM`.
fn mouse_lparam(p: IVec2) -> LPARAM {
    ((u32::from(p.y as u16) << 16) | u32::from(p.x as u16)) as LPARAM
}

/// Deliver a mouse or key message to one of our windows, the way `DispatchMessageW` would
/// (no `App` borrow may be held).
fn send(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) {
    // SAFETY: our own window on this thread; plain values, no pointers.
    unsafe { SendMessageW(hwnd, msg, wp, lp) };
}

/// A left click at window-local `p`.
fn click(hwnd: HWND, p: IVec2) {
    send(hwnd, WM_LBUTTONDOWN, 1, mouse_lparam(p));
    send(hwnd, WM_LBUTTONUP, 0, mouse_lparam(p));
}

/// The window's rectangle as the OS has it.
fn os_rect(hwnd: HWND) -> IRect {
    let mut r = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    // SAFETY: valid out pointer; a dead window leaves it zeroed.
    unsafe { GetWindowRect(hwnd, &mut r) };
    irect(&r)
}

/// Feeds simulated 30 Hz ticks to the installed `App` (the timers are never pumped here,
/// so the probe owns time).
struct SimTicks {
    now_ms: u64,
}

impl SimTicks {
    fn run(&mut self, n: u32) {
        let _ = with_app(|a| {
            for _ in 0..n {
                self.now_ms += 33;
                a.feed(Input::Tick {
                    dt_ms: 33,
                    now_ms: self.now_ms,
                });
            }
        });
    }

    /// Tick until `done` holds (checked after every tick), at most `max` ticks.
    fn until(&mut self, max: u32, mut done: impl FnMut(&mut App) -> bool) -> Option<u32> {
        (1..=max).find(|_| {
            self.run(1);
            with_app(|a| done(a)).unwrap_or(false)
        })
    }
}

/// Opaque pixels of a canvas.
fn opaque_px(c: &Canvas) -> usize {
    c.px.as_chunks::<4>().0.iter().filter(|p| p[3] != 0).count()
}

/// Run `steps` on a real `App` with a returning user (no first-run intro to wait for) and a
/// data directory of its own, then quit it.
fn in_session(
    data: DataPaths,
    steps: fn(&mut SimTicks) -> Result<String, String>,
) -> (i32, String) {
    let now_s = crate::timing::unix_ms(std::time::SystemTime::now()) / 1000;
    let state = PersistedState {
        first_run: false,
        last_seen_epoch_s: now_s,
        ..Default::default()
    };
    let _ = std::fs::create_dir_all(&data.dir);
    let _ = std::fs::write(&data.state, state.to_json_pretty());
    let app = match App::create(data) {
        Ok(a) => a,
        Err(e) => return (1, format!("App::create: {e}")),
    };
    app::install(app);
    let _ = with_app(App::start);
    let mut t = SimTicks {
        now_ms: now_s * 1000,
    };
    let result = steps(&mut t);
    let _ = with_app(|a| a.feed(Input::QuitRequested));
    let exited = app::uninstall().is_some_and(|a| a.is_exiting());
    match result {
        Ok(detail) if exited => (0, detail),
        Ok(detail) => (1, format!("{detail} exit=false")),
        Err(why) => (1, why),
    }
}

/// Rocky's ship *Blip-A* end to end through a real `App`, driven by the same window
/// messages a user produces:
///
/// 1. `OpenShip` -> `ShowShip`: one `UpdateLayeredWindow`, on screen, a layered tool window
///    below the topmost overlays, inside the work area, reported to the core (`ShipOpened`
///    gives it the bronze deck as a roof) and ignored by the fullscreen probe.
/// 2. The shape: the corners and the channels beside the hub are transparent and no target;
///    every pod, crystal and button is one; any bare hull drags.
/// 3. Hover and click: hover repaints only on change, a trophy click makes Rocky talk.
/// 4. "Call": he builds a Xenonite ladder (a click-through prop window) and climbs onto the
///    deck, his feet exactly on its first row; the ladder is hidden on arrival (`HideProp`).
/// 5. A drag by the hull: the window and the roof move (`ShipMoved`), Rocky rides along.
/// 6. Hover-petting strokes and the sparkle render path.
/// 7. `[–]`: hidden to the tray, the roof is gone, Rocky drops back onto the taskbar.
/// 8. Re-open where it was, then `Esc` and Alt+F4 tuck it away without destroying it.
///
/// `Err` names the first step that failed, with what it saw.
fn ship_steps(t: &mut SimTicks) -> Result<String, String> {
    // Rocky lands on the floor of the first monitor.
    t.run(120);

    // 1. Open.
    let _ = with_app(|a| a.feed(Input::MenuAction(MenuCmd::OpenShip)));
    let opened = with_app(|a| {
        let w = &a.ship.win;
        let work = monitor_at(&a.monitors, w.rect.top_left()).work;
        let roof = a.pet.body().ship_roof().map(|p| (p.left, p.right, p.y));
        let style = style_check(Kind::Ship, w.ex_style());
        (
            w.hwnd,
            w.rect,
            w.os_visible(),
            work,
            roof,
            a.pet.is_ship_open(),
            a.ship.presents,
            a.ship.present_failures,
            style,
            a.own_windows().contains(&w.hwnd),
            a.rocky.win.hwnd,
        )
    })
    .map_err(|e| format!("app {e:?}"))?;
    let (ship, rect, visible, work, roof, core_open, presents, failures, style, ignored, rocky) =
        opened;
    let view = with_app(|a| a.ship.view().copied())
        .ok()
        .flatten()
        .ok_or("no ship view")?;
    // The bronze deck within the window; its top row is where his feet go.
    let deck = view.roof_rect_local();
    let on_deck = |window: IRect| window.top + deck.top;
    let roof_ok = roof
        == Some((
            (rect.left + deck.left) as f32,
            (rect.left + deck.right) as f32,
            on_deck(rect) as f32,
        ));
    let opened_ok = visible
        && core_open
        && presents >= 1
        && failures == 0
        && style.0
        && ignored
        && work.contains_rect(&rect)
        && rect.size() == view.size()
        && os_rect(ship) == rect
        && roof_ok;
    let mut detail = format!(
        "open: ULW={} visible={visible} rect={}x{}@({},{}) in_work={} roof={roof:?} roof_is_deck={roof_ok} {} fullscreen_ignored={ignored}",
        presents >= 1 && failures == 0,
        rect.width(),
        rect.height(),
        rect.left,
        rect.top,
        work.contains_rect(&rect),
        style.1,
    );
    if !opened_ok {
        return Err(detail);
    }

    // 2. The shape of the hull.
    let (empty_ok, clear_px, targets_ok) = with_app(|a| {
        let s = view.scale() as i32;
        let (w, h) = (view.size().x, view.size().y);
        let empty = |p: IVec2| a.ship.canvas.alpha(p.x, p.y) == 0 && a.ship.target_at(p).is_none();
        let corners = [(0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1)];
        // The channel on either side of the hub, between the wing and the hull.
        let channel = [(20, 130), (90, 130), (380, 130)].map(|(x, y)| (x * s, y * s));
        let empty_ok = corners
            .into_iter()
            .chain(channel)
            .all(|(x, y)| empty(IVec2::new(x, y)));
        let clear = (w * h) as usize - opaque_px(&a.ship.canvas);
        let aimed = |hit| view.hit_rect(hit).map(|r| view.hit(centre(r))) == Some(Some(hit));
        let pods = TrophyId::ALL.map(ShipHit::Trophy);
        let crystals = [ShipHit::Minimize, ShipHit::Close];
        let buttons = [
            ShipHit::CallRocky,
            ShipHit::StartFocus,
            ShipHit::GiveGift,
            ShipHit::OpenSettings,
        ];
        let targets_ok = pods.into_iter().chain(crystals).chain(buttons).all(aimed)
            && view.hit(view.grab_point()) == Some(ShipHit::TitleBar);
        (empty_ok, clear, targets_ok)
    })
    .map_err(|e| format!("app {e:?}"))?;
    let clear = clear_px as f32 / (rect.width() * rect.height()) as f32;
    detail += &format!(
        " | hull: click_through_corners_and_channels={empty_ok} transparent={:.1}% pods+crystals+buttons={targets_ok}",
        clear * 100.0
    );
    if !empty_ok || !targets_ok || !(0.4..0.6).contains(&clear) {
        return Err(detail);
    }

    // 3. Hit tests, hover, a trophy click.
    let targets = with_app(|a| {
        a.ship.view().map(|v| {
            let at = |hit| v.hit_rect(hit).map(centre).unwrap_or(IVec2::new(-1, -1));
            (
                at(ShipHit::Trophy(TrophyId::AstrophageVial)),
                at(ShipHit::Minimize),
                at(ShipHit::CallRocky),
                v.grab_point(),
            )
        })
    })
    .ok()
    .flatten()
    .ok_or("no ship layout")?;
    let (trophy_at, minimize_at, call_at, hull_at) = targets;
    let hits = with_app(|a| {
        (
            a.ship.target_at(trophy_at),
            a.ship.target_at(minimize_at),
            a.ship.target_at(hull_at),
        )
    })
    .map_err(|e| format!("app {e:?}"))?;
    let presents_before = with_app(|a| a.ship.presents).unwrap_or(0);
    send(ship, WM_MOUSEMOVE, 0, mouse_lparam(trophy_at));
    send(
        ship,
        WM_MOUSEMOVE,
        0,
        mouse_lparam(trophy_at + IVec2::new(1, 0)),
    );
    let (hover, hover_repaints) =
        with_app(|a| (a.ship.hover, a.ship.presents - presents_before)).unwrap_or((None, 0));
    click(ship, trophy_at);
    let bubble = with_app(|a| a.bubble.win.visible).unwrap_or(false);
    let hits_ok =
        hits == (
            Some(ShipHit::Trophy(TrophyId::AstrophageVial)),
            Some(ShipHit::Minimize),
            Some(ShipHit::TitleBar),
        ) && hover == Some(ShipHit::Trophy(TrophyId::AstrophageVial))
            && hover_repaints == 1
            && bubble;
    detail += &format!(
        " | hit: trophy={:?} minimize={:?} hull={:?} hover_repaints={hover_repaints} trophy_click_bubble={bubble}",
        hits.0, hits.1, hits.2
    );
    if !hits_ok {
        return Err(detail);
    }

    // 4. Call Rocky: a click-through ladder, then Rocky on the deck and the ladder gone.
    click(ship, call_at);
    let (mut ladder_seen, mut ladder_click_through, mut ladder_behind) = (false, true, true);
    let climbed = t.until(900, |a| {
        if a.prop.visible {
            ladder_seen = true;
            ladder_click_through &= a.prop.ex_style() & WS_EX_TRANSPARENT != 0;
            // SAFETY: walking the z-order from our own window.
            ladder_behind &= unsafe { GetWindow(a.prop.hwnd, GW_HWNDPREV) } == a.rocky.win.hwnd;
        }
        a.pet.body().is_on_ship()
    });
    t.run(2);
    let (prop_hidden, foot, deck_y) = with_app(|a| {
        (
            !a.prop.os_visible() && !a.prop.visible,
            a.rocky.foot,
            on_deck(a.ship.win.rect),
        )
    })
    .map_err(|e| format!("app {e:?}"))?;
    let climb_ok = climbed.is_some()
        && ladder_seen
        && ladder_click_through
        && ladder_behind
        && prop_hidden
        && foot.y == deck_y;
    detail += &format!(
        " | climb: ticks={climbed:?} ladder_seen={ladder_seen} ladder_click_through={ladder_click_through} ladder_behind_rocky={ladder_behind} ladder_hidden_after={prop_hidden} feet_on_deck={}",
        foot.y == deck_y
    );
    if !climb_ok {
        return Err(detail);
    }

    // 5. Drag the ship by its hull, two steps towards the screen centre.
    let toward = if centre(rect).x < work.left + work.width() / 2 {
        80
    } else {
        -80
    };
    let step = IVec2::new(toward, -30);
    let (before, foot_before) =
        with_app(|a| (a.ship.win.rect, a.rocky.foot)).map_err(|e| format!("app {e:?}"))?;
    send(ship, WM_LBUTTONDOWN, 1, mouse_lparam(hull_at));
    // The window follows the cursor, so each step is the same window-local offset.
    send(ship, WM_MOUSEMOVE, 1, mouse_lparam(hull_at + step));
    send(ship, WM_MOUSEMOVE, 1, mouse_lparam(hull_at + step));
    send(ship, WM_LBUTTONUP, 0, mouse_lparam(hull_at + IVec2::ZERO));
    let dragged = with_app(|a| {
        (
            a.ship.win.rect,
            a.stats.ship_moves,
            a.pet.body().ship_roof().map(|p| p.y),
            a.pet.body().is_on_ship(),
            a.rocky.foot,
            a.rocky.win.rect,
            a.ship.grab.is_none(),
        )
    })
    .map_err(|e| format!("app {e:?}"))?;
    let (after, moves, roof, aboard, foot_after, rocky_rect, released) = dragged;
    let moved = after.top_left() - before.top_left();
    let rode = foot_after - foot_before == moved && foot_after.y == on_deck(after);
    let drag_ok = moved == step * 2
        && moves == 2
        && released
        && os_rect(ship) == after
        && roof == Some(on_deck(after) as f32)
        && aboard
        && rode
        && os_rect(rocky) == rocky_rect;
    detail += &format!(
        " | drag: moved=({},{}) ShipMoved={moves} roof_follows={} rocky_rides_along={rode}",
        moved.x,
        moved.y,
        roof == Some(on_deck(after) as f32)
    );
    if !drag_ok {
        return Err(detail);
    }

    // 6. Hover-petting: rub across Rocky (real time: the shell throttles strokes), then
    //    the sparkle render path itself.
    let rub_at = with_app(|a| centre(IRect::from_pos_size(IVec2::ZERO, a.rocky.win.rect.size())))
        .map_err(|e| format!("app {e:?}"))?;
    for i in 0..12 {
        let x = if i % 2 == 0 { -12 } else { 12 };
        send(
            rocky,
            WM_MOUSEMOVE,
            0,
            mouse_lparam(rub_at + IVec2::new(x, 0)),
        );
        std::thread::sleep(Duration::from_millis(125));
        t.run(4);
    }
    let (strokes, core_sparkle) =
        with_app(|a| (a.stats.pet_strokes, a.rocky.sparkle)).unwrap_or((0, 0.0));
    let sparkle_px = with_app(|a| {
        let plain = opaque_px(&a.rocky.canvas);
        a.apply(Output::SetPetSparkle(0.8));
        let lit = opaque_px(&a.rocky.canvas);
        a.apply(Output::SetPetSparkle(0.0));
        let off = opaque_px(&a.rocky.canvas);
        (lit.saturating_sub(off), plain >= off)
    })
    .map_err(|e| format!("app {e:?}"))?;
    let pet_ok = strokes >= 3 && sparkle_px.0 > 0;
    detail += &format!(
        " | pet: strokes={strokes} core_sparkle={core_sparkle:.2} sparkle_px={}",
        sparkle_px.0
    );
    if !pet_ok {
        return Err(detail);
    }

    // 7. Minimize with `[–]`: hidden, the roof gone, Rocky back on the taskbar.
    let floor = work.bottom;
    let aboard = with_app(|a| a.pet.body().is_on_ship()).unwrap_or(false);
    click(ship, minimize_at);
    let tucked = with_app(|a| {
        (
            !a.ship.win.os_visible() && !a.ship.is_open(),
            !a.pet.is_ship_open() && a.pet.body().ship_roof().is_none(),
        )
    })
    .map_err(|e| format!("app {e:?}"))?;
    let landed = t.until(200, |a| {
        a.rocky.foot.y == floor && !a.pet.body().is_on_ship() && a.rocky.win.visible
    });
    let min_ok = tucked.0 && tucked.1 && landed.is_some();
    detail += &format!(
        " | minimize: hidden={} roof_gone={} was_aboard={aboard} dropped_to_taskbar={}",
        tucked.0,
        tucked.1,
        landed.is_some()
    );
    if !min_ok {
        return Err(detail);
    }

    // 8. Re-open where it was left, then Esc and Alt+F4 (WM_CLOSE) tuck it away again.
    let reopen = |key: u32| -> Result<(IRect, bool, bool), String> {
        let _ = with_app(|a| a.feed(Input::MenuAction(MenuCmd::OpenShip)));
        let shown = with_app(|a| (a.ship.win.rect, a.ship.win.os_visible()))
            .map_err(|e| format!("app {e:?}"))?;
        if key == WM_KEYDOWN {
            send(ship, WM_KEYDOWN, usize::from(VK_ESCAPE), 0);
        } else {
            send(ship, WM_CLOSE, 0, 0);
        }
        // SAFETY: IsWindow accepts any value.
        let alive = unsafe { IsWindow(ship) } != 0;
        let hidden =
            with_app(|a| !a.ship.win.os_visible() && !a.pet.is_ship_open()).unwrap_or(false);
        Ok((shown.0, shown.1 && hidden, alive))
    };
    let esc = reopen(WM_KEYDOWN)?;
    let alt_f4 = reopen(WM_CLOSE)?;
    let reopen_ok = esc.0 == after && esc.1 && alt_f4.1 && alt_f4.2;
    detail += &format!(
        " | reopen_in_place={} esc_hides={} alt_f4_hides={} window_kept={}",
        esc.0 == after,
        esc.1,
        alt_f4.1,
        alt_f4.2
    );
    let failures = with_app(|a| a.ship.present_failures).unwrap_or(1);
    if !reopen_ok || failures != 0 {
        return Err(format!("{detail} ship_present_failures={failures}"));
    }
    Ok(detail)
}

/// Start `kind` right now, the way the core does when the human asks for it.
fn start_activity(a: &mut App, kind: ActivityKind) -> bool {
    let mut out = Vec::new();
    let started = a.pet.start_activity(kind, &mut out);
    for o in out {
        a.apply(o);
    }
    started
}

/// The last row of `c` with anything opaque in it (-1 for an empty canvas).
fn last_opaque_row(c: &Canvas) -> i32 {
    let has = |y: &i32| (0..c.w as i32).any(|x| c.alpha(x, *y) != 0);
    (0..c.h as i32).rev().find(has).unwrap_or(-1)
}

/// Rocky's activities end to end through a real `App`:
///
/// 1. `climb.png` and `zip.png` decode (8 frames each, zip mirrored to the left) and show.
/// 2. Cursor polling: throttled `CursorMoved`s; three clicks on the taskbar are three
///    `TaskbarKnock`s and send him into the crawlspace.
/// 3. The activity window: a click-through overlay directly above Rocky's.
/// 4. He sinks into the hatch: nothing of him is drawn from the clip row down, then he is
///    gone, pops up where the human knocks, and climbs out whole.
/// 5. `HideActivity` leaves no window behind.
/// 6. Every activity shows something, and hiding Rocky clears the stage at once.
fn activity_steps(t: &mut SimTicks) -> Result<String, String> {
    let gone = |e| format!("app {e:?}");
    t.run(120);

    // 1. The climbing and zipping sheets.
    let sheets = with_app(|a| {
        let mut shown = true;
        for state in [AnimState::Climb, AnimState::Zip] {
            shown &= a.sprites.frame_count(state) == 8;
            for step in 0..8 {
                let frame = |dir| a.sprites.frame(AnimKey::looping(state, dir), step);
                let (right, left) = (frame(Direction::SE), frame(Direction::SW));
                let want = match state {
                    AnimState::Zip => right.mirrored(),
                    _ => right.clone(),
                };
                let mut canvas = Canvas::default();
                render_rocky(right, 2, &mut canvas);
                let mut o = Overlay::new(Kind::Rocky, std::ptr::null_mut());
                shown &= *left == want
                    && opaque_px(&canvas) > 4_000
                    && o.present(&canvas, IVec2::new(40, 40));
                o.destroy();
            }
        }
        shown
    })
    .map_err(gone)?;
    let mut detail = format!("sheets: climb+zip={sheets}");
    if !sheets {
        return Err(detail);
    }

    // 2. The cursor, and three knocks on the taskbar well away from Rocky.
    let calm = t.until(900, |a| a.pet.brain_state().is_free());
    let (spot, far, middle) = with_app(|a| {
        let work = monitor_at(&a.monitors, a.rocky.foot).work;
        let (third, y) = (work.width() / 3, work.bottom - 2);
        let mid = work.left + work.width() / 2;
        let (near, far) = if a.rocky.foot.x < mid {
            (work.right - third, work.left + third)
        } else {
            (work.left + third, work.right - third)
        };
        let middle = IVec2::new(mid, work.top + work.height() / 2);
        (IVec2::new(near, y), IVec2::new(far, y), middle)
    })
    .map_err(gone)?;
    let mut clock = 10_000;
    let mut mouse = |p: IVec2, down: bool| {
        clock += 33;
        let button = Button {
            down,
            pressed: false,
        };
        with_app(|a| a.watch_pointer(Some(p), clock, || button))
    };
    let before = with_app(|a| a.stats).map_err(gone)?;
    for dx in 0..30 {
        let _ = mouse(middle + IVec2::new(dx * 8, 0), false);
    }
    let _ = mouse(middle, true);
    let _ = mouse(middle, false);
    let after_sweep = with_app(|a| a.stats).map_err(gone)?;
    let moves = after_sweep.cursor_moves - before.cursor_moves;
    let mut knock = |t: &mut SimTicks, p: IVec2| {
        for down in [false, true, false] {
            let _ = mouse(p, down);
            t.run(1);
        }
    };
    for _ in 0..3 {
        knock(t, spot);
    }
    let (knocks, show) = with_app(|a| {
        (
            a.stats.knocks - before.knocks,
            a.pet.activity().map(|s| s.0),
        )
    })
    .map_err(gone)?;
    let knock_ok = calm.is_some()
        && (5..=9).contains(&moves)
        && after_sweep.knocks == before.knocks
        && knocks == 3
        && show == Some(ActivityKind::CrawlspaceInspection);
    detail += &format!(" | pointer: CursorMoved={moves}/30 TaskbarKnock={knocks} -> {show:?}");
    if !knock_ok {
        return Err(detail);
    }

    // 3. The overlay appears: click-through, directly above Rocky.
    let appeared = t.until(900, |a| a.activity.visible && a.activity.rect.area() > 1);
    let (style, shown, above) = with_app(|a| {
        // SAFETY: walking the z-order from our own window.
        let above = unsafe { GetWindow(a.rocky.win.hwnd, GW_HWNDPREV) };
        (
            style_check(Kind::Activity, a.activity.ex_style()),
            a.activity.os_visible() && os_rect(a.activity.hwnd) == a.activity.rect,
            above == a.activity.hwnd,
        )
    })
    .map_err(gone)?;
    detail += &format!(
        " | overlay: ticks={appeared:?} {} shown={shown} directly_above_rocky={above}",
        style.1
    );
    if appeared.is_none() || !style.0 || !shown || !above {
        return Err(detail);
    }

    // 4. Into the hatch, up again where the human knocks, and out.
    let (mut cut_frames, mut cut_clean) = (0, true);
    let mut watch_cut = |a: &mut App| {
        let top = a.rocky.win.rect.top;
        let Some(row) = a.rocky.clip_y.map(|y| (y - top).max(0)) else {
            return;
        };
        if a.rocky.win.visible && row < a.rocky.canvas.h as i32 {
            cut_frames += 1;
            cut_clean &= last_opaque_row(&a.rocky.canvas) < row;
        }
    };
    let inside = t.until(900, |a| {
        watch_cut(a);
        a.rocky.clip_y.is_some() && !a.rocky.win.visible
    });
    let sunk_hidden = with_app(|a| !a.rocky.win.os_visible()).map_err(gone)?;
    // He pulls the lid shut behind him, and then he listens.
    t.run(30);
    knock(t, far);
    let popped = t.until(600, |a| {
        watch_cut(a);
        a.rocky.win.visible
    });
    let popped_at = with_app(|a| a.rocky.foot.x - far.x).map_err(gone)?;
    let over = t.until(3_000, |a| {
        watch_cut(a);
        !a.activity.visible
    });
    let whole = with_app(|a| {
        let feet = last_opaque_row(&a.rocky.canvas);
        let floor = monitor_at(&a.monitors, a.rocky.foot).floor_y();
        a.rocky.clip_y.is_none()
            && a.rocky.win.os_visible()
            && a.rocky.foot.y == floor
            && a.rocky.win.rect.top + feet >= floor - 6 * a.rocky.scale as i32
    })
    .map_err(gone)?;
    let crawl_ok = inside.is_some()
        && sunk_hidden
        && popped.is_some()
        && popped_at.abs() <= 4
        && over.is_some()
        && cut_frames > 0
        && cut_clean
        && whole;
    detail += &format!(
        " | hatch: sinks={} clipped_frames={cut_frames} nothing_below_clip={cut_clean} pops_up_at_knock={}({popped_at:+} px) climbs_out_whole={whole}",
        inside.is_some() && sunk_hidden,
        popped.is_some() && popped_at.abs() <= 4,
    );
    if !crawl_ok {
        return Err(detail);
    }

    // 5. The stage is empty.
    let (hidden, scenes, failures) = with_app(|a| {
        (
            !a.activity.os_visible(),
            a.stats.scenes,
            a.stats.scene_failures,
        )
    })
    .map_err(gone)?;
    detail += &format!(" | HideActivity: hidden={hidden} scenes={scenes} failures={failures}");
    if !hidden || failures != 0 {
        return Err(detail);
    }

    // 6. Every activity, with his ship open for those that need it.
    let _ = with_app(|a| a.feed(Input::MenuAction(MenuCmd::OpenShip)));
    let mut shown = Vec::new();
    for kind in ActivityKind::ALL {
        let started = t.until(1_500, |a| {
            a.pet.brain_state().is_free() && start_activity(a, kind)
        });
        let seen = t.until(1_500, |a| {
            a.activity.visible
                && a.activity.rect.area() > 1
                && a.pet.activity().is_some_and(|(k, _)| k == kind)
        });
        let cleared = with_app(|a| {
            a.feed(Input::MenuAction(MenuCmd::ToggleHide));
            let cleared = !a.activity.os_visible() && a.rocky.clip_y.is_none();
            a.feed(Input::MenuAction(MenuCmd::ToggleHide));
            cleared
        })
        .map_err(gone)?;
        if started.is_none() || seen.is_none() || !cleared {
            return Err(format!(
                "{detail} | {kind:?}: started={started:?} seen={seen:?} cleared={cleared}"
            ));
        }
        shown.push(kind);
    }
    let failures = with_app(|a| a.stats.scene_failures).unwrap_or(1);
    detail += &format!(
        " | all: shown_and_cleared={}/{} failures={failures}",
        shown.len(),
        ActivityKind::ALL.len()
    );
    if failures != 0 {
        return Err(detail);
    }
    Ok(detail)
}
