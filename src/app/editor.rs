//! The annotation editor.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::effects::{BACKDROPS, Effects, Tone};
use super::marks::{BoxKind, Doc, Mark, Shape, Turn};
use super::{Command, post, settings};
use crate::gfx::bitmap::scale_into;
use crate::gfx::canvas::Pt;
use crate::gfx::icons::Icon;
use crate::gfx::{Bitmap, Canvas, Color, Glass, Rect};
use crate::text;
use crate::ui::edit::TextEdit;
use crate::ui::theme::Theme;
use crate::ui::{Align, Look, Ui, View, caret_at, id, id_n};
use crate::win32::*;
use crate::window::{self, CAPTION};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Select,
    Rectangle,
    Ellipse,
    Line,
    Arrow,
    Pen,
    Marker,
    Text,
    Step,
    Blur,
    Pixelate,
    Crop,
}

/// Tool, icon, name, shortcut letter.
const TOOLS: [(Tool, Icon, &str, char); 12] = [
    (Tool::Select, Icon::Select, "Select", 'V'),
    (Tool::Arrow, Icon::Arrow, "Arrow", 'A'),
    (Tool::Rectangle, Icon::Rectangle, "Rectangle", 'R'),
    (Tool::Ellipse, Icon::Ellipse, "Ellipse", 'E'),
    (Tool::Line, Icon::Line, "Line", 'L'),
    (Tool::Pen, Icon::Pen, "Pen", 'P'),
    (Tool::Marker, Icon::Marker, "Highlighter", 'H'),
    (Tool::Text, Icon::Text, "Text", 'T'),
    (Tool::Step, Icon::Step, "Numbered step", 'N'),
    (Tool::Blur, Icon::Blur, "Blur", 'B'),
    (Tool::Pixelate, Icon::Pixelate, "Pixelate", 'X'),
    (Tool::Crop, Icon::Crop, "Crop", 'C'),
];

const COLORS: [(u32, &str); 8] = [
    (0xFF_3B30, "Red"),
    (0xFF_8A1F, "Orange"),
    (0xFF_CF3F, "Yellow"),
    (0x2F_B457, "Green"),
    (0x1E_88F0, "Blue"),
    (0xA8_4FD8, "Purple"),
    (0xFF_FFFF, "White"),
    (0x14_1414, "Black"),
];

type Setting = fn(&mut Effects) -> &mut i32;

/// Name, smallest and largest value, and where it is kept.
const ADJUST: [(&str, i32, i32, Setting); 5] = [
    ("Brightness", -100, 100, |e| &mut e.brightness),
    ("Contrast", -100, 100, |e| &mut e.contrast),
    ("Saturation", -100, 100, |e| &mut e.saturation),
    ("Sharpen", 0, 100, |e| &mut e.sharpen),
    ("Blur", 0, 30, |e| &mut e.blur),
];
const FRAME: [(&str, i32, i32, Setting); 4] = [
    ("Space around", 0, 200, |e| &mut e.padding),
    ("Rounded corners", 0, 80, |e| &mut e.corners),
    ("Shadow", 0, 100, |e| &mut e.shadow),
    ("Border", 0, 20, |e| &mut e.border),
];

/// The largest side a picture can be enlarged to, and the most pixels it may then have.
const MOST_SIDE: i32 = 16_384;
const MOST_PIXELS: i64 = if cfg!(test) { 2_000_000 } else { 100_000_000 };

/// How much memory undo and redo may each take. Turning or resizing keeps a whole picture.
const MOST_UNDO: usize = 400 << 20;

const SIZES: [f32; 4] = [2.5, 4.0, 6.5, 11.0];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Drag {
    None,
    /// Drawing the last mark.
    Create,
    Move { last: Pt, moved: bool },
    Handle { index: usize, moved: bool },
    Pan { last: (i32, i32) },
    Crop { from: Pt },
    /// Selecting inside the text being typed.
    Caret,
}

thread_local! {
    /// Finished saves waiting for their editor; no path means the save failed.
    static SAVED: RefCell<Vec<(HWND, Option<PathBuf>)>> = const { RefCell::new(Vec::new()) };
}

/// Tells an editor how its save went.
pub fn saved(editor: HWND, path: Option<&Path>) {
    SAVED.with_borrow_mut(|s| {
        s.retain(|(h, _)| window::is_open(*h));
        s.push((editor, path.map(Path::to_owned)));
    });
}

pub struct Editor {
    pub(super) doc: Doc,
    undo: Vec<Doc>,
    redo: Vec<Doc>,
    /// The image with its marks drawn in.
    pub(super) flat: Bitmap,
    tool: Tool,
    color: usize,
    size: usize,
    selected: Option<usize>,
    drag: Drag,
    typing: Option<TextEdit>,
    crop: Option<Rect>,
    pub(super) panel: bool,
    /// A slider is being dragged, which is one step to undo.
    adjusting: bool,
    /// The width being typed in the panel.
    width: String,
    path: Option<PathBuf>,
    /// Counts changes, to know whether what was saved is still what is shown.
    revision: u64,
    saved_revision: u64,
    saving: Option<u64>,
    asking_to_close: bool,
    close_when_saved: bool,

    /// What the canvas covers, and the part of it that nothing floats over.
    area: Rect,
    free: Rect,
    /// What floats over the canvas, and gets the pointer first.
    floats: Vec<Rect>,
    /// The picture out of focus, which fills the window behind it, and what it was made for.
    mood: Bitmap,
    mood_for: Option<(Arc<Bitmap>, bool, bool)>,
    /// Zoom, and image offset inside the canvas.
    zoom: f32,
    offset: (f32, f32),
    fit: bool,
    shown: Bitmap,
    shown_for: Option<(f32, (f32, f32))>,
    /// Physical pixels per point on the monitor, so marks look alike on every screen.
    unit: f32,
}

impl Editor {
    pub fn new(image: Arc<Bitmap>, path: Option<PathBuf>) -> Editor {
        Editor {
            flat: (*image).clone(),
            doc: Doc::new(image),
            undo: Vec::new(),
            redo: Vec::new(),
            tool: Tool::Arrow,
            color: 0,
            size: 1,
            selected: None,
            drag: Drag::None,
            typing: None,
            crop: None,
            panel: false,
            adjusting: false,
            width: String::new(),
            path,
            revision: 0,
            saved_revision: 0,
            saving: None,
            asking_to_close: false,
            close_when_saved: false,
            area: Rect::default(),
            free: Rect::default(),
            floats: Vec::new(),
            mood: Bitmap::default(),
            mood_for: None,
            zoom: 1.0,
            offset: (0.0, 0.0),
            fit: true,
            shown: Bitmap::default(),
            shown_for: None,
            unit: 1.0,
        }
    }

    fn dirty(&self) -> bool {
        self.revision != self.saved_revision
    }

    /// What has to be true between any two events.
    #[cfg(test)]
    pub(super) fn check(&self) {
        assert_eq!((self.flat.w, self.flat.h), (self.doc.base.w, self.doc.base.h));
        assert!(self.selected.is_none_or(|i| i < self.doc.marks.len()));
        assert!(self.typing.is_none() || self.selected.is_some());
    }

    /// Makes the stroke being drawn as long as after `n` more movements.
    #[cfg(test)]
    pub(super) fn scribble(&mut self, n: usize) {
        let Some(Mark { shape: Shape::Stroke { pts, .. }, .. }) = self.doc.marks.last_mut() else { panic!("no stroke") };
        pts.extend((0..n).map(|i| (400.0 + (i as f32 * 0.7).cos() * 300.0, 400.0 + (i as f32 * 0.71).sin() * 300.0)));
    }

    // ---- Changing the document ----

    fn touch(&mut self) {
        self.revision += 1;
        self.close_when_saved = false;
    }

    /// Remembers the current state before a change.
    fn checkpoint(&mut self) {
        self.undo.push(self.doc.snapshot());
        self.redo.clear();
        let mut total = 0;
        let mut next = None;
        let mut keep = 0;
        for d in self.undo.iter().rev().take(200) {
            total += d.weight(next.replace(d));
            if total > MOST_UNDO && keep > 0 {
                break;
            }
            keep += 1;
        }
        self.undo.drain(..self.undo.len() - keep);
    }

