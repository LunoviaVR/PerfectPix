//! Animated GIF, written frame by frame. Each frame stores only what changed, with up to
//! 255 colours picked for exactly those pixels.

use std::io::{self, Write};

/// Marks a pixel that stays as it was. Real pixels always have their top byte cleared.
const SAME: u32 = 0xFF00_0000;
const EMPTY: u32 = u32::MAX;

pub struct Gif<W: Write> {
    out: W,
    w: usize,
    h: usize,
    /// What a viewer shows right now.
    shown: Vec<u32>,
    /// The latest frame, waiting for the next one to say how long it lasts.
    waiting: Option<Image>,
    palette: Quantizer,
    since: u64,
}

struct Image {
    at: [u16; 4],
    colors: Vec<[u8; 3]>,
    transparent: Option<u8>,
    data: Vec<u8>,
}

impl<W: Write> Gif<W> {
    pub fn new(mut out: W, w: i32, h: i32) -> io::Result<Gif<W>> {
        out.write_all(b"GIF89a")?;
        for v in [w as u16, h as u16] {
            out.write_all(&v.to_le_bytes())?;
        }
        out.write_all(&[0x70, 0, 0])?; // no shared palette
        out.write_all(b"\x21\xFF\x0BNETSCAPE2.0\x03\x01\0\0\0")?; // repeat forever
        let (w, h) = (w as usize, h as usize);
        Ok(Gif { out, w, h, shown: Vec::new(), waiting: None, palette: Quantizer::new(), since: 0 })
    }

    /// Shows `px` from `at` hundredths of a second after the start.
    pub fn frame(&mut self, px: &[u32], at: u64) -> io::Result<()> {
        let first = self.shown.is_empty();
        let (mut x0, mut y0, mut x1, mut y1) = (0, 0, self.w, self.h);
        if first {
            self.shown = px.iter().map(|p| p & 0xFF_FFFF).collect();
        } else {
            (x0, y0, x1, y1) = (self.w, self.h, 0, 0);
            for (y, (new, old)) in px.chunks_exact(self.w).zip(self.shown.chunks_exact(self.w)).enumerate() {
                let differs = |(a, b): (&u32, &u32)| (a ^ b) & 0xFF_FFFF != 0;
                if let Some(l) = new.iter().zip(old).position(differs) {
                    let r = new.iter().zip(old).rposition(differs).unwrap_or(l);
                    (x0, x1) = (x0.min(l), x1.max(r + 1));
                    (y0, y1) = (y0.min(y), y + 1);
                }
            }
            if x0 >= x1 {
                return Ok(()); // the waiting frame simply lasts longer
            }
        }
        let mut area = Vec::with_capacity((x1 - x0) * (y1 - y0));
        for y in y0..y1 {
            let span = y * self.w + x0..y * self.w + x1;
            for (old, new) in self.shown[span.clone()].iter_mut().zip(&px[span]) {
                let new = new & 0xFF_FFFF;
                area.push(if !first && *old == new { SAME } else { new });
                *old = new;
            }
        }
        self.flush(at)?;
        let (indices, colors, transparent) = self.palette.reduce(&area);
        let data = lzw(&indices, code_size(colors.len()));
        let at16 = [x0, y0, x1 - x0, y1 - y0].map(|v| v as u16);
        self.waiting = Some(Image { at: at16, colors, transparent, data });
        self.since = at;
        Ok(())
    }

    /// Ends the animation `at` hundredths of a second after the start.
    pub fn finish(mut self, at: u64) -> io::Result<W> {
        self.flush(at.max(self.since + 2))?;
        self.out.write_all(&[0x3B])?;
        self.out.flush()?;
        Ok(self.out)
    }

    fn flush(&mut self, until: u64) -> io::Result<()> {
        let Some(image) = self.waiting.take() else { return Ok(()) };
        const LONGEST: u64 = 65_000;
        let mut left = until.saturating_sub(self.since);
        self.write(&image, left.min(LONGEST))?;
        while left > LONGEST {
            // A frame can only last eleven minutes; one invisible pixel extends it.
            left -= LONGEST;
            let nothing = Image {
                at: [0, 0, 1, 1], colors: vec![[0; 3]; 2], transparent: Some(0), data: lzw(&[0], 2),
            };
            self.write(&nothing, left.min(LONGEST))?;
        }
        Ok(())
    }

