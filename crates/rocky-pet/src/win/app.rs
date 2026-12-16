//! `App`: the Win32 shell around `rocky_core::Pet`.
//!
//! One UI thread. Every window procedure calls [`route`], which borrows the thread-local
//! `App` and turns the message into `Input`s; `App::feed` hands each to `Pet::handle` and
//! applies the returned `Output`s in order. Re-entrancy rules:
//!
//! * A message that arrives while the `App` is already borrowed (Win32 sends some
//!   synchronously from inside `ShowWindow`, `DestroyWindow`, `SetWindowTextW`, ...) gets
//!   default handling; display changes and app messages are re-posted instead of lost.
//! * Modal loops (`TrackPopupMenuEx`) run with no borrow held ([`Reply::Menu`]), so the
//!   tick timer keeps Rocky moving while a menu is open.

use std::cell::{Cell, RefCell};
use std::ptr::null_mut;
use std::time::{Instant, SystemTime};

use rocky_core::anim::{head_anchor, sprite_rect};
use rocky_core::gfx::activity_view::{clip_below, render_activity};
use rocky_core::gfx::bubble::ROCKY_BODY_SPAN_1X;
use rocky_core::gfx::{render_prop, render_rocky_fx};
use rocky_core::{
    ActivityScene, AnimClock, AnimKey, Canvas, Frame, IRect, IVec2, Input, Monitor, Output,
    PanelModel, Pet, Prop, Settings, Sprites,
};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::UI::Controls::{
    ICC_BAR_CLASSES, ICC_HOTKEY_CLASS, ICC_STANDARD_CLASSES, ICC_UPDOWN_CLASS,
    INITCOMMONCONTROLSEX, InitCommonControlsEx,
};
use windows_sys::Win32::UI::Shell::{NIN_SELECT, NINF_KEY};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, IsDialogMessageW, KillTimer,
    MA_NOACTIVATE, MSG, PBT_APMRESUMEAUTOMATIC, PostMessageW, PostQuitMessage, SPI_SETWORKAREA,
    SetTimer, TranslateMessage, WM_CLOSE, WM_CONTEXTMENU, WM_DESTROY, WM_DISPLAYCHANGE,
    WM_DPICHANGED, WM_ENDSESSION, WM_HOTKEY, WM_MOUSEACTIVATE, WM_POWERBROADCAST,
    WM_QUERYENDSESSION, WM_SETTINGCHANGE, WM_TIMECHANGE, WM_TIMER,
};

use super::audio_out::{AudioCmd, AudioOut};
use super::hotkey::{self, Hotkeys};
use super::input::PanelWin;
use super::settings_dlg::SettingsDlg;
use super::ship_win::ShipWin;
use super::single_instance::{self, Instance};
use super::tray::{self, Tray};
use super::update::{self, Updater};
use super::util::{
    cursor_if_known, cursor_pos, debug_log, loword, primary_button, utc_offset_min, wparam_point,
};
use super::windows::{
    self as wins, Kind, Overlay, WM_APP_REFRESH_MONITORS, WM_APP_SHOW, WM_APP_TRAY, WM_APP_UPDATE,
};
use super::{fullscreen, monitors, panic, paths};
use crate::bubble_place::{BubblePlacer, Placed};
use crate::cli::Opts;
use crate::gesture::Gesture;
use crate::menu_model::{self, TrayState};
use crate::persist::{self, DataPaths, Store};
use crate::petting::StrokeDetector;
use crate::pointer::{Button, CursorWatch, KnockDetector, knock_spot};
use crate::screen::{FALLBACK_MONITOR, monitor_at, scale_at};
use crate::timing::{
    DEFAULT_TICK_HZ, POLL_MS, TIME_ZONE_EVERY_POLLS, TOPMOST_EVERY_POLLS, TickClock, interval_ms,
    seed, unix_ms,
};

/// `SetTimer` ids on the controller.
pub const TIMER_TICK: usize = 1;
pub const TIMER_POLL: usize = 2;

/// `NIN_KEYSELECT` (Enter / Space on the focused tray icon), missing from windows-sys.
const NIN_KEYSELECT: u32 = NIN_SELECT | NINF_KEY;

/// Retry adding the tray icon this often (in polls) while Explorer is not there.
const TRAY_RETRY_POLLS: u32 = 10;

/// A click on the taskbar brings it in front of the overlays; this long (ms) after a knock
/// they are put back on top, so that the hatch he opens there is seen.
const KNOCK_RESTACK_MS: u64 = 120;

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    /// The settings window, for `IsDialogMessageW` in the loop (read without borrowing APP).
    pub(super) static DIALOG: Cell<HWND> = const { Cell::new(null_mut()) };
}

/// Why `with_app` could not run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoApp {
    /// Already borrowed further up the stack (a nested, synchronously sent message).
    Busy,
    /// Not created yet, or already torn down.
    Absent,
}

