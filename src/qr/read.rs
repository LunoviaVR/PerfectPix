//! Finding and reading QR codes in a picture: on a web page, in a photo, at an angle,
//! light on dark, or with a logo in the middle.

use std::time::{Duration, Instant};

use super::{ALPHANUMERIC, Grid, field, format_bits, format_places, layout, length_bits, mask};
use crate::gfx::Bitmap;

type Pt = (f32, f32);

/// How long to look. Codes are found in a fraction of this; a pattern full of squares that
/// only look like the corners of one could keep the search going for minutes.
const PATIENCE: Duration = Duration::from_millis(2500);
/// Larger pictures are made smaller first. A code in one is large enough for that.
const MOST_PIXELS: i64 = 40_000_000;

/// The text of every code in the picture, from top to bottom.
pub fn read(image: &Bitmap) -> Vec<String> {
    let until = Instant::now() + PATIENCE;
    let pixels = image.w as i64 * image.h as i64;
    if pixels > MOST_PIXELS {
        let k = (MOST_PIXELS as f64 / pixels as f64).sqrt();
        let side = |n: i32| ((n as f64 * k) as i32).max(1);
        return look(&image.resampled(side(image.w), side(image.h)), false, until);
    }
    // Small codes get smoothed up, so that every module has a middle to look at.
    look(image, pixels <= 1_500_000, until)
}

fn look(image: &Bitmap, enlarge: bool, until: Instant) -> Vec<String> {
    for scale in if enlarge { &[1, 3][..] } else { &[1][..] } {
        let grey = if *scale == 1 { Grey::of(image) } else { Grey::of(&image.resampled(image.w * scale, image.h * scale)) };
        let least = grey.w.min(grey.h);
        for radius in [None, Some(least / 8), Some(24)] {
            let bits = grey.threshold(radius);
            for dark in [true, false] {
                let found = read_bits(&bits, dark, until);
                if !found.is_empty() || Instant::now() > until {
                    return found;
                }
            }
        }
    }
    Vec::new()
}

struct Grey {
    w: i32,
    h: i32,
    v: Vec<u8>,
}

/// A picture of only dark and light.
struct Bits {
    w: i32,
    h: i32,
    dark: Vec<bool>,
}

impl Grey {
    fn of(b: &Bitmap) -> Grey {
        let v = b.px.iter().map(|p| (((p >> 16 & 255) * 77 + (p >> 8 & 255) * 150 + (p & 255) * 29) >> 8) as u8);
        Grey { w: b.w, h: b.h, v: v.collect() }
    }

    /// Splits by one level for the whole picture, or by the average around each pixel.
    fn threshold(&self, radius: Option<i32>) -> Bits {
        let dark = match radius {
            None => {
                let level = self.split_level();
                self.v.iter().map(|&v| v <= level).collect()
            }
            Some(r) => self.below_average(r.max(4)),
        };
        Bits { w: self.w, h: self.h, dark }
    }

    /// The level that separates the two groups of brightness best (Otsu's method).
    fn split_level(&self) -> u8 {
        let mut count = [0f64; 256];
        self.v.iter().for_each(|&v| count[v as usize] += 1.0);
        let all = self.v.len() as f64;
        let sum: f64 = (0..256).map(|i| i as f64 * count[i]).sum();
        let (mut below, mut sum_below) = (0.0, 0.0);
        let mut best = (0.0, 127, 127);
        for (i, n) in count.iter().enumerate() {
            below += n;
            sum_below += i as f64 * n;
            if below == 0.0 || below == all {
                continue;
            }
            let gap = sum_below / below - (sum - sum_below) / (all - below);
            let score = below * (all - below) * gap * gap;
            if score > best.0 * 1.000_001 {
                best = (score, i, i);
            } else if score >= best.0 {
                best.2 = i; // the levels in between are empty, so aim for the middle
            }
        }
        ((best.1 + best.2) / 2) as u8
    }

    fn below_average(&self, r: i32) -> Vec<bool> {
        let (w, h) = (self.w as usize, self.h as usize);
        let mut sums = vec![0u64; (w + 1) * (h + 1)];
        for y in 0..h {
            let mut line = 0;
            for x in 0..w {
                line += self.v[y * w + x] as u64;
                sums[(y + 1) * (w + 1) + x + 1] = sums[y * (w + 1) + x + 1] + line;
            }
        }
        let r = r as usize;
        let mut out = Vec::with_capacity(w * h);
        for y in 0..h {
            let (y0, y1) = (y.saturating_sub(r), (y + r + 1).min(h));
            for x in 0..w {
                let (x0, x1) = (x.saturating_sub(r), (x + r + 1).min(w));
                let at = |x: usize, y: usize| sums[y * (w + 1) + x];
                let sum = at(x1, y1) + at(x0, y0) - at(x0, y1) - at(x1, y0);
                let n = ((x1 - x0) * (y1 - y0)) as u64;
                out.push((self.v[y * w + x] as u64 + 6) * n < sum);
            }
        }
        out
    }
}

