//! Native windows: message translation, mouse capture and presenting pixels.
//!
//! Each window owns a bitmap that its handler draws into; painting just copies it out.
//! Handlers never re-enter. If Windows sends a message while a handler is running (which
//! happens whenever it resizes or destroys its own window) the event waits its turn.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::{Arc, Once};
use std::time::{Duration, Instant};

use crate::gfx::bitmap::par_chunks;
use crate::gfx::{Bitmap, Rect};
use crate::sys::guarded;
use crate::win32::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub win: bool,
}

impl Mods {
    pub fn now() -> Mods {
        let down = |vk| unsafe { GetKeyState(vk) } < 0;
        Mods {
            ctrl: down(VK_CONTROL),
            shift: down(VK_SHIFT),
            alt: down(VK_MENU),
            win: down(VK_LWIN) || down(VK_RWIN),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
    Middle,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    /// The size or scale changed and the bitmap was replaced; everything needs drawing.
    Resize,
    Move { x: i32, y: i32 },
    Leave,
    Down { button: Button, x: i32, y: i32, double: bool },
    Up { button: Button, x: i32, y: i32 },
    /// Wheel notches, positive away from the user.
    Wheel { x: i32, y: i32, notches: f32 },
    Key { vk: i32 },
    Char(char),
    Focus(bool),
    /// Another window took the mouse mid-drag.
    CaptureLost,
    Timer(usize),
    /// The pointer moved over the buttons in the frame, or the window became (in)active.
    Frame,
    /// The user asked to close; the window stays open unless the handler closes it.
    Close,
}

/// How the pixels of a window reach the screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    /// They cover it completely.
    #[default]
    Plain,
    /// A window with a border and buttons, whose whole inside is ours, title bar included.
    /// Windows shows its blurred desktop wherever our pixels are see-through.
    Framed,
    /// A floating panel of any shape: every pixel has its own transparency.
    Panel,
}

/// The buttons at the top right of a framed window, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Knob {
    Minimize,
    Maximize,
    Close,
}

impl Knob {
    pub const ALL: [Knob; 3] = [Knob::Minimize, Knob::Maximize, Knob::Close];
    /// Size of one, in device-independent pixels.
    pub const SIZE: (f32, f32) = (46.0, 32.0);

    fn code(self) -> usize {
        [HTMINBUTTON, HTMAXBUTTON, HTCLOSE][self as usize] as usize
    }

    fn from_code(code: usize) -> Option<Knob> {
        Knob::ALL.into_iter().find(|k| k.code() == code)
    }
}

/// The state of a window's frame, for whoever draws it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Frame {
    pub over: Option<Knob>,
    pub pressed: bool,
    pub active: bool,
    pub maximized: bool,
}

/// Height of the strip at the top of a framed window that moves it.
pub const CAPTION: f32 = 40.0;

pub trait Handler {
    fn event(&mut self, w: &Window, e: Event);

    /// What a newer version of the program needs to show this window as it is, unless it
    /// holds something that cannot move.
    fn keep(&self) -> Option<Kept> {
        None
    }
}

/// The contents of a window, on their way to another version of the program.
#[derive(Clone, Default)]
pub struct Kept {
    pub kind: &'static str,
    /// Names with their values.
    pub words: Vec<(&'static str, String)>,
    pub image: Option<Arc<Bitmap>>,
}

pub struct Window {
    pub hwnd: HWND,
    pub buf: RefCell<Bitmap>,
    scale: Cell<f32>,
    cursor: Cell<usize>,
    min_size: (i32, i32),
    /// Give Alt combinations to the handler only, for recording shortcuts.
    pub grab_keys: Cell<bool>,
    no_activate: bool,
    kind: Kind,
    pub frame: Cell<Frame>,
    /// Premultiplied copy of `buf`, which is what Windows wants to see.
    ready: RefCell<Vec<u32>>,
    /// Another window that shows the shadow of a panel, and the pixels in it.
    shadow: Cell<HWND>,
    shade: RefCell<Bitmap>,
    /// How far a panel has faded in, and how much lower it still is than where it belongs.
    presence: Cell<(u8, i32)>,
    /// How much lower than its place it was last shown.
    offset: Cell<i32>,
}

struct Slot {
    win: Window,
    handler: RefCell<Option<Box<dyn Handler>>>,
    pending: RefCell<VecDeque<Event>>,
    tracking: Cell<bool>,
    releasing: Cell<bool>,
    destroyed: Cell<bool>,
    high_surrogate: Cell<u16>,
    /// How often the handler has panicked.
    faults: Cell<u32>,
}

/// A window that fails this often is closed. Until then it goes on, so that one bad moment
/// does not cost the work in it.
const MOST_FAULTS: u32 = 5;

/// How to create a window. Sizes are in device-independent pixels and without the frame,
/// unless `exact`.
pub struct Options<'a> {
    pub title: &'a str,
    pub style: u32,
    pub ex_style: u32,
    /// Physical position, or `None` to centre on the monitor under the cursor.
    pub pos: Option<(i32, i32)>,
    pub size: (i32, i32),
    pub exact: bool,
    pub min_size: (i32, i32),
    pub kind: Kind,
}

