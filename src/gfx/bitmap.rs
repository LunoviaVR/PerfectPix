//! Integer rectangles and the 32-bit bitmap every other module passes around.

use std::sync::Mutex;

/// Sums saturate: a rectangle that comes from a file or another program may be anywhere.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    /// The rectangle spanning two corner pixels, both included.
    pub fn from_corners(a: (i32, i32), b: (i32, i32)) -> Self {
        let (x0, x1) = (a.0.min(b.0), a.0.max(b.0));
        let (y0, y1) = (a.1.min(b.1), a.1.max(b.1));
        Self::new(x0, y0, x1.saturating_sub(x0).saturating_add(1), y1.saturating_sub(y0).saturating_add(1))
    }

    pub fn right(&self) -> i32 {
        self.x.saturating_add(self.w)
    }

    pub fn bottom(&self) -> i32 {
        self.y.saturating_add(self.h)
    }

    pub fn is_empty(&self) -> bool {
        self.w <= 0 || self.h <= 0
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && y >= self.y && x < self.right() && y < self.bottom()
    }

    /// The common part. Always lies within `o`, and without one both sides are zero, so it is
    /// safe to slice with.
    pub fn intersect(&self, o: &Rect) -> Rect {
        let x = self.x.clamp(o.x, o.right().max(o.x));
        let y = self.y.clamp(o.y, o.bottom().max(o.y));
        let w = self.right().min(o.right()).saturating_sub(x);
        let h = self.bottom().min(o.bottom()).saturating_sub(y);
        if w > 0 && h > 0 { Rect::new(x, y, w, h) } else { Rect::new(x, y, 0, 0) }
    }

    pub fn intersects(&self, o: &Rect) -> bool {
        !self.intersect(o).is_empty()
    }

    pub fn union(&self, o: &Rect) -> Rect {
        if self.is_empty() {
            return *o;
        }
        if o.is_empty() {
            return *self;
        }
        let x = self.x.min(o.x);
        let y = self.y.min(o.y);
        Rect::new(
            x,
            y,
            self.right().max(o.right()).saturating_sub(x),
            self.bottom().max(o.bottom()).saturating_sub(y),
        )
    }

    /// Shrinks by `d` on every side; a negative `d` grows.
    pub fn inset(&self, d: i32) -> Rect {
        let both = d.saturating_mul(2);
        Rect { w: self.w.saturating_sub(both), h: self.h.saturating_sub(both), ..self.offset(d, d) }
    }

    pub fn offset(&self, dx: i32, dy: i32) -> Rect {
        Rect { x: self.x.saturating_add(dx), y: self.y.saturating_add(dy), ..*self }
    }

    /// Splits `n` pixels off the left edge and returns them.
    pub fn take_left(&mut self, n: i32) -> Rect {
        let r = Rect::new(self.x, self.y, n, self.h);
        self.x = self.x.saturating_add(n);
        self.w = self.w.saturating_sub(n);
        r
    }

    pub fn take_right(&mut self, n: i32) -> Rect {
        self.w = self.w.saturating_sub(n);
        Rect::new(self.right(), self.y, n, self.h)
    }

    pub fn take_top(&mut self, n: i32) -> Rect {
        let r = Rect::new(self.x, self.y, self.w, n);
        self.y = self.y.saturating_add(n);
        self.h = self.h.saturating_sub(n);
        r
    }

    pub fn take_bottom(&mut self, n: i32) -> Rect {
        self.h = self.h.saturating_sub(n);
        Rect::new(self.x, self.bottom(), self.w, n)
    }
}

/// Pixels are `0xAARRGGBB`, which is the byte order Windows DIBs use.
#[derive(Default, PartialEq, Eq)]
pub struct Bitmap {
    pub w: i32,
    pub h: i32,
    pub px: Vec<u32>,
}

impl Clone for Bitmap {
    fn clone(&self) -> Self {
        make_sure(self.w, self.h);
        Self { px: self.px.clone(), ..*self }
    }
}

/// Without enough memory Rust ends the program at once. A panic instead only ends what
/// asked for so much, and everything else in the program goes on.
fn make_sure(w: i32, h: i32) {
    let n = w as usize * h as usize;
    if n > 1 << 20 && Vec::<u32>::new().try_reserve_exact(n).is_err() {
        panic!("not enough memory for a picture of {w} x {h}");
    }
}

impl Bitmap {
    pub fn new(w: i32, h: i32, fill: u32) -> Self {
        let (w, h) = (w.max(0), h.max(0));
        make_sure(w, h);
        Self { w, h, px: vec![fill; w as usize * h as usize] }
    }

