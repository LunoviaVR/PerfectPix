//! The main window: capture, history, shortcuts and settings.

use std::cell::Cell;
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::popup::Item;
use super::{Command, OpenAs, Reading, Update, change, post, settings};
use crate::capture::Source;
use crate::codec::Format;
use crate::gfx::icons::{self, Icon};
use crate::gfx::{Color, Rect};
use crate::history::Entry;
use crate::hotkey::{Action, Hotkey};
use crate::naming;
use crate::qr;
use crate::settings::{ThemeChoice, Video};
use crate::sys;
use crate::text::{self, Face};
use crate::ui::{Align, Look, Ui, View, id, id_n, word};
use crate::update::Version;
use crate::win32::*;
use crate::window::{CAPTION, Kept};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Capture,
    History,
    Code,
    Settings,
    /// The second half of Settings.
    Hotkeys,
}

/// What versions of the program call the pages among themselves.
const NAMES: [(Page, &str); 5] = [
    (Page::Capture, "capture"),
    (Page::History, "history"),
    (Page::Code, "code"),
    (Page::Settings, "settings"),
    (Page::Hotkeys, "hotkeys"),
];

const PAGES: [(Page, Icon, &str); 4] = [
    (Page::Capture, Icon::Camera, "Capture"),
    (Page::History, Icon::History, "History"),
    (Page::Code, Icon::Code, "QR code"),
    (Page::Settings, Icon::Sliders, "Settings"),
];

const DELAYS: [u32; 4] = [0, 3, 5, 10];

thread_local! {
    static WANTED: Cell<Option<Page>> = const { Cell::new(None) };
}

/// Switches an already open main window to `page` on its next frame.
pub fn go_to(page: Page) {
    WANTED.set(Some(page));
}

pub struct MainView {
    pub page: Page,
    recording: Option<Action>,
    /// Why the last key press was not accepted as a shortcut.
    complaint: &'static str,
    snipping_owns_key: bool,
    show_tokens: bool,
    pub code_text: String,
    /// The symbol for `code_text`, `None` when that is too long.
    code: Option<qr::Grid>,
}

impl MainView {
    pub fn new(page: Page) -> MainView {
        MainView {
            page,
            recording: None,
            complaint: "",
            snipping_owns_key: sys::snipping_tool_owns_print_screen(),
            show_tokens: false,
            code_text: String::new(),
            code: None,
        }
    }

    /// Goes on where another version of the program was.
    pub fn restored(words: &[(String, String)]) -> MainView {
        let name = word(words, "page");
        let page = NAMES.iter().find(|n| Some(n.1) == name).map_or(Page::Capture, |n| n.0);
        let mut view = MainView::new(page);
        view.code_text = word(words, "code").unwrap_or_default().into();
        view
    }

    fn switch(&mut self, ui: &mut Ui, page: Page) {
        if self.page != page {
            self.stop_recording();
            self.page = page;
            self.snipping_owns_key = sys::snipping_tool_owns_print_screen();
            ui.reset_focus();
        }
    }

    fn stop_recording(&mut self) {
        self.complaint = "";
        if self.recording.take().is_some() {
            post(Command::SuspendHotkeys(false));
        }
    }

    /// Floats over the window and lets more of the desktop through than the rest.
    fn sidebar(&mut self, ui: &mut Ui, r: Rect) {
        let (t, s) = (ui.th, ui.scale);
        ui.cv.squircle_shadow(r, 20.0 * s, 14.0 * s, ui.px(3.0), t.shadow);
        ui.cv.squircle_cut(r, 20.0 * s, t.side);
        ui.rim(r, 20.0 * s);
        let mut r = r.inset(ui.px(10.0));
        let mut brand = r.take_top(ui.px(38.0));
        let size = ui.px(24.0);
        ui.cv.paint(&icons::app_icon(size), brand.x + ui.px(8.0), brand.y + (brand.h - size) / 2);
        brand.take_left(ui.px(42.0));
        let f = ui.font(Face::Strong, 15.0);
        ui.label("PerfectPix", brand, f, t.text, Align::Left);
        r.take_top(ui.px(12.0));

        let (h, step, radius) = (ui.px(40.0), ui.px(44.0), 11.0 * s);
        let shown = if self.page == Page::Hotkeys { Page::Settings } else { self.page };
        let at = PAGES.iter().position(|p| p.0 == shown).unwrap_or(0);
        let at = ui.glide(id("page-mark"), at as f32);
        ui.cv.squircle(Rect::new(r.x, r.y + (step as f32 * at) as i32, r.w, h), radius, t.hover);
        for (i, (page, icon, name)) in PAGES.into_iter().enumerate() {
            let mut row = Rect::new(r.x, r.y + step * i as i32, r.w, h);
            let resp = ui.interact(id(name), row);
            let on = shown == page;
            if resp.hover && !on {
                ui.cv.squircle(row, radius, t.fill);
            }
            if resp.focused {
                ui.focus_ring(row, radius);
            }
            if resp.clicked {
                self.switch(ui, page);
            }
            row.take_left(ui.px(7.0));
            let cell = row.take_left(ui.px(26.0));
            let chip = centered(cell, cell.w);
            let c = if on {
                ui.accent(chip, 8.0 * s, 0.0);
                t.on_accent
            } else {
                ui.cv.squircle(chip, 8.0 * s, t.fill);
                t.text
            };
            ui.icon(icon, chip, 16.0, c);
            row.take_left(ui.px(10.0));
            let f = if on { ui.strong() } else { ui.body() };
            ui.label(name, row, f, t.text, Align::Left);
        }
        update_progress(ui, r);
    }

    // ---- Capture ----