    fn refresh(&mut self, dirty: Rect) {
        let r = self.doc.compose(&mut self.flat, dirty);
        self.show(r);
    }

    /// Runs `f` on a mark and redraws everywhere it was and now is.
    fn alter(&mut self, i: usize, f: impl FnOnce(&mut Mark)) {
        let before = self.doc.marks[i].bounds();
        f(&mut self.doc.marks[i]);
        let after = self.doc.marks[i].bounds();
        self.touch();
        if before.intersects(&after) {
            return self.refresh(before.union(&after));
        }
        self.refresh(before);
        self.refresh(after);
    }

    fn replace_doc(&mut self, doc: Doc) {
        let resized = (doc.base.w, doc.base.h) != (self.doc.base.w, self.doc.base.h);
        self.doc = doc;
        if resized || self.flat.px.len() != self.doc.base.px.len() {
            self.flat = Bitmap::new(self.doc.base.w, self.doc.base.h, 0);
        }
        self.selected = None;
        self.crop = None;
        self.fit |= resized;
        self.shown_for = None;
        self.touch();
        self.refresh(self.doc.base.rect());
    }

    fn step_history(&mut self, back: bool) {
        self.finish_typing();
        let (from, to) = if back { (&mut self.undo, &mut self.redo) } else { (&mut self.redo, &mut self.undo) };
        if let Some(d) = from.pop() {
            to.push(self.doc.snapshot());
            self.replace_doc(d.restored());
        }
    }

    fn remove_selected(&mut self) {
        self.finish_drag();
        self.typing = None;
        if let Some(i) = self.selected.take() {
            self.checkpoint();
            let m = self.doc.marks.remove(i);
            self.touch();
            self.refresh(m.bounds());
        }
    }

    /// Takes back a mark that turned out to be nothing.
    fn discard_last(&mut self) {
        if let Some(m) = self.doc.marks.pop() {
            self.undo.pop();
            self.selected = None;
            self.refresh(m.bounds());
        }
    }

    /// Lets go of the mark being drawn or moved, before something else changes the marks.
    fn finish_drag(&mut self) {
        if !matches!(self.drag, Drag::Pan { .. }) {
            self.release();
        }
    }

    fn finish_typing(&mut self) {
        self.finish_drag();
        if self.typing.take().is_none() {
            return;
        }
        let Some(i) = self.selected else { return };
        if self.doc.marks[i].is_trivial() {
            let m = self.doc.marks.remove(i);
            self.selected = None;
            self.touch();
            self.refresh(m.bounds());
        }
    }

    fn apply_crop(&mut self) {
        self.finish_typing();
        let Some(r) = self.crop.take().map(|r| r.intersect(&self.doc.base.rect())) else { return };
        if r.w > 1 && r.h > 1 {
            self.checkpoint();
            let mut d = self.doc.clone();
            d.crop(r);
            self.replace_doc(d);
            self.fit = true;
        }
        self.tool = Tool::Select;
    }

    pub(super) fn set_effects(&mut self, fx: Effects) {
        self.finish_typing();
        if !std::mem::replace(&mut self.adjusting, true) {
            self.checkpoint();
        }
        let selected = self.selected;
        let mut d = self.doc.clone();
        d.set_effects(fx);
        self.replace_doc(d);
        self.selected = selected;
    }

    /// Changes the picture as a whole, in one step to undo.
    fn rework(&mut self, f: impl FnOnce(&mut Doc)) {
        self.finish_typing();
        self.checkpoint();
        let mut d = self.doc.clone();
        f(&mut d);
        self.replace_doc(d);
    }

    /// The image as it should be copied or saved.
    fn result(&mut self) -> Arc<Bitmap> {
        self.finish_typing();
        Arc::new(self.flat.clone())
    }

    fn save(&mut self, hwnd: HWND, choose: bool) {
        if self.saving.is_some() && !choose {
            return; // one at a time, also while the keys are held down
        }
        let image = self.result();
        self.saving = Some(self.revision);
        match self.path.clone().filter(|_| !choose) {
            Some(path) => post(Command::WriteImage { image, path, editor: hwnd }),
            None => {
                let suggested = self.path.clone().unwrap_or_else(|| settings().folder.join("edited.png"));
                post(Command::SaveAs { image, suggested, editor: hwnd });
            }
        }
    }

    // ---- Canvas geometry ----

    fn to_image(&self, (x, y): (i32, i32)) -> Pt {
        (
            ((x - self.area.x) as f32 + 0.5 - self.offset.0) / self.zoom,
            ((y - self.area.y) as f32 + 0.5 - self.offset.1) / self.zoom,
        )
    }

    fn to_window(&self, p: Pt) -> Pt {
        (
            self.area.x as f32 + self.offset.0 + p.0 * self.zoom,
            self.area.y as f32 + self.offset.1 + p.1 * self.zoom,
        )
    }

    /// Lays out the canvas, then keeps the image from being pushed out of sight. It can slide
    /// under the toolbars, but its edges stop where it would be hidden.
    fn arrange(&mut self, area: Rect, free: Rect) {
        self.free = free;
        if self.area != area {
            self.area = area;
            self.shown = Bitmap::new(area.w, area.h, 0);
            self.shown_for = None;
        }
        let (iw, ih) = (self.flat.w as f32, self.flat.h as f32);
        if self.fit {
            let margin = 12.0 * self.unit;
            self.zoom = ((free.w as f32 - margin) / iw).min((free.h as f32 - margin) / ih).clamp(0.02, 1.0);
        }
        let place = |off: f32, size: f32, start: i32, room: i32| {
            let (start, room) = (start as f32, room as f32);
            start + if size <= room { (room - size) / 2.0 } else { (off - start).clamp(room - size, 0.0) }.round()
        };
        self.offset = (
            place(self.offset.0, iw * self.zoom, free.x - area.x, free.w),
            place(self.offset.1, ih * self.zoom, free.y - area.y, free.h),
        );
    }

    /// Makes the backdrop anew when the window or the picture changed.
    fn set_mood(&mut self, area: Rect, t: &Theme) {
        let current = |(b, dark, clear): &(Arc<Bitmap>, bool, bool)| {
            Arc::ptr_eq(b, &self.doc.base) && (*dark, *clear) == (t.dark, t.clear)
        };
        // It can wait until a slider is let go; nobody watches it that closely.
        let good = |m: &(Arc<Bitmap>, bool, bool)| self.adjusting || current(m);
        if (self.mood.w, self.mood.h) == (area.w, area.h) && self.mood_for.as_ref().is_some_and(good) {
            return;
        }
        let (floor, ceil) = match (t.dark, t.clear) {
            (true, true) => (20.0, 48.0),
            (true, false) => (27.0, 27.0),
            (false, true) => (218.0, 243.0),
            (false, false) => (238.0, 238.0),
        };
        let chroma = if t.clear { 0.5 } else { 0.0 };
        let soft = Glass { floor, ceil, chroma, blur: 7.0, bend: 0.0, rim: 0.0 };
        let small = self.doc.base.resized((area.w / 12).max(2), (area.h / 12).max(2));
        self.mood = soft.pane(&small, small.rect(), 0.0, 1.0).resampled(area.w, area.h);
        self.mood_for = Some((self.doc.base.clone(), t.dark, t.clear));
        self.shown_for = None;
    }

    fn zoom_at(&mut self, at: (i32, i32), factor: f32) {
        let p = self.to_image(at);
        self.fit = false;
        self.zoom = (self.zoom * factor).clamp(0.05, 16.0);
        if (self.zoom - 1.0).abs() < 0.04 {
            self.zoom = 1.0;
        }
        self.offset = (
            (at.0 - self.area.x) as f32 - p.0 * self.zoom,
            (at.1 - self.area.y) as f32 - p.1 * self.zoom,
        );
    }

