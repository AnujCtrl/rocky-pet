//! Window classes, the hidden controller window and [`Overlay`] (one layered popup with
//! its [`LayeredSurface`]). Every window procedure forwards to [`super::app::route`].
//!
//! | Window | Ex-styles |
//! |---|---|
//! | Controller (hidden `WS_POPUP`, never shown) | `TOOLWINDOW` |
//! | Rocky | `LAYERED \| TOPMOST \| TOOLWINDOW \| NOACTIVATE` (alpha-0 pixels click through) |
//! | Panel | same as Rocky |
//! | Activity, Bubble, Prop, drag Ghost | same + `TRANSPARENT` (fully click-through) |
//! | Ship (*Blip-A*) | `LAYERED \| TOOLWINDOW`: a normal, activatable app window below every topmost overlay, so Rocky perches *on* its roof; no taskbar button |
//!
//! Bottom to top, the overlays are stacked: prop (he climbs in front of the ladder), Rocky,
//! activity (what he holds is in front of him), bubble, panel, ghost (see `App::restack`).

use std::ptr::{null, null_mut};

use rocky_core::{Canvas, IRect, IVec2};
use windows_sys::Win32::Foundation::{
    ERROR_CLASS_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, POINT, WPARAM,
};
use windows_sys::Win32::Graphics::Gdi::{COLOR_BTNFACE, HBRUSH};
use windows_sys::Win32::System::Threading::GetCurrentProcessId;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CS_DBLCLKS, CreateWindowExW, DestroyWindow, GWL_EXSTYLE, GWLP_USERDATA, GetWindowLongPtrW,
    GetWindowThreadProcessId, HICON, HWND_TOPMOST, IDC_ARROW, IDC_HAND, IsWindow, IsWindowVisible,
    LoadCursorW, RegisterClassExW, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SetWindowLongPtrW, SetWindowPos, ShowWindow, WM_APP, WNDCLASSEXW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
    WindowFromPoint,
};
use windows_sys::core::{PCWSTR, w};

use super::surface::LayeredSurface;
use super::util::hinstance;

pub const CONTROLLER_CLASS: PCWSTR = w!("RockyPet.Controller");
pub const ROCKY_CLASS: PCWSTR = w!("RockyPet.Rocky");
pub const OVERLAY_CLASS: PCWSTR = w!("RockyPet.Overlay");
pub const SETTINGS_CLASS: PCWSTR = w!("RockyPet.Settings");

/// Posted by a second instance: bring Rocky back.
pub const WM_APP_SHOW: u32 = WM_APP + 1;
/// The tray icon's callback message.
pub const WM_APP_TRAY: u32 = WM_APP + 2;
/// Re-read the monitors (posted when a display message arrived while the app was busy).
pub const WM_APP_REFRESH_MONITORS: u32 = WM_APP + 3;
/// The updater has something to say (see `update.rs`).
pub const WM_APP_UPDATE: u32 = WM_APP + 4;

/// Which window a message is for (stored in `GWLP_USERDATA`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(isize)]
pub enum Kind {
    Controller = 1,
    Rocky = 2,
    Bubble = 3,
    Panel = 4,
    Prop = 5,
    Ghost = 6,
    Settings = 7,
    Ship = 8,
    /// The things of the activity Rocky is busy with, directly above him.
    Activity = 9,
}

impl Kind {
    pub fn from_hwnd(hwnd: HWND) -> Option<Kind> {
        // SAFETY: reading our own window's user data.
        let v = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) };
        [
            Kind::Controller,
            Kind::Rocky,
            Kind::Bubble,
            Kind::Panel,
            Kind::Prop,
            Kind::Ghost,
            Kind::Settings,
            Kind::Ship,
            Kind::Activity,
        ]
        .into_iter()
        .find(|k| *k as isize == v)
    }

    /// Ex-styles for the overlay kinds.
    pub const fn ex_style(self) -> u32 {
        let base = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        match self {
            Kind::Rocky | Kind::Panel => base,
            Kind::Bubble | Kind::Prop | Kind::Ghost | Kind::Activity => base | WS_EX_TRANSPARENT,
            Kind::Controller => WS_EX_TOOLWINDOW,
            Kind::Settings => 0,
            // Not topmost (Rocky and his props stay above it), and it may take focus (Esc).
            Kind::Ship => WS_EX_LAYERED | WS_EX_TOOLWINDOW,
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    super::app::route(Kind::from_hwnd(hwnd), hwnd, msg, wp, lp)
}

/// Register the four window classes (again is fine). `icon` is the exe icon (resource 1).
pub fn register_classes(icon: HICON) -> bool {
    let hinst = hinstance();
    // SAFETY: static class names, valid icon/cursor handles (or null), our wndproc.
    unsafe {
        let make = |name: PCWSTR, cursor: PCWSTR, brush: HBRUSH, style: u32| WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style,
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: icon,
            hCursor: LoadCursorW(null_mut(), cursor),
            hbrBackground: brush,
            lpszMenuName: null(),
            lpszClassName: name,
            hIconSm: icon,
        };
        let classes = [
            make(CONTROLLER_CLASS, IDC_ARROW, null_mut(), 0),
            make(ROCKY_CLASS, IDC_HAND, null_mut(), 0),
            make(OVERLAY_CLASS, IDC_ARROW, null_mut(), 0),
            make(
                SETTINGS_CLASS,
                IDC_ARROW,
                (COLOR_BTNFACE + 1) as usize as HBRUSH,
                CS_DBLCLKS,
            ),
        ];
        // Idempotent: the selftest probes register before building a whole `App`.
        classes
            .iter()
            .all(|c| RegisterClassExW(c) != 0 || GetLastError() == ERROR_CLASS_ALREADY_EXISTS)
    }
}