    fn capture_page(&mut self, ui: &mut Ui, area: Rect) {
        ui.scroll(id("capture-scroll"), area, |ui, r| {
            let mut r = page_body(ui, r);
            let top = r.y;
            heading(ui, &mut r, "Capture");
            let s = settings();
            let gap = ui.px(10.0);

            let mut grid = r.take_top(ui.px(172.0));
            let big = grid.take_left((grid.w - gap) * 2 / 5);
            grid.take_left(gap);
            tile(ui, big, Icon::Region, "Region or window", Action::Region, true);
            let cells = [
                (Icon::Window, "Active window", Action::ActiveWindow),
                (Icon::Monitor, "This monitor", Action::ActiveMonitor),
                (Icon::Screens, "All monitors", Action::AllMonitors),
                (Icon::Repeat, "Last region again", Action::LastRegion),
            ];
            let (cw, ch) = ((grid.w - gap) / 2, (grid.h - gap) / 2);
            for (i, (icon, name, action)) in cells.into_iter().enumerate() {
                let (col, row) = (i as i32 % 2, i as i32 / 2);
                let cell = Rect::new(grid.x + col * (cw + gap), grid.y + row * (ch + gap), cw, ch);
                tile(ui, cell, icon, name, action, false);
            }
            r.take_top(gap);
            let recording = super::job::active().is_some();
            let tools = [
                (Icon::Record, if recording { "Stop" } else { "Record screen" }, Action::Record),
                (Icon::Scroll, "Scrolling capture", Action::Scroll),
                (Icon::Lines, "Copy text", Action::ReadText),
                (Icon::Code, "Read a QR code", Action::ReadCode),
                (Icon::Ruler, "Ruler", Action::Ruler),
                (Icon::Picker, "Pick a color", Action::PickColor),
            ];
            let cw = (r.w - 2 * gap) / 3;
            for line in tools.chunks(3) {
                let row = r.take_top(ui.px(64.0));
                r.take_top(gap);
                for (i, (icon, name, action)) in line.iter().enumerate() {
                    let cell = Rect::new(row.x + i as i32 * (cw + gap), row.y, cw, row.h);
                    tile(ui, cell, *icon, name, *action, false);
                }
            }

            r.take_top(ui.px(12.0));
            let between = ui.px(20.0);
            let half = (r.w - between) / 2;
            let mut left = Rect::new(r.x, r.y, half, r.h);
            let mut right = Rect::new(r.x + half + between, r.y, r.w - half - between, r.h);

            subheading(ui, &mut left, "Before");
            let rows = card(ui, &mut left, &[90.0, 46.0]);
            let mut delay = rows[0];
            delay.take_top(ui.px(10.0));
            let line = delay.take_top(ui.px(26.0));
            ui.row_text(line, "Wait before capturing", "");
            delay.take_top(ui.px(4.0));
            let names = DELAYS.map(|d| if d == 0 { "No".to_owned() } else { format!("{d} s") });
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            let at = DELAYS.iter().position(|&d| d == s.delay_seconds).unwrap_or(usize::MAX);
            let control = delay.take_top(ui.px(36.0));
            if let Some(i) = ui.choice("delay", control, &names, at) {
                change(|s| s.delay_seconds = DELAYS[i]);
            }
            if ui.toggle(id("cursor"), rows[1], "Include the mouse pointer", "", s.include_cursor) {
                change(|s| s.include_cursor = !s.include_cursor);
            }

            subheading(ui, &mut right, "After");
            type Field = fn(&mut crate::settings::Settings) -> &mut bool;
            let after: [(&str, Field); 5] = [
                ("Copy to the clipboard", |s| &mut s.after_copy),
                ("Save to the screenshots folder", |s| &mut s.after_save),
                ("Open in the editor", |s| &mut s.after_edit),
                ("Pin on the screen", |s| &mut s.after_pin),
                ("Show a notification", |s| &mut s.notify),
            ];
            let mut now = s;
            let rows = card(ui, &mut right, &[42.0; 5]);
            for ((name, field), row) in after.into_iter().zip(rows) {
                if ui.toggle(id(name), row, name, "", *field(&mut now)) {
                    change(|s| *field(s) = !*field(s));
                }
            }
            left.y.max(right.y) - top + ui.px(28.0)
        });
    }

    // ---- History ----

    fn history_page(&mut self, ui: &mut Ui, area: Rect) {
        let count = super::history_len();
        let mut r = page_body(ui, area);
        let mut head = r.take_top(ui.px(44.0));
        for (name, icon, c) in [
            ("Open an image…", Icon::Pen, Command::ChooseImage),
            ("Folder", Icon::Folder, Command::OpenFolder),
        ] {
            let b = head.take_right(ui.button_width(true, name));
            head.take_right(ui.px(8.0));
            let b = centered(b, ui.px(34.0));
            if ui.button(id(name), b, Some(icon), name, Look::Normal) {
                post(c);
            }
        }
        let f = ui.title();
        ui.label("History", head, f, ui.th.text, Align::Left);
        r.take_top(ui.px(10.0));
        if count == 0 {
            return self.empty_history(ui, r);
        }
        // Let the scroll bar sit in the page margin.
        let list = Rect::new(r.x, r.y, r.w + ui.px(18.0), area.bottom() - r.y);
        ui.scroll(id("history-scroll"), list, |ui, at| {
            let gap = ui.px(16.0);
            let columns = (r.w + gap) / (ui.px(196.0) + gap);
            let columns = columns.max(1);
            let w = (r.w - gap * (columns - 1)) / columns;
            let h = w * 5 / 8 + ui.px(48.0);
            let step = h + gap;
            let first = ((list.y - at.y) / step).max(0) as usize;
            let rows = (list.h / step + 2) as usize;
            let per = columns as usize;
            // Previews that are not in memory come in over the next frames, a few at a time.
            let start = Instant::now();
            for (i, e) in super::history_range(first * per..(first + rows) * per).iter().enumerate() {
                let n = (first * per + i) as i32;
                let cell = Rect::new(at.x + n % columns * (w + gap), at.y + n / columns * step, w, h);
                history_cell(ui, cell, e, start.elapsed() < Duration::from_millis(6));
            }
            (count as i32 + columns - 1) / columns * step + ui.px(14.0)
        });
    }

