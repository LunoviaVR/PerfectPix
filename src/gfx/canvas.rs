//! Anti-aliased software drawing. Shapes are signed distance functions sampled at pixel
//! centres, which gives clean edges at any scale without a path rasteriser.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::Hash;
use std::rc::Rc;
use std::thread::LocalKey;

use super::bitmap::{Bitmap, Rect, scale_into};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Color(pub u32);

impl Color {
    pub const WHITE: Color = Color(0xFFFF_FFFF);
    pub const BLACK: Color = Color(0xFF00_0000);

    pub const fn rgb(v: u32) -> Self {
        Color(0xFF00_0000 | v)
    }

    pub const fn alpha(self, a: u8) -> Self {
        Color(self.0 & 0x00FF_FFFF | (a as u32) << 24)
    }

    pub fn a(self) -> u32 {
        self.0 >> 24
    }

    pub fn channels(self) -> (u8, u8, u8) {
        ((self.0 >> 16) as u8, (self.0 >> 8) as u8, self.0 as u8)
    }

    /// Moves towards `o` by `t` in 0..=1, ignoring alpha.
    pub fn mix(self, o: Color, t: f32) -> Color {
        Color(blend(self.0 | 0xFF00_0000, o.0 | 0xFF00_0000, (t.clamp(0.0, 1.0) * 255.0) as u32))
    }

    /// Black or white, whichever reads better on this colour.
    pub fn ink(self) -> Color {
        let (r, g, b) = self.channels();
        let luma = 299 * r as u32 + 587 * g as u32 + 114 * b as u32;
        if luma > 150_000 { Color::rgb(0x14_1414) } else { Color::WHITE }
    }

    pub fn hex(self) -> String {
        format!("#{:06X}", self.0 & 0xFF_FFFF)
    }
}

/// Source-over of `src` onto `dst`, with `src` alpha further scaled by `cov` (0..=255).
#[inline]
pub fn blend(dst: u32, src: u32, cov: u32) -> u32 {
    let a = ((src >> 24) * cov + 127) / 255;
    if a == 0 {
        return dst;
    }
    if a == 255 {
        return src;
    }
    let da = dst >> 24;
    if da == 255 {
        let ia = 255 - a;
        let ch = |s: u32| ((src >> s & 255) * a + (dst >> s & 255) * ia + 127) / 255;
        return 0xFF00_0000 | ch(16) << 16 | ch(8) << 8 | ch(0);
    }
    // Transparent destination, used when drawing icons.
    let keep = da * (255 - a) / 255;
    let oa = a + keep;
    let ch = |s: u32| ((src >> s & 255) * a + (dst >> s & 255) * keep + oa / 2) / oa;
    oa << 24 | ch(16) << 16 | ch(8) << 8 | ch(0)
}

/// The way from `from` to `to`, transparency included. `t` goes from 0 to 255.
fn fade(from: u32, to: u32, t: u32) -> u32 {
    let ch = |s: u32| ((to >> s & 255) * t + (from >> s & 255) * (255 - t) + 127) / 255;
    ch(24) << 24 | ch(16) << 16 | ch(8) << 8 | ch(0)
}

pub type Pt = (f32, f32);

pub struct Canvas<'a> {
    pub bmp: &'a mut Bitmap,
    pub clip: Rect,
}

impl<'a> Canvas<'a> {
    pub fn new(bmp: &'a mut Bitmap) -> Self {
        let clip = bmp.rect();
        Self { bmp, clip }
    }

    pub fn clipped(bmp: &'a mut Bitmap, clip: Rect) -> Self {
        let clip = clip.intersect(&bmp.rect());
        Self { bmp, clip }
    }

    /// Runs `f` with the clip narrowed to `r`, then restores it.
    pub fn with_clip(&mut self, r: Rect, f: impl FnOnce(&mut Canvas)) {
        let old = self.clip;
        self.clip = old.intersect(&r);
        f(self);
        self.clip = old;
    }

    pub fn fill(&mut self, r: Rect, c: Color) {
        let r = r.intersect(&self.clip);
        for y in r.y..r.bottom() {
            let row = &mut self.bmp.row_mut(y)[r.x as usize..r.right() as usize];
            if c.a() == 255 {
                row.fill(c.0);
            } else {
                row.iter_mut().for_each(|p| *p = blend(*p, c.0, 255));
            }
        }
    }