    /// Updates the scaled copy on the canvas for a changed part of the image.
    fn show(&mut self, changed: Rect) {
        if self.shown_for != Some((self.zoom, self.offset)) || changed.is_empty() {
            return; // redrawn in full on the next frame, or nothing to do
        }
        let (z, o) = (self.zoom, self.offset);
        let x0 = (changed.x as f32 * z + o.0).floor() as i32 - 1;
        let y0 = (changed.y as f32 * z + o.1).floor() as i32 - 1;
        let x1 = (changed.right() as f32 * z + o.0).ceil() as i32 + 1;
        let y1 = (changed.bottom() as f32 * z + o.1).ceil() as i32 + 1;
        self.rescale(Rect::new(x0, y0, x1 - x0, y1 - y0));
    }

    fn rescale(&mut self, view: Rect) {
        let step = 1.0 / self.zoom;
        let origin = (-self.offset.0 * step, -self.offset.1 * step);
        scale_into(&self.flat, &mut self.shown, origin, (step, step), view);
    }

    // ---- Pointer ----

    fn new_mark(&self, p: Pt) -> Option<Shape> {
        let boxed = |kind| Some(Shape::Box { kind, a: p, b: p });
        match self.tool {
            Tool::Rectangle => boxed(BoxKind::Rectangle),
            Tool::Ellipse => boxed(BoxKind::Ellipse),
            Tool::Blur => boxed(BoxKind::Blur),
            Tool::Pixelate => boxed(BoxKind::Pixelate),
            Tool::Line | Tool::Arrow => Some(Shape::Line { arrow: self.tool == Tool::Arrow, a: p, b: p }),
            Tool::Pen | Tool::Marker => Some(Shape::Stroke { marker: self.tool == Tool::Marker, pts: vec![p] }),
            Tool::Step => {
                let last = self.doc.marks.iter().filter_map(|m| match m.shape {
                    Shape::Step { n, .. } => Some(n),
                    _ => None,
                });
                Some(Shape::Step { at: p, n: last.max().unwrap_or(0) + 1 })
            }
            Tool::Text => Some(Shape::Text { at: p, text: String::new() }),
            Tool::Select | Tool::Crop => None,
        }
    }

    fn press(&mut self, at: (i32, i32), double: bool) {
        self.finish_drag();
        let p = self.to_image(at);
        let slack = 7.0 * self.unit / self.zoom;
        if let (Some(_), Some(i)) = (&self.typing, self.selected) {
            if self.doc.marks[i].hit(p, 0.0) {
                self.place_caret(p, false);
                self.drag = Drag::Caret;
                return;
            }
            self.finish_typing();
            if self.tool == Tool::Text {
                self.selected = None;
                return; // this click only ends the typing
            }
        }
        if self.tool == Tool::Crop {
            self.selected = None;
            self.crop = None;
            self.drag = Drag::Crop { from: p };
            return;
        }
        if let Some(m) = self.selected.map(|i| &self.doc.marks[i]) {
            let near = |h: &Pt| (h.0 - p.0).hypot(h.1 - p.1) <= slack * 1.3;
            if let Some(index) = m.handles().iter().position(near) {
                self.drag = Drag::Handle { index, moved: false };
                return;
            }
        }
        let hit = self.doc.marks.iter().rposition(|m| m.hit(p, slack));
        let is_text = |i: usize| matches!(self.doc.marks[i].shape, Shape::Text { .. });
        if let Some(i) = hit.filter(|&i| is_text(i) && (double || self.tool == Tool::Text)) {
            self.selected = Some(i);
            self.checkpoint();
            if let Shape::Text { text, .. } = &self.doc.marks[i].shape {
                self.typing = Some(TextEdit::new(text, true));
            }
            self.place_caret(p, false);
            self.drag = Drag::Caret;
            return;
        }
        if self.tool == Tool::Select || (hit.is_some() && hit == self.selected) {
            self.selected = hit;
            self.drag = if hit.is_some() { Drag::Move { last: p, moved: false } } else { Drag::Pan { last: at } };
            return;
        }
        if let Some(shape) = self.new_mark(p) {
            self.checkpoint();
            let mut m = Mark { shape, color: Color::rgb(COLORS[self.color].0), size: SIZES[self.size] * self.unit };
            if self.tool == Tool::Text {
                m.shift(0.0, -text::line_height(m.font()) as f32 / 2.0); // centre on the click
                self.typing = Some(TextEdit::new("", true));
            } else {
                self.drag = Drag::Create;
            }
            let b = m.bounds();
            self.doc.marks.push(m);
            self.selected = Some(self.doc.marks.len() - 1);
            self.touch();
            self.refresh(b);
        }
    }

    fn drag_to(&mut self, at: (i32, i32), shift: bool) {
        let p = self.to_image(at);
        match self.drag {
            Drag::None => {}
            Drag::Caret => self.place_caret(p, true),
            Drag::Pan { last } => {
                self.offset.0 += (at.0 - last.0) as f32;
                self.offset.1 += (at.1 - last.1) as f32;
                self.fit &= last == at;
                self.drag = Drag::Pan { last: at };
            }
            Drag::Crop { from } => {
                let (x0, x1) = (from.0.min(p.0).floor() as i32, from.0.max(p.0).ceil() as i32);
                let (y0, y1) = (from.1.min(p.1).floor() as i32, from.1.max(p.1).ceil() as i32);
                let r = Rect::new(x0, y0, x1 - x0, y1 - y0).intersect(&self.doc.base.rect());
                self.crop = (r.w > 2 && r.h > 2).then_some(r);
            }
            Drag::Create => {
                let Some(i) = self.doc.marks.len().checked_sub(1) else { return };
                if !shift && let Some(new) = self.doc.marks[i].lengthen(p) {
                    // Only the new end is drawn, however long the stroke is by now.
                    if !new.is_empty() {
                        self.touch();
                        self.refresh(new);
                    }
                    return;
                }
                self.alter(i, |m| match &mut m.shape {
                    Shape::Box { a, b, .. } => *b = if shift { square(*a, p) } else { p },
                    Shape::Line { a, b, .. } => *b = if shift { straight(*a, p) } else { p },
                    Shape::Stroke { pts, .. } => {
                        pts.truncate(1);
                        pts.push(straight(pts[0], p));
                    }
                    Shape::Step { at, .. } => *at = p,
                    Shape::Text { .. } => {}
                });
            }
            Drag::Move { last, moved } => {
                let (dx, dy) = (p.0 - last.0, p.1 - last.1);
                if let Some(i) = self.selected.filter(|_| (dx, dy) != (0.0, 0.0)) {
                    if !moved {
                        self.checkpoint();
                    }
                    self.alter(i, |m| m.shift(dx, dy));
                    self.drag = Drag::Move { last: p, moved: true };
                }
            }
            Drag::Handle { index, moved } => {
                let Some(i) = self.selected else { return };
                let handles = self.doc.marks[i].handles();
                if index >= handles.len() {
                    return;
                }
                if !moved {
                    self.checkpoint();
                }
                // Shift works relative to the opposite corner or end.
                let opposite = handles[(index + handles.len() / 2) % handles.len()];
                let p = match handles.len() {
                    4 if shift => square(opposite, p),
                    2 if shift => straight(opposite, p),
                    _ => p,
                };
                self.alter(i, |m| m.set_handle(index, p));
                self.drag = Drag::Handle { index, moved: true };
            }
        }
    }

    fn release(&mut self) {
        if std::mem::replace(&mut self.drag, Drag::None) == Drag::Create
            && self.doc.marks.last().is_some_and(Mark::is_trivial)
        {
            self.discard_last();
        }
    }

    // ---- Typing ----

    /// Pushes the edited text into its mark.
    fn sync_text(&mut self) {
        let (Some(e), Some(i)) = (&self.typing, self.selected) else { return };
        let s = e.text.clone();
        self.alter(i, |m| {
            if let Shape::Text { text, .. } = &mut m.shape {
                *text = s;
            }
        });
    }