/// Run `f` on the thread's `App`.
pub fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Result<R, NoApp> {
    APP.with(|cell| {
        let mut guard = cell.try_borrow_mut().map_err(|_| NoApp::Busy)?;
        let app = guard.as_mut().ok_or(NoApp::Absent)?;
        Ok(f(app))
    })
}

/// What a message handler wants done with the message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reply {
    Ret(LRESULT),
    Default,
    /// Show the shared menu at this screen point (after the `App` borrow is released).
    Menu(IVec2),
}

/// What one picture of Rocky shows, to skip identical repaints.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Painted {
    /// The sprite frame, by address.
    frame: *const Frame,
    scale: u32,
    glow: bool,
    /// The window row from which on he is cut off (inside a floor hatch).
    cut: Option<i32>,
}

/// Rocky's own window.
pub struct RockyWin {
    pub win: Overlay,
    pub(super) canvas: Canvas,
    clock: AnimClock,
    /// The last picture drawn (repainted anyway while sparkles twinkle).
    last: Option<Painted>,
    /// The animation frame on screen, to redraw it at once when only the glow changes.
    shown: Option<(AnimKey, u32)>,
    /// `ActivityScene::rocky_clip_y`: he is climbing through a hatch in the taskbar, and
    /// nothing of him is drawn from this screen row down.
    pub clip_y: Option<i32>,
    /// The golden drop-hover glow: a panel chip is being dragged over Rocky.
    pub glow: bool,
    /// Warm-petting sparkles, 0.0 (off) ..= 1.0 (`Output::SetPetSparkle`).
    pub sparkle: f32,
    pub foot: IVec2,
    pub scale: u32,
    pub gesture: Gesture,
    /// Hover-petting: mouse moves over Rocky with no button held.
    pub strokes: StrokeDetector,
}

/// Counters for the selftest's session probe and diagnostics.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    pub ticks: u64,
    /// `UpdateLayeredWindow` repaints of Rocky that succeeded / failed.
    pub presents: u64,
    pub present_failures: u64,
    /// Drag steps of the ship window (each one a `ShipMoved`).
    pub ship_moves: u64,
    /// `RockyPetStroke`s sent.
    pub pet_strokes: u64,
    /// Activity scenes shown / failed to show.
    pub scenes: u64,
    pub scene_failures: u64,
    /// `CursorMoved`s and `TaskbarKnock`s sent.
    pub cursor_moves: u64,
    pub knocks: u64,
}

/// The speech bubble.
pub struct BubbleWin {
    pub win: Overlay,
    /// W3's `place_bubble` (tail on the anchor, flipped near the top), memoised.
    placer: BubblePlacer,
    anchor: IVec2,
    /// Offset of the tail tip from Rocky's head, so the bubble follows him.
    follow: Option<IVec2>,
}

pub struct App {
    pub ctl: HWND,
    pub pet: Pet,
    pub sprites: Sprites,
    /// The shell's copy of the settings (scale override, menu checks, settings window).
    pub settings: Settings,
    pub monitors: Vec<Monitor>,
    pub rocky: RockyWin,
    pub bubble: BubbleWin,
    pub panel: PanelWin,
    pub prop: Overlay,
    /// The things of the activity Rocky is busy with (`Output::ShowActivity`): one
    /// click-through window directly above him.
    pub activity: Overlay,
    /// Rocky's ship *Blip-A* (see `ship_win.rs`).
    pub ship: ShipWin,
    pub tray: Tray,
    pub tray_state: TrayState,
    pub hotkeys: Hotkeys,
    pub audio: AudioOut,
    pub store: Store,
    pub settings_dlg: Option<SettingsDlg>,
    /// Does nothing unless [`run`] puts a live one here.
    pub updater: Updater,
    clock: TickClock,
    tick_hz: u32,
    fullscreen: bool,
    out: Vec<Output>,
    exiting: bool,
    taskbar_created: u32,
    epoch: Instant,
    polls: u32,
    cursor: CursorWatch,
    knocks: KnockDetector,
    /// When (`mono_ms`) to put the overlays back on top after a knock.
    restack_due: Option<u64>,
    pub stats: Stats,
}

/// `InitCommonControlsEx` for the settings window's controls (comctl32 v6 via manifest).
pub fn init_common_controls() -> bool {
    let icc = INITCOMMONCONTROLSEX {
        dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
        dwICC: ICC_STANDARD_CLASSES | ICC_HOTKEY_CLASS | ICC_BAR_CLASSES | ICC_UPDOWN_CLASS,
    };
    // SAFETY: a properly sized struct.
    unsafe { InitCommonControlsEx(&icc) != 0 }
}

