//! The hidden window that owns the tray icon and shortcuts and runs queued commands.

use std::cell::Cell;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use super::main_view::Page;
use super::{App, CONTROLLER, Command, Looks, job, post, with};
use crate::hotkey::Action;
use crate::sys;
use crate::win32::*;

pub const WM_COMMANDS: u32 = WM_APP + 1;
const WM_TRAY: u32 = WM_APP + 2;
const TIMER_SAVE: usize = 1;
const TIMER_QUIT: usize = 2;
const TIMER_UPDATE: usize = 3;
const TIMER_RESTART: usize = 4;
/// Delayed captures use this plus the action's number.
const TIMER_CAPTURE: usize = 100;
const COPYDATA_TAG: usize = 0x5050_4958;

thread_local! {
    static TASKBAR_CREATED: Cell<u32> = const { Cell::new(0) };
    static DRAINING: Cell<bool> = const { Cell::new(false) };
    static SUSPENDED: Cell<bool> = const { Cell::new(false) };
}

/// One instance per data folder: the class name carries a hash of the folder.
fn class_name(dir: &Path) -> Vec<u16> {
    let key = dir.to_string_lossy().to_lowercase();
    wide(&format!("PerfectPix.Controller.{:016x}", crate::ui::id(&key)))
}

/// Becomes the running instance for `dir`, or hands `message` to the one there already is
/// and returns false.
pub fn claim(dir: &Path, message: &str) -> bool {
    // Not to be asked anything: it started this newer version, and is about to end.
    if message == "updated" {
        const WAIT: Duration = Duration::from_secs(20);
        let start = Instant::now();
        while !is_first(dir) {
            if start.elapsed() > WAIT {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        return true;
    }
    if is_first(dir) {
        return true;
    }
    // The other one may still be starting up, or on its way out.
    for _ in 0..30 {
        match tell_running(dir, message) {
            Told::Yes => return false,
            Told::NoAnswer => {
                if message == "show" {
                    sys::alert(0, "PerfectPix is already running, but it does not answer. You can end it in Task Manager.");
                }
                return false; // two at once would overwrite each other's settings
            }
            Told::Nobody => std::thread::sleep(Duration::from_millis(100)),
        }
    }
    true
}

/// Whether no other instance uses `dir`. From then on, this one does.
fn is_first(dir: &Path) -> bool {
    const ERROR_ALREADY_EXISTS: u32 = 183;
    unsafe {
        let h = CreateMutexW(std::ptr::null(), 0, class_name(dir).as_ptr());
        if GetLastError() == ERROR_ALREADY_EXISTS {
            CloseHandle(h);
            return false;
        }
    }
    true // never closed: Windows drops it when the process ends
}

enum Told {
    Yes,
    NoAnswer,
    Nobody,
}

fn tell_running(dir: &Path, message: &str) -> Told {
    const WAIT_MS: u32 = 5000;
    unsafe {
        let h = FindWindowW(class_name(dir).as_ptr(), std::ptr::null());
        if h == 0 {
            return Told::Nobody;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(h, &mut pid);
        AllowSetForegroundWindow(pid);
        let data = COPYDATASTRUCT {
            dwData: COPYDATA_TAG,
            cbData: message.len() as u32,
            lpData: message.as_ptr().cast(),
        };
        let mut answer = 0;
        let sent = SendMessageTimeoutW(h, WM_COPYDATA, 0, &raw const data as LPARAM, 0, WAIT_MS, &mut answer);
        // It may have closed just now, which is not the same as being stuck.
        match sent {
            0 if FindWindowW(class_name(dir).as_ptr(), std::ptr::null()) != h => Told::Nobody,
            0 => Told::NoAnswer,
            _ => Told::Yes,
        }
    }
}

/// What the command line and other instances can ask for.
pub fn request(message: &str) {
    match Action::from_key(message) {
        Some(action) => ask_for(action),
        None if message == "quit" => post(Command::Quit),
        None if message == "background" => {}
        None if message == "updated" => post(Command::Updated),
        None => post(Command::ShowMain(Page::Capture)),
    }
}

/// Starts an action, from a shortcut or another instance. While a file dialog is open it
/// could only start after that, when nobody expects it any more, so it is dropped.
fn ask_for(action: Action) {
    if !DRAINING.get() {
        post(Command::Act { action, from_ui: false });
    } else if matches!(action, Action::Record | Action::Scroll) {
        job::stop();
    }
}

/// Creates the controller and runs until the app quits.
pub fn run(dir: &Path) {
    unsafe {
        let class = class_name(dir);
        let instance = GetModuleHandleW(std::ptr::null());
        let c = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: proc,
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: 0,
            hCursor: 0,
            hbrBackground: 0,
            lpszMenuName: std::ptr::null(),
            lpszClassName: class.as_ptr(),
            hIconSm: 0,
        };
        RegisterClassExW(&c);
        TASKBAR_CREATED.set(RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()));
        // An ordinary hidden window: message-only windows miss system broadcasts.
        let h = CreateWindowExW(
            0, class.as_ptr(), class.as_ptr(), WS_POPUP, 0, 0, 0, 0, 0, 0, instance, std::ptr::null(),
        );
        if h == 0 {
            return sys::alert(0, "PerfectPix could not start.");
        }
        CONTROLLER.store(h, Ordering::Release);
        tray(NIM_ADD);
        register_hotkeys();
        post(Command::ReportRefused);
        look_for_update(Duration::from_secs(60)); // not while Windows is still starting

        let mut m: MSG = std::mem::zeroed();
        while GetMessageW(&mut m, 0, 0, 0) > 0 {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        tray(NIM_DELETE);
        super::save_settings();
    }
}

pub fn quit() {
    unsafe { PostQuitMessage(0) };
}

fn hwnd() -> HWND {
    CONTROLLER.load(Ordering::Acquire)
}

fn tray(what: u32) {
    unsafe {
        let mut d: NOTIFYICONDATAW = std::mem::zeroed();
        d.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        d.hWnd = hwnd();
        d.uID = 1;
        d.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        d.uCallbackMessage = WM_TRAY;
        if what != NIM_DELETE {
            d.hIcon = sys::app_icon(GetSystemMetrics(SM_CXSMICON));
        }
        for (o, c) in d.szTip.iter_mut().zip(wide("PerfectPix")) {
            *o = c;
        }
        Shell_NotifyIconW(what, &d);
    }
}

pub fn capture_after(action: Action, ms: u32) {
    unsafe { SetTimer(hwnd(), TIMER_CAPTURE + action as usize, ms, std::ptr::null()) };
}

/// Saves soon, once changes stop coming, and applies what is different now.
pub fn apply_settings() {
    unsafe { SetTimer(hwnd(), TIMER_SAVE, 500, std::ptr::null()) };
    let (new_keys, new_theme) = with(|a| {
        let theme = a.settings.theme;
        (a.used_keys != Some(a.settings.hotkeys), a.used_theme.replace(theme) != Some(theme))
    });
    if new_keys {
        register_hotkeys();
    }
    if new_theme {
        super::dress_all();
    }
}

/// How often to look for a new version.
const UPDATES: Duration = Duration::from_secs(4 * 60 * 60);

/// Looks for a new version after this time, and every few hours from then on.
pub fn look_for_update(after: Duration) {
    unsafe { SetTimer(hwnd(), TIMER_UPDATE, after.as_millis() as u32, std::ptr::null()) };
}

/// Tries again shortly to start the new version.
pub fn restart_later() {
    unsafe { SetTimer(hwnd(), TIMER_RESTART, 15_000, std::ptr::null()) };
}

/// Looks again shortly whether it is possible to quit by then.
pub fn quit_later() {
    unsafe { SetTimer(hwnd(), TIMER_QUIT, 100, std::ptr::null()) };
}

pub fn suspend_hotkeys(on: bool) {
    SUSPENDED.set(on);
    register_hotkeys();
}

pub fn register_hotkeys() {
    let keys = with(|a| *a.used_keys.insert(a.settings.hotkeys));
    let mut refused = [false; Action::ALL.len()];
    for (i, key) in keys.iter().enumerate() {
        unsafe {
            UnregisterHotKey(hwnd(), i as i32 + 1);
            if let Some(k) = key.filter(|_| !SUSPENDED.get()) {
                refused[i] = RegisterHotKey(hwnd(), i as i32 + 1, k.flags(), k.vk as u32) == 0;
            }
        }
    }
    if !SUSPENDED.get() {
        with(|a: &mut App| a.refused = refused);
    }
}

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // A panic must not reach Windows, which would end the program.
    sys::guarded(|| unsafe { handle(h, m, w, l) }).unwrap_or(0)
}

unsafe fn handle(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_COMMANDS => {
            // Commands that open dialogs pump messages; those must not start another one.
            if !DRAINING.replace(true) {
                while let Some(c) = super::next_command() {
                    sys::guarded(|| super::run(c));
                }
                sys::guarded(super::rest);
                DRAINING.set(false);
            }
        }
        WM_HOTKEY => {
            if let Some(&action) = Action::ALL.get(w.wrapping_sub(1)) {
                ask_for(action);
            }
        }
        WM_TRAY => match l as u32 {
            WM_LBUTTONUP => post(Command::ShowMain(Page::Capture)),
            WM_RBUTTONUP => post(Command::ShowTrayMenu),
            _ => {}
        },
        WM_TIMER => {
            unsafe { KillTimer(h, w) };
            if w == TIMER_SAVE {
                super::save_settings();
            } else if w == TIMER_QUIT && DRAINING.get() {
                quit_later();
            } else if w == TIMER_QUIT {
                super::quit_when_done();
            } else if w == TIMER_UPDATE {
                look_for_update(UPDATES);
                post(Command::LookForUpdate { asked: false });
            } else if w == TIMER_RESTART {
                post(Command::RestartIfIdle);
            } else if let Some(&action) = Action::ALL.get(w.wrapping_sub(TIMER_CAPTURE)) {
                post(Command::CaptureNow(action));
            }
        }
        WM_COPYDATA => {
            // Windows makes sure that these pointers are good when another program sends them.
            let Some(d) = (unsafe { (l as *const COPYDATASTRUCT).as_ref() }) else { return 0 };
            if d.dwData == COPYDATA_TAG && d.cbData < 64 && !d.lpData.is_null() {
                let bytes = unsafe { std::slice::from_raw_parts(d.lpData as *const u8, d.cbData as usize) };
                request(std::str::from_utf8(bytes).unwrap_or_default());
            }
            return 1;
        }
        WM_SETTINGCHANGE => {
            let looks = Looks::now();
            let changed = with(|a| std::mem::replace(&mut a.looks, looks) != looks);
            if changed {
                super::dress_all();
            }
        }
        WM_ENDSESSION if w != 0 => super::session_ends(),
        _ if m == TASKBAR_CREATED.get() && m != 0 => tray(NIM_ADD), // Explorer restarted
        _ => return unsafe { DefWindowProcW(h, m, w, l) },
    }
    0
}