    /// A 1-pixel-aligned rectangle outline of thickness `t`, drawn inside `r`.
    pub fn frame(&mut self, r: Rect, t: i32, c: Color) {
        let r = near(r);
        let t = t.min(r.w / 2 + 1).min(r.h / 2 + 1).max(0);
        self.fill(Rect::new(r.x, r.y, r.w, t), c);
        self.fill(Rect::new(r.x, r.bottom() - t, r.w, t), c);
        self.fill(Rect::new(r.x, r.y + t, t, r.h - 2 * t), c);
        self.fill(Rect::new(r.right() - t, r.y + t, t, r.h - 2 * t), c);
    }

    /// Fills wherever `sdf(x, y)` is negative. `hole` is a region known to be empty,
    /// skipped so that outlines of large shapes stay cheap.
    fn sdf(&mut self, b: (f32, f32, f32, f32), hole: Rect, c: Color, sdf: impl Fn(f32, f32) -> f32) {
        let r = around(b).intersect(&self.clip);
        for y in r.y..r.bottom() {
            let skip = !hole.is_empty() && y >= hole.y && y < hole.bottom();
            let row = self.bmp.row_mut(y);
            let mut x = r.x;
            while x < r.right() {
                if skip && x >= hole.x && x < hole.right() {
                    x = hole.right();
                    continue;
                }
                let cov = 0.5 - sdf(x as f32 + 0.5, y as f32 + 0.5);
                if cov > 0.0 {
                    let p = &mut row[x as usize];
                    *p = blend(*p, c.0, (cov.min(1.0) * 255.0 + 0.5) as u32);
                }
                x += 1;
            }
        }
    }

    /// A filled squircle. A radius of half the height or more makes a pill.
    pub fn squircle(&mut self, r: Rect, radius: f32, c: Color) {
        self.squircle_with(r, radius, |p, cov| blend(p, c.0, cov));
    }

    /// Like `squircle`, but takes the place of what is there instead of covering it, so the
    /// result can be more see-through.
    pub fn squircle_cut(&mut self, r: Rect, radius: f32, c: Color) {
        self.squircle_with(r, radius, |p, cov| fade(p, c.0, cov));
    }

    fn squircle_with(&mut self, r: Rect, radius: f32, put: impl Fn(u32, u32) -> u32) {
        let r = near(r);
        if r.is_empty() {
            return;
        }
        let q = Squircle::new(r, radius);
        let k = q.k.ceil() as i32;
        // Middle band and the top and bottom strips are solid; only corners need a mask.
        let solid = [
            Rect::new(r.x, r.y + k, r.w, r.h - 2 * k),
            Rect::new(r.x + k, r.y, r.w - 2 * k, k.min(r.h)),
            Rect::new(r.x + k, r.bottom() - k, r.w - 2 * k, k.min(r.h - k)),
        ];
        for s in solid.map(|s| s.intersect(&self.clip)) {
            for y in s.y..s.bottom() {
                self.bmp.row_mut(y)[s.x as usize..s.right() as usize].iter_mut().for_each(|p| *p = put(*p, 255));
            }
        }
        let mask = q.corner();
        // On odd sizes the rounded-up corners would overlap by a pixel, hence the `max`.
        let (rx, by) = ((r.right() - k).max(r.x + k), (r.bottom() - k).max(r.y + k));
        for (cx, cy) in [(r.x, r.y), (rx, r.y), (r.x, by), (rx, by)] {
            let area = Rect::new(cx, cy, k.min(r.right() - cx), k.min(r.bottom() - cy)).intersect(&self.clip);
            for y in area.y..area.bottom() {
                let j = (y - r.y).min(r.bottom() - 1 - y);
                let line = &mask[(j * k) as usize..][..k as usize];
                let row = self.bmp.row_mut(y);
                for x in area.x..area.right() {
                    let cov = line[(x - r.x).min(r.right() - 1 - x) as usize];
                    if cov != 0 {
                        let p = &mut row[x as usize];
                        *p = put(*p, cov as u32);
                    }
                }
            }
        }
    }

    /// Outline of width `t` lying just inside `r`.
    pub fn squircle_stroke(&mut self, r: Rect, radius: f32, t: f32, c: Color) {
        self.rim(r, radius, t, |_| c);
    }