    fn place_caret(&mut self, p: Pt, extend: bool) {
        let (Some(e), Some(i)) = (&mut self.typing, self.selected) else { return };
        let m = &self.doc.marks[i];
        let Shape::Text { at, .. } = m.shape else { return };
        let f = m.font();
        let line = ((p.1 - at.1) / text::line_height(f) as f32).max(0.0) as usize;
        let mut start = 0;
        for (n, l) in e.text.split('\n').enumerate() {
            if n == line || start + l.len() == e.text.len() {
                e.caret = start + caret_at(f, l, (p.0 - at.0) as i32);
                break;
            }
            start += l.len() + 1;
        }
        if !extend {
            e.anchor = e.caret;
        }
    }

    /// Window position and height of the caret at byte `i` of the text being typed.
    fn caret_pos(&self, m: &Mark, e: &TextEdit, i: usize) -> Option<(Pt, f32)> {
        let Shape::Text { at, .. } = m.shape else { return None };
        let f = m.font();
        let before = &e.text[..i];
        let line = before.matches('\n').count() as i32;
        let start = before.rfind('\n').map_or(0, |p| p + 1);
        let lh = text::line_height(f);
        let x = at.0.floor() + text::width(f, &before[start..]) as f32;
        let y = at.1.floor() + (line * lh) as f32;
        Some((self.to_window((x, y)), lh as f32 * self.zoom))
    }

    // ---- Keys ----

    fn keys(&mut self, ui: &mut Ui) {
        let m = ui.input.mods;
        if self.panel && ui.has_focus(id("width")) && !ui.input.keys.contains(&VK_ESCAPE) {
            return; // typing a number, not drawing
        }
        let on_slider = ADJUST.iter().chain(&FRAME).any(|s| ui.has_focus(id(s.0)));
        if let Some(e) = &mut self.typing {
            let before = e.clone();
            let hwnd = ui.hwnd;
            let mut done = false;
            ui.input.keys.retain(|&k| {
                done |= k == VK_ESCAPE || (k == VK_RETURN && m.ctrl);
                // Plain keys arrive again as characters, so only shortcuts go further.
                !done && !e.key(k, m, hwnd) && m.ctrl && !m.alt
            });
            for c in std::mem::take(&mut ui.input.chars) {
                if !m.ctrl || m.alt {
                    e.char(c);
                }
            }
            if e.text != before.text {
                self.sync_text();
            }
            if done {
                self.finish_typing();
            }
        }
        for k in std::mem::take(&mut ui.input.keys) {
            match k {
                0x5A if m.ctrl => self.step_history(!m.shift),
                0x59 if m.ctrl => self.step_history(false),
                0x53 if m.ctrl => self.save(ui.hwnd, m.shift),
                0x43 if m.ctrl => post(Command::CopyImage(self.result())),
                0x30 if m.ctrl => self.fit = true,
                0x31 if m.ctrl => {
                    let c = (self.free.x + self.free.w / 2, self.free.y + self.free.h / 2);
                    self.zoom_at(c, 1.0 / self.zoom);
                }
                VK_DELETE | VK_BACK => self.remove_selected(),
                VK_RETURN if self.crop.is_some() => self.apply_crop(),
                VK_ESCAPE => {
                    self.selected = None;
                    if self.crop.take().is_none() {
                        self.tool = Tool::Select;
                    }
                }
                VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN if on_slider => ui.input.keys.push(k),
                VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN if self.selected.is_some() => {
                    let d = if m.shift { 10.0 } else { 1.0 };
                    self.finish_drag();
                    let (dx, dy) = match k {
                        VK_LEFT => (-d, 0.0),
                        VK_RIGHT => (d, 0.0),
                        VK_UP => (0.0, -d),
                        _ => (0.0, d),
                    };
                    self.checkpoint();
                    if let Some(i) = self.selected {
                        self.alter(i, |m| m.shift(dx, dy));
                    }
                }
                _ if !m.ctrl && !m.alt => {
                    if let Some(t) = TOOLS.iter().find(|t| t.3 as i32 == k) {
                        self.choose(t.0);
                    } else if k == 'F' as i32 {
                        self.panel = !self.panel;
                    } else if k == VK_TAB || k == VK_SPACE || k == VK_RETURN {
                        ui.input.keys.push(k); // for the toolbar
                    }
                }
                _ => {}
            }
        }
    }

    fn choose(&mut self, t: Tool) {
        self.finish_typing();
        self.tool = t;
        self.selected = None;
        self.crop = None;
    }

    // ---- Drawing the window ----

    /// A pane of glass over the canvas. Returns the room inside it.
    fn float(&mut self, ui: &mut Ui, r: Rect, radius: f32, glass: Glass, pad: f32) -> Rect {
        ui.glass(r, radius, glass);
        self.floats.push(r);
        r.inset(ui.px(pad))
    }

    fn toolbar(&mut self, ui: &mut Ui, mut bar: Rect) {
        let t = ui.th;
        let (size, small, pad, between) = (ui.px(36.0), ui.px(2.0), 5.0, ui.px(8.0));
        let ends = 2 * ui.px(pad);
        let group = |n: i32| n * size + (n - 1) * small + ends;
        let all = group(TOOLS.len() as i32 + 1) + ui.px(11.0);
        let tools = bar.take_left(all);

        let save = ui.button_width(false, "Save");
        let r = bar.take_right(group(3) + ui.px(6.0) + save);
        let mut r = self.float(ui, r, 16.0, t.thin, pad);
        if ui.button(id("save"), r.take_right(save), None, "Save", Look::Primary) {
            self.save(ui.hwnd, false);
        }
        let outputs = [
            (Icon::Copy, "Copy image (Ctrl+C)", true), (Icon::Pin, "Pin on screen", true),
            (Icon::Save, "Save as… (Ctrl+Shift+S)", true),
        ];
        bar.take_right(between);
        let steps = [
            (Icon::Undo, "Undo (Ctrl+Z)", !self.undo.is_empty()), (Icon::Redo, "Redo (Ctrl+Y)", !self.redo.is_empty()),
        ];
        let history = bar.take_right(group(2));
        let history = self.float(ui, history, 16.0, t.thin, pad);
        for (mut r, actions) in [(history, &steps[..]), (r, &outputs[..])] {
            for &(icon, tip, enabled) in actions {
                let b = r.take_left(size);
                r.take_left(small);
                if ui.icon_button(id(tip), b, icon, tip, false, enabled) {
                    match icon {
                        Icon::Save => self.save(ui.hwnd, true),
                        Icon::Pin => post(Command::Pin { image: self.result(), at: None }),
                        Icon::Copy => post(Command::CopyImage(self.result())),
                        Icon::Undo => self.step_history(true),
                        _ => self.step_history(false),
                    }
                }
            }
        }

        let mut r = self.float(ui, tools, 16.0, t.thin, pad);
        for (tool, icon, name, key) in TOOLS {
            let b = r.take_left(size);
            r.take_left(small);
            if ui.icon_button(id(name), b, icon, &format!("{name} ({key})"), self.tool == tool, true) {
                self.choose(tool);
            }
        }
        r.take_left(ui.px(5.0));
        let line = r.take_left(1);
        ui.cv.fill(Rect::new(line.x, line.y + ui.px(8.0), 1, line.h - ui.px(16.0)), t.line);
        r.take_left(ui.px(5.0));
        if ui.icon_button(id("effects"), r.take_left(size), Icon::Effects, "Effects (F)", self.panel, true) {
            self.panel = !self.panel;
        }
    }