impl App {
    /// Create every window and subsystem (nothing is shown until the first tick).
    pub fn create(paths: DataPaths) -> Result<Self, String> {
        let loaded = persist::load(&paths);
        if !wins::register_classes(tray::load_app_icon(0)) {
            return Err(format!(
                "RegisterClassExW failed ({})",
                super::util::last_error()
            ));
        }
        let ctl = wins::create_controller();
        if ctl.is_null() {
            return Err(format!(
                "CreateWindowExW(controller) failed ({})",
                super::util::last_error()
            ));
        }
        let mut tray = Tray::new(ctl);
        tray.add();
        let settings = loaded.settings.clone();
        let pet = Pet::new(
            loaded.settings,
            loaded.state,
            seed(SystemTime::now(), std::process::id()),
        );
        Ok(Self {
            ctl,
            pet,
            sprites: Sprites::load(),
            settings,
            monitors: Vec::new(),
            rocky: RockyWin {
                win: Overlay::new(Kind::Rocky, ctl),
                canvas: Canvas::default(),
                clock: AnimClock::new(),
                last: None,
                shown: None,
                clip_y: None,
                glow: false,
                sparkle: 0.0,
                foot: IVec2::ZERO,
                scale: 2,
                gesture: Gesture::new(),
                strokes: StrokeDetector::new(),
            },
            bubble: BubbleWin {
                win: Overlay::new(Kind::Bubble, ctl),
                placer: BubblePlacer::default(),
                anchor: IVec2::ZERO,
                follow: None,
            },
            panel: PanelWin::new(ctl),
            prop: Overlay::new(Kind::Prop, ctl),
            activity: Overlay::new(Kind::Activity, ctl),
            ship: ShipWin::new(ctl),
            tray,
            tray_state: TrayState::default(),
            hotkeys: Hotkeys::default(),
            audio: AudioOut::start(),
            store: Store::new(paths),
            settings_dlg: None,
            updater: Updater::default(),
            clock: TickClock::new(),
            tick_hz: DEFAULT_TICK_HZ,
            fullscreen: false,
            out: Vec::with_capacity(16),
            exiting: false,
            taskbar_created: tray::taskbar_created_message(),
            epoch: Instant::now(),
            polls: 0,
            cursor: CursorWatch::new(),
            knocks: KnockDetector::new(),
            restack_due: None,
            stats: Stats::default(),
        })
    }

    /// Send the time zone, the monitors and the fullscreen state, then start the timers.
    pub fn start(&mut self) {
        self.refresh_time_zone();
        // The core's first tick sends the master volume; mute is the mixer's own switch.
        self.audio.send(AudioCmd::SetMuted(self.settings.muted));
        self.refresh_monitors(true);
        let probe = fullscreen::probe(&self.own_windows());
        if probe.fullscreen() {
            self.fullscreen = true;
            self.feed(Input::FullscreenChanged(true));
        }
        // SAFETY: timers on our controller window.
        unsafe {
            SetTimer(self.ctl, TIMER_TICK, interval_ms(self.tick_hz), None);
            SetTimer(self.ctl, TIMER_POLL, POLL_MS, None);
        }
    }

    /// Milliseconds since start, for `AnimClock`, sparkles and petting.
    pub(super) fn mono_ms(&self) -> u64 {
        self.epoch.elapsed().as_millis() as u64
    }

    pub fn is_exiting(&self) -> bool {
        self.exiting
    }

    /// Every RockyPet window (never counted as "a fullscreen app").
    pub fn own_windows(&self) -> Vec<HWND> {
        let mut v = vec![
            self.ctl,
            self.rocky.win.hwnd,
            self.bubble.win.hwnd,
            self.panel.win.hwnd,
            self.panel.ghost.hwnd,
            self.prop.hwnd,
            self.activity.hwnd,
            // An open Blip-A in front must never count as a fullscreen app.
            self.ship.win.hwnd,
        ];
        if let Some(d) = &self.settings_dlg {
            v.push(d.hwnd);
        }
        v
    }

    /// Give `input` to the pet and apply everything it answers, in order.
    pub fn feed(&mut self, input: Input) {
        if self.exiting {
            return;
        }
        let mut out = std::mem::take(&mut self.out);
        self.pet.handle(input, &mut out);
        for o in out.drain(..) {
            self.apply(o);
            if self.exiting {
                break;
            }
        }
        out.clear();
        self.out = out;
        self.sync_rocky_clip();
    }

