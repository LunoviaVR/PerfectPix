//! Images pinned on top of other windows. Drag to move, wheel to zoom, Ctrl and wheel to
//! fade, double-click to close, right-click for the rest.

use std::sync::Arc;

use super::popup::Item;
use super::{Command, post, settings};
use crate::capture;
use crate::gfx::icons::Icon;
use crate::gfx::{Bitmap, Canvas, Color, Rect};
use crate::sys;
use crate::ui::word;
use crate::win32::*;
use crate::window::{self, Button, Event, Handler, Kept, Mods, Options, Window};

/// How far a pin can fade.
const LEAST_ALPHA: f32 = 0.2;

struct Pin {
    image: Arc<Bitmap>,
    zoom: f32,
    alpha: f32,
    /// Pointer offset inside the window while dragging.
    grip: Option<(i32, i32)>,
}

pub fn open(image: Arc<Bitmap>, at: Option<(i32, i32)>) {
    let (cx, cy) = at.unwrap_or_else(capture::cursor_pos);
    let m = capture::monitor_at(cx, cy);
    let (w, h) = (image.w.max(1), image.h.max(1));
    // Images opened from a file start small enough to leave room around them.
    let zoom = if at.is_some() {
        1.0
    } else {
        (m.work.w as f32 * 0.6 / w as f32).min(m.work.h as f32 * 0.6 / h as f32).min(1.0)
    };
    let zoom = zoom.min(most_zoom(&image));
    let size = scaled(&image, zoom);
    let pos = at.unwrap_or((m.work.x + (m.work.w - size.0) / 2, m.work.y + (m.work.h - size.1) / 2));
    if let Some(h) = create(Pin { image, zoom, alpha: 1.0, grip: None }, pos, size) {
        window::show_front(h);
    }
}

/// Opens a pin of another version of the program again, without showing it.
pub fn restore(image: Arc<Bitmap>, r: Rect, words: &[(String, String)]) -> Option<HWND> {
    let number = |name| word(words, name).and_then(|v| v.parse::<f32>().ok()).filter(|v| v.is_finite());
    let zoom = number("zoom").unwrap_or(1.0).clamp(0.0, most_zoom(&image));
    let alpha = number("alpha").unwrap_or(1.0).clamp(LEAST_ALPHA, 1.0);
    create(Pin { image, zoom, alpha, grip: None }, (r.x, r.y), (r.w, r.h))
}

fn create(pin: Pin, pos: (i32, i32), size: (i32, i32)) -> Option<HWND> {
    let options = Options {
        title: "Pinned image",
        style: WS_POPUP,
        ex_style: WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED,
        pos: Some(pos),
        size,
        exact: true,
        ..Options::default()
    };
    let alpha = pin.alpha;
    let h = window::open(options, |w| {
        w.set_cursor(IDC_SIZEALL);
        Box::new(pin)
    })?;
    set_alpha(h, alpha);
    sys::style_popup(h, crate::ui::theme::ACCENT);
    Some(h)
}

/// Every pixel of the window takes memory, and Windows draws none larger than a certain size.
fn most_zoom(b: &Bitmap) -> f32 {
    const MOST_PIXELS: f32 = 40e6;
    const MOST_SIDE: f32 = 16_000.0;
    let (w, h) = (b.w.max(1) as f32, b.h.max(1) as f32);
    (MOST_PIXELS / w / h).sqrt().min(MOST_SIDE / w.max(h)).min(8.0)
}

fn scaled(b: &Bitmap, zoom: f32) -> (i32, i32) {
    (((b.w as f32 * zoom).round() as i32).max(16), ((b.h as f32 * zoom).round() as i32).max(16))
}

fn set_alpha(h: HWND, a: f32) {
    unsafe { SetLayeredWindowAttributes(h, 0, (a * 255.0) as u8, 2) };
}