    /// Like `squircle_stroke`, with a colour that depends on which way the edge faces.
    pub fn rim(&mut self, r: Rect, radius: f32, t: f32, c: impl Fn(Pt) -> Color) {
        let r = near(r);
        if r.is_empty() {
            return;
        }
        let q = Squircle::new(r, radius);
        let (k, edge) = (q.k.ceil() as i32, t.min(FAR).ceil() as i32 + 1);
        let area = r.intersect(&self.clip);
        for y in area.y..area.bottom() {
            let tall = (y - r.y).min(r.bottom() - 1 - y);
            let row = self.bmp.row_mut(y);
            let mut x = area.x;
            // Beside the corners only the outermost pixels matter.
            let side = if tall < edge { r.w } else if tall < k { k.max(edge) } else { edge };
            while x < area.right() {
                if x >= r.x + side && x < r.right() - side {
                    x = r.right() - side;
                    continue;
                }
                let (d, n) = q.at(x as f32 + 0.5, y as f32 + 0.5);
                let cov = 0.5 - d.max(-d - t);
                if cov > 0.0 {
                    let p = &mut row[x as usize];
                    *p = blend(*p, c(n).0, (cov.min(1.0) * 255.0 + 0.5) as u32);
                }
                x += 1;
            }
        }
    }

    /// Outline with circular corners, for marks that become part of a picture.
    pub fn round_rect_stroke(&mut self, r: Rect, radius: f32, t: f32, c: Color) {
        let r = near(r);
        if r.is_empty() {
            return;
        }
        let radius = radius.min(r.w as f32 / 2.0).min(r.h as f32 / 2.0).max(0.0);
        let hole = r.inset((radius.max(t).min(FAR) + 1.0).ceil() as i32);
        let d = round_rect_sdf(r, radius);
        self.sdf(bounds(r), hole, c, |x, y| {
            let v = d(x, y);
            v.max(-v - t)
        });
    }

    /// The shadow around a squircle that floats `drop` pixels above what is behind it.
    /// Nothing is drawn under the shape itself, which may be see-through.
    pub fn squircle_shadow(&mut self, r: Rect, radius: f32, spread: f32, drop: i32, c: Color) {
        let m = spread.ceil() as i32 + drop.abs();
        let around = r.inset(-m);
        let shade = cached(&SHADOWS, 24, |b| b.px.len() * 4, (r.w, r.h, radius.to_bits(), spread.to_bits(), drop, c.0), || {
            let mut b = Bitmap::new(around.w, around.h, 0);
            let own = Rect::new(m, m, r.w, r.h);
            let (shape, cast) = (Squircle::new(own, radius), Squircle::new(own.offset(0, drop), radius));
            let hole = own.inset(shape.k.ceil() as i32 + 1);
            let w = b.w as usize;
            super::bitmap::par_chunks(&mut b.px, w, |y, row| {
                for (x, p) in row.iter_mut().enumerate() {
                    if hole.contains(x as i32, y as i32) {
                        continue;
                    }
                    let (x, y) = (x as f32 + 0.5, y as f32 + 0.5);
                    let outside = (shape.at(x, y).0 + 0.5).clamp(0.0, 1.0);
                    if outside > 0.0 {
                        let v = 1.0 - (cast.at(x, y).0 / spread * 0.5 + 0.5).clamp(0.0, 1.0);
                        let a = v * v * (3.0 - 2.0 * v) * outside * c.a() as f32;
                        *p = c.alpha((a + 0.5) as u8).0;
                    }
                }
            });
            b
        });
        self.paint(&shade, around.x, around.y);
    }

    pub fn circle(&mut self, (cx, cy): Pt, radius: f32, c: Color) {
        let b = (cx - radius, cy - radius, cx + radius, cy + radius);
        self.sdf(b, Rect::default(), c, |x, y| (x - cx).hypot(y - cy) - radius);
    }

    pub fn ring(&mut self, (cx, cy): Pt, radius: f32, t: f32, c: Color) {
        let o = radius + t / 2.0;
        self.sdf((cx - o, cy - o, cx + o, cy + o), Rect::default(), c, |x, y| {
            ((x - cx).hypot(y - cy) - radius).abs() - t / 2.0
        });
    }

