//! Joins pictures of a scrolling page into one tall picture.
//!
//! Rows are compared by the average brightness of a few dozen blocks across, which is fast
//! and forgives small differences. Bars that stay in place at the top and bottom are kept
//! once, and columns that do not move at all are ignored when looking for the overlap.

use crate::gfx::Bitmap;
use crate::gfx::bitmap::par_chunks;

const BLOCKS: usize = 32;
/// Scroll bars change in their own way, so the right edge does not take part.
const EDGE: i32 = 24;
/// One block cannot count for more than this, so an animation does not outweigh the rest.
const CAP: i32 = 48;

type Row = [u8; BLOCKS];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Nothing moved: the end of the page.
    Same,
    /// This many rows were new.
    Added(i32),
    /// No overlap with the previous picture.
    Lost,
}

pub struct Stitcher {
    w: i32,
    h: usize,
    px: Vec<u32>,
    last: Vec<Row>,
}

fn rows_of(px: &[u32], w: usize) -> Vec<Row> {
    let used = if w as i32 > 8 * EDGE { w - EDGE as usize } else { w };
    let mut out = vec![[0u8; BLOCKS]; px.len() / w];
    // Rows are tiny here, so tell `par_chunks` nothing about the work behind each one.
    par_chunks(&mut out, 1, |y, row| {
        let line = &px[y * w..][..used];
        for (i, o) in row[0].iter_mut().enumerate() {
            let part = &line[i * used / BLOCKS..((i + 1) * used / BLOCKS).max(i * used / BLOCKS + 1).min(used)];
            let sum: u32 = part.iter().map(|p| (p >> 16 & 255) + 2 * (p >> 8 & 255) + (p & 255)).sum();
            *o = (sum / (4 * part.len().max(1) as u32)) as u8;
        }
    });
    out
}

fn differs(a: &Row, b: &Row, active: &Row) -> i32 {
    let mut sum = 0;
    for i in 0..BLOCKS {
        sum += (a[i] as i32 - b[i] as i32).abs().min(CAP) * active[i] as i32;
    }
    sum
}

/// How many rows `next` is further down than `last`, and how badly the common part fits:
/// 0 is perfect, and about 1 is no better than chance.
fn overlap(last: &[Row], next: &[Row], active: &Row, expected: Option<i32>) -> Option<(usize, f32)> {
    let h = last.len();
    let least = (h / 12).max(16);
    if h <= least {
        return None;
    }
    let columns = active.iter().map(|&a| a as i32).sum::<i32>();
    // Down to each row: how many rows differ from the one above, and by how much in total.
    // Blank paper fits anywhere, so differences are weighed against what there is to see.
    let (mut edges, mut detail) = (0, 0i64);
    let seen: Vec<(u32, i64)> = (0..h)
        .map(|y| {
            let edge = differs(&next[y], &next[y.saturating_sub(1)], active);
            edges += (edge > columns / 16 + 2) as u32;
            detail += edge as i64;
            (edges, detail)
        })
        .collect();
    let mut scores = vec![f32::MAX; h - least + 1];
    par_chunks(&mut scores, 1, |d, out| {
        let n = h - d;
        let (edges, detail) = seen[n - 1];
        if edges >= 2 {
            let sum: i64 = (0..n).map(|y| differs(&last[y + d], &next[y], active) as i64).sum();
            out[0] = sum as f32 / (detail + 1) as f32;
        }
    });
    let mut sorted: Vec<f32> = scores[1..].iter().copied().filter(|&s| s < f32::MAX).collect();
    sorted.sort_by(f32::total_cmp);
    let (best, usual) = (*sorted.first()?, sorted[sorted.len() / 2]);
    // Something that plays inside the page spoils every position, but the right one least.
    // A thin overlap can look similar by chance, so there it has to be nearly perfect.
    let room = scores[1..].iter().position(|&s| s == best).map_or(0, |i| h - 1 - i);
    let fits = best <= 0.05 || (room > h / 4 && (best <= 0.25 || best <= usual * 0.35));
    if !fits || best > scores[0] * 0.5 {
        return None;
    }
    let good = (1..scores.len()).filter(|&d| scores[d] <= best + 0.02);
    let d = match expected {
        Some(e) => good.min_by_key(|&d| (d as i32 - e).abs()),
        None => good.min_by(|&a, &b| scores[a].total_cmp(&scores[b])),
    }?;
    Some((d, scores[d]))
}