impl Default for Options<'_> {
    fn default() -> Self {
        Options {
            title: "PerfectPix",
            style: WS_OVERLAPPEDWINDOW,
            ex_style: 0,
            pos: None,
            size: (800, 600),
            exact: false,
            min_size: (0, 0),
            kind: Kind::Plain,
        }
    }
}

thread_local! {
    static LIVE: RefCell<Vec<(HWND, Kind)>> = const { RefCell::new(Vec::new()) };
    static FROZEN: Cell<bool> = const { Cell::new(false) };
    static LAST_KEY: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// Whether one of our windows still exists. Handles can be reused after closing, so this
/// is asked of our own list and not of Windows.
pub fn is_open(h: HWND) -> bool {
    h != 0 && LIVE.with_borrow(|l| l.iter().any(|&(o, _)| o == h))
}

/// Every open window, except the hidden one of the controller.
pub fn all() -> Vec<HWND> {
    LIVE.with_borrow(|l| l.iter().map(|w| w.0).collect())
}

/// The open windows with a title bar.
pub fn framed() -> Vec<HWND> {
    LIVE.with_borrow(|l| l.iter().filter(|w| w.1 == Kind::Framed).map(|w| w.0).collect())
}

/// The contents of an open window, if they can move.
pub fn keep(h: HWND) -> Option<Kept> {
    if !is_open(h) {
        return None;
    }
    let slot = unsafe { (GetWindowLongPtrW(h, GWLP_USERDATA) as *const Slot).as_ref() }?;
    guarded(|| slot.handler.try_borrow().ok()?.as_ref()?.keep()).flatten()
}

/// Leaves every window as it looks now, whatever the mouse and keyboard do.
pub fn freeze(on: bool) {
    FROZEN.set(on);
}

/// Whether nobody is typing, holding a mouse button, or moving one of our windows.
pub fn hands_off() -> bool {
    const TYPING: Duration = Duration::from_millis(700);
    const MOVING_OR_IN_A_MENU: u32 = 0x2 | 0x4 | 0x8 | 0x10;
    let mut info = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    let busy = unsafe { GetGUIThreadInfo(GetCurrentThreadId(), &mut info) } != 0 && info.flags & MOVING_OR_IN_A_MENU != 0;
    let held = [1, 2, 4, 5, 6].into_iter().any(|button| unsafe { GetAsyncKeyState(button) } < 0);
    !busy && !held && LAST_KEY.get().is_none_or(|t| t.elapsed() > TYPING)
}

pub fn class_name() -> Vec<u16> {
    wide("PerfectPix.Window")
}

fn register_class() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        let name = class_name();
        let c = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: window_proc,
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: GetModuleHandleW(std::ptr::null()),
            hIcon: 0,
            hCursor: 0,
            hbrBackground: 0,
            lpszMenuName: std::ptr::null(),
            lpszClassName: name.as_ptr(),
            hIconSm: 0,
        };
        RegisterClassExW(&c);
    });
}

