//! A small immediate-mode toolkit. A view describes its whole window every frame; widgets
//! draw themselves and report what happened to them in the same call.

pub mod behind;
pub mod edit;
pub mod theme;

use std::cell::Cell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::gfx::icons::{self, Icon};
use crate::gfx::{Bitmap, Canvas, Color, Glass, Rect};
use crate::text::{self, Face, Font};
use crate::win32::*;
use crate::window::{Button, Event, Frame, Handler, Kept, Knob, Mods, Window};
use behind::Behind;
use edit::TextEdit;
pub use theme::Theme;

/// Identifies a widget between frames.
pub type Id = u64;

/// Lays a pane of glass with its shadow over a picture. Returns everything it touched.
pub fn glass(cv: &mut Canvas, r: Rect, radius: f32, g: Glass, shadow: Color, scale: f32) -> Rect {
    let (spread, drop) = ((18.0 * scale).round(), (5.0 * scale).round() as i32);
    let touched = r.inset(-(spread as i32 + drop));
    if !touched.intersects(&cv.clip) {
        return touched;
    }
    let pane = g.kept_pane(cv.bmp, r, radius * scale, scale);
    cv.squircle_shadow(r, radius * scale, spread, drop, shadow);
    cv.paint(&pane, r.x, r.y);
    touched
}

pub fn id(name: &str) -> Id {
    name.bytes().fold(0xCBF2_9CE4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01B3))
}

pub fn id_n(name: &str, n: u64) -> Id {
    (id(name) ^ n.wrapping_add(1)).wrapping_mul(0x100_0000_01B3)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Look {
    Primary,
    Normal,
    /// No background until hovered.
    Quiet,
    Danger,
}

/// What the user did since the last frame.
#[derive(Clone, Default)]
pub struct Input {
    pub mouse: (i32, i32),
    pub inside: bool,
    pub down: bool,
    pub middle_down: bool,
    pub pressed: bool,
    pub released: bool,
    pub double: bool,
    pub right_pressed: bool,
    pub wheel: f32,
    pub mods: Mods,
    pub keys: Vec<i32>,
    pub chars: Vec<char>,
    pub focus_lost: bool,
    pub close_requested: bool,
    /// The buttons of the window itself.
    pub frame: Frame,
}

impl Input {
    /// Takes a key out of the queue, so only one widget reacts to it.
    pub fn take_key(&mut self, vk: i32) -> bool {
        let at = self.keys.iter().position(|&k| k == vk);
        at.map(|i| self.keys.remove(i)).is_some()
    }

    fn clear(&mut self) {
        *self = Input {
            mouse: self.mouse,
            inside: self.inside,
            down: self.down,
            middle_down: self.middle_down,
            frame: self.frame,
            ..Input::default()
        };
    }
}

/// Things a frame can ask of its window.
#[derive(Default)]
pub struct Requests {
    pub close: bool,
    pub keep_open: bool,
    pub cursor: Option<usize>,
    pub redraw_in: Option<Duration>,
    pub grab_keys: bool,
    pub title: Option<String>,
}

#[derive(Default)]
pub struct State {
    active: Option<Id>,
    pub focus: Option<Id>,
    /// Focus rings only appear once the keyboard has been used to move around.
    show_focus: bool,
    order: Vec<Id>,
    scroll: HashMap<Id, f32>,
    edit: Option<(Id, TextEdit)>,
    hover: Option<(Id, Instant)>,
    tip: Option<(String, Rect)>,
    /// Values on their way from one number to another, and when they set off.
    moving: HashMap<Id, (f32, f32, Instant)>,
}

pub struct Ui<'a> {
    pub cv: Canvas<'a>,
    pub input: &'a mut Input,
    pub st: &'a mut State,
    pub req: Requests,
    pub th: Theme,
    pub scale: f32,
    pub hwnd: HWND,
}

pub struct Response {
    pub hover: bool,
    pub held: bool,
    pub clicked: bool,
    pub focused: bool,
}

