//! `LayeredSurface`: one persistent top-down 32-bpp premultiplied-BGRA DIB section selected
//! into a memory DC, pushed to a `WS_EX_LAYERED` window with `UpdateLayeredWindow`.
//!
//! * `present` moves and repaints in one atomic call (`pptDst` + new bits): no flicker,
//!   no `WM_PAINT`, and alpha-0 pixels are click-through by the OS.
//! * `move_to` moves without touching the bits.
//! * The DIB is re-created only when the size changes.

use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};

use rocky_core::{Canvas, IVec2};
use windows_sys::Win32::Foundation::{HWND, POINT, SIZE};
use windows_sys::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GdiFlush,
    HBITMAP, HDC, HGDIOBJ, SelectObject,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{ULW_ALPHA, UpdateLayeredWindow};

const BLEND: BLENDFUNCTION = BLENDFUNCTION {
    BlendOp: AC_SRC_OVER as u8,
    BlendFlags: 0,
    SourceConstantAlpha: 255,
    AlphaFormat: AC_SRC_ALPHA as u8,
};

#[derive(Debug)]
pub struct LayeredSurface {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    w: i32,
    h: i32,
}

impl Default for LayeredSurface {
    fn default() -> Self {
        Self::new()
    }
}

impl LayeredSurface {
    pub fn new() -> Self {
        Self {
            // SAFETY: a memory DC compatible with the screen; freed in Drop.
            dc: unsafe { CreateCompatibleDC(null_mut()) },
            bmp: null_mut(),
            old: null_mut(),
            bits: null_mut(),
            w: 0,
            h: 0,
        }
    }

    /// (Re)create the DIB when the size changes. False if GDI refused (out of memory).
    fn ensure(&mut self, w: i32, h: i32) -> bool {
        if w == self.w && h == self.h && !self.bits.is_null() {
            return true;
        }
        self.release_dib();
        if self.dc.is_null() || w <= 0 || h <= 0 {
            return false;
        }
        // SAFETY: BITMAPINFO for a top-down (negative height) 32-bpp DIB; `bits` receives
        // the pixel pointer owned by `bmp`, which stays selected into `dc` until released.
        unsafe {
            let mut bmi: BITMAPINFO = zeroed();
            bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            bmi.bmiHeader.biWidth = w;
            bmi.bmiHeader.biHeight = -h;
            bmi.bmiHeader.biPlanes = 1;
            bmi.bmiHeader.biBitCount = 32;
            bmi.bmiHeader.biCompression = BI_RGB;
            let mut bits = null_mut();
            let bmp = CreateDIBSection(self.dc, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bmp.is_null() || bits.is_null() {
                return false;
            }
            self.old = SelectObject(self.dc, bmp);
            self.bmp = bmp;
            self.bits = bits.cast();
        }
        self.w = w;
        self.h = h;
        true
    }

    fn release_dib(&mut self) {
        if !self.bmp.is_null() {
            // SAFETY: deselect before deleting the bitmap we own.
            unsafe {
                SelectObject(self.dc, self.old);
                DeleteObject(self.bmp);
            }
        }
        self.bmp = null_mut();
        self.old = null_mut();
        self.bits = null_mut();
        self.w = 0;
        self.h = 0;
    }

    /// Copy `canvas` into the DIB and show it at screen position `pos` (top-left), in one
    /// `UpdateLayeredWindow`. Returns its result (false for an empty canvas).
    pub fn present(&mut self, hwnd: HWND, canvas: &Canvas, pos: IVec2) -> bool {
        let (w, h) = (canvas.w as i32, canvas.h as i32);
        if w <= 0 || h <= 0 || canvas.px.len() < (w as usize) * (h as usize) * 4 {
            return false;
        }
        if !self.ensure(w, h) {
            return false;
        }
        let len = w as usize * h as usize * 4;
        // SAFETY: `bits` points at w*h*4 bytes of our DIB (top-down, stride w*4 since
        // 32-bpp rows are already DWORD aligned); GdiFlush first so GDI is not mid-write.
        unsafe {
            GdiFlush();
            std::ptr::copy_nonoverlapping(canvas.px.as_ptr(), self.bits, len);
            let dst = POINT { x: pos.x, y: pos.y };
            let size = SIZE { cx: w, cy: h };
            let src = POINT { x: 0, y: 0 };
            UpdateLayeredWindow(
                hwnd,
                null_mut(),
                &dst,
                &size,
                self.dc,
                &src,
                0,
                &BLEND,
                ULW_ALPHA,
            ) != 0
        }
    }

    /// Move the window to `pos` keeping its current image.
    pub fn move_to(&self, hwnd: HWND, pos: IVec2) -> bool {
        let dst = POINT { x: pos.x, y: pos.y };
        // SAFETY: a position-only update (null source DC and size keep the image).
        unsafe {
            UpdateLayeredWindow(
                hwnd,
                null_mut(),
                &dst,
                null(),
                null_mut(),
                null(),
                0,
                &BLEND,
                ULW_ALPHA,
            ) != 0
        }
    }
}

impl Drop for LayeredSurface {
    fn drop(&mut self) {
        self.release_dib();
        if !self.dc.is_null() {
            // SAFETY: we own the memory DC.
            unsafe { DeleteDC(self.dc) };
        }
    }
}