impl Stitcher {
    pub fn new(px: &[u32], w: i32) -> Stitcher {
        let h = px.len() / w as usize;
        Stitcher { w, h, px: px.to_vec(), last: rows_of(px, w as usize) }
    }

    pub fn height(&self) -> i32 {
        (self.px.len() / self.w as usize) as i32
    }

    /// Adds the next picture. `expected` is how far the page probably moved, which settles
    /// it for patterns that repeat.
    pub fn add(&mut self, px: &[u32], expected: Option<i32>) -> Step {
        let w = self.w as usize;
        let h = self.h;
        let next = rows_of(px, w);
        let active: Row = std::array::from_fn(|i| (0..h).any(|y| self.last[y][i].abs_diff(next[y][i]) > 1) as u8);
        let changed: usize = (0..h)
            .map(|y| (0..BLOCKS).filter(|&i| self.last[y][i].abs_diff(next[y][i]) > 1).count())
            .sum();
        if changed * 400 < h * BLOCKS {
            return Step::Same; // nothing at all, or just a caret or a clock
        }
        let still = |y: &usize| differs(&self.last[*y], &next[*y], &active) == 0;
        let head = (0..h).take_while(still).count();
        let foot = (0..h - head).map(|i| h - 1 - i).take_while(still).count();
        // Rows that stayed the same at the edges are fixed bars, or just blank paper twice.
        // Taking blank paper for a bar would hide part of the overlap, so try both.
        let plain = overlap(&self.last, &next, &active, expected);
        let bars = (head + foot > 0)
            .then(|| overlap(&self.last[head..h - foot], &next[head..h - foot], &active, expected))
            .flatten();
        let (d, foot) = match (plain, bars) {
            (Some(p), Some(b)) if p.1 <= b.1 + 0.02 => (p.0, 0),
            (_, Some(b)) => (b.0, foot),
            (Some(p), None) => (p.0, 0),
            (None, None) => return Step::Lost,
        };
        // Drop the old bottom bar, then add the new rows with the current one.
        self.px.truncate(self.px.len() - foot * w);
        self.px.extend(px[(h - foot - d) * w..].iter().map(|p| p | 0xFF00_0000));
        self.last = next;
        Step::Added(d as i32)
    }

