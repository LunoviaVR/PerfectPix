//! Capturing a page longer than the screen: scroll, look, join, repeat.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use super::job::{self, Job, Kind};
use super::Command;
use crate::capture::{self, Grabber, Source};
use crate::gfx::{Bitmap, Rect};
use crate::stitch::{Step, Stitcher};
use crate::win32::*;

#[derive(Clone)]
pub struct Scrolled {
    /// `None` when it was cancelled, or when it failed.
    pub image: Option<Arc<Bitmap>>,
    pub cancelled: bool,
    pub rect: Rect,
    pub source: Source,
    /// The page changed in a way that could not be followed, so the end may be missing.
    pub cut_short: bool,
}

/// About a quarter of a gigabyte of pixels, and no taller than common programs open.
const MOST_PIXELS: usize = 60_000_000;
const MOST_ROWS: i32 = 60_000;

pub fn start(area: Rect, source: Source) {
    let area = area.intersect(&capture::virtual_screen());
    let failed = Scrolled { image: None, cancelled: false, rect: area, source: source.clone(), cut_short: false };
    job::start(Kind::Scrolling, area, Command::Scrolled(Box::new(failed)), move |job| {
        std::thread::sleep(Duration::from_millis(150)); // for the overlay to disappear
        let mut cut_short = false;
        let image = run(job, area, &mut cut_short).filter(|_| !job.discarded()).map(Arc::new);
        Command::Scrolled(Box::new(Scrolled { image, cancelled: job.discarded(), rect: area, source, cut_short }))
    });
}

/// How the page is made to scroll.
struct Wheel {
    at: POINT,
    /// The window to send wheel messages to. That leaves the pointer free, but not every
    /// program listens, so `None` turns the real wheel instead.
    target: Option<HWND>,
    /// Where the pointer was before it had to move.
    from: Option<(i32, i32)>,
}

impl Wheel {
    fn turn(&mut self, notches: i32) {
        let delta = notches * 120;
        if let Some(h) = self.target {
            let w = ((delta as i16 as u16 as usize) << 16) as WPARAM;
            let l = (self.at.y as u16 as isize) << 16 | self.at.x as u16 as isize;
            unsafe { PostMessageW(h, WM_MOUSEWHEEL, w, l) };
            return;
        }
        self.from.get_or_insert_with(capture::cursor_pos);
        let input = INPUT {
            kind: 0,
            mouse: MOUSEINPUT { dx: 0, dy: 0, mouseData: delta, dwFlags: MOUSEEVENTF_WHEEL, time: 0, dwExtraInfo: 0 },
        };
        unsafe {
            SetCursorPos(self.at.x, self.at.y);
            SendInput(1, &input, size_of::<INPUT>() as i32);
        }
    }
}

impl Drop for Wheel {
    fn drop(&mut self) {
        if let Some((x, y)) = self.from {
            unsafe { SetCursorPos(x, y) };
        }
    }
}

/// Waits until the page stops moving. Allows for programs that take a while to begin.
fn settle(job: &Job, g: &mut Grabber, before: &[u32]) -> Option<Vec<u32>> {
    let start = Instant::now();
    let mut last = Vec::new();
    loop {
        std::thread::sleep(Duration::from_millis(50));
        let now = g.grab(false)?;
        let waited = start.elapsed();
        let moved = waited > Duration::from_millis(450) || now != before;
        if (moved && now == last) || waited > Duration::from_millis(1500) || job.stopped() {
            return Some(now.to_vec());
        }
        last.clear();
        last.extend_from_slice(now);
    }
}

fn run(job: &Job, area: Rect, cut_short: &mut bool) -> Option<Bitmap> {
    let mut g = Grabber::new(area)?;
    let at = POINT { x: area.x + area.w / 2, y: area.y + area.h / 2 };
    let target = unsafe { WindowFromPoint(at) };
    let mut wheel = Wheel { at, target: (target != 0).then_some(target), from: None };
    let mut seen = g.grab(false)?.to_vec();
    let mut out = Stitcher::new(&seen, area.w);
    let most = MOST_ROWS.min((MOST_PIXELS / area.w.max(1) as usize) as i32);
    let mut notches = 1;
    // Rows per notch, once known.
    let mut pace: Option<f32> = None;
    let mut misses = 0;
    while !job.stopped() && out.height() < most {
        job.rows.store(out.height(), Ordering::Relaxed);
        wheel.turn(-notches);
        let next = settle(job, &mut g, &seen)?;
        let expected = pace.map(|p| (p * notches as f32) as i32);
        match out.add(&next, expected) {
            Step::Added(d) => {
                misses = 0;
                let p = d as f32 / notches as f32;
                pace = Some(pace.map_or(p, |old| old.max(p)));
                // Far enough to be quick, with a good part left to find the overlap in.
                notches = ((area.h as f32 * 0.55 / pace.unwrap_or(p)) as i32).clamp(1, 15);
                seen = next;
            }
            Step::Same if pace.is_none() && wheel.target.is_some() => wheel.target = None,
            Step::Same => break,
            Step::Lost => {
                misses += 1;
                if misses == 4 {
                    *cut_short = true;
                    break;
                }
                // Go back to about where the last good picture was and take smaller steps.
                wheel.turn(notches);
                settle(job, &mut g, &next)?;
                notches = (notches / 2).max(1);
            }
        }
    }
    Some(out.finish())
}
