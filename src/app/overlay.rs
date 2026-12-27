//! The full-screen selection overlay: drag a region, click a window, pick a colour, or
//! measure.
//!
//! It shows a frozen copy of the screen, so what is captured is what was there when the
//! shortcut was pressed. Only the parts that change are redrawn.

use std::sync::Arc;

use super::{Command, current_theme, post};
use crate::capture::{Monitor, OpenWindow};
use crate::gfx::bitmap::par_chunks;
use crate::gfx::{Bitmap, Canvas, Color, Rect};
use crate::text::{self, Face, Font};
use crate::ui::glass;
use crate::ui::theme::{ACCENT, DARK, Theme};
use crate::win32::*;
use crate::window::{Button, Event, Handler, Mods, Window};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Region,
    Color,
    Ruler,
}

#[derive(Debug, PartialEq)]
pub enum Outcome {
    Pending,
    Cancelled,
    /// In screen coordinates, with the window when one was clicked.
    Selected(Rect, Option<HWND>),
    Color(Color),
    /// A measurement to copy.
    Measured(String),
}

/// Samples across the magnifier; odd, so one pixel is in the middle.
const LENS: i32 = 17;

pub struct Overlay {
    pub mode: Mode,
    pub hint: &'static str,
    shot: Arc<Bitmap>,
    /// What unselected areas show.
    back: Arc<Bitmap>,
    /// Screen position of the shot's top-left pixel.
    origin: (i32, i32),
    windows: Vec<OpenWindow>,
    monitors: Vec<Monitor>,
    magnifier: bool,
    cur: (i32, i32),
    start: Option<(i32, i32)>,
    /// The drag has gone far enough to be a region and not a click.
    dragged: bool,
    /// The last line of the ruler, which stays until the next one.
    held: Option<((i32, i32), (i32, i32))>,
    /// What lies on top of the picture and the frame, to be taken away again.
    drawn: Vec<Rect>,
    /// The selection as it was last drawn, and the scale of its frame.
    framed: Option<(Rect, f32)>,
    /// Always dark, like the dimmed screen it is on.
    th: Theme,
    _hurry: Hurry,
}

/// While it lives, this thread goes before those of other programs. A computer that is busy
/// with something else would otherwise make the selection lag behind the mouse.
struct Hurry;

impl Hurry {
    fn new() -> Hurry {
        const HIGHEST: i32 = 2;
        unsafe { SetThreadPriority(GetCurrentThread(), HIGHEST) };
        Hurry
    }
}

impl Drop for Hurry {
    fn drop(&mut self) {
        unsafe { SetThreadPriority(GetCurrentThread(), 0) };
    }
}

impl Overlay {
    pub fn new(
        mode: Mode,
        shot: Arc<Bitmap>,
        origin: (i32, i32),
        windows: Vec<OpenWindow>,
        monitors: Vec<Monitor>,
        magnifier: bool,
        cursor: (i32, i32),
    ) -> Overlay {
        let back = match mode {
            Mode::Color | Mode::Ruler => shot.clone(),
            Mode::Region => {
                let mut b = (*shot).clone();
                let w = b.w.max(1) as usize;
                par_chunks(&mut b.px, w, |_, row| {
                    for p in row {
                        // Half brightness, then a little more off: about 45% is left.
                        let half = *p >> 1 & 0x007F_7F7F;
                        *p = 0xFF00_0000 | (half - (half >> 3 & 0x000F_0F0F));
                    }
                });
                Arc::new(b)
            }
        };
        let cur = (cursor.0 - origin.0, cursor.1 - origin.1);
        Overlay {
            mode,
            hint: match mode {
                Mode::Region => "Drag to select an area, or click a window.  Esc cancels.",
                Mode::Color => "Click to copy the color.  Esc cancels.",
                Mode::Ruler => "Point to measure between edges, or drag.  Enter copies, Esc closes.",
            },
            shot,
            back,
            origin,
            windows,
            monitors,
            magnifier: magnifier || mode == Mode::Color,
            cur,
            start: None,
            dragged: false,
            held: None,
            drawn: Vec::new(),
            framed: None,
            th: if current_theme().clear { DARK } else { DARK.solid() },
            _hurry: Hurry::new(),
        }
    }