impl Ui<'_> {
    /// Device-independent to physical pixels.
    pub fn px(&self, v: f32) -> i32 {
        (v * self.scale).round() as i32
    }

    pub fn screen(&self) -> Rect {
        self.cv.bmp.rect()
    }

    pub fn font(&self, face: Face, size: f32) -> Font {
        Font::new(face, size * self.scale)
    }

    pub fn body(&self) -> Font {
        self.font(Face::Regular, 14.0)
    }

    pub fn strong(&self) -> Font {
        self.font(Face::Strong, 14.0)
    }

    pub fn small(&self) -> Font {
        self.font(Face::Regular, 12.5)
    }

    pub fn title(&self) -> Font {
        self.font(Face::Display, 28.0)
    }

    /// Follows `to`, taking a moment to get there.
    pub fn glide(&mut self, id: Id, to: f32) -> f32 {
        const TAKES: f32 = 0.16;
        if self.hwnd == 0 || !self.th.motion {
            return to;
        }
        let now = Instant::now();
        let at = |(a, b, since): (f32, f32, Instant)| {
            let t = ((now - since).as_secs_f32() / TAKES).min(1.0);
            if t < 1.0 { a + (b - a) * (1.0 - (1.0 - t).powi(3)) } else { b }
        };
        let m = self.st.moving.entry(id).or_insert((to, to, now));
        if m.1 != to {
            *m = (at(*m), to, now);
        }
        let v = at(*m);
        if v != to {
            self.redraw_in(Duration::from_millis(10));
        }
        v
    }

    // ---- Materials ----

    /// A pane of glass over what has been drawn so far, with its shadow.
    pub fn glass(&mut self, r: Rect, radius: f32, g: Glass) {
        glass(&mut self.cv, r, radius, g, self.th.shadow, self.scale);
    }

    /// The highlight along the edge of something that catches the light.
    pub fn rim(&mut self, r: Rect, radius: f32) {
        let strength = self.th.glass.rim * 150.0;
        let t = self.scale.max(1.0);
        self.cv.rim(r, radius, t, |(x, y)| {
            let facing = (x * 0.5 + y * 0.866).abs();
            Color::WHITE.alpha((strength * (0.25 + 0.75 * facing.powi(3))) as u8)
        });
    }

    /// Something filled with the accent colour. `lift` goes from -1 (pressed) to 1.
    pub fn accent(&mut self, r: Rect, radius: f32, lift: f32) {
        let a = self.th.accent;
        let c = if lift < 0.0 { a.mix(Color::BLACK, -lift * 0.12) } else { a.mix(Color::WHITE, lift * 0.22) };
        self.cv.squircle(r, radius, c);
        self.cv.rim(r, radius, self.scale.max(1.0), |(_, y)| Color::WHITE.alpha(((-y).max(0.0) * 120.0) as u8));
    }

    /// The radius of a control of this height.
    pub fn control_radius(&self, h: i32) -> f32 {
        (11.0 * self.scale).min(h as f32 * 0.32)
    }

    /// The buttons of the window, where Windows would have put them.
    pub fn window_buttons(&mut self) {
        let f = self.input.frame;
        let (w, h) = (self.px(Knob::SIZE.0), self.px(Knob::SIZE.1));
        let mut row = Rect::new(self.screen().right() - 3 * w, 0, 3 * w, h);
        let font = self.font(Face::Symbol, 10.0);
        for k in Knob::ALL {
            let r = row.take_left(w);
            let over = f.over == Some(k);
            let mut c = if f.active || over { self.th.text } else { self.th.dim };
            if over {
                let bg = match (k, f.pressed) {
                    (Knob::Close, held) => {
                        c = Color::WHITE;
                        Color::rgb(0xC4_2B1C).alpha(if held { 225 } else { 255 })
                    }
                    (_, true) => self.th.held,
                    _ => self.th.hover,
                };
                self.cv.fill(r, bg);
            }
            let sign = match k {
                Knob::Minimize => "\u{E921}",
                Knob::Maximize if f.maximized => "\u{E923}",
                Knob::Maximize => "\u{E922}",
                Knob::Close => "\u{E8BB}",
            };
            self.label(sign, r, font, c, Align::Center);
        }
    }

    /// One line of text, centred vertically and shortened to fit.
    pub fn label(&mut self, s: &str, r: Rect, f: Font, c: Color, a: Align) {
        let s = text::fit(f, s, r.w);
        let x = match a {
            Align::Left => r.x,
            Align::Center => r.x + (r.w - text::width(f, &s)) / 2,
            Align::Right => r.right() - text::width(f, &s),
        };
        text::draw(&mut self.cv, f, &s, x, r.y + (r.h - text::line_height(f)) / 2, c);
    }

    pub fn icon(&mut self, i: Icon, r: Rect, size: f32, c: Color) {
        let size = size * self.scale;
        icons::draw(&mut self.cv, i, r, size, c);
    }

    pub fn hovered(&self, r: Rect) -> bool {
        let (x, y) = self.input.mouse;
        self.input.inside && r.contains(x, y) && self.cv.clip.contains(x, y)
    }

    pub fn redraw_in(&mut self, d: Duration) {
        self.req.redraw_in = Some(self.req.redraw_in.map_or(d, |o| o.min(d)));
    }

    /// Click, hold and keyboard behaviour shared by every clickable thing.
    pub fn interact(&mut self, id: Id, r: Rect) -> Response {
        self.st.order.push(id);
        let over = self.hovered(r);
        if over && self.input.pressed {
            self.st.active = Some(id);
            self.st.focus = Some(id);
            self.st.show_focus = false;
        }
        let mine = self.st.active == Some(id);
        let focused = self.st.focus == Some(id);
        let mut clicked = mine && over && self.input.released;
        if focused && self.input.mods == Mods::default() {
            clicked |= self.input.take_key(VK_RETURN) || self.input.take_key(VK_SPACE);
        }
        if over && (mine || self.st.active.is_none()) {
            self.req.cursor.get_or_insert(IDC_HAND);
        }
        Response {
            hover: over && (mine || self.st.active.is_none()),
            held: mine && over,
            clicked,
            focused: focused && self.st.show_focus,
        }
    }

    pub fn focus_ring(&mut self, r: Rect, radius: f32) {
        let c = self.th.focus;
        let t = (2.0 * self.scale).round();
        self.cv.squircle_stroke(r, radius, t, c);
    }

    /// Shows `s` near `r` once the pointer has rested on it for a moment.
    pub fn tip(&mut self, id: Id, r: Rect, s: &str) {
        if !self.hovered(r) || self.input.down {
            if self.st.hover.is_some_and(|h| h.0 == id) {
                self.st.hover = None;
            }
            return;
        }
        let since = match self.st.hover {
            Some((i, t)) if i == id => t,
            _ => {
                let t = Instant::now();
                self.st.hover = Some((id, t));
                t
            }
        };
        const WAIT: Duration = Duration::from_millis(450);
        let waited = since.elapsed();
        if waited >= WAIT {
            self.st.tip = Some((s.to_owned(), r));
        } else {
            self.redraw_in(WAIT - waited);
        }
    }

    /// Fills the shape of a button and returns the colour for what is on it.
    fn button_shape(&mut self, r: Rect, radius: f32, look: Look, hover: bool, held: bool) -> Color {
        let t = self.th;
        if look == Look::Primary {
            self.accent(r, radius, if held { -1.0 } else if hover { 1.0 } else { 0.0 });
            return t.on_accent;
        }
        let rest = (look != Look::Quiet).then_some(t.fill);
        if let Some(c) = if held { Some(t.held) } else if hover { Some(t.hover) } else { rest } {
            self.cv.squircle(r, radius, c);
        }
        // On a lighter shape only the main colour stays readable; the row it is in warns enough.
        if look == Look::Danger && !hover && !held { t.danger } else { t.text }
    }

    /// How wide `button` needs to be for this content.
    pub fn button_width(&self, icon: bool, label: &str) -> i32 {
        let icon = if icon { self.px(24.0) } else { 0 };
        text::width(self.strong(), label) + icon + self.px(28.0)
    }

    pub fn button(&mut self, id: Id, r: Rect, icon: Option<Icon>, label: &str, look: Look) -> bool {
        let resp = self.interact(id, r);
        let radius = self.control_radius(r.h);
        let fg = self.button_shape(r, radius, look, resp.hover, resp.held);
        let f = self.strong();
        let icon_w = if icon.is_some() { self.px(24.0) } else { 0 };
        let tw = text::width(f, label).min(r.w - icon_w);
        let mut inner = Rect::new(r.x + (r.w - tw - icon_w) / 2, r.y, tw + icon_w, r.h);
        if let Some(i) = icon {
            let mut at = inner.take_left(icon_w);
            at.w = self.px(17.0);
            self.icon(i, at, 17.0, fg);
        }
        self.label(label, inner, f, fg, Align::Left);
        if resp.focused {
            self.focus_ring(r, radius);
        }
        resp.clicked
    }

    pub fn icon_button(&mut self, id: Id, r: Rect, icon: Icon, tip: &str, selected: bool, enabled: bool) -> bool {
        let radius = self.control_radius(r.h);
        if !enabled {
            let c = self.th.dim.alpha(100);
            self.icon(icon, r, 19.0, c);
            self.tip(id, r, tip);
            return false;
        }
        let resp = self.interact(id, r);
        let look = if selected { Look::Primary } else { Look::Quiet };
        let fg = self.button_shape(r, radius, look, resp.hover, resp.held);
        self.icon(icon, r, 19.0, fg);
        if resp.focused {
            self.focus_ring(r, radius);
        }
        self.tip(id, r, tip);
        resp.clicked
    }

    /// A labelled row with a switch on the right. The whole row is clickable.
    pub fn toggle(&mut self, id: Id, r: Rect, label: &str, detail: &str, on: bool) -> bool {
        let resp = self.interact(id, r);
        let (w, h) = (self.px(42.0), self.px(24.0));
        let mut text_area = r;
        text_area.w -= w + self.px(16.0);
        self.row_text(text_area, label, detail);
        let track = Rect::new(r.right() - w, r.y + (r.h - h) / 2, w, h);
        let radius = h as f32 / 2.0;
        let t = self.th;
        let v = self.glide(id, on as u8 as f32);
        let off = t.dim.alpha(if t.dark { 100 } else { 170 });
        self.cv.squircle(track, radius, off);
        let lit = if resp.hover { t.accent.mix(Color::WHITE, 0.18) } else { t.accent };
        self.cv.squircle(track, radius, lit.alpha((v * 255.0) as u8));
        // Pressing squeezes the knob a little, towards where it will go.
        let knob = radius - 3.0 * self.scale;
        let stretch = if resp.held { 4.0 * self.scale } else { 0.0 };
        let x = track.x as f32 + 3.0 * self.scale + (w as f32 - 2.0 * radius - stretch) * v;
        let (d, y) = ((2.0 * knob).round() as i32, track.y as f32 + 3.0 * self.scale);
        let shape = Rect::new(x.round() as i32, y.round() as i32, d + stretch as i32, d);
        self.cv.squircle(shape, knob, Color::WHITE.mix(t.on_accent, v));
        if resp.focused {
            let d = -self.px(3.0);
            self.focus_ring(track.inset(d), radius + 3.0 * self.scale);
        }
        resp.clicked
    }

    /// A label with an optional quieter line under it.
    pub fn row_text(&mut self, r: Rect, label: &str, detail: &str) {
        self.row_text_in(r, label, detail, self.th.dim);
    }

    pub fn row_text_in(&mut self, r: Rect, label: &str, detail: &str, c: Color) {
        let (f, small, t) = (self.body(), self.small(), self.th);
        if detail.is_empty() {
            return self.label(label, r, f, t.text, Align::Left);
        }
        let (h1, h2) = (text::line_height(f), text::line_height(small));
        let top = r.y + (r.h - h1 - h2 - self.px(1.0)) / 2;
        self.label(label, Rect::new(r.x, top, r.w, h1), f, t.text, Align::Left);
        let below = Rect::new(r.x, top + h1 + self.px(1.0), r.w, h2);
        self.label(detail, below, small, c, Align::Left);
    }

    /// Side-by-side choices. Returns the one clicked.
    pub fn choice(&mut self, name: &str, r: Rect, options: &[&str], selected: usize) -> Option<usize> {
        let t = self.th;
        let radius = self.control_radius(r.h);
        self.cv.squircle(r, radius, t.fill);
        let mut out = None;
        let pad = self.px(3.0);
        let inner = r.inset(pad);
        let n = options.len() as i32;
        let radius = radius - pad as f32;
        if selected < options.len() {
            let v = self.glide(id(name), selected as f32);
            let pill = Rect::new(inner.x + (inner.w as f32 * v / n as f32) as i32, inner.y, inner.w / n, inner.h);
            if !t.dark {
                self.cv.squircle_shadow(pill, radius, 5.0 * self.scale, self.px(1.0), t.shadow);
            }
            self.cv.squircle(pill, radius, t.raised);
            self.rim(pill, radius);
        }
        for (i, o) in options.iter().enumerate() {
            let k = i as i32;
            let x0 = inner.x + inner.w * k / n;
            let cell = Rect::new(x0, inner.y, inner.x + inner.w * (k + 1) / n - x0, inner.h);
            let resp = self.interact(id_n(name, i as u64), cell);
            if resp.hover && i != selected {
                self.cv.squircle(cell, radius, t.fill);
            }
            let (f, fg) = if i == selected { (self.strong(), t.text) } else { (self.body(), t.dim) };
            self.label(o, cell, f, fg, Align::Center);
            if resp.focused {
                self.focus_ring(cell, radius);
            }
            if resp.clicked {
                out = Some(i);
            }
        }
        out
    }

    /// Drags or arrow-keys a whole number between two bounds. Returns whether it changed.
    /// Filled from the left, or from zero when the number can be negative.
    pub fn slider(&mut self, id: Id, r: Rect, v: &mut i32, min: i32, max: i32) -> bool {
        let resp = self.interact(id, r);
        let old = *v;
        let knob = self.px(11.0);
        let track = Rect::new(r.x + knob, r.y + r.h / 2 - self.px(2.0), r.w - 2 * knob, self.px(4.0));
        if self.st.active == Some(id) && self.input.down {
            let f = (self.input.mouse.0 - track.x) as f32 / track.w.max(1) as f32;
            *v = min + (f.clamp(0.0, 1.0) * (max - min) as f32).round() as i32;
        }
        if self.st.focus == Some(id) {
            for (key, d) in [(VK_LEFT, -1), (VK_DOWN, -1), (VK_RIGHT, 1), (VK_UP, 1)] {
                if self.input.take_key(key) {
                    *v = (*v + d).clamp(min, max);
                }
            }
        }
        let t = self.th;
        let f = (*v - min) as f32 / (max - min).max(1) as f32;
        let x = track.x + (track.w as f32 * f) as i32;
        let radius = track.h as f32 / 2.0;
        self.cv.squircle(track, radius, t.held);
        let zero = track.x + (track.w as f32 * -min.min(0) as f32 / (max - min).max(1) as f32) as i32;
        self.cv.squircle(Rect::new(zero.min(x), track.y, (x - zero).abs(), track.h), radius, t.accent);
        let half = self.px(8.0);
        let shape = Rect::new(x - knob, r.y + r.h / 2 - half, 2 * knob, 2 * half);
        self.cv.squircle_shadow(shape, half as f32, 6.0 * self.scale, self.px(1.0), t.shadow);
        let pressed = self.st.active == Some(id);
        self.cv.squircle(shape, half as f32, if pressed { t.accent } else { Color::WHITE });
        if resp.focused {
            let d = self.px(3.0);
            self.focus_ring(shape.inset(-d), (half + d) as f32);
        }
        *v != old
    }

    /// Single-line input. Returns whether the text changed.
    pub fn text_field(&mut self, id: Id, r: Rect, value: &mut String) -> bool {
        self.st.order.push(id);
        let f = self.body();
        let pad = self.px(10.0);
        let inner = Rect::new(r.x + pad, r.y, r.w - 2 * pad, r.h);
        let over = self.hovered(r);
        if over {
            self.req.cursor.get_or_insert(IDC_IBEAM);
        }
        if self.input.pressed && over {
            self.st.focus = Some(id);
            self.st.active = Some(id);
            self.st.show_focus = false;
        }
        let focused = self.st.focus == Some(id);
        let mut changed = false;
        let mut shift = 0;
        if focused {
            let mut e = match self.st.edit.take() {
                // Keep the caret, unless the value was changed from outside.
                Some((i, e)) if i == id && e.text == *value => e,
                _ => {
                    let mut e = TextEdit::new(value, false);
                    if self.st.show_focus {
                        e.select_all();
                    }
                    e
                }
            };
            shift = (text::width(f, &e.text[..e.caret]) - inner.w).max(0);
            if self.st.active == Some(id) && (self.input.pressed || self.input.down) {
                let at = caret_at(f, &e.text, self.input.mouse.0 - inner.x + shift);
                e.caret = at;
                if self.input.pressed && !self.input.mods.shift {
                    e.anchor = at;
                }
                if self.input.double {
                    e.select_all();
                    self.st.active = Some(id ^ 1); // so that holding still does not deselect it
                }
            }
            let mods = self.input.mods;
            let hwnd = self.hwnd;
            self.input.keys.retain(|&k| !e.key(k, mods, hwnd));
            for c in std::mem::take(&mut self.input.chars) {
                if !mods.ctrl || mods.alt {
                    e.char(c);
                }
            }
            if e.text != *value {
                *value = e.text.clone();
                changed = true;
            }
            shift = (text::width(f, &e.text[..e.caret]) - inner.w).max(0);
            self.st.edit = Some((id, e));
        }
        let t = self.th;
        let radius = self.control_radius(r.h);
        self.cv.squircle(r, radius, if over || focused { t.hover } else { t.fill });
        if focused {
            let glow = self.px(3.0);
            self.cv.squircle_stroke(r.inset(-glow), radius + glow as f32, glow as f32, t.accent.alpha(80));
            self.cv.squircle_stroke(r, radius, (1.5 * self.scale).round(), t.mark);
        }
        let lh = text::line_height(f);
        let y = r.y + (r.h - lh) / 2;
        let edit = self.st.edit.as_ref().filter(|_| focused).map(|e| e.1.clone());
        self.cv.with_clip(inner.inset(-2), |cv| {
            if let Some(e) = &edit {
                let s = e.selection();
                let (a, b) = (text::width(f, &e.text[..s.start]), text::width(f, &e.text[..s.end]));
                cv.fill(Rect::new(inner.x - shift + a, y, b - a, lh), t.accent.alpha(90));
            }
            text::draw(cv, f, value, inner.x - shift, y, t.text);
            if let Some(e) = &edit {
                let x = inner.x - shift + text::width(f, &e.text[..e.caret]);
                cv.fill(Rect::new(x, y, (self.scale * 1.5).round() as i32, lh), t.text);
            }
        });
        changed
    }

    /// A vertically scrolling area. `f` draws the content at the offset it is given and
    /// returns the content's height.
    pub fn scroll(&mut self, id: Id, r: Rect, f: impl FnOnce(&mut Ui, Rect) -> i32) {
        let old = *self.st.scroll.get(&id).unwrap_or(&0.0);
        let clip = self.cv.clip;
        self.cv.clip = clip.intersect(&r);
        // Content dissolves where it leaves the area instead of being cut off.
        let edge = self.px(22.0).min(r.h);
        let ends = [r.y, r.bottom() - edge].map(|y| (y, self.cv.bmp.crop(Rect::new(r.x, y, r.w, edge))));
        let h = f(self, r.offset(0, -old as i32));
        let most = (h - r.h).max(0) as f32;
        for ((y, under), hidden) in ends.iter().zip([old, most - old]) {
            if hidden >= 1.0 {
                self.cv.dissolve(under, r.x, *y, *y == r.y);
            }
        }
        let mut at = old;
        if self.hovered(r) {
            at -= self.input.wheel * 90.0 * self.scale;
        }
        if self.st.focus.is_none() {
            let page = r.h as f32 * 0.9;
            for (key, d) in [(0x21, -page), (0x22, page), (VK_HOME, -1e9), (VK_END, 1e9)] {
                if self.input.take_key(key) {
                    at += d;
                }
            }
        }
        if most > 0.0 {
            let w = self.px(5.0);
            let bar = Rect::new(r.right() - w - self.px(3.0), r.y, w, r.h);
            let len = ((r.h as f32 * r.h as f32 / h as f32) as i32).max(self.px(32.0));
            let grab = Rect::new(bar.x - self.px(6.0), bar.y, bar.w + self.px(9.0), bar.h);
            let bar_id = id ^ 0x5C;
            if self.input.pressed && self.hovered(grab) {
                self.st.active = Some(bar_id);
            }
            let held = self.st.active == Some(bar_id);
            if held && self.input.down {
                let f = (self.input.mouse.1 - r.y - len / 2) as f32 / (r.h - len).max(1) as f32;
                at = f * most;
            }
            at = at.clamp(0.0, most);
            let thumb = Rect::new(bar.x, r.y + ((r.h - len) as f32 * at / most) as i32, w, len);
            let c = self.th.dim.alpha(if held || self.hovered(grab) { 200 } else { 90 });
            self.cv.squircle(thumb, w as f32 / 2.0, c);
        }
        at = at.clamp(0.0, most);
        if at != old {
            self.st.scroll.insert(id, at);
            self.redraw_in(Duration::ZERO);
        }
        self.cv.clip = clip;
    }

    pub fn has_focus(&self, id: Id) -> bool {
        self.st.focus == Some(id)
    }

    /// Drops focus, for when a page changes under it.
    pub fn reset_focus(&mut self) {
        self.st.focus = None;
        self.st.edit = None;
    }

    fn finish(&mut self) {
        if let Some((s, near)) = self.st.tip.take() {
            let f = self.small();
            let (pw, ph) = (self.px(10.0), self.px(5.0));
            let (w, h) = (text::width(f, &s) + 2 * pw, text::line_height(f) + 2 * ph);
            let all = self.screen();
            let x = (near.x + (near.w - w) / 2).clamp(4, (all.w - w - 4).max(4));
            let below = near.bottom() + self.px(6.0);
            let y = if below + h < all.h { below } else { near.y - h - self.px(6.0) };
            let r = Rect::new(x, y, w, h);
            self.cv.clip = all;
            self.glass(r, 9.0, self.th.glass);
            self.label(&s, r, f, self.th.text, Align::Center);
        }
        if self.input.pressed && self.st.active.is_none() {
            self.reset_focus(); // clicked on nothing in particular
        }
        if self.input.released {
            self.st.active = None;
        }
        if self.input.take_key(VK_TAB) && !self.st.order.is_empty() {
            let n = self.st.order.len();
            let at = self.st.focus.and_then(|f| self.st.order.iter().position(|&i| i == f));
            let next = match (at, self.input.mods.shift) {
                (None, false) => 0,
                (None, true) => n - 1,
                (Some(i), false) => (i + 1) % n,
                (Some(i), true) => (i + n - 1) % n,
            };
            self.st.focus = Some(self.st.order[next]);
            self.st.edit = None;
            self.st.show_focus = true;
            self.redraw_in(Duration::ZERO);
        }
    }
}

