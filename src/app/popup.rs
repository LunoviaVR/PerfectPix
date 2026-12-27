//! Small borderless windows: notifications, menus and the delay countdown.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::main_view::Page;
use super::{Reading, Command, current_theme, job, post, settings};
use crate::capture;
use crate::gfx::icons::Icon;
use crate::gfx::{Bitmap, Color, Rect};
use crate::hotkey::Action;
use crate::sys;
use crate::text::{self, Face};
use crate::ui::behind::Behind;
use crate::ui::{Align, Host, Look, Ui, View, id, id_n};
use crate::update::{self, Version};
use crate::win32::*;
use crate::window::{self, Kind, Options};

/// How a panel looks and behaves, apart from what is on it.
pub struct Style {
    pub radius: f32,
    /// How far it travels up as it appears.
    pub rise: f32,
    /// How often it checks what is behind it.
    pub every: Duration,
    /// Takes the keyboard.
    pub activate: bool,
}

impl Default for Style {
    fn default() -> Style {
        Style { radius: 24.0, rise: 0.0, every: Duration::from_millis(80), activate: false }
    }
}

/// Opens a floating panel of glass.
pub fn open_popup<V: View + 'static>(view: V, r: Rect, style: Style) -> HWND {
    let Style { radius, rise, every, activate } = style;
    let options = Options {
        title: "PerfectPix",
        style: WS_POPUP,
        ex_style: WS_EX_TOPMOST | WS_EX_TOOLWINDOW | if activate { 0 } else { WS_EX_NOACTIVATE },
        pos: Some((r.x, r.y)),
        size: (r.w, r.h),
        exact: true,
        kind: Kind::Panel,
        ..Options::default()
    };
    let scale = capture::monitor_at(r.x + r.w / 2, r.y + r.h / 2).scale;
    let mut behind = if current_theme().clear { Behind::screen(r, scale, radius, every) } else { Behind::nothing(radius) };
    behind.rise = rise;
    let mut shadow = 0;
    let h = window::open(options, |w| {
        shadow = w.shadow();
        if !sys::hide_from_capture(w.hwnd) || !sys::hide_from_capture(shadow) {
            behind.close_eye();
        }
        Box::new(Host { behind: Some(behind), ..Host::new(view, current_theme) })
    }).unwrap_or(0);
    if h != 0 {
        unsafe { ShowWindow(shadow, SW_SHOWNOACTIVATE) };
        if activate {
            window::show_front(h);
        } else {
            unsafe { ShowWindow(h, SW_SHOWNOACTIVATE) };
        }
    }
    h
}

// ---- Notifications ----

pub struct Toast {
    title: String,
    detail: String,
    danger: bool,
    swatch: Option<Color>,
    thumb: Option<Bitmap>,
    image: Option<Arc<Bitmap>>,
    path: Option<PathBuf>,
    at: (i32, i32),
    /// A single button, for notifications that are not about an image.
    action: Option<(&'static str, Command)>,
    since: Instant,
}

impl Toast {
    pub fn plain(title: &str, detail: &str) -> Toast {
        Toast {
            title: title.into(),
            detail: detail.into(),
            danger: false,
            swatch: None,
            thumb: None,
            image: None,
            path: None,
            at: (0, 0),
            action: None,
            since: Instant::now(),
        }
    }

    pub fn error(title: &str, detail: &str) -> Toast {
        Toast { danger: true, ..Toast::plain(title, detail) }
    }

    pub fn shortcuts_taken(keys: &[String]) -> Toast {
        let title = if keys.len() == 1 { "A hotkey is taken" } else { "Some hotkeys are taken" };
        Toast {
            action: Some(("Change hotkeys", Command::ShowMain(Page::Hotkeys))),
            ..Toast::error(title, &format!("Another program uses {}.", keys.join(" and ")))
        }
    }

    pub fn color(c: Color) -> Toast {
        let (r, g, b) = c.channels();
        let detail = format!("RGB {r}, {g}, {b}");
        Toast { swatch: Some(c), ..Toast::plain(&format!("{} copied", c.hex()), &detail) }
    }

