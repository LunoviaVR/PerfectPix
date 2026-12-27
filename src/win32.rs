//! The slice of the Windows API this app uses, declared by hand from the SDK headers.
//! Names match Microsoft's so the official documentation applies directly.
#![allow(non_snake_case, non_camel_case_types, clippy::upper_case_acronyms)]

use std::ffi::c_void;

pub type HANDLE = isize;
pub type HWND = isize;
pub type HDC = isize;
pub type HMONITOR = isize;
pub type WPARAM = usize;
pub type LPARAM = isize;
pub type LRESULT = isize;
pub type BOOL = i32;
pub type HRESULT = i32;
pub type WNDPROC = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT;

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct POINT {
    pub x: i32,
    pub y: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct RECT {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MSG {
    pub hwnd: HWND,
    pub message: u32,
    pub wParam: WPARAM,
    pub lParam: LPARAM,
    pub time: u32,
    pub pt: POINT,
}

#[repr(C)]
pub struct WNDCLASSEXW {
    pub cbSize: u32,
    pub style: u32,
    pub lpfnWndProc: WNDPROC,
    pub cbClsExtra: i32,
    pub cbWndExtra: i32,
    pub hInstance: HANDLE,
    pub hIcon: HANDLE,
    pub hCursor: HANDLE,
    pub hbrBackground: HANDLE,
    pub lpszMenuName: *const u16,
    pub lpszClassName: *const u16,
    pub hIconSm: HANDLE,
}

#[repr(C)]
pub struct PAINTSTRUCT {
    pub hdc: HDC,
    pub fErase: BOOL,
    pub rcPaint: RECT,
    pub fRestore: BOOL,
    pub fIncUpdate: BOOL,
    pub rgbReserved: [u8; 32],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct BITMAPINFOHEADER {
    pub biSize: u32,
    pub biWidth: i32,
    pub biHeight: i32,
    pub biPlanes: u16,
    pub biBitCount: u16,
    pub biCompression: u32,
    pub biSizeImage: u32,
    pub biXPelsPerMeter: i32,
    pub biYPelsPerMeter: i32,
    pub biClrUsed: u32,
    pub biClrImportant: u32,
}

#[repr(C)]
pub struct ICONINFO {
    pub fIcon: BOOL,
    pub xHotspot: u32,
    pub yHotspot: u32,
    pub hbmMask: HANDLE,
    pub hbmColor: HANDLE,
}

#[repr(C)]
pub struct CURSORINFO {
    pub cbSize: u32,
    pub flags: u32,
    pub hCursor: HANDLE,
    pub ptScreenPos: POINT,
}

#[repr(C)]
#[derive(Default)]
pub struct MONITORINFO {
    pub cbSize: u32,
    pub rcMonitor: RECT,
    pub rcWork: RECT,
    pub dwFlags: u32,
}

#[repr(C)]
pub struct TRACKMOUSEEVENT {
    pub cbSize: u32,
    pub dwFlags: u32,
    pub hwndTrack: HWND,
    pub dwHoverTime: u32,
}

#[repr(C)]
pub struct MOUSEINPUT {
    pub dx: i32,
    pub dy: i32,
    pub mouseData: i32,
    pub dwFlags: u32,
    pub time: u32,
    pub dwExtraInfo: usize,
}

/// Only the mouse form, which is also the largest.
#[repr(C)]
pub struct INPUT {
    pub kind: u32,
    pub mouse: MOUSEINPUT,
}

#[repr(C)]
pub struct MINMAXINFO {
    pub ptReserved: POINT,
    pub ptMaxSize: POINT,
    pub ptMaxPosition: POINT,
    pub ptMinTrackSize: POINT,
    pub ptMaxTrackSize: POINT,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct WINDOWPLACEMENT {
    pub length: u32,
    pub flags: u32,
    pub showCmd: u32,
    pub ptMinPosition: POINT,
    pub ptMaxPosition: POINT,
    pub rcNormalPosition: RECT,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct GUITHREADINFO {
    pub cbSize: u32,
    pub flags: u32,
    pub hwndActive: HWND,
    pub hwndFocus: HWND,
    pub hwndCapture: HWND,
    pub hwndMenuOwner: HWND,
    pub hwndMoveSize: HWND,
    pub hwndCaret: HWND,
    pub rcCaret: RECT,
}

#[repr(C)]
pub struct SYSTEMTIME {
    pub wYear: u16,
    pub wMonth: u16,
    pub wDayOfWeek: u16,
    pub wDay: u16,
    pub wHour: u16,
    pub wMinute: u16,
    pub wSecond: u16,
    pub wMilliseconds: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct GUID(pub u32, pub u16, pub u16, pub [u8; 8]);

#[repr(C)]
pub struct COPYDATASTRUCT {
    pub dwData: usize,
    pub cbData: u32,
    pub lpData: *const c_void,
}

#[repr(C)]
pub struct NOTIFYICONDATAW {
    pub cbSize: u32,
    pub hWnd: HWND,
    pub uID: u32,
    pub uFlags: u32,
    pub uCallbackMessage: u32,
    pub hIcon: HANDLE,
    pub szTip: [u16; 128],
    pub dwState: u32,
    pub dwStateMask: u32,
    pub szInfo: [u16; 256],
    pub uVersion: u32,
    pub szInfoTitle: [u16; 64],
    pub dwInfoFlags: u32,
    pub guidItem: GUID,
    pub hBalloonIcon: HANDLE,
}

#[repr(C)]
pub struct SHFILEOPSTRUCTW {
    pub hwnd: HWND,
    pub wFunc: u32,
    pub pFrom: *const u16,
    pub pTo: *const u16,
    pub fFlags: u16,
    pub fAnyOperationsAborted: BOOL,
    pub hNameMappings: *mut c_void,
    pub lpszProgressTitle: *const u16,
}

#[repr(C)]
pub struct COMDLG_FILTERSPEC {
    pub pszName: *const u16,
    pub pszSpec: *const u16,
}

// Sizes from the 64-bit SDK. A field in the wrong place would corrupt memory silently.
const _: () = {
    assert!(size_of::<WNDCLASSEXW>() == 80);
    assert!(size_of::<PAINTSTRUCT>() == 72);
    assert!(size_of::<BITMAPINFOHEADER>() == 40);
    assert!(size_of::<ICONINFO>() == 32);
    assert!(size_of::<CURSORINFO>() == 24);
    assert!(size_of::<MONITORINFO>() == 40);
    assert!(size_of::<NOTIFYICONDATAW>() == 976);
    assert!(size_of::<SHFILEOPSTRUCTW>() == 56);
    assert!(size_of::<MSG>() == 48);
    assert!(size_of::<WINDOWPLACEMENT>() == 44);
    assert!(size_of::<GUITHREADINFO>() == 72);
    assert!(size_of::<INPUT>() == 40);
};

macro_rules! constants {
    ($($t:ty: $($n:ident = $v:expr),+ $(,)?;)+) => { $($(pub const $n: $t = $v;)+)+ };
}

constants! {
    u32:
        WM_DESTROY = 0x0002, WM_SIZE = 0x0005, WM_SETFOCUS = 0x0007,
        WM_KILLFOCUS = 0x0008, WM_PAINT = 0x000F, WM_CLOSE = 0x0010, WM_ERASEBKGND = 0x0014,
        WM_NCCALCSIZE = 0x0083, WM_NCHITTEST = 0x0084, WM_NCACTIVATE = 0x0086, WM_NCMOUSEMOVE = 0x00A0,
        WM_NCLBUTTONDOWN = 0x00A1, WM_NCLBUTTONUP = 0x00A2, WM_NCLBUTTONDBLCLK = 0x00A3,
        WM_NCRBUTTONUP = 0x00A5, WM_NCMOUSELEAVE = 0x02A2, WM_SYSCOMMAND = 0x0112,
        WM_ENDSESSION = 0x0016, WM_SETTINGCHANGE = 0x001A, WM_SETCURSOR = 0x0020, WM_MOUSEACTIVATE = 0x0021,
        WM_GETMINMAXINFO = 0x0024, WM_SETICON = 0x0080, WM_COPYDATA = 0x004A,
        WM_KEYDOWN = 0x0100, WM_KEYUP = 0x0101, WM_CHAR = 0x0102, WM_SYSKEYDOWN = 0x0104,
        WM_SYSKEYUP = 0x0105, WM_TIMER = 0x0113,
        WM_MOUSEMOVE = 0x0200, WM_LBUTTONDOWN = 0x0201, WM_LBUTTONUP = 0x0202,
        WM_LBUTTONDBLCLK = 0x0203, WM_RBUTTONDOWN = 0x0204, WM_RBUTTONUP = 0x0205,
        WM_MBUTTONDOWN = 0x0207, WM_MBUTTONUP = 0x0208, WM_MOUSEWHEEL = 0x020A,
        WM_CAPTURECHANGED = 0x0215, WM_MOUSELEAVE = 0x02A3, WM_DPICHANGED = 0x02E0,
        WM_HOTKEY = 0x0312, WM_APP = 0x8000,
        CS_DBLCLKS = 8,
        WS_POPUP = 0x8000_0000, WS_OVERLAPPEDWINDOW = 0x00CF_0000, WS_SYSMENU = 0x0008_0000,
        WS_MINIMIZE = 0x2000_0000, WS_MAXIMIZE = 0x0100_0000,
        WS_EX_TOPMOST = 0x8, WS_EX_TOOLWINDOW = 0x80, WS_EX_LAYERED = 0x8_0000,
        WS_EX_NOACTIVATE = 0x0800_0000, WS_EX_TRANSPARENT = 0x20,
        LWA_COLORKEY = 1, MOUSEEVENTF_WHEEL = 0x800,
        ES_CONTINUOUS = 0x8000_0000, ES_DISPLAY_REQUIRED = 2,
        SWP_NOSIZE = 0x1, SWP_NOMOVE = 0x2, SWP_NOZORDER = 0x4, SWP_NOACTIVATE = 0x10, SWP_SHOWWINDOW = 0x40,
        SRCCOPY = 0x00CC_0020, CAPTUREBLT = 0x4000_0000,
        DWMWA_TRANSITIONS_FORCEDISABLED = 3, DWMWA_EXTENDED_FRAME_BOUNDS = 9, DWMWA_CLOAK = 13, DWMWA_CLOAKED = 14, DWMWA_USE_IMMERSIVE_DARK_MODE = 20,
        DWMWA_WINDOW_CORNER_PREFERENCE = 33, DWMWA_BORDER_COLOR = 34, DWMWA_CAPTION_COLOR = 35,
        DWMWA_SYSTEMBACKDROP_TYPE = 38,
        WDA_EXCLUDEFROMCAPTURE = 0x11,
        MOD_ALT = 1, MOD_CONTROL = 2, MOD_SHIFT = 4, MOD_WIN = 8, MOD_NOREPEAT = 0x4000,
        CF_DIB = 8, CF_UNICODETEXT = 13, CF_HDROP = 15,
        NIM_ADD = 0, NIM_DELETE = 2,
        NIF_MESSAGE = 1, NIF_ICON = 2, NIF_TIP = 4,
        MONITOR_DEFAULTTONEAREST = 2,
        HKEY_SZ = 1,
        RRF_RT_REG_SZ = 2, RRF_RT_REG_DWORD = 0x10,
        FOS_OVERWRITEPROMPT = 0x2, FOS_PICKFOLDERS = 0x20, FOS_FORCEFILESYSTEM = 0x40;
    i32:
        SW_HIDE = 0, SW_SHOW = 5, SW_SHOWNOACTIVATE = 4, SW_RESTORE = 9,
        GWLP_USERDATA = -21,
        SM_XVIRTUALSCREEN = 76, SM_YVIRTUALSCREEN = 77, SM_CXVIRTUALSCREEN = 78,
        SM_CYVIRTUALSCREEN = 79, SM_CYSIZEFRAME = 33, SM_CXPADDEDBORDER = 92, SM_CXSMICON = 49, SM_CXICON = 11;
    isize:
        HTCLIENT = 1, HTCAPTION = 2, HTMINBUTTON = 8, HTMAXBUTTON = 9, HTTOP = 12, HTTOPLEFT = 13,
        HTTOPRIGHT = 14, HTCLOSE = 20,
        HKEY_CURRENT_USER = 0xFFFF_FFFF_8000_0001_u64 as isize,
        PER_MONITOR_AWARE_V2 = -4;
    i32:
        VK_BACK = 0x08, VK_TAB = 0x09, VK_RETURN = 0x0D, VK_SHIFT = 0x10, VK_CONTROL = 0x11,
        VK_MENU = 0x12, VK_ESCAPE = 0x1B, VK_SPACE = 0x20, VK_END = 0x23, VK_HOME = 0x24,
        VK_LEFT = 0x25, VK_UP = 0x26, VK_RIGHT = 0x27, VK_DOWN = 0x28, VK_SNAPSHOT = 0x2C,
        VK_INSERT = 0x2D, VK_DELETE = 0x2E, VK_PAUSE = 0x13, VK_SCROLL = 0x91, VK_LWIN = 0x5B, VK_RWIN = 0x5C;
    usize:
        SC_SIZE = 0xF000, SC_MOVE = 0xF010, SC_MINIMIZE = 0xF020, SC_MAXIMIZE = 0xF030, SC_CLOSE = 0xF060,
        SC_KEYMENU = 0xF100, SC_RESTORE = 0xF120,
        IDC_ARROW = 32512, IDC_IBEAM = 32513, IDC_CROSS = 32515,
        IDC_SIZEALL = 32646, IDC_HAND = 32649;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    pub fn GetModuleHandleW(name: *const u16) -> HANDLE;
    pub fn GetLastError() -> u32;
    pub fn GetCurrentThread() -> HANDLE;
    pub fn GetCurrentThreadId() -> u32;
    pub fn SetThreadPriority(thread: HANDLE, priority: i32) -> BOOL;
    pub fn GetCurrentProcess() -> HANDLE;
    pub fn ReadProcessMemory(process: HANDLE, at: *const c_void, to: *mut c_void, n: usize, read: *mut usize) -> BOOL;
    pub fn SetDllDirectoryW(path: *const u16) -> BOOL;
    pub fn SetDefaultDllDirectories(flags: u32) -> BOOL;
    pub fn SetErrorMode(mode: u32) -> u32;
    pub fn MultiByteToWideChar(page: u32, flags: u32, s: *const u8, n: i32, out: *mut u16, room: i32) -> i32;
    pub fn LoadLibraryExW(name: *const u16, file: HANDLE, flags: u32) -> HANDLE;
    pub fn GetProcAddress(lib: HANDLE, name: *const u8) -> *const c_void;
    pub fn SetThreadExecutionState(f: u32) -> u32;
    pub fn CreateMutexW(attrs: *const c_void, owner: BOOL, name: *const u16) -> HANDLE;
    pub fn GlobalAlloc(flags: u32, bytes: usize) -> HANDLE;
    pub fn GlobalLock(h: HANDLE) -> *mut c_void;
    pub fn GlobalUnlock(h: HANDLE) -> BOOL;
    pub fn GlobalSize(h: HANDLE) -> usize;
    pub fn GlobalFree(h: HANDLE) -> HANDLE;
    pub fn GetLocalTime(t: *mut SYSTEMTIME);
    pub fn OpenProcess(access: u32, inherit: BOOL, pid: u32) -> HANDLE;
    pub fn CloseHandle(h: HANDLE) -> BOOL;
    pub fn QueryFullProcessImageNameW(h: HANDLE, flags: u32, buf: *mut u16, len: *mut u32) -> BOOL;
}

#[link(name = "user32")]
unsafe extern "system" {
    pub fn RegisterClassExW(c: *const WNDCLASSEXW) -> u16;
    pub fn CreateWindowExW(
        ex: u32, class: *const u16, title: *const u16, style: u32, x: i32, y: i32, w: i32, h: i32,
        parent: HWND, menu: HANDLE, instance: HANDLE, param: *const c_void,
    ) -> HWND;
    pub fn DefWindowProcW(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT;
    pub fn DestroyWindow(h: HWND) -> BOOL;
    pub fn ShowWindow(h: HWND, cmd: i32) -> BOOL;
    pub fn SetWindowPos(h: HWND, after: HWND, x: i32, y: i32, cx: i32, cy: i32, flags: u32) -> BOOL;
    pub fn GetMessageW(m: *mut MSG, h: HWND, min: u32, max: u32) -> BOOL;
    pub fn PeekMessageW(m: *mut MSG, h: HWND, min: u32, max: u32, remove: u32) -> BOOL;
    pub fn GetGUIThreadInfo(thread: u32, info: *mut GUITHREADINFO) -> BOOL;
    pub fn GetWindowPlacement(h: HWND, p: *mut WINDOWPLACEMENT) -> BOOL;
    pub fn GetAsyncKeyState(vk: i32) -> i16;
    pub fn TranslateMessage(m: *const MSG) -> BOOL;
    pub fn DispatchMessageW(m: *const MSG) -> LRESULT;
    pub fn PostMessageW(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> BOOL;
    pub fn SendMessageW(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT;
    pub fn SendMessageTimeoutW(
        h: HWND, m: u32, w: WPARAM, l: LPARAM, flags: u32, ms: u32, result: *mut usize,
    ) -> LRESULT;
    pub fn PostQuitMessage(code: i32);
    pub fn SetWindowLongPtrW(h: HWND, i: i32, v: isize) -> isize;
    pub fn GetWindowLongPtrW(h: HWND, i: i32) -> isize;
    pub fn BeginPaint(h: HWND, p: *mut PAINTSTRUCT) -> HDC;
    pub fn EndPaint(h: HWND, p: *const PAINTSTRUCT) -> BOOL;
    pub fn InvalidateRect(h: HWND, r: *const RECT, erase: BOOL) -> BOOL;
    pub fn UpdateWindow(h: HWND) -> BOOL;
    pub fn GetUpdateRgn(h: HWND, region: HANDLE, erase: BOOL) -> i32;
    pub fn GetClientRect(h: HWND, r: *mut RECT) -> BOOL;
    pub fn GetWindowRect(h: HWND, r: *mut RECT) -> BOOL;
    pub fn GetCursorPos(p: *mut POINT) -> BOOL;
    pub fn SetCursorPos(x: i32, y: i32) -> BOOL;
    pub fn WindowFromPoint(p: POINT) -> HWND;
    pub fn SendInput(n: u32, i: *const INPUT, size: i32) -> u32;
    pub fn ScreenToClient(h: HWND, p: *mut POINT) -> BOOL;
    pub fn LoadCursorW(inst: HANDLE, name: *const u16) -> HANDLE;
    pub fn SetCursor(c: HANDLE) -> HANDLE;
    pub fn SetCapture(h: HWND) -> HWND;
    pub fn ReleaseCapture() -> BOOL;
    pub fn TrackMouseEvent(t: *mut TRACKMOUSEEVENT) -> BOOL;
    pub fn SetTimer(h: HWND, id: usize, ms: u32, f: *const c_void) -> usize;
    pub fn KillTimer(h: HWND, id: usize) -> BOOL;
    pub fn RegisterHotKey(h: HWND, id: i32, mods: u32, vk: u32) -> BOOL;
    pub fn UnregisterHotKey(h: HWND, id: i32) -> BOOL;
    pub fn GetKeyState(vk: i32) -> i16;
    pub fn MapVirtualKeyW(code: u32, kind: u32) -> u32;
    pub fn GetKeyNameTextW(l: i32, buf: *mut u16, n: i32) -> i32;
    pub fn GetDpiForWindow(h: HWND) -> u32;
    pub fn SetProcessDpiAwarenessContext(c: isize) -> BOOL;
    pub fn AdjustWindowRectExForDpi(r: *mut RECT, style: u32, menu: BOOL, ex: u32, dpi: u32) -> BOOL;
    pub fn MonitorFromPoint(p: POINT, flags: u32) -> HMONITOR;
    pub fn GetMonitorInfoW(m: HMONITOR, i: *mut MONITORINFO) -> BOOL;
    pub fn GetDisplayConfigBufferSizes(flags: u32, paths: *mut u32, modes: *mut u32) -> i32;
    pub fn QueryDisplayConfig(
        flags: u32, paths: *mut u32, path: *mut c_void, modes: *mut u32, mode: *mut c_void, topology: *mut u32,
    ) -> i32;
    pub fn DisplayConfigGetDeviceInfo(query: *mut c_void) -> i32;
    pub fn EnumDisplayMonitors(
        dc: HDC, clip: *const RECT,
        f: unsafe extern "system" fn(HMONITOR, HDC, *mut RECT, LPARAM) -> BOOL, l: LPARAM,
    ) -> BOOL;
    pub fn EnumWindows(f: unsafe extern "system" fn(HWND, LPARAM) -> BOOL, l: LPARAM) -> BOOL;
    pub fn FindWindowW(class: *const u16, title: *const u16) -> HWND;
    pub fn IsWindowVisible(h: HWND) -> BOOL;
    pub fn IsIconic(h: HWND) -> BOOL;
    pub fn IsZoomed(h: HWND) -> BOOL;
    pub fn GetSystemMenu(h: HWND, revert: BOOL) -> HANDLE;
    pub fn EnableMenuItem(menu: HANDLE, item: u32, flags: u32) -> BOOL;
    pub fn TrackPopupMenu(menu: HANDLE, flags: u32, x: i32, y: i32, reserved: i32, h: HWND, r: *const RECT) -> BOOL;
    pub fn SystemParametersInfoW(action: u32, param: u32, value: *mut c_void, flags: u32) -> BOOL;
    pub fn UpdateLayeredWindow(
        h: HWND, screen: HDC, at: *const POINT, size: *const POINT, dc: HDC, from: *const POINT, key: u32,
        blend: *const u32, flags: u32,
    ) -> BOOL;
    pub fn GetWindowTextW(h: HWND, buf: *mut u16, n: i32) -> i32;
    pub fn SetWindowTextW(h: HWND, s: *const u16) -> BOOL;
    pub fn GetClassNameW(h: HWND, buf: *mut u16, n: i32) -> i32;
    pub fn GetForegroundWindow() -> HWND;
    pub fn SetForegroundWindow(h: HWND) -> BOOL;
    pub fn AllowSetForegroundWindow(pid: u32) -> BOOL;
    pub fn GetWindowThreadProcessId(h: HWND, pid: *mut u32) -> u32;
    pub fn GetDC(h: HWND) -> HDC;
    pub fn ReleaseDC(h: HWND, dc: HDC) -> i32;
    pub fn GetCursorInfo(c: *mut CURSORINFO) -> BOOL;
    pub fn GetIconInfo(i: HANDLE, o: *mut ICONINFO) -> BOOL;
    pub fn DrawIconEx(dc: HDC, x: i32, y: i32, i: HANDLE, w: i32, h: i32, step: u32, br: HANDLE, flags: u32) -> BOOL;
    pub fn CreateIconIndirect(i: *const ICONINFO) -> HANDLE;
    pub fn OpenClipboard(h: HWND) -> BOOL;
    pub fn CloseClipboard() -> BOOL;
    pub fn EmptyClipboard() -> BOOL;
    pub fn SetClipboardData(f: u32, h: HANDLE) -> HANDLE;
    pub fn GetClipboardData(f: u32) -> HANDLE;
    pub fn RegisterClipboardFormatW(n: *const u16) -> u32;
    pub fn RegisterWindowMessageW(n: *const u16) -> u32;
    pub fn MessageBoxW(h: HWND, text: *const u16, title: *const u16, flags: u32) -> i32;
    pub fn SetLayeredWindowAttributes(h: HWND, key: u32, alpha: u8, flags: u32) -> BOOL;
    pub fn SetWindowDisplayAffinity(h: HWND, a: u32) -> BOOL;
    pub fn GetSystemMetrics(i: i32) -> i32;
}

#[link(name = "gdi32")]
unsafe extern "system" {
    pub fn CreateCompatibleDC(dc: HDC) -> HDC;
    pub fn DeleteDC(dc: HDC) -> BOOL;
    pub fn CreateDIBSection(dc: HDC, i: *const BITMAPINFOHEADER, usage: u32, bits: *mut *mut c_void, sec: HANDLE, off: u32) -> HANDLE;
    pub fn CreateBitmap(w: i32, h: i32, planes: u32, bpp: u32, bits: *const c_void) -> HANDLE;
    pub fn SelectObject(dc: HDC, o: HANDLE) -> HANDLE;
    pub fn GetStockObject(which: i32) -> HANDLE;
    pub fn DeleteObject(o: HANDLE) -> BOOL;
    pub fn BitBlt(dc: HDC, x: i32, y: i32, w: i32, h: i32, src: HDC, sx: i32, sy: i32, rop: u32) -> BOOL;
    pub fn StretchDIBits(
        dc: HDC, x: i32, y: i32, w: i32, h: i32, sx: i32, sy: i32, sw: i32, sh: i32,
        bits: *const c_void, i: *const BITMAPINFOHEADER, usage: u32, rop: u32,
    ) -> i32;
    pub fn GdiFlush() -> BOOL;
    pub fn CreateRectRgn(left: i32, top: i32, right: i32, bottom: i32) -> HANDLE;
    pub fn GetRegionData(region: HANDLE, size: u32, out: *mut c_void) -> u32;
    pub fn CreateFontW(
        h: i32, w: i32, esc: i32, orient: i32, weight: i32, italic: u32, underline: u32, strike: u32,
        charset: u32, out: u32, clip: u32, quality: u32, pitch: u32, face: *const u16,
    ) -> HANDLE;
    pub fn GetTextFaceW(dc: HDC, n: i32, buf: *mut u16) -> i32;
    pub fn GetTextMetricsW(dc: HDC, tm: *mut c_void) -> BOOL;
    pub fn SetTextColor(dc: HDC, c: u32) -> u32;
    pub fn SetBkMode(dc: HDC, m: i32) -> i32;
    pub fn TextOutW(dc: HDC, x: i32, y: i32, s: *const u16, n: i32) -> BOOL;
    pub fn GetTextExtentPoint32W(dc: HDC, s: *const u16, n: i32, size: *mut POINT) -> BOOL;
}

#[link(name = "shell32")]
unsafe extern "system" {
    pub fn Shell_NotifyIconW(m: u32, d: *const NOTIFYICONDATAW) -> BOOL;
    pub fn ShellExecuteW(h: HWND, op: *const u16, file: *const u16, args: *const u16, dir: *const u16, show: i32) -> isize;
    pub fn SHGetKnownFolderPath(id: *const GUID, flags: u32, token: HANDLE, out: *mut *mut u16) -> HRESULT;
    pub fn SHFileOperationW(op: *mut SHFILEOPSTRUCTW) -> i32;
    pub fn SHCreateItemFromParsingName(path: *const u16, ctx: *const c_void, iid: *const GUID, out: *mut *mut c_void) -> HRESULT;
    pub fn SHOpenFolderAndSelectItems(folder: *const c_void, n: u32, items: *const c_void, flags: u32) -> HRESULT;
    pub fn ILCreateFromPathW(path: *const u16) -> *mut c_void;
    pub fn ILFree(p: *mut c_void);
}

#[link(name = "ole32")]
unsafe extern "system" {
    pub fn CoInitializeEx(r: *const c_void, mode: u32) -> HRESULT;
    pub fn CoCreateInstance(clsid: *const GUID, outer: *const c_void, ctx: u32, iid: *const GUID, out: *mut *mut c_void) -> HRESULT;
    pub fn CoTaskMemFree(p: *const c_void);
}

#[link(name = "dwmapi")]
unsafe extern "system" {
    pub fn DwmFlush() -> HRESULT;
    pub fn DwmExtendFrameIntoClientArea(h: HWND, margins: *const [i32; 4]) -> HRESULT;
    pub fn DwmSetWindowAttribute(h: HWND, a: u32, v: *const c_void, n: u32) -> HRESULT;
    pub fn DwmGetWindowAttribute(h: HWND, a: u32, v: *mut c_void, n: u32) -> HRESULT;
}

#[link(name = "shcore")]
unsafe extern "system" {
    pub fn GetDpiForMonitor(m: HMONITOR, kind: i32, x: *mut u32, y: *mut u32) -> HRESULT;
}

#[link(name = "advapi32")]
unsafe extern "system" {
    pub fn RegGetValueW(k: HANDLE, sub: *const u16, name: *const u16, flags: u32, kind: *mut u32, data: *mut c_void, n: *mut u32) -> i32;
    pub fn RegSetKeyValueW(k: HANDLE, sub: *const u16, name: *const u16, kind: u32, data: *const c_void, n: u32) -> i32;
    pub fn RegDeleteKeyValueW(k: HANDLE, sub: *const u16, name: *const u16) -> i32;
}

#[link(name = "winhttp")]
unsafe extern "system" {
    pub fn WinHttpOpen(agent: *const u16, access: u32, proxy: *const u16, bypass: *const u16, flags: u32) -> HANDLE;
    pub fn WinHttpSetTimeouts(h: HANDLE, resolve: i32, connect: i32, send: i32, receive: i32) -> BOOL;
    pub fn WinHttpSetOption(h: HANDLE, option: u32, v: *const c_void, n: u32) -> BOOL;
    pub fn WinHttpConnect(session: HANDLE, server: *const u16, port: u16, reserved: u32) -> HANDLE;
    pub fn WinHttpOpenRequest(server: HANDLE, verb: *const u16, path: *const u16, version: *const u16, referrer: *const u16, accept: *const *const u16, flags: u32) -> HANDLE;
    pub fn WinHttpSendRequest(h: HANDLE, headers: *const u16, len: u32, body: *const c_void, n: u32, total: u32, context: usize) -> BOOL;
    pub fn WinHttpReceiveResponse(h: HANDLE, reserved: *mut c_void) -> BOOL;
    pub fn WinHttpQueryHeaders(h: HANDLE, which: u32, name: *const u16, buf: *mut c_void, bytes: *mut u32, index: *mut u32) -> BOOL;
    pub fn WinHttpReadData(h: HANDLE, buf: *mut c_void, n: u32, read: *mut u32) -> BOOL;
    pub fn WinHttpCloseHandle(h: HANDLE) -> BOOL;
}

/// UTF-16 with a terminating zero.
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

pub fn from_wide(s: &[u16]) -> String {
    let n = s.iter().position(|&c| c == 0).unwrap_or(s.len());
    String::from_utf16_lossy(&s[..n])
}
