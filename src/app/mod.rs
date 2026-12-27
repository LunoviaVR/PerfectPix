//! The application: state, the command queue, and what happens to a capture.
//!
//! Views never act directly. They post a `Command`, which the controller window runs once
//! the view has finished drawing, so no two parts of the app ever run at the same time.

pub mod controller;
pub mod editor;
pub mod effects;
pub mod job;
pub mod main_view;
pub mod marks;
pub mod overlay;
pub mod pin;
pub mod popup;
pub mod record;
pub mod scrolling;
#[cfg(test)]
mod attack;
#[cfg(test)]
mod readme;
#[cfg(test)]
mod screens;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicIsize, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::capture::{self, Source};
use crate::codec::{self, Format, png};
use crate::gfx::{Bitmap, Color, Rect};
use crate::history::{Entry, History, THUMB_H, THUMB_W};
use crate::hotkey::{Action, Hotkey};
use crate::naming;
use crate::ocr;
use crate::qr;
use crate::settings::{Settings, ThemeChoice, Video};
use crate::sys;
use crate::ui::{Host, Theme, theme};
use crate::update::{self, Found, Version};
use crate::win32::*;
use crate::window::{self, Options};
use editor::Editor;
use main_view::{MainView, Page};
use overlay::{Mode, Overlay};
use popup::{Countdown, Menu, Toast};
use record::Recorded;
use scrolling::Scrolled;

#[derive(Clone)]
pub enum Command {
    /// Take a capture. `from_ui` hides our own window first and brings it back after.
    Act { action: Action, from_ui: bool },
    CaptureNow(Action),
    RegionPicked { image: Arc<Bitmap>, rect: Rect, hwnd: Option<HWND> },
    ColorPicked(Color),
    OverlayCancelled,
    /// A background thread finished encoding and writing.
    Encoded(Box<Encoded>),
    Recorded(Box<Recorded>),
    Scrolled(Box<Scrolled>),
    /// The ruler's result, to copy.
    Measured(String),
    /// The text or QR code found in a picture, to copy.
    ReadDone(Reading, Result<String, String>),
    /// Save a picture made here in the screenshots folder.
    Keep(Arc<Bitmap>),
    OpenLink(String),
    CopyImage(Arc<Bitmap>),
    /// Write an edited image to exactly this path.
    WriteImage { image: Arc<Bitmap>, path: PathBuf, editor: HWND },
    SaveAs { image: Arc<Bitmap>, suggested: PathBuf, editor: HWND },
    Pin { image: Arc<Bitmap>, at: Option<(i32, i32)> },
    Edit { image: Arc<Bitmap>, path: Option<PathBuf> },
    OpenFile(PathBuf, OpenAs),
    /// A background thread finished reading a file.
    Opened(PathBuf, OpenAs, Result<Arc<Bitmap>, String>),
    /// Play a recording in whatever Windows uses for it.
    Launch(PathBuf),
    ChooseImage,
    CopyText(String),
    CopyFile(PathBuf),
    Reveal(PathBuf),
    OpenFolder,
    ChooseFolder,
    Delete(u64),
    Forget(u64),
    ShowMain(Page),
    ShowTrayMenu,
    ShowMenu(Vec<popup::Item>),
    /// The page of the Windows settings about the Print Screen key.
    OpenKeyboardSettings,
    SettingsChanged,
    /// Draw the main window again.
    Refresh,
    /// Say so if Windows did not give us every shortcut.
    ReportRefused,
    /// Stop reacting to shortcuts while one is being recorded.
    SuspendHotkeys(bool),
    SetAutostart(bool),
    /// Look for a new version, and say how it went if somebody `asked`.
    LookForUpdate { asked: bool },
    /// A new version is being downloaded.
    UpdateLoading(Version),
    UpdateDone { asked: bool, result: Result<Found, String> },
    /// Start the new version if nobody would notice.
    RestartIfIdle,
    RestartNow,
    /// This is the new version, started by the one before.
    Updated,
    CloseWindow(HWND),
    Quit,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum OpenAs {
    Editor,
    Pin,
    Clipboard,
    Reading(Reading),
}

/// What to look for in a picture.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Reading {
    Text,
    Code,
}

/// What a finished background job was for.
#[derive(Clone)]
pub enum Purpose {
    Capture { source_rect: Rect },
    Copy,
    /// Saving from an editor window.
    Edited { editor: HWND },
}

#[derive(Clone)]
pub struct Encoded {
    image: Arc<Bitmap>,
    png: Option<Vec<u8>>,
    saved: Option<Result<PathBuf, String>>,
    thumb: Bitmap,
    time: sys::Time,
    purpose: Purpose,
}

static QUEUE: Mutex<VecDeque<Command>> = Mutex::new(VecDeque::new());
static CONTROLLER: AtomicIsize = AtomicIsize::new(0);