impl Pin {
    /// Zooms so that the point under the pointer stays where it is.
    fn zoom_at(&mut self, w: &Window, x: i32, y: i32, notches: f32) {
        let old = self.zoom;
        let most = most_zoom(&self.image);
        let least = 24.0 / self.image.w.min(self.image.h).max(1) as f32;
        self.zoom = (old * 1.12f32.powf(notches)).clamp(least.min(1.0).min(most), most);
        if (self.zoom - 1.0).abs() < 0.05 && most >= 1.0 {
            self.zoom = 1.0;
        }
        let r = w.screen_rect();
        let (nw, nh) = scaled(&self.image, self.zoom);
        let shift = |p: i32, old: i32, new: i32| p - (p as f32 * new as f32 / old.max(1) as f32) as i32;
        w.place(Rect::new(r.x + shift(x, r.w, nw), r.y + shift(y, r.h, nh), nw, nh));
    }

    fn menu(&self, h: HWND) {
        let image = || self.image.clone();
        post(Command::ShowMenu(vec![
            Item::new(Icon::Copy, "Copy image", Command::CopyImage(image())),
            Item::new(Icon::Pen, "Edit", Command::Edit { image: image(), path: None }),
            Item::new(Icon::Save, "Save as…", Command::SaveAs {
                image: image(),
                suggested: settings().folder.join("pinned.png"),
                editor: h,
            }),
            Item::separator(),
            Item::new(Icon::Close, "Close", Command::CloseWindow(h)),
        ]));
    }
}

impl Handler for Pin {
    fn keep(&self) -> Option<Kept> {
        let words = vec![("zoom", self.zoom.to_string()), ("alpha", self.alpha.to_string())];
        Some(Kept { kind: "pin", words, image: Some(self.image.clone()) })
    }

    fn event(&mut self, w: &Window, e: Event) {
        let mods = Mods::now();
        match e {
            Event::Resize => {
                let mut buf = w.buf.borrow_mut();
                let r = buf.rect();
                let mut cv = Canvas::new(&mut buf);
                cv.blit_scaled(&self.image, r);
                cv.frame(r, 1, Color::BLACK.alpha(60));
                drop(buf);
                w.invalidate_all();
            }
            Event::Down { button: Button::Left, double: true, .. }
            | Event::Up { button: Button::Middle, .. }
            | Event::Key { vk: VK_ESCAPE }
            | Event::Close => w.close(),
            Event::Down { button: Button::Left, x, y, .. } => self.grip = Some((x, y)),
            Event::Up { button: Button::Left, .. } | Event::CaptureLost => self.grip = None,
            Event::Up { button: Button::Right, .. } => self.menu(w.hwnd),
            Event::Move { .. } => {
                if let Some((gx, gy)) = self.grip {
                    let (x, y) = capture::cursor_pos();
                    let r = w.screen_rect();
                    w.place(Rect::new(x - gx, y - gy, r.w, r.h));
                }
            }
            Event::Wheel { notches, .. } if mods.ctrl => {
                self.alpha = (self.alpha + notches * 0.08).clamp(LEAST_ALPHA, 1.0);
                set_alpha(w.hwnd, self.alpha);
            }
            Event::Wheel { x, y, notches } => self.zoom_at(w, x, y, notches),
            Event::Key { vk } => {
                let r = w.screen_rect();
                let step = if mods.shift { 10 } else { 1 };
                match vk {
                    0x43 if mods.ctrl => post(Command::CopyImage(self.image.clone())),
                    VK_LEFT => w.place(r.offset(-step, 0)),
                    VK_RIGHT => w.place(r.offset(step, 0)),
                    VK_UP => w.place(r.offset(0, -step)),
                    VK_DOWN => w.place(r.offset(0, step)),
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_pin_gets_too_large() {
        for (w, h) in [(1, 1), (300, 200), (6400, 1544), (1200, 60_000), (16_384, 16_384), (60_000, 1)] {
            let b = Bitmap { w, h, px: Vec::new() };
            let (zw, zh) = scaled(&b, most_zoom(&b));
            assert!(zw as i64 * zh as i64 <= 41_000_000 && zw.max(zh) <= 16_001, "{w}x{h} became {zw}x{zh}");
        }
        assert_eq!(most_zoom(&Bitmap { w: 300, h: 200, px: Vec::new() }), 8.0);
    }
}