    /// Apply one core output.
    pub fn apply(&mut self, o: Output) {
        match o {
            Output::MoveAndRender { pos, anim, visible } => {
                self.move_and_render(pos, anim, visible)
            }
            Output::ShowBubble { text, anchor } => self.show_bubble(text, anchor),
            Output::HideBubble => {
                self.bubble.win.hide();
                self.bubble.follow = None;
            }
            Output::ShowPanel(model) => self.show_panel(model),
            Output::HidePanel => self.hide_panel(),
            Output::ShowProp(prop) => self.show_prop(prop),
            Output::HideProp => self.prop.hide(),
            Output::PlaySound { sound, gain } => self.audio.send(AudioCmd::Play(sound, gain)),
            Output::SetMasterVolume(v) => self.audio.send(AudioCmd::SetMaster(v)),
            Output::UpdateTray { .. } => {
                if let Some(state) = TrayState::from_output(&o) {
                    self.tray.set_tip(&menu_model::tooltip(&state));
                    self.tray_state = state;
                }
            }
            Output::Notify { title, body } => {
                if !self.tray.balloon(&title, &body) {
                    debug_log(&format!("notify (no tray): {title}: {body}"));
                }
            }
            Output::ApplyHotkey(seq) => {
                if let Err(why) = self.hotkeys.apply(self.ctl, &seq) {
                    debug_log(&format!("hotkey {seq}: {why}"));
                    self.tray.balloon("Rocky's hotkey is not available", &why);
                }
            }
            Output::ApplyAutostart(on) => {
                if let Err(why) = super::autostart::set(on) {
                    debug_log(&format!("autostart {on}: {why}"));
                }
            }
            Output::SaveSettings(s) => {
                if s.muted != self.settings.muted {
                    self.audio.send(AudioCmd::SetMuted(s.muted));
                }
                let rescale = s.scale_override != self.settings.scale_override;
                self.settings = s.clone();
                self.store.queue_settings(s, Instant::now());
                if rescale {
                    self.ship_follow_screen();
                }
            }
            Output::SaveState(s) => self.store.queue_state(s, Instant::now()),
            Output::OpenSettingsDialog => self.open_settings(),
            Output::SetTimerHz(hz) => {
                if hz != self.tick_hz {
                    self.tick_hz = hz;
                    // SAFETY: re-arming an existing timer id replaces its period.
                    unsafe { SetTimer(self.ctl, TIMER_TICK, interval_ms(hz), None) };
                }
            }
            Output::Exit => self.shutdown(),
            Output::ShowShip(model) => self.show_ship(model),
            Output::UpdateShip(model) => self.update_ship(model),
            Output::HideShip => self.hide_ship(),
            Output::SetPetSparkle(level) => self.set_pet_sparkle(level),
            Output::ShowActivity(scene) => self.show_activity(&scene),
            Output::HideActivity => self.hide_activity(),
            Output::CheckForUpdates => self.check_for_updates(),
            Output::InstallUpdate => self.install_update(),
        }
    }

    // ----------------------------------------------------------------------------------
    // Rocky, bubble, props
    // ----------------------------------------------------------------------------------

    fn move_and_render(&mut self, pos: IVec2, anim: AnimKey, visible: bool) {
        if !visible {
            if self.rocky.gesture.is_active() {
                self.cancel_rocky_gesture();
            }
            self.rocky.strokes.reset();
            self.rocky.win.hide();
            return;
        }
        let scale = scale_at(&self.monitors, pos, self.settings.scale_override);
        let now = self.mono_ms();
        let step = self.rocky.clock.tick(anim, now);
        let rect = sprite_rect(pos, scale);
        // Rocky can also walk under a chip that is held still.
        let glow = self.drop_glow_over(rect);
        let key = Painted {
            frame: self.sprites.frame(anim, step),
            scale,
            glow,
            cut: cut_row(rect, self.rocky.clip_y),
        };
        self.rocky.shown = Some((anim, step));
        self.rocky.glow = glow;
        self.rocky.foot = pos;
        self.rocky.scale = scale;
        let appears = !self.rocky.win.visible;
        // Sparkles twinkle and drift with time: repaint every tick while there are any.
        if self.rocky.last != Some(key) || appears || self.rocky.sparkle > 0.0 {
            self.paint_rocky(rect, now);
        } else {
            self.rocky.win.move_to(rect.top_left());
        }
        if appears {
            self.restack();
        }
        self.follow_bubble();
    }

    /// Draw the current frame (`shown`) with the current glow, sparkles and clip at `rect`,
    /// in one `UpdateLayeredWindow`.
    fn paint_rocky(&mut self, rect: IRect, now: u64) {
        let Some((anim, step)) = self.rocky.shown else {
            return;
        };
        let (scale, glow) = (self.rocky.scale, self.rocky.glow);
        let frame = self.sprites.frame(anim, step);
        let key = Painted {
            frame,
            scale,
            glow,
            cut: cut_row(rect, self.rocky.clip_y),
        };
        let canvas = &mut self.rocky.canvas;
        render_rocky_fx(frame, scale, glow, self.rocky.sparkle, now, canvas);
        clip_below(canvas, rect, self.rocky.clip_y);
        let ok = self.rocky.win.present(canvas, rect.top_left());
        self.count_present(ok);
        self.rocky.last = ok.then_some(key);
    }

    fn count_present(&mut self, ok: bool) {
        if ok {
            self.stats.presents += 1;
        } else {
            self.stats.present_failures += 1;
        }
    }

    /// Is a panel chip being dragged with the cursor inside Rocky's window rect `rect`?
    /// (The same test `drop_hits_rocky` makes when the chip is dropped.)
    fn drop_glow_over(&self, rect: IRect) -> bool {
        self.panel.ghost.visible && rect.contains(cursor_pos())
    }

