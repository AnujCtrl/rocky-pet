//! The native Settings window: a modeless top-level window built from comctl32 v6 common
//! controls (no dialog template, no resource editor).
//!
//! * `msctls_hotkey32` for the show/hide hotkey. Its value packs `HOTKEYF_SHIFT = 1` /
//!   `HOTKEYF_ALT = 4` while `RegisterHotKey` wants `MOD_ALT = 1` / `MOD_SHIFT = 4`;
//!   `rocky_core::mind::hotkey::{to_hotkey_control, from_hotkey_control}` do the swap
//!   (through the canonical string), never a bit copy.
//! * `msctls_trackbar32` for the volume, plus a "Test voice" button.
//! * Auto check boxes for the on/off settings, `ES_NUMBER` edits with up-down buddies for
//!   the intervals, OK / Cancel.
//! * `IsDialogMessageW` in the message loop gives Tab / Shift+Tab / Enter / Esc.
//! * Laid out in 96-DPI units scaled to the window's DPI, in the DPI-scaled
//!   `lfMessageFont`; re-laid-out on `WM_DPICHANGED`.

use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};

use rocky_core::mind::hotkey::{from_hotkey_control, to_hotkey_control};
use rocky_core::{Settings, Sound};
use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    COLOR_BTNFACE, CreateFontIndirectW, DeleteObject, GetSysColorBrush, HDC, HFONT, SetBkMode,
    SetTextColor, TRANSPARENT,
};
use windows_sys::Win32::UI::Controls::{
    BST_CHECKED, HKCOMB_NONE, HKCOMB_S, HKM_GETHOTKEY, HKM_SETHOTKEY, HKM_SETRULES, HOTKEY_CLASSW,
    HOTKEYF_ALT, HOTKEYF_CONTROL, TBM_SETPOS, TBM_SETRANGE, TBS_HORZ, TBS_NOTICKS, TRACKBAR_CLASSW,
    UDM_SETPOS32, UDM_SETRANGE32, UDS_ALIGNRIGHT, UDS_ARROWKEYS, UDS_AUTOBUDDY, UDS_NOTHOUSANDS,
    UDS_SETBUDDYINT, UPDOWN_CLASSW,
};
use windows_sys::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, GetDpiForWindow, SystemParametersInfoForDpi,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, SetFocus};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BM_GETCHECK, BM_SETCHECK, BN_CLICKED, BS_AUTOCHECKBOX, BS_DEFPUSHBUTTON, BS_PUSHBUTTON,
    CreateWindowExW, DestroyWindow, ES_AUTOHSCROLL, ES_NUMBER, GetDlgItem, GetDlgItemInt, HMENU,
    IDCANCEL, IDOK, MoveWindow, NONCLIENTMETRICSW, SPI_GETNONCLIENTMETRICS, SW_SHOW,
    SWP_NOACTIVATE, SWP_NOZORDER, SendMessageW, SetDlgItemInt, SetForegroundWindow, SetWindowPos,
    SetWindowTextW, ShowWindow, SystemParametersInfoW, WM_CLOSE, WM_COMMAND, WM_CTLCOLORSTATIC,
    WM_DPICHANGED, WM_SETFONT, WM_USER, WS_CAPTION, WS_CHILD, WS_EX_CLIENTEDGE,
    WS_EX_CONTROLPARENT, WS_EX_DLGMODALFRAME, WS_GROUP, WS_OVERLAPPED, WS_SYSMENU, WS_TABSTOP,
    WS_VISIBLE,
};
use windows_sys::core::{PCWSTR, w};

use super::app::{App, Reply};
use super::audio_out::AudioCmd;
use super::util::{hinstance, hiword, loword, wide};
use super::windows::{Kind, SETTINGS_CLASS};

/// `TBM_GETPOS` (`WM_USER`), missing from windows-sys.
const TBM_GETPOS: u32 = WM_USER;
/// `SS_ETCHEDHORZ` / `SS_LEFT` for STATIC controls.
const SS_ETCHEDHORZ: u32 = 0x10;