/// The character boundary nearest to `x` pixels into `s`.
pub fn caret_at(f: Font, s: &str, x: i32) -> usize {
    let ends: Vec<usize> = s.char_indices().map(|(i, _)| i).chain([s.len()]).collect();
    let at = |n: usize| text::width(f, &s[..ends[n]]);
    let n = ends.partition_point(|&i| text::width(f, &s[..i]) <= x).clamp(1, ends.len().max(2) - 1);
    if n >= ends.len() {
        return s.len();
    }
    ends[if x < (at(n - 1) + at(n)) / 2 { n - 1 } else { n }]
}

pub trait View {
    fn frame(&mut self, ui: &mut Ui);

    /// See `Handler::keep`.
    fn keep(&self) -> Option<Kept> {
        None
    }
}

/// The value that belongs to a name, among those that `Handler::keep` gave.
pub fn word<'a>(words: &'a [(String, String)], name: &str) -> Option<&'a str> {
    words.iter().find(|w| w.0 == name).map(|w| w.1.as_str())
}

thread_local! {
    static SETTLED: Cell<bool> = const { Cell::new(true) };
}

/// Whether the window drawn last looks the way it is going to stay for a while.
pub fn settled() -> bool {
    SETTLED.get()
}

/// Connects a view to a window.
pub struct Host<V: View> {
    pub view: V,
    pub theme: fn() -> Theme,
    pub st: State,
    pub input: Input,
    /// For panels: what they float above.
    pub behind: Option<Behind>,
}