    /// For sizes that come from a file: nothing when there is not enough memory.
    pub fn try_new(w: i32, h: i32) -> Option<Self> {
        let n = w.max(0) as usize * h.max(0) as usize;
        let mut px = Vec::new();
        px.try_reserve_exact(n).ok()?;
        px.resize(n, 0);
        Some(Self { w: w.max(0), h: h.max(0), px })
    }

    pub fn rect(&self) -> Rect {
        Rect::new(0, 0, self.w, self.h)
    }

    pub fn row(&self, y: i32) -> &[u32] {
        let w = self.w as usize;
        &self.px[y as usize * w..][..w]
    }

    pub fn row_mut(&mut self, y: i32) -> &mut [u32] {
        let w = self.w as usize;
        &mut self.px[y as usize * w..][..w]
    }

    pub fn get(&self, x: i32, y: i32) -> Option<u32> {
        self.rect().contains(x, y).then(|| self.row(y)[x as usize])
    }

    pub fn crop(&self, r: Rect) -> Bitmap {
        let r = r.intersect(&self.rect());
        make_sure(r.w, r.h);
        let mut px = Vec::with_capacity(r.w as usize * r.h as usize);
        for y in r.y..r.bottom() {
            px.extend_from_slice(&self.row(y)[r.x as usize..r.right() as usize]);
        }
        Bitmap { w: r.w, h: r.h, px }
    }

    /// Copies `r` from `src`, where both bitmaps share one coordinate space.
    pub fn copy_rect_from(&mut self, src: &Bitmap, r: Rect) {
        let r = r.intersect(&self.rect()).intersect(&src.rect());
        if r.is_empty() {
            return;
        }
        let (w, span) = (self.w as usize, r.x as usize..r.right() as usize);
        let least = if r.w as usize * r.h as usize > 1 << 20 { 0 } else { usize::MAX };
        par_chunks_from(least, &mut self.px[r.y as usize * w..r.bottom() as usize * w], w, |y, row| {
            row[span.clone()].copy_from_slice(&src.row(r.y + y as i32)[span.clone()]);
        });
    }

    /// Resizes with an area average going down and nearest-pixel going up.
    pub fn resized(&self, w: i32, h: i32) -> Bitmap {
        let mut out = Bitmap::new(w, h, 0xFF00_0000);
        if self.w > 0 && self.h > 0 && w > 0 && h > 0 {
            let step = (self.w as f32 / w as f32, self.h as f32 / h as f32);
            scale_into(self, &mut out, (0.0, 0.0), step, Rect::new(0, 0, w, h));
        }
        out
    }

    /// Like `resized`, but smooth when enlarging instead of showing the pixels as squares.
    pub fn resampled(&self, w: i32, h: i32) -> Bitmap {
        let (across, down) = (w.max(self.w), h.max(self.h));
        let mut b = if across > self.w { cubic_rows(self, across) } else { self.clone() };
        if down > self.h {
            let mut flipped = Bitmap::new(b.h, b.w, 0);
            transpose(&b.px, &mut flipped.px, b.w as usize, b.h as usize);
            let tall = cubic_rows(&flipped, down);
            b = Bitmap::new(tall.h, tall.w, 0);
            transpose(&tall.px, &mut b.px, tall.w as usize, tall.h as usize);
        }
        if (b.w, b.h) == (w, h) { b } else { b.resized(w, h) }
    }

    /// Scales to fit inside `max_w` x `max_h`, never enlarging.
    pub fn thumbnail(&self, max_w: i32, max_h: i32) -> Bitmap {
        let s = (max_w as f32 / self.w.max(1) as f32)
            .min(max_h as f32 / self.h.max(1) as f32)
            .min(1.0);
        let w = ((self.w as f32 * s).round() as i32).max(1);
        let h = ((self.h as f32 * s).round() as i32).max(1);
        self.resized(w, h)
    }

    /// Box-blurs `r` in place three times, which is close to a Gaussian.
    /// Samples never leave `r`, so the result depends only on those pixels.
    pub fn blur_rect(&mut self, r: Rect, radius: i32) {
        let r = r.intersect(&self.rect());
        if r.is_empty() || radius < 1 {
            return;
        }
        // Past the far edge a larger radius only meets more of the same.
        let radius = radius.min(r.w.max(r.h));
        let (w, h) = (r.w as usize, r.h as usize);
        let mut a = self.crop(r).px;
        let mut b = vec![0u32; w * h];
        for _ in 0..3 {
            box_blur_rows(&a, &mut b, w, radius as usize);
            transpose(&b, &mut a, w, h);
            box_blur_rows(&a, &mut b, h, radius as usize);
            transpose(&b, &mut a, h, w);
        }
        for y in 0..h {
            let row = self.row_mut(r.y + y as i32);
            row[r.x as usize..r.right() as usize].copy_from_slice(&a[y * w..][..w]);
        }
    }

