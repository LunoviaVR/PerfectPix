//! Annotations: what they are, how they are drawn, and how they are picked up and moved.
//! All positions are in image pixels.

use std::sync::Arc;

use super::effects::Effects;
use crate::gfx::canvas::{Pt, polyline_bounds, segment_dist};
use crate::gfx::bitmap::par_chunks;
use crate::gfx::{Bitmap, Canvas, Color, Rect};
use crate::text::{self, Face, Font};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoxKind {
    Rectangle,
    Ellipse,
    Blur,
    Pixelate,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    Box { kind: BoxKind, a: Pt, b: Pt },
    Line { arrow: bool, a: Pt, b: Pt },
    Stroke { marker: bool, pts: Vec<Pt> },
    Text { at: Pt, text: String },
    Step { at: Pt, n: u32 },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub shape: Shape,
    pub color: Color,
    /// Line width; everything else about a mark's scale follows from it.
    pub size: f32,
}

impl Mark {
    pub fn font(&self) -> Font {
        Font::new(Face::Strong, (self.size * 6.0 + 3.0).min(800.0))
    }

    fn step_radius(&self) -> f32 {
        self.size * 2.6 + 6.0
    }

    fn marker_width(&self) -> f32 {
        self.size * 4.0 + 4.0
    }

    /// Whether it changes the pixels under it instead of painting over them.
    pub fn is_effect(&self) -> bool {
        matches!(self.shape, Shape::Box { kind: BoxKind::Blur | BoxKind::Pixelate, .. })
    }

    /// Everything the mark may touch.
    pub fn bounds(&self) -> Rect {
        match &self.shape {
            Shape::Box { a, b, .. } if self.is_effect() => pixel_box(*a, *b),
            Shape::Box { a, b, .. } => polyline_bounds(&[*a, *b], self.size / 2.0),
            Shape::Line { arrow, a, b } => {
                let reach = if *arrow { self.head().max(self.size) } else { self.size };
                polyline_bounds(&[*a, *b], reach)
            }
            Shape::Stroke { marker, pts } => {
                polyline_bounds(pts, if *marker { self.marker_width() } else { self.size } / 2.0)
            }
            Shape::Text { at, text } => {
                let f = self.font();
                let w = text.split('\n').map(|l| text::width(f, l)).max().unwrap_or(0);
                let h = text::line_height(f) * text.split('\n').count() as i32;
                Rect::new(at.0 as i32, at.1 as i32, w.max(f.px / 3), h).inset(-4)
            }
            Shape::Step { at, .. } => polyline_bounds(&[*at], self.step_radius()),
        }
    }

    /// Adds a point to a stroke. Returns where that shows, or `None` for other shapes.
    pub fn lengthen(&mut self, p: Pt) -> Option<Rect> {
        let reach = if matches!(self.shape, Shape::Stroke { marker: true, .. }) { self.marker_width() } else { self.size };
        let Shape::Stroke { pts, .. } = &mut self.shape else { return None };
        let last = *pts.last()?;
        if (last.0 - p.0).hypot(last.1 - p.1) < 1.5 {
            return Some(Rect::default());
        }
        pts.push(p);
        Some(polyline_bounds(&[last, p], reach / 2.0))
    }

    /// Length of an arrow's head.
    fn head(&self) -> f32 {
        self.size * 3.4 + 5.0
    }