    /// Ellipse inscribed in the box, filled or stroked with a centred line of width `t`.
    pub fn ellipse(&mut self, b: (f32, f32, f32, f32), stroke: Option<f32>, c: Color) {
        let (cx, cy) = ((b.0 + b.2) / 2.0, (b.1 + b.3) / 2.0);
        let (rx, ry) = (((b.2 - b.0) / 2.0).max(0.5), ((b.3 - b.1) / 2.0).max(0.5));
        let o = stroke.map_or(0.0, |t| t / 2.0);
        // Largest axis-aligned box that is certainly inside the stroke's inner edge.
        let hole = if stroke.is_some() {
            let k = std::f32::consts::FRAC_1_SQRT_2;
            let (hx, hy) = ((rx - o) * k - 2.0, (ry - o) * k - 2.0);
            Rect::new((cx - hx) as i32, (cy - hy) as i32, (2.0 * hx) as i32, (2.0 * hy) as i32)
        } else {
            Rect::default()
        };
        self.sdf((b.0 - o, b.1 - o, b.2 + o, b.3 + o), hole, c, |x, y| {
            // Implicit function over its gradient: accurate near the edge, where it matters.
            let (dx, dy) = (x - cx, y - cy);
            let f = (dx / rx).hypot(dy / ry);
            let g = (dx / (rx * rx)).hypot(dy / (ry * ry));
            let d = if g < 1e-6 { -rx.min(ry) } else { f * (f - 1.0) / g };
            if stroke.is_some() { d.abs() - o } else { d }
        });
    }

    pub fn line(&mut self, a: Pt, b: Pt, t: f32, c: Color) {
        let h = t / 2.0;
        let bb = (a.0.min(b.0) - h, a.1.min(b.1) - h, a.0.max(b.0) + h, a.1.max(b.1) + h);
        self.sdf(bb, Rect::default(), c, |x, y| segment_dist((x, y), a, b) - h);
    }