// Control ids.
const ID_HOTKEY: i32 = 100;
const ID_VOLUME: i32 = 101;
const ID_TEST: i32 = 102;
const ID_MUTE: i32 = 103;
const ID_STARTUP: i32 = 104;
const ID_FREE_ROAM: i32 = 105;
const ID_FULLSCREEN: i32 = 106;
const ID_FOOTSTEPS: i32 = 107;
const ID_HYDRATION: i32 = 108;
const ID_AUTO_UPDATE: i32 = 109;
const ID_INTERACTION: i32 = 110;
const ID_SLEEP: i32 = 111;
const ID_FOCUS: i32 = 112;
const ID_BREAK: i32 = 113;
const ID_HYDRATION_MIN: i32 = 114;
const ID_SCALE: i32 = 115;
const ID_ERROR: i32 = 120;

/// Client width at 96 DPI.
const WIDTH: i32 = 440;
const MARGIN: i32 = 14;
const LABEL_W: i32 = 210;
const FIELD_X: i32 = MARGIN + LABEL_W + 8;

/// One control and its rectangle in 96-DPI client units.
struct Item {
    hwnd: HWND,
    rect: (i32, i32, i32, i32),
}

pub struct SettingsDlg {
    pub hwnd: HWND,
    font: HFONT,
    dpi: u32,
    items: Vec<Item>,
    height: i32,
    /// The settings shown when the window opened (fields not on the form are kept).
    base: Settings,
}

fn scale(v: i32, dpi: u32) -> i32 {
    (v as i64 * dpi as i64 / 96) as i32
}

/// The DPI-scaled message font (`NONCLIENTMETRICSW::lfMessageFont`).
fn message_font(dpi: u32) -> HFONT {
    // SAFETY: a properly sized NONCLIENTMETRICSW; the font is owned by the dialog.
    unsafe {
        let mut ncm: NONCLIENTMETRICSW = zeroed();
        ncm.cbSize = size_of::<NONCLIENTMETRICSW>() as u32;
        let p = (&mut ncm as *mut NONCLIENTMETRICSW).cast();
        if SystemParametersInfoForDpi(SPI_GETNONCLIENTMETRICS, ncm.cbSize, p, 0, dpi) == 0
            && SystemParametersInfoW(SPI_GETNONCLIENTMETRICS, ncm.cbSize, p, 0) == 0
        {
            return null_mut();
        }
        CreateFontIndirectW(&ncm.lfMessageFont)
    }
}