/// Create a window of `kind` and tag it.
fn create(kind: Kind, class: PCWSTR, title: PCWSTR, owner: HWND) -> HWND {
    // SAFETY: registered class, static strings; the HWND is owned by the caller.
    unsafe {
        let hwnd = CreateWindowExW(
            kind.ex_style(),
            class,
            title,
            WS_POPUP,
            0,
            0,
            0,
            0,
            owner,
            null_mut(),
            hinstance(),
            null(),
        );
        if !hwnd.is_null() {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, kind as isize);
        }
        hwnd
    }
}

/// The hidden controller: message loop target, timers, tray, hotkey, single-instance.
/// A real (hidden) top-level window, not `HWND_MESSAGE`, so it receives broadcasts
/// (`WM_DISPLAYCHANGE`, `WM_SETTINGCHANGE`, `TaskbarCreated`) and `FindWindowW` sees it.
pub fn create_controller() -> HWND {
    create(
        Kind::Controller,
        CONTROLLER_CLASS,
        w!("RockyPet"),
        null_mut(),
    )
}

/// Would a click at screen point `p` go to one of RockyPet's own windows (Rocky, the panel,
/// the ship, the settings, an open menu)? Click-through windows and transparent pixels are
/// looked through, the way Windows does for a real click.
pub fn is_ours_at(p: IVec2) -> bool {
    // SAFETY: plain queries; the out pointer is valid, a null HWND gives thread id 0.
    unsafe {
        let mut pid = 0;
        let hwnd = WindowFromPoint(POINT { x: p.x, y: p.y });
        GetWindowThreadProcessId(hwnd, &mut pid) != 0 && pid == GetCurrentProcessId()
    }
}

/// A layered popup plus the surface that paints it.
#[derive(Debug)]
pub struct Overlay {
    pub hwnd: HWND,
    surface: LayeredSurface,
    pub visible: bool,
    /// Last screen rectangle shown.
    pub rect: IRect,
}

impl Overlay {
    /// Create the (hidden) window, owned by the controller so it never gets a taskbar button.
    pub fn new(kind: Kind, owner: HWND) -> Self {
        let (class, title) = match kind {
            Kind::Rocky => (ROCKY_CLASS, w!("Rocky")),
            Kind::Bubble => (OVERLAY_CLASS, w!("Rocky says")),
            Kind::Panel => (OVERLAY_CLASS, w!("Rocky asks")),
            Kind::Prop => (OVERLAY_CLASS, w!("Xenonite")),
            Kind::Ship => (OVERLAY_CLASS, w!("Blip-A")),
            Kind::Activity => (OVERLAY_CLASS, w!("Rocky's things")),
            _ => (OVERLAY_CLASS, w!("RockyPet")),
        };
        Self {
            hwnd: create(kind, class, title, owner),
            surface: LayeredSurface::new(),
            visible: false,
            rect: IRect::default(),
        }
    }

    /// The window's live extended style (`GWL_EXSTYLE`), 0 if it is gone.
    pub fn ex_style(&self) -> u32 {
        // SAFETY: reading a window long of any HWND; a dead one yields 0.
        unsafe { GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE) as u32 }
    }

    /// `IsWindowVisible`: what the OS says, not our `visible` flag.
    pub fn os_visible(&self) -> bool {
        // SAFETY: any HWND value is accepted.
        !self.hwnd.is_null() && unsafe { IsWindowVisible(self.hwnd) } != 0
    }

    pub fn is_valid(&self) -> bool {
        // SAFETY: IsWindow accepts any value.
        !self.hwnd.is_null() && unsafe { IsWindow(self.hwnd) } != 0
    }

    /// Paint `canvas` at `pos` (top-left) and show the window if it was hidden.
    pub fn present(&mut self, canvas: &Canvas, pos: IVec2) -> bool {
        let ok = self.surface.present(self.hwnd, canvas, pos);
        if ok {
            self.rect = IRect::from_pos_size(pos, canvas.size());
            self.show();
        }
        ok
    }

    /// Move without repainting.
    pub fn move_to(&mut self, pos: IVec2) -> bool {
        if pos == self.rect.top_left() {
            return true;
        }
        let ok = self.surface.move_to(self.hwnd, pos);
        if ok {
            self.rect = IRect::from_pos_size(pos, self.rect.size());
        }
        ok
    }

    pub fn show(&mut self) {
        if !self.visible {
            // SAFETY: our window.
            unsafe { ShowWindow(self.hwnd, SW_SHOWNOACTIVATE) };
            self.visible = true;
        }
    }

    pub fn hide(&mut self) {
        if self.visible {
            // SAFETY: our window.
            unsafe { ShowWindow(self.hwnd, SW_HIDE) };
            self.visible = false;
        }
    }

    /// Re-assert `HWND_TOPMOST` (other topmost apps can bury us), or place this window
    /// directly below `above` (the props sit just under Rocky).
    pub fn restack(&self, above: Option<HWND>) {
        if !self.visible {
            return;
        }
        let after = above.unwrap_or(HWND_TOPMOST);
        // SAFETY: our window; no move, no size, no activation.
        unsafe {
            SetWindowPos(
                self.hwnd,
                after,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )
        };
    }

    pub fn destroy(&mut self) {
        if self.is_valid() {
            // SAFETY: our window, destroyed on its own thread.
            unsafe { DestroyWindow(self.hwnd) };
        }
        self.hwnd = null_mut();
        self.visible = false;
    }
}