    /// Replaces each `cell`-sized block of `r` with its average colour.
    pub fn pixelate_rect(&mut self, r: Rect, cell: i32) {
        let r = r.intersect(&self.rect());
        let cell = cell.clamp(2, 1 << 20);
        let mut y = r.y;
        while y < r.bottom() {
            let mut x = r.x;
            while x < r.right() {
                let c = Rect::new(x, y, cell, cell).intersect(&r);
                let mut sum = [0u64; 3];
                for cy in c.y..c.bottom() {
                    for &p in &self.row(cy)[c.x as usize..c.right() as usize] {
                        sum[0] += (p >> 16 & 255) as u64;
                        sum[1] += (p >> 8 & 255) as u64;
                        sum[2] += (p & 255) as u64;
                    }
                }
                let n = c.w as u64 * c.h as u64;
                let avg = sum.map(|s| ((s + n / 2) / n) as u32);
                let p = 0xFF00_0000 | avg[0] << 16 | avg[1] << 8 | avg[2];
                for cy in c.y..c.bottom() {
                    self.row_mut(cy)[c.x as usize..c.right() as usize].fill(p);
                }
                x += cell;
            }
            y += cell;
        }
    }
}

fn box_blur_rows(src: &[u32], dst: &mut [u32], w: usize, radius: usize) {
    let n = (2 * radius + 1) as u32;
    par_chunks(dst, w, |y, out| {
        let row = &src[y * w..][..w];
        let at = |i: isize| row[i.clamp(0, w as isize - 1) as usize];
        let channel = |p: u32, c: usize| p >> (16 - 8 * c) & 255;
        let radius = radius as isize;
        let mut sum = [0u32; 3];
        for i in -radius..=radius {
            for (c, s) in sum.iter_mut().enumerate() {
                *s += channel(at(i), c);
            }
        }
        for (x, o) in out.iter_mut().enumerate() {
            let v = sum.map(|s| (s + n / 2) / n);
            *o = 0xFF00_0000 | v[0] << 16 | v[1] << 8 | v[2];
            let (enter, leave) = (at(x as isize + radius + 1), at(x as isize - radius));
            for (c, s) in sum.iter_mut().enumerate() {
                *s = *s + channel(enter, c) - channel(leave, c);
            }
        }
    });
}

/// Stretches every row to `w` pixels with a Catmull-Rom curve.
fn cubic_rows(src: &Bitmap, w: i32) -> Bitmap {
    let step = src.w as f32 / w as f32;
    // For every destination pixel: the first of four source pixels, and their weights.
    let taps: Vec<(i32, [f32; 4])> = (0..w)
        .map(|x| {
            let at = (x as f32 + 0.5) * step - 0.5;
            let t = at - at.floor();
            let k = [
                ((2.0 - t) * t - 1.0) * t * 0.5,
                ((3.0 * t - 5.0) * t * t + 2.0) * 0.5,
                ((4.0 - 3.0 * t) * t + 1.0) * t * 0.5,
                (t - 1.0) * t * t * 0.5,
            ];
            (at.floor() as i32 - 1, k)
        })
        .collect();
    let mut out = Bitmap::new(w, src.h, 0);
    par_chunks(&mut out.px, w as usize, |y, row| {
        let line = src.row(y as i32);
        for (o, (first, k)) in row.iter_mut().zip(&taps) {
            let mut sum = [0f32; 4];
            for (i, k) in k.iter().enumerate() {
                let p = line[(first + i as i32).clamp(0, src.w - 1) as usize];
                for (c, s) in sum.iter_mut().enumerate() {
                    *s += (p >> (8 * c) & 255) as f32 * k;
                }
            }
            *o = sum.iter().enumerate().fold(0, |p, (c, s)| p | ((s + 0.5).clamp(0.0, 255.0) as u32) << (8 * c));
        }
    });
    out
}

fn transpose(src: &[u32], dst: &mut [u32], w: usize, h: usize) {
    par_chunks(dst, h, |x, out| {
        for (y, o) in out.iter_mut().enumerate() {
            *o = src[y * w + x];
        }
    });
}

/// Calls `f(row_index, row)` for every `row_len` chunk, across threads when it pays off.
pub fn par_chunks<T: Send>(data: &mut [T], row_len: usize, f: impl Fn(usize, &mut [T]) + Sync) {
    par_chunks_from(200_000, data, row_len, f);
}