    fn options(&mut self, ui: &mut Ui, mut bar: Rect) {
        let t = ui.th;
        let small = ui.small();

        // Zoom, on the right.
        let zoom = format!("{} × {}    {:.0}%", self.flat.w, self.flat.h, self.zoom * 100.0);
        let (fit, w) = (ui.button_width(false, "Fit"), text::width(small, &zoom) + ui.px(1.0));
        let r = bar.take_right(w + fit + ui.px(24.0));
        let mut r = self.float(ui, r, 14.0, t.glass, 4.0);
        if ui.button(id("fit"), r.take_right(fit), None, "Fit", Look::Quiet) {
            self.fit = true;
        }
        r.take_left(ui.px(10.0));
        ui.label(&zoom, r, small, t.text, Align::Left);
        bar.take_right(ui.px(8.0));

        let mark = self.selected.map(|i| &self.doc.marks[i]);
        let effect = mark.map_or(matches!(self.tool, Tool::Blur | Tool::Pixelate), Mark::is_effect);
        let mark = mark.map(|m| (m.color, m.size));
        if mark.is_none() && matches!(self.tool, Tool::Crop | Tool::Select) {
            let hint = match self.tool {
                Tool::Crop => "Drag over the part to keep.",
                _ => "Click a mark to move or change it. Drag empty space to pan.",
            };
            let r = bar.take_left(text::width(small, hint) + ui.px(29.0));
            let r = self.float(ui, r, 14.0, t.glass, 14.0);
            return ui.label(hint, Rect::new(r.x, bar.y, r.w, bar.h), small, t.text, Align::Left);
        }
        let (dot, sizes) = (ui.px(28.0), ui.px(168.0));
        let colors = if effect { 0 } else { COLORS.len() as i32 * dot + ui.px(14.0) };
        let r = bar.take_left(colors + sizes + ui.px(8.0));
        let mut r = self.float(ui, r, 14.0, t.glass, 4.0);
        if !effect {
            r.take_left(ui.px(4.0));
            let current = mark.map_or(Color::rgb(COLORS[self.color].0), |m| m.0);
            for (i, (rgb, name)) in COLORS.into_iter().enumerate() {
                let cell = r.take_left(dot);
                let c = Color::rgb(rgb);
                let key = id_n("color", i as u64);
                let resp = ui.interact(key, cell);
                ui.tip(key, cell, name);
                let mid = (cell.x as f32 + cell.w as f32 / 2.0, cell.y as f32 + cell.h as f32 / 2.0);
                let s = ui.scale;
                ui.cv.circle(mid, 8.5 * s, c);
                ui.cv.ring(mid, 8.5 * s, 1.0, t.dim.alpha(150));
                if c == current {
                    ui.cv.ring(mid, 11.5 * s, 2.0 * s, t.text);
                } else if resp.hover || resp.focused {
                    ui.cv.ring(mid, 11.5 * s, 1.5 * s, t.dim);
                }
                if resp.clicked {
                    self.finish_drag();
                    self.color = i;
                    if let Some(k) = self.selected {
                        self.checkpoint();
                        self.alter(k, |m| m.color = c);
                    }
                }
            }
            r.take_left(ui.px(10.0));
        }
        let current = mark.map_or(self.size, |m| {
            let near = |s: &f32| ((s * self.unit - m.1).abs() * 100.0) as i32;
            (0..SIZES.len()).min_by_key(|&i| near(&SIZES[i])).unwrap_or(0)
        });
        if let Some(i) = ui.choice("size", r.take_left(sizes), &["S", "M", "L", "XL"], current) {
            self.finish_drag();
            self.size = i;
            if let Some(k) = self.selected {
                self.checkpoint();
                let size = SIZES[i] * self.unit;
                self.alter(k, |m| m.size = size);
            }
        }
    }

    /// The panel with everything that changes the picture as a whole.
    fn effects(&mut self, ui: &mut Ui, area: Rect) {
        let t = ui.th;
        self.float(ui, area, 20.0, t.glass, 0.0);
        let area = Rect::new(area.x, area.y + ui.px(6.0), area.w, area.h - ui.px(12.0));
        let old = self.doc.effects();
        let mut fx = old;
        ui.scroll(id("effects-scroll"), area, |ui, r| {
            let mut r = Rect::new(r.x + ui.px(16.0), r.y + ui.px(14.0), r.w - ui.px(34.0), r.h);
            let top = r.y;
            let heading = |ui: &mut Ui, r: &mut Rect, s: &str| {
                let line = r.take_top(ui.px(26.0));
                let f = ui.strong();
                ui.label(s, line, f, t.text, Align::Left);
            };
            let slider = |ui: &mut Ui, r: &mut Rect, (name, min, max, field): (&str, i32, i32, Setting), fx: &mut Effects| {
                let v = field(fx);
                let line = r.take_top(ui.px(20.0));
                let small = ui.small();
                ui.label(name, line, small, t.dim, Align::Left);
                ui.label(&v.to_string(), line, small, t.text, Align::Right);
                let track = r.take_top(ui.px(22.0));
                ui.slider(id(name), track, v, min, max);
                r.take_top(ui.px(4.0));
            };
            heading(ui, &mut r, "Picture");
            let mut row = r.take_top(ui.px(34.0));
            let turns = [
                (Icon::TurnLeft, "Turn left", Turn::Left), (Icon::TurnRight, "Turn right", Turn::Right),
                (Icon::Mirror, "Mirror", Turn::Mirror), (Icon::Flip, "Flip upside down", Turn::Flip),
            ];
            for (icon, name, how) in turns {
                let b = row.take_left(row.h);
                row.take_left(ui.px(4.0));
                if ui.icon_button(id(name), b, icon, name, false, true) {
                    self.rework(|d| d.turn(how));
                    fx = Effects::default();
                }
            }
            r.take_top(ui.px(8.0));
            let mut row = r.take_top(ui.px(34.0));
            let b = row.take_right(ui.button_width(false, "Resize"));
            let field = row.take_left(ui.px(72.0));
            let (w, h) = (self.doc.base.w, self.doc.base.h);
            let typing = ui.has_focus(id("width"));
            if !typing && self.width.parse() != Ok(w) && !ui.input.released {
                self.width = w.to_string();
            }
            let entered = typing && ui.input.take_key(VK_RETURN);
            ui.text_field(id("width"), field, &mut self.width);
            let wanted = self.width.trim().parse().unwrap_or(0).clamp(0, MOST_SIDE);
            let tall = (h as i64 * wanted as i64 + w as i64 / 2) / w as i64;
            let usable = wanted > 0
                && (1..=MOST_SIDE as i64).contains(&tall)
                && wanted as i64 * tall <= MOST_PIXELS.max(w as i64 * h as i64)
                && wanted != w;
            let small = ui.small();
            row.take_left(ui.px(8.0));
            ui.label(&if wanted > 0 { format!("× {tall}") } else { "wide".into() }, row, small, t.dim, Align::Left);
            if (ui.button(id("resize"), b, None, "Resize", Look::Normal) || entered) && usable {
                self.rework(|d| d.resize(wanted, tall as i32));
                self.width = wanted.to_string();
                fx = Effects::default();
            }

            r.take_top(ui.px(18.0));
            heading(ui, &mut r, "Colors");
            let row = r.take_top(ui.px(32.0));
            let at = Tone::ALL.iter().position(|&x| x == fx.tone).unwrap_or(0);
            if let Some(i) = ui.choice("tone", row, &["None", "Gray", "Sepia", "Invert"], at) {
                fx.tone = Tone::ALL[i];
            }
            r.take_top(ui.px(8.0));
            ADJUST.into_iter().for_each(|s| slider(ui, &mut r, s, &mut fx));

            r.take_top(ui.px(12.0));
            heading(ui, &mut r, "Frame");
            FRAME.into_iter().for_each(|s| slider(ui, &mut r, s, &mut fx));
            let line = r.take_top(ui.px(20.0));
            ui.label("Behind the picture", line, small, t.dim, Align::Left);
            r.take_top(ui.px(4.0));
            let mut row = r.take_top(ui.px(28.0));
            let step = row.w / BACKDROPS.len() as i32;
            for (i, (a, b, name)) in BACKDROPS.into_iter().enumerate() {
                let cell = row.take_left(step);
                let key = id_n("backdrop", i as u64);
                let resp = ui.interact(key, cell);
                ui.tip(key, cell, name);
                let d = ui.px(20.0);
                let at = Rect::new(cell.x + (cell.w - d) / 2, cell.y + (cell.h - d) / 2, d, d);
                for y in 0..d {
                    let c = Color::rgb(a).mix(Color::rgb(b), y as f32 / d as f32);
                    ui.cv.with_clip(Rect::new(at.x, at.y + y, d, 1), |cv| cv.squircle(at, 6.0 * ui.scale, c));
                }
                let ring = at.inset(-ui.px(3.0));
                if fx.backdrop == i {
                    ui.cv.squircle_stroke(ring, 9.0 * ui.scale, 2.0 * ui.scale, t.text);
                } else if resp.hover || resp.focused {
                    ui.cv.squircle_stroke(ring, 9.0 * ui.scale, 1.5 * ui.scale, t.dim);
                } else {
                    ui.cv.squircle_stroke(at, 6.0 * ui.scale, 1.0, t.dim.alpha(120));
                }
                if resp.clicked {
                    fx.backdrop = i;
                    if fx.inset() == 0 {
                        fx.padding = 48; // choosing one is asking to see it
                    }
                }
            }
            if fx != Effects::default() {
                r.take_top(ui.px(16.0));
                let row = r.take_top(ui.px(34.0));
                if ui.button(id("reset"), row, None, "Reset effects", Look::Normal) {
                    fx = Effects::default();
                }
            }
            r.y - top + ui.px(32.0)
        });
        if fx.shadow > 0 && old.shadow == 0 && fx.inset() == 0 {
            fx.padding = 48; // a shadow needs something to fall on
        }
        if fx != self.doc.effects() {
            self.set_effects(fx);
            self.adjusting = ui.input.down;
        }
    }