    fn empty_history(&self, ui: &mut Ui, r: Rect) {
        let t = ui.th;
        let mut c = Rect::new(r.x, r.y + r.h / 2 - ui.px(110.0), r.w, ui.px(160.0));
        let icon = c.take_top(ui.px(72.0));
        let chip = Rect::new(icon.x + (icon.w - icon.h) / 2, icon.y, icon.h, icon.h);
        ui.cv.squircle(chip, 22.0 * ui.scale, t.fill);
        ui.icon(Icon::Region, chip, 38.0, t.dim);
        c.take_top(ui.px(14.0));
        let (f, b) = (ui.strong(), ui.body());
        let line = c.take_top(ui.px(26.0));
        ui.label("No screenshots yet", line, f, t.text, Align::Center);
        let hint = match settings().hotkey(Action::Region) {
            Some(k) => format!("Press {} and drag over anything. Saved captures appear here.", k.label()),
            None => "Saved captures appear here.".into(),
        };
        let line = c.take_top(ui.px(24.0));
        ui.label(&hint, line, b, t.dim, Align::Center);
    }

    // ---- QR code ----

    fn code_page(&mut self, ui: &mut Ui, area: Rect) {
        ui.scroll(id("code-scroll"), area, |ui, r| {
            let mut r = page_body(ui, r);
            let top = r.y;
            heading(ui, &mut r, "QR code");
            let t = ui.th;
            subheading(ui, &mut r, "Text or web address");
            let row = r.take_top(ui.px(38.0));
            if ui.text_field(id("code-text"), row, &mut self.code_text) || self.code.is_none() {
                self.code = qr::encode(&self.code_text);
            }
            r.take_top(ui.px(18.0));
            let mut row = r.take_top(ui.px(300.0));
            let card = row.take_left(row.h);
            row.take_left(ui.px(24.0));
            let radius = 24.0 * ui.scale;
            let ready = self.code.as_ref().filter(|_| !self.code_text.is_empty());
            if let Some(g) = ready {
                ui.cv.squircle(card, radius, Color::WHITE);
                let b = g.picture((card.w / (g.size as i32 + 8)).max(1));
                // The largest symbols are wider than the card, so those are scaled down.
                let w = b.w.min(card.w);
                let at = Rect::new(card.x + (card.w - w) / 2, card.y + (card.h - w) / 2, w, w);
                ui.cv.picture(&b, at, radius);
            } else {
                ui.cv.squircle(card, radius, t.card);
                ui.icon(Icon::Code, card, 64.0, t.dim.alpha(110));
            }
            let enabled = ready.map(|g| Arc::new(g.picture((640 / (g.size as i32 + 8)).max(4))));
            let mut line = row.take_top(ui.px(36.0));
            for (name, icon, look) in [("Copy", Icon::Copy, Look::Primary), ("Save", Icon::Save, Look::Normal)] {
                let b = line.take_left(ui.button_width(true, name));
                line.take_left(ui.px(8.0));
                let look = if enabled.is_some() { look } else { Look::Normal };
                let clicked = ui.button(id(name), b, Some(icon), name, look);
                if let Some(image) = enabled.clone().filter(|_| clicked) {
                    post(if name == "Copy" { Command::CopyImage(image) } else { Command::Keep(image) });
                }
            }
            row.take_top(ui.px(12.0));
            let (small, note) = (ui.small(), match (&self.code, self.code_text.is_empty()) {
                (_, true) => "Type something above to make a code. It is made on this computer, and works without a network.",
                (None, _) => "That is too long for a QR code, which holds about 2,900 letters.",
                _ => "Made on this computer. It holds the text itself, so it never expires.",
            });
            for l in text::wrap(small, note, row.w) {
                let line = row.take_top(ui.px(19.0));
                ui.label(&l, line, small, t.dim, Align::Left);
            }

            r.take_top(ui.px(28.0));
            subheading(ui, &mut r, "Read a code");
            let mut row = r.take_top(ui.px(36.0));
            let name = "Read from the screen";
            let b = row.take_left(ui.button_width(true, name));
            if ui.button(id(name), b, Some(Icon::Region), name, Look::Normal) {
                post(Command::Act { action: Action::ReadCode, from_ui: true });
            }
            r.y - top + ui.px(28.0)
        });
    }

    // ---- Settings ----

    /// The top of both settings pages, with the switch between them.
    fn settings_top(&mut self, ui: &mut Ui, r: &mut Rect) {
        heading(ui, r, "Settings");
        let mut row = r.take_top(ui.px(36.0));
        let cell = row.take_left(ui.px(240.0));
        let at = (self.page == Page::Hotkeys) as usize;
        if let Some(i) = ui.choice("settings-page", cell, &["General", "Hotkeys"], at) {
            self.switch(ui, [Page::Settings, Page::Hotkeys][i]);
        }
        r.take_top(ui.px(20.0));
    }