/// The same, with the length from which several threads pay off, for work that is slower.
pub fn par_chunks_from<T: Send>(least: usize, data: &mut [T], row_len: usize, f: impl Fn(usize, &mut [T]) + Sync) {
    if row_len == 0 || data.is_empty() {
        return;
    }
    let rows = data.len().div_ceil(row_len);
    let threads = if data.len() < least {
        1
    } else {
        std::thread::available_parallelism().map_or(1, |n| n.get()).min(12).min(rows)
    };
    if threads == 1 {
        data.chunks_mut(row_len).enumerate().for_each(|(y, r)| f(y, r));
        return;
    }
    let per = rows.div_ceil(threads * 2);
    let parts = Mutex::new(data.chunks_mut(per * row_len).enumerate());
    share(threads, || {
        let next = parts.lock().unwrap_or_else(|e| e.into_inner()).next();
        let Some((i, part)) = next else { return false };
        part.chunks_mut(row_len).enumerate().for_each(|(y, r)| f(i * per + y, r));
        true
    });
}

/// Calls `step` on several threads, this one included, each until it says that nothing is
/// left. Without the resources for more threads the work just takes longer.
pub fn share(threads: usize, step: impl Fn() -> bool + Sync) {
    let all = || while step() {};
    std::thread::scope(|s| {
        for _ in 1..threads {
            if std::thread::Builder::new().spawn_scoped(s, all).is_err() {
                break;
            }
        }
        all();
    });
}

/// First and last source pixel a destination pixel covers, with their weights.
/// `last < first` marks a destination pixel outside the source.
type Span = (i32, i32, f32, f32);

fn spans(start: f32, step: f32, from: i32, n: i32, limit: i32) -> Vec<Span> {
    const OUTSIDE: Span = (0, -1, 0.0, 0.0);
    (from..from + n)
        .map(|i| {
            let a = start + i as f32 * step;
            if step <= 1.0 {
                let c = (a + step * 0.5).floor() as i32;
                return if c < 0 || c >= limit { OUTSIDE } else { (c, c, 1.0, 1.0) };
            }
            let (a, b) = (a.max(0.0), (a + step).min(limit as f32));
            if b - a < 1e-3 {
                return OUTSIDE;
            }
            let i0 = (a.floor() as i32).min(limit - 1);
            let i1 = (b.ceil() as i32 - 1).clamp(i0, limit - 1);
            if i0 == i1 {
                (i0, i1, b - a, b - a)
            } else {
                (i0, i1, i0 as f32 + 1.0 - a, b - i1 as f32)
            }
        })
        .collect()
}