    pub fn draw(&self, flat: &mut Bitmap, clip: Rect) {
        let (c, t) = (self.color, self.size);
        match &self.shape {
            Shape::Box { kind: BoxKind::Blur, a, b } => flat.blur_rect(pixel_box(*a, *b), (t * 3.0) as i32),
            Shape::Box { kind: BoxKind::Pixelate, a, b } => {
                flat.pixelate_rect(pixel_box(*a, *b), (t * 2.2 + 2.0) as i32);
            }
            Shape::Box { kind: BoxKind::Rectangle, a, b } => {
                let r = polyline_bounds(&[*a, *b], t / 2.0).inset(1);
                Canvas::clipped(flat, clip).round_rect_stroke(r, t * 0.8, t, c);
            }
            Shape::Box { kind: BoxKind::Ellipse, a, b } => {
                let b = (a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1));
                Canvas::clipped(flat, clip).ellipse(b, Some(t), c);
            }
            Shape::Line { arrow, a, b } => {
                let mut cv = Canvas::clipped(flat, clip);
                let len = (b.0 - a.0).hypot(b.1 - a.1);
                if !arrow || len < 1.0 {
                    return cv.line(*a, *b, t, c);
                }
                let h = self.head().min(len);
                let (ux, uy) = ((b.0 - a.0) / len, (b.1 - a.1) / len);
                let base = (b.0 - ux * h, b.1 - uy * h);
                let half = h * 0.52;
                // The shaft stops inside the head, so its round end never pokes out.
                cv.line(*a, (b.0 - ux * h * 0.8, b.1 - uy * h * 0.8), t, c);
                cv.convex(&[(base.0 - uy * half, base.1 + ux * half), *b, (base.0 + uy * half, base.1 - ux * half)], c);
            }
            Shape::Stroke { marker: true, pts } => {
                Canvas::clipped(flat, clip).polyline(pts, self.marker_width(), c.alpha(105));
            }
            Shape::Stroke { marker: false, pts } => Canvas::clipped(flat, clip).polyline(pts, t, c),
            Shape::Text { at, text } => {
                let f = self.font();
                let h = text::line_height(f);
                let mut cv = Canvas::clipped(flat, clip);
                for (i, l) in text.split('\n').enumerate() {
                    text::draw(&mut cv, f, l, at.0 as i32, (at.1 as i32).saturating_add(i as i32 * h), c);
                }
            }
            Shape::Step { at, n } => {
                let r = self.step_radius();
                let mut cv = Canvas::clipped(flat, clip);
                cv.circle(*at, r, c);
                let s = n.to_string();
                let f = Font::new(Face::Strong, r * if s.len() > 2 { 0.85 } else { 1.15 });
                let (w, h) = (text::width(f, &s), text::line_height(f));
                text::draw(&mut cv, f, &s, (at.0 - w as f32 / 2.0).round() as i32, (at.1 - h as f32 / 2.0).round() as i32, c.ink());
            }
        }
    }

    /// Whether `p` is on the mark, give or take `slack` pixels.
    pub fn hit(&self, p: Pt, slack: f32) -> bool {
        let near = self.size / 2.0 + slack;
        match &self.shape {
            Shape::Box { kind: BoxKind::Rectangle, a, b } => {
                let c = [*a, (b.0, a.1), *b, (a.0, b.1)];
                (0..4).any(|i| segment_dist(p, c[i], c[(i + 1) % 4]) <= near)
            }
            Shape::Box { kind: BoxKind::Ellipse, a, b } => {
                let (rx, ry) = (((b.0 - a.0) / 2.0).abs().max(1.0), ((b.1 - a.1) / 2.0).abs().max(1.0));
                let (dx, dy) = ((p.0 - (a.0 + b.0) / 2.0) / rx, (p.1 - (a.1 + b.1) / 2.0) / ry);
                (dx.hypot(dy) - 1.0).abs() * rx.min(ry) <= near
            }
            Shape::Line { a, b, .. } => segment_dist(p, *a, *b) <= near,
            Shape::Stroke { marker, pts } => {
                let near = if *marker { self.marker_width() / 2.0 } else { near };
                pts.windows(2).any(|s| segment_dist(p, s[0], s[1]) <= near)
                    || pts.first().is_some_and(|q| segment_dist(p, *q, *q) <= near)
            }
            Shape::Step { at, .. } => (p.0 - at.0).hypot(p.1 - at.1) <= self.step_radius() + slack,
            _ => self.bounds().contains(p.0 as i32, p.1 as i32),
        }
    }

    /// Draggable points that reshape the mark.
    pub fn handles(&self) -> Vec<Pt> {
        match &self.shape {
            Shape::Box { a, b, .. } => vec![*a, (b.0, a.1), *b, (a.0, b.1)],
            Shape::Line { a, b, .. } => vec![*a, *b],
            _ => Vec::new(),
        }
    }

    pub fn set_handle(&mut self, i: usize, p: Pt) {
        match &mut self.shape {
            Shape::Box { a, b, .. } => match i {
                0 => *a = p,
                1 => (b.0, a.1) = p,
                2 => *b = p,
                _ => (a.0, b.1) = p,
            },
            Shape::Line { a, b, .. } => *(if i == 0 { a } else { b }) = p,
            _ => {}
        }
    }

    fn each_point(&mut self, f: impl Fn(Pt) -> Pt) {
        let go = |p: &mut Pt| *p = f(*p);
        match &mut self.shape {
            Shape::Box { a, b, .. } | Shape::Line { a, b, .. } => {
                go(a);
                go(b);
            }
            Shape::Stroke { pts, .. } => pts.iter_mut().for_each(go),
            Shape::Text { at, .. } | Shape::Step { at, .. } => go(at),
        }
    }

    pub fn shift(&mut self, dx: f32, dy: f32) {
        self.each_point(|p| (p.0 + dx, p.1 + dy));
    }

    /// Follows the picture when it is turned or mirrored. Text stays readable.
    fn follow(&mut self, f: impl Fn(Pt) -> Pt) {
        if matches!(self.shape, Shape::Text { .. }) {
            let b = self.bounds();
            let middle = (b.x as f32 + b.w as f32 / 2.0, b.y as f32 + b.h as f32 / 2.0);
            let to = f(middle);
            return self.shift(to.0 - middle.0, to.1 - middle.1);
        }
        self.each_point(f);
    }

    /// Too small to have been meant.
    pub fn is_trivial(&self) -> bool {
        match &self.shape {
            Shape::Box { a, b, .. } => (a.0 - b.0).abs() < 3.0 || (a.1 - b.1).abs() < 3.0,
            Shape::Line { a, b, .. } => (a.0 - b.0).hypot(a.1 - b.1) < 4.0,
            Shape::Text { text, .. } => text.trim().is_empty(),
            _ => false,
        }
    }
}