    /// Connected round-capped segments drawn as one shape, so a translucent colour
    /// does not darken where they overlap.
    pub fn polyline(&mut self, pts: &[Pt], t: f32, c: Color) {
        let h = t / 2.0;
        if let [p] = pts {
            return self.circle(*p, h, c);
        }
        if pts.is_empty() {
            return;
        }
        let area = polyline_bounds(pts, h).intersect(&self.clip);
        if area.is_empty() {
            return;
        }
        let mut mask = vec![0u8; area.w as usize * area.h as usize];
        let (left, top) = (area.x as f32 - h - 2.0, area.y as f32 - h - 2.0);
        let (right, bottom) = (area.right() as f32 + h + 2.0, area.bottom() as f32 + h + 2.0);
        // A long stroke is mostly elsewhere when only a part is redrawn.
        let shows = |s: &&[Pt]| {
            let (a, b) = (s[0], s[1]);
            a.0.max(b.0) >= left && a.0.min(b.0) <= right && a.1.max(b.1) >= top && a.1.min(b.1) <= bottom
        };
        let parts: Vec<(Rect, Pt, Pt)> =
            pts.windows(2).filter(shows).map(|s| (polyline_bounds(s, h).intersect(&area), s[0], s[1])).collect();
        let work: usize = parts.iter().map(|p| p.0.w.max(0) as usize * p.0.h.max(0) as usize).sum();
        let least = if work > 100_000 { 0 } else { usize::MAX };
        super::bitmap::par_chunks_from(least, &mut mask, area.w as usize, |y, row| {
            let y = area.y + y as i32;
            for (r, a, b) in parts.iter().filter(|p| (p.0.y..p.0.bottom()).contains(&y)) {
                for x in r.x..r.right() {
                    let d = segment_dist((x as f32 + 0.5, y as f32 + 0.5), *a, *b) - h;
                    let cov = ((0.5 - d).clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                    let m = &mut row[(x - area.x) as usize];
                    *m = (*m).max(cov);
                }
            }
        });
        self.mask(&mask, area, c);
    }

    /// Fills a convex polygon given in either winding.
    pub fn convex(&mut self, pts: &[Pt], c: Color) {
        let area: f32 = (0..pts.len())
            .map(|i| {
                let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
                a.0 * b.1 - b.0 * a.1
            })
            .sum();
        let sign = if area < 0.0 { -1.0 } else { 1.0 };
        let bb = pts.iter().fold((f32::MAX, f32::MAX, f32::MIN, f32::MIN), |b, p| {
            (b.0.min(p.0), b.1.min(p.1), b.2.max(p.0), b.3.max(p.1))
        });
        self.sdf(bb, Rect::default(), c, |x, y| {
            (0..pts.len())
                .map(|i| {
                    let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
                    let (ex, ey) = (b.0 - a.0, b.1 - a.1);
                    sign * ((x - a.0) * ey - (y - a.1) * ex) / ex.hypot(ey).max(1e-6)
                })
                .fold(f32::MIN, f32::max)
        });
    }

    /// Paints `c` through an 8-bit coverage mask that covers `r`.
    pub fn mask(&mut self, mask: &[u8], r: Rect, c: Color) {
        let v = r.intersect(&self.clip);
        if v.is_empty() {
            return;
        }
        for y in v.y..v.bottom() {
            let m = &mask[((y - r.y) * r.w + v.x - r.x) as usize..][..v.w as usize];
            let row = &mut self.bmp.row_mut(y)[v.x as usize..v.right() as usize];
            for (p, &k) in row.iter_mut().zip(m) {
                if k != 0 {
                    *p = blend(*p, c.0, k as u32);
                }
            }
        }
    }

    /// Copies `src` with its top-left corner at (x, y).
    pub fn blit(&mut self, src: &Bitmap, x: i32, y: i32) {
        let r = src.rect().offset(x, y).intersect(&self.clip);
        for dy in r.y..r.bottom() {
            let from = &src.row(dy - y)[(r.x - x) as usize..(r.right() - x) as usize];
            self.bmp.row_mut(dy)[r.x as usize..r.right() as usize].copy_from_slice(from);
        }
    }

    /// Like `blit`, for a picture with see-through parts.
    pub fn paint(&mut self, src: &Bitmap, x: i32, y: i32) {
        let r = src.rect().offset(x, y).intersect(&self.clip);
        for dy in r.y..r.bottom() {
            let from = &src.row(dy - y)[(r.x - x) as usize..(r.right() - x) as usize];
            let to = &mut self.bmp.row_mut(dy)[r.x as usize..r.right() as usize];
            to.iter_mut().zip(from).filter(|(_, s)| **s >> 24 != 0).for_each(|(p, &s)| *p = blend(*p, s, 255));
        }
    }

    /// Stretches `src` over a squircle.
    pub fn picture(&mut self, src: &Bitmap, r: Rect, radius: f32) {
        let mut b = Bitmap::new(r.w, r.h, 0);
        Canvas::new(&mut b).blit_scaled(src, Rect::new(0, 0, r.w, r.h));
        self.inlay(b, r, radius);
    }

    /// Paints a picture the size of `r` with its corners cut to a squircle.
    pub fn inlay(&mut self, mut b: Bitmap, r: Rect, radius: f32) {
        let q = Squircle::new(b.rect(), radius);
        let k = q.k.ceil() as i32;
        let mask = q.corner();
        let (w, h) = (b.w, b.h);
        for y in (0..h).filter(|&y| y < k || y >= h - k) {
            let j = y.min(h - 1 - y);
            let row = b.row_mut(y);
            for x in (0..w).filter(|&x| x < k || x >= w - k) {
                let cov = mask[(j * k + x.min(w - 1 - x)) as usize] as u32;
                let p = &mut row[x as usize];
                *p = *p & 0xFF_FFFF | ((*p >> 24) * cov / 255) << 24;
            }
        }
        self.paint(&b, r.x, r.y);
    }

    /// Dissolves what is at (x, y) into `under`, completely at its top or at its bottom.
    pub fn dissolve(&mut self, under: &Bitmap, x: i32, y: i32, up: bool) {
        let r = under.rect().offset(x, y).intersect(&self.clip);
        for dy in r.y..r.bottom() {
            let t = ((dy - y) * 255 / under.h) as u32;
            let from = &under.row(dy - y)[(r.x - x) as usize..(r.right() - x) as usize];
            let to = &mut self.bmp.row_mut(dy)[r.x as usize..r.right() as usize];
            to.iter_mut().zip(from).for_each(|(p, &u)| *p = fade(*p, u, if up { 255 - t } else { t }));
        }
    }

    /// Stretches `src` over `r`, honouring the clip.
    pub fn blit_scaled(&mut self, src: &Bitmap, r: Rect) {
        if r.is_empty() || src.w == 0 || src.h == 0 {
            return;
        }
        let step = (src.w as f32 / r.w as f32, src.h as f32 / r.h as f32);
        let origin = (-r.x as f32 * step.0, -r.y as f32 * step.1);
        scale_into(src, self.bmp, origin, step, r.intersect(&self.clip));
    }
}

/// How far along an edge a corner reaches, as a multiple of its radius. This is what sets
/// a squircle apart: the curve begins early and gently, where a circular corner starts at
/// once, exactly at the radius.
const REACH: f32 = 1.528_665;

/// A rectangle with continuous corners. Each corner is a quarter of a superellipse that
/// passes through the same point on the diagonal as a circular corner would.
#[derive(Clone, Copy)]
pub struct Squircle {
    center: Pt,
    half: Pt,
    /// Size of a corner, and the exponent of its curve.
    pub k: f32,
    n: f32,
}

impl Squircle {
    pub fn new(r: Rect, radius: f32) -> Squircle {
        let half = (r.w as f32 / 2.0, r.h as f32 / 2.0);
        let most = half.0.min(half.1).max(0.0);
        let radius = radius.clamp(0.0, most);
        // Corners are drawn once and kept; no control needs one of this size.
        let radius = radius.min(1024.0);
        let k = (radius * REACH).min(most);
        // Without room to begin early the exponent drops, down to 2 for a circle.
        let n = if k > 0.0 { -1.0 / (1.0 - (1.0 - std::f32::consts::FRAC_1_SQRT_2) * radius / k).log2() } else { 2.0 };
        Squircle { center: (r.x as f32 + half.0, r.y as f32 + half.1), half, k, n }
    }