/// Draws `src` into the `area` of `dst`. Destination pixel (x, y) shows the source
/// box that starts at `origin + (x, y) * step` and is `step` source pixels in size.
/// Destination pixels that fall outside the source are left alone.
pub fn scale_into(
    src: &Bitmap,
    dst: &mut Bitmap,
    origin: (f32, f32),
    step: (f32, f32),
    area: Rect,
) {
    let area = area.intersect(&dst.rect());
    if area.is_empty() || src.w == 0 || src.h == 0 {
        return;
    }
    let cols = spans(origin.0, step.0, area.x, area.w, src.w);
    let rows = spans(origin.1, step.1, area.y, area.h, src.h);
    let nearest = step.0 <= 1.0 && step.1 <= 1.0;
    let dw = dst.w as usize;
    let part = &mut dst.px[area.y as usize * dw..area.bottom() as usize * dw];
    par_chunks(part, dw, |y, out| {
        let (y0, y1, wy0, wy1) = rows[y];
        if y1 < y0 {
            return;
        }
        let out = &mut out[area.x as usize..area.right() as usize];
        if nearest {
            let line = src.row(y0);
            for (o, c) in out.iter_mut().zip(&cols) {
                if c.1 >= c.0 {
                    *o = line[c.0 as usize];
                }
            }
            return;
        }
        for (o, &(x0, x1, wx0, wx1)) in out.iter_mut().zip(&cols) {
            if x1 < x0 {
                continue;
            }
            let mut acc = [0f32; 4];
            for sy in y0..=y1 {
                let wy = match sy {
                    _ if sy == y0 => wy0,
                    _ if sy == y1 => wy1,
                    _ => 1.0,
                };
                let line = &src.row(sy)[x0 as usize..=x1 as usize];
                let last = line.len() - 1;
                for (i, &p) in line.iter().enumerate() {
                    let wx = match i {
                        0 => wx0,
                        _ if i == last => wx1,
                        _ => 1.0,
                    };
                    let k = wx * wy;
                    acc[0] += (p >> 16 & 255) as f32 * k;
                    acc[1] += (p >> 8 & 255) as f32 * k;
                    acc[2] += (p & 255) as f32 * k;
                    acc[3] += k;
                }
            }
            let c = [acc[0], acc[1], acc[2]].map(|v| (v / acc[3] + 0.5) as u32);
            *o = 0xFF00_0000 | c[0] << 16 | c[1] << 8 | c[2];
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gradient(w: i32, h: i32) -> Bitmap {
        let mut b = Bitmap::new(w, h, 0);
        for y in 0..h {
            for x in 0..w {
                b.row_mut(y)[x as usize] =
                    0xFF00_0000 | (((x * 5) & 255) as u32) << 16 | (((y * 3) & 255) as u32) << 8 | 40;
            }
        }
        b
    }

    #[test]
    fn corners_include_both_pixels_in_any_order() {
        assert_eq!(Rect::from_corners((5, 9), (3, 4)), Rect::new(3, 4, 3, 6));
        assert_eq!(Rect::from_corners((-2, -2), (-2, -2)), Rect::new(-2, -2, 1, 1));
    }

    #[test]
    fn empty_intersections_stay_inside() {
        let all = Rect::new(0, 0, 100, 50);
        for r in [Rect::new(120, 10, 5, 5), Rect::new(-20, 70, 5, 5), Rect::new(102, 0, -4, 9)] {
            let i = r.intersect(&all);
            assert!(i.is_empty() && i.x >= 0 && i.x <= 100 && i.y >= 0 && i.y <= 50, "{i:?}");
        }
    }

    #[test]
    #[should_panic = "not enough memory"]
    fn too_little_memory_can_be_survived() {
        Bitmap::new(i32::MAX, 1 << 20, 0);
    }

    #[test]
    fn crop_clamps_to_the_bitmap() {
        let b = gradient(10, 8);
        let c = b.crop(Rect::new(6, 5, 100, 100));
        assert_eq!((c.w, c.h), (4, 3));
        assert_eq!(c.get(0, 0), b.get(6, 5));
        assert_eq!(b.crop(Rect::new(50, 50, 5, 5)).px.len(), 0);
    }

    #[test]
    fn resizing_keeps_flat_colour_and_exact_multiples() {
        let flat = Bitmap::new(97, 53, 0xFF12_3456);
        assert!(flat.resized(31, 17).px.iter().all(|&p| p == 0xFF12_3456));
        let up = gradient(4, 4).resized(12, 12);
        assert_eq!(up.get(0, 0), up.get(2, 2));
        assert_eq!(up.get(3, 0), gradient(4, 4).get(1, 0));
    }

    #[test]
    fn resampling_is_smooth_and_keeps_flat_colour() {
        let flat = Bitmap::new(7, 5, 0xFF12_3456);
        assert!(flat.resampled(20, 13) == Bitmap::new(20, 13, 0xFF12_3456));
        assert!(flat.resampled(20, 3) == Bitmap::new(20, 3, 0xFF12_3456));
        let mut ramp = Bitmap::new(8, 1, 0);
        for (x, p) in ramp.px.iter_mut().enumerate() {
            *p = 0xFF00_0000 | (x as u32 * 0x20_2020);
        }
        let big = ramp.resampled(32, 2);
        for y in 0..2 {
            assert!(big.row(y).windows(2).all(|p| p[1] >= p[0] && (p[1] & 255) - (p[0] & 255) <= 12), "{:X?}", big.row(y));
        }
    }

    #[test]
    fn blur_and_pixelate_stay_inside_their_rect() {
        let src = gradient(60, 40);
        let r = Rect::new(10, 10, 20, 15);
        let effects: [fn(&mut Bitmap, Rect); 2] =
            [|b, r| b.blur_rect(r, 4), |b, r| b.pixelate_rect(r, 6)];
        for f in effects {
            let mut b = src.clone();
            f(&mut b, r);
            assert!(b.crop(r).px != src.crop(r).px);
            for y in 0..40 {
                for x in 0..60 {
                    if !r.contains(x, y) {
                        assert_eq!(b.get(x, y), src.get(x, y));
                    }
                }
            }
        }
        let mut flat = Bitmap::new(300, 900, 0xFF80_4020);
        flat.blur_rect(Rect::new(0, 0, 300, 900), 9);
        assert!(flat.px.iter().all(|&p| p == 0xFF80_4020));
    }
}
