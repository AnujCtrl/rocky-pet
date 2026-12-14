//! Mouse input on Rocky and on the question / gift panel.
//!
//! * **Rocky**: `SetCapture` on button-down; leaving the `SM_CXDRAG`/`SM_CYDRAG` box turns
//!   the press into a drag (`RockyDragStart/Move/End` with screen cursor positions),
//!   otherwise release is a `RockyClick`. Right-click opens the shared menu. The window is
//!   `WS_EX_NOACTIVATE` and answers `MA_NOACTIVATE`, so clicking Rocky never steals focus.
//! * **Panel**: hover highlights a chip (`PanelHover`), a click picks it (`PanelPick`), a
//!   drag shows a click-through ghost chip under the cursor and dropping it on Rocky sends
//!   `PanelDropOnRocky`. The close badge, right-click and `Esc` (a hotkey held only while
//!   the panel is open) send `PanelDismiss`.

use rocky_core::gfx::PanelView;
use rocky_core::{Canvas, IRect, IVec2, Input, PanelModel};
use windows_sys::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows_sys::Win32::UI::Controls::WM_MOUSELEAVE;
use windows_sys::Win32::UI::HiDpi::GetSystemMetricsForDpi;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, IDC_HAND, LoadCursorW, SM_CXDRAG, SM_CYDRAG, SetCursor, WM_CAPTURECHANGED,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_RBUTTONUP, WM_SETCURSOR,
};

use super::app::{App, Reply};
use super::util::{cursor_pos, lparam_point};
use super::windows::{Kind, Overlay};
use crate::chrome::PanelChrome;
use crate::gesture::{Gesture, GestureEvent};
use crate::screen::monitor_at;

/// `SM_CXDRAG` x `SM_CYDRAG` at `dpi` (the drag box on either side of the press point).
pub fn drag_threshold(dpi: u32) -> IVec2 {
    // SAFETY: metric queries.
    unsafe {
        let (x, y) = (
            GetSystemMetricsForDpi(SM_CXDRAG, dpi),
            GetSystemMetricsForDpi(SM_CYDRAG, dpi),
        );
        if x > 0 && y > 0 {
            IVec2::new(x, y)
        } else {
            IVec2::new(GetSystemMetrics(SM_CXDRAG), GetSystemMetrics(SM_CYDRAG))
        }
    }
}

fn capture(hwnd: HWND) {
    // SAFETY: our window, during a button press.
    unsafe { SetCapture(hwnd) };
}

/// Release the mouse capture if `hwnd` holds it.
fn release(hwnd: HWND) {
    // SAFETY: capture queries on this thread.
    unsafe {
        if GetCapture() == hwnd {
            ReleaseCapture();
        }
    }
}

impl App {
    fn threshold_at(&self, p: IVec2) -> IVec2 {
        drag_threshold(monitor_at(&self.monitors, p).dpi)
    }

    pub(super) fn on_rocky(&mut self, msg: u32, _wp: WPARAM, lp: LPARAM) -> Reply {
        match msg {
            WM_LBUTTONDOWN => {
                let p = cursor_pos();
                let t = self.threshold_at(p);
                self.rocky.gesture.press(p, t);
                capture(self.rocky.win.hwnd);
                Reply::Ret(0)
            }
            WM_MOUSEMOVE => {
                if let Some(ev) = self.rocky.gesture.motion(cursor_pos()) {
                    self.rocky_gesture(ev);
                }
                Reply::Ret(0)
            }
            WM_LBUTTONUP => {
                let ev = self.rocky.gesture.release(cursor_pos());
                release(self.rocky.win.hwnd);
                if let Some(ev) = ev {
                    self.rocky_gesture(ev);
                }
                Reply::Ret(0)
            }
            WM_CAPTURECHANGED => {
                if lp as HWND != self.rocky.win.hwnd {
                    self.cancel_rocky_gesture();
                }
                Reply::Ret(0)
            }
            WM_RBUTTONUP => {
                self.cancel_rocky_gesture();
                Reply::Menu(cursor_pos())
            }
            _ => Reply::Default,
        }
    }