    fn write(&mut self, i: &Image, delay: u64) -> io::Result<()> {
        let bits = code_size(i.colors.len()).max(1);
        // Graphic control: keep the picture, and which index is see-through.
        let flags = 1 << 2 | i.transparent.is_some() as u8;
        let d = (delay as u16).to_le_bytes();
        self.out.write_all(&[0x21, 0xF9, 4, flags, d[0], d[1], i.transparent.unwrap_or(0), 0, 0x2C])?;
        for v in i.at {
            self.out.write_all(&v.to_le_bytes())?;
        }
        self.out.write_all(&[0x80 | (bits - 1)])?;
        let mut table = i.colors.concat();
        table.resize(3 << bits, 0);
        self.out.write_all(&table)?;
        self.out.write_all(&[bits.max(2)])?;
        for block in i.data.chunks(255) {
            self.out.write_all(&[block.len() as u8])?;
            self.out.write_all(block)?;
        }
        self.out.write_all(&[0])
    }
}

/// Bits per palette index. The format does not allow fewer than two for the data.
fn code_size(colors: usize) -> u8 {
    colors.max(4).next_power_of_two().trailing_zeros() as u8
}

/// Dictionary compression with codes that grow from `bits + 1` to 12 bits.
fn lzw(indices: &[u8], bits: u8) -> Vec<u8> {
    const SLOTS: usize = 1 << 14;
    let clear = 1u32 << bits;
    let mut table = vec![(EMPTY, 0u16); SLOTS];
    let mut next = clear + 2;
    let mut size = bits as u32 + 1;
    let (mut hold, mut held) = (0u32, 0);
    let mut out = Vec::with_capacity(indices.len() / 4 + 16);
    let mut put = |code: u32, size: u32| {
        hold |= code << held;
        held += size;
        while held >= 8 {
            out.push(hold as u8);
            hold >>= 8;
            held -= 8;
        }
    };
    put(clear, size);
    let mut prefix = indices[0] as u32;
    for &i in &indices[1..] {
        let key = prefix << 8 | i as u32;
        let mut at = (key.wrapping_mul(0x9E37_79B1) >> 18) as usize;
        while table[at].0 != EMPTY && table[at].0 != key {
            at = (at + 1) % SLOTS;
        }
        if table[at].0 == key {
            prefix = table[at].1 as u32;
            continue;
        }
        put(prefix, size);
        prefix = i as u32;
        if next < 4096 {
            table[at] = (key, next as u16);
            if next == 1 << size {
                size += 1;
            }
            next += 1;
        } else {
            put(clear, size);
            table.fill((EMPTY, 0));
            next = clear + 2;
            size = bits as u32 + 1;
        }
    }
    put(prefix, size);
    // The reader has added one more entry by now, which can be the one that widens codes.
    if next == 1 << size && size < 12 {
        size += 1;
    }
    put(clear + 1, size);
    put(0, 7);
    out
}

/// Picks a palette: exact while there are few colours, otherwise by repeatedly splitting
/// the group whose members differ most from their average.
struct Quantizer {
    /// Per 5-bit-per-channel cell: count and channel sums.
    cells: Vec<[u64; 4]>,
    index: Vec<u8>,
}

fn cell_of(p: u32) -> usize {
    ((p >> 9 & 0x7C00) | (p >> 6 & 0x3E0) | (p >> 3 & 0x1F)) as usize
}

fn channels(p: u32) -> [u8; 3] {
    [(p >> 16) as u8, (p >> 8) as u8, p as u8]
}

struct Group {
    cells: Vec<u16>,
    mean: [f64; 3],
    /// Channel that varies most, and the total error across all channels.
    axis: usize,
    error: f64,
}

/// Colour numbers, the colours, and which number is see-through.
type Reduced = (Vec<u8>, Vec<[u8; 3]>, Option<u8>);