impl Bits {
    /// Outside counts as light, like the margin of a code.
    fn at(&self, x: i32, y: i32, dark: bool) -> bool {
        x >= 0 && y >= 0 && x < self.w && y < self.h && self.dark[(y * self.w + x) as usize] == dark
    }
}

/// One of the three big squares in the corners.
#[derive(Clone, Copy, Debug)]
struct Finder {
    at: Pt,
    module: f32,
    seen: u32,
}

fn read_bits(bits: &Bits, dark: bool, until: Instant) -> Vec<String> {
    let mut left = finders(bits, dark, until);
    let mut out: Vec<(Pt, String)> = Vec::new();
    'next: loop {
        for (i, j, k) in triples(&left) {
            if Instant::now() > until {
                break;
            }
            let corners = [left[i], left[j], left[k]];
            if let Some(text) = read_corners(bits, dark, corners) {
                out.push((corners[0].at, text));
                // Anything else inside the same code is not a finder.
                let mut n = 0;
                left.retain(|_| {
                    n += 1;
                    ![i, j, k].contains(&(n - 1))
                });
                continue 'next;
            }
        }
        out.sort_by(|a, b| (a.0.1).total_cmp(&b.0.1));
        return out.into_iter().map(|(_, t)| t).filter(|t| !t.is_empty()).collect();
    }
}

/// Whether five runs look like dark, light, dark, light, dark in 1:1:3:1:1.
fn is_finder(runs: &[i32; 5]) -> bool {
    let total: i32 = runs.iter().sum();
    let m = total as f32 / 7.0;
    total >= 7 && runs.iter().zip([1.0, 1.0, 3.0, 1.0, 1.0]).all(|(&r, want)| (r as f32 - want * m).abs() < want * m * 0.5 + 0.3)
}

/// The five runs through a point in one direction, and how far the middle is off it.
fn runs_through(bits: &Bits, dark: bool, (x, y): (i32, i32), (dx, dy): (i32, i32), most: i32) -> Option<([i32; 5], f32)> {
    if !bits.at(x, y, dark) {
        return None;
    }
    let side = |sign: i32| {
        let mut runs = [0; 3];
        let mut i = 1;
        for (k, run) in runs.iter_mut().enumerate() {
            while bits.at(x + sign * dx * i, y + sign * dy * i, dark) == (k != 1) {
                *run += 1;
                i += 1;
                if *run > most {
                    return None;
                }
            }
        }
        Some(runs)
    };
    let (a, b) = (side(-1)?, side(1)?);
    let runs = [a[2], a[1], a[0] + b[0] + 1, b[1], b[2]];
    is_finder(&runs).then_some((runs, (b[0] - a[0]) as f32 / 2.0))
}

fn finders(bits: &Bits, dark: bool, until: Instant) -> Vec<Finder> {
    let mut found: Vec<Finder> = Vec::new();
    // Which of them are in each strip of the picture, with the lowest at the end.
    const STRIP: f32 = 16.0;
    let mut strips: Vec<Vec<u32>> = vec![Vec::new(); bits.w as usize / STRIP as usize + 1];
    for y in 0..bits.h {
        if y % 64 == 0 && Instant::now() > until {
            break;
        }
        let row = &bits.dark[(y * bits.w) as usize..][..bits.w as usize];
        // The last five runs, with the newest at the end.
        let mut runs = [0i32; 5];
        let mut x = 0;
        while x < row.len() {
            let c = row[x];
            let n = row[x..].iter().take_while(|&&v| v == c).count();
            x += n;
            runs.rotate_left(1);
            runs[4] = n as i32;
            if c != dark || runs[0] == 0 || !is_finder(&runs) {
                continue;
            }
            let cx = x as i32 - runs[4] - runs[3] - runs[2] / 2 - 1;
            let most = runs.iter().sum::<i32>();
            let Some((down, off_y)) = runs_through(bits, dark, (cx, y), (0, 1), most) else { continue };
            let cy = y as f32 + off_y;
            let Some((across, off_x)) = runs_through(bits, dark, (cx, cy as i32), (1, 0), most) else { continue };
            let (tall, wide) = (down.iter().sum::<i32>() as f32, across.iter().sum::<i32>() as f32);
            if tall > wide * 1.7 || wide > tall * 1.7 {
                continue;
            }
            // Positions are measured between pixels, so the middle of pixel 0 is 0.5.
            let at = (cx as f32 + off_x + 0.5, cy + 0.5);
            let module = (tall + wide) / 14.0;
            let reach = module * 1.5;
            let near = |f: &Finder| (f.at.0 - at.0).abs().max((f.at.1 - at.1).abs()) < reach;
            let strip = |x: f32| ((x.max(0.0) / STRIP) as usize).min(strips.len() - 1);
            let known = strips[strip(at.0 - reach)..=strip(at.0 + reach)].iter();
            // The last few of a strip are the only ones that can still be this far down.
            let known = known.flat_map(|s| s.iter().rev().take(8)).map(|&i| i as usize).find(|&i| near(&found[i]));
            if let Some(f) = known.map(|i| &mut found[i]) {
                let n = f.seen as f32;
                f.at = ((f.at.0 * n + at.0) / (n + 1.0), (f.at.1 * n + at.1) / (n + 1.0));
                f.module = (f.module * n + module) / (n + 1.0);
                f.seen += 1;
            } else {
                let own = strip(at.0);
                strips[own].push(found.len() as u32);
                found.push(Finder { at, module, seen: 1 });
            }
        }
    }
    // A real one is seen on about three modules' worth of rows.
    found.retain(|f| f.seen as f32 >= f.module * 0.8);
    found.sort_by_key(|f| std::cmp::Reverse(f.seen));
    found.truncate(40);
    found
}

