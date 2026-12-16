//! Rocky's ship *Blip-A*: a movable, minimizable layered app window in the shape of the ship
//! itself, showing rocky-core's [`ShipView`] (six trophy pods around the hub with bond,
//! quote and action bar, and two control crystals).
//!
//! * The window is as big as the hull's picture, but about half of that is empty: the
//!   corners, the channels between the fins and the gaps between the towers have alpha 0,
//!   so Windows hands clicks there to whatever is behind the ship. [`ShipView::hit`] agrees
//!   (no target there).
//! * `Output::ShowShip` draws the view at the sprite scale of its monitor, places the
//!   window (the first time above the taskbar, centred over Rocky, see
//!   [`crate::ship_place`]; after that where it was tucked away), paints it with one
//!   `UpdateLayeredWindow`, brings it to the front and answers `Input::ShipOpened` with the
//!   hull under the bronze deck on screen ([`ShipWin::roof_rect`]): its top edge is the roof
//!   Rocky can climb onto, so his feet rest on the deck's first row.
//! * `UpdateShip` repaints an open ship; `HideShip` hides it (idempotent, never answered).
//! * Mouse: hover highlights a target (repainted only when the target changes, with
//!   `TrackMouseEvent` for the leave); any bare piece of the hull (`ShipHit::TitleBar`)
//!   drags the window, clamped into the work area under the cursor, and every move is an
//!   `Input::ShipMoved` (a Rocky perched on the roof is moved along at once rather than on
//!   the next tick); the crystals `[–]` and `[×]`, the "Min" button, `Esc` and Alt+F4 send
//!   `ShipMinimized`; a trophy pod sends `ShipTrophyClicked`, "Call" `ShipCallRocky`, and
//!   Focus / Gift / Set the matching `MenuAction`. Buttons act on release over the same
//!   target; right-click opens the shared menu.
//! * `WS_EX_LAYERED | WS_EX_TOOLWINDOW` without `TOPMOST`: clicking it activates it like
//!   any app window (so `Esc` reaches it), while Rocky and his Xenonite props, which are
//!   topmost, always stay drawn on top of its roof. Owned by the hidden controller, it never
//!   gets a taskbar button.
//!
//! The window is exactly the `ShipView` canvas, so window-local points are canvas points.
//! Drag positions come from those points and the window's own rect, not `GetCursorPos`.

use rocky_core::anim::sprite_rect;
use rocky_core::gfx::{ShipHit, ShipView};
use rocky_core::io::ShipViewModel;
use rocky_core::{Canvas, IRect, IVec2, Input, MenuCmd, Monitor};
use windows_sys::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows_sys::Win32::UI::Controls::WM_MOUSELEAVE;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_ESCAPE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    HTCLIENT, HWND_TOP, IDC_HAND, IDC_SIZEALL, LoadCursorW, SWP_NOMOVE, SWP_NOSIZE, SetCursor,
    SetForegroundWindow, SetWindowPos, WM_CAPTURECHANGED, WM_CLOSE, WM_KEYDOWN, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_RBUTTONUP, WM_SETCURSOR,
};

use super::app::{App, Reply};
use super::input::{capture, release};
use super::util::{cursor_pos, debug_log, loword, lparam_point};
use super::windows::{Kind, Overlay};
use crate::screen::monitor_at;
use crate::ship_place::{dragged_rect, open_rect, reopen_rect};

/// The ship window and its interaction state.
pub struct ShipWin {
    pub win: Overlay,
    view: Option<ShipView>,
    model: Option<ShipViewModel>,
    pub(super) canvas: Canvas,
    /// What the pointer is over, drawn highlighted.
    pub hover: Option<ShipHit>,
    /// A button or trophy held down (it acts on release over the same target).
    pub pressed: Option<ShipHit>,
    /// Dragging by the hull: the window-local point that was grabbed.
    pub grab: Option<IVec2>,
    tracking_leave: bool,
    /// Where the hull was when it was last tucked away; it re-opens there.
    home: Option<IRect>,
    /// `UpdateLayeredWindow` repaints that succeeded / failed (open, update, hover, move).
    pub presents: u64,
    pub present_failures: u64,
}