    /// The part of the shot that is on the pointer's monitor, and the scale there.
    fn monitor(&self) -> (Rect, f32) {
        let all = self.shot.rect();
        let (x, y) = (self.cur.0 + self.origin.0, self.cur.1 + self.origin.1);
        let Some(m) = self.monitors.iter().find(|m| m.rect.contains(x, y)).or(self.monitors.first()) else {
            return (all, 1.0);
        };
        let r = m.rect.offset(-self.origin.0, -self.origin.1).intersect(&all);
        (if r.is_empty() { all } else { r }, m.scale)
    }

    /// The window under the pointer, or its monitor when there is none.
    fn hovered(&self) -> (Rect, Option<HWND>) {
        let (x, y) = (self.cur.0 + self.origin.0, self.cur.1 + self.origin.1);
        let (rect, hwnd) = match self.windows.iter().find(|w| w.rect.contains(x, y)) {
            Some(w) => (w.rect.offset(-self.origin.0, -self.origin.1), Some(w.hwnd)),
            None => (self.monitor().0, None),
        };
        (rect.intersect(&self.shot.rect()), hwnd)
    }

    /// The current selection in shot coordinates.
    pub fn selection(&self) -> Option<Rect> {
        match (self.mode, self.start) {
            (Mode::Color | Mode::Ruler, _) => None,
            (_, Some(s)) if self.dragged => Some(Rect::from_corners(s, self.cur)),
            _ => Some(self.hovered().0),
        }
    }

    /// The line being drawn with the ruler, or the last one.
    fn line(&self) -> Option<((i32, i32), (i32, i32))> {
        match self.start {
            Some(s) if self.dragged => Some((s, self.cur)),
            _ => self.held,
        }
    }

    /// How far the colour under the pointer reaches across and down.
    fn spans(&self) -> (Rect, Rect) {
        let (cx, cy) = self.cur;
        let c = self.shot.get(cx, cy).unwrap_or(0);
        let same = |x: i32, y: i32| {
            let channel = |p: u32, s: u32| (p >> s & 255) as i32;
            self.shot.get(x, y).is_some_and(|p| [0, 8, 16].iter().all(|&s| (channel(p, s) - channel(c, s)).abs() <= 10))
        };
        let reach = |dx: i32, dy: i32| (1..).take_while(|i| same(cx + dx * i, cy + dy * i)).count() as i32;
        let (left, right, up, down) = (reach(-1, 0), reach(1, 0), reach(0, -1), reach(0, 1));
        (Rect::new(cx - left, cy, left + right + 1, 1), Rect::new(cx, cy - up, 1, up + down + 1))
    }

    /// What the ruler says, with a second line for slanted lines.
    fn measurement(&self) -> (String, String) {
        let Some((a, b)) = self.line() else {
            let (across, down) = self.spans();
            return (format!("{} × {}", across.w, down.h), String::new());
        };
        let r = Rect::from_corners(a, b);
        let (dx, dy) = ((b.0 - a.0) as f32, (a.1 - b.1) as f32);
        if r.w == 1 || r.h == 1 {
            return (format!("{} px", r.w.max(r.h)), String::new());
        }
        (format!("{} × {}", r.w, r.h), format!("{:.1} px at {:.1}°", dx.hypot(dy), dy.atan2(dx).to_degrees()))
    }

    fn finish(&self) -> Outcome {
        if self.mode == Mode::Ruler {
            return Outcome::Measured(self.measurement().0);
        }
        if self.mode == Mode::Color {
            let p = self.shot.get(self.cur.0, self.cur.1);
            return p.map_or(Outcome::Pending, |p| Outcome::Color(Color(p)));
        }
        let (r, hwnd) = match self.selection() {
            Some(r) if self.dragged => (r, None),
            _ => self.hovered(),
        };
        Outcome::Selected(r.offset(self.origin.0, self.origin.1), hwnd)
    }