fn dist(a: Pt, b: Pt) -> f32 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

/// Sets of three that could be the corners of one code, most likely first. The first of
/// each is the corner between the other two, which follow clockwise.
fn triples(f: &[Finder]) -> Vec<(usize, usize, usize)> {
    let mut out = Vec::new();
    for i in 0..f.len() {
        for j in 0..f.len() {
            for k in j + 1..f.len() {
                if i == j || i == k {
                    continue;
                }
                let sizes = [f[i].module, f[j].module, f[k].module];
                let (small, big) = (sizes.iter().copied().fold(f32::MAX, f32::min), sizes.iter().copied().fold(0.0, f32::max));
                if big > small * 1.8 {
                    continue;
                }
                let (a, b, c) = (dist(f[i].at, f[j].at), dist(f[i].at, f[k].at), dist(f[j].at, f[k].at));
                if a.min(b) < 9.0 * small || a.max(b) > 200.0 * big {
                    continue;
                }
                let corner = (c * c - a * a - b * b).abs() / (2.0 * a * b); // 0 for a right angle
                let uneven = a.max(b) / a.min(b) - 1.0;
                if corner > 0.5 || uneven > 0.6 {
                    continue;
                }
                let (u, v) = (f[j].at, f[k].at);
                let o = f[i].at;
                let clockwise = (u.0 - o.0) * (v.1 - o.1) - (u.1 - o.1) * (v.0 - o.0) > 0.0;
                let score = corner + uneven + (big / small - 1.0) + a.max(b) / big * 0.002;
                out.push((score, if clockwise { (i, j, k) } else { (i, k, j) }));
            }
        }
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out.truncate(200);
    out.into_iter().map(|(_, t)| t).collect()
}

/// Width of a finder pattern along a line through it, which is seven modules.
fn width_along(bits: &Bits, dark: bool, at: Pt, towards: Pt) -> Option<f32> {
    let d = dist(at, towards);
    let step = ((towards.0 - at.0) / d * 0.25, (towards.1 - at.1) / d * 0.25);
    let half = |sign: f32| {
        let (mut want, mut changes) = (true, 0);
        for i in 0..4 * d as i32 {
            let p = (at.0 + step.0 * sign * i as f32, at.1 + step.1 * sign * i as f32);
            if bits.at(p.0.floor() as i32, p.1.floor() as i32, dark) != want {
                want = !want;
                changes += 1;
                if changes == 3 {
                    return Some(i as f32 * 0.25);
                }
            }
        }
        None
    };
    Some(half(1.0)? + half(-1.0)?)
}

/// Maps the unit square onto the picture, as seen from any angle.
#[derive(Clone, Copy)]
struct View([f32; 8]);

impl View {
    /// (0,0) lands on `o`, (1,0) on `a` and (0,1) on `b`. The tilt is how much further away
    /// `a` and `b` are than `o`.
    fn through(o: Pt, a: Pt, b: Pt, (g, h): Pt) -> View {
        View([a.0 - o.0 + g * a.0, b.0 - o.0 + h * b.0, o.0, a.1 - o.1 + g * a.1, b.1 - o.1 + h * b.1, o.1, g, h])
    }

    fn at(&self, u: f32, v: f32) -> Pt {
        let [a, b, c, d, e, f, g, h] = self.0;
        let w = g * u + h * v + 1.0;
        ((a * u + b * v + c) / w, (d * u + e * v + f) / w)
    }
}

fn read_corners(bits: &Bits, dark: bool, [o, a, b]: [Finder; 3]) -> Option<String> {
    let widths = [
        width_along(bits, dark, o.at, a.at)?,
        width_along(bits, dark, a.at, o.at)?,
        width_along(bits, dark, o.at, b.at)?,
        width_along(bits, dark, b.at, o.at)?,
    ];
    // Counting in modules on both sides evens out perspective.
    let across = dist(o.at, a.at) * 14.0 / (widths[0] + widths[1]);
    let down = dist(o.at, b.at) * 14.0 / (widths[2] + widths[3]);
    let version = ((across + down) / 2.0 - 10.0) / 4.0;
    // Things look smaller with the square of their distance, which gives away the tilt.
    let tilt = ((widths[0] / widths[1]).sqrt() - 1.0, (widths[2] / widths[3]).sqrt() - 1.0);
    let mut nearest = version.round().clamp(1.0, 40.0) as i32;
    // Dotted lines join the finders. Counting the dots gives the size, and weeds out
    // squares that do not belong together.
    let guess = View::through(o.at, a.at, b.at, tilt);
    let span = nearest as f32 * 4.0 + 10.0;
    if !squares_fit(bits, dark, &guess, span) {
        return None;
    }
    let dots = [false, true].map(|turned| dots(bits, dark, &guess, span, turned));
    let expected = nearest * 4 + 4;
    let &n = dots.iter().min_by_key(|n| (*n - expected).abs())?;
    if (n - expected).abs() * 10 > expected * 3 + 20 {
        return None;
    }
    if dots[0] == dots[1] && n % 4 == 0 {
        nearest = (n - 4) / 4;
    }
    for step in [0, 1, -1, 2, -2] {
        let v = nearest + step;
        if !(1..=40).contains(&v) {
            continue;
        }
        if let Some(text) = read_version(bits, dark, [o.at, a.at, b.at], tilt, v as usize) {
            return Some(text);
        }
    }
    None
}

/// Whether the three corners look like finders all over, and not just through the middle.
fn squares_fit(bits: &Bits, dark: bool, view: &View, span: f32) -> bool {
    [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0)].iter().all(|(u, v)| {
        let spots = (-3i32..=3).flat_map(|y| (-3i32..=3).map(move |x| (x, y)));
        let right = spots.filter(|(x, y)| {
            let p = view.at(u + *x as f32 / span, v + *y as f32 / span);
            bits.at(p.0.floor() as i32, p.1.floor() as i32, dark) == (x.abs().max(y.abs()) != 2)
        });
        right.count() >= 39 // of 49; rounded corners cost a few
    })
}