    /// Distance from the edge, negative inside, and the direction that leads out.
    pub fn at(&self, x: f32, y: f32) -> (f32, Pt) {
        let (dx, dy) = (x - self.center.0, y - self.center.1);
        let (ex, ey) = (dx.abs() - self.half.0, dy.abs() - self.half.1);
        let (qx, qy) = (ex + self.k, ey + self.k);
        if qx <= 0.0 || qy <= 0.0 || self.k <= 0.0 {
            return if ex > ey { (ex, (1f32.copysign(dx), 0.0)) } else { (ey, (0.0, 1f32.copysign(dy))) };
        }
        let (u, v) = (qx / self.k, qy / self.k);
        let (a, b, sum, g);
        if self.n < 2.01 {
            (a, b, sum) = (u, v, u * u + v * v);
            g = sum.sqrt();
        } else {
            (a, b) = (u.powf(self.n - 1.0), v.powf(self.n - 1.0));
            sum = a * u + b * v;
            g = sum.powf(1.0 / self.n);
        }
        // Implicit function over its gradient, as for the ellipse.
        let (gx, gy) = (a * g / sum, b * g / sum);
        let len = gx.hypot(gy).max(1e-6);
        ((g - 1.0) * self.k / len, ((gx / len).copysign(dx), (gy / len).copysign(dy)))
    }