const REDRAW_TIMER: usize = 0xF00D;

impl<V: View> Host<V> {
    pub fn new(view: V, theme: fn() -> Theme) -> Host<V> {
        Host { view, theme, st: State::default(), input: Input::default(), behind: None }
    }

    /// Goes on where another version of the program was. The words can be anything.
    pub fn restore(&mut self, words: &[(String, String)]) {
        for (_, v) in words.iter().filter(|w| w.0 == "scroll") {
            let Some((id, at)) = v.split_once(' ') else { continue };
            if let (Ok(id), Some(at)) = (id.parse(), at.parse().ok().filter(|a: &f32| a.is_finite())) {
                self.st.scroll.insert(id, at.max(0.0));
            }
        }
        self.st.focus = word(words, "focus").and_then(|v| v.parse().ok());
        let edit = word(words, "caret").and_then(|v| {
            let mut n = v.split(' ').map(|n| n.parse::<usize>().ok());
            Some((n.next()??, n.next()??))
        });
        if let (Some(id), Some((caret, anchor)), Some(text)) = (self.st.focus, edit, word(words, "text"))
            && text.is_char_boundary(caret)
            && text.is_char_boundary(anchor)
        {
            self.st.edit = Some((id, TextEdit { caret, anchor, ..TextEdit::new(text, false) }));
        }
    }