/// Changes between dark and light along the dotted line on one side.
fn dots(bits: &Bits, dark: bool, view: &View, span: f32, turned: bool) -> i32 {
    let side = 3.0 / span;
    let steps = (span * 5.0) as i32;
    let mut last = true;
    let mut n = 0;
    for i in 0..=steps {
        let along = side + (1.0 - 2.0 * side) * i as f32 / steps as f32;
        let p = if turned { view.at(side, along) } else { view.at(along, side) };
        let now = bits.at(p.0.floor() as i32, p.1.floor() as i32, dark);
        n += (now != last) as i32;
        last = now;
    }
    n
}

fn read_version(bits: &Bits, dark: bool, [o, a, b]: [Pt; 3], tilt: Pt, version: usize) -> Option<String> {
    let size = version * 4 + 17;
    let span = size as f32 - 7.0; // between the middles of the finders
    let flat = View::through(o, a, b, (0.0, 0.0));
    let guess = View::through(o, a, b, tilt);
    let patterns = Grid::patterns(version);
    let mut views = vec![flat];
    if version >= 2 {
        // The small square near the fourth corner shows how the picture is tilted.
        let k = (span - 3.0) / span;
        for near in [&guess, &flat] {
            views.extend(find_alignment(bits, dark, near, span).and_then(|p| tilted(o, a, b, p, k)));
        }
    }
    views.push(guess);
    for view in views {
        let grid = sample(bits, dark, &view, size, span);
        for turned in [false, true] {
            let g = |x: usize, y: usize| if turned { grid[x * size + y] } else { grid[y * size + x] };
            let (mut right, mut all) = (0, 0);
            for y in 0..size {
                for x in 0..size {
                    let format = (x == 8 && (y < 9 || y >= size - 7)) || (y == 8 && (x < 9 || x >= size - 8));
                    if patterns.fixed[y * size + x] && !format {
                        all += 1;
                        right += (g(x, y) == patterns.dark[y * size + x]) as usize;
                    }
                }
            }
            if right * 100 < all * 80 {
                break; // mirroring does not change this much
            }
            if let Some(text) = read_grid(&patterns, version, g) {
                return Some(text);
            }
        }
    }
    None
}