impl ShipWin {
    /// Create the (hidden) window, owned by the controller.
    pub fn new(owner: HWND) -> Self {
        Self {
            win: Overlay::new(Kind::Ship, owner),
            view: None,
            model: None,
            canvas: Canvas::default(),
            hover: None,
            pressed: None,
            grab: None,
            tracking_leave: false,
            home: None,
            presents: 0,
            present_failures: 0,
        }
    }

    pub fn is_open(&self) -> bool {
        self.win.visible
    }

    /// The current view (after the first `ShowShip`).
    pub fn view(&self) -> Option<&ShipView> {
        self.view.as_ref()
    }

    /// What is under window-local point `local`.
    pub fn target_at(&self, local: IVec2) -> Option<ShipHit> {
        self.view.as_ref()?.hit(local)
    }

    /// The hull under the bronze deck on screen: its top edge is what Rocky stands on.
    pub fn roof_rect(&self) -> IRect {
        let local = self.view.as_ref().map(ShipView::roof_rect_local);
        let at = self.win.rect.top_left();
        local.map_or(self.win.rect, |r| {
            IRect::from_pos_size(at + r.top_left(), r.size())
        })
    }

    /// Show the ship at `scale` from now on. Returns the canvas size.
    fn set_scale(&mut self, scale: u32) -> IVec2 {
        let view = ShipView::new(scale);
        self.view = Some(view);
        view.size()
    }

    fn scale(&self) -> Option<u32> {
        self.view.as_ref().map(ShipView::scale)
    }

    /// Render the model with the current hover and show it at `top_left`.
    fn paint_at(&mut self, top_left: IVec2) -> bool {
        let (Some(view), Some(model)) = (&self.view, &self.model) else {
            return false;
        };
        view.render(model, self.hover, &mut self.canvas);
        let ok = self.win.present(&self.canvas, top_left);
        if ok {
            self.presents += 1;
        } else {
            self.present_failures += 1;
        }
        ok
    }

    /// Highlight `hover`; repaints (and returns true) only when it changed.
    fn set_hover(&mut self, hover: Option<ShipHit>) -> bool {
        if hover == self.hover || !self.win.visible {
            return false;
        }
        self.hover = hover;
        self.paint_at(self.win.rect.top_left())
    }

    /// Ask for `WM_MOUSELEAVE` (once per entry).
    fn track_leave(&mut self) {
        if self.tracking_leave {
            return;
        }
        let mut tme = TRACKMOUSEEVENT {
            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: self.win.hwnd,
            dwHoverTime: 0,
        };
        // SAFETY: a properly sized struct for our window.
        self.tracking_leave = unsafe { TrackMouseEvent(&mut tme) } != 0;
    }

    /// Drop a press or drag in progress (no input is sent).
    fn cancel_press(&mut self) {
        self.grab = None;
        self.pressed = None;
        release(self.win.hwnd);
    }

    /// Raise the hull above other (non-topmost) windows and give it the keyboard, so `Esc`
    /// tucks it away. Rocky's topmost windows stay above it.
    fn bring_to_front(&self) {
        // SAFETY: our own visible window; no move, no size.
        unsafe {
            SetWindowPos(self.win.hwnd, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
            SetForegroundWindow(self.win.hwnd);
        }
    }

    /// Hide to the tray, remembering where it was.
    fn hide(&mut self) {
        self.cancel_press();
        if self.win.visible {
            self.home = Some(self.win.rect);
        }
        self.hover = None;
        self.tracking_leave = false;
        self.win.hide();
    }

    pub fn destroy(&mut self) {
        self.hide();
        self.win.destroy();
    }
}

impl App {
    /// `Output::ShowShip`: show (or refresh and focus) the ship, then report its roof.
    pub(super) fn show_ship(&mut self, model: ShipViewModel) {
        self.ship.model = Some(model);
        let rect = if self.ship.is_open() {
            self.ship_rect_in_place()
        } else {
            self.ship.hover = None;
            self.ship_rect_on_open()
        };
        if !self.ship.paint_at(rect.top_left()) {
            debug_log("could not show the Blip-A ship window");
            return;
        }
        self.ship.bring_to_front();
        self.feed(Input::ShipOpened {
            rect: self.ship.roof_rect(),
        });
    }