/// Whole pixels between two corners.
fn pixel_box(a: Pt, b: Pt) -> Rect {
    let (x, y) = (a.0.min(b.0).round() as i32, a.1.min(b.1).round() as i32);
    Rect::new(x, y, a.0.max(b.0).round() as i32 - x, a.1.max(b.1).round() as i32 - y)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    Left,
    Right,
    /// Left and right swap places.
    Mirror,
    /// Top and bottom swap places.
    Flip,
}

/// An image with its annotations. Cheap to clone, which is how undo works.
#[derive(Clone)]
pub struct Doc {
    source: Arc<Bitmap>,
    fx: Effects,
    /// The source with its effects: what the marks are drawn on.
    pub base: Arc<Bitmap>,
    pub marks: Vec<Mark>,
}

impl Doc {
    pub fn new(image: Arc<Bitmap>) -> Doc {
        Doc { source: image.clone(), fx: Effects::default(), base: image, marks: Vec::new() }
    }

    pub fn effects(&self) -> Effects {
        self.fx
    }

    /// About how many bytes it takes to keep this next to `other`.
    pub fn weight(&self, other: Option<&Doc>) -> usize {
        let shared = other.is_some_and(|o| Arc::ptr_eq(&o.source, &self.source));
        let marks = self.marks.iter().map(|m| {
            size_of::<Mark>() + match &m.shape {
                Shape::Stroke { pts, .. } => pts.len() * size_of::<Pt>(),
                Shape::Text { text, .. } => text.len(),
                _ => 0,
            }
        });
        marks.sum::<usize>() + if shared { 0 } else { self.source.px.len() * 4 }
    }

    /// Changes the effects, and moves the marks along with the picture.
    pub fn set_effects(&mut self, fx: Effects) {
        let d = (fx.inset() - self.fx.inset()) as f32;
        self.marks.iter_mut().for_each(|m| m.shift(d, d));
        self.fx = fx;
        self.base = fx.render(&self.source);
    }

    /// A copy for the undo list. Pictures with effects are large and quick to make again,
    /// so they are left out.
    pub fn snapshot(&self) -> Doc {
        let base = if self.fx.is_plain() { self.source.clone() } else { Arc::default() };
        Doc { base, ..self.clone() }
    }

    /// Makes a snapshot whole again.
    pub fn restored(mut self) -> Doc {
        self.base = self.fx.render(&self.source);
        self
    }

    /// Takes a new picture as the starting point, with the effects now part of it.
    fn settle(&mut self, b: Bitmap) {
        self.source = Arc::new(b);
        self.base = self.source.clone();
        self.fx = Effects::default();
    }