    fn hotkeys_page(&mut self, ui: &mut Ui, area: Rect) {
        self.record(ui);
        ui.scroll(id("hotkeys-scroll"), area, |ui, r| {
            let mut r = page_body(ui, r);
            let top = r.y;
            self.settings_top(ui, &mut r);
            let t = ui.th;
            let s = settings();
            let rows = card(ui, &mut r, &[50.0; Action::ALL.len()]);
            for (action, mut row) in Action::ALL.into_iter().zip(rows) {
                let recording = self.recording == Some(action);
                let key = s.hotkey(action);

                let side = row.take_right(ui.px(32.0));
                let side = centered(side, side.w);
                row.take_right(ui.px(6.0));
                let name = id_n("clear", action as u64);
                if ui.icon_button(name, side, Icon::Close, "Remove hotkey", false, key.is_some()) {
                    self.stop_recording();
                    change(|s| s.hotkeys[action as usize] = None);
                }
                let b = centered(row.take_right(ui.px(220.0)), ui.px(34.0));
                let label = match (recording, key) {
                    (true, _) => "Press the new hotkey".into(),
                    (_, Some(k)) => k.label(),
                    _ => "Set a hotkey".into(),
                };
                let look = if recording { Look::Primary } else { Look::Normal };
                if ui.button(id_n("record", action as u64), b, None, &label, look) {
                    if recording {
                        self.stop_recording();
                    } else {
                        self.stop_recording();
                        self.recording = Some(action);
                        post(Command::SuspendHotkeys(true));
                    }
                }
                let (detail, c) = if recording && self.complaint.is_empty() {
                    ("Esc cancels. No reaction means the keys are taken.", t.dim)
                } else if recording {
                    (self.complaint, t.danger)
                } else if key.is_some() && super::refused(action) {
                    ("Not working: another program already uses this hotkey", t.danger)
                } else {
                    ("", t.dim)
                };
                row.w -= ui.px(12.0);
                ui.row_text_in(row, action.name(), detail, c);
            }
            let uses_print_screen = s.hotkeys.iter().flatten().any(|k| k.vk == VK_SNAPSHOT && k.mods == Default::default());
            if self.snipping_owns_key && uses_print_screen {
                r.take_top(ui.px(20.0));
                let small = ui.small();
                let lines = text::wrap(
                    small,
                    "Windows is set to open the Snipping Tool when you press Print Screen, so PerfectPix may not \
                     receive that key. You can turn this off under Accessibility, Keyboard.",
                    r.w,
                );
                for l in lines {
                    let line = r.take_top(ui.px(19.0));
                    ui.label(&l, line, small, t.dim, Align::Left);
                }
                r.take_top(ui.px(10.0));
                let mut row = r.take_top(ui.px(34.0));
                let name = "Open Windows keyboard settings";
                let b = row.take_left(ui.button_width(false, name));
                if ui.button(id(name), b, None, name, Look::Normal) {
                    post(Command::OpenKeyboardSettings);
                }
            }
            r.y - top + ui.px(28.0)
        });
    }

    /// Listens for the keys of the shortcut being recorded.
    fn record(&mut self, ui: &mut Ui) {
        let Some(action) = self.recording else { return };
        ui.req.grab_keys = true;
        if ui.input.focus_lost || ui.input.close_requested {
            return self.stop_recording();
        }
        let mods = ui.input.mods;
        for vk in std::mem::take(&mut ui.input.keys) {
            if vk == VK_ESCAPE && mods == Default::default() {
                return self.stop_recording();
            }
            let key = Hotkey { mods, vk };
            if key.is_usable() {
                change(|s| {
                    // One shortcut cannot start two things.
                    s.hotkeys.iter_mut().filter(|k| **k == Some(key)).for_each(|k| *k = None);
                    s.hotkeys[action as usize] = Some(key);
                });
                return self.stop_recording();
            }
            if !matches!(vk, VK_SHIFT | VK_CONTROL | VK_MENU | VK_LWIN | VK_RWIN) {
                self.complaint = "Add Ctrl, Alt or Win to that key";
            }
        }
    }