    /// End a press/drag on Rocky early (capture lost, Rocky hidden, menu opened).
    pub(super) fn cancel_rocky_gesture(&mut self) {
        let ev = self.rocky.gesture.cancel();
        release(self.rocky.win.hwnd);
        if let Some(ev) = ev {
            self.rocky_gesture(ev);
        }
    }

    fn rocky_gesture(&mut self, ev: GestureEvent) {
        let input = match ev {
            GestureEvent::Click => Input::RockyClick,
            GestureEvent::DragStart(p) => Input::RockyDragStart {
                cursor: p.as_vec2(),
            },
            GestureEvent::DragMove(p) => Input::RockyDragMove {
                cursor: p.as_vec2(),
            },
            GestureEvent::DragEnd(p) => Input::RockyDragEnd {
                cursor: p.as_vec2(),
            },
        };
        self.feed(input);
    }

    pub(super) fn on_panel(&mut self, msg: u32, _wp: WPARAM, lp: LPARAM) -> Reply {
        match msg {
            WM_MOUSEMOVE => {
                self.panel.track_leave();
                let p = cursor_pos();
                if self.panel.gesture.is_active() {
                    match self.panel.gesture.motion(p) {
                        Some(GestureEvent::DragStart(p)) => self.panel.start_ghost(p),
                        Some(GestureEvent::DragMove(p)) => self.panel.move_ghost(p),
                        _ => {}
                    }
                } else if let Some(hover) = self.panel.set_pointer(Some(lparam_point(lp))) {
                    self.feed(Input::PanelHover(hover));
                }
                Reply::Ret(0)
            }
            WM_MOUSELEAVE => {
                self.panel.tracking_leave = false;
                if !self.panel.gesture.is_active()
                    && let Some(hover) = self.panel.set_pointer(None)
                {
                    self.feed(Input::PanelHover(hover));
                }
                Reply::Ret(0)
            }
            WM_LBUTTONDOWN => {
                let local = lparam_point(lp);
                if self.panel.chrome.hits_badge(local) {
                    self.panel.badge_pressed = true;
                } else if let Some(i) = self.panel.chip_at(local) {
                    let p = cursor_pos();
                    let t = self.threshold_at(p);
                    self.panel.pressed = Some(i);
                    self.panel.gesture.press(p, t);
                    capture(self.panel.win.hwnd);
                }
                Reply::Ret(0)
            }
            WM_LBUTTONUP => {
                let local = lparam_point(lp);
                if std::mem::take(&mut self.panel.badge_pressed) {
                    if self.panel.chrome.hits_badge(local) {
                        self.feed(Input::PanelDismiss);
                    }
                    return Reply::Ret(0);
                }
                let Some(chip) = self.panel.pressed.take() else {
                    return Reply::Ret(0);
                };
                let ev = self.panel.gesture.release(cursor_pos());
                release(self.panel.win.hwnd);
                self.panel.ghost.hide();
                match ev {
                    Some(GestureEvent::Click) if self.panel.chip_at(local) == Some(chip) => {
                        self.feed(Input::PanelPick(chip));
                    }
                    Some(GestureEvent::DragEnd(p)) if self.drop_hits_rocky(p) => {
                        self.feed(Input::PanelDropOnRocky(chip));
                    }
                    _ => {}
                }
                Reply::Ret(0)
            }
            WM_CAPTURECHANGED => {
                if lp as HWND != self.panel.win.hwnd {
                    self.panel.cancel_drag();
                }
                Reply::Ret(0)
            }
            WM_RBUTTONUP => {
                self.panel.cancel_drag();
                self.feed(Input::PanelDismiss);
                Reply::Ret(0)
            }
            WM_SETCURSOR if self.panel.hover.is_some() || self.panel.badge_hot => {
                // SAFETY: a shared system cursor.
                unsafe { SetCursor(LoadCursorW(std::ptr::null_mut(), IDC_HAND)) };
                Reply::Ret(1)
            }
            _ => Reply::Default,
        }
    }

    /// Is screen point `p` on Rocky (his window's rectangle while he is shown)?
    fn drop_hits_rocky(&self, p: IVec2) -> bool {
        self.rocky.win.visible && self.rocky.win.rect.contains(p)
    }
}