    fn move_to(&mut self, x: i32, y: i32, mods: Mods, carry: bool) {
        let old = self.cur;
        let inside = |x: i32, y: i32| (x.clamp(0, (self.shot.w - 1).max(0)), y.clamp(0, (self.shot.h - 1).max(0)));
        self.cur = inside(x, y);
        let Some(s) = self.start.as_mut() else { return };
        if carry {
            // Space held: move the whole selection.
            *s = inside(s.0 + self.cur.0 - old.0, s.1 + self.cur.1 - old.1);
        }
        let s = *s;
        let far = (self.cur.0 - s.0).abs().max((self.cur.1 - s.1).abs());
        let least = if self.mode == Mode::Ruler { 1 } else { (4.0 * self.monitor().1) as i32 };
        self.dragged |= far >= least;
        if mods.shift && self.mode == Mode::Ruler {
            // Straight across or straight down, whichever is longer.
            let flat = (self.cur.0 - s.0).abs() >= (self.cur.1 - s.1).abs();
            self.cur = if flat { (self.cur.0, s.1) } else { (s.0, self.cur.1) };
            return;
        }
        if mods.shift && self.dragged && !carry {
            // The larger side wins, unless that would leave the screen.
            let room = |s: i32, positive: bool, max: i32| if positive { max - 1 - s } else { s };
            let (right, down) = (self.cur.0 >= s.0, self.cur.1 >= s.1);
            let side = far.min(room(s.0, right, self.shot.w)).min(room(s.1, down, self.shot.h));
            self.cur = (
                s.0 + if right { side } else { -side },
                s.1 + if down { side } else { -side },
            );
        }
    }

    /// Escape and right-click first undo the drag, then leave.
    fn back_out(&mut self) -> Outcome {
        self.dragged = false;
        let undone = self.start.take().is_some() || self.held.take().is_some();
        if undone { Outcome::Pending } else { Outcome::Cancelled }
    }

    pub fn handle(&mut self, e: Event, mods: Mods, carry: bool) -> Outcome {
        match e {
            Event::Move { x, y } => self.move_to(x, y, mods, carry),
            Event::Down { button: Button::Left, x, y, .. } => {
                self.move_to(x, y, Mods::default(), false);
                if self.mode == Mode::Color {
                    return self.finish();
                }
                (self.start, self.dragged, self.held) = (Some(self.cur), false, None);
            }
            Event::Up { button: Button::Left, x, y } if self.start.is_some() => {
                self.move_to(x, y, mods, carry);
                if self.mode == Mode::Ruler {
                    self.held = self.line();
                    (self.start, self.dragged) = (None, false);
                    return Outcome::Pending;
                }
                return self.finish();
            }
            Event::Up { button: Button::Right, .. } => return self.back_out(),
            Event::Key { vk: VK_ESCAPE } => return self.back_out(),
            Event::Key { vk: VK_RETURN } => return self.finish(),
            Event::Key { vk } if vk == 'C' as i32 && mods.ctrl && self.mode == Mode::Ruler => return self.finish(),
            Event::CaptureLost => (self.start, self.dragged) = (None, false),
            Event::Close => return Outcome::Cancelled,
            _ => {}
        }
        Outcome::Pending
    }