    /// `Output::UpdateShip`: new content for an open ship (kept for the next open otherwise).
    pub(super) fn update_ship(&mut self, model: ShipViewModel) {
        self.ship.model = Some(model);
        if !self.ship.is_open() {
            return;
        }
        self.ship.paint_at(self.ship.win.rect.top_left());
    }

    /// `Output::HideShip` (and the shell's own minimize): tuck the ship away. Idempotent.
    pub(super) fn hide_ship(&mut self) {
        self.ship.hide();
    }

    /// The `[–]` / `[×]` / Minimize / `Esc` / Alt+F4 path: tell the core (the roof is gone,
    /// a perched Rocky falls to the taskbar; it answers `HideShip`) and hide right away.
    fn minimize_ship(&mut self) {
        if !self.ship.is_open() {
            return;
        }
        self.ship.cancel_press();
        self.feed(Input::ShipMinimized);
        self.hide_ship();
    }

    /// Where a closed ship opens: where it was last tucked away (moved back on screen), or
    /// above the taskbar over Rocky (mid-screen on the cursor's monitor while he is hidden).
    fn ship_rect_on_open(&mut self) -> IRect {
        if let Some(home) = self.ship.home {
            let mon = monitor_at(&self.monitors, centre(home));
            let size = self.ship.set_scale(self.ship_scale_on(&mon));
            return reopen_rect(IRect::from_pos_size(home.top_left(), size), mon.work);
        }
        let (anchor, near_x) = if self.rocky.win.visible {
            (self.rocky.foot, Some(self.rocky.foot.x))
        } else {
            (cursor_pos(), None)
        };
        let mon = monitor_at(&self.monitors, anchor);
        let scale = self.ship_scale_on(&mon);
        let size = self.ship.set_scale(scale);
        open_rect(size, near_x, &mon, scale)
    }

    /// An open ship where it is, at its monitor's current scale, kept on screen.
    fn ship_rect_in_place(&mut self) -> IRect {
        let rect = self.ship.win.rect;
        let mon = monitor_at(&self.monitors, centre(rect));
        let size = self.ship.set_scale(self.ship_scale_on(&mon));
        reopen_rect(IRect::from_pos_size(rect.top_left(), size), mon.work)
    }

    fn ship_scale_on(&self, mon: &Monitor) -> u32 {
        mon.sprite_scale(self.settings.scale_override)
    }

    /// After a monitor or scale change: re-scale and re-clamp an open ship, reporting the
    /// moved roof with `ShipMoved` (the core already has the new monitors).
    pub(super) fn ship_follow_screen(&mut self) {
        if !self.ship.is_open() || self.ship.grab.is_some() {
            return;
        }
        let old = self.ship.win.rect;
        let old_scale = self.ship.scale();
        let rect = self.ship_rect_in_place();
        if rect == old && self.ship.scale() == old_scale {
            return;
        }
        if self.ship.paint_at(rect.top_left()) {
            self.feed(Input::ShipMoved {
                rect: self.ship.roof_rect(),
            });
            self.ride_along();
        }
    }

    /// Move the hull while it is dragged: the grabbed point follows the
    /// cursor at window-local `local`, inside the work area of the monitor under it.
    fn drag_ship(&mut self, local: IVec2, grab: IVec2) {
        let rect = self.ship.win.rect;
        let cursor = rect.top_left() + local;
        let work = monitor_at(&self.monitors, cursor).work;
        let target = dragged_rect(cursor - grab, rect.size(), work);
        if target.top_left() == rect.top_left() {
            return;
        }
        if self.ship.win.move_to(target.top_left()) {
            self.stats.ship_moves += 1;
            self.feed(Input::ShipMoved {
                rect: self.ship.roof_rect(),
            });
            self.ride_along();
        }
    }

