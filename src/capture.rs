//! Reading the screen, the monitors and the open windows.

use crate::gfx::{Bitmap, Rect};
use crate::hdr;
use crate::win32::*;

#[derive(Clone, Copy, Debug)]
pub struct Monitor {
    pub rect: Rect,
    /// The part not covered by the taskbar.
    pub work: Rect,
    pub scale: f32,
}

#[derive(Clone, Debug)]
pub struct OpenWindow {
    pub hwnd: HWND,
    pub rect: Rect,
}

/// What was captured, for naming files after it.
#[derive(Clone, Debug, Default)]
pub struct Source {
    pub title: String,
    pub process: String,
}

fn to_rect(r: &RECT) -> Rect {
    Rect::new(r.left, r.top, r.right - r.left, r.bottom - r.top)
}

pub fn cursor_pos() -> (i32, i32) {
    let mut p = POINT::default();
    unsafe { GetCursorPos(&mut p) };
    (p.x, p.y)
}

/// The rectangle around every monitor. Its origin is negative when a monitor sits left
/// of or above the primary one.
pub fn virtual_screen() -> Rect {
    unsafe {
        Rect::new(
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    }
}

fn monitor_info(m: HMONITOR) -> Monitor {
    let mut i = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let (mut dx, mut dy) = (96, 96);
    unsafe {
        GetMonitorInfoW(m, &mut i);
        GetDpiForMonitor(m, 0, &mut dx, &mut dy);
    }
    Monitor { rect: to_rect(&i.rcMonitor), work: to_rect(&i.rcWork), scale: dx.max(96) as f32 / 96.0 }
}

pub fn monitor_at(x: i32, y: i32) -> Monitor {
    monitor_info(unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST) })
}

pub fn monitors() -> Vec<Monitor> {
    unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, out: LPARAM) -> BOOL {
        unsafe { (*(out as *mut Vec<Monitor>)).push(monitor_info(m)) };
        1
    }
    let mut out: Vec<Monitor> = Vec::new();
    unsafe { EnumDisplayMonitors(0, std::ptr::null(), each, &raw mut out as LPARAM) };
    out
}

/// Bounds without the invisible resize border and drop shadow.
pub fn window_bounds(h: HWND) -> Rect {
    let mut r = RECT::default();
    unsafe {
        let n = size_of::<RECT>() as u32;
        if DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, (&raw mut r).cast(), n) != 0 {
            GetWindowRect(h, &mut r);
        }
    }
    to_rect(&r)
}

fn is_cloaked(h: HWND) -> bool {
    let mut v = 0u32;
    unsafe { DwmGetWindowAttribute(h, DWMWA_CLOAKED, (&raw mut v).cast(), 4) == 0 && v != 0 }
}

/// Windows the user can see, topmost first. The desktop itself is left out, so pointing
/// at it falls through to the monitor.
pub fn open_windows() -> Vec<OpenWindow> {
    unsafe extern "system" fn each(h: HWND, out: LPARAM) -> BOOL {
        unsafe {
            if IsWindowVisible(h) != 0 && IsIconic(h) == 0 && !is_cloaked(h) {
                let rect = window_bounds(h);
                let class = class_of(h);
                let desktop = matches!(class.as_str(), "Progman" | "WorkerW");
                if rect.w > 8 && rect.h > 8 && !desktop {
                    (*(out as *mut Vec<OpenWindow>)).push(OpenWindow { hwnd: h, rect });
                }
            }
        }
        1
    }
    let mut out: Vec<OpenWindow> = Vec::new();
    unsafe { EnumWindows(each, &raw mut out as LPARAM) };
    out
}

fn class_of(h: HWND) -> String {
    let mut b = [0u16; 128];
    unsafe { GetClassNameW(h, b.as_mut_ptr(), b.len() as i32) };
    from_wide(&b)
}

pub fn describe(h: HWND) -> Source {
    let mut title = [0u16; 256];
    let mut path = [0u16; 1024];
    let mut len = path.len() as u32;
    unsafe {
        GetWindowTextW(h, title.as_mut_ptr(), title.len() as i32);
        let mut pid = 0;
        GetWindowThreadProcessId(h, &mut pid);
        let p = OpenProcess(0x1000, 0, pid); // PROCESS_QUERY_LIMITED_INFORMATION
        if p == 0 || QueryFullProcessImageNameW(p, 0, path.as_mut_ptr(), &mut len) == 0 {
            len = 0;
        }
        if p != 0 {
            CloseHandle(p);
        }
    }
    let path = String::from_utf16_lossy(&path[..len as usize]);
    let process = std::path::Path::new(&path)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    Source { title: from_wide(&title), process }
}