/// Creates a hidden window; the handler gets a first `Resize` before this returns.
pub fn open(o: Options, make: impl FnOnce(&Window) -> Box<dyn Handler>) -> Option<HWND> {
    register_class();
    let monitor = match o.pos {
        Some((x, y)) => crate::capture::monitor_at(x, y),
        None => {
            let (x, y) = crate::capture::cursor_pos();
            crate::capture::monitor_at(x, y)
        }
    };
    let scale = monitor.scale;
    let mut r = if o.exact {
        RECT { left: 0, top: 0, right: o.size.0, bottom: o.size.1 }
    } else {
        let px = |v: i32| (v as f32 * scale).round() as i32;
        RECT { left: 0, top: 0, right: px(o.size.0), bottom: px(o.size.1) }
    };
    let (class, title) = (class_name(), wide(o.title));
    unsafe {
        if !o.exact {
            AdjustWindowRectExForDpi(&mut r, o.style, 0, o.ex_style, (scale * 96.0).round() as u32);
        }
        let (mut style, mut ex_style, mut shadow) = (o.style, o.ex_style, 0);
        match o.kind {
            Kind::Plain => {}
            Kind::Framed => {
                r.top = 0;
                style &= !WS_SYSMENU; // or Windows would draw its buttons under ours
            }
            Kind::Panel => {
                ex_style |= WS_EX_LAYERED;
                shadow = CreateWindowExW(
                    ex_style | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE, class.as_ptr(), std::ptr::null(), WS_POPUP,
                    0, 0, 0, 0, 0, 0, GetModuleHandleW(std::ptr::null()), std::ptr::null(),
                );
            }
        }
        let (mut w, mut h) = (r.right - r.left, r.bottom - r.top);
        let (x, y) = o.pos.unwrap_or_else(|| {
            let a = monitor.work;
            (w, h) = (w.min(a.w), h.min(a.h));
            (a.x + (a.w - w) / 2, a.y + (a.h - h) / 2)
        });
        let hwnd = CreateWindowExW(
            // Belonging to its shadow keeps a panel in front of it.
            ex_style, class.as_ptr(), title.as_ptr(), style, x, y, w, h, shadow, 0,
            GetModuleHandleW(std::ptr::null()), std::ptr::null(),
        );
        if hwnd == 0 {
            if shadow != 0 {
                DestroyWindow(shadow);
            }
            return None;
        }
        let win = Window {
            hwnd,
            buf: RefCell::default(),
            scale: Cell::new(GetDpiForWindow(hwnd).max(96) as f32 / 96.0),
            cursor: Cell::new(IDC_ARROW),
            min_size: o.min_size,
            grab_keys: Cell::new(false),
            no_activate: o.ex_style & WS_EX_NOACTIVATE != 0,
            kind: o.kind,
            frame: Cell::new(Frame { maximized: IsZoomed(hwnd) != 0, ..Frame::default() }),
            ready: RefCell::default(),
            shadow: Cell::new(shadow),
            shade: RefCell::default(),
            presence: Cell::new((255, 0)),
            offset: Cell::new(0),
        };
        let handler = make(&win);
        let slot = Rc::new(Slot {
            win,
            handler: RefCell::new(Some(handler)),
            pending: RefCell::default(),
            tracking: Cell::new(false),
            releasing: Cell::new(false),
            destroyed: Cell::new(false),
            high_surrogate: Cell::new(0),
            faults: Cell::new(0),
        });
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Rc::into_raw(slot.clone()) as isize);
        LIVE.with_borrow_mut(|l| l.push((hwnd, o.kind)));
        if o.kind == Kind::Framed {
            // Only now do we get to say that the title bar is ours too.
            const FRAME_ONLY: u32 = 0x37; // SWP_NOSIZE | NOMOVE | NOZORDER | NOACTIVATE | FRAMECHANGED
            SetWindowPos(hwnd, 0, 0, 0, 0, 0, FRAME_ONLY);
        }
        dispatch(&slot, Event::Resize);
        Some(hwnd)
    }
}

impl Window {
    /// Physical pixels per device-independent pixel.
    pub fn scale(&self) -> f32 {
        self.scale.get()
    }

    pub fn client(&self) -> Rect {
        let mut r = RECT::default();
        unsafe { GetClientRect(self.hwnd, &mut r) };
        Rect::new(0, 0, r.right, r.bottom)
    }

    pub fn screen_rect(&self) -> Rect {
        let mut r = RECT::default();
        unsafe { GetWindowRect(self.hwnd, &mut r) };
        Rect::new(r.left, r.top, r.right - r.left, r.bottom - r.top)
    }

    pub fn invalidate(&self, r: Rect) {
        if !r.is_empty() {
            let r = RECT { left: r.x, top: r.y, right: r.right(), bottom: r.bottom() };
            unsafe { InvalidateRect(self.hwnd, &r, 0) };
        }
    }