    /// Redraws what changed and returns the areas to refresh on screen.
    pub fn draw(&mut self, buf: &mut Bitmap, all: bool) -> Vec<Rect> {
        let (mon, scale) = self.monitor();
        let px = |v: f32| (v * scale).round() as i32;
        let sel = self.selection();
        let (cx, cy) = self.cur;

        let mut damage = std::mem::take(&mut self.drawn);
        let was = std::mem::replace(&mut self.framed, sel.map(|r| (r, scale)));
        if all {
            damage = vec![buf.rect()];
        } else if was != self.framed {
            // What was selected and still is stays as it is, however large.
            let ends = [was, self.framed].map(|f| f.unwrap_or_default());
            let same = ends[0].0.intersect(&ends[1].0);
            let new = ends.into_iter().filter(|(r, _)| !r.is_empty());
            damage.extend(new.flat_map(|(r, scale)| beside(frame_reach(r, scale), same)));
        }
        damage.retain(|r| !r.is_empty());
        damage.iter().for_each(|r| self.draw_scene(buf, *r));
        let mut drawn = Vec::new();
        let mut cv = Canvas::new(buf);
        if self.mode == Mode::Ruler {
            self.draw_ruler(&mut cv, mon, scale, &mut drawn);
        } else if !self.dragged {
            for r in [Rect::new(mon.x, cy, mon.w, 1), Rect::new(cx, mon.y, 1, mon.h)] {
                cv.fill(r, Color::BLACK.alpha(110));
                // Dashes keep the line visible over any background.
                let along = r.w.max(r.h);
                for at in (0..along).step_by(8) {
                    let d = if r.w > r.h {
                        Rect::new(r.x + at, r.y, 4, 1)
                    } else {
                        Rect::new(r.x, r.y + at, 1, 4)
                    };
                    cv.fill(d.intersect(&r), Color::WHITE.alpha(200));
                }
                drawn.push(r);
            }
        }
        if let Some(r) = sel {
            let f = Font::new(Face::Strong, 13.0 * scale);
            let s = format!("{} × {}", r.w, r.h);
            let (w, h) = (text::width(f, &s) + px(22.0), text::line_height(f) + px(10.0));
            let x = r.x.clamp(mon.x + 4, (mon.right() - w - 4).max(mon.x + 4));
            let above = r.y - h - px(10.0);
            let y = if above > mon.y { above } else { r.y + px(10.0) };
            drawn.push(self.pane(&mut cv, Rect::new(x, y, w, h), 10.0, scale));
            text::draw(&mut cv, f, &s, x + px(11.0), y + px(5.0), self.th.text);
        }
        if self.start.is_none() && self.held.is_none() {
            let f = Font::new(Face::Regular, 13.0 * scale);
            let s = self.hint;
            let (w, h) = (text::width(f, s) + px(36.0), text::line_height(f) + px(20.0));
            let mut r = Rect::new(mon.x + (mon.w - w) / 2, mon.bottom() - h - px(72.0), w, h);
            if r.inset(-px(60.0)).contains(cx, cy) {
                r.y = mon.y + px(48.0); // step out of the way
            }
            drawn.push(self.pane(&mut cv, r, 15.0, scale));
            text::draw(&mut cv, f, s, r.x + px(18.0), r.y + px(10.0), self.th.text);
        }
        if self.magnifier {
            drawn.push(self.draw_lens(&mut cv, mon, scale));
        }
        damage.extend(&drawn);
        self.drawn = drawn;
        damage
    }

    /// Draws `area` of what lies below everything else: the screen, and the selection in it.
    fn draw_scene(&self, buf: &mut Bitmap, area: Rect) {
        let Some((r, scale)) = self.framed else { return buf.copy_rect_from(&self.back, area) };
        beside(area, r).iter().for_each(|p| buf.copy_rect_from(&self.back, *p));
        if frame_reach(r, scale).intersects(&area) {
            draw_frame(&mut Canvas::clipped(buf, area), r, scale);
            buf.copy_rect_from(&self.shot, r.intersect(&area));
        }
    }

    /// A pane of glass. Returns everything it touched.
    fn pane(&self, cv: &mut Canvas, r: Rect, radius: f32, scale: f32) -> Rect {
        glass(cv, r, radius, self.th.glass, self.th.shadow, scale)
    }