impl SettingsDlg {
    /// Create and show the window pre-filled from `settings`.
    pub fn open(settings: &Settings) -> Option<Self> {
        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU;
        let ex = WS_EX_DLGMODALFRAME | WS_EX_CONTROLPARENT;
        // SAFETY: registered class; children are created below and owned by the window.
        let hwnd = unsafe {
            CreateWindowExW(
                ex,
                SETTINGS_CLASS,
                w!("Rocky settings"),
                style,
                200,
                150,
                100,
                100,
                null_mut(),
                null_mut(),
                hinstance(),
                null(),
            )
        };
        if hwnd.is_null() {
            return None;
        }
        // SAFETY: tag our window.
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::SetWindowLongPtrW(
                hwnd,
                windows_sys::Win32::UI::WindowsAndMessaging::GWLP_USERDATA,
                Kind::Settings as isize,
            );
        }
        // SAFETY: our window.
        let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
        let mut dlg = Self {
            hwnd,
            font: message_font(dpi),
            dpi,
            items: Vec::new(),
            height: 0,
            base: settings.clone(),
        };
        dlg.build();
        dlg.fill(settings);
        dlg.layout(true);
        // SAFETY: our window.
        unsafe {
            ShowWindow(hwnd, SW_SHOW);
            SetForegroundWindow(hwnd);
            SetFocus(GetDlgItem(hwnd, ID_HOTKEY));
        }
        Some(dlg)
    }

    pub fn focus(&self) {
        // SAFETY: our window.
        unsafe {
            ShowWindow(self.hwnd, SW_SHOW);
            SetForegroundWindow(self.hwnd);
        }
    }

    pub fn destroy(&mut self) {
        // SAFETY: our window and font (children are destroyed with the window).
        unsafe {
            if !self.hwnd.is_null() {
                DestroyWindow(self.hwnd);
            }
            if !self.font.is_null() {
                DeleteObject(self.font);
            }
        }
        self.hwnd = null_mut();
        self.font = null_mut();
    }

    fn add(
        &mut self,
        ex: u32,
        class: PCWSTR,
        text: &str,
        style: u32,
        id: i32,
        rect: (i32, i32, i32, i32),
    ) -> HWND {
        let text = wide(text);
        // SAFETY: a child of our window; `text` outlives the call.
        let hwnd = unsafe {
            CreateWindowExW(
                ex,
                class,
                text.as_ptr(),
                WS_CHILD | WS_VISIBLE | style,
                0,
                0,
                0,
                0,
                self.hwnd,
                id as usize as HMENU,
                hinstance(),
                null(),
            )
        };
        self.items.push(Item { hwnd, rect });
        hwnd
    }

    fn label(&mut self, y: i32, text: &str) {
        self.add(
            0,
            w!("STATIC"),
            text,
            0,
            -1,
            (MARGIN + 10, y + 3, LABEL_W, 20),
        );
    }

    fn section(&mut self, y: i32, text: &str) -> i32 {
        let tw = 8 * text.len() as i32 + 8;
        self.add(0, w!("STATIC"), text, 0, -1, (MARGIN, y, tw, 20));
        self.add(
            0,
            w!("STATIC"),
            "",
            SS_ETCHEDHORZ,
            -1,
            (MARGIN + tw, y + 9, WIDTH - 2 * MARGIN - tw, 2),
        );
        y + 24
    }

    fn check(&mut self, y: i32, id: i32, text: &str) -> i32 {
        self.add(
            0,
            w!("BUTTON"),
            text,
            BS_AUTOCHECKBOX as u32 | WS_TABSTOP,
            id,
            (MARGIN + 10, y, WIDTH - 2 * MARGIN - 10, 22),
        );
        y + 24
    }

    fn number(&mut self, y: i32, id: i32, text: &str, range: (u32, u32)) -> i32 {
        self.label(y, text);
        self.add(
            WS_EX_CLIENTEDGE,
            w!("EDIT"),
            "",
            (ES_NUMBER | ES_AUTOHSCROLL) as u32 | WS_TABSTOP,
            id,
            (FIELD_X, y, 90, 24),
        );
        // The up-down attaches itself to the edit created just before it (UDS_AUTOBUDDY).
        let ud = self.add(
            0,
            UPDOWN_CLASSW,
            "",
            UDS_SETBUDDYINT | UDS_ALIGNRIGHT | UDS_ARROWKEYS | UDS_NOTHOUSANDS | UDS_AUTOBUDDY,
            id + 1000,
            (FIELD_X + 90, y, 18, 24),
        );
        // SAFETY: messages to our own up-down control.
        unsafe {
            SendMessageW(ud, UDM_SETRANGE32, range.0 as usize, range.1 as isize);
        }
        y + 30
    }

    /// Create every control (positions come from `layout`).
    fn build(&mut self) {
        let mut y = MARGIN;
        y = self.section(y, "Rocky");
        self.label(y, "Show / hide hotkey:");
        let hk = self.add(
            WS_EX_CLIENTEDGE,
            HOTKEY_CLASSW,
            "",
            WS_TABSTOP | WS_GROUP,
            ID_HOTKEY,
            (FIELD_X, y, WIDTH - MARGIN - FIELD_X, 24),
        );
        // SAFETY: messages to our own hotkey control. Plain keys and Shift+key are not
        // valid global hotkeys: the control turns them into Ctrl+Alt+key.
        unsafe {
            SendMessageW(
                hk,
                HKM_SETRULES,
                (HKCOMB_NONE | HKCOMB_S) as usize,
                (HOTKEYF_CONTROL | HOTKEYF_ALT) as isize,
            );
        }
        y += 30;
        y = self.check(y, ID_STARTUP, "Launch Rocky when I sign in to Windows");
        y = self.check(
            y,
            ID_FREE_ROAM,
            "Free roam (bounce around the whole screen)",
        );
        y = self.check(
            y,
            ID_FULLSCREEN,
            "Hide while a fullscreen app or game is in front",
        );
        y = self.check(
            y,
            ID_AUTO_UPDATE,
            "Keep Rocky up to date (checks GitHub daily)",
        );
        y = self.number(y, ID_SCALE, "Pixel size (0 = match the display):", (0, 8));

        y = self.section(y + 6, "Sound");
        self.label(y, "Volume:");
        self.add(
            0,
            TRACKBAR_CLASSW,
            "",
            TBS_HORZ | TBS_NOTICKS | WS_TABSTOP,
            ID_VOLUME,
            (FIELD_X - 4, y, 120, 28),
        );
        self.add(
            0,
            w!("BUTTON"),
            "Test voice",
            BS_PUSHBUTTON as u32 | WS_TABSTOP,
            ID_TEST,
            (FIELD_X + 120, y, WIDTH - MARGIN - FIELD_X - 120, 26),
        );
        y += 32;
        y = self.check(y, ID_MUTE, "Mute");
        y = self.check(y, ID_FOOTSTEPS, "Soft claw-tap footsteps while walking");

        y = self.section(y + 6, "Behaviour");
        y = self.number(
            y,
            ID_INTERACTION,
            "Chat with me every (seconds):",
            Settings::INTERACTION_INTERVAL_S,
        );
        y = self.number(
            y,
            ID_SLEEP,
            "Nap after no attention for (seconds):",
            Settings::SLEEP_TIMEOUT_S,
        );
        y = self.number(
            y,
            ID_FOCUS,
            "Pomodoro focus (minutes):",
            Settings::POMODORO_FOCUS_MIN,
        );
        y = self.number(
            y,
            ID_BREAK,
            "Pomodoro break (minutes):",
            Settings::POMODORO_BREAK_MIN,
        );
        y = self.check(y, ID_HYDRATION, "Hydration reminders");
        y = self.number(
            y,
            ID_HYDRATION_MIN,
            "Remind me to drink every (minutes):",
            Settings::HYDRATION_INTERVAL_MIN,
        );

        self.add(
            0,
            w!("STATIC"),
            "",
            0,
            ID_ERROR,
            (MARGIN, y + 4, WIDTH - 2 * MARGIN, 20),
        );
        y += 30;
        let (bw, bh) = (88, 28);
        self.add(
            0,
            w!("BUTTON"),
            "OK",
            BS_DEFPUSHBUTTON as u32 | WS_TABSTOP | WS_GROUP,
            IDOK,
            (WIDTH - MARGIN - 2 * bw - 8, y, bw, bh),
        );
        self.add(
            0,
            w!("BUTTON"),
            "Cancel",
            BS_PUSHBUTTON as u32 | WS_TABSTOP,
            IDCANCEL,
            (WIDTH - MARGIN - bw, y, bw, bh),
        );
        self.height = y + bh + MARGIN;
    }

    /// Position every control for the current DPI, set the font, and size the window.
    fn layout(&mut self, center: bool) {
        let dpi = self.dpi;
        // SAFETY: our window and its children.
        unsafe {
            for it in &self.items {
                let (x, y, w, h) = it.rect;
                MoveWindow(
                    it.hwnd,
                    scale(x, dpi),
                    scale(y, dpi),
                    scale(w, dpi),
                    scale(h, dpi),
                    1,
                );
                SendMessageW(it.hwnd, WM_SETFONT, self.font as usize, 1);
            }
            let mut r = RECT {
                left: 0,
                top: 0,
                right: scale(WIDTH, dpi),
                bottom: scale(self.height, dpi),
            };
            AdjustWindowRectExForDpi(
                &mut r,
                WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU,
                0,
                WS_EX_DLGMODALFRAME | WS_EX_CONTROLPARENT,
                dpi,
            );
            let (w, h) = (r.right - r.left, r.bottom - r.top);
            if center {
                let work = super::monitors::enumerate()
                    .first()
                    .map(|m| m.work)
                    .unwrap_or(crate::screen::FALLBACK_MONITOR.work);
                let x = work.left + (work.width() - w) / 2;
                let y = work.top + (work.height() - h) / 2;
                SetWindowPos(
                    self.hwnd,
                    null_mut(),
                    x,
                    y,
                    w,
                    h,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            } else {
                SetWindowPos(
                    self.hwnd,
                    null_mut(),
                    0,
                    0,
                    w,
                    h,
                    SWP_NOZORDER
                        | SWP_NOACTIVATE
                        | windows_sys::Win32::UI::WindowsAndMessaging::SWP_NOMOVE,
                );
            }
        }
    }

    fn item(&self, id: i32) -> HWND {
        // SAFETY: a child lookup on our window.
        unsafe { GetDlgItem(self.hwnd, id) }
    }

    fn set_check(&self, id: i32, on: bool) {
        // SAFETY: message to our own check box.
        unsafe { SendMessageW(self.item(id), BM_SETCHECK, usize::from(on), 0) };
    }

    fn checked(&self, id: i32) -> bool {
        // SAFETY: message to our own check box.
        unsafe { SendMessageW(self.item(id), BM_GETCHECK, 0, 0) as u32 == BST_CHECKED }
    }

    fn set_number(&self, id: i32, v: u32) {
        // SAFETY: our edit and its up-down.
        unsafe {
            SetDlgItemInt(self.hwnd, id, v, 0);
            SendMessageW(self.item(id + 1000), UDM_SETPOS32, 0, v as isize);
        }
    }

    fn number_value(&self, id: i32) -> Option<u32> {
        let mut ok = 0;
        // SAFETY: our edit control.
        let v = unsafe { GetDlgItemInt(self.hwnd, id, &mut ok, 0) };
        (ok != 0).then_some(v)
    }

    fn sync_enabled(&self) {
        // SAFETY: our controls.
        unsafe {
            let on = i32::from(self.checked(ID_HYDRATION));
            EnableWindow(self.item(ID_HYDRATION_MIN), on);
            EnableWindow(self.item(ID_HYDRATION_MIN + 1000), on);
        }
    }

    fn set_error(&self, text: &str) {
        let w = wide(text);
        // SAFETY: our static control; `w` outlives the call.
        unsafe { SetWindowTextW(self.item(ID_ERROR), w.as_ptr()) };
    }

    /// Put `s` into the controls.
    fn fill(&mut self, s: &Settings) {
        // SAFETY: messages to our own controls.
        unsafe {
            if let Ok(packed) = to_hotkey_control(&s.hotkey) {
                SendMessageW(self.item(ID_HOTKEY), HKM_SETHOTKEY, usize::from(packed), 0);
            }
            SendMessageW(self.item(ID_VOLUME), TBM_SETRANGE, 1, (100 << 16) as isize);
            SendMessageW(
                self.item(ID_VOLUME),
                TBM_SETPOS,
                1,
                (s.volume.clamp(0.0, 1.0) * 100.0).round() as isize,
            );
        }
        self.set_check(ID_MUTE, s.muted);
        self.set_check(ID_STARTUP, s.launch_on_startup);
        self.set_check(ID_FREE_ROAM, s.free_roam);
        self.set_check(ID_FULLSCREEN, s.fullscreen_auto_hide);
        self.set_check(ID_AUTO_UPDATE, s.auto_update);
        self.set_check(ID_FOOTSTEPS, s.footstep_sounds);
        self.set_check(ID_HYDRATION, s.hydration_enabled);
        self.set_number(ID_INTERACTION, s.interaction_interval_s);
        self.set_number(ID_SLEEP, s.sleep_timeout_s);
        self.set_number(ID_FOCUS, s.pomodoro_focus_min);
        self.set_number(ID_BREAK, s.pomodoro_break_min);
        self.set_number(ID_HYDRATION_MIN, s.hydration_interval_min);
        self.set_number(ID_SCALE, s.scale_override.unwrap_or(0));
        self.sync_enabled();
    }

    /// The volume slider, 0.0..=1.0.
    fn volume(&self) -> f32 {
        // SAFETY: message to our own trackbar.
        let pos = unsafe { SendMessageW(self.item(ID_VOLUME), TBM_GETPOS, 0, 0) };
        (pos.clamp(0, 100) as f32) / 100.0
    }

    /// Read the form. `Err` is a message for the user (the window stays open).
    fn read(&self) -> Result<Settings, String> {
        let mut s = self.base.clone();
        // SAFETY: message to our own hotkey control.
        let packed = unsafe { SendMessageW(self.item(ID_HOTKEY), HKM_GETHOTKEY, 0, 0) } as u16;
        if packed & 0xff != 0 {
            s.hotkey = from_hotkey_control(packed).map_err(|e| format!("Hotkey: {e}"))?;
        }
        s.volume = self.volume();
        s.muted = self.checked(ID_MUTE);
        s.launch_on_startup = self.checked(ID_STARTUP);
        s.free_roam = self.checked(ID_FREE_ROAM);
        s.fullscreen_auto_hide = self.checked(ID_FULLSCREEN);
        s.auto_update = self.checked(ID_AUTO_UPDATE);
        s.footstep_sounds = self.checked(ID_FOOTSTEPS);
        s.hydration_enabled = self.checked(ID_HYDRATION);
        let num = |id: i32, old: u32| self.number_value(id).unwrap_or(old);
        s.interaction_interval_s = num(ID_INTERACTION, s.interaction_interval_s);
        s.sleep_timeout_s = num(ID_SLEEP, s.sleep_timeout_s);
        s.pomodoro_focus_min = num(ID_FOCUS, s.pomodoro_focus_min);
        s.pomodoro_break_min = num(ID_BREAK, s.pomodoro_break_min);
        s.hydration_interval_min = num(ID_HYDRATION_MIN, s.hydration_interval_min);
        s.scale_override = match num(ID_SCALE, s.scale_override.unwrap_or(0)) {
            0 => None,
            n => Some(n),
        };
        Ok(s.clamped())
    }

    /// What OK would apply right now (selftest).
    pub fn read_back(&self) -> Result<Settings, String> {
        self.read()
    }

    fn on_dpi_changed(&mut self, dpi: u32, suggested: &RECT) {
        if dpi == self.dpi || dpi == 0 {
            return;
        }
        self.dpi = dpi;
        // SAFETY: replace our font and move to Windows' suggested rect.
        unsafe {
            if !self.font.is_null() {
                DeleteObject(self.font);
            }
            self.font = message_font(dpi);
            SetWindowPos(
                self.hwnd,
                null_mut(),
                suggested.left,
                suggested.top,
                suggested.right - suggested.left,
                suggested.bottom - suggested.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        self.layout(false);
    }
}

impl App {
    pub(super) fn on_settings(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Reply {
        let Some(dlg) = self.settings_dlg.as_mut().filter(|d| d.hwnd == hwnd) else {
            return Reply::Default;
        };
        match msg {
            WM_COMMAND => {
                let (id, code) = (i32::from(loword(wp)), u32::from(hiword(wp)));
                match id {
                    IDOK => match dlg.read() {
                        Ok(s) => {
                            self.close_settings();
                            self.feed(rocky_core::Input::SettingsApplied(s));
                        }
                        Err(why) => dlg.set_error(&why),
                    },
                    IDCANCEL => self.close_settings(),
                    ID_TEST if code == BN_CLICKED => {
                        // A preview at the slider's volume, even while Rocky is muted;
                        // `close_settings` restores both.
                        let v = dlg.volume();
                        self.audio.send(AudioCmd::SetMuted(false));
                        self.audio.send(AudioCmd::SetMaster(v));
                        self.audio.send(AudioCmd::Play(Sound::Greeting, 1.0));
                    }
                    ID_HYDRATION if code == BN_CLICKED => dlg.sync_enabled(),
                    _ => return Reply::Default,
                }
                Reply::Ret(0)
            }
            WM_CLOSE => {
                self.close_settings();
                Reply::Ret(0)
            }
            WM_DPICHANGED => {
                // SAFETY: for WM_DPICHANGED, lParam points at the suggested RECT.
                let suggested = unsafe { *(lp as *const RECT) };
                dlg.on_dpi_changed(u32::from(hiword(wp)), &suggested);
                Reply::Ret(0)
            }
            WM_CTLCOLORSTATIC if lp as HWND == dlg.item(ID_ERROR) => {
                // SAFETY: wParam is the static control's HDC for this paint.
                unsafe {
                    let hdc = wp as HDC;
                    SetTextColor(hdc, 0x0000_20C0);
                    SetBkMode(hdc, TRANSPARENT as i32);
                    Reply::Ret(GetSysColorBrush(COLOR_BTNFACE) as LPARAM)
                }
            }
            _ => Reply::Default,
        }
    }
}