    /// Light or clear the golden drop-hover glow after a chip drag moved, started or ended,
    /// redrawing Rocky's current frame at once instead of on the next (maybe 5 Hz) tick.
    pub(super) fn sync_drop_glow(&mut self) {
        let glow = self.rocky.win.visible && self.drop_glow_over(self.rocky.win.rect);
        if glow == self.rocky.glow {
            return;
        }
        self.rocky.glow = glow;
        self.repaint_rocky();
    }

    /// `Output::SetPetSparkle`: start, change or stop the petting sparkles, redrawing the
    /// frame on screen at once (so they also vanish without waiting for a tick).
    fn set_pet_sparkle(&mut self, level: f32) {
        let level = if level.is_finite() {
            level.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if level == self.rocky.sparkle {
            return;
        }
        self.rocky.sparkle = level;
        self.repaint_rocky();
    }

    /// Redraw the animation frame on screen with the current glow, sparkles and clip.
    fn repaint_rocky(&mut self) {
        if self.rocky.win.visible {
            self.paint_rocky(self.rocky.win.rect, self.mono_ms());
        }
    }

    /// A scene may come or go without a new picture of Rocky (the human calls him out of the
    /// taskbar, say): once all outputs are applied, what is on screen has to match its clip.
    fn sync_rocky_clip(&mut self) {
        let cut = cut_row(self.rocky.win.rect, self.rocky.clip_y);
        if self.rocky.last.is_some_and(|p| p.cut != cut) {
            self.repaint_rocky();
        }
    }

    fn show_bubble(&mut self, text: String, anchor: IVec2) {
        let scale = scale_at(&self.monitors, anchor, self.settings.scale_override);
        let work = monitor_at(&self.monitors, anchor).work;
        // Where the core has him now: his window moves at the end of this tick.
        let foot = self.pet.body().pose().0.round();
        let follows = self.rocky.win.visible && self.pet.bubble_follows();
        self.bubble.anchor = anchor;
        self.bubble.follow = follows.then(|| anchor - head_anchor(foot, scale));
        let mut span = ROCKY_BODY_SPAN_1X * scale as i32;
        if follows {
            span = span.max(foot.y - anchor.y);
        }
        let appears = !self.bubble.win.visible;
        let placed = self.bubble.placer.place(&text, scale, anchor, span, work);
        present_bubble(&mut self.bubble.win, placed);
        if appears {
            self.restack();
        }
    }

    pub(super) fn follow_bubble(&mut self) {
        if let Some(offset) = self.bubble.follow
            && self.bubble.win.visible
            && self.pet.bubble_follows()
        {
            let anchor = head_anchor(self.rocky.foot, self.rocky.scale) + offset;
            if anchor != self.bubble.anchor {
                self.bubble.anchor = anchor;
                let span = self.rocky.foot.y - anchor.y;
                let work = monitor_at(&self.monitors, anchor).work;
                if let Some(placed) = self.bubble.placer.follow(anchor, span, work) {
                    present_bubble(&mut self.bubble.win, placed);
                }
            }
        }
    }

    /// `Output::ShowActivity`: the scene, carried item included, in one `UpdateLayeredWindow`
    /// directly above Rocky. It arrives before this tick's `MoveAndRender`, which then draws
    /// him with the scene's clip.
    fn show_activity(&mut self, scene: &ActivityScene) {
        self.rocky.clip_y = scene.rocky_clip_y;
        let scale = self.pet.body().scale().max(1);
        let (canvas, rect) = render_activity(scene, scale);
        let appears = !self.activity.visible;
        if self.activity.present(&canvas, rect.top_left()) {
            self.stats.scenes += 1;
            if appears {
                self.restack();
            }
        } else {
            self.stats.scene_failures += 1;
            self.activity.hide();
        }
    }

    /// `Output::HideActivity`: the stage is empty and Rocky is whole again.
    fn hide_activity(&mut self) {
        self.rocky.clip_y = None;
        self.activity.hide();
    }

    fn show_prop(&mut self, prop: Prop) {
        let at = match prop {
            Prop::Ladder { x, bottom_y, .. } => IVec2::new(x, bottom_y - 1),
            Prop::Zipline { from, .. } => from,
        };
        let scale = scale_at(&self.monitors, at, self.settings.scale_override);
        let (canvas, rect) = render_prop(&prop, scale);
        if self.prop.present(&canvas, rect.top_left()) {
            self.prop.restack(Some(self.rocky.win.hwnd));
        }
    }

    // ----------------------------------------------------------------------------------
    // Panel (input handling lives in `input.rs`)
    // ----------------------------------------------------------------------------------

    fn show_panel(&mut self, model: PanelModel) {
        let scale = scale_at(&self.monitors, model.anchor, self.settings.scale_override);
        let work = monitor_at(&self.monitors, model.anchor).work;
        self.panel.open(model, scale, work);
        self.restack();
        self.sync_drop_glow();
        self.hotkeys.set_escape(self.ctl, true);
    }

    fn hide_panel(&mut self) {
        self.panel.close();
        self.sync_drop_glow();
        self.hotkeys.set_escape(self.ctl, false);
    }

    // ----------------------------------------------------------------------------------
    // Controller messages
    // ----------------------------------------------------------------------------------

    fn on_controller(&mut self, msg: u32, wp: WPARAM, lp: LPARAM) -> Reply {
        match msg {
            WM_TIMER => {
                match wp {
                    TIMER_TICK => self.on_tick(),
                    TIMER_POLL => self.on_poll(),
                    _ => {}
                }
                Reply::Ret(0)
            }
            WM_HOTKEY => {
                match wp as i32 {
                    hotkey::ID_TOGGLE => self.feed(Input::HotkeyPressed),
                    hotkey::ID_PANEL_ESCAPE => self.feed(Input::PanelDismiss),
                    _ => {}
                }
                Reply::Ret(0)
            }
            WM_APP_SHOW => {
                self.feed(Input::ShowRequested);
                Reply::Ret(0)
            }
            WM_APP_TRAY => match u32::from(loword(lp as usize)) {
                NIN_SELECT | NIN_KEYSELECT => {
                    self.feed(Input::ShowRequested);
                    Reply::Ret(0)
                }
                WM_CONTEXTMENU => Reply::Menu(wparam_point(wp)),
                _ => Reply::Ret(0),
            },
            WM_APP_UPDATE => {
                self.on_update_message();
                Reply::Ret(0)
            }
            WM_DISPLAYCHANGE | WM_DPICHANGED | WM_APP_REFRESH_MONITORS => {
                self.refresh_monitors(false);
                Reply::Ret(0)
            }
            WM_SETTINGCHANGE if wp == SPI_SETWORKAREA as usize => {
                self.refresh_monitors(false);
                Reply::Ret(0)
            }
            WM_POWERBROADCAST if wp == PBT_APMRESUMEAUTOMATIC as usize => {
                // Back from sleep: the first tick after resume starts from dt = 0.
                self.clock.reset();
                self.refresh_time_zone();
                Reply::Ret(1)
            }
            WM_TIMECHANGE => {
                self.refresh_time_zone();
                Reply::Ret(0)
            }
            WM_QUERYENDSESSION => Reply::Ret(1),
            WM_ENDSESSION => {
                if wp != 0 {
                    // Windows may end the process as soon as this returns: save now.
                    self.feed(Input::QuitRequested);
                    self.store.flush();
                }
                Reply::Ret(0)
            }
            WM_CLOSE => {
                self.feed(Input::QuitRequested);
                Reply::Ret(0)
            }
            m if m == self.taskbar_created && m != 0 => {
                self.tray.add();
                Reply::Ret(0)
            }
            _ => Reply::Default,
        }
    }

    fn on_tick(&mut self) {
        self.stats.ticks += 1;
        self.watch_pointer(cursor_if_known(), self.mono_ms(), primary_button);
        let dt_ms = self.clock.advance(Instant::now());
        let now_ms = unix_ms(SystemTime::now());
        self.feed(Input::Tick { dt_ms, now_ms });
    }

    /// What Rocky notices of the mouse elsewhere on the desktop, once per tick: the cursor
    /// at `at` (throttled `CursorMoved`s) and clicks on the taskbar or on something of the
    /// current activity (`TaskbarKnock`). `button` is only asked for over one of those, and
    /// not over our own windows: a click on Rocky is a `RockyClick`.
    pub(super) fn watch_pointer(
        &mut self,
        at: Option<IVec2>,
        now: u64,
        button: impl FnOnce() -> Button,
    ) {
        if let Some(p) = at {
            if self.cursor.poll(p, now) {
                self.stats.cursor_moves += 1;
                self.feed(Input::CursorMoved { pos: p.as_vec2() });
            }
            let on_spot = self.pet.is_visible() && self.is_knock_spot(p) && !wins::is_ours_at(p);
            if self.knocks.poll(on_spot, button) {
                self.stats.knocks += 1;
                self.restack_due = Some(now + KNOCK_RESTACK_MS);
                self.feed(Input::TaskbarKnock { pos: p.as_vec2() });
            }
        }
        if self.restack_due.is_some_and(|due| now >= due) {
            self.restack_due = None;
            self.restack();
        }
    }

    fn is_knock_spot(&self, p: IVec2) -> bool {
        let mon = monitor_at(&self.monitors, p);
        let scale = mon.sprite_scale(self.settings.scale_override);
        // A scene with nothing to see yet is a single transparent pixel.
        let stage = Some(self.activity.rect).filter(|r| self.activity.visible && r.area() > 1);
        knock_spot(p, &mon, scale, stage, self.pet.activity().is_some())
    }

    /// Tell the core the local time zone (for the base-6 clock and the night watch).
    fn refresh_time_zone(&mut self) {
        match utc_offset_min() {
            Some(minutes) => self.pet.set_utc_offset_minutes(minutes),
            None => debug_log("GetTimeZoneInformation failed; keeping the last time zone"),
        }
    }

    fn on_poll(&mut self) {
        self.polls = self.polls.wrapping_add(1);
        let fs = fullscreen::probe(&self.own_windows()).fullscreen();
        if fs != self.fullscreen {
            self.fullscreen = fs;
            self.feed(Input::FullscreenChanged(fs));
        }
        self.store.flush_if_due(Instant::now());
        if let Some(e) = self.store.last_error.take() {
            debug_log(&format!("save failed: {e}"));
        }
        if self.polls.is_multiple_of(TOPMOST_EVERY_POLLS) && !self.exiting {
            self.restack();
        }
        if self.polls.is_multiple_of(TIME_ZONE_EVERY_POLLS) {
            self.refresh_time_zone();
        }
        if !self.tray.added && self.polls.is_multiple_of(TRAY_RETRY_POLLS) {
            self.tray.add();
        }
        self.poll_updates();
    }

    /// Re-assert z-order: Rocky topmost, the prop just under him, the activity just above
    /// him, then the bubble, the panel and its ghost. Also run when one of them appears: a
    /// window that was hidden comes back wherever it was in the stack.
    pub(super) fn restack(&self) {
        self.rocky.win.restack(None);
        self.prop.restack(Some(self.rocky.win.hwnd));
        self.activity.restack(None);
        self.bubble.win.restack(None);
        self.panel.win.restack(None);
        self.panel.ghost.restack(None);
    }

    /// Re-read the monitors and tell the core if anything changed (or `force`).
    pub fn refresh_monitors(&mut self, force: bool) {
        let mut found = monitors::enumerate();
        if found.is_empty() {
            found.push(FALLBACK_MONITOR);
        }
        if force || found != self.monitors {
            self.monitors.clone_from(&found);
            self.feed(Input::MonitorsChanged(found));
            self.ship_follow_screen();
        }
    }

    // ----------------------------------------------------------------------------------
    // Settings window and shutdown
    // ----------------------------------------------------------------------------------

    fn open_settings(&mut self) {
        if let Some(d) = &self.settings_dlg {
            d.focus();
            return;
        }
        match SettingsDlg::open(&self.settings) {
            Some(d) => {
                DIALOG.with(|c| c.set(d.hwnd));
                self.settings_dlg = Some(d);
            }
            None => debug_log("could not open the settings window"),
        }
    }

    /// Close the settings window (OK, Cancel, Esc, the close box, or shutdown).
    pub fn close_settings(&mut self) {
        if let Some(mut d) = self.settings_dlg.take() {
            DIALOG.with(|c| c.set(null_mut()));
            d.destroy();
        }
        // Undo any "Test voice" preview (its volume, and its unmute).
        self.audio
            .send(AudioCmd::SetMaster(self.settings.effective_volume()));
        self.audio.send(AudioCmd::SetMuted(self.settings.muted));
    }

    /// Tear everything down and leave the message loop (`Output::Exit`).
    pub fn shutdown(&mut self) {
        if self.exiting {
            return;
        }
        self.exiting = true;
        // SAFETY: our timers on our window.
        unsafe {
            KillTimer(self.ctl, TIMER_TICK);
            KillTimer(self.ctl, TIMER_POLL);
        }
        self.store.flush();
        self.hotkeys.unregister_all(self.ctl);
        self.tray.remove();
        if let Some(mut d) = self.settings_dlg.take() {
            DIALOG.with(|c| c.set(null_mut()));
            d.destroy();
        }
        self.panel.destroy();
        self.ship.destroy();
        self.rocky.win.destroy();
        self.bubble.win.destroy();
        self.prop.destroy();
        self.activity.destroy();
        self.audio.shutdown();
        // SAFETY: our controller; its WM_DESTROY posts WM_QUIT.
        unsafe { DestroyWindow(self.ctl) };
    }

    fn on_message(&mut self, kind: Kind, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Reply {
        match kind {
            Kind::Controller => self.on_controller(msg, wp, lp),
            Kind::Rocky => self.on_rocky(msg, wp, lp),
            Kind::Panel => self.on_panel(msg, wp, lp),
            Kind::Settings => self.on_settings(hwnd, msg, wp, lp),
            Kind::Ship => self.on_ship(msg, wp, lp),
            Kind::Bubble | Kind::Prop | Kind::Ghost | Kind::Activity => Reply::Default,
        }
    }
}

/// The row of a window at `rect` from which on the screen rows at and below `clip_y` are cut
/// off (`None` when all of it is visible).
fn cut_row(rect: IRect, clip_y: Option<i32>) -> Option<i32> {
    let row = clip_y?.saturating_sub(rect.top).max(0);
    (row < rect.height()).then_some(row)
}

/// Show a placed bubble: paint it when its image changed (or the window was hidden),
/// otherwise just move the window.
fn present_bubble(win: &mut Overlay, placed: Placed<'_>) {
    if placed.repaint || !win.visible {
        win.present(&placed.image.canvas, placed.rect.top_left());
    } else {
        win.move_to(placed.rect.top_left());
    }
}

/// Every RockyPet window procedure ends up here.
pub fn route(kind: Option<Kind>, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY (all DefWindowProcW / PostMessageW calls below): forwarding our own window's
    // message unchanged, or re-posting it with no pointers.
    let default = || unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
    let Some(kind) = kind else {
        return default();
    };
    match (kind, msg) {
        (Kind::Controller, WM_DESTROY) => {
            // SAFETY: ends this thread's message loop.
            unsafe { PostQuitMessage(0) };
            return 0;
        }
        (
            Kind::Rocky | Kind::Panel | Kind::Bubble | Kind::Prop | Kind::Ghost | Kind::Activity,
            WM_MOUSEACTIVATE,
        ) => {
            return MA_NOACTIVATE as LRESULT;
        }
        _ => {}
    }
    match with_app(|app| app.on_message(kind, hwnd, msg, wp, lp)) {
        Ok(Reply::Ret(r)) => r,
        Ok(Reply::Default) | Err(NoApp::Absent) => default(),
        Ok(Reply::Menu(at)) => {
            show_menu(at);
            0
        }
        Err(NoApp::Busy) => {
            if kind == Kind::Ship && msg == WM_CLOSE {
                // Default handling would destroy the ship: minimize it once we are free.
                // SAFETY: see above.
                unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
                return 0;
            }
            if kind == Kind::Controller {
                let deferred = match msg {
                    WM_DISPLAYCHANGE | WM_DPICHANGED => Some((WM_APP_REFRESH_MONITORS, 0, 0)),
                    WM_SETTINGCHANGE if wp == SPI_SETWORKAREA as usize => {
                        Some((WM_APP_REFRESH_MONITORS, 0, 0))
                    }
                    WM_APP_SHOW | WM_APP_TRAY | WM_HOTKEY | WM_APP_REFRESH_MONITORS => {
                        Some((msg, wp, lp))
                    }
                    _ => None,
                };
                if let Some((m, w, l)) = deferred {
                    // SAFETY: see above.
                    unsafe { PostMessageW(hwnd, m, w, l) };
                    return 0;
                }
            }
            default()
        }
    }
}

/// The shared menu (tray and Rocky's right-click), run with no `App` borrow held.
fn show_menu(at: IVec2) {
    let Ok((owner, entries)) = with_app(|a| {
        (
            a.ctl,
            menu_model::entries(&a.tray_state, a.settings.free_roam, a.updater.offer()),
        )
    }) else {
        return;
    };
    if let Some(cmd) = super::menu::track(owner, &entries, at) {
        let _ = with_app(|a| a.feed(Input::MenuAction(cmd)));
    }
}

/// The message loop (with `IsDialogMessageW` for the settings window's Tab/Enter/Esc).
pub fn message_loop() {
    // SAFETY: a standard GetMessage loop on this thread.
    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        loop {
            let r = GetMessageW(&mut msg, null_mut(), 0, 0);
            if r == 0 || r == -1 {
                break;
            }
            let dlg = DIALOG.with(Cell::get);
            if !dlg.is_null() && IsDialogMessageW(dlg, &msg) != 0 {
                continue;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

/// Run the pet until it quits. Returns the process exit code.
pub fn run(opts: &Opts) -> i32 {
    let paths = paths::data_paths();
    panic::install(paths.crash_log.clone(), false);
    single_instance::set_app_user_model_id();
    let mut instance = match single_instance::acquire() {
        Instance::AlreadyRunning => {
            single_instance::wake_running_instance();
            return 0;
        }
        Instance::First(guard) => Some(guard),
        Instance::Unknown(code) => {
            debug_log(&format!("CreateMutexW failed ({code}); running anyway"));
            None
        }
    };
    // Before anything is on screen: install a waiting update.
    let Some(updater) = update::begin(opts, &paths, &mut instance) else {
        return 0;
    };
    init_common_controls();
    if opts.autostart {
        debug_log("started from the Run key (--autostart)");
    }
    if !opts.unknown.is_empty() {
        debug_log(&format!("ignoring arguments {:?}", opts.unknown));
    }
    let mut app = match App::create(paths) {
        Ok(app) => app,
        Err(e) => {
            debug_log(&e);
            return 1;
        }
    };
    app.updater = updater;
    APP.with(|cell| *cell.borrow_mut() = Some(app));
    let _ = with_app(App::start);
    message_loop();
    // Normally `Output::Exit` already shut everything down; make sure of it.
    let app = APP.with(|cell| cell.borrow_mut().take());
    if let Some(mut app) = app {
        app.shutdown();
        let updater = std::mem::take(&mut app.updater);
        drop(app);
        updater.end(&mut instance);
    }
    0
}

/// Install `app` as this thread's app (selftest session probe).
pub fn install(app: App) {
    APP.with(|cell| *cell.borrow_mut() = Some(app));
}

/// Remove and return this thread's app.
pub fn uninstall() -> Option<App> {
    APP.with(|cell| cell.borrow_mut().take())
}