    /// Folds an event into the pending input. Needs no window, so tests can drive views.
    pub fn feed(&mut self, e: Event, mods: Mods) {
        let i = &mut self.input;
        i.mods = mods;
        match e {
            Event::Move { x, y } => (i.mouse, i.inside) = ((x, y), true),
            Event::Leave => i.inside = false,
            Event::Down { button, x, y, double } => {
                (i.mouse, i.inside) = ((x, y), true);
                match button {
                    Button::Left => (i.down, i.pressed, i.double) = (true, true, double),
                    Button::Right => i.right_pressed = true,
                    Button::Middle => i.middle_down = true,
                }
            }
            Event::Up { button, x, y } => {
                i.mouse = (x, y);
                match button {
                    Button::Left => (i.down, i.released) = (false, true),
                    Button::Middle => i.middle_down = false,
                    Button::Right => {}
                }
            }
            Event::Wheel { x, y, notches } => (i.mouse, i.wheel) = ((x, y), notches),
            Event::Key { vk } => i.keys.push(vk),
            Event::Char(c) => i.chars.push(c),
            Event::Focus(on) => i.focus_lost = !on,
            Event::CaptureLost => {
                (i.down, i.middle_down) = (false, false);
                self.st.active = None;
            }
            Event::Close => i.close_requested = true,
            Event::Resize | Event::Timer(_) | Event::Frame => {}
        }
    }

