//! Frosted glass: a pane that blurs what is behind it, bends the light along its edge and
//! catches a highlight there.
//!
//! What shines through is squeezed into a narrow range of brightness, so text stays
//! readable no matter what is behind. The colours survive, which is what makes it glass.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use super::bitmap::{Bitmap, Rect, par_chunks_from};
use super::canvas::Squircle;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glass {
    /// Brightness of the pane over black and over white, 0 to 255.
    pub floor: f32,
    pub ceil: f32,
    /// How much of the colour behind it is kept.
    pub chroma: f32,
    /// Standard deviation of the blur, in pixels at 100%.
    pub blur: f32,
    /// How far the edge reaches out for the light it shows.
    pub bend: f32,
    /// Strength of the highlight on the edge.
    pub rim: f32,
}

type Cell = [f32; 3];

/// The size in pixels from which a pane is made by several threads. Starting them takes a
/// fraction of a millisecond, and much longer now and then, which shows in what moves.
const LEAST: usize = 120_000;

/// A pane that was made before, and the pixels it was made from.
struct Kept {
    key: (Glass, Rect, (i32, i32), f32, f32),
    behind: Vec<u32>,
    pane: Rc<Bitmap>,
}

impl Kept {
    fn bytes(&self) -> usize {
        4 * (self.behind.len() + self.pane.px.len())
    }
}

thread_local! {
    static KEPT: RefCell<VecDeque<Kept>> = const { RefCell::new(VecDeque::new()) };
}

impl Glass {
    /// Like `pane`, but answers from memory while nothing changes behind the pane, which is
    /// most of the time. Making one takes far longer than comparing what it is made from.
    pub fn kept_pane(&self, src: &Bitmap, r: Rect, radius: f32, scale: f32) -> Rc<Bitmap> {
        const MOST_BYTES: usize = 48 << 20;
        if r.is_empty() || r.intersect(&src.rect()) != r {
            return Rc::new(self.pane(src, r, radius, scale));
        }
        let (margin, cell) = self.reach(scale);
        let from = r.inset(-(margin + 2) * cell).intersect(&src.rect());
        let key = (*self, r, (src.w, src.h), radius, scale);
        let rows = || (from.y..from.bottom()).map(|y| &src.row(y)[from.x as usize..from.right() as usize]);
        KEPT.with_borrow_mut(|all| {
            if let Some(i) = all.iter().position(|k| k.key == key)
                && let Some(k) = all.remove(i)
                && k.behind.chunks_exact(from.w as usize).eq(rows())
            {
                let pane = k.pane.clone();
                all.push_back(k);
                return pane;
            }
            let pane = Rc::new(self.pane(src, r, radius, scale));
            all.push_back(Kept { key, behind: rows().flatten().copied().collect(), pane: pane.clone() });
            while all.iter().map(Kept::bytes).sum::<usize>() > MOST_BYTES || all.len() > 40 {
                all.pop_front();
            }
            pane
        })
    }

    /// How many cells around the pane have a part in it, and how large a cell is.
    fn reach(&self, scale: f32) -> (i32, i32) {
        let sigma = self.blur * scale;
        // Blurring is done on a smaller copy; nobody can tell.
        let cell = match sigma {
            14.0.. => 8,
            7.0.. => 4,
            _ => 2,
        };
        ((sigma * 2.0 + self.bend * scale) as i32 / cell + 2, cell)
    }

    /// What a flat colour behind the pane turns into.
    pub fn tint(&self, c: [f32; 3]) -> [f32; 3] {
        let luma = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        let base = self.floor + luma / 255.0 * (self.ceil - self.floor);
        // Colour adds light of its own; only as much as text on the pane can take.
        let spread = 0.2126 * (c[0] - luma).powi(2) + 0.7152 * (c[1] - luma).powi(2) + 0.0722 * (c[2] - luma).powi(2);
        let most = self.ceil * 1.12;
        let chroma = self.chroma.min(((most * most - base * base) / spread.max(1.0)).sqrt());
        c.map(|v| (base + (v - luma) * chroma).clamp(0.0, 255.0))
    }

