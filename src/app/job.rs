//! Work that goes on while the person keeps using the computer: screen recording and
//! scrolling captures. One at a time, on its own thread, with a small bar to stop it.

use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{Builder, JoinHandle};
use std::time::{Duration, Instant};

use super::popup::{Style, open_popup};
use super::{Command, Unfinished, post, with};
use crate::capture;
use crate::gfx::icons::Icon;
use crate::gfx::{Canvas, Color, Rect};
use crate::sys;
use crate::text::Face;
use crate::ui::{Align, Look, Ui, View, id};
use crate::win32::*;
use crate::window::{self, Event, Handler, Options, Window};

const RED: Color = Color::rgb(0xFF_3B30);

/// Runs `f` on a thread of its own, or right here when Windows has none left to give.
pub fn background(f: impl FnOnce() + Send + 'static) {
    fn go<F: FnOnce()>(f: &Mutex<Option<F>>) {
        let f = f.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(f) = f {
            f();
        }
    }
    let f = Arc::new(Mutex::new(Some(f)));
    let theirs = f.clone();
    if Builder::new().spawn(move || go(&theirs)).is_err() {
        go(&f);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Recording,
    Scrolling,
}

/// Shared between the worker thread and its bar.
pub struct Job {
    kind: Kind,
    stop: AtomicBool,
    discard: AtomicBool,
    /// Rows captured so far, for a scrolling capture.
    pub rows: AtomicI32,
}

impl Job {
    pub fn stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }

    pub fn discarded(&self) -> bool {
        self.discard.load(Ordering::Acquire)
    }

    fn end(&self, discard: bool) {
        self.discard.fetch_or(discard, Ordering::AcqRel);
        self.stop.store(true, Ordering::Release);
    }
}

pub struct Running {
    job: Arc<Job>,
    thread: Option<JoinHandle<()>>,
    windows: [HWND; 2],
}

pub fn active() -> Option<Kind> {
    with(|a| a.job.as_ref().map(|r| r.job.kind))
}

/// Asks the current job to wrap up. It reports back with a command of its own.
pub fn stop() {
    with(|a| a.job.iter().for_each(|r| r.job.end(false)));
}

/// Runs `work` on a thread, with a frame around `area` and the bar next to it. Its command
/// has to lead to `finished`, and so does `failed`, which stands in for it if the work could
/// not even start or came to a sudden end.
pub fn start(kind: Kind, area: Rect, failed: Command, work: impl FnOnce(&Job) -> Command + Send + 'static) {
    let job = Arc::new(Job {
        kind, stop: AtomicBool::new(false), discard: AtomicBool::new(false), rows: AtomicI32::new(0),
    });
    let windows = [open_marker(area), Bar::open(job.clone(), area)];
    let theirs = job.clone();
    let instead = failed.clone();
    let in_hand = Unfinished::new();
    let thread = Builder::new().spawn(move || {
        let _in_hand = in_hand;
        post(sys::guarded(|| work(&theirs)).unwrap_or(instead));
    });
    let thread = thread.ok();
    if thread.is_none() {
        post(failed);
    }
    with(|a| a.job = Some(Running { job, thread, windows }));
}

pub fn finished() {
    let Some(r) = with(|a| a.job.take()) else { return };
    for h in r.windows.into_iter().filter(|&h| window::is_open(h)) {
        unsafe { DestroyWindow(h) };
    }
    if let Some(t) = r.thread {
        let _ = t.join();
    }
}

// ---- The bar ----

pub struct Bar {
    job: Arc<Job>,
    since: Instant,
}

impl Bar {
    pub const SIZE: (f32, f32) = (232.0, 48.0);
    pub const RADIUS: f32 = 18.0;

    #[cfg(test)]
    pub fn sample(kind: Kind, seconds: u64, rows: i32) -> Bar {
        let job = Job { kind, stop: false.into(), discard: false.into(), rows: rows.into() };
        Bar { job: Arc::new(job), since: Instant::now() - Duration::from_secs(seconds) }
    }