    pub fn invalidate_all(&self) {
        if self.kind == Kind::Panel {
            return self.push();
        }
        unsafe { InvalidateRect(self.hwnd, std::ptr::null(), 0) };
    }

    pub fn set_cursor(&self, id: usize) {
        if self.cursor.replace(id) != id {
            unsafe { SetCursor(LoadCursorW(0, id as *const u16)) };
        }
    }

    pub fn set_timer(&self, id: usize, ms: u32) {
        unsafe { SetTimer(self.hwnd, id, ms, std::ptr::null()) };
    }

    pub fn kill_timer(&self, id: usize) {
        unsafe { KillTimer(self.hwnd, id) };
    }

    pub fn close(&self) {
        unsafe { DestroyWindow(self.hwnd) };
    }

    pub fn set_title(&self, s: &str) {
        unsafe { SetWindowTextW(self.hwnd, wide(s).as_ptr()) };
    }

    /// Moves and resizes in physical pixels, keeping the stacking order.
    pub fn place(&self, r: Rect) {
        unsafe { SetWindowPos(self.hwnd, 0, r.x, r.y, r.w, r.h, SWP_NOZORDER | SWP_NOACTIVATE) };
    }

    /// Shows a panel at `alpha`, `lower` pixels below its place, along with its shadow.
    pub fn appear(&self, alpha: u8, lower: i32) {
        self.presence.set((alpha, lower));
    }

    /// Gives a panel a shadow: a picture that reaches the same distance past every side.
    pub fn set_shadow(&self, b: Bitmap) {
        *self.shade.borrow_mut() = b;
    }

    pub fn shadow(&self) -> HWND {
        self.shadow.get()
    }

    fn push(&self) {
        let Ok(buf) = self.buf.try_borrow() else { return };
        let (alpha, lower) = self.presence.get();
        let r = self.screen_rect();
        let home = r.offset(0, lower - self.offset.get());
        self.offset.set(lower);
        let shade = self.shade.borrow();
        if self.shadow.get() != 0 && shade.w > 0 {
            let m = (shade.w - buf.w) / 2;
            show_layered(self.shadow.get(), &shade, (home.x - m, home.y - m), alpha);
        }
        show_layered(self.hwnd, &buf, (home.x, home.y), alpha);
    }

    fn present(&self, dc: HDC, area: Rect) {
        let Ok(buf) = self.buf.try_borrow() else { return };
        let r = area.intersect(&buf.rect());
        if r.is_empty() {
            return;
        }
        // Describe just the rows needed, as a top-down image of its own.
        let info = BITMAPINFOHEADER {
            biSize: 40,
            biWidth: buf.w,
            biHeight: -r.h,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        };
        let from = &buf.px[(r.y * buf.w) as usize..][..(r.h * buf.w) as usize];
        let mut ready = self.ready.borrow_mut();
        let from = if self.kind == Kind::Framed {
            ready.clear();
            ready.extend_from_slice(from);
            premultiply(&mut ready, buf.w);
            &ready[..]
        } else {
            from
        };
        unsafe {
            StretchDIBits(dc, r.x, r.y, r.w, r.h, r.x, 0, r.w, r.h, from.as_ptr().cast(), &info, 0, SRCCOPY);
        }
    }

    /// What is under a point of the screen, as Windows wants to know it.
    unsafe fn hit_test(&self, l: LPARAM) -> LRESULT {
        unsafe {
            let found = DefWindowProcW(self.hwnd, WM_NCHITTEST, 0, l);
            if found != HTCLIENT {
                return found;
            }
            let (x, y) = point(l);
            let mut p = POINT { x, y };
            ScreenToClient(self.hwnd, &mut p);
            let (s, w) = (self.scale(), self.client().w);
            let px = |v: f32| (v * s).round() as i32;
            if IsZoomed(self.hwnd) == 0 && p.y < px(6.0) {
                let corner = px(12.0);
                return if p.x < corner { HTTOPLEFT } else if p.x >= w - corner { HTTOPRIGHT } else { HTTOP };
            }
            let nth = (w - 1 - p.x) / px(Knob::SIZE.0);
            if p.y < px(Knob::SIZE.1) && (0..3).contains(&nth) {
                return Knob::ALL[2 - nth as usize].code() as LRESULT;
            }
            if p.y < px(CAPTION) { HTCAPTION } else { HTCLIENT }
        }
    }