    /// The core moved a Rocky standing on the roof with the hull (`ShipMoved`): move his
    /// window now so he rides along smoothly instead of trailing a tick behind.
    fn ride_along(&mut self) {
        if !self.rocky.win.visible || !self.pet.body().is_on_ship() {
            return;
        }
        let foot = self.pet.body().pose().0.round();
        if foot == self.rocky.foot {
            return;
        }
        if self
            .rocky
            .win
            .move_to(sprite_rect(foot, self.rocky.scale).top_left())
        {
            self.rocky.foot = foot;
            self.follow_bubble();
        }
    }

    /// A ship button or trophy was clicked.
    fn ship_action(&mut self, hit: ShipHit) {
        match hit {
            ShipHit::TitleBar => {}
            ShipHit::Minimize | ShipHit::Close => self.minimize_ship(),
            ShipHit::Trophy(id) => self.feed(Input::ShipTrophyClicked(id)),
            ShipHit::CallRocky => self.feed(Input::ShipCallRocky),
            ShipHit::StartFocus => self.feed(Input::MenuAction(MenuCmd::ToggleFocus)),
            ShipHit::GiveGift => self.feed(Input::MenuAction(MenuCmd::GiveGift)),
            ShipHit::OpenSettings => self.feed(Input::MenuAction(MenuCmd::OpenSettings)),
        }
    }

    pub(super) fn on_ship(&mut self, msg: u32, wp: WPARAM, lp: LPARAM) -> Reply {
        let hwnd = self.ship.win.hwnd;
        match msg {
            WM_MOUSEMOVE => {
                self.ship.track_leave();
                let local = lparam_point(lp);
                match self.ship.grab {
                    Some(grab) => self.drag_ship(local, grab),
                    None => {
                        self.ship.set_hover(self.ship.target_at(local));
                    }
                }
                Reply::Ret(0)
            }
            WM_MOUSELEAVE => {
                self.ship.tracking_leave = false;
                if self.ship.grab.is_none() {
                    self.ship.set_hover(None);
                }
                Reply::Ret(0)
            }
            WM_LBUTTONDOWN => {
                let local = lparam_point(lp);
                match self.ship.target_at(local) {
                    Some(ShipHit::TitleBar) => {
                        self.ship.grab = Some(local);
                        capture(hwnd);
                    }
                    Some(hit) => {
                        self.ship.pressed = Some(hit);
                        capture(hwnd);
                    }
                    None => {}
                }
                Reply::Ret(0)
            }
            WM_LBUTTONUP => {
                let local = lparam_point(lp);
                if self.ship.grab.take().is_some() {
                    release(hwnd);
                    // Dropped on a monitor with another DPI: re-scale it there.
                    self.ship_follow_screen();
                } else if let Some(hit) = self.ship.pressed.take() {
                    release(hwnd);
                    if self.ship.target_at(local) == Some(hit) {
                        self.ship_action(hit);
                    }
                }
                Reply::Ret(0)
            }
            WM_CAPTURECHANGED => {
                if lp as HWND != hwnd {
                    self.ship.grab = None;
                    self.ship.pressed = None;
                }
                Reply::Ret(0)
            }
            WM_KEYDOWN if wp == usize::from(VK_ESCAPE) => {
                self.minimize_ship();
                Reply::Ret(0)
            }
            WM_CLOSE => {
                // Alt+F4 tucks the ship away; the window itself lives until Quit.
                self.minimize_ship();
                Reply::Ret(0)
            }
            WM_RBUTTONUP => {
                self.ship.cancel_press();
                Reply::Menu(cursor_pos())
            }
            WM_SETCURSOR if u32::from(loword(lp as usize)) == HTCLIENT => {
                let cursor = match self.ship.hover {
                    Some(ShipHit::TitleBar) => IDC_SIZEALL,
                    Some(_) => IDC_HAND,
                    None => return Reply::Default,
                };
                // SAFETY: a shared system cursor.
                unsafe { SetCursor(LoadCursorW(std::ptr::null_mut(), cursor)) };
                Reply::Ret(1)
            }
            _ => Reply::Default,
        }
    }
}

/// The centre pixel of `r`.
fn centre(r: IRect) -> IVec2 {
    IVec2::new(r.left + r.width() / 2, r.top + r.height() / 2)
}