    fn draw_ruler(&self, cv: &mut Canvas, mon: Rect, scale: f32, drawn: &mut Vec<Rect>) {
        let px = |v: f32| (v * scale).round() as i32;
        if let Some((a, b)) = self.line() {
            let r = Rect::from_corners(a, b);
            cv.frame(r.inset(-1), 1, Color::BLACK.alpha(120));
            cv.frame(r, 1, ACCENT);
            if r.w > 2 && r.h > 2 {
                let mid = |p: (i32, i32)| (p.0 as f32 + 0.5, p.1 as f32 + 0.5);
                cv.line(mid(a), mid(b), 3.5, Color::BLACK.alpha(110));
                cv.line(mid(a), mid(b), 1.5, ACCENT);
            }
            drawn.extend(beside(r.inset(-4), r.inset(4)));
            // Along the line, instead of all that is in its corners.
            let n = r.w.max(r.h) / 64 + 1;
            let on = |i: i32| (a.0 + (b.0 - a.0) * i / n, a.1 + (b.1 - a.1) * i / n);
            drawn.extend((0..n).map(|i| Rect::from_corners(on(i), on(i + 1)).inset(-5)));
        } else {
            let (across, down) = self.spans();
            let end = px(5.0);
            let ends = [
                Rect::new(across.x, across.y - end, 1, 2 * end + 1),
                Rect::new(across.right() - 1, across.y - end, 1, 2 * end + 1),
                Rect::new(down.x - end, down.y, 2 * end + 1, 1),
                Rect::new(down.x - end, down.bottom() - 1, 2 * end + 1, 1),
            ];
            let parts = [&[across, down][..], &ends].concat();
            parts.iter().for_each(|r| cv.fill(r.inset(-1), Color::BLACK.alpha(110)));
            parts.iter().for_each(|r| cv.fill(*r, ACCENT));
            drawn.extend(parts.iter().map(|r| r.inset(-1)));
        }
        let (big, small) = (Font::new(Face::Strong, 14.0 * scale), Font::new(Face::Regular, 12.0 * scale));
        let (first, second) = self.measurement();
        let w = text::width(big, &first).max(text::width(small, &second)) + px(24.0);
        let h = text::line_height(big) + if second.is_empty() { 0 } else { text::line_height(small) } + px(12.0);
        // Beside the pointer, where it does not cover the magnifier.
        let (gap, (cx, cy)) = (px(16.0), self.cur);
        let (left, up, right, down) = (cx - gap - w, cy - gap - h, cx + gap, cy + gap);
        let lens = if self.magnifier { self.lens_rect(mon, scale) } else { Rect::default() };
        let (before, after) = (lens.x - w - px(6.0), lens.right() + px(6.0));
        let places = [(left, up), (right, up), (left, down), (right, down), (after, down), (before, up)];
        let places = places.map(|(x, y)| Rect::new(x, y, w, h));
        let fits = |r: &&Rect| r.intersect(&mon) == **r && !r.intersects(&lens);
        let r = *places.iter().find(fits).unwrap_or(&places[0]);
        drawn.push(self.pane(cv, r, 11.0, scale));
        text::draw(cv, big, &first, r.x + px(12.0), r.y + px(6.0), self.th.text);
        text::draw(cv, small, &second, r.x + px(12.0), r.y + px(6.0) + text::line_height(big), self.th.dim);
    }

    fn lens_rect(&self, mon: Rect, scale: f32) -> Rect {
        let px = |v: f32| (v * scale).round() as i32;
        let (side, pad, foot, gap) = (LENS * px(8.0), px(6.0), px(48.0), px(22.0));
        let (cx, cy) = self.cur;
        let flip = |at: i32, size: i32, end: i32| {
            if at + gap + size < end { at + gap } else { at - gap - size }
        };
        let (w, h) = (side + 2 * pad, side + pad + foot);
        Rect::new(flip(cx, w, mon.right()), flip(cy, h, mon.bottom()), w, h)
    }