    pub fn updated(v: Version) -> Toast {
        Toast {
            action: Some(("What's new", Command::OpenLink(update::page(v)))),
            ..Toast::plain(&format!("Updated to PerfectPix {v}"), "Everything is as you left it.")
        }
    }

    pub fn update_ready(v: Version) -> Toast {
        Toast::plain(&format!("PerfectPix {v} is ready"), "It takes over once your picture or recording is closed.")
    }

    pub fn update_next_time(v: Version) -> Toast {
        Toast::plain(&format!("PerfectPix {v} is installed"), "It could not take over, so it starts next time.")
    }

    pub fn update_stuck(v: Version, why: &str) -> Toast {
        Toast {
            action: Some(("Open the download page", Command::OpenLink(update::page(v)))),
            ..Toast::error(&format!("PerfectPix {v} was not installed"), why)
        }
    }

    /// Text or the contents of a QR code were copied.
    pub fn read(what: Reading, s: &str) -> Toast {
        let title = if what == Reading::Text { "Text copied" } else { "QR code copied" };
        let start: Vec<&str> = s.split_whitespace().take(30).collect();
        let link = what == Reading::Code && is_link(s);
        Toast {
            action: link.then(|| ("Open link", Command::OpenLink(s.into()))),
            ..Toast::plain(title, &start.join(" "))
        }
    }

    pub fn nothing_read(what: Reading) -> Toast {
        match what {
            Reading::Text => Toast::plain("No text found", "Nothing was copied."),
            Reading::Code => Toast::plain("No QR code found", "Select all of it, with some of the space around it."),
        }
    }

    pub fn capture(
        image: Arc<Bitmap>,
        thumb: Bitmap,
        saved: Option<Result<PathBuf, String>>,
        copied: Option<bool>,
        at: (i32, i32),
    ) -> Toast {
        let size = format!("{} × {}", image.w, image.h);
        let mut danger = true;
        let (title, detail, path) = match (saved, copied) {
            (Some(Err(e)), _) => ("The screenshot was not saved", e, None),
            (Some(Ok(p)), Some(false)) => ("Saved, but not copied", "Another program is using the clipboard.".into(), Some(p)),
            (None, Some(false)) => ("Nothing was copied", "Another program is using the clipboard.".into(), None),
            (Some(Ok(p)), copied) => {
                danger = false;
                let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
                (if copied.is_some() { "Saved and copied" } else { "Saved" }, name, Some(p))
            }
            (None, copied) => {
                danger = false;
                (if copied.is_some() { "Copied" } else { "Captured" }, size, None)
            }
        };
        Toast { danger, thumb: Some(thumb), image: Some(image), path, at, ..Toast::plain(title, &detail) }
    }

    pub fn recording(thumb: Bitmap, saved: Result<PathBuf, String>, copied: Option<bool>) -> Toast {
        let (title, detail, path) = match saved {
            Err(e) => return Toast::error("The recording was not saved", &e),
            Ok(p) => {
                let title = match copied {
                    Some(true) => "Recording saved and copied",
                    Some(false) => "Recording saved, but not copied",
                    None => "Recording saved",
                };
                (title, p.file_name().unwrap_or_default().to_string_lossy().into_owned(), p)
            }
        };
        Toast { thumb: Some(thumb), path: Some(path), ..Toast::plain(title, &detail) }
    }

    fn is_tall(&self) -> bool {
        self.thumb.is_some() || self.action.is_some()
    }