/// The view through three corners at 0 and 1, and a fourth point known to be at (k, k).
fn tilted(o: Pt, a: Pt, b: Pt, p: Pt, k: f32) -> Option<View> {
    // With the corners fixed, the view has two unknowns, g and h, and p gives two equations.
    // x: ((a.x - o.x + g a.x) k + (b.x - o.x + h b.x) k + o.x) = p.x (g k + h k + 1)
    let row = |o: f32, a: f32, b: f32, p: f32| (k * (a - p), k * (b - p), p - o - k * (a - o) - k * (b - o));
    let (a1, b1, c1) = row(o.0, a.0, b.0, p.0);
    let (a2, b2, c2) = row(o.1, a.1, b.1, p.1);
    let den = a1 * b2 - a2 * b1;
    if den.abs() < 1e-3 {
        return None;
    }
    let (g, h) = ((c1 * b2 - c2 * b1) / den, (a1 * c2 - a2 * c1) / den);
    let usable = 1.0 + g > 0.3 && 1.0 + h > 0.3 && 1.0 + g + h > 0.3;
    usable.then(|| View::through(o, a, b, (g, h)))
}

fn find_alignment(bits: &Bits, dark: bool, flat: &View, span: f32) -> Option<Pt> {
    let unit = 1.0 / span;
    let expected = 1.0 - 3.0 * unit;
    let step = 0.25;
    let reach = (span * 0.12).clamp(3.0, 12.0);
    let n = (reach / step) as i32;
    let (mut best, mut sum, mut count) = (22, (0.0, 0.0), 0.0f32);
    let mut nearest = f32::MAX;
    for j in -n..=n {
        for i in -n..=n {
            let (du, dv) = (i as f32 * step, j as f32 * step);
            let (u, v) = (expected + du * unit, expected + dv * unit);
            let mut right = 0;
            for y in -2i32..=2 {
                for x in -2i32..=2 {
                    let p = flat.at(u + x as f32 * unit, v + y as f32 * unit);
                    let want = x.abs().max(y.abs()) != 1;
                    right += (bits.at(p.0.floor() as i32, p.1.floor() as i32, dark) == want) as i32;
                }
            }
            if right < best {
                continue;
            }
            // Equally good places next to each other are averaged; of two groups the
            // nearer one counts.
            let away = du.hypot(dv);
            if right > best || away < nearest - 2.0 {
                (best, sum, count, nearest) = (right, (0.0, 0.0), 0.0, away);
            }
            let middle = (sum.0 / count.max(1.0), sum.1 / count.max(1.0));
            if count == 0.0 || dist(middle, (du, dv)) < 1.5 {
                sum = (sum.0 + du, sum.1 + dv);
                count += 1.0;
                nearest = nearest.min(away);
            }
        }
    }
    (count > 0.0).then(|| flat.at(expected + sum.0 / count * unit, expected + sum.1 / count * unit))
}

/// Looks at five spots in every module and takes the majority.
fn sample(bits: &Bits, dark: bool, view: &View, size: usize, span: f32) -> Vec<bool> {
    let mut out = Vec::with_capacity(size * size);
    for y in 0..size {
        for x in 0..size {
            let votes = [(0.0, 0.0), (-0.2, 0.0), (0.2, 0.0), (0.0, -0.2), (0.0, 0.2)]
                .iter()
                .filter(|(dx, dy)| {
                    let p = view.at((x as f32 - 3.0 + dx) / span, (y as f32 - 3.0 + dy) / span);
                    bits.at(p.0.floor() as i32, p.1.floor() as i32, dark)
                })
                .count();
            out.push(votes >= 3);
        }
    }
    out
}