    fn draw_lens(&self, cv: &mut Canvas, mon: Rect, scale: f32) -> Rect {
        let px = |v: f32| (v * scale).round() as i32;
        let cell = px(8.0);
        let (side, pad) = (LENS * cell, px(6.0));
        let (cx, cy) = self.cur;
        let r = self.lens_rect(mon, scale);
        let touched = self.pane(cv, r, 22.0, scale);
        let mut pixels = Bitmap::new(side, side, 0);
        let (outer, lens) = (cv, pixels.rect());
        let cv = &mut Canvas::new(&mut pixels);
        for i in 0..LENS * LENS {
            let (gx, gy) = (i % LENS, i / LENS);
            let c = self.shot.get(cx + gx - LENS / 2, cy + gy - LENS / 2).unwrap_or(0xFF15_161A);
            let at = Rect::new(lens.x + gx * cell, lens.y + gy * cell, cell, cell);
            cv.fill(at, Color(c));
            // A faint grid that shows on light and dark pixels alike.
            let line = Color(c).ink().alpha(34);
            cv.fill(Rect::new(at.x, at.bottom() - 1, cell - 1, 1), line);
            cv.fill(Rect::new(at.right() - 1, at.y, 1, cell), line);
        }
        let mid = Rect::new(lens.x + LENS / 2 * cell, lens.y + LENS / 2 * cell, cell, cell);
        cv.frame(mid.inset(-3), 2, Color::BLACK);
        cv.frame(mid.inset(-2), 2, ACCENT);
        // Its corners follow those of the pane.
        let (cv, lens) = (outer, lens.offset(r.x + pad, r.y + pad));
        cv.inlay(pixels, lens, 16.0 * scale);

        let c = Color(self.shot.get(cx, cy).unwrap_or(0xFF00_0000));
        let (big, small) = (Font::new(Face::Mono, 14.0 * scale), Font::new(Face::Regular, 12.0 * scale));
        let y = lens.bottom() + px(5.0);
        let swatch = Rect::new(r.x + px(12.0), y + px(4.0), px(28.0), px(28.0));
        cv.squircle(swatch, 9.0 * scale, c);
        cv.squircle_stroke(swatch, 9.0 * scale, 1.0, Color::WHITE.alpha(90));
        let x = swatch.right() + px(10.0);
        text::draw(cv, big, &c.hex(), x, y, self.th.text);
        let at = format!("{}, {}", cx + self.origin.0, cy + self.origin.1);
        text::draw(cv, small, &at, x, y + text::line_height(big), self.th.dim);
        touched
    }
}

/// The parts of `r` above, below, left and right of `hole`. Some may be empty.
fn beside(r: Rect, hole: Rect) -> [Rect; 4] {
    let h = hole.intersect(&r);
    if h.is_empty() {
        return [r, Rect::default(), Rect::default(), Rect::default()];
    }
    [
        Rect::new(r.x, r.y, r.w, h.y - r.y),
        Rect::new(r.x, h.bottom(), r.w, r.bottom() - h.bottom()),
        Rect::new(r.x, h.y, h.x - r.x, h.h),
        Rect::new(h.right(), h.y, r.right() - h.right(), h.h),
    ]
}

/// Thickness of the frame around a selection.
fn frame_width(scale: f32) -> i32 {
    ((3.0 * scale).round() as i32).max(1)
}

/// Everything the frame around `r` touches.
fn frame_reach(r: Rect, scale: f32) -> Rect {
    r.inset(-frame_width(scale) - 1)
}

/// The edge of the selection: a thin line, and the corners of the app's icon when there is
/// room for them. What is inside `r` is drawn over afterwards.
fn draw_frame(cv: &mut Canvas, r: Rect, scale: f32) {
    let px = |v: f32| ((v * scale).round() as i32).max(1);
    let (t, len) = (frame_width(scale), px(20.0));
    if r.w.min(r.h) < 3 * len {
        cv.frame(r.inset(-t - 1), t + 1, Color::BLACK.alpha(130));
        cv.frame(r.inset(-px(2.0)), px(2.0), ACCENT);
        return;
    }
    cv.frame(r.inset(-2), 2, Color::BLACK.alpha(110));
    cv.frame(r.inset(-1), 1, Color::WHITE.alpha(210));
    let o = r.inset(-t);
    for (right, low) in [(false, false), (true, false), (false, true), (true, true)] {
        let x = |w: i32| if right { o.right() - w } else { o.x };
        let y = |h: i32| if low { o.bottom() - h } else { o.y };
        let arms = [Rect::new(x(len), y(t), len, t), Rect::new(x(t), y(len), t, len)];
        arms.iter().for_each(|a| cv.fill(a.inset(-1), Color::BLACK.alpha(90)));
        arms.iter().for_each(|a| cv.fill(*a, ACCENT));
    }
}