    fn set_frame(&self, change: impl FnOnce(&mut Frame)) -> bool {
        let mut f = self.frame.get();
        change(&mut f);
        self.frame.replace(f) != f
    }

    /// The menu of a window's title bar, which Windows only opens for its own buttons.
    unsafe fn system_menu(&self, x: i32, y: i32) {
        unsafe {
            let menu = GetSystemMenu(self.hwnd, 0);
            let zoomed = IsZoomed(self.hwnd) != 0;
            for (item, on) in [
                (SC_RESTORE, zoomed), (SC_MOVE, !zoomed), (SC_SIZE, !zoomed), (SC_MINIMIZE, true), (SC_MAXIMIZE, !zoomed),
                (SC_CLOSE, true),
            ] {
                EnableMenuItem(menu, item as u32, !on as u32);
            }
            const RETURN_COMMAND: u32 = 0x100;
            let chosen = TrackPopupMenu(menu, RETURN_COMMAND, x, y, 0, self.hwnd, std::ptr::null());
            if chosen != 0 {
                PostMessageW(self.hwnd, WM_SYSCOMMAND, chosen as usize, 0);
            }
        }
    }
}

#[cfg(test)]
thread_local! {
    /// When something was put on the screen.
    pub static SHOWN: RefCell<Vec<std::time::Instant>> = const { RefCell::new(Vec::new()) };
}

fn premultiply(px: &mut [u32], w: i32) {
    par_chunks(px, w.max(1) as usize, |_, row| {
        for p in row.iter_mut().filter(|p| **p >> 24 != 255) {
            let a = *p >> 24;
            let ch = |s: u32| (((*p >> s & 255) * a + 127) / 255) << s;
            *p = a << 24 | ch(16) | ch(8) | ch(0);
        }
    });
}

/// Puts a picture on the screen as a window of its own, see-through parts included.
fn show_layered(h: HWND, b: &Bitmap, at: (i32, i32), alpha: u8) {
    if b.w == 0 || b.h == 0 {
        return;
    }
    let info = BITMAPINFOHEADER {
        biSize: 40, biWidth: b.w, biHeight: -b.h, biPlanes: 1, biBitCount: 32, ..Default::default()
    };
    unsafe {
        let dc = CreateCompatibleDC(0);
        let mut bits = std::ptr::null_mut();
        let dib = CreateDIBSection(dc, &info, 0, &mut bits, 0, 0);
        if dib != 0 && !bits.is_null() {
            let old = SelectObject(dc, dib);
            let px = std::slice::from_raw_parts_mut(bits as *mut u32, b.px.len());
            px.copy_from_slice(&b.px);
            premultiply(px, b.w);
            let (at, size, zero) = (POINT { x: at.0, y: at.1 }, POINT { x: b.w, y: b.h }, POINT::default());
            let blend = (alpha as u32) << 16 | 1 << 24; // AC_SRC_OVER, with the alpha of each pixel
            UpdateLayeredWindow(h, 0, &at, &size, dc, &zero, 0, &blend, 2);
            SelectObject(dc, old);
            DeleteObject(dib);
        }
        DeleteDC(dc);
    }
}

/// Shows a window and gives it the keyboard.
pub fn show_front(hwnd: HWND) {
    unsafe {
        ShowWindow(hwnd, if IsIconic(hwnd) != 0 { SW_RESTORE } else { SW_SHOW });
        SetForegroundWindow(hwnd);
    }
}

fn dispatch(slot: &Rc<Slot>, e: Event) {
    if FROZEN.get() && !matches!(e, Event::Resize | Event::Timer(_) | Event::Frame) {
        return;
    }
    slot.pending.borrow_mut().push_back(e);
    // A missing handler means it is running further up the stack and will drain the queue.
    let Some(mut handler) = slot.handler.borrow_mut().take() else { return };
    loop {
        let next = slot.pending.borrow_mut().pop_front();
        let Some(e) = next else { break };
        if slot.destroyed.get() {
            break;
        }
        if e == Event::Resize {
            let r = slot.win.client();
            *slot.win.buf.borrow_mut() = Bitmap::new(r.w, r.h, 0xFF00_0000);
        }
        if guarded(|| handler.event(&slot.win, e)).is_none() {
            slot.faults.set(slot.faults.get() + 1);
            if slot.faults.get() >= MOST_FAULTS && !slot.destroyed.get() {
                slot.win.close();
            }
        }
    }
    if !slot.destroyed.get() {
        *slot.handler.borrow_mut() = Some(handler);
    }
}