    /// Coverage of the top left corner, `k` pixels rounded up in both directions.
    fn corner(&self) -> Rc<Vec<u8>> {
        cached(&CORNERS, 400, Vec::len, (self.k.to_bits(), self.n.to_bits()), || {
            let n = self.k.ceil() as i32;
            let at = Squircle { center: (self.half.0, self.half.1), ..*self };
            (0..n * n)
                .map(|i| {
                    let d = at.at((i % n) as f32 + 0.5, (i / n) as f32 + 0.5).0;
                    ((0.5 - d).clamp(0.0, 1.0) * 255.0 + 0.5) as u8
                })
                .collect()
        })
    }
}

type Cache<K, V> = RefCell<HashMap<K, Rc<V>>>;
type ShadowKey = (i32, i32, u32, u32, i32, u32);

thread_local! {
    static CORNERS: Cache<(u32, u32), Vec<u8>> = RefCell::default();
    static SHADOWS: Cache<ShadowKey, Bitmap> = RefCell::default();
}

/// Shapes are redrawn far more often than they change.
fn cached<K: Copy + Eq + Hash, V>(
    cache: &'static LocalKey<Cache<K, V>>, most: usize, bytes: fn(&V) -> usize, key: K, make: impl FnOnce() -> V,
) -> Rc<V> {
    const MOST_BYTES: usize = 48 << 20;
    if let Some(v) = cache.with_borrow(|c| c.get(&key).cloned()) {
        return v;
    }
    let v = Rc::new(make());
    cache.with_borrow_mut(|c| {
        let own = bytes(&v);
        if c.len() >= most || c.values().map(|v| bytes(v)).sum::<usize>() + own > MOST_BYTES {
            c.clear();
        }
        if own <= MOST_BYTES {
            c.insert(key, v.clone());
        }
    });
    v
}

fn bounds(r: Rect) -> (f32, f32, f32, f32) {
    (r.x as f32, r.y as f32, r.right() as f32, r.bottom() as f32)
}

fn round_rect_sdf(r: Rect, radius: f32) -> impl Fn(f32, f32) -> f32 {
    let (hw, hh) = (r.w as f32 / 2.0, r.h as f32 / 2.0);
    let (cx, cy) = (r.x as f32 + hw, r.y as f32 + hh);
    move |x, y| {
        let qx = (x - cx).abs() - hw + radius;
        let qy = (y - cy).abs() - hh + radius;
        qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - radius
    }
}

pub fn segment_dist(p: Pt, a: Pt, b: Pt) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    let t = if len2 < 1e-9 {
        0.0
    } else {
        (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0)
    };
    (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy)
}

/// Pixel rectangle that contains a polyline of half-width `h`, with its soft edge.
pub fn polyline_bounds(pts: &[Pt], h: f32) -> Rect {
    let b = pts.iter().fold((f32::MAX, f32::MAX, f32::MIN, f32::MIN), |b, p| {
        (b.0.min(p.0), b.1.min(p.1), b.2.max(p.0), b.3.max(p.1))
    });
    around((b.0 - h, b.1 - h, b.2 + h, b.3 + h))
}

/// Farther out than any screen or picture, but where whole numbers still have no gaps.
const FAR: f32 = 4e6;

/// The part of a rectangle that anyone could ever see.
fn near(r: Rect) -> Rect {
    let most = FAR as i32;
    let (x, y) = (r.x.clamp(-most, most), r.y.clamp(-most, most));
    Rect::new(x, y, r.right().clamp(-most, most) - x, r.bottom().clamp(-most, most) - y)
}