/// The window in front, unless that is the desktop or nothing at all.
pub fn foreground_window() -> Option<OpenWindow> {
    let h = unsafe { GetForegroundWindow() };
    open_windows().into_iter().find(|w| w.hwnd == h)
}

/// Copies one area of the screen, again and again when needed.
pub struct Grabber {
    area: Rect,
    screen: HDC,
    dc: HDC,
    dib: HANDLE,
    old: HANDLE,
    bits: *mut u32,
    /// Monitors that have to be read another way. Known after the first copy.
    direct: Option<Vec<hdr::Screen>>,
}

impl Grabber {
    /// `area` is in virtual-screen coordinates.
    pub fn new(area: Rect) -> Option<Grabber> {
        if area.is_empty() {
            return None;
        }
        let info = BITMAPINFOHEADER {
            biSize: 40,
            biWidth: area.w,
            biHeight: -area.h,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        };
        unsafe {
            let screen = GetDC(0);
            let dc = CreateCompatibleDC(screen);
            let mut bits = std::ptr::null_mut();
            let dib = CreateDIBSection(dc, &info, 0, &mut bits, 0, 0);
            let old = if dib != 0 { SelectObject(dc, dib) } else { 0 };
            let g = Grabber { area, screen, dc, dib, old, bits: bits.cast(), direct: None };
            (!g.bits.is_null()).then_some(g)
        }
    }

    pub fn size(&self) -> (i32, i32) {
        (self.area.w, self.area.h)
    }

    /// The pixels as they are now. The top byte of each is undefined.
    pub fn grab(&mut self, with_cursor: bool) -> Option<&[u32]> {
        let a = self.area;
        unsafe {
            if BitBlt(self.dc, 0, 0, a.w, a.h, self.screen, a.x, a.y, SRCCOPY | CAPTUREBLT) == 0 {
                return None;
            }
            GdiFlush();
            let px = std::slice::from_raw_parts_mut(self.bits, a.w as usize * a.h as usize);
            let direct = self.direct.get_or_insert_with(|| hdr::screens(a, unseen(px, a)));
            if direct.iter_mut().any(|s| s.draw(px, a).is_err()) {
                self.direct = None; // the monitors changed: look again next time
            }
            if with_cursor {
                draw_cursor(self.dc, a);
                GdiFlush();
            }
            Some(px)
        }
    }
}

/// The monitor that a program has all to itself, if it came out black in a copy of `area`.
fn unseen(px: &[u32], area: Rect) -> Option<Rect> {
    let w = window_bounds(unsafe { GetForegroundWindow() });
    let m = monitor_at(w.x + w.w / 2, w.y + w.h / 2).rect;
    let part = m.intersect(&area);
    let black = |y: i32| {
        let row = &px[((y - area.y) * area.w + part.x - area.x) as usize..][..part.w as usize];
        row.iter().all(|p| p & 0xFF_FFFF == 0)
    };
    (w.intersect(&m) == m && !part.is_empty() && (part.y..part.bottom()).all(black)).then_some(m)
}

impl Drop for Grabber {
    fn drop(&mut self) {
        unsafe {
            if self.dib != 0 {
                SelectObject(self.dc, self.old);
                DeleteObject(self.dib);
            }
            DeleteDC(self.dc);
            ReleaseDC(0, self.screen);
        }
    }
}

pub fn grab(area: Rect, with_cursor: bool) -> Option<Bitmap> {
    let mut g = Grabber::new(area)?;
    let px = g.grab(with_cursor)?.iter().map(|p| p | 0xFF00_0000).collect();
    Some(Bitmap { w: area.w, h: area.h, px })
}

unsafe fn draw_cursor(dc: HDC, area: Rect) {
    unsafe {
        let mut c: CURSORINFO = std::mem::zeroed();
        c.cbSize = size_of::<CURSORINFO>() as u32;
        if GetCursorInfo(&mut c) == 0 || c.flags & 1 == 0 {
            return;
        }
        let mut i: ICONINFO = std::mem::zeroed();
        if GetIconInfo(c.hCursor, &mut i) == 0 {
            return;
        }
        let x = c.ptScreenPos.x - i.xHotspot as i32 - area.x;
        let y = c.ptScreenPos.y - i.yHotspot as i32 - area.y;
        DrawIconEx(dc, x, y, c.hCursor, 0, 0, 0, 0, 3); // DI_NORMAL
        for b in [i.hbmMask, i.hbmColor] {
            if b != 0 {
                DeleteObject(b);
            }
        }
    }
}