    pub fn open(self) -> HWND {
        let (x, y) = capture::cursor_pos();
        let m = capture::monitor_at(x, y);
        let px = |v: f32| (v * m.scale).round() as i32;
        let tall = self.is_tall();
        let (w, h) = (px(400.0), px(if tall { 116.0 } else { 76.0 }));
        let r = Rect::new(m.work.right() - w - px(16.0), m.work.bottom() - h - px(16.0), w, h);
        open_popup(self, r, Style { rise: 14.0, ..Style::default() })
    }
}

impl View for Toast {
    fn frame(&mut self, ui: &mut Ui) {
        let life = Duration::from_secs(if self.danger { 9 } else { 5 });
        if ui.input.inside {
            self.since = Instant::now(); // stays while the pointer is on it
        }
        let age = self.since.elapsed();
        if age >= life {
            ui.req.close = true;
            return;
        }
        ui.redraw_in(life - age);

        let t = ui.th;
        let mut r = ui.screen().inset(ui.px(14.0));
        if let Some(b) = &self.thumb {
            let cell = r.take_left(ui.px(118.0));
            r.take_left(ui.px(14.0));
            // As round as the panel, minus the distance to its edge.
            let radius = 10.0 * ui.scale;
            ui.cv.squircle(cell, radius, t.fill);
            let s = (cell.w as f32 / b.w as f32).min(cell.h as f32 / b.h as f32).min(ui.scale);
            let (w, h) = (((b.w as f32 * s) as i32).max(1), ((b.h as f32 * s) as i32).max(1));
            let at = Rect::new(cell.x + (cell.w - w) / 2, cell.y + (cell.h - h) / 2, w, h);
            ui.cv.picture(b, at, if w == cell.w && h == cell.h { radius } else { 6.0 * ui.scale });
        } else if let Some(c) = self.swatch {
            let mut cell = r.take_left(ui.px(48.0));
            r.take_left(ui.px(14.0));
            cell.h = cell.h.min(cell.w);
            ui.cv.squircle(cell, 12.0 * ui.scale, c);
            ui.rim(cell, 12.0 * ui.scale);
        } else if self.danger {
            let cell = r.take_left(ui.px(24.0));
            r.take_left(ui.px(14.0));
            ui.icon(Icon::Warning, cell, 22.0, t.danger);
        }
        let mut head = r.take_top(ui.px(44.0).min(r.h));
        let close = head.take_right(ui.px(26.0));
        let close = Rect::new(close.x, close.y - ui.px(3.0), close.w, close.w);
        if ui.icon_button(id("close"), close, Icon::Close, "Dismiss", false, true) {
            ui.req.close = true;
        }
        let f = ui.strong();
        let line = head.take_top(text::line_height(f));
        ui.label(&self.title, line, f, if self.danger { t.danger } else { t.text }, Align::Left);
        let small = ui.small();
        head.y += ui.px(2.0);
        ui.label(&self.detail, Rect::new(head.x, head.y, head.w, text::line_height(small)), small, t.dim, Align::Left);

        let mut row = r.take_bottom(ui.px(30.0));
        let mut act = |ui: &mut Ui, name: &str, look: Look, c: Command| {
            let w = ui.button_width(false, name) - ui.px(4.0);
            let b = row.take_left(w);
            row.take_left(ui.px(6.0));
            if ui.button(id(name), b, None, name, look) {
                post(c);
                ui.req.close = true;
            }
        };
        if let Some((name, c)) = &self.action {
            return act(ui, name, Look::Normal, c.clone());
        }
        let Some(image) = self.image.clone() else {
            if let Some(p) = &self.path {
                act(ui, "Play", Look::Primary, Command::Launch(p.clone()));
                act(ui, "Show in folder", Look::Normal, Command::Reveal(p.clone()));
            }
            return;
        };
        act(ui, "Edit", Look::Primary, Command::Edit { image: image.clone(), path: self.path.clone() });
        act(ui, "Pin", Look::Normal, Command::Pin { image: image.clone(), at: Some(self.at) });
        match &self.path {
            Some(p) => act(ui, "Show in folder", Look::Normal, Command::Reveal(p.clone())),
            None => act(ui, "Save as…", Look::Normal, Command::SaveAs {
                image,
                suggested: settings().folder.join("capture.png"),
                editor: 0,
            }),
        }
    }
}

// ---- Menus ----

#[derive(Clone)]
pub struct Item {
    icon: Option<Icon>,
    label: String,
    hint: String,
    command: Option<Command>,
}

impl Item {
    pub fn new(icon: Icon, label: &str, command: Command) -> Item {
        Item { icon: Some(icon), label: label.into(), hint: String::new(), command: Some(command) }
    }

    pub fn separator() -> Item {
        Item { icon: None, label: String::new(), hint: String::new(), command: None }
    }

    fn height(&self) -> f32 {
        if self.icon.is_some() { 34.0 } else { 11.0 }
    }
}

pub struct Menu {
    pub items: Vec<Item>,
}

impl Menu {
    pub const RADIUS: f32 = 16.0;