    fn settings_page(&mut self, ui: &mut Ui, area: Rect) {
        ui.scroll(id("settings-scroll"), area, |ui, r| {
            let mut r = page_body(ui, r);
            let top = r.y;
            self.settings_top(ui, &mut r);
            let t = ui.th;
            let s = settings();
            let (small, body) = (ui.small(), ui.body());

            subheading(ui, &mut r, "Files");
            let mut tokens = naming::TOKENS.to_vec();
            tokens.sort_by_key(|k| k.0);
            let extra = if self.show_tokens { tokens.len().div_ceil(3) as f32 * 22.0 + 6.0 } else { 0.0 };
            let mut heights = vec![52.0, 52.0, 80.0 + extra, 52.0];
            if s.format == Format::Jpeg {
                heights.push(52.0);
            }
            let rows = card(ui, &mut r, &heights);
            let control = ui.px(36.0);

            let mut row = centered(rows[0], control);
            field_label(ui, &mut row, "Folder");
            let b = row.take_right(ui.button_width(false, "Change…"));
            row.take_right(ui.px(12.0));
            if ui.button(id("folder"), b, None, "Change…", Look::Normal) {
                post(Command::ChooseFolder);
            }
            let path = text::fit_middle(body, &s.folder.display().to_string(), row.w);
            ui.label(&path, row, body, t.dim, Align::Right);

            let mut row = centered(rows[1], control);
            field_label(ui, &mut row, "Subfolders");
            let mut v = s.subfolder.clone();
            if ui.text_field(id("subfolder"), row, &mut v) {
                change(|s| s.subfolder = v);
            }

            let mut name = rows[2];
            let mut row = centered(name.take_top(ui.px(52.0)), control);
            field_label(ui, &mut row, "File name");
            let b = row.take_right(ui.button_width(false, "Tokens"));
            row.take_right(ui.px(8.0));
            let look = if self.show_tokens { Look::Primary } else { Look::Normal };
            if ui.button(id("tokens"), b, None, "Tokens", look) {
                self.show_tokens = !self.show_tokens;
            }
            let mut v = s.file_name.clone();
            if ui.text_field(id("file-name"), row, &mut v) {
                change(|s| s.file_name = v);
            }
            let source = Source { title: "Window title".into(), process: "program".into() };
            let c = naming::Context { time: sys::now(), size: (1280, 720), source: &source, counter: s.counter.wrapping_add(1) };
            let example = naming::target(&s, &c);
            let example = example.strip_prefix(&s.folder).unwrap_or(&example).display().to_string();
            name.take_left(ui.px(LABEL));
            let line = name.take_top(ui.px(18.0));
            ui.label(&format!("Example: {example}"), line, small, t.dim, Align::Left);
            if self.show_tokens {
                name.take_top(ui.px(8.0));
                for chunk in tokens.chunks(3) {
                    let mut row = name.take_top(ui.px(22.0));
                    let w = row.w / 3;
                    for (token, meaning) in chunk {
                        let mut cell = row.take_left(w);
                        let mono = ui.font(Face::Mono, 12.5);
                        let k = cell.take_left(ui.px(62.0));
                        ui.label(token, k, mono, t.text, Align::Left);
                        ui.label(meaning, cell, small, t.dim, Align::Left);
                    }
                }
            }

            let mut row = centered(rows[3], control);
            field_label(ui, &mut row, "Format");
            let at = Format::ALL.iter().position(|&f| f == s.format).unwrap_or(0);
            let cell = row.take_right(ui.px(CHOICE));
            if let Some(i) = ui.choice("format", cell, &["PNG", "JPEG", "BMP"], at) {
                change(|s| s.format = Format::ALL[i]);
            }
            if s.format == Format::Jpeg {
                let mut row = centered(rows[4], control);
                field_label(ui, &mut row, "Quality");
                let mut track = row.take_right(ui.px(CHOICE));
                let label = track.take_left(ui.px(36.0));
                let mut q = s.jpeg_quality as i32;
                if ui.slider(id("quality"), track, &mut q, 10, 100) {
                    change(|s| s.jpeg_quality = q as u8);
                }
                ui.label(&q.to_string(), label, body, t.dim, Align::Left);
            }

            r.take_top(ui.px(24.0));
            subheading(ui, &mut r, "Recording");
            let rows = card(ui, &mut r, &[52.0; 3]);
            let mut row = centered(rows[0], control);
            field_label(ui, &mut row, "Format");
            let at = Video::ALL.iter().position(|&f| f == s.record_format).unwrap_or(0);
            let cell = row.take_right(ui.px(CHOICE));
            if let Some(i) = ui.choice("record-format", cell, &["MP4 video", "GIF"], at) {
                change(|s| s.record_format = Video::ALL[i]);
            }
            let mut row = centered(rows[1], control);
            field_label(ui, &mut row, "Frame rate");
            let rates: &[u32] = if s.record_format == Video::Gif { &[10, 15, 20, 30] } else { &[15, 30, 60] };
            let names: Vec<String> = rates.iter().map(u32::to_string).collect();
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            let at = rates.iter().position(|&f| f == s.record_fps).unwrap_or(usize::MAX);
            let cell = row.take_right(ui.px(CHOICE));
            if let Some(i) = ui.choice("record-fps", cell, &names, at) {
                change(|s| s.record_fps = rates[i]);
            }
            if ui.toggle(id("record-cursor"), rows[2], "Record the mouse pointer", "", s.record_cursor) {
                change(|s| s.record_cursor = !s.record_cursor);
            }

            r.take_top(ui.px(24.0));
            subheading(ui, &mut r, "Selecting");
            let rows = card(ui, &mut r, &[58.0]);
            if ui.toggle(id("magnifier"), rows[0], "Magnifier", "Zooms in on the pixels around the pointer", s.magnifier) {
                change(|s| s.magnifier = !s.magnifier);
            }

            r.take_top(ui.px(24.0));
            subheading(ui, &mut r, "Updates");
            let rows = card(ui, &mut r, &[58.0; 2]);
            if ui.toggle(id("auto-update"), rows[0], "Update automatically", "Looks for a new version on GitHub every few hours", s.auto_update) {
                change(|s| s.auto_update = !s.auto_update);
            }
            let mut row = rows[1];
            let update = super::update();
            let detail = match &update {
                Update::Unknown => "Not checked since the start".into(),
                Update::Checking => "Looking for a new version…".into(),
                Update::Loading(v, _) => format!("Downloading version {v}…"),
                Update::Current => "This is the newest version".into(),
                Update::Ready(v) if super::handover::under_way() => format!("Changing to version {v}…"),
                Update::Ready(v) => format!("Version {v} takes over once nothing is being edited or recorded"),
                Update::NextTime(v) => format!("Version {v} is installed and starts next time"),
                Update::Failed(e) => e.clone(),
            };
            if matches!(update, Update::Unknown | Update::Current | Update::Failed(_)) {
                let name = "Check now";
                let b = centered(row.take_right(ui.button_width(false, name)), control);
                row.take_right(ui.px(12.0));
                if ui.button(id("update"), b, None, name, Look::Normal) {
                    post(Command::LookForUpdate { asked: true });
                }
            }
            let color = if matches!(update, Update::Failed(_)) { t.danger } else { t.dim };
            ui.row_text_in(row, &format!("PerfectPix {}", Version::current()), &detail, color);

            r.take_top(ui.px(24.0));
            subheading(ui, &mut r, "App");
            let rows = card(ui, &mut r, &[52.0, 58.0, 58.0]);
            let mut row = centered(rows[0], control);
            field_label(ui, &mut row, "Theme");
            const THEMES: [ThemeChoice; 3] = [ThemeChoice::System, ThemeChoice::Dark, ThemeChoice::Light];
            let at = THEMES.iter().position(|&c| c == s.theme).unwrap_or(0);
            let cell = row.take_right(ui.px(CHOICE));
            if let Some(i) = ui.choice("theme", cell, &["Windows", "Dark", "Light"], at) {
                change(|s| s.theme = THEMES[i]);
            }
            let on = super::autostart();
            if ui.toggle(id("autostart"), rows[1], "Start with Windows", "Opens quietly in the notification area", on) {
                post(Command::SetAutostart(!on));
            }
            let mut row = rows[2];
            let b = centered(row.take_right(ui.button_width(true, "Quit")), control);
            if ui.button(id("quit"), b, Some(Icon::Power), "Quit", Look::Normal) {
                post(Command::Quit);
            }
            ui.row_text(row, "Quit PerfectPix", "Closing this window keeps hotkeys working");
            r.y - top + ui.px(28.0)
        });
    }
}