impl Quantizer {
    fn new() -> Quantizer {
        Quantizer { cells: vec![[0; 4]; 1 << 15], index: vec![0; 1 << 15] }
    }

    fn reduce(&mut self, px: &[u32]) -> Reduced {
        let see_through = px.contains(&SAME);
        let room = 256 - see_through as usize;
        self.exact(px, room).unwrap_or_else(|| self.split(px, room, see_through))
    }

    fn exact(&self, px: &[u32], room: usize) -> Option<Reduced> {
        let mut slots = [(EMPTY, 0u8); 1024];
        let (mut colors, mut transparent) = (Vec::new(), None);
        let mut out = Vec::with_capacity(px.len());
        let mut last = (EMPTY, 0u8);
        for &p in px {
            if p != last.0 {
                let mut at = (p.wrapping_mul(0x9E37_79B1) >> 22) as usize;
                while slots[at].0 != EMPTY && slots[at].0 != p {
                    at = (at + 1) % 1024;
                }
                if slots[at].0 == EMPTY {
                    if p != SAME && colors.len() - transparent.is_some() as usize == room {
                        return None;
                    }
                    slots[at] = (p, colors.len() as u8);
                    if p == SAME {
                        transparent = Some(colors.len() as u8);
                    }
                    colors.push(channels(p));
                }
                last = slots[at];
            }
            out.push(last.1);
        }
        Some((out, colors, transparent))
    }

    fn split(&mut self, px: &[u32], room: usize, see_through: bool) -> Reduced {
        self.cells.fill([0; 4]);
        for &p in px.iter().filter(|&&p| p != SAME) {
            let c = &mut self.cells[cell_of(p)];
            let [r, g, b] = channels(p);
            *c = [c[0] + 1, c[1] + r as u64, c[2] + g as u64, c[3] + b as u64];
        }
        let used = (0..self.cells.len()).filter(|&i| self.cells[i][0] > 0).map(|i| i as u16).collect();
        let mut groups = vec![self.group(used)];
        while groups.len() < room {
            let worst = (0..groups.len()).max_by(|&a, &b| groups[a].error.total_cmp(&groups[b].error));
            let Some(at) = worst.filter(|&i| groups[i].error > 0.0) else { break };
            let g = groups.swap_remove(at);
            let (low, high): (Vec<u16>, Vec<u16>) =
                g.cells.iter().partition(|&&c| self.level(c, g.axis) <= g.mean[g.axis]);
            groups.push(self.group(low));
            groups.push(self.group(high));
        }
        for (i, g) in groups.iter().enumerate() {
            g.cells.iter().for_each(|&c| self.index[c as usize] = i as u8);
        }
        let mut colors: Vec<[u8; 3]> = groups.iter().map(|g| g.mean.map(|m| m.round() as u8)).collect();
        let transparent = see_through.then_some(colors.len() as u8);
        if see_through {
            colors.push([0; 3]);
        }
        let hole = transparent.unwrap_or(0);
        let out = px.iter().map(|&p| if p == SAME { hole } else { self.index[cell_of(p)] }).collect();
        (out, colors, transparent)
    }

    /// Average of one channel (0 to 2) within a cell.
    fn level(&self, cell: u16, channel: usize) -> f64 {
        let c = &self.cells[cell as usize];
        c[channel + 1] as f64 / c[0] as f64
    }