/// The panel window, its layout and its drag ghost.
pub struct PanelWin {
    pub win: Overlay,
    pub ghost: Overlay,
    view: Option<PanelView>,
    pub chrome: PanelChrome,
    panel_canvas: Canvas,
    window_canvas: Canvas,
    ghost_half: IVec2,
    pub hover: Option<usize>,
    pub badge_hot: bool,
    pub badge_pressed: bool,
    pub pressed: Option<usize>,
    pub gesture: Gesture,
    pub tracking_leave: bool,
}

impl PanelWin {
    pub fn new(owner: HWND) -> Self {
        Self {
            win: Overlay::new(Kind::Panel, owner),
            ghost: Overlay::new(Kind::Ghost, owner),
            view: None,
            chrome: PanelChrome::new(IVec2::ZERO, 1),
            panel_canvas: Canvas::default(),
            window_canvas: Canvas::default(),
            ghost_half: IVec2::ZERO,
            hover: None,
            badge_hot: false,
            badge_pressed: false,
            pressed: None,
            gesture: Gesture::new(),
            tracking_leave: false,
        }
    }

    /// Lay out and show `model` at `scale`, inside `work`.
    pub fn open(&mut self, model: PanelModel, scale: u32, work: IRect) {
        self.cancel_drag();
        let view = PanelView::layout(&model, scale);
        self.chrome = PanelChrome::new(view.size(), scale);
        let rect = self
            .chrome
            .screen_rect(view.screen_rect(model.anchor, work), work);
        self.view = Some(view);
        self.hover = None;
        self.badge_hot = false;
        self.badge_pressed = false;
        self.repaint_at(rect.top_left());
    }

    pub fn close(&mut self) {
        self.cancel_drag();
        self.win.hide();
        self.view = None;
        self.hover = None;
        self.badge_hot = false;
    }

    pub fn destroy(&mut self) {
        self.close();
        self.win.destroy();
        self.ghost.destroy();
    }

    fn repaint_at(&mut self, top_left: IVec2) {
        let Some(view) = &self.view else {
            return;
        };
        view.render(self.hover, &mut self.panel_canvas);
        self.chrome
            .compose(&self.panel_canvas, self.badge_hot, &mut self.window_canvas);
        self.win.present(&self.window_canvas, top_left);
    }

    /// The chip under window-local `local`.
    pub fn chip_at(&self, local: IVec2) -> Option<usize> {
        if self.chrome.hits_badge(local) {
            return None;
        }
        self.view.as_ref()?.hit(self.chrome.panel_point(local))
    }

    /// The pointer is at window-local `local` (None = left the window). Repaints on change
    /// and returns the new hovered chip if that changed.
    pub fn set_pointer(&mut self, local: Option<IVec2>) -> Option<Option<usize>> {
        let badge = local.is_some_and(|p| self.chrome.hits_badge(p));
        let hover = local.and_then(|p| self.chip_at(p));
        if hover == self.hover && badge == self.badge_hot {
            return None;
        }
        let changed = hover != self.hover;
        self.hover = hover;
        self.badge_hot = badge;
        self.repaint_at(self.win.rect.top_left());
        changed.then_some(hover)
    }

    /// Ask for `WM_MOUSELEAVE` (once per entry).
    pub fn track_leave(&mut self) {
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

    pub fn start_ghost(&mut self, cursor: IVec2) {
        let (Some(view), Some(chip)) = (&self.view, self.pressed) else {
            return;
        };
        let canvas = view.render_ghost(chip);
        self.ghost_half = IVec2::new(canvas.w as i32 / 2, canvas.h as i32 / 2);
        self.ghost.present(&canvas, cursor - self.ghost_half);
        self.ghost.restack(None);
    }

    pub fn move_ghost(&mut self, cursor: IVec2) {
        self.ghost.move_to(cursor - self.ghost_half);
    }

    /// Drop any press or drag in progress (no input is sent).
    pub fn cancel_drag(&mut self) {
        self.gesture.cancel();
        self.pressed = None;
        self.badge_pressed = false;
        release(self.win.hwnd);
        self.ghost.hide();
    }
}