/// How far an update is, at the bottom of the sidebar.
fn update_progress(ui: &mut Ui, mut r: Rect) {
    // What is left after the download takes a moment too.
    let (v, part) = match super::update() {
        Update::Loading(v, part) => (v, part as f32 * 0.009),
        Update::Ready(v) if super::handover::under_way() => (v, 1.0),
        _ => return,
    };
    let t = ui.th;
    r = r.inset(ui.px(8.0));
    let track = r.take_bottom(ui.px(6.0));
    r.take_bottom(ui.px(8.0));
    let (small, line) = (ui.small(), r.take_bottom(ui.px(18.0)));
    ui.label(&format!("Updating to {v}"), line, small, t.dim, Align::Left);
    let radius = track.h as f32 / 2.0;
    ui.cv.squircle(track, radius, t.held);
    let done = ui.glide(id("update-progress"), part);
    let w = (track.w as f32 * done) as i32;
    if w > 0 {
        ui.cv.squircle(Rect::new(track.x, track.y, w.max(track.h), track.h), radius, t.accent);
    }
}

/// Widths in the settings: of the names on the left, and of most controls on the right.
const LABEL: f32 = 110.0;
const CHOICE: f32 = 270.0;

/// Page margins, with a comfortable maximum width.
fn page_body(ui: &Ui, r: Rect) -> Rect {
    let m = ui.px(26.0);
    Rect::new(r.x + m, r.y, (r.w - 2 * m).min(ui.px(980.0)), r.h)
}

/// The part of `r` with this height, halfway down.
fn centered(r: Rect, h: i32) -> Rect {
    Rect::new(r.x, r.y + (r.h - h) / 2, r.w, h)
}

fn heading(ui: &mut Ui, r: &mut Rect, s: &str) {
    let line = r.take_top(ui.px(44.0));
    let (f, c) = (ui.title(), ui.th.text);
    ui.label(s, line, f, c, Align::Left);
    r.take_top(ui.px(10.0));
}

fn subheading(ui: &mut Ui, r: &mut Rect, s: &str) {
    let mut line = r.take_top(ui.px(24.0));
    line.take_left(ui.px(4.0));
    let (f, c) = (ui.strong(), ui.th.dim);
    ui.label(s, line, f, c, Align::Left);
    r.take_top(ui.px(4.0));
}

/// A card with one row for each height, and thin lines between them.
fn card(ui: &mut Ui, r: &mut Rect, heights: &[f32]) -> Vec<Rect> {
    let heights: Vec<i32> = heights.iter().map(|&h| ui.px(h)).collect();
    let mut left = r.take_top(heights.iter().sum());
    let (t, pad) = (ui.th, ui.px(16.0));
    ui.cv.squircle(left, 16.0 * ui.scale, t.card);
    let mut rows = Vec::new();
    for h in heights {
        let row = left.take_top(h);
        let row = Rect::new(row.x + pad, row.y, row.w - 2 * pad, row.h);
        if !rows.is_empty() {
            ui.cv.fill(Rect::new(row.x, row.y, row.w, 1), t.line);
        }
        rows.push(row);
    }
    rows
}

fn field_label(ui: &mut Ui, row: &mut Rect, s: &str) {
    let cell = row.take_left(ui.px(LABEL));
    let (f, c) = (ui.body(), ui.th.text);
    ui.label(s, cell, f, c, Align::Left);
}

fn tile(ui: &mut Ui, r: Rect, icon: Icon, name: &str, action: Action, main: bool) {
    let resp = ui.interact(id(name), r);
    let (t, s) = (ui.th, ui.scale);
    let radius = if main { 22.0 } else { 18.0 } * s;
    if main {
        ui.accent(r, radius, if resp.held { -1.0 } else if resp.hover { 1.0 } else { 0.0 });
    } else {
        ui.cv.squircle(r, radius, if resp.held { t.held } else if resp.hover { t.hover } else { t.card });
    }
    if resp.focused {
        ui.focus_ring(r, radius);
    }
    if resp.clicked {
        post(Command::Act { action, from_ui: true });
    }
    let key = match settings().hotkey(action) {
        Some(_) if super::refused(action) => "Hotkey is taken".into(),
        Some(k) => k.label(),
        None => String::new(),
    };
    let (small, h) = (ui.small(), text::line_height(ui.strong()));
    if main {
        let mut inner = r.inset(ui.px(18.0));
        let d = ui.px(50.0);
        let chip = Rect::new(inner.x, inner.y, d, d);
        ui.cv.squircle(chip, 15.0 * s, t.on_accent.alpha(28));
        ui.icon(icon, chip, 30.0, t.on_accent);
        let line = inner.take_bottom(text::line_height(small));
        ui.label(&key, line, small, t.on_accent, Align::Left);
        inner.take_bottom(ui.px(2.0));
        let f = ui.font(Face::Strong, 18.0);
        let line = inner.take_bottom(text::line_height(f));
        return ui.label(name, line, f, t.on_accent, Align::Left);
    }
    let mut row = Rect::new(r.x + ui.px(13.0), r.y, r.w - ui.px(24.0), r.h);
    let cell = row.take_left(ui.px(38.0));
    let chip = centered(cell, cell.w);
    ui.cv.squircle(chip, 11.0 * s, t.fill);
    ui.icon(icon, chip, 21.0, t.text);
    row.take_left(ui.px(12.0));
    let f = ui.strong();
    if key.is_empty() {
        return ui.label(name, row, f, t.text, Align::Left);
    }
    let h2 = text::line_height(small);
    let y = row.y + (row.h - h - h2) / 2;
    ui.label(name, Rect::new(row.x, y, row.w, h), f, t.text, Align::Left);
    let c = if resp.hover { t.text } else { t.dim };
    ui.label(&key, Rect::new(row.x, y + h, row.w, h2), small, c, Align::Left);
}