    /// Opens at the pointer, on whichever side has room.
    pub fn open(items: Vec<Item>) -> HWND {
        let (x, y) = capture::cursor_pos();
        let m = capture::monitor_at(x, y);
        let px = |v: f32| (v * m.scale).round() as i32;
        let hints = items.iter().any(|i| !i.hint.is_empty());
        let w = px(if hints { 330.0 } else { 230.0 });
        let h = items.iter().map(|i| px(i.height())).sum::<i32>() + 2 * px(6.0);
        let x = if x + w > m.work.right() { x - w } else { x };
        let y = if y + h > m.work.bottom() { y - h } else { y };
        let at = Rect::new(x.max(m.work.x), y.max(m.work.y), w, h);
        open_popup(Menu { items }, at, Style { radius: Menu::RADIUS, activate: true, ..Style::default() })
    }
}

impl View for Menu {
    fn frame(&mut self, ui: &mut Ui) {
        if ui.input.focus_lost || ui.input.take_key(VK_ESCAPE) {
            ui.req.close = true;
            return;
        }
        if ui.input.take_key(VK_DOWN) {
            ui.input.keys.push(VK_TAB);
        } else if ui.input.take_key(VK_UP) {
            ui.input.keys.push(VK_TAB);
            ui.input.mods.shift = true;
        }
        let t = ui.th;
        let mut r = ui.screen().inset(ui.px(6.0));
        for (i, item) in self.items.iter_mut().enumerate() {
            let mut row = r.take_top(ui.px(item.height()));
            let Some(icon) = item.icon else {
                let y = row.y + row.h / 2;
                ui.cv.fill(Rect::new(row.x + ui.px(12.0), y, row.w - ui.px(24.0), 1), t.line);
                continue;
            };
            let resp = ui.interact(id_n("item", i as u64), row);
            let mut quiet = t.dim;
            if resp.hover || resp.focused {
                quiet = t.text;
                ui.cv.squircle(row, 10.0 * ui.scale, if resp.held { t.held } else { t.hover });
            }
            if resp.clicked {
                if let Some(c) = item.command.take() {
                    post(c);
                }
                ui.req.close = true;
            }
            let cell = row.take_left(ui.px(36.0));
            ui.icon(icon, cell, 17.0, quiet);
            row.w -= ui.px(12.0);
            let (f, small) = (ui.body(), ui.small());
            if !item.hint.is_empty() {
                let w = text::width(small, &item.hint);
                let hint = row.take_right(w);
                ui.label(&item.hint, hint, small, quiet, Align::Right);
                row.w -= ui.px(10.0);
            }
            ui.label(&item.label, row, f, t.text, Align::Left);
        }
    }
}

/// What a right click on the tray icon offers.
pub fn tray_items() -> Vec<Item> {
    let s = settings();
    let act = |icon, label: &str, action| Item {
        hint: s.hotkey(action).map(|h| h.label()).unwrap_or_default(),
        ..Item::new(icon, label, Command::Act { action, from_ui: true })
    };
    let record = if job::active().is_some() { "Stop" } else { "Record the screen" };
    vec![
        act(Icon::Region, "Region or window", Action::Region),
        act(Icon::Window, "Active window", Action::ActiveWindow),
        act(Icon::Monitor, "This monitor", Action::ActiveMonitor),
        act(Icon::Screens, "All monitors", Action::AllMonitors),
        act(Icon::Repeat, "Last region again", Action::LastRegion),
        Item::separator(),
        act(Icon::Record, record, Action::Record),
        act(Icon::Scroll, "Scrolling capture", Action::Scroll),
        act(Icon::Lines, "Copy text", Action::ReadText),
        act(Icon::Code, "Read a QR code", Action::ReadCode),
        act(Icon::Ruler, "Ruler", Action::Ruler),
        act(Icon::Picker, "Pick a color", Action::PickColor),
        Item::separator(),
        Item::new(Icon::Camera, "Open PerfectPix", Command::ShowMain(Page::Capture)),
        Item::new(Icon::History, "History", Command::ShowMain(Page::History)),
        Item::new(Icon::Folder, "Screenshots folder", Command::OpenFolder),
        Item::separator(),
        Item::new(Icon::Power, "Quit", Command::Quit),
    ]
}

/// Only web addresses are offered to open; anything else could start a program. Nor are the
/// ones that look as if they led somewhere else, such as `https://bank.com@evil.com`.
pub fn is_link(s: &str) -> bool {
    const MOST: usize = 2000;
    let after = |p: &str| s.get(..p.len()).filter(|h| h.eq_ignore_ascii_case(p)).map(|_| &s[p.len()..]);
    let Some(rest) = after("https://").or_else(|| after("http://")) else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    s.len() <= MOST
        && s.bytes().all(|b| b.is_ascii_graphic() && !b"\"<>\\^`{|}".contains(&b))
        && (1..=60).contains(&host.len())
        && host.bytes().all(|b| b.is_ascii_alphanumeric() || b".-:[]".contains(&b))
}

// ---- Countdown ----

pub struct Countdown {
    action: Action,
    until: Instant,
    total: Duration,
    done: bool,
}

impl Countdown {
    pub const SIZE: (f32, f32) = (176.0, 68.0);