    /// Makes the pane that covers `r` of `src`. It is as large as `r`, with see-through
    /// corners, and may reach past the edges of `src`.
    pub fn pane(&self, src: &Bitmap, r: Rect, radius: f32, scale: f32) -> Bitmap {
        let mut out = Bitmap::new(r.w, r.h, 0);
        if r.is_empty() || src.w == 0 || src.h == 0 {
            return out;
        }
        let (margin, cell) = self.reach(scale);
        let field = Field::new(src, r, margin, cell, self.blur * scale, self);
        let q = Squircle::new(Rect::new(0, 0, r.w, r.h), radius);
        let band = (11.0 * scale).min(r.w.min(r.h) as f32 / 2.0);
        let deep = Rect::new(0, 0, r.w, r.h).inset(q.k.max(band).ceil() as i32);
        let light = (-0.5f32, -0.866f32);
        let w = r.w as usize;
        par_chunks_from(LEAST, &mut out.px, w, |y, row| {
            for (x, o) in row.iter_mut().enumerate() {
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                let (mut at, mut shine, mut cover) = ((px, py), 0.0, 1.0);
                if !deep.contains(x as i32, y as i32) {
                    let (d, n) = q.at(px, py);
                    cover = (0.5 - d).clamp(0.0, 1.0);
                    if cover == 0.0 {
                        continue;
                    }
                    let t = (1.0 + d / band).clamp(0.0, 1.0);
                    let pull = self.bend * scale * t * t;
                    at = (px + n.0 * pull, py + n.1 * pull);
                    // Bright where the edge faces the light, and where the light leaves again.
                    let facing = (n.0 * light.0 + n.1 * light.1).abs();
                    let line = (1.0 - (d / scale + 0.6).abs()).clamp(0.0, 1.0);
                    shine = self.rim * (line * (0.3 + 0.7 * facing * facing * facing) + 0.10 * t * t);
                }
                let c = field.sample(at.0, at.1);
                let v = |i: usize| (c[i] + (255.0 - c[i]) * shine + 0.5) as u32;
                *o = ((255.0 * cover + 0.5) as u32) << 24 | v(0) << 16 | v(1) << 8 | v(2);
            }
        });
        out
    }
}

/// The blurred and tinted backdrop, at a fraction of its size.
struct Field {
    w: usize,
    h: usize,
    cell: f32,
    margin: f32,
    px: Vec<Cell>,
}

impl Field {
    fn new(src: &Bitmap, r: Rect, margin: i32, cell: i32, sigma: f32, g: &Glass) -> Field {
        let (w, h) = ((r.w / cell + 2 + 2 * margin) as usize, (r.h / cell + 2 + 2 * margin) as usize);
        let mut px = vec![[0.0; 3]; w * h];
        let (x0, y0) = (r.x - margin * cell, r.y - margin * cell);
        par_chunks_from(4 * LEAST / (cell * cell) as usize, &mut px, w, |j, line| {
            let y = y0 + j as i32 * cell;
            for (i, o) in line.iter_mut().enumerate() {
                let x = x0 + i as i32 * cell;
                let mut sum = [0u32; 3];
                for sy in y..y + cell {
                    let row = src.row(sy.clamp(0, src.h - 1));
                    for sx in x..x + cell {
                        let p = row[sx.clamp(0, src.w - 1) as usize];
                        for (s, shift) in sum.iter_mut().zip([16, 8, 0]) {
                            *s += p >> shift & 255;
                        }
                    }
                }
                *o = sum.map(|s| s as f32 / (cell * cell) as f32);
            }
        });
        // Three box blurs come close to a Gaussian of this width.
        let s = sigma / cell as f32;
        let radius = (((1.0 + 4.0 * s * s).sqrt() - 1.0) / 2.0).round() as usize;
        if radius > 0 {
            let mut other = px.clone();
            for _ in 0..3 {
                blur(&px, &mut other, (w, h), (1, w), radius);
                blur(&other, &mut px, (h, w), (w, 1), radius);
            }
        }
        for p in &mut px {
            *p = g.tint(*p);
        }
        Field { w, h, cell: cell as f32, margin: margin as f32, px }
    }