    fn canvas(&mut self, ui: &mut Ui, area: Rect, free: Rect, active: bool) {
        self.adjusting &= ui.input.down;
        self.set_mood(area, &ui.th);
        self.arrange(area, free);
        let floats = std::mem::take(&mut self.floats);
        if active {
            let i = ui.input.clone();
            let over = ui.hovered(area) && !floats.iter().any(|r| r.contains(i.mouse.0, i.mouse.1));
            if i.wheel != 0.0 && over {
                if i.mods.ctrl {
                    self.zoom_at(i.mouse, 1.2f32.powf(i.wheel));
                } else {
                    let d = i.wheel * 70.0 * self.unit;
                    self.offset = if i.mods.shift { (self.offset.0 + d, self.offset.1) } else { (self.offset.0, self.offset.1 + d) };
                    self.fit = false;
                }
            }
            if i.middle_down && over && self.drag == Drag::None {
                self.drag = Drag::Pan { last: i.mouse };
            }
            if i.pressed && over {
                self.press(i.mouse, i.double);
            }
            self.drag_to(i.mouse, i.mods.shift);
            if i.released || (!i.down && !i.middle_down) {
                self.release();
            }
            self.arrange(area, free);
            if over {
                let c = match (self.tool, self.drag) {
                    (_, Drag::Pan { .. } | Drag::Move { .. }) => IDC_SIZEALL,
                    (Tool::Select, _) => IDC_ARROW,
                    (Tool::Text, _) => IDC_IBEAM,
                    _ => IDC_CROSS,
                };
                ui.req.cursor.get_or_insert(c);
            }
        }

        let (x, y) = self.to_window((0.0, 0.0));
        let (w, h) = (self.flat.w as f32 * self.zoom, self.flat.h as f32 * self.zoom);
        let picture = Rect::new(x as i32, y as i32, w.ceil() as i32, h.ceil() as i32);
        if self.shown_for != Some((self.zoom, self.offset)) {
            self.shown.px.copy_from_slice(&self.mood.px);
            let s = ui.scale;
            let depth = Color::BLACK.alpha(if ui.th.dark { 130 } else { 60 });
            // Larger than the window, nobody sees its shadow.
            if picture.w < 2 * area.w && picture.h < 2 * area.h {
                let mut cv = Canvas::new(&mut self.shown);
                cv.squircle_shadow(picture.offset(-area.x, -area.y), 0.0, 22.0 * s, ui.px(6.0), depth);
            }
            self.shown_for = Some((self.zoom, self.offset));
            self.rescale(self.shown.rect());
        }
        ui.cv.blit(&self.shown, area.x, area.y);
        let old_clip = ui.cv.clip;
        ui.cv.clip = old_clip.intersect(&area);
        self.decorations(ui, picture);
        ui.cv.clip = old_clip;

        // The picture dissolves under the title bar.
        let (solid, soft) = (ui.px(34.0), ui.px(26.0));
        ui.cv.with_clip(Rect::new(area.x, area.y, area.w, solid), |cv| cv.blit(&self.mood, area.x, area.y));
        let strip = self.mood.crop(Rect::new(0, solid, area.w, soft));
        ui.cv.dissolve(&strip, area.x, area.y + solid, true);
    }

    /// Selection handles, the text caret and the crop frame: on screen, never in the image.
    fn decorations(&mut self, ui: &mut Ui, picture: Rect) {
        let t = ui.th;
        let s = ui.scale;
        if let Some(m) = self.selected.map(|i| &self.doc.marks[i]) {
            let handles = m.handles();
            if handles.is_empty() || self.typing.is_some() {
                let b = m.bounds();
                let (a, z) = (self.to_window((b.x as f32, b.y as f32)), self.to_window((b.right() as f32, b.bottom() as f32)));
                let r = Rect::new(a.0 as i32, a.1 as i32, (z.0 - a.0) as i32, (z.1 - a.1) as i32).inset(-ui.px(3.0));
                ui.cv.frame(r.inset(-1), 1, Color::BLACK.alpha(120));
                ui.cv.frame(r, 1, Color::WHITE);
            }
            if self.drag != Drag::Create {
                for h in handles {
                    let p = self.to_window(h);
                    ui.cv.circle(p, 6.0 * s, Color::rgb(0x1E_1A08));
                    ui.cv.circle(p, 4.5 * s, t.accent);
                }
            }
            if let Some(e) = &self.typing {
                let sel = e.selection();
                for (i, l) in e.text.split_inclusive('\n').scan(0, |n, l| {
                    *n += l.len();
                    Some((*n - l.len(), l))
                }) {
                    let (from, to) = (sel.start.max(i), sel.end.min(i + l.trim_end_matches('\n').len()));
                    if from < to
                        && let (Some((a, h)), Some((b, _))) = (self.caret_pos(m, e, from), self.caret_pos(m, e, to))
                    {
                        ui.cv.fill(Rect::new(a.0 as i32, a.1 as i32, (b.0 - a.0) as i32, h as i32), t.accent.alpha(100));
                    }
                }
                if let Some((p, h)) = self.caret_pos(m, e, e.caret) {
                    let r = Rect::new(p.0 as i32, p.1 as i32, ui.px(2.0), h as i32);
                    ui.cv.fill(r.inset(-1), Color::WHITE.alpha(200));
                    ui.cv.fill(r, Color::BLACK);
                }
            }
        }
        if let Some(c) = self.crop {
            let (a, z) = (self.to_window((c.x as f32, c.y as f32)), self.to_window((c.right() as f32, c.bottom() as f32)));
            let r = Rect::new(a.0 as i32, a.1 as i32, (z.0 - a.0) as i32, (z.1 - a.1) as i32);
            let shade = Color::BLACK.alpha(140);
            let p = picture;
            ui.cv.fill(Rect::new(p.x, p.y, p.w, r.y - p.y), shade);
            ui.cv.fill(Rect::new(p.x, r.bottom(), p.w, p.bottom() - r.bottom()), shade);
            ui.cv.fill(Rect::new(p.x, r.y, r.x - p.x, r.h), shade);
            ui.cv.fill(Rect::new(r.right(), r.y, p.right() - r.right(), r.h), shade);
            ui.cv.frame(r.inset(-ui.px(2.0)), ui.px(2.0), t.accent);
        }
        if let (Some(c), Drag::None) = (self.crop, self.drag) {
            let apply = format!("Crop to {} × {}", c.w, c.h);
            let (w1, w2) = (ui.button_width(false, &apply), ui.button_width(false, "Cancel"));
            let gap = ui.px(8.0);
            let w = w1 + w2 + 3 * gap;
            let free = self.free;
            let bar = Rect::new(free.x + (free.w - w) / 2, free.bottom() - ui.px(60.0), w, ui.px(50.0));
            self.float(ui, bar, 18.0, t.glass, 0.0);
            let mut row = bar.inset(gap);
            let b = row.take_left(w1);
            row.take_left(gap);
            if ui.button(id("apply-crop"), b, None, &apply, Look::Primary) {
                self.apply_crop();
            }
            if ui.button(id("cancel-crop"), row, None, "Cancel", Look::Normal) {
                self.crop = None;
            }
        }
    }