impl Handler for Overlay {
    fn event(&mut self, w: &Window, e: Event) {
        if let Event::Key { vk } = e {
            let step = if Mods::now().shift { 10 } else { 1 };
            let (dx, dy) = match vk {
                VK_LEFT => (-step, 0),
                VK_RIGHT => (step, 0),
                VK_UP => (0, -step),
                VK_DOWN => (0, step),
                _ => (0, 0),
            };
            if (dx, dy) != (0, 0) {
                let (x, y) = crate::capture::cursor_pos();
                unsafe { SetCursorPos(x + dx, y + dy) }; // comes back as a mouse move
                return;
            }
        }
        let carry = unsafe { GetKeyState(VK_SPACE) } < 0;
        // Windows changes the size when a monitor comes or goes, and then the picture is wrong.
        let resized = { let b = w.buf.borrow(); (b.w, b.h) != (self.shot.w, self.shot.h) };
        let outcome = if resized { Outcome::Cancelled } else { self.handle(e, Mods::now(), carry) };
        let done = match outcome {
            Outcome::Pending => {
                let damage = self.draw(&mut w.buf.borrow_mut(), e == Event::Resize);
                damage.into_iter().for_each(|r| w.invalidate(r));
                return;
            }
            Outcome::Cancelled => Command::OverlayCancelled,
            Outcome::Color(c) => Command::ColorPicked(c),
            Outcome::Measured(s) => Command::Measured(s),
            Outcome::Selected(rect, hwnd) => {
                let local = rect.offset(-self.origin.0, -self.origin.1);
                Command::RegionPicked { image: Arc::new(self.shot.crop(local)), rect, hwnd }
            }
        };
        w.close();
        post(done);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::testing::screenshot_like;

    const NONE: Mods = Mods { ctrl: false, shift: false, alt: false, win: false };

    /// Two monitors, the left one at negative coordinates, with two overlapping windows.
    fn overlay(mode: Mode) -> Overlay {
        let mon = |x, w, scale| Monitor { rect: Rect::new(x, 0, w, 600), work: Rect::new(x, 0, w, 560), scale };
        Overlay::new(
            mode,
            Arc::new(screenshot_like(1600, 600)),
            (-800, 0),
            vec![
                OpenWindow { hwnd: 7, rect: Rect::new(-700, 50, 300, 200) },
                OpenWindow { hwnd: 8, rect: Rect::new(-900, 100, 500, 400) },
            ],
            vec![mon(0, 800, 1.0), mon(-800, 800, 1.5)],
            true,
            (0, 0),
        )
    }

    fn left(down: bool, x: i32, y: i32) -> Event {
        let button = Button::Left;
        if down { Event::Down { button, x, y, double: false } } else { Event::Up { button, x, y } }
    }

    #[test]
    fn dragging_selects_in_screen_coordinates() {
        let mut o = overlay(Mode::Region);
        o.handle(left(true, 500, 300), NONE, false);
        o.handle(Event::Move { x: 420, y: 250 }, NONE, false);
        let r = o.handle(left(false, 400, 200), NONE, false);
        assert_eq!(r, Outcome::Selected(Rect::new(-400, 200, 101, 101), None));
    }

    #[test]
    fn clicking_takes_the_topmost_window_clipped_to_the_screen() {
        let click = |x, y| {
            let mut o = overlay(Mode::Region);
            o.handle(left(true, x, y), NONE, false);
            o.handle(left(false, x + 2, y), NONE, false)
        };
        assert_eq!(click(150, 120), Outcome::Selected(Rect::new(-700, 50, 300, 200), Some(7)));
        assert_eq!(click(20, 300), Outcome::Selected(Rect::new(-800, 100, 400, 400), Some(8)));
        assert_eq!(click(1200, 300), Outcome::Selected(Rect::new(0, 0, 800, 600), None));
    }

    #[test]
    fn shift_makes_a_square_that_stays_on_screen() {
        let mut o = overlay(Mode::Region);
        o.handle(left(true, 100, 500), NONE, false);
        let shift = Mods { shift: true, ..NONE };
        o.handle(Event::Move { x: 400, y: 520 }, shift, false);
        assert_eq!(o.selection(), Some(Rect::new(100, 500, 100, 100)));
    }

    #[test]
    fn space_carries_the_selection() {
        let mut o = overlay(Mode::Region);
        o.handle(left(true, 100, 100), NONE, false);
        o.handle(Event::Move { x: 199, y: 149 }, NONE, false);
        o.handle(Event::Move { x: 249, y: 169 }, NONE, true);
        assert_eq!(o.selection(), Some(Rect::new(150, 120, 100, 50)));
    }

    #[test]
    fn escape_undoes_the_drag_before_leaving() {
        let mut o = overlay(Mode::Region);
        let esc = Event::Key { vk: VK_ESCAPE };
        o.handle(left(true, 100, 100), NONE, false);
        assert_eq!(o.handle(esc, NONE, false), Outcome::Pending);
        assert_eq!(o.handle(left(false, 300, 300), NONE, false), Outcome::Pending);
        assert_eq!(o.handle(esc, NONE, false), Outcome::Cancelled);
    }

    #[test]
    fn colour_mode_reads_the_original_pixel() {
        let mut o = overlay(Mode::Color);
        let want = o.shot.get(450, 40).unwrap();
        assert_eq!(o.handle(left(true, 450, 40), NONE, false), Outcome::Color(Color(want)));
    }

    #[test]
    fn the_ruler_measures_between_edges_and_along_a_drag() {
        let mut o = overlay(Mode::Ruler);
        let mut page = Bitmap::new(1600, 600, 0xFFFF_FFFF);
        Canvas::new(&mut page).fill(Rect::new(300, 200, 120, 45), Color::rgb(0x30_60C0));
        o.shot = Arc::new(page);
        o.handle(Event::Move { x: 333, y: 222 }, NONE, false);
        assert_eq!(o.measurement().0, "120 × 45");
        let key = |vk| Event::Key { vk };
        assert_eq!(o.handle(key(VK_RETURN), NONE, false), Outcome::Measured("120 × 45".into()));

        o.handle(left(true, 100, 100), NONE, false);
        assert_eq!(o.handle(left(false, 130, 60), NONE, false), Outcome::Pending);
        o.handle(Event::CaptureLost, NONE, false);
        o.handle(Event::Move { x: 500, y: 500 }, NONE, false);
        assert_eq!(o.measurement(), ("31 × 41".into(), "50.0 px at 53.1°".into()));
        let ctrl = Mods { ctrl: true, ..NONE };
        assert_eq!(o.handle(key('C' as i32), ctrl, false), Outcome::Measured("31 × 41".into()));

        let shift = Mods { shift: true, ..NONE };
        o.handle(left(true, 100, 100), NONE, false);
        o.handle(left(false, 180, 107), shift, false);
        assert_eq!(o.measurement().0, "81 px");
        assert_eq!(o.handle(key(VK_ESCAPE), NONE, false), Outcome::Pending);
        assert_eq!(o.handle(key(VK_ESCAPE), NONE, false), Outcome::Cancelled);
    }

    #[test]
    fn partial_redraws_match_a_full_one() {
        [Mode::Region, Mode::Color, Mode::Ruler].into_iter().for_each(redraws);
    }

    fn redraws(mode: Mode) {
        let mut o = overlay(mode);
        let mut buf = Bitmap::new(1600, 600, 0);
        o.draw(&mut buf, true);
        let path = [
            (100, 100, 0), (700, 300, 1), (900, 420, 0), (1590, 590, 0), (820, 10, 3), (30, 580, 0), (820, 10, 2), (5, 5, 0),
        ];
        for (x, y, step) in path {
            let e = match step {
                1 => left(true, x, y),
                2 => Event::Key { vk: VK_ESCAPE },
                3 => left(false, x, y),
                _ => Event::Move { x, y },
            };
            o.handle(e, NONE, false);
            o.draw(&mut buf, false);
            let mut fresh = Bitmap::new(1600, 600, 0);
            o.draw(&mut fresh, true);
            assert!(buf == fresh, "after moving to {x},{y}");
        }
    }
}