fn point(l: LPARAM) -> (i32, i32) {
    (l as u16 as i16 as i32, (l >> 16) as u16 as i16 as i32)
}

unsafe extern "system" fn window_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let raw = GetWindowLongPtrW(h, GWLP_USERDATA) as *const Slot;
        if raw.is_null() {
            return DefWindowProcW(h, m, w, l);
        }
        // Hold our own reference: the handler may destroy the window under us.
        Rc::increment_strong_count(raw);
        let slot = Rc::from_raw(raw);
        // A panic must not reach Windows, which would end the program.
        guarded(|| handle(&slot, h, m, w, l)).unwrap_or(Some(0)).unwrap_or_else(|| DefWindowProcW(h, m, w, l))
    }
}

/// The parts of a window that have to be painted again. Painting only offers the rectangle
/// around all of them, which is the whole screen when two thin lines cross it.
unsafe fn stale(h: HWND) -> Vec<RECT> {
    // The data starts with a header as large as two rectangles; the number of them is in it.
    let mut all: Vec<RECT> = Vec::new();
    unsafe {
        let region = CreateRectRgn(0, 0, 0, 0);
        GetUpdateRgn(h, region, 0);
        let n = GetRegionData(region, 0, std::ptr::null_mut());
        all.resize((n as usize).div_ceil(size_of::<RECT>()), RECT::default());
        let got = GetRegionData(region, n, all.as_mut_ptr().cast());
        DeleteObject(region);
        if n == 0 || got != n || all.len() < 2 {
            return vec![];
        }
    }
    let count = all[0].right as usize;
    all.drain(..2);
    all.truncate(count);
    all
}

/// Reads what a message points at. Any program can send one that points nowhere.
unsafe fn pointed_at<T: Copy + Default>(l: LPARAM) -> Option<T> {
    let mut out = T::default();
    let n = size_of::<T>();
    unsafe { ReadProcessMemory(GetCurrentProcess(), l as *const _, (&raw mut out).cast(), n, std::ptr::null_mut()) != 0 }
        .then_some(out)
}