    /// The name of the file in the middle of the title bar, and whether it has changes.
    fn title(&mut self, ui: &mut Ui) {
        let t = ui.th;
        let (strong, small) = (ui.strong(), ui.small());
        let name = self.path.as_ref().and_then(|p| p.file_name());
        let name = name.map_or("Untitled".into(), |n| n.to_string_lossy().into_owned());
        let name = text::fit_middle(strong, &name, ui.screen().w / 2);
        let state = if self.saving.is_some() { "Saving…" } else if self.dirty() { "Edited" } else { "" };
        let (w, gap) = (text::width(strong, &name), ui.px(8.0));
        let more = if state.is_empty() { 0 } else { gap + text::width(small, state) };
        let mut r = Rect::new((ui.screen().w - w - more) / 2, 0, w + more + 2, ui.px(36.0));
        ui.label(&name, r.take_left(w + 1), strong, t.text, Align::Left);
        if !state.is_empty() {
            r.take_left(gap - 1);
            ui.label(state, r, small, t.dim, Align::Left);
        }
    }

    fn close_question(&mut self, ui: &mut Ui) {
        let t = ui.th;
        let all = ui.screen();
        ui.cv.fill(all, Color::BLACK.alpha(if t.dark { 120 } else { 70 }));
        let (w, h) = (ui.px(400.0), ui.px(148.0));
        let r = Rect::new((all.w - w) / 2, (all.h - h) / 2, w, h);
        ui.glass(r, 26.0, t.glass);
        let mut r = r.inset(ui.px(20.0));
        let (f, b) = (ui.font(text::Face::Strong, 16.0), ui.body());
        let line = r.take_top(ui.px(24.0));
        ui.label("Save your changes?", line, f, t.text, Align::Left);
        let line = r.take_top(ui.px(26.0));
        ui.label("Your changes are lost if you don't save.", line, b, t.dim, Align::Left);
        let mut row = r.take_bottom(ui.px(34.0));
        let gap = ui.px(8.0);
        let c = row.take_right(ui.button_width(false, "Save"));
        row.take_right(gap);
        if ui.button(id("ask-save"), c, None, "Save", Look::Primary) {
            self.asking_to_close = false;
            self.save(ui.hwnd, false);
            self.close_when_saved = true;
        }
        let c = row.take_right(ui.button_width(false, "Don't save"));
        row.take_right(gap);
        if ui.button(id("ask-discard"), c, None, "Don't save", Look::Danger) {
            ui.req.close = true;
        }
        let c = row.take_right(ui.button_width(false, "Keep editing"));
        if ui.button(id("ask-cancel"), c, None, "Keep editing", Look::Normal) || ui.input.take_key(VK_ESCAPE) {
            self.asking_to_close = false;
        }
    }

    fn collect_saves(&mut self, ui: &mut Ui) {
        let mine = SAVED.with_borrow_mut(|s| {
            let at = s.iter().position(|(h, _)| *h == ui.hwnd);
            at.map(|i| s.remove(i).1)
        });
        match mine {
            Some(Some(path)) => {
                if let Some(r) = self.saving.take() {
                    self.saved_revision = r;
                }
                self.path = Some(path);
                if self.close_when_saved && self.dirty() {
                    self.save(ui.hwnd, false); // what was saved is from before the latest change
                } else if self.close_when_saved {
                    ui.req.close = true;
                }
            }
            Some(None) => (self.saving, self.close_when_saved) = (None, false),
            None => {}
        }
    }
}

/// Moves `p` so that it makes a square with `a`.
fn square(a: Pt, p: Pt) -> Pt {
    let (dx, dy) = (p.0 - a.0, p.1 - a.1);
    let side = dx.abs().max(dy.abs());
    (a.0 + side.copysign(dx), a.1 + side.copysign(dy))
}

/// Turns the line from `a` to `p` to the nearest 45 degrees.
fn straight(a: Pt, p: Pt) -> Pt {
    let (dx, dy) = (p.0 - a.0, p.1 - a.1);
    let step = std::f32::consts::FRAC_PI_4;
    let angle = (dy.atan2(dx) / step).round() * step;
    let len = dx.hypot(dy);
    (a.0 + len * angle.cos(), a.1 + len * angle.sin())
}

impl View for Editor {
    fn frame(&mut self, ui: &mut Ui) {
        self.unit = ui.scale;
        self.collect_saves(ui);
        if ui.input.close_requested && self.dirty() {
            self.finish_typing();
            self.asking_to_close = true;
            ui.req.keep_open = true;
        }
        let all = ui.screen();
        let (margin, gap) = (ui.px(12.0), ui.px(8.0));
        let mut room = Rect::new(margin, ui.px(CAPTION), all.w - 2 * margin, all.h - ui.px(CAPTION) - margin);
        let bar = room.take_top(ui.px(46.0));
        room.take_top(gap);
        let options = room.take_top(ui.px(40.0));
        room.take_top(gap);

        // While the question is up, nothing behind it may react.
        let asking = self.asking_to_close;
        let held = asking.then(|| std::mem::take(ui.input));
        if !asking {
            self.keys(ui);
        }
        let mut side = Rect::default();
        if self.panel {
            side = room.take_right(ui.px(272.0));
            room.take_right(gap);
        }
        self.canvas(ui, all, room, !asking);
        if self.panel {
            self.effects(ui, side);
        }
        self.options(ui, options);
        self.toolbar(ui, bar);
        self.title(ui);
        if let Some(i) = held {
            *ui.input = i;
            self.close_question(ui);
        }
        ui.window_buttons();
        let name = self.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned());
        let star = if self.dirty() { "*" } else { "" };
        ui.req.title = Some(format!("{}{star} - PerfectPix", name.as_deref().unwrap_or("Untitled")));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::testing::screenshot_like;
    use crate::ui::{Host, theme};
    use crate::window::{Button, Event, Mods};

    const NONE: Mods = Mods { ctrl: false, shift: false, alt: false, win: false };
    const CTRL: Mods = Mods { ctrl: true, ..NONE };

    /// Where the contents of the effects panel begin.
    const PANEL: (i32, i32) = (900 - 12 - 272 + 16, 40 + 46 + 8 + 40 + 8 + 6 + 14);

    struct Bench {
        host: Host<Editor>,
        buf: Bitmap,
    }

    impl Bench {
        fn new() -> Bench {
            let image = Arc::new(screenshot_like(600, 300));
            let mut b = Bench {
                host: Host::new(Editor::new(image, None), || theme::DARK),
                buf: Bitmap::new(900, 760, 0),
            };
            b.send(Event::Resize, NONE);
            b
        }

        fn send(&mut self, e: Event, m: Mods) {
            self.host.feed(e, m);
            self.host.frame(&mut self.buf, 1.0, 1);
            self.host.frame(&mut self.buf, 1.0, 1);
        }

        fn ed(&self) -> &Editor {
            &self.host.view
        }

        fn at(&self, p: Pt) -> (i32, i32) {
            let q = self.ed().to_window(p);
            (q.0 as i32, q.1 as i32)
        }

        fn drag(&mut self, from: Pt, to: Pt) {
            let (a, b) = (self.at(from), self.at(to));
            let button = Button::Left;
            self.send(Event::Down { button, x: a.0, y: a.1, double: false }, NONE);
            self.send(Event::Move { x: (a.0 + b.0) / 2, y: (a.1 + b.1) / 2 }, NONE);
            self.send(Event::Move { x: b.0, y: b.1 }, NONE);
            self.send(Event::Up { button, x: b.0, y: b.1 }, NONE);
        }