    pub fn finish(mut self) -> Bitmap {
        self.px.iter_mut().for_each(|p| *p |= 0xFF00_0000);
        Bitmap { w: self.w, h: self.height(), px: self.px }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::testing::Rng;
    use crate::gfx::{Canvas, Color, Rect};

    /// A long page with paragraphs of uneven lines and wide blank gaps.
    fn page(w: i32, h: i32) -> Bitmap {
        let mut b = Bitmap::new(w, h, 0xFFFF_FFFF);
        let mut r = Rng(99);
        let mut cv = Canvas::new(&mut b);
        let mut y = 30;
        while y < h {
            for _ in 0..r.next() % 6 + 1 {
                let mut x = 40;
                while x < w - 80 {
                    let len = (r.next() % 50 + 8) as i32;
                    cv.fill(Rect::new(x, y, len, 9), Color::rgb(0x30_3030));
                    x += len + 7;
                }
                y += 20;
            }
            y += (r.next() % 180) as i32;
        }
        b
    }

    /// What is visible at `at`, with an optional fixed bar at the top and the bottom.
    fn view(page: &Bitmap, at: i32, h: i32, bars: bool) -> Vec<u32> {
        let mut v = page.crop(Rect::new(0, at, page.w, h));
        if bars {
            let mut cv = Canvas::new(&mut v);
            cv.fill(Rect::new(0, 0, page.w, 50), Color::rgb(0x20_40A0));
            cv.fill(Rect::new(60, 20, 90, 9), Color::WHITE);
            cv.fill(Rect::new(0, h - 30, page.w, 30), Color::rgb(0xA0_4020));
        }
        v.px
    }

    #[test]
    fn joins_a_page_exactly() {
        let p = page(700, 3000);
        let h = 500;
        let mut s = Stitcher::new(&view(&p, 0, h, false), p.w);
        let mut at = 0;
        for d in [37, 300, 280, 1, 222, 250, 300, 310, 290, 210, 300] {
            assert_eq!(s.add(&view(&p, at + d, h, false), None), Step::Added(d), "at {at}");
            at += d;
        }
        assert_eq!(s.add(&view(&p, at, h, false), None), Step::Same);
        assert!(s.finish() == p, "the end is {at}");
    }

    #[test]
    fn fixed_bars_appear_once() {
        let p = page(700, 2000);
        let h = 600;
        let mut s = Stitcher::new(&view(&p, 0, h, true), p.w);
        for at in [200, 500, 800, 1100, 1400] {
            assert!(matches!(s.add(&view(&p, at, h, true), None), Step::Added(_)));
        }
        let got = s.finish();
        assert_eq!(got.h, 2000);
        let middle = Rect::new(0, 50, p.w, 1920);
        assert!(got.crop(middle) == p.crop(middle));
        assert_eq!((got.get(5, 5), got.get(5, 1995)), (Some(0xFF20_40A0), Some(0xFFA0_4020)));
    }

    #[test]
    fn a_fixed_side_bar_and_a_caret_do_not_confuse_it() {
        let p = page(900, 2000);
        let shot = |at: i32, caret: bool| {
            let mut v = Bitmap { w: 900, h: 500, px: view(&p, at, 500, false) };
            let mut cv = Canvas::new(&mut v);
            cv.fill(Rect::new(0, 0, 260, 500), Color::rgb(0x15_161A));
            for i in 0..12 {
                cv.fill(Rect::new(20, 20 + i * 38, 90 + i * 9, 12), Color::WHITE);
            }
            if caret {
                cv.fill(Rect::new(500, 200, 2, 18), Color::BLACK);
            }
            v.px
        };
        let mut s = Stitcher::new(&shot(0, false), 900);
        assert_eq!(s.add(&shot(0, true), None), Step::Same);
        assert_eq!(s.add(&shot(150, true), None), Step::Added(150));
        assert_eq!(s.add(&shot(1200, false), None), Step::Lost);
        assert_eq!(s.add(&shot(300, false), None), Step::Added(150));
    }

    #[test]
    fn something_playing_in_the_page_is_tolerated() {
        let p = page(900, 2400);
        let mut r = Rng(5);
        let mut shot = |at: i32| {
            let mut v = Bitmap { w: 900, h: 600, px: view(&p, at, 600, false) };
            let top = 900 - at; // a video 900 rows down the page, different every time
            let c = r.next() & 0xFF_FFFF;
            Canvas::new(&mut v).fill(Rect::new(200, top, 320, 180), Color::rgb(c));
            v.px
        };
        let mut s = Stitcher::new(&shot(0), 900);
        for at in [330, 640, 930, 1200, 1500] {
            assert!(matches!(s.add(&shot(at), None), Step::Added(270..=330)), "at {at}");
        }
        assert_eq!(s.height(), 2100);
    }

    #[test]
    fn repeating_rows_follow_the_expected_distance() {
        let mut p = Bitmap::new(400, 2000, 0xFFFF_FFFF);
        let mut cv = Canvas::new(&mut p);
        for i in 0..100 {
            cv.fill(Rect::new(0, i * 20, 400, 10), Color::rgb(0xDD_DDDD));
        }
        let mut s = Stitcher::new(&view(&p, 0, 500, false), 400);
        assert_eq!(s.add(&view(&p, 110, 500, false), Some(108)), Step::Added(110));
    }
}