fn read_grid(patterns: &Grid, version: usize, g: impl Fn(usize, usize) -> bool) -> Option<String> {
    let size = patterns.size;
    let mut copies = [0u32; 2];
    for i in 0..15 {
        for (c, (x, y)) in copies.iter_mut().zip(format_places(size, i)) {
            *c |= (g(x, y) as u32) << i;
        }
    }
    let (wrong, level, m) = (0..32u32)
        .map(|f| {
            let bits = format_bits(f as usize / 8, f % 8);
            (copies.iter().map(|c| (c ^ bits).count_ones()).min().unwrap_or(15), f as usize / 8, f % 8)
        })
        .min()?;
    if wrong > 3 {
        return None;
    }
    let l = layout(version, level);
    let mut bytes = vec![0u8; l.total];
    for (i, at) in patterns.path().into_iter().take(l.total * 8).enumerate() {
        let (x, y) = (at % size, at / size);
        bytes[i / 8] |= ((g(x, y) != mask(m, x, y)) as u8) << (7 - i % 8);
    }
    // Undo the weaving, then repair each block.
    let mut blocks = vec![Vec::new(); l.blocks];
    let mut from = bytes.into_iter();
    for i in 0..=l.short - l.ecc {
        for (k, b) in blocks.iter_mut().enumerate() {
            if i < l.short - l.ecc || k >= l.short_blocks {
                b.push(from.next()?);
            }
        }
    }
    for _ in 0..l.ecc {
        for b in &mut blocks {
            b.push(from.next()?);
        }
    }
    let mut data = Vec::new();
    for mut b in blocks {
        repair(&mut b, l.ecc)?;
        data.extend(&b[..b.len() - l.ecc]);
    }
    contents(&data, version)
}

/// Corrects up to half as many wrong bytes as there are correction bytes.
fn repair(block: &mut [u8], ecc: usize) -> Option<()> {
    use field::{div, mul, pow};
    let check = |block: &[u8]| -> Vec<u8> {
        (0..ecc).map(|i| block.iter().fold(0, |s, &b| mul(s, pow(i)) ^ b)).collect()
    };
    let s = check(block);
    if s.iter().all(|&v| v == 0) {
        return Some(());
    }
    // Berlekamp-Massey: the shortest recurrence behind the syndromes, lowest power first.
    let (mut c, mut old) = (vec![1u8], vec![1u8]);
    let (mut len, mut gap, mut last) = (0usize, 1usize, 1u8);
    for i in 0..ecc {
        let d = (1..=len.min(c.len() - 1)).fold(s[i], |d, j| d ^ mul(c[j], s[i - j]));
        if d == 0 {
            gap += 1;
            continue;
        }
        let before = c.clone();
        let k = div(d, last);
        c.resize(c.len().max(old.len() + gap), 0);
        for (j, &o) in old.iter().enumerate() {
            c[j + gap] ^= mul(k, o);
        }
        if 2 * len <= i {
            (len, old, last, gap) = (i + 1 - len, before, d, 1);
        } else {
            gap += 1;
        }
    }
    if len * 2 > ecc {
        return None;
    }
    let value = |p: &[u8], x: u8| p.iter().rev().fold(0, |v, &k| mul(v, x) ^ k);
    // Forney: the size of each error follows from its place.
    let omega: Vec<u8> = (0..ecc).map(|i| (0..=i.min(c.len() - 1)).fold(0, |v, j| v ^ mul(c[j], s[i - j]))).collect();
    let slope: Vec<u8> = (1..c.len()).map(|i| if i % 2 == 1 { c[i] } else { 0 }).collect();
    let mut fixed = 0;
    for i in 0..block.len() {
        let power = block.len() - 1 - i;
        let inverse = pow(255 - power % 255);
        if value(&c, inverse) == 0 {
            let bottom = value(&slope, inverse);
            if bottom == 0 {
                return None;
            }
            block[i] ^= mul(pow(power), div(value(&omega, inverse), bottom));
            fixed += 1;
        }
    }
    (fixed == len && check(block).iter().all(|&v| v == 0)).then_some(())
}

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Option<usize> {
        if self.at + n > self.data.len() * 8 {
            return None;
        }
        let v = (self.at..self.at + n).fold(0, |v, i| v << 1 | (self.data[i / 8] >> (7 - i % 8) & 1) as usize);
        self.at += n;
        Some(v)
    }
}