fn history_cell(ui: &mut Ui, r: Rect, e: &Entry, may_read: bool) {
    let t = ui.th;
    let key = |n: u64| id_n("history", e.id.wrapping_mul(8).wrapping_add(n));
    let mut inner = r;
    let mut caption = inner.take_bottom(ui.px(48.0));
    let picture = inner;
    let hover = ui.hovered(r);
    let missing = hover && super::is_missing(e);
    let radius = 16.0 * ui.scale;
    ui.cv.squircle(picture, radius, if hover { t.hover } else { t.card });
    let area = picture.inset(ui.px(8.0));
    match super::thumb(e.id) {
        _ if !may_read && !super::has_thumb(e.id) => ui.redraw_in(Duration::ZERO),
        Some(b) => {
            let s = (area.w as f32 / b.w as f32).min(area.h as f32 / b.h as f32).min(1.0);
            let (w, h) = (((b.w as f32 * s) as i32).max(1), ((b.h as f32 * s) as i32).max(1));
            let at = Rect::new(area.x + (area.w - w) / 2, area.y + (area.h - h) / 2, w, h);
            ui.cv.picture(&b, at, 8.0 * ui.scale);
        }
        None => ui.icon(Icon::Camera, area, 28.0, t.dim),
    }
    let video = super::is_video(&e.path);
    if video {
        // Tells recordings from screenshots at a glance.
        let d = ui.px(40.0);
        let badge = Rect::new(area.x + (area.w - d) / 2, area.y + (area.h - d) / 2, d, d);
        ui.glass(badge, 20.0, t.thin);
        ui.icon(Icon::Play, badge, 20.0, t.text);
    }

    let mut acted = false;
    if hover && !missing {
        // The buttons come first so that they win over the cell behind them.
        let size = ui.px(32.0);
        let mut actions = if video {
            vec![(Icon::Copy, "Copy file", Command::CopyFile(e.path.clone()))]
        } else {
            vec![
                (Icon::Copy, "Copy image", Command::OpenFile(e.path.clone(), OpenAs::Clipboard)),
                (Icon::Pin, "Pin on screen", Command::OpenFile(e.path.clone(), OpenAs::Pin)),
            ]
        };
        actions.push((Icon::Folder, "Show in folder", Command::Reveal(e.path.clone())));
        actions.push((Icon::Trash, "Move to Recycle Bin", Command::Delete(e.id)));
        let w = size * actions.len() as i32 + ui.px(8.0);
        let bar = Rect::new(
            picture.x + (picture.w - w) / 2, picture.bottom() - size - ui.px(14.0), w, size + ui.px(8.0),
        );
        ui.glass(bar, 14.0, t.thin);
        let mut row = bar.inset(ui.px(4.0));
        for (i, (icon, tip, c)) in actions.into_iter().enumerate() {
            let b = row.take_left(size);
            acted |= ui.hovered(b);
            if ui.icon_button(key(i as u64 + 1), b, icon, tip, false, true) {
                post(c);
            }
        }
    }
    if !acted {
        let resp = ui.interact(key(0), r);
        if resp.hover || resp.focused {
            ui.cv.squircle_stroke(picture, radius, (2.0 * ui.scale).round(), if resp.focused { t.focus } else { t.mark });
        }
        if resp.clicked && !missing {
            post(Command::OpenFile(e.path.clone(), OpenAs::Editor));
        }
        if resp.focused && ui.input.take_key(VK_DELETE) {
            post(Command::Delete(e.id));
        }
    }
    if hover && ui.input.right_pressed {
        let path = || e.path.clone();
        let mut items = Vec::new();
        if !missing {
            if video {
                items.push(Item::new(Icon::Play, "Play", Command::Launch(path())));
            } else {
                items.push(Item::new(Icon::Pen, "Edit", Command::OpenFile(path(), OpenAs::Editor)));
                items.push(Item::new(Icon::Copy, "Copy image", Command::OpenFile(path(), OpenAs::Clipboard)));
                items.push(Item::new(Icon::Pin, "Pin on screen", Command::OpenFile(path(), OpenAs::Pin)));
                let read = |what| Command::OpenFile(path(), OpenAs::Reading(what));
                items.push(Item::new(Icon::Lines, "Copy text", read(Reading::Text)));
                items.push(Item::new(Icon::Code, "Read QR code", read(Reading::Code)));
            }
            items.extend([
                Item::new(Icon::Link, "Copy file", Command::CopyFile(path())),
                Item::new(Icon::Text, "Copy path", Command::CopyText(path().display().to_string())),
                Item::new(Icon::Folder, "Show in folder", Command::Reveal(path())),
                Item::separator(),
                Item::new(Icon::Trash, "Move to Recycle Bin", Command::Delete(e.id)),
            ]);
        }
        items.push(Item::new(Icon::Close, "Remove from this list", Command::Forget(e.id)));
        post(Command::ShowMenu(items));
    }

    caption.take_top(ui.px(7.0));
    let (f, small) = (ui.body(), ui.small());
    let line = caption.take_top(text::line_height(f));
    ui.label(&e.name(), line, f, t.text, Align::Left);
    let line = caption.take_top(text::line_height(small));
    if missing {
        ui.label("File moved or deleted", line, small, t.danger, Align::Left);
    } else {
        let detail = format!("{}   {} × {}", e.when(), e.size.0, e.size.1);
        ui.label(&detail, line, small, t.dim, Align::Left);
    }
}

impl Drop for MainView {
    /// Closing the window is a moment to let go of what only it needed.
    fn drop(&mut self) {
        post(Command::Refresh);
    }
}

impl View for MainView {
    fn keep(&self) -> Option<Kept> {
        let page = NAMES.iter().find(|n| n.0 == self.page)?.1;
        let words = vec![("page", page.into()), ("code", self.code_text.clone())];
        // The next key press belongs to a hotkey that is being set.
        self.recording.is_none().then_some(Kept { kind: "main", words, image: None })
    }