    pub fn turn(&mut self, how: Turn) {
        let (w, h) = (self.base.w, self.base.h);
        let (nw, nh) = if matches!(how, Turn::Left | Turn::Right) { (h, w) } else { (w, h) };
        let mut b = Bitmap::new(nw, nh, 0);
        let old = &self.base;
        par_chunks(&mut b.px, nw as usize, |y, row| {
            let y = y as i32;
            for (x, p) in row.iter_mut().enumerate() {
                let x = x as i32;
                let (sx, sy) = match how {
                    Turn::Right => (y, h - 1 - x),
                    Turn::Left => (w - 1 - y, x),
                    Turn::Mirror => (w - 1 - x, y),
                    Turn::Flip => (x, h - 1 - y),
                };
                *p = old.px[(sy * w + sx) as usize];
            }
        });
        let (w, h) = (w as f32, h as f32);
        for m in &mut self.marks {
            m.follow(|(x, y)| match how {
                Turn::Right => (h - y, x),
                Turn::Left => (y, w - x),
                Turn::Mirror => (w - x, y),
                Turn::Flip => (x, h - y),
            });
        }
        self.settle(b);
    }

    pub fn resize(&mut self, w: i32, h: i32) {
        let (kx, ky) = (w as f32 / self.base.w as f32, h as f32 / self.base.h as f32);
        for m in &mut self.marks {
            m.each_point(|p| (p.0 * kx, p.1 * ky));
            m.size = (m.size * kx).clamp(0.5, 500.0);
        }
        self.settle(self.base.resampled(w, h));
    }

    /// Redraws `dirty` into `flat` and returns the area that actually changed.
    ///
    /// Blur and pixelate depend on the pixels below them, so when one is touched its whole
    /// box is rebuilt from the original image up.
    pub fn compose(&self, flat: &mut Bitmap, dirty: Rect) -> Rect {
        let all = self.base.rect();
        let mut r = dirty.intersect(&all);
        if r.is_empty() {
            return r;
        }
        loop {
            let grown = self.marks.iter().filter(|m| m.is_effect()).fold(r, |r, m| {
                let b = m.bounds().intersect(&all);
                if b.intersects(&r) { r.union(&b) } else { r }
            });
            if grown == r {
                break;
            }
            r = grown;
        }
        flat.copy_rect_from(&self.base, r);
        for m in self.marks.iter().filter(|m| m.bounds().intersects(&r)) {
            m.draw(flat, r);
        }
        r
    }