    fn open(job: Arc<Job>, area: Rect) -> HWND {
        let (cx, cy) = (area.x + area.w / 2, area.y + area.h / 2);
        let m = capture::monitor_at(cx, cy);
        let px = |v: f32| (v * m.scale).round() as i32;
        let (w, h, gap) = (px(Bar::SIZE.0), px(Bar::SIZE.1), px(12.0));
        let x = (cx - w / 2).clamp(m.work.x, (m.work.right() - w).max(m.work.x));
        let below = area.bottom() + gap;
        let above = area.y - gap - h;
        let y = if below + h <= m.work.bottom() {
            below
        } else if above >= m.work.y {
            above
        } else {
            m.work.bottom() - h - gap // inside; the bar itself is never captured
        };
        open_popup(Bar { job, since: Instant::now() }, Rect::new(x, y, w, h), Style {
            radius: Bar::RADIUS, every: Duration::from_millis(150), ..Style::default()
        })
    }
}

impl View for Bar {
    fn frame(&mut self, ui: &mut Ui) {
        ui.redraw_in(Duration::from_millis(100));
        let t = ui.th;
        let mut r = ui.screen().inset(ui.px(8.0));
        r.take_left(ui.px(8.0));
        let ending = self.job.stopped();
        let (tip, icon) = match self.job.kind {
            Kind::Recording => ("Discard the recording", Icon::Trash),
            Kind::Scrolling => ("Cancel", Icon::Close),
        };
        let b = r.take_right(ui.px(32.0));
        if ui.icon_button(id("discard"), b, icon, tip, false, !ending) {
            self.job.end(true);
        }
        r.take_right(ui.px(6.0));
        let b = r.take_right(ui.button_width(false, "Stop"));
        if ui.button(id("stop"), b, None, "Stop", Look::Primary) {
            self.job.end(false);
        }
        let status = match self.job.kind {
            _ if ending => "Finishing…".into(),
            Kind::Recording => {
                let s = self.since.elapsed().as_secs();
                let dot = r.take_left(ui.px(20.0));
                let at = (dot.x as f32 + 5.0 * ui.scale, dot.y as f32 + dot.h as f32 / 2.0);
                ui.cv.circle(at, 5.0 * ui.scale, RED);
                format!("{}:{:02}", s / 60, s % 60)
            }
            Kind::Scrolling => format!("{} px", self.job.rows.load(Ordering::Relaxed)),
        };
        let f = ui.font(Face::Strong, 15.0);
        ui.label(&status, r, f, t.text, Align::Left);
    }
}

// ---- The frame around the captured area ----

struct Marker;

/// Everything in this colour is see-through.
const KEY: Color = Color::rgb(0x01_0203);

impl Handler for Marker {
    fn event(&mut self, w: &Window, e: Event) {
        if e == Event::Resize {
            let mut b = w.buf.borrow_mut();
            let r = b.rect();
            let mut cv = Canvas::new(&mut b);
            cv.fill(r, KEY);
            cv.frame(r, 2, RED);
        }
    }
}

/// Outlines `area` from the outside, so the outline is not part of the capture.
fn open_marker(area: Rect) -> HWND {
    let r = area.inset(-2);
    let options = Options {
        title: "PerfectPix",
        style: WS_POPUP,
        ex_style: WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE,
        pos: Some((r.x, r.y)),
        size: (r.w, r.h),
        exact: true,
        ..Options::default()
    };
    let h = window::open(options, |_| Box::new(Marker)).unwrap_or(0);
    if h != 0 {
        let (r, g, b) = KEY.channels();
        unsafe {
            SetLayeredWindowAttributes(h, (b as u32) << 16 | (g as u32) << 8 | r as u32, 0, LWA_COLORKEY);
            sys::hide_from_capture(h);
            ShowWindow(h, SW_SHOWNOACTIVATE);
        }
    }
    h
}