    pub fn frame(&mut self, buf: &mut Bitmap, scale: f32, hwnd: HWND) -> Requests {
        self.st.order.clear();
        let th = (self.theme)();
        match &mut self.behind {
            Some(b) => b.draw(&mut Canvas::new(buf), &th, scale),
            None => buf.px.fill(th.bg.0),
        }
        let mut ui = Ui {
            cv: Canvas::new(buf),
            input: &mut self.input,
            st: &mut self.st,
            req: Requests::default(),
            th,
            scale,
            hwnd,
        };
        self.view.frame(&mut ui);
        ui.finish();
        let req = ui.req;
        self.input.clear();
        req
    }
}

impl<V: View> Handler for Host<V> {
    fn event(&mut self, w: &Window, e: Event) {
        self.feed(e, Mods::now());
        self.input.frame = w.frame.get();
        let mut again_in = self.behind.as_mut().and_then(Behind::refresh);
        if e == Event::Timer(REDRAW_TIMER) {
            w.kill_timer(REDRAW_TIMER);
        }
        let closing = e == Event::Close;
        let passive = matches!(e, Event::Move { .. } | Event::Leave | Event::Resize | Event::Timer(_) | Event::Frame);
        let req = {
            let mut buf = w.buf.borrow_mut();
            if buf.w == 0 || buf.h == 0 {
                return;
            }
            let first = self.frame(&mut buf, w.scale(), w.hwnd);
            if passive || first.close {
                first
            } else {
                // The input may have changed what earlier widgets show, so draw again.
                let again = self.frame(&mut buf, w.scale(), w.hwnd);
                Requests {
                    close: again.close,
                    keep_open: first.keep_open,
                    title: again.title.or(first.title),
                    ..again
                }
            }
        };
        if let Some(t) = &req.title {
            w.set_title(t);
        }
        w.grab_keys.set(req.grab_keys);
        w.set_cursor(req.cursor.unwrap_or(IDC_ARROW));
        if let Some(b) = &self.behind {
            let th = (self.theme)();
            if e == Event::Resize {
                w.set_shadow(b.shadow(w.client(), &th, w.scale()));
            }
            let (alpha, lower, done) = b.appearance(th.motion, w.scale());
            w.appear(alpha, lower);
            if !done {
                again_in = Some(Duration::from_millis(10));
            }
        }
        w.invalidate_all();
        let next = [req.redraw_in, again_in].into_iter().flatten().min();
        SETTLED.set(next.is_none_or(|d| d > Duration::from_millis(100)));
        if let Some(d) = next {
            w.set_timer(REDRAW_TIMER, d.as_millis().max(1) as u32);
        }
        if req.close || (closing && !req.keep_open) {
            w.close();
        }
    }

    fn keep(&self) -> Option<Kept> {
        let mut k = self.view.keep()?;
        k.words.extend(self.st.scroll.iter().map(|(id, at)| ("scroll", format!("{id} {at}"))));
        k.words.extend(self.st.focus.map(|f| ("focus", f.to_string())));
        if let Some((_, e)) = self.st.edit.as_ref().filter(|e| self.st.focus == Some(e.0)) {
            k.words.extend([("caret", format!("{} {}", e.caret, e.anchor)), ("text", e.text.clone())]);
        }
        Some(k)
    }
}