unsafe fn handle(slot: &Rc<Slot>, h: HWND, m: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
    let win = &slot.win;
    let (x, y) = point(l);
    if matches!(m, WM_KEYDOWN | WM_SYSKEYDOWN | WM_CHAR) {
        LAST_KEY.set(Some(Instant::now()));
    }
    let button = match m {
        WM_LBUTTONDOWN | WM_LBUTTONUP | WM_LBUTTONDBLCLK => Button::Left,
        WM_RBUTTONDOWN | WM_RBUTTONUP => Button::Right,
        _ => Button::Middle,
    };
    match m {
        WM_PAINT => unsafe {
            let parts = if win.kind == Kind::Plain { stale(h) } else { vec![] };
            let mut p: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(h, &mut p);
            let all = [p.rcPaint];
            for r in if parts.is_empty() { &all[..] } else { &parts } {
                win.present(dc, Rect::new(r.left, r.top, r.right - r.left, r.bottom - r.top));
            }
            EndPaint(h, &p);
            #[cfg(test)]
            SHOWN.with_borrow_mut(|s| s.push(std::time::Instant::now()));
        },
        WM_ERASEBKGND => return Some(1),
        WM_NCCALCSIZE if win.kind == Kind::Framed && w != 0 && l != 0 => unsafe {
            // Keep the borders, but give the title bar to ourselves.
            let r = l as *mut RECT;
            let top = (*r).top;
            DefWindowProcW(h, m, w, l);
            // A maximised window hangs over the edges of the monitor by its border.
            let over = GetSystemMetrics(SM_CYSIZEFRAME) + GetSystemMetrics(SM_CXPADDEDBORDER);
            (*r).top = top + if IsZoomed(h) != 0 { over } else { 0 };
        },
        WM_NCHITTEST if win.kind == Kind::Framed => return Some(unsafe { win.hit_test(l) }),
        WM_NCMOUSEMOVE | WM_NCMOUSELEAVE if win.kind == Kind::Framed => {
            let over = if m == WM_NCMOUSEMOVE { Knob::from_code(w) } else { None };
            if win.set_frame(|f| (f.over, f.pressed) = (over, f.pressed && f.over == over)) {
                if over.is_some() {
                    let mut t = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: 0x12, // TME_NONCLIENT | TME_LEAVE
                        hwndTrack: h,
                        dwHoverTime: 0,
                    };
                    unsafe { TrackMouseEvent(&mut t) };
                }
                dispatch(slot, Event::Frame);
            }
            return None;
        }
        WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if win.kind == Kind::Framed => {
            Knob::from_code(w)?;
            win.set_frame(|f| f.pressed = true);
            dispatch(slot, Event::Frame);
        }
        WM_NCLBUTTONUP if win.kind == Kind::Framed => {
            let knob = Knob::from_code(w)?;
            let was = win.frame.get().pressed;
            win.set_frame(|f| f.pressed = false);
            dispatch(slot, Event::Frame);
            if was {
                let zoomed = unsafe { IsZoomed(h) } != 0;
                let command = match knob {
                    Knob::Minimize => SC_MINIMIZE,
                    Knob::Maximize if zoomed => SC_RESTORE,
                    Knob::Maximize => SC_MAXIMIZE,
                    Knob::Close => SC_CLOSE,
                };
                unsafe { PostMessageW(h, WM_SYSCOMMAND, command, 0) };
            }
        }
        WM_NCRBUTTONUP if win.kind == Kind::Framed && w as LRESULT == HTCAPTION => unsafe { win.system_menu(x, y) },
        WM_SYSCOMMAND if win.kind == Kind::Framed && w & 0xFFF0 == SC_KEYMENU && l == ' ' as isize => {
            let r = win.screen_rect();
            unsafe { win.system_menu(r.x + 8, r.y + 8) };
        }
        WM_NCACTIVATE if FROZEN.get() => return Some(1),
        WM_NCACTIVATE if win.kind == Kind::Framed => {
            if win.set_frame(|f| f.active = w != 0) {
                dispatch(slot, Event::Frame);
            }
            return None;
        }
        WM_SIZE => {
            // Minimising reports 0x0, which is not worth redrawing for.
            if l != 0 {
                win.set_frame(|f| f.maximized = w == 2);
                dispatch(slot, Event::Resize);
            }
        }
        WM_DPICHANGED => unsafe {
            win.scale.set((w & 0xFFFF).clamp(96, 960) as f32 / 96.0);
            if let Some(r) = pointed_at::<RECT>(l) {
                win.place(Rect::from_corners((r.left, r.top), (r.right - 1, r.bottom - 1)));
            }
            dispatch(slot, Event::Resize);
        },
        WM_GETMINMAXINFO if l != 0 => unsafe {
            let info = &mut *(l as *mut MINMAXINFO);
            let px = |v: i32| (v as f32 * win.scale()) as i32;
            if win.min_size.0 > 0 {
                info.ptMinTrackSize = POINT { x: px(win.min_size.0), y: px(win.min_size.1) };
            } else {
                // Borderless windows such as the overlay may span several monitors.
                info.ptMaxTrackSize = POINT { x: 60_000, y: 60_000 };
            }
        },
        WM_MOUSEMOVE => {
            if !slot.tracking.replace(true) {
                let mut t = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: 2, // TME_LEAVE
                    hwndTrack: h,
                    dwHoverTime: 0,
                };
                unsafe { TrackMouseEvent(&mut t) };
            }
            dispatch(slot, Event::Move { x, y });
            // Windows paints when nothing else is waiting, and with a fast mouse the next move
            // always is. So show this one before asking for more.
            unsafe { UpdateWindow(h) };
        }
        WM_MOUSELEAVE => {
            slot.tracking.set(false);
            dispatch(slot, Event::Leave);
        }
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_LBUTTONDBLCLK => {
            unsafe { SetCapture(h) };
            dispatch(slot, Event::Down { button, x, y, double: m == WM_LBUTTONDBLCLK });
        }
        WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP => {
            slot.releasing.set(true);
            unsafe { ReleaseCapture() };
            slot.releasing.set(false);
            dispatch(slot, Event::Up { button, x, y });
        }
        WM_CAPTURECHANGED => {
            if !slot.releasing.get() && l != h {
                dispatch(slot, Event::CaptureLost);
            }
        }
        WM_MOUSEWHEEL => {
            let mut p = POINT { x, y };
            unsafe { ScreenToClient(h, &mut p) };
            let notches = (w >> 16) as u16 as i16 as f32 / 120.0;
            dispatch(slot, Event::Wheel { x: p.x, y: p.y, notches });
        }
        WM_SETCURSOR => {
            if l & 0xFFFF != 1 {
                return None; // over the frame, where Windows picks the resize arrows
            }
            unsafe { SetCursor(LoadCursorW(0, win.cursor.get() as *const u16)) };
            return Some(1);
        }
        WM_MOUSEACTIVATE if win.no_activate => return Some(3), // MA_NOACTIVATE
        WM_KEYDOWN => dispatch(slot, Event::Key { vk: w as i32 }),
        WM_SYSKEYDOWN => {
            dispatch(slot, Event::Key { vk: w as i32 });
            return win.grab_keys.get().then_some(0);
        }
        // Print Screen is the one key that only reports being released.
        WM_KEYUP | WM_SYSKEYUP if w as i32 == VK_SNAPSHOT => {
            dispatch(slot, Event::Key { vk: VK_SNAPSHOT });
        }
        WM_CHAR => {
            let unit = w as u16;
            if (0xD800..0xDC00).contains(&unit) {
                slot.high_surrogate.set(unit);
            } else {
                let pair = [slot.high_surrogate.take(), unit];
                let units = if (0xDC00..0xE000).contains(&unit) { &pair[..] } else { &pair[1..] };
                if let Some(Ok(c)) = char::decode_utf16(units.iter().copied()).next() {
                    dispatch(slot, Event::Char(c));
                }
            }
        }
        WM_SETFOCUS => dispatch(slot, Event::Focus(true)),
        WM_KILLFOCUS => dispatch(slot, Event::Focus(false)),
        WM_TIMER => dispatch(slot, Event::Timer(w)),
        WM_CLOSE => dispatch(slot, Event::Close),
        WM_DESTROY => {
            slot.destroyed.set(true);
            if win.shadow.get() != 0 {
                unsafe { PostMessageW(win.shadow.get(), WM_CLOSE, 0, 0) };
            }
            LIVE.with_borrow_mut(|l| l.retain(|&(o, _)| o != h));
            unsafe {
                let raw = SetWindowLongPtrW(h, GWLP_USERDATA, 0) as *const Slot;
                drop(Rc::from_raw(raw));
            }
            // Dropped here unless the handler is running, in which case `dispatch` drops it.
            let handler = slot.handler.borrow_mut().take();
            drop(handler);
        }
        _ => return None,
    }
    Some(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Clumsy(Rc<Cell<u32>>);

    impl Handler for Clumsy {
        fn event(&mut self, _: &Window, e: Event) {
            if let Event::Key { vk } = e {
                self.0.set(self.0.get() + 1);
                assert!(vk != VK_ESCAPE, "on purpose");
            }
        }
    }

    /// The window is never shown.
    fn clumsy() -> (HWND, Rc<Cell<u32>>) {
        let count = Rc::new(Cell::new(0));
        let theirs = count.clone();
        let options = Options { pos: Some((0, 0)), size: (50, 50), style: WS_POPUP, exact: true, ..Options::default() };
        (open(options, |_| Box::new(Clumsy(theirs))).unwrap(), count)
    }

    #[test]
    fn a_window_survives_a_panic_but_not_one_after_the_other() {
        let (h, count) = clumsy();
        let press = |vk: i32| unsafe { SendMessageW(h, WM_KEYDOWN, vk as usize, 0) };
        press(VK_ESCAPE);
        press(VK_HOME);
        assert!(is_open(h) && count.get() == 2, "it carries on after the first");
        (1..MOST_FAULTS).for_each(|_| {
            press(VK_ESCAPE);
        });
        assert!(!is_open(h));
    }

    #[test]
    fn messages_that_point_nowhere_do_no_harm() {
        let (h, _) = clumsy();
        for l in [0, 1, 8, 0x1_0000, isize::MAX, -1, -16] {
            for m in [WM_DPICHANGED, WM_SIZE, WM_TIMER, WM_CHAR, WM_MOUSEWHEEL, WM_SETCURSOR, WM_CAPTURECHANGED, WM_SYSCOMMAND] {
                for w in [0, 7, 96, 0xFFFF, usize::MAX] {
                    if m != WM_SYSCOMMAND || w == 0 {
                        unsafe { SendMessageW(h, m, w, l) };
                    }
                }
            }
        }
        assert!(is_open(h));
        unsafe { DestroyWindow(h) };
        assert!(!is_open(h));
    }
}