        fn key(&mut self, vk: i32, m: Mods) {
            self.send(Event::Key { vk }, m);
        }

        fn letter(&mut self, c: char) {
            self.key(c as i32, NONE);
        }
    }

    #[test]
    fn draw_undo_and_redo_return_to_the_same_pixels() {
        let mut b = Bench::new();
        let clean = b.ed().flat.clone();
        for t in ['R', 'E', 'L', 'A', 'P', 'H', 'N', 'B', 'X'] {
            b.letter(t);
            b.drag((50.0, 40.0), (220.0, 160.0));
        }
        assert_eq!(b.ed().doc.marks.len(), 9);
        let marked = b.ed().flat.clone();
        assert!(marked != clean);
        (0..9).for_each(|_| b.key(0x5A, CTRL));
        assert!(b.ed().flat == clean && b.ed().undo.is_empty());
        (0..9).for_each(|_| b.key(0x59, CTRL));
        assert!(b.ed().flat == marked);
    }

    #[test]
    fn a_click_without_a_drag_leaves_nothing_behind() {
        let mut b = Bench::new();
        b.letter('R');
        b.drag((50.0, 40.0), (50.0, 40.0));
        assert!(b.ed().doc.marks.is_empty() && b.ed().undo.is_empty());
    }

    #[test]
    fn marks_can_be_selected_moved_and_deleted() {
        let mut b = Bench::new();
        b.letter('R');
        b.drag((50.0, 40.0), (150.0, 100.0));
        b.letter('V');
        b.drag((100.0, 40.0), (130.0, 60.0));
        let h = b.ed().doc.marks[0].handles();
        assert!((h[0].0 - 80.0).abs() < 1.5 && (h[0].1 - 60.0).abs() < 1.5, "{h:?}");
        b.key(VK_DELETE, NONE);
        assert!(b.ed().doc.marks.is_empty());
        assert!(b.ed().flat == *b.ed().doc.base);
    }

    #[test]
    fn typing_makes_text_and_empty_text_disappears() {
        let mut b = Bench::new();
        b.letter('T');
        b.drag((100.0, 100.0), (100.0, 100.0));
        "Hi R".chars().for_each(|c| b.send(Event::Char(c), NONE));
        b.key('R' as i32, NONE); // the key that comes with a character is not a shortcut
        b.key(VK_ESCAPE, NONE);
        assert!(matches!(&b.ed().doc.marks[0].shape, Shape::Text { text, .. } if text == "Hi R"));
        assert_eq!(b.ed().tool, Tool::Text);
        b.drag((300.0, 200.0), (300.0, 200.0));
        b.key(VK_ESCAPE, NONE);
        assert_eq!(b.ed().doc.marks.len(), 1);
    }

    #[test]
    fn crop_applies_and_undoes() {
        let mut b = Bench::new();
        let before = b.ed().flat.clone();
        b.letter('C');
        b.drag((100.0, 50.0), (300.0, 150.0));
        b.key(VK_RETURN, NONE);
        let f = &b.ed().flat;
        assert!((f.w - 200).abs() <= 2 && (f.h - 100).abs() <= 2, "{}x{}", f.w, f.h);
        b.key(0x5A, CTRL);
        assert!(b.ed().flat == before);
    }

    #[test]
    fn crop_applies_with_its_button_too() {
        let mut b = Bench::new();
        b.letter('C');
        b.drag((100.0, 50.0), (300.0, 150.0));
        let bar = *b.ed().floats.first().unwrap();
        let (button, x, y) = (Button::Left, bar.x + 40, bar.y + bar.h / 2);
        b.send(Event::Down { button, x, y, double: false }, NONE);
        b.send(Event::Up { button, x, y }, NONE);
        assert!((b.ed().flat.w - 200).abs() <= 2, "{}", b.ed().flat.w);
    }

    #[test]
    fn what_floats_over_the_picture_keeps_the_pointer_from_it() {
        let mut b = Bench::new();
        b.letter('R');
        b.key('1' as i32, CTRL);
        for r in b.ed().floats.clone() {
            let (button, x, y) = (Button::Left, r.x + 2, r.y + r.h / 2);
            b.send(Event::Down { button, x, y, double: false }, NONE);
            b.send(Event::Move { x: x + 60, y: y + 200 }, NONE);
            b.send(Event::Up { button, x: x + 60, y: y + 200 }, NONE);
        }
        assert!(b.ed().floats.len() >= 4 && b.ed().doc.marks.is_empty());
    }

    #[test]
    fn effects_undo_in_one_step_and_keep_marks_on_the_picture() {
        let mut b = Bench::new();
        b.letter('R');
        b.drag((50.0, 40.0), (150.0, 100.0));
        let before = b.ed().flat.clone();
        let mark = b.ed().doc.marks[0].handles()[0];
        b.letter('F');
        assert!(b.ed().panel);
        // Drag the first slider of the frame, in several steps.
        let (x, y) = (PANEL.0 + 40, PANEL.1 + 26 + 34 + 8 + 34 + 18 + 26 + 32 + 8 + 5 * 46 + 12 + 26 + 20 + 11);
        let button = Button::Left;
        b.send(Event::Down { button, x, y, double: false }, NONE);
        b.send(Event::Move { x: x + 30, y }, NONE);
        b.send(Event::Move { x: x + 60, y }, NONE);
        b.send(Event::Up { button, x: x + 60, y }, NONE);
        let pad = b.ed().doc.effects().padding;
        assert!(pad > 0, "{:?}", b.ed().doc.effects());
        assert_eq!(b.ed().flat.w, 600 + 2 * pad);
        assert_eq!(b.ed().doc.marks[0].handles()[0], (mark.0 + pad as f32, mark.1 + pad as f32));
        assert_eq!(b.ed().undo.len(), 2);
        b.key(0x5A, CTRL);
        assert!(b.ed().flat == before);
        b.key(0x59, CTRL);
        assert_eq!(b.ed().flat.w, 600 + 2 * pad);
    }

    #[test]
    fn a_width_can_be_typed() {
        let mut b = Bench::new();
        b.letter('F');
        let (x, y) = (PANEL.0 + 20, PANEL.1 + 26 + 34 + 8 + 17);
        let button = Button::Left;
        b.send(Event::Down { button, x, y, double: true }, NONE);
        b.send(Event::Up { button, x, y }, NONE);
        b.key(VK_BACK, NONE);
        "300".chars().for_each(|c| b.send(Event::Char(c), NONE));
        assert_eq!(b.ed().width, "300");
        b.key(VK_RETURN, NONE);
        assert_eq!((b.ed().flat.w, b.ed().flat.h), (300, 150));
    }

    #[test]
    fn closing_asks_only_when_there_is_something_to_lose() {
        let mut b = Bench::new();
        b.host.feed(Event::Close, NONE);
        assert!(!b.host.frame(&mut b.buf, 1.0, 1).keep_open);
        b.drag((50.0, 40.0), (150.0, 100.0));
        b.host.feed(Event::Close, NONE);
        assert!(b.host.frame(&mut b.buf, 1.0, 1).keep_open);
        assert!(b.ed().asking_to_close);
        let marks = b.ed().doc.marks.len();
        b.drag((50.0, 40.0), (150.0, 100.0));
        assert_eq!(b.ed().doc.marks.len(), marks, "the canvas must not react behind the question");
    }

    #[test]
    fn the_canvas_shows_exactly_what_a_fresh_render_would() {
        let mut b = Bench::new();
        for t in ['B', 'A', 'H'] {
            b.letter(t);
            b.drag((80.0, 60.0), (260.0, 180.0));
        }
        let partial = b.ed().shown.clone();
        b.host.view.shown_for = None;
        b.send(Event::Resize, NONE);
        assert!(b.ed().shown == partial);
    }
}