    pub fn new(action: Action, seconds: u32) -> Countdown {
        let total = Duration::from_secs(seconds as u64);
        Countdown { action, until: Instant::now() + total, total, done: false }
    }

    pub fn open(self) -> HWND {
        let (x, y) = capture::cursor_pos();
        let m = capture::monitor_at(x, y);
        let px = |v: f32| (v * m.scale).round() as i32;
        let (w, h) = (px(Countdown::SIZE.0), px(Countdown::SIZE.1));
        open_popup(self, Rect::new(m.work.x + (m.work.w - w) / 2, m.work.y + px(28.0), w, h), Style::default())
    }
}

impl View for Countdown {
    fn frame(&mut self, ui: &mut Ui) {
        let left = self.until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            if !std::mem::replace(&mut self.done, true) {
                post(Command::CaptureNow(self.action));
            }
            ui.req.close = true;
            return;
        }
        ui.redraw_in(Duration::from_millis(33));
        let t = ui.th;
        let mut r = ui.screen().inset(ui.px(14.0));
        let button = r.take_right(ui.button_width(false, "Cancel"));
        if ui.button(id("cancel"), button, None, "Cancel", Look::Normal) {
            self.done = true;
            post(Command::OverlayCancelled);
            ui.req.close = true;
        }
        // The number, inside a ring that empties.
        let cell = r.take_left(r.h);
        let mid = (cell.x as f32 + cell.w as f32 / 2.0, cell.y as f32 + cell.h as f32 / 2.0);
        let (radius, thick) = (cell.w as f32 / 2.0 - 1.5 * ui.scale, 3.5 * ui.scale);
        ui.cv.ring(mid, radius, thick, t.held);
        let share = left.as_secs_f32() / self.total.as_secs_f32();
        let points: Vec<_> = (0..=64)
            .map(|i| (i as f32 / 64.0 * share * std::f32::consts::TAU).sin_cos())
            .map(|(x, y)| (mid.0 + radius * x, mid.1 - radius * y))
            .collect();
        ui.cv.polyline(&points, thick, t.mark);
        let f = ui.font(Face::Strong, 17.0);
        let n = left.as_secs_f32().ceil() as u32;
        ui.label(&n.to_string(), cell, f, t.text, Align::Center);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_honest_web_addresses_are_links() {
        for s in ["https://example.com", "HTTP://example.com:8080/a?b=c&d=%20#e", "http://[::1]/", "https://a.b/~c/@d"] {
            assert!(is_link(s), "{s}");
        }
        let long = format!("https://a.b/{}", "c".repeat(3000));
        for s in [
            "", "http", "https://", "https:///a", "file:///C:/Windows/System32/calc.exe", "calc.exe", "javascript:alert(1)",
            "ms-settings:display", "\\\\server\\share", "https://bank.com@evil.com/", "https://bank.com\\@evil.com",
            "https://a.b/ c", "https://a.b/\n", "https://a.b/\" --flag", "https://\u{202E}moc.knab", "https://b\u{430}nk.com", &long,
        ] {
            assert!(!is_link(s), "{s:?}");
        }
    }
}