/// All pixels that a box touches, and one more for the soft edge.
fn around(b: (f32, f32, f32, f32)) -> Rect {
    let at = |v: f32| v.clamp(-FAR, FAR);
    let (x, y) = (at(b.0).floor() as i32 - 1, at(b.1).floor() as i32 - 1);
    Rect::new(x, y, at(b.2).ceil() as i32 + 1 - x, at(b.3).ceil() as i32 + 1 - y)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blending_extremes_are_exact() {
        assert_eq!(blend(0xFF10_2030, 0xFFAA_BBCC, 255), 0xFFAA_BBCC);
        assert_eq!(blend(0xFF10_2030, 0xFFAA_BBCC, 0), 0xFF10_2030);
        assert_eq!(blend(0x0000_0000, 0x80FF_0000, 255), 0x80FF_0000);
        assert_eq!(blend(0xFF00_0000, 0xFFFF_FFFF, 128) & 0xFF, 128);
    }

    #[test]
    fn shapes_cover_their_middle_and_respect_the_clip() {
        let mut b = Bitmap::new(100, 100, 0xFF00_0000);
        let mut c = Canvas::clipped(&mut b, Rect::new(0, 0, 50, 100));
        c.squircle(Rect::new(10, 10, 80, 80), 12.0, Color::WHITE);
        assert_eq!(b.get(30, 50), Some(0xFFFF_FFFF));
        assert_eq!(b.get(10, 10), Some(0xFF00_0000));
        assert_eq!(b.get(60, 50), Some(0xFF00_0000));
    }

    #[test]
    fn strokes_leave_the_inside_untouched() {
        let mut b = Bitmap::new(200, 120, 0xFF00_0000);
        let mut c = Canvas::new(&mut b);
        c.squircle_stroke(Rect::new(10, 10, 180, 100), 8.0, 2.0, Color::WHITE);
        c.ellipse((40.0, 30.0, 160.0, 90.0), Some(3.0), Color::WHITE);
        assert_eq!(b.get(100, 60), Some(0xFF00_0000));
        assert_eq!(b.get(10, 60), Some(0xFFFF_FFFF));
        assert_eq!(b.get(100, 30), Some(0xFFFF_FFFF));
        assert_eq!(b.get(40, 60), Some(0xFFFF_FFFF));
    }

    #[test]
    fn translucent_polylines_do_not_double_up_at_joints() {
        let mut b = Bitmap::new(60, 60, 0xFF00_0000);
        let half = Color::WHITE.alpha(128);
        Canvas::new(&mut b).polyline(&[(10.0, 10.0), (30.0, 30.0), (50.0, 10.0)], 12.0, half);
        assert_eq!(b.get(30, 28), Some(0xFF80_8080));
        assert!(b.px.iter().all(|&p| p & 0xFF <= 0x80));
    }

    #[test]
    fn convex_fill_ignores_winding() {
        let tri = [(5.0, 5.0), (45.0, 5.0), (25.0, 45.0)];
        let rev = [tri[2], tri[1], tri[0]];
        let draw = |p: &[Pt]| {
            let mut b = Bitmap::new(50, 50, 0xFF00_0000);
            Canvas::new(&mut b).convex(p, Color::WHITE);
            b
        };
        assert!(draw(&tri) == draw(&rev));
        assert_eq!(draw(&tri).get(25, 20), Some(0xFFFF_FFFF));
    }

    #[test]
    fn a_squircle_lies_between_a_circular_corner_and_a_square_one() {
        let r = Rect::new(0, 0, 200, 200);
        let (q, round) = (Squircle::new(r, 40.0), round_rect_sdf(r, 40.0));
        // The same point on the diagonal...
        let corner = 40.0 * (1.0 - std::f32::consts::FRAC_1_SQRT_2);
        assert!(q.at(corner, corner).0.abs() < 0.05 && round(corner, corner).abs() < 0.05);
        // ...while the curve begins further out, so that it starts without a jump.
        assert!(q.at(45.0, 0.2).0 > 0.0 && round(45.0, 0.2) < 0.0);
        assert!(q.at(70.0, 0.2).0 < 0.0);
        let (_, (nx, ny)) = q.at(corner, corner);
        assert!((nx - ny).abs() < 0.01 && nx < -0.7);
    }

    #[test]
    fn a_squircle_without_straight_sides_is_a_circle() {
        let q = Squircle::new(Rect::new(0, 0, 90, 40), 99.0);
        for a in [0.1f32, 0.8, 1.4] {
            let (d, _) = q.at(20.0 - 20.0 * a.cos(), 20.0 - 20.0 * a.sin());
            assert!(d.abs() < 0.01, "{d}");
        }
    }

    #[test]
    fn squircles_are_symmetric_at_every_size() {
        for (w, h) in [(31, 31), (30, 17), (7, 40), (3, 3), (64, 33)] {
            let mut b = Bitmap::new(w, h, 0xFF00_0000);
            let mut c = Canvas::new(&mut b);
            c.squircle(Rect::new(0, 0, w, h), 9.0, Color::WHITE);
            c.squircle_stroke(Rect::new(0, 0, w, h), 9.0, 1.0, Color::rgb(0xFF_0000));
            for y in 0..h {
                for x in 0..w {
                    let at = |x, y| (b.get(x, y).unwrap() & 0xFF) as i32;
                    let p = at(x, y);
                    let twins = [at(w - 1 - x, y), at(x, h - 1 - y)];
                    assert!(twins.iter().all(|t| (t - p).abs() <= 1), "{w}x{h} at {x},{y}");
                }
            }
        }
    }

    #[test]
    fn a_shadow_stays_out_from_under_its_shape() {
        let mut b = Bitmap::new(200, 200, 0xFFFF_FFFF);
        Canvas::new(&mut b).squircle_shadow(Rect::new(50, 50, 100, 100), 20.0, 24.0, 8, Color::BLACK.alpha(120));
        assert_eq!(b.get(100, 100), Some(0xFFFF_FFFF));
        assert!(b.get(100, 151).unwrap() < b.get(100, 48).unwrap(), "darker below than above");
        assert_eq!(b.get(2, 2), Some(0xFFFF_FFFF));
    }
}