    /// The colour at a point of the pane.
    fn sample(&self, x: f32, y: f32) -> Cell {
        let (u, v) = (x / self.cell + self.margin - 0.5, y / self.cell + self.margin - 0.5);
        let (i, j) = ((u.max(0.0) as usize).min(self.w - 2), (v.max(0.0) as usize).min(self.h - 2));
        let (fx, fy) = ((u - i as f32).clamp(0.0, 1.0), (v - j as f32).clamp(0.0, 1.0));
        let (top, low) = (&self.px[j * self.w + i..][..2], &self.px[(j + 1) * self.w + i..][..2]);
        let mut out = [0.0; 3];
        for (c, o) in out.iter_mut().enumerate() {
            let a = top[0][c] + (top[1][c] - top[0][c]) * fx;
            let b = low[0][c] + (low[1][c] - low[0][c]) * fx;
            *o = a + (b - a) * fy;
        }
        out
    }
}

/// Box blur of `lines` runs of `n` cells. `step` leads to the next cell and the next run.
fn blur(src: &[Cell], dst: &mut [Cell], (n, lines): (usize, usize), (step, next): (usize, usize), radius: usize) {
    let k = 1.0 / (2 * radius + 1) as f32;
    for l in 0..lines {
        let at = |i: isize| &src[l * next + i.clamp(0, n as isize - 1) as usize * step];
        let r = radius as isize;
        let mut sum = [0f32; 3];
        for i in -r..=r {
            sum.iter_mut().zip(at(i)).for_each(|(s, v)| *s += v);
        }
        for i in 0..n {
            dst[l * next + i * step] = sum.map(|s| s * k);
            let (enter, leave) = (at(i as isize + r + 1), at(i as isize - r));
            for (c, s) in sum.iter_mut().enumerate() {
                *s += enter[c] - leave[c];
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const G: Glass = Glass { floor: 30.0, ceil: 60.0, chroma: 0.4, blur: 12.0, bend: 10.0, rim: 0.4 };

    #[test]
    fn a_flat_backdrop_stays_flat_in_the_middle_and_shines_at_the_edge() {
        let src = Bitmap::new(300, 200, 0xFF80_8080);
        let b = G.pane(&src, Rect::new(40, 30, 200, 100), 20.0, 1.0);
        assert_eq!((b.w, b.h), (200, 100));
        assert_eq!(b.get(100, 50), Some(0xFF2D_2D2D));
        assert_eq!(b.get(0, 0).unwrap() >> 24, 0, "the corner is cut off");
        assert!(b.get(100, 0).unwrap() & 0xFF > 0x38, "the top edge catches the light");
    }

    #[test]
    fn a_kept_pane_is_the_one_that_would_be_made() {
        let mut src = crate::codec::testing::screenshot_like(300, 200);
        let r = Rect::new(60, 50, 160, 90);
        for (x, y) in [(0, 0), (140, 95), (62, 51), (38, 30), (5, 199), (245, 160), (299, 0)] {
            let i = y * 300 + x;
            src.px[i] ^= 0x00FF_FFFF;
            for scale in [1.0, 1.5] {
                let kept = G.kept_pane(&src, r, 20.0, scale);
                assert!(*kept == G.pane(&src, r, 20.0, scale), "after a change at {x},{y}");
                assert!(Rc::ptr_eq(&kept, &G.kept_pane(&src, r, 20.0, scale)));
            }
        }
        for i in 0..100 {
            G.kept_pane(&src, Rect::new(i, i, 100, 50), 20.0, 1.0);
        }
        assert!(KEPT.with_borrow(|k| k.len() <= 40));
    }

    #[test]
    fn colour_shows_through_softly() {
        let mut src = Bitmap::new(300, 200, 0xFFFF_0000);
        (0..200).for_each(|y| src.row_mut(y)[150..].fill(0xFF00_00FF));
        let b = G.pane(&src, Rect::new(50, 50, 200, 100), 16.0, 1.0);
        let red = |x| (b.get(x, 50).unwrap() >> 16 & 255) as i32;
        assert!(red(20) > 90 && red(180) < 40);
        let steps = (20..180).map(|x| (red(x + 1) - red(x)).abs()).max().unwrap();
        assert!(steps <= 4, "no hard edge is left: {steps}");
    }

    #[test]
    fn a_pane_may_reach_past_the_picture() {
        let src = Bitmap::new(20, 20, 0xFFFF_FFFF);
        let b = G.pane(&src, Rect::new(-30, 10, 90, 40), 99.0, 1.5);
        assert_eq!(b.get(45, 20), Some(0xFF3C_3C3C));
    }
}