    fn frame(&mut self, ui: &mut Ui) {
        if let Some(p) = WANTED.take() {
            self.switch(ui, p);
        }
        let all = ui.screen();
        let m = ui.px(10.0);
        let side = Rect::new(m, m, ui.px(190.0), all.h - 2 * m);
        let top = ui.px(CAPTION);
        let r = Rect::new(side.right(), top, all.w - side.right(), all.h - top);
        match self.page {
            Page::Capture => self.capture_page(ui, r),
            Page::History => self.history_page(ui, r),
            Page::Code => self.code_page(ui, r),
            Page::Hotkeys => self.hotkeys_page(ui, r),
            Page::Settings => self.settings_page(ui, r),
        }
        self.sidebar(ui, side);
        ui.window_buttons();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gfx::Bitmap;
    use crate::ui::{Host, theme};
    use crate::window::{Button, Event, Handler, Mods};

    const NONE: Mods = Mods { ctrl: false, shift: false, alt: false, win: false };

    struct Bench(Host<MainView>, Bitmap);

    impl Bench {
        fn new(page: Page) -> Bench {
            let mut b = Bench(Host::new(MainView::new(page), || theme::DARK), Bitmap::new(940, 640, 0));
            b.send(Event::Resize, NONE);
            b
        }

        fn send(&mut self, e: Event, m: Mods) {
            self.0.feed(e, m);
            self.0.frame(&mut self.1, 1.0, 0);
        }

        fn click(&mut self, x: i32, y: i32) {
            let button = Button::Left;
            self.send(Event::Down { button, x, y, double: false }, NONE);
            self.send(Event::Up { button, x, y }, NONE);
        }
    }

    /// What the words of `keep` turn into after they were sent.
    fn sent(b: &Bench) -> Vec<(String, String)> {
        let k = Handler::keep(&b.0).unwrap();
        assert_eq!(k.kind, "main");
        k.words.into_iter().map(|(n, v)| (n.into(), v)).collect()
    }

    #[test]
    fn a_window_that_moves_to_another_version_looks_the_same() {
        let wheel = |b: &mut Bench, notches| {
            b.send(Event::Wheel { x: 600, y: 400, notches }, NONE);
            b.send(Event::Leave, NONE);
        };
        for (page, notches) in NAMES.iter().flat_map(|n| [(n.0, 0.0), (n.0, -1.5), (n.0, -50.0)]) {
            let mut old = Bench::new(page);
            wheel(&mut old, notches);
            if page == Page::Code {
                old.click(400, 158);
                "https://example.com/ä".chars().for_each(|c| old.send(Event::Char(c), NONE));
                old.send(Event::Key { vk: VK_LEFT }, Mods { shift: true, ..NONE });
                old.send(Event::Key { vk: VK_LEFT }, Mods { shift: true, ..NONE });
                old.send(Event::Leave, NONE);
                assert_eq!(old.0.view.code_text, "https://example.com/ä");
            }
            let words = sent(&old);
            let mut new = Bench::new(Page::Capture);
            new.0 = Host::new(MainView::restored(&words), || theme::DARK);
            new.0.restore(&words);
            new.send(Event::Resize, NONE);
            old.send(Event::Resize, NONE);
            assert_eq!(new.0.view.page, page);
            assert!(new.1.px == old.1.px, "{page:?} after {notches}");
            if page == Page::Code {
                // Typing goes on where it was, and replaces what was selected.
                new.send(Event::Char('!'), NONE);
                assert_eq!(new.0.view.code_text, "https://example.com!");
            }
        }
    }

    #[test]
    fn a_window_that_waits_for_a_hotkey_stays() {
        let mut b = Bench::new(Page::Hotkeys);
        assert!(Handler::keep(&b.0).is_some());
        b.0.view.recording = Some(Action::Region);
        assert!(Handler::keep(&b.0).is_none());
    }

    #[test]
    fn recording_a_shortcut_takes_it_from_the_other_action() {
        change(|s| *s = Default::default());
        let ctrl = Mods { ctrl: true, ..NONE };
        let print = Hotkey { mods: ctrl, vk: VK_SNAPSHOT };
        assert_eq!(settings().hotkey(Action::Region), Some(print));
        let mut b = Bench::new(Page::Settings);
        b.click(406, 112); // the Hotkeys half
        assert_eq!(b.0.view.page, Page::Hotkeys);
        b.click(750, 275); // "Set a hotkey" for the monitor
        assert_eq!(b.0.view.recording, Some(Action::ActiveMonitor));
        b.send(Event::Key { vk: 'K' as i32 }, NONE);
        assert!(!b.0.view.complaint.is_empty(), "a bare letter must be refused");
        b.send(Event::Key { vk: VK_SNAPSHOT }, ctrl);
        assert_eq!(b.0.view.recording, None);
        assert_eq!(settings().hotkey(Action::ActiveMonitor), Some(print));
        assert_eq!(settings().hotkey(Action::Region), None);
        b.click(882, 275); // the cross next to it
        assert_eq!(settings().hotkey(Action::ActiveMonitor), None);
        b.click(750, 275);
        b.send(Event::Key { vk: VK_INSERT }, NONE);
        assert_eq!(settings().hotkey(Action::ActiveMonitor).unwrap().label(), "Insert");
    }

    #[test]
    fn typing_in_a_setting_changes_it() {
        change(|s| *s = Default::default());
        let mut b = Bench::new(Page::Settings);
        b.click(560, 308);
        b.send(Event::Key { vk: VK_END }, NONE);
        "_x".chars().for_each(|c| b.send(Event::Char(c), NONE));
        assert!(settings().file_name.ends_with("%s_x"), "{}", settings().file_name);
        b.click(762, 388); // JPEG
        assert_eq!(settings().format, Format::Jpeg);
    }
}