    pub fn crop(&mut self, r: Rect) {
        self.settle(self.base.crop(r));
        self.marks.iter_mut().for_each(|m| m.shift(-r.x as f32, -r.y as f32));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::testing::screenshot_like;

    fn sample() -> Vec<Mark> {
        let m = |shape| Mark { shape, color: Color::rgb(0xFF_3B30), size: 4.0 };
        let boxed = |kind, a, b| m(Shape::Box { kind, a, b });
        vec![
            boxed(BoxKind::Rectangle, (20.0, 20.0), (120.0, 90.0)),
            boxed(BoxKind::Blur, (60.0, 40.0), (180.0, 110.0)),
            boxed(BoxKind::Ellipse, (200.0, 60.0), (120.0, 20.0)),
            boxed(BoxKind::Pixelate, (150.0, 90.0), (260.0, 160.0)),
            m(Shape::Line { arrow: true, a: (30.0, 150.0), b: (170.0, 60.0) }),
            m(Shape::Line { arrow: false, a: (10.0, 10.0), b: (250.0, 14.0) }),
            m(Shape::Stroke { marker: true, pts: vec![(40.0, 120.0), (90.0, 130.0), (140.0, 118.0)] }),
            m(Shape::Stroke { marker: false, pts: vec![(200.0, 150.0), (220.0, 130.0), (240.0, 155.0)] }),
            m(Shape::Text { at: (70.0, 60.0), text: "Hello\nthere".into() }),
            m(Shape::Step { at: (230.0, 40.0), n: 12 }),
        ]
    }

    #[test]
    fn marks_stay_inside_their_bounds() {
        let base = Bitmap::new(280, 180, 0xFF7F_7F7F);
        for m in sample().iter().filter(|m| !m.is_effect()) {
            let mut b = base.clone();
            m.draw(&mut b, base.rect());
            let r = m.bounds();
            assert!(b != base, "{m:?} drew nothing");
            for y in 0..b.h {
                for x in 0..b.w {
                    assert!(r.contains(x, y) || b.get(x, y) == base.get(x, y), "{m:?} leaked at {x},{y}");
                }
            }
        }
    }

    #[test]
    fn partial_composition_matches_a_full_one() {
        let base = std::sync::Arc::new(screenshot_like(280, 180));
        let mut doc = Doc { marks: sample(), ..Doc::new(base.clone()) };
        let mut flat = (*base).clone();
        doc.compose(&mut flat, base.rect());
        for i in 0..doc.marks.len() {
            let before = doc.marks[i].bounds();
            doc.marks[i].shift(13.0, -7.0);
            doc.compose(&mut flat, before.union(&doc.marks[i].bounds()));
            let mut fresh = (*base).clone();
            doc.compose(&mut fresh, base.rect());
            assert!(flat == fresh, "after moving {:?}", doc.marks[i]);
        }
    }

    #[test]
    fn handles_reshape_and_hits_land_on_the_ink() {
        let mut m = sample().remove(0);
        m.set_handle(1, (130.0, 10.0));
        assert_eq!(m.handles(), [(20.0, 10.0), (130.0, 10.0), (130.0, 90.0), (20.0, 90.0)]);
        assert!(m.hit((75.0, 11.0), 2.0));
        assert!(!m.hit((75.0, 50.0), 2.0));
        let e = sample().remove(2);
        assert!(e.hit((160.0, 20.0), 2.0) && !e.hit((160.0, 40.0), 2.0));
    }

    #[test]
    fn turning_there_and_back_changes_nothing() {
        let doc = Doc { marks: sample(), ..Doc::new(Arc::new(screenshot_like(280, 180))) };
        for (there, back) in [
            (Turn::Left, Turn::Right), (Turn::Right, Turn::Left), (Turn::Mirror, Turn::Mirror), (Turn::Flip, Turn::Flip),
        ] {
            let mut d = doc.clone();
            d.turn(there);
            assert_eq!(d.base.w, if there == Turn::Mirror || there == Turn::Flip { 280 } else { 180 });
            // A corner of the first box stays on the same spot of the picture.
            let (x, y) = d.marks[0].handles()[0];
            let want = match there {
                Turn::Right => (160.0, 20.0),
                Turn::Left => (20.0, 260.0),
                Turn::Mirror => (260.0, 20.0),
                Turn::Flip => (20.0, 160.0),
            };
            assert_eq!((x, y), want);
            d.turn(back);
            assert!(*d.base == *doc.base);
            for (a, b) in d.marks.iter().zip(&doc.marks) {
                assert!((a.bounds().x - b.bounds().x).abs() <= 1 && (a.bounds().y - b.bounds().y).abs() <= 1, "{b:?}");
            }
        }
    }

    #[test]
    fn marks_follow_the_frame_and_the_size() {
        let mut d = Doc { marks: sample(), ..Doc::new(Arc::new(screenshot_like(280, 180))) };
        let old = d.marks[0].handles()[0];
        d.set_effects(Effects { padding: 40, border: 2, ..Effects::default() });
        assert_eq!(d.marks[0].handles()[0], (old.0 + 42.0, old.1 + 42.0));
        assert_eq!(d.base.w, 364);
        let again = d.snapshot().restored();
        assert!(*again.base == *d.base && again.marks == d.marks);
        d.set_effects(Effects::default());
        assert_eq!(d.marks[0].handles()[0], old);
        d.resize(560, 360);
        assert_eq!((d.base.w, d.base.h, d.marks[0].size), (560, 360, 8.0));
        assert_eq!(d.marks[0].handles()[0], (old.0 * 2.0, old.1 * 2.0));
    }

    #[test]
    fn cropping_keeps_marks_in_place() {
        let base = std::sync::Arc::new(screenshot_like(280, 180));
        let mut doc = Doc { marks: sample().into_iter().filter(|m| !m.is_effect()).collect(), ..Doc::new(base.clone()) };
        let mut whole = (*base).clone();
        doc.compose(&mut whole, base.rect());
        let r = Rect::new(50, 30, 150, 100);
        doc.crop(r);
        let mut cropped = (*doc.base).clone();
        doc.compose(&mut cropped, doc.base.rect());
        assert!(cropped == whole.crop(r));
    }
}