    fn group(&self, cells: Vec<u16>) -> Group {
        let (mut n, mut sum, mut squares) = (0.0, [0.0; 3], [0.0; 3]);
        for &c in &cells {
            let count = self.cells[c as usize][0] as f64;
            n += count;
            for i in 0..3 {
                let v = self.level(c, i);
                sum[i] += v * count;
                squares[i] += v * v * count;
            }
        }
        let mean = sum.map(|s| s / f64::max(n, 1.0));
        let spread: [f64; 3] = std::array::from_fn(|i| squares[i] - mean[i] * sum[i]);
        let axis = (0..3).max_by(|&a, &b| spread[a].total_cmp(&spread[b])).unwrap_or(0);
        // One cell cannot be split further; rounding could otherwise leave it an error.
        let error = if cells.len() < 2 || spread[axis] < 1e-3 { 0.0 } else { spread.iter().sum() };
        Group { cells, mean, axis, error }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::testing::{Rng, screenshot_like};

    fn unlzw(data: &[u8], bits: u8) -> Vec<u8> {
        let clear = 1usize << bits;
        let reset = || (0..clear + 2).map(|i| if i < clear { vec![i as u8] } else { vec![] }).collect::<Vec<_>>();
        let mut table = reset();
        let (mut size, mut at) = (bits as usize + 1, 0);
        let mut last: Option<usize> = None;
        let mut out = Vec::new();
        loop {
            let code = (0..size).fold(0, |c, i| c | (data[(at + i) / 8] as usize >> ((at + i) % 8) & 1) << i);
            at += size;
            if code == clear {
                (table, size, last) = (reset(), bits as usize + 1, None);
                continue;
            }
            if code == clear + 1 {
                return out;
            }
            if let Some(l) = last {
                let first = if code < table.len() { table[code][0] } else { table[l][0] };
                if table.len() < 4096 {
                    let mut e = table[l].clone();
                    e.push(first);
                    table.push(e);
                }
            }
            out.extend(&table[code]);
            last = Some(code);
            if table.len() == 1 << size && size < 12 {
                size += 1;
            }
        }
    }

    #[test]
    fn compression_round_trips() {
        let mut r = Rng(7);
        for bits in [2u8, 5, 8] {
            for n in [1usize, 2, 3, 700, 70_000] {
                let noise: Vec<u8> = (0..n).map(|_| (r.next() % (1 << bits)) as u8).collect();
                let runs: Vec<u8> = (0..n).map(|i| (i / 97 % (1 << bits)) as u8).collect();
                for v in [noise, runs] {
                    assert!(unlzw(&lzw(&v, bits), bits) == v, "{bits} bits, {n} long");
                }
            }
        }
    }

    #[test]
    fn few_colours_stay_exact_and_many_stay_close() {
        let mut q = Quantizer::new();
        let few: Vec<u32> = (0..5000).map(|i| if i % 7 == 0 { SAME } else { i % 255 * 0x01_0203 }).collect();
        let (idx, colors, hole) = q.reduce(&few);
        assert_eq!(colors.len(), 256);
        for (p, i) in few.iter().zip(&idx) {
            assert!(if *p == SAME { hole == Some(*i) } else { channels(*p) == colors[*i as usize] });
        }
        let many: Vec<u32> = screenshot_like(400, 300).px.iter().map(|p| p & 0xFF_FFFF).collect();
        let (idx, colors, hole) = q.reduce(&many);
        assert_eq!((colors.len(), hole), (256, None));
        let error: u64 = many.iter().zip(&idx).map(|(p, i)| {
            let (a, b) = (channels(*p), colors[*i as usize]);
            (0..3).map(|c| (a[c] as i64 - b[c] as i64).pow(2) as u64).sum::<u64>()
        }).sum();
        let mse = error as f64 / many.len() as f64 / 3.0;
        assert!(mse < 60.0, "mean squared error {mse}");
    }

    /// For other programs to check: a square moving over a photo-like background.
    #[test]
    #[ignore = "writes files to target/samples"]
    fn write_sample() {
        std::fs::create_dir_all("target/samples").unwrap();
        let back = screenshot_like(320, 200);
        let mut g = Gif::new(std::fs::File::create("target/samples/a.gif").unwrap(), 320, 200).unwrap();
        for i in 0..20u64 {
            let mut b = back.clone();
            let i2 = i.min(14) as i32; // the last ones do not change
            crate::gfx::Canvas::new(&mut b).fill(
                crate::gfx::Rect::new(i2 * 15, 60, 40, 40), crate::gfx::Color::rgb(0xFF_0000),
            );
            g.frame(&b.px, i * 10).unwrap();
        }
        g.finish(200).unwrap();
    }
}