/// How many threads have something in hand that quitting would lose.
static UNFINISHED: AtomicUsize = AtomicUsize::new(0);

/// More pictures than this are not encoded at the same time, as each takes a lot of memory.
const MOST_UNFINISHED: usize = 6;

struct Unfinished;

impl Unfinished {
    fn new() -> Unfinished {
        UNFINISHED.fetch_add(1, Ordering::AcqRel);
        Unfinished
    }

    fn count() -> usize {
        UNFINISHED.load(Ordering::Acquire)
    }

    /// Waits a moment for others to finish when there are many. Returns whether that helped.
    fn room() -> bool {
        let start = Instant::now();
        while Unfinished::count() >= MOST_UNFINISHED {
            if start.elapsed() > Duration::from_secs(2) {
                return false;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        true
    }
}

impl Drop for Unfinished {
    fn drop(&mut self) {
        UNFINISHED.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Queues a command. Safe from any thread.
pub fn post(c: Command) {
    QUEUE.lock().unwrap_or_else(|e| e.into_inner()).push_back(c);
    let h = CONTROLLER.load(Ordering::Acquire);
    if h != 0 {
        unsafe { PostMessageW(h, controller::WM_COMMANDS, 0, 0) };
    }
}

fn next_command() -> Option<Command> {
    QUEUE.lock().unwrap_or_else(|e| e.into_inner()).pop_front()
}

#[derive(Default)]
struct App {
    settings: Settings,
    history: History,
    dir: PathBuf,
    looks: Looks,
    autostart: bool,
    /// Shortcuts Windows refused because another program has them.
    refused: [bool; Action::ALL.len()],
    main: HWND,
    overlay: HWND,
    toast: HWND,
    countdown: HWND,
    menu: HWND,
    /// Bring the main window back once the capture in progress is over.
    restore_main: bool,
    /// The window that was in front when the overlay opened.
    behind: Source,
    /// What the overlay was opened for.
    picking: Option<Action>,
    job: Option<job::Running>,
    /// Since when we have been waiting to quit, until everything is saved.
    quitting: Option<Instant>,
    /// How many files are being read to be opened.
    opening: usize,
    /// The shortcuts and theme that are in effect.
    used_keys: Option<[Option<Hotkey>; Action::ALL.len()]>,
    used_theme: Option<ThemeChoice>,
    update: Update,
    /// The newer version that could not be installed, once that was said.
    told: Option<Version>,
    /// Start the new version after quitting.
    restart: bool,
}

/// How far looking for a new version got.
#[derive(Clone, Default, PartialEq)]
pub enum Update {
    #[default]
    Unknown,
    Checking,
    Loading(Version),
    Current,
    /// It is in place, and runs from the next start on.
    Ready(Version),
    Failed(String),
}

/// What the person asked of every program, in the Windows settings.
#[derive(Clone, Copy, Default, PartialEq)]
struct Looks {
    light: bool,
    clear: bool,
    motion: bool,
}

impl Looks {
    fn now() -> Looks {
        Looks { light: sys::system_prefers_light(), clear: sys::transparency_on(), motion: sys::animations_on() }
    }
}

thread_local! {
    static APP: RefCell<App> = RefCell::default();
}

// Short borrows only: nothing inside these closures may call back into Windows in a way
// that dispatches messages.
fn with<R>(f: impl FnOnce(&mut App) -> R) -> R {
    APP.with_borrow_mut(f)
}

pub fn settings() -> Settings {
    with(|a| a.settings.clone())
}

/// Changes settings. Saving and applying them follows shortly after.
pub fn change(f: impl FnOnce(&mut Settings)) {
    with(|a| f(&mut a.settings));
    post(Command::SettingsChanged);
}

pub fn refused(a: Action) -> bool {
    with(|app| app.refused[a as usize])
}

pub fn autostart() -> bool {
    with(|a| a.autostart)
}

pub fn update() -> Update {
    with(|a| a.update.clone())
}

pub fn history_len() -> usize {
    with(|a| a.history.entries.len())
}

pub fn history_range(r: std::ops::Range<usize>) -> Vec<Entry> {
    with(|a| {
        let n = a.history.entries.len();
        a.history.entries[r.start.min(n)..r.end.min(n)].to_vec()
    })
}

pub fn thumb(id: u64) -> Option<std::rc::Rc<Bitmap>> {
    with(|a| a.history.thumb(id))
}

/// Whether `thumb` can answer without reading a file.
pub fn has_thumb(id: u64) -> bool {
    with(|a| a.history.has_thumb(id))
}

/// The last file looked for, and whether it was missing.
static LOOKED_FOR: Mutex<Option<(u64, Instant, bool)>> = Mutex::new(None);

/// Whether the file of a history entry is gone. Another thread finds out, because a drive that
/// is asleep or not connected can take many seconds to answer. Until then it counts as there.
pub fn is_missing(e: &Entry) -> bool {
    static LOOKING: AtomicUsize = AtomicUsize::new(0);
    const MOST_AT_ONCE: usize = 4;
    let last = *LOOKED_FOR.lock().unwrap_or_else(|e| e.into_inner());
    let known = last.filter(|l| l.0 == e.id);
    if known.is_none_or(|l| l.1.elapsed() > Duration::from_secs(2)) && LOOKING.load(Ordering::Acquire) < MOST_AT_ONCE {
        let was = known.is_some_and(|l| l.2);
        *LOOKED_FOR.lock().unwrap_or_else(|e| e.into_inner()) = Some((e.id, Instant::now(), was));
        LOOKING.fetch_add(1, Ordering::AcqRel);
        let (id, path) = (e.id, e.path.clone());
        job::background(move || {
            let missing = path.try_exists().is_ok_and(|there| !there);
            LOOKING.fetch_sub(1, Ordering::AcqRel);
            let mut last = LOOKED_FOR.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(l) = last.as_mut().filter(|l| l.0 == id && l.2 != missing) {
                l.2 = missing;
                post(Command::Refresh);
            }
        });
        return was;
    }
    known.is_some_and(|l| l.2)
}

pub fn current_theme() -> Theme {
    let t = with(|a| match a.settings.theme {
        ThemeChoice::Dark => theme::DARK,
        ThemeChoice::Light => theme::LIGHT,
        ThemeChoice::System if a.looks.light => theme::LIGHT,
        ThemeChoice::System => theme::DARK,
    });
    with(|a| {
        let t = if a.looks.clear { t } else { t.solid() };
        Theme { motion: a.looks.motion, ..t }
    })
}

fn settings_file(dir: &Path) -> PathBuf {
    dir.join("settings.txt")
}

pub fn init(dir: PathBuf) {
    if let Ok(exe) = std::env::current_exe() {
        job::background(move || update::clean_up(&exe));
    }
    let settings = Settings::load(&settings_file(&dir));
    let history = History::load(&dir);
    with(|a| {
        *a = App {
            settings,
            history,
            dir,
            looks: Looks::now(),
            autostart: sys::starts_with_windows(),
            ..App::default()
        }
    });
}

pub fn save_settings() {
    let (s, dir) = with(|a| (a.settings.clone(), a.dir.clone()));
    if let Err(e) = s.save(&settings_file(&dir)) {
        show_toast(Toast::error("Settings were not saved", &e.to_string()));
    }
}

fn owner() -> HWND {
    CONTROLLER.load(Ordering::Acquire)
}

fn redraw(h: HWND) {
    if window::is_open(h) {
        unsafe { PostMessageW(h, WM_TIMER, 0, 0) };
    }
}

/// Keeps little in memory while there is only the icon in the notification area.
fn rest() {
    with(|a| {
        if !window::is_open(a.main) {
            a.history.rest();
        }
    });
}

fn refresh_main() {
    redraw(with(|a| a.main));
}

fn run(c: Command) {
    match c {
        Command::Act { action, from_ui } => act(action, from_ui),
        Command::CaptureNow(action) => capture_now(action),
        Command::RegionPicked { image, rect, hwnd } => {
            let source = match hwnd {
                Some(h) => capture::describe(h),
                None => with(|a| std::mem::take(&mut a.behind)),
            };
            picked(image, rect, source);
        }
        Command::ColorPicked(c) => {
            restore_main();
            if sys::copy_text(owner(), &c.hex()) {
                show_toast(Toast::color(c));
            } else {
                show_toast(clipboard_busy());
            }
        }
        Command::OverlayCancelled => restore_main(),
        Command::Encoded(e) => encoded(*e),
        Command::Recorded(r) => recorded(*r),
        Command::Scrolled(s) => scrolled(*s),
        Command::Measured(s) => {
            restore_main();
            let toast = Toast::plain(&format!("{s} copied"), "");
            show_toast(if sys::copy_text(owner(), &s) { toast } else { clipboard_busy() });
        }
        Command::ReadDone(what, result) => read_done(what, result),
        Command::Keep(image) => {
            let time = sys::now();
            let path = naming::target(&settings(), &named(&image, time, &Source::default()));
            encode(image, Some((path, true)), Format::Png, 0, time, Purpose::Capture { source_rect: Rect::default() });
        }
        Command::OpenLink(url) if popup::is_link(&url) => sys::open_path(url.as_ref()),
        Command::OpenLink(_) => {}
        Command::CopyImage(image) => encode(image, None, Format::Png, 0, sys::now(), Purpose::Copy),
        Command::WriteImage { image, path, editor } => write_image(image, path, editor),
        Command::SaveAs { image, suggested, editor } => {
            match sys::pick_save(editor, &suggested) {
                Some(path) => write_image(image, path, editor),
                None => editor::saved(editor, None),
            }
        }
        Command::Pin { image, at } => pin::open(image, at),
        Command::Edit { image, path } => open_editor(image, path),
        Command::OpenFile(path, how) => open_file(path, how),
        Command::Opened(path, how, image) => opened(path, how, image),
        Command::Launch(path) => play(&path),
        Command::ChooseImage => {
            let (main, folder) = with(|a| (a.main, a.settings.folder.clone()));
            if let Some(p) = sys::pick_image(main, &folder) {
                open_file(p, OpenAs::Editor);
            }
        }
        Command::CopyText(s) => {
            if !sys::copy_text(owner(), &s) {
                show_toast(clipboard_busy());
            }
        }
        Command::CopyFile(p) => {
            if !sys::copy_file(owner(), &p) {
                show_toast(clipboard_busy());
            }
        }
        Command::Reveal(p) => sys::reveal(&p),
        Command::OpenFolder => {
            let dir = settings().folder;
            match std::fs::create_dir_all(&dir) {
                // The separator at the end keeps Windows from finding a program of that name.
                Ok(()) => sys::open_path(&dir.join("")),
                Err(e) => show_toast(Toast::error("The screenshots folder is not available", &e.to_string())),
            }
        }
        Command::ChooseFolder => {
            let (main, folder) = with(|a| (a.main, a.settings.folder.clone()));
            if let Some(p) = sys::pick_folder(main, &folder) {
                change(|s| s.folder = p);
            }
        }
        Command::Delete(id) => delete(id),
        Command::Forget(id) => {
            with(|a| a.history.remove(id));
            refresh_main();
        }
        Command::ShowMain(page) => show_main(page),
        Command::ShowTrayMenu => show_menu(popup::tray_items()),
        Command::ShowMenu(items) => show_menu(items),
        Command::OpenKeyboardSettings => sys::open_path("ms-settings:easeofaccess-keyboard".as_ref()),
        Command::SettingsChanged => {
            controller::apply_settings();
            refresh_main();
        }
        Command::Refresh => refresh_main(),
        Command::ReportRefused => report_refused(),
        Command::SuspendHotkeys(on) => controller::suspend_hotkeys(on),
        Command::SetAutostart(on) => {
            if !sys::set_starts_with_windows(on) {
                show_toast(Toast::error("Windows did not accept the change", "Starting with Windows was not updated."));
            }
            let now = sys::starts_with_windows();
            with(|a| a.autostart = now);
            refresh_main();
        }
        Command::LookForUpdate { asked } => look_for_update(asked),
        Command::UpdateLoading(v) => {
            with(|a| a.update = Update::Loading(v));
            refresh_main();
        }
        Command::UpdateDone { asked, result } => update_done(asked, result),
        Command::RestartIfIdle => restart_if_idle(),
        Command::RestartNow => restart_now(),
        Command::Updated => {
            if settings().notify {
                show_toast(Toast::updated(Version::current()));
            }
        }
        Command::CloseWindow(h) => {
            if window::is_open(h) {
                unsafe { DestroyWindow(h) };
            }
        }
        Command::Quit => {
            with(|a| a.quitting = a.quitting.or(Some(Instant::now())));
            job::stop();
            controller::quit_later();
        }
    }
}

/// Quits, unless something still has to be saved, such as the capture taken just before.
fn quit_when_done() {
    let Some(since) = with(|a| a.quitting) else { return };
    let stuck = since.elapsed() > Duration::from_secs(60); // on a network drive that is gone
    if job::active().is_none() && (Unfinished::count() == 0 || stuck) {
        controller::quit();
    } else {
        controller::quit_later();
    }
}

// ---- Updates ----

fn look_for_update(asked: bool) {
    let wanted = asked || settings().auto_update;
    let busy = with(|a| matches!(a.update, Update::Checking | Update::Loading(_) | Update::Ready(_)));
    let Ok(exe) = std::env::current_exe() else { return };
    if !wanted || busy {
        return;
    }
    with(|a| a.update = Update::Checking);
    refresh_main();
    job::background(move || {
        let found = sys::guarded(|| update::run(&exe, |v| post(Command::UpdateLoading(v)), Unfinished::new));
        post(Command::UpdateDone { asked, result: found.unwrap_or_else(|| Err(STOPPED.into())) });
    });
}

fn update_done(asked: bool, result: Result<Found, String>) {
    let update = match &result {
        Ok(Found::Current) => Update::Current,
        Ok(Found::Installed(v)) => Update::Ready(*v),
        Ok(Found::Stuck(_, e)) | Err(e) => Update::Failed(e.clone()),
    };
    with(|a| a.update = update);
    refresh_main();
    let say = asked || settings().notify;
    match result {
        Ok(Found::Current) => {}
        Ok(Found::Installed(v)) => {
            if is_idle() {
                restart_now();
            } else {
                controller::restart_later();
                if say {
                    show_toast(Toast::update_ready(v));
                }
            }
        }
        // Once is enough, unless somebody asks.
        Ok(Found::Stuck(v, e)) => {
            if with(|a| a.told.replace(v)) != Some(v) && say || asked {
                show_toast(Toast::update_stuck(v, &e));
            }
        }
        // The settings show it to whoever asked. The network may be back soon.
        Err(_) => controller::look_for_update(Duration::from_secs(30 * 60)),
    }
}

/// Whether there is nothing but the icon in the notification area.
fn is_idle() -> bool {
    let free = with(|a| a.quitting.is_none() && a.opening == 0 && !a.restore_main);
    free && window::all().is_empty() && job::active().is_none() && Unfinished::count() == 0
}

fn restart_if_idle() {
    if is_idle() {
        restart_now();
    } else {
        controller::restart_later();
    }
}

fn restart_now() {
    // Pictures in an editor or pinned to the screen would be gone, and so would a recording.
    let (main, toast) = with(|a| (a.main, a.toast));
    let others = window::all().into_iter().any(|h| h != main && h != toast);
    if others || job::active().is_some() {
        controller::restart_later();
        return show_toast(Toast::plain("Something is still open", "PerfectPix restarts by itself once it is closed."));
    }
    with(|a| a.restart = true);
    post(Command::Quit);
}

/// The last thing this program does: start the one that took its place, which waits for this
/// one to end.
pub fn restart_if_wanted(dir: &Path) {
    if with(|a| a.restart) {
        let started = std::env::current_exe().and_then(|exe| update::start_new(&exe, dir));
        if let Err(e) = started {
            sys::alert(0, &format!("PerfectPix was updated, but could not be started again.\n\n{e}"));
        }
    }
}

/// Windows is shutting down or signing out, and ends the program right after this.
fn session_ends() {
    job::stop();
    let start = Instant::now();
    while Unfinished::count() > 0 && start.elapsed() < Duration::from_secs(4) {
        std::thread::sleep(Duration::from_millis(10));
    }
    while let Some(c) = next_command() {
        with(|a| match c {
            Command::Encoded(e) if matches!(e.purpose, Purpose::Capture { .. }) => {
                if let Some(Ok(p)) = e.saved {
                    a.history.add(e.time, (e.image.w, e.image.h), p, e.thumb);
                }
            }
            Command::Recorded(r) => {
                if let Some(Ok(p)) = r.saved {
                    a.history.add(r.time, r.size, p, r.thumb);
                }
            }
            _ => {}
        });
    }
    save_settings();
}

fn show_menu(items: Vec<popup::Item>) {
    let h = Menu::open(items);
    with(|a| a.menu = h);
}

fn report_refused() {
    let taken: Vec<String> = with(|a| {
        let keys = a.settings.hotkeys.iter().zip(a.refused);
        keys.filter(|k| k.1).filter_map(|k| k.0.map(|h| h.label())).collect()
    });
    if !taken.is_empty() {
        show_toast(Toast::shortcuts_taken(&taken));
    }
}

fn clipboard_busy() -> Toast {
    Toast::error("Nothing was copied", "Another program is using the clipboard. Try again.")
}

/// Why something failed that should not have.
const STOPPED: &str = "It stopped unexpectedly.";

// ---- Capturing ----

/// Time for a window we just hid to finish fading out.
const HIDE_MS: u32 = 220;

fn act(action: Action, from_ui: bool) {
    let busy = with(|a| window::is_open(a.overlay) || window::is_open(a.countdown) || a.quitting.is_some());
    if busy {
        return;
    }
    if matches!(action, Action::Record | Action::Scroll) && job::active().is_some() {
        return job::stop(); // the same shortcut starts and stops
    }
    let main = with(|a| a.main);
    if from_ui && window::is_open(main) && unsafe { IsWindowVisible(main) } != 0 {
        unsafe { ShowWindow(main, SW_HIDE) };
        with(|a| a.restore_main = true);
    }
    let delay = settings().delay_seconds;
    if delay > 0 && action != Action::PickColor {
        let h = Countdown::new(action, delay).open();
        with(|a| a.countdown = h);
    } else if from_ui {
        controller::capture_after(action, HIDE_MS);
    } else {
        capture_now(action);
    }
}

fn restore_main() {
    let main = with(|a| std::mem::take(&mut a.restore_main).then_some(a.main));
    if let Some(h) = main.filter(|&h| window::is_open(h)) {
        window::show_front(h);
    }
}

fn capture_now(action: Action) {
    if with(|a| window::is_open(a.overlay)) {
        return;
    }
    if !Unfinished::room() {
        restore_main();
        return show_toast(Toast::error("Nothing was captured", "Earlier screenshots are still being saved."));
    }
    let s = settings();
    let screen = capture::virtual_screen();
    let front = capture::foreground_window();
    let source = front.as_ref().map(|w| capture::describe(w.hwnd)).unwrap_or_default();
    let (x, y) = capture::cursor_pos();
    let monitor = capture::monitor_at(x, y).rect;
    let area = match action {
        Action::ActiveWindow => front.map_or(monitor, |w| w.rect),
        Action::ActiveMonitor => monitor,
        Action::AllMonitors => screen,
        Action::LastRegion => match s.last_region.map(|r| r.intersect(&screen)) {
            Some(r) if !r.is_empty() => r,
            _ => return open_overlay(Action::Region, s, screen, source),
        },
        _ => return open_overlay(action, s, screen, source), // these start by choosing an area
    };
    let area = area.intersect(&screen);
    match capture::grab(area, s.include_cursor) {
        Some(b) => finish_capture(Arc::new(b), area, source),
        None => capture_failed(),
    }
}

fn capture_failed() {
    restore_main();
    show_toast(Toast::error("The screen could not be captured", "Windows refused, which can happen on the lock screen."));
}

fn open_overlay(action: Action, s: Settings, screen: Rect, behind: Source) {
    let mode = match action {
        Action::PickColor => Mode::Color,
        Action::Ruler => Mode::Ruler,
        _ => Mode::Region,
    };
    let Some(shot) = capture::grab(screen, s.include_cursor && action == Action::Region) else {
        return capture_failed();
    };
    let toast = with(|a| a.toast);
    let mut windows = capture::open_windows();
    windows.retain(|w| w.hwnd != toast);
    let mut o = Overlay::new(
        mode, Arc::new(shot), (screen.x, screen.y), windows, capture::monitors(), s.magnifier,
        capture::cursor_pos(),
    );
    match action {
        Action::Record => o.hint = "Drag over what to record, or click a window.  Esc cancels.",
        Action::Scroll => o.hint = "Drag over the part that scrolls, or click a window.  Esc cancels.",
        Action::ReadText => o.hint = "Drag over the text to copy, or click a window.  Esc cancels.",
        Action::ReadCode => o.hint = "Drag over the QR code, or click a window.  Esc cancels.",
        _ => {}
    }
    let options = Options {
        title: "PerfectPix selection",
        style: WS_POPUP,
        ex_style: WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
        pos: Some((screen.x, screen.y)),
        size: (screen.w, screen.h),
        exact: true,
        ..Options::default()
    };
    let Some(h) = window::open(options, |w| {
        w.set_cursor(IDC_CROSS);
        Box::new(o)
    }) else {
        return capture_failed();
    };
    with(|a| (a.overlay, a.behind, a.picking) = (h, behind, Some(action)));
    window::show_front(h);
}

/// The overlay closed with a selection.
fn picked(image: Arc<Bitmap>, rect: Rect, source: Source) {
    match with(|a| a.picking.take()) {
        Some(Action::Record) => record::start(rect, &source),
        Some(Action::Scroll) => scrolling::start(rect, source),
        Some(Action::ReadText) => read(image, Reading::Text),
        Some(Action::ReadCode) => read(image, Reading::Code),
        _ => {
            change(|s| s.last_region = Some(rect));
            finish_capture(image, rect, source);
        }
    }
}

fn read(image: Arc<Bitmap>, what: Reading) {
    job::background(move || {
        let result = sys::guarded(|| match what {
            Reading::Text => ocr::read(&image),
            Reading::Code => Ok(qr::read::read(&image).join("\r\n")),
        });
        post(Command::ReadDone(what, result.unwrap_or_else(|| Err(STOPPED.into()))));
    });
}

fn read_done(what: Reading, result: Result<String, String>) {
    restore_main();
    let toast = match result {
        Err(e) => Toast::error("The text could not be read", &e),
        Ok(s) if s.is_empty() => Toast::nothing_read(what),
        Ok(s) if sys::copy_text(owner(), &s) => Toast::read(what, &s),
        Ok(_) => clipboard_busy(),
    };
    show_toast(toast);
}

/// Puts things back after a job.
fn job_ended() {
    job::finished();
    restore_main();
}

fn recorded(r: Recorded) {
    if let Some(Ok(path)) = &r.saved {
        with(|a| a.history.add(r.time, r.size, path.clone(), r.thumb.clone()));
    }
    let s = settings();
    let copied = match &r.saved {
        Some(Ok(path)) if s.after_copy => Some(sys::copy_file(owner(), path)),
        _ => None,
    };
    job_ended();
    let failed = matches!(r.saved, Some(Err(_))) || copied == Some(false);
    if let Some(saved) = r.saved.filter(|_| failed || s.notify) {
        show_toast(Toast::recording(r.thumb, saved, copied));
    }
    refresh_main();
}

fn scrolled(s: Scrolled) {
    job::finished();
    let Some(image) = s.image else {
        restore_main();
        if !s.cancelled {
            show_toast(Toast::error("The page was not captured", "The screen could not be read while it scrolled."));
        }
        return;
    };
    if s.cut_short {
        show_toast(Toast::error("The end may be missing", "The page changed while scrolling, so the capture stops there."));
    }
    // Bringing the main window back is left to the end of the capture, as usual.
    finish_capture(image, s.rect, s.source);
}

/// What file names can be made of. Moves the counter on.
fn named<'a>(image: &Bitmap, time: sys::Time, source: &'a Source) -> naming::Context<'a> {
    let counter = with(|a| a.settings.count());
    post(Command::SettingsChanged);
    naming::Context { time, size: (image.w, image.h), source, counter }
}

fn finish_capture(image: Arc<Bitmap>, rect: Rect, source: Source) {
    let time = sys::now();
    let context = named(&image, time, &source);
    let s = settings();
    if s.after_pin {
        pin::open(image.clone(), Some((rect.x, rect.y)));
    }
    let target = s.after_save.then(|| (naming::target(&s, &context), true));
    encode(image, target, s.format, s.jpeg_quality, time, Purpose::Capture { source_rect: rect });
}

/// Encodes and writes on another thread, then reports back as `Command::Encoded`.
/// `target` is a path and whether to pick a free name next to it instead of replacing it.
fn encode(
    image: Arc<Bitmap>,
    target: Option<(PathBuf, bool)>,
    format: Format,
    quality: u8,
    time: sys::Time,
    purpose: Purpose,
) {
    let copy = match purpose {
        Purpose::Capture { .. } => settings().after_copy,
        Purpose::Copy => true,
        Purpose::Edited { .. } => false,
    };
    // A key held down in a window asks for this again and again.
    if matches!(purpose, Purpose::Copy) && Unfinished::count() >= MOST_UNFINISHED {
        return;
    }
    let in_hand = Unfinished::new();
    job::background(move || {
        let _in_hand = in_hand;
        let to_file = target.is_some();
        let work = || {
            let for_file = target.as_ref().map(|_| format.encode(&image, quality));
            let png = copy.then(|| match &for_file {
                Some(Ok(data)) if format == Format::Png => data.clone(),
                _ => png::encode(&image),
            });
            let saved = target.zip(for_file).map(|((path, fresh), data)| {
                let data = data?;
                let r = if fresh {
                    naming::write_new(&path, &data)
                } else {
                    sys::replace_file(&path, &data).map(|()| path)
                };
                r.map_err(|e| e.to_string())
            });
            (png, saved, image.thumbnail(THUMB_W, THUMB_H))
        };
        let failed = || (None, to_file.then(|| Err(STOPPED.into())), Bitmap::default());
        let (png, saved, thumb) = sys::guarded(work).unwrap_or_else(failed);
        post(Command::Encoded(Box::new(Encoded { image, png, saved, thumb, time, purpose })));
    });
}

fn encoded(e: Encoded) {
    let copied = e.png.as_ref().map(|png| sys::copy_image(owner(), &e.image, png));
    let size = (e.image.w, e.image.h);
    let path = match &e.saved {
        Some(Ok(p)) => Some(p.clone()),
        _ => None,
    };
    match e.purpose {
        Purpose::Copy => {
            if copied == Some(false) {
                show_toast(clipboard_busy());
            }
        }
        Purpose::Edited { editor } => {
            if let Some(p) = &path {
                let known = with(|a| a.history.entries.iter().any(|h| h.path == *p));
                with(|a| {
                    if known {
                        a.history.refresh(p, size, e.thumb);
                    } else {
                        a.history.add(e.time, size, p.clone(), e.thumb);
                    }
                });
                refresh_main();
            }
            editor::saved(editor, path.as_deref());
            redraw(editor);
            if let Some(Err(why)) = &e.saved {
                sys::alert(editor, &format!("The image was not saved.\n\n{why}"));
            }
        }
        Purpose::Capture { source_rect } => {
            let s = settings();
            if let Some(p) = &path {
                with(|a| a.history.add(e.time, size, p.clone(), e.thumb.clone()));
            }
            let restore = with(|a| a.restore_main);
            restore_main();
            if s.after_edit {
                open_editor(e.image.clone(), path.clone());
            } else if restore {
                refresh_main();
            }
            let failed = matches!(e.saved, Some(Err(_))) || copied == Some(false);
            if failed || (s.notify && !s.after_edit) {
                let toast = Toast::capture(
                    e.image, e.thumb, e.saved, copied, (source_rect.x, source_rect.y),
                );
                show_toast(toast);
            }
            refresh_main();
        }
    }
}

fn write_image(image: Arc<Bitmap>, path: PathBuf, editor: HWND) {
    let ext = path.extension().unwrap_or_default().to_string_lossy().into_owned();
    let format = Format::from_extension(&ext).unwrap_or_default();
    let quality = settings().jpeg_quality;
    encode(image, Some((path, false)), format, quality, sys::now(), Purpose::Edited { editor });
}

// ---- Windows ----

fn show_toast(t: Toast) {
    let old = with(|a| std::mem::take(&mut a.toast));
    if window::is_open(old) {
        unsafe { DestroyWindow(old) };
    }
    let h = t.open();
    with(|a| a.toast = h);
}

fn show_main(page: Page) {
    controller::register_hotkeys(); // whoever had them may have quit since
    let h = with(|a| a.main);
    if window::is_open(h) {
        main_view::go_to(page);
        redraw(h);
        return window::show_front(h);
    }
    let options = Options { size: (960, 760), min_size: (900, 500), kind: window::Kind::Framed, ..Options::default() };
    let made = window::open(options, |_| Box::new(Host::new(MainView::new(page), current_theme)));
    let Some(h) = made else { return };
    with(|a| a.main = h);
    dress(h);
    window::show_front(h);
}

/// The icon of a framed window, and the glass behind it.
fn dress(h: HWND) {
    let t = current_theme();
    sys::set_window_icon(h);
    if !sys::glass_frame(h, t.dark, t.clear) {
        with(|a| a.looks.clear = false); // before Windows 11 there is nothing to see through to
    }
}

/// After the look has changed.
fn dress_all() {
    for h in window::framed() {
        dress(h);
        redraw(h);
    }
}

fn open_editor(image: Arc<Bitmap>, path: Option<PathBuf>) {
    let (x, y) = capture::cursor_pos();
    let m = capture::monitor_at(x, y);
    let fit = |px: i32, extra: f32, min: i32, work: i32| {
        let most = (work as f32 / m.scale * 0.92) as i32;
        ((px as f32 / m.scale + extra) as i32).max(min).min(most)
    };
    let options = Options {
        size: (fit(image.w, 48.0, 980, m.work.w), fit(image.h, 178.0, 640, m.work.h)),
        min_size: (860, 460),
        kind: window::Kind::Framed,
        ..Options::default()
    };
    let made = window::open(options, |_| Box::new(Host::new(Editor::new(image, path), current_theme)));
    if let Some(h) = made {
        dress(h);
        window::show_front(h);
    }
}

/// Reads the picture on another thread, as it may be large or on a slow drive.
fn open_file(path: PathBuf, how: OpenAs) {
    const MOST_AT_ONCE: usize = 3;
    const MOST_BYTES: u64 = 512 << 20;
    if is_video(&path) {
        return play(&path);
    }
    if with(|a| a.opening >= MOST_AT_ONCE) {
        return;
    }
    with(|a| a.opening += 1);
    job::background(move || {
        let read = || {
            let data = sys::read_file(&path, MOST_BYTES).map_err(|e| e.to_string())?;
            codec::decode(&data).map(Arc::new).map_err(str::to_owned)
        };
        let image = sys::guarded(read).unwrap_or_else(|| Err(STOPPED.into()));
        post(Command::Opened(path, how, image));
    });
}

fn opened(path: PathBuf, how: OpenAs, image: Result<Arc<Bitmap>, String>) {
    with(|a| a.opening = a.opening.saturating_sub(1));
    match (image, how) {
        (Ok(b), OpenAs::Editor) => open_editor(b, Some(path)),
        (Ok(b), OpenAs::Pin) => pin::open(b, None),
        (Ok(b), OpenAs::Clipboard) => post(Command::CopyImage(b)),
        (Ok(b), OpenAs::Reading(what)) => read(b, what),
        (Err(e), _) => {
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            show_toast(Toast::error(&format!("{name} could not be opened"), &e));
        }
    }
}

/// Opens a recording in the program for it. The history is a file that others could change,
/// so this makes sure that it is a recording and not something that would run.
fn play(path: &Path) {
    if is_video(path) && path.is_absolute() && path.is_file() {
        sys::open_path(path);
    } else {
        show_toast(Toast::error("The recording could not be opened", "It may have been moved or deleted."));
    }
}

/// Recordings open in another program; everything else opens here.
pub fn is_video(path: &Path) -> bool {
    path.extension().is_some_and(|e| Video::from_extension(&e.to_string_lossy()).is_some())
}

fn delete(id: u64) {
    let Some(path) = with(|a| a.history.entries.iter().find(|e| e.id == id).map(|e| e.path.clone())) else {
        return;
    };
    if path.try_exists().is_ok_and(|there| !there) || sys::recycle(&path) {
        with(|a| a.history.remove(id));
    } else {
        show_toast(Toast::error("The file was not deleted", "It may be open in another program."));
    }
    refresh_main();
}