fn contents(data: &[u8], version: usize) -> Option<String> {
    const SHIFT_JIS: u32 = 932;
    let mut r = Reader { data, at: 0 };
    let mut out = String::new();
    let mut charset = 0;
    // Bytes from consecutive segments belong together, in case a character was split.
    let mut raw: Vec<u8> = Vec::new();
    let flush = |raw: &mut Vec<u8>, out: &mut String, charset: usize| {
        let bytes = std::mem::take(raw);
        match String::from_utf8(bytes) {
            Ok(s) => out.push_str(&s),
            Err(e) if charset == 20 => out.push_str(&crate::sys::from_code_page(e.as_bytes(), SHIFT_JIS)),
            Err(e) => out.extend(e.as_bytes().iter().map(|&b| b as char)), // Latin-1
        }
    };
    while let Some(mode) = r.take(4) {
        if mode != 4 {
            flush(&mut raw, &mut out, charset);
        }
        match mode {
            0 => break,
            1 => {
                let mut n = r.take(length_bits(0, version))?;
                while n > 0 {
                    let k = n.min(3);
                    let v = r.take(k * 3 + 1)?;
                    if v >= 10usize.pow(k as u32) {
                        return None;
                    }
                    out.push_str(&format!("{v:0k$}"));
                    n -= k;
                }
            }
            2 => {
                let mut n = r.take(length_bits(1, version))?;
                while n > 0 {
                    let k = n.min(2);
                    let v = r.take(k * 5 + 1)?;
                    if k == 2 {
                        out.push(*ALPHANUMERIC.get(v / 45)? as char);
                    }
                    out.push(*ALPHANUMERIC.get(v % 45)? as char);
                    n -= k;
                }
            }
            4 => {
                for _ in 0..r.take(length_bits(2, version))? {
                    raw.push(r.take(8)? as u8);
                }
            }
            8 => {
                let n = r.take([8, 10, 12][(version > 9) as usize + (version > 26) as usize])?;
                let mut kanji = Vec::with_capacity(n * 2);
                for _ in 0..n {
                    let v = r.take(13)?;
                    let v = ((v / 0xC0) << 8) | (v % 0xC0);
                    let v = v + if v < 0x1F00 { 0x8140 } else { 0xC140 };
                    kanji.extend([(v >> 8) as u8, v as u8]);
                }
                out.push_str(&crate::sys::from_code_page(&kanji, SHIFT_JIS));
            }
            7 => {
                charset = match r.take(8)? {
                    v if v < 0x80 => v,
                    v if v < 0xC0 => (v & 0x3F) << 8 | r.take(8)?,
                    v => (v & 0x1F) << 16 | r.take(16)?,
                };
            }
            3 => {
                r.take(16)?; // one of several parts that belong together
            }
            5 => {}
            9 => {
                r.take(8)?;
            }
            _ => return None,
        }
    }
    flush(&mut raw, &mut out, charset);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::super::{encode, protected};
    use super::*;
    use crate::codec::testing::Rng;
    use crate::gfx::Rect;

    fn text(r: &mut Rng, n: usize) -> String {
        (0..n).map(|_| (b' ' + (r.next() % 95) as u8) as char).collect()
    }

    /// Puts a code on a busy page, seen through `view` (corners in pixels).
    fn scene(g: &Grid, corners: [Pt; 4], w: i32, h: i32, invert: bool) -> Bitmap {
        let mut b = Bitmap::new(w, h, 0xFFE8_E8EC);
        for y in 0..h / 24 {
            for x in 0..w {
                if (x / 3 * 7 + y * 5) % 11 < 5 {
                    for k in 0..7 {
                        b.px[((y * 24 + k) * w + x) as usize] = 0xFF30_3030;
                    }
                }
            }
        }
        let v = tilted(corners[0], corners[1], corners[3], corners[2], 1.0).unwrap();
        let n = g.size as i32 + 8;
        let mut cv = crate::gfx::Canvas::new(&mut b);
        let mut paint = |x: i32, y: i32, w: i32, h: i32, dark: bool| {
            let p = |x: i32, y: i32| v.at(x as f32 / n as f32, y as f32 / n as f32);
            let c = crate::gfx::Color::rgb(if dark != invert { 0x20_2020 } else { 0xF4_F4F4 });
            let mut quad = [p(x, y), p(x + w, y), p(x + w, y + h), p(x, y + h)];
            let turn = (quad[1].0 - quad[0].0) * (quad[2].1 - quad[0].1) - (quad[1].1 - quad[0].1) * (quad[2].0 - quad[0].0);
            if turn < 0.0 {
                quad.reverse();
            }
            cv.convex(&quad, c);
        };
        paint(0, 0, n, n, false);
        for y in 0..g.size {
            let mut x = 0;
            while x < g.size {
                let run = g.dark[y * g.size + x..(y + 1) * g.size].iter().take_while(|&&d| d).count();
                if run > 0 {
                    paint(x as i32 + 4, y as i32 + 4, run as i32, 1, true);
                }
                x += run + 1;
            }
        }
        b
    }

    #[test]
    fn reads_what_the_encoder_writes() {
        let mut r = Rng(3);
        for n in [1, 14, 60, 150, 400, 900] {
            let t = text(&mut r, n);
            assert_eq!(read(&encode(&t).unwrap().picture(3)), [t]);
        }
        for t in ["0012345678", "HELLO WORLD $10", "https://example.com/?q=1", "Grüße, 日本語 🎉"] {
            for scale in [1, 2, 5, 17] {
                assert_eq!(read(&encode(t).unwrap().picture(scale)), [t], "scale {scale}");
            }
        }
    }

    #[test]
    fn repairs_as_many_bytes_as_promised() {
        let mut r = Rng(11);
        let g = encode(&"x".repeat(40)).unwrap();
        let clean = g.picture(4);
        // A logo over the middle, about a tenth of the code.
        let mut b = clean.clone();
        let c = b.w / 2;
        let k = b.w / 9;
        crate::gfx::Canvas::new(&mut b).fill(Rect::new(c - k, c - k, 2 * k, 2 * k), crate::gfx::Color::rgb(0x3060C0));
        assert_eq!(read(&b), ["x".repeat(40)]);

        let l = layout(5, 1);
        let mut block: Vec<u8> = (0..43).map(|_| r.next() as u8).collect();
        block.extend(vec![0; l.ecc]);
        // Make it valid by repairing only the correction bytes: encode through `qr`.
        let good = protected(&block[..43], l.ecc);
        for wrong in [0, 1, 5, l.ecc / 2] {
            let mut bad = good.clone();
            let mut at: Vec<usize> = (0..bad.len()).collect();
            for _ in 0..wrong {
                let i = at.swap_remove(r.next() as usize % at.len());
                bad[i] ^= (r.next() % 255 + 1) as u8;
            }
            assert_eq!(repair(&mut bad, l.ecc), Some(()), "{wrong} wrong");
            assert!(bad == good, "{wrong} wrong");
        }
        let mut bad = good.clone();
        bad.iter_mut().step_by(3).for_each(|b| *b ^= 0x55);
        assert!(repair(&mut bad, l.ecc).is_none());
    }

    #[test]
    fn reads_turned_tilted_mirrored_and_inverted_codes() {
        let short = "https://example.com/a/long/enough/address";
        let mut r = Rng(8);
        let long = text(&mut r, 180);
        for t in [short, &long] {
            let g = encode(t).unwrap();
            for deg in [0.0f32, 7.0, 45.0, 90.0, 133.0, 180.0, 270.0] {
                let (s, c) = deg.to_radians().sin_cos();
                let p = |x: f32, y: f32| (350.0 + (x * c - y * s) * 220.0, 350.0 + (x * s + y * c) * 220.0);
                let flat = [p(-1.0, -1.0), p(1.0, -1.0), p(1.0, 1.0), p(-1.0, 1.0)];
                assert_eq!(read(&scene(&g, flat, 700, 700, false)), [t], "{deg} degrees");
                assert_eq!(read(&scene(&g, flat, 700, 700, true)), [t], "inverted, {deg} degrees");
            }
            let tilted = [(120.0, 90.0), (560.0, 150.0), (600.0, 560.0), (90.0, 610.0)];
            assert_eq!(read(&scene(&g, tilted, 700, 700, false)), [t], "tilted");
            let mirrored = [(600.0, 100.0), (100.0, 100.0), (100.0, 600.0), (600.0, 600.0)];
            assert_eq!(read(&scene(&g, mirrored, 700, 700, false)), [t], "mirrored");
        }
    }

    #[test]
    fn finds_several_codes_and_nothing_in_noise() {
        let mut page = Bitmap::new(900, 500, 0xFFFF_FFFF);
        for (i, t) in ["first", "second", "third"].iter().enumerate() {
            let b = encode(t).unwrap().picture(5 + i as i32);
            crate::gfx::Canvas::new(&mut page).blit(&b, 10 + i as i32 * 290, 20 + i as i32 * 60);
        }
        assert_eq!(read(&page), ["first", "second", "third"]);
        let mut r = Rng(77);
        let noise = Bitmap { w: 600, h: 400, px: (0..240_000).map(|_| 0xFF00_0000 | (r.next() & 0xFF_FFFF)).collect() };
        assert!(read(&noise).is_empty());
        assert!(read(&Bitmap::new(1, 1, 0)).is_empty());
    }

    /// Reads files made by `scratch` scripts: `target/samples/qr-in/*.png` with a `.txt` each.
    #[test]
    #[ignore = "needs samples made by another program"]
    fn reads_foreign_samples() {
        let (mut good, mut all) = (0, 0);
        for f in std::fs::read_dir("target/samples/qr-in").unwrap().flatten() {
            let p = f.path();
            if p.extension().is_none_or(|e| e != "png") {
                continue;
            }
            let want = std::fs::read_to_string(p.with_extension("txt")).unwrap();
            let image = crate::codec::decode(&std::fs::read(&p).unwrap()).unwrap();
            let t = std::time::Instant::now();
            let got = read(&image);
            all += 1;
            if got == [want.as_str()] {
                good += 1;
            } else {
                println!("{} {:?} {:?}", p.display(), got.len(), t.elapsed());
            }
        }
        println!("read {good} of {all}");
    }
}
