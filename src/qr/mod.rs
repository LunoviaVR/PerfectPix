//! Making QR codes (ISO/IEC 18004). `read` finds and reads them.

pub mod read;

use crate::gfx::Bitmap;

/// Error correction levels, weakest first.
const LEVELS: usize = 4;
/// How each level is written in the format information.
pub const LEVEL_BITS: [u32; LEVELS] = [1, 0, 3, 2];
const L: usize = 0;
const M: usize = 1;

/// Error correction bytes in each block, by level and version.
const ECC_LEN: [[u8; 40]; LEVELS] = [
    [
        7, 10, 15, 20, 26, 18, 20, 24, 30, 18, 20, 24, 26, 30, 22, 24, 28, 30, 28, 28, 28, 28, 30, 30, 26, 28, 30, 30,
        30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30,
    ],
    [
        10, 16, 26, 18, 24, 16, 18, 22, 22, 26, 30, 22, 22, 24, 24, 28, 28, 26, 26, 26, 26, 28, 28, 28, 28, 28, 28, 28,
        28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28,
    ],
    [
        13, 22, 18, 26, 18, 24, 18, 22, 20, 24, 28, 26, 24, 20, 30, 24, 28, 28, 26, 30, 28, 30, 30, 30, 30, 28, 30, 30,
        30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30,
    ],
    [
        17, 28, 22, 16, 22, 28, 26, 26, 24, 28, 24, 28, 22, 24, 24, 30, 28, 28, 26, 28, 30, 24, 30, 30, 30, 30, 30, 30,
        30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30,
    ],
];

/// Number of blocks the data is split into, by level and version.
const BLOCKS: [[u8; 40]; LEVELS] = [
    [
        1, 1, 1, 1, 1, 2, 2, 2, 2, 4, 4, 4, 4, 4, 6, 6, 6, 6, 7, 8, 8, 9, 9, 10, 12, 12, 12, 13, 14, 15, 16, 17, 18, 19,
        19, 20, 21, 22, 24, 25,
    ],
    [
        1, 1, 1, 2, 2, 4, 4, 4, 5, 5, 5, 8, 9, 9, 10, 10, 11, 13, 14, 16, 17, 17, 18, 20, 21, 23, 25, 26, 28, 29, 31,
        33, 35, 37, 38, 40, 43, 45, 47, 49,
    ],
    [
        1, 1, 2, 2, 4, 4, 6, 6, 8, 8, 8, 10, 12, 16, 12, 17, 16, 18, 21, 20, 23, 23, 25, 27, 29, 34, 34, 35, 38, 40, 43,
        45, 48, 51, 53, 56, 59, 62, 65, 68,
    ],
    [
        1, 1, 2, 4, 4, 4, 5, 6, 8, 8, 11, 11, 16, 16, 18, 16, 19, 21, 25, 25, 25, 34, 30, 32, 35, 37, 40, 42, 45, 48,
        51, 54, 57, 60, 63, 66, 70, 74, 77, 81,
    ],
];

/// The symbols of the alphanumeric mode, in order.
pub const ALPHANUMERIC: &[u8; 45] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ $%*+-./:";

/// How the bytes of a symbol are divided.
pub struct Layout {
    pub blocks: usize,
    pub ecc: usize,
    /// Bytes in a short block, error correction included. Long ones have one more.
    pub short: usize,
    pub short_blocks: usize,
    pub total: usize,
}

pub fn layout(version: usize, level: usize) -> Layout {
    let total = data_modules(version) / 8;
    let blocks = BLOCKS[level][version - 1] as usize;
    Layout {
        blocks,
        ecc: ECC_LEN[level][version - 1] as usize,
        short: total / blocks,
        short_blocks: blocks - total % blocks,
        total,
    }
}

/// Modules left for data once every fixed pattern is placed.
fn data_modules(v: usize) -> usize {
    let mut n = (16 * v + 128) * v + 64;
    if v >= 2 {
        let a = v / 7 + 2;
        n -= (25 * a - 10) * a - 55;
        if v >= 7 {
            n -= 36;
        }
    }
    n
}

pub fn alignment_positions(v: usize) -> Vec<usize> {
    if v == 1 {
        return Vec::new();
    }
    let n = v / 7 + 2;
    let step = if v == 32 { 26 } else { (v * 4 + n * 2 + 1) / (n * 2 - 2) * 2 };
    let last = v * 4 + 10;
    let mut p: Vec<usize> = (0..n - 1).map(|i| last - i * step).collect();
    p.push(6);
    p.reverse();
    p
}

pub fn mask(kind: u32, x: usize, y: usize) -> bool {
    match kind {
        0 => (x + y).is_multiple_of(2),
        1 => y.is_multiple_of(2),
        2 => x.is_multiple_of(3),
        3 => (x + y).is_multiple_of(3),
        4 => (x / 3 + y / 2).is_multiple_of(2),
        5 => x * y % 2 + x * y % 3 == 0,
        6 => (x * y % 2 + x * y % 3).is_multiple_of(2),
        _ => ((x + y) % 2 + x * y % 3).is_multiple_of(2),
    }
}

/// The 15 bits that say which level and mask were used.
pub fn format_bits(level: usize, mask: u32) -> u32 {
    let data = LEVEL_BITS[level] << 3 | mask;
    let rem = (0..10).fold(data, |r, _| (r << 1) ^ ((r >> 9) * 0x537));
    (data << 10 | rem) ^ 0x5412
}

fn version_bits(v: usize) -> u32 {
    let rem = (0..12).fold(v as u32, |r, _| (r << 1) ^ ((r >> 11) * 0x1F25));
    (v as u32) << 12 | rem
}

/// Where bit `i` of the format information is, in both copies.
pub fn format_places(size: usize, i: usize) -> [(usize, usize); 2] {
    let first = match i {
        0..=5 => (8, i),
        6 => (8, 7),
        7 => (8, 8),
        8 => (7, 8),
        _ => (14 - i, 8),
    };
    let second = if i < 8 { (size - 1 - i, 8) } else { (8, size - 15 + i) };
    [first, second]
}

/// Arithmetic on bytes as the error correction defines it.
pub mod field {
    const fn tables() -> ([u8; 512], [u8; 256]) {
        let (mut exp, mut log) = ([0u8; 512], [0u8; 256]);
        let mut x = 1u32;
        let mut i = 0;
        while i < 255 {
            exp[i] = x as u8;
            exp[i + 255] = x as u8;
            log[x as usize] = i as u8;
            x <<= 1;
            if x & 0x100 != 0 {
                x ^= 0x11D;
            }
            i += 1;
        }
        (exp, log)
    }
    static TABLES: ([u8; 512], [u8; 256]) = tables();

    pub fn mul(a: u8, b: u8) -> u8 {
        if a == 0 || b == 0 { 0 } else { TABLES.0[TABLES.1[a as usize] as usize + TABLES.1[b as usize] as usize] }
    }

    pub fn div(a: u8, b: u8) -> u8 {
        if a == 0 { 0 } else { TABLES.0[TABLES.1[a as usize] as usize + 255 - TABLES.1[b as usize] as usize] }
    }

    /// 2 to the power `n`.
    pub fn pow(n: usize) -> u8 {
        TABLES.0[n % 255]
    }
}

/// The error correction bytes for a block.
fn correction(data: &[u8], n: usize) -> Vec<u8> {
    // Product of (x - 2^i), without the leading 1.
    let mut divisor = vec![0u8; n];
    divisor[n - 1] = 1;
    for i in 0..n {
        for j in 0..n {
            divisor[j] = field::mul(divisor[j], field::pow(i)) ^ divisor.get(j + 1).copied().unwrap_or(0);
        }
    }
    let mut rem = vec![0u8; n];
    for &b in data {
        let k = b ^ rem.remove(0);
        rem.push(0);
        for (r, d) in rem.iter_mut().zip(&divisor) {
            *r ^= field::mul(*d, k);
        }
    }
    rem
}

/// A block with its correction bytes, for tests of the repair.
#[cfg(test)]
pub fn protected(data: &[u8], n: usize) -> Vec<u8> {
    [data, &correction(data, n)].concat()
}

/// A square of modules, some of them fixed.
#[derive(Clone)]
pub struct Grid {
    pub size: usize,
    pub dark: Vec<bool>,
    /// Part of a pattern rather than data.
    pub fixed: Vec<bool>,
}

impl Grid {
    /// Everything that is the same in all symbols of a version. The places for the format
    /// information are marked, but empty.
    pub fn patterns(version: usize) -> Grid {
        let size = version * 4 + 17;
        let mut g = Grid { size, dark: vec![false; size * size], fixed: vec![false; size * size] };
        for i in 0..size {
            g.fix(6, i, i % 2 == 0);
            g.fix(i, 6, i % 2 == 0);
        }
        for (cx, cy) in [(3, 3), (size as i32 - 4, 3), (3, size as i32 - 4)] {
            for dy in -4i32..=4 {
                for dx in -4i32..=4 {
                    let (x, y) = (cx + dx, cy + dy);
                    if (0..size as i32).contains(&x) && (0..size as i32).contains(&y) {
                        let ring = dx.abs().max(dy.abs());
                        g.fix(x as usize, y as usize, ring != 2 && ring != 4);
                    }
                }
            }
        }
        let places = alignment_positions(version);
        let last = places.len().saturating_sub(1);
        for (i, &x) in places.iter().enumerate() {
            for (j, &y) in places.iter().enumerate() {
                if matches!((i, j), (0, 0)) || (i, j) == (0, last) || (i, j) == (last, 0) {
                    continue; // a finder pattern is there
                }
                for dy in 0..5usize {
                    for dx in 0..5usize {
                        let ring = dx.abs_diff(2).max(dy.abs_diff(2));
                        g.fix(x + dx - 2, y + dy - 2, ring != 1);
                    }
                }
            }
        }
        for i in 0..15 {
            for (x, y) in format_places(size, i) {
                g.fix(x, y, false);
            }
        }
        g.fix(8, size - 8, true);
        if version >= 7 {
            let bits = version_bits(version);
            for i in 0..18 {
                let (a, b) = (size - 11 + i % 3, i / 3);
                g.fix(a, b, bits >> i & 1 == 1);
                g.fix(b, a, bits >> i & 1 == 1);
            }
        }
        g
    }

    fn fix(&mut self, x: usize, y: usize, dark: bool) {
        self.dark[y * self.size + x] = dark;
        self.fixed[y * self.size + x] = true;
    }

    /// The places for data, in the order they are filled: up and down in columns of two.
    pub fn path(&self) -> Vec<usize> {
        let n = self.size;
        let mut out = Vec::with_capacity(n * n);
        let mut right = n - 1;
        loop {
            for step in 0..n {
                let y = if (right + 1) & 2 == 0 { n - 1 - step } else { step };
                for x in [right, right - 1] {
                    if !self.fixed[y * n + x] {
                        out.push(y * n + x);
                    }
                }
            }
            match right {
                1 => return out,
                8 => right = 5, // the timing column is skipped
                _ => right -= 2,
            }
        }
    }

    fn write_format(&mut self, level: usize, mask: u32) {
        let bits = format_bits(level, mask);
        for i in 0..15 {
            for (x, y) in format_places(self.size, i) {
                self.fix(x, y, bits >> i & 1 == 1);
            }
        }
    }

    /// How hard this would be to scan, by the rules of the standard.
    fn penalty(&self) -> i64 {
        let n = self.size;
        let at = |x: usize, y: usize| self.dark[y * n + x];
        let mut total = 0i64;
        for turned in [false, true] {
            for a in 0..n {
                let line: Vec<bool> = (0..n).map(|b| if turned { at(a, b) } else { at(b, a) }).collect();
                let mut run = 1;
                for i in 1..=n {
                    if i < n && line[i] == line[i - 1] {
                        run += 1;
                        continue;
                    }
                    if run >= 5 {
                        total += run - 2;
                    }
                    run = 1;
                }
                const FINDER: [bool; 7] = [true, false, true, true, true, false, true];
                for i in 0..=n - 7 {
                    if line[i..i + 7] == FINDER {
                        let light = |from: isize| (from..from + 4).all(|k| k < 0 || k >= n as isize || !line[k as usize]);
                        total += 40 * (light(i as isize - 4) || light(i as isize + 7)) as i64;
                    }
                }
            }
        }
        for y in 1..n {
            for x in 1..n {
                let c = at(x, y);
                total += 3 * (c == at(x - 1, y) && c == at(x, y - 1) && c == at(x - 1, y - 1)) as i64;
            }
        }
        let dark = self.dark.iter().filter(|&&d| d).count() as i64;
        let all = (n * n) as i64;
        total + (dark * 20 - all * 10).abs() / all * 10
    }

    /// Black on white with the empty border that scanners need.
    pub fn picture(&self, scale: i32) -> Bitmap {
        const MARGIN: i32 = 4;
        let n = self.size as i32;
        let w = (n + 2 * MARGIN) * scale;
        let mut b = Bitmap::new(w, w, 0xFFFF_FFFF);
        for (i, p) in b.px.iter_mut().enumerate() {
            let (x, y) = ((i as i32 % w) / scale - MARGIN, (i as i32 / w) / scale - MARGIN);
            if (0..n).contains(&x) && (0..n).contains(&y) && self.dark[(y * n + x) as usize] {
                *p = 0xFF00_0000;
            }
        }
        b
    }
}

/// A list of bits being written.
#[derive(Default)]
struct Bits(Vec<bool>);

impl Bits {
    fn put(&mut self, value: usize, n: usize) {
        self.0.extend((0..n).rev().map(|i| value >> i & 1 == 1));
    }
}

/// Bits in the length field, by mode (numeric, alphanumeric, bytes) and version.
pub fn length_bits(mode: usize, version: usize) -> usize {
    let row = match version {
        1..=9 => 0,
        10..=26 => 1,
        _ => 2,
    };
    [[10, 9, 8], [12, 11, 16], [14, 13, 16]][row][mode]
}

/// Makes the smallest symbol that holds the text, or nothing if it is too long.
pub fn encode(text: &str) -> Option<Grid> {
    let s = text.as_bytes();
    let code = |c: &u8| ALPHANUMERIC.iter().position(|a| a == c);
    let mode = if !s.is_empty() && s.iter().all(u8::is_ascii_digit) {
        0
    } else if !s.is_empty() && s.iter().all(|c| code(c).is_some()) {
        1
    } else {
        2
    };
    let mut body = Bits::default();
    match mode {
        0 => {
            for c in s.chunks(3) {
                let v = c.iter().fold(0, |v, d| v * 10 + (d - b'0') as usize);
                body.put(v, c.len() * 3 + 1);
            }
        }
        1 => {
            for c in s.chunks(2) {
                let v = c.iter().fold(0, |v, d| v * 45 + code(d).unwrap_or(0));
                body.put(v, c.len() * 5 + 1);
            }
        }
        _ => s.iter().for_each(|&b| body.put(b as usize, 8)),
    }
    let room = |v: usize, level: usize| {
        let l = layout(v, level);
        l.total - l.ecc * l.blocks
    };
    let need = |v: usize| 4 + length_bits(mode, v) + body.0.len();
    let fits = |v: usize, level: usize| s.len() < 1 << length_bits(mode, v) && need(v) <= room(v, level) * 8;
    // Medium strength, or low when the text is very long.
    let (version, level) = [M, L].iter().find_map(|&l| (1..=40).find(|&v| fits(v, l)).map(|v| (v, l)))?;
    // Stronger correction is free when the symbol does not have to grow for it.
    let level = (level..LEVELS).rev().find(|&l| fits(version, l)).unwrap_or(level);

    let mut bits = Bits::default();
    bits.put(1 << mode, 4);
    bits.put(s.len(), length_bits(mode, version));
    bits.0.extend(&body.0);
    let bytes = room(version, level);
    bits.put(0, (bytes * 8 - bits.0.len()).min(4));
    let mut data: Vec<u8> =
        bits.0.chunks(8).map(|c| c.iter().enumerate().fold(0, |b, (i, &on)| b | (on as u8) << (7 - i))).collect();
    let used = data.len();
    data.extend((used..bytes).map(|i| if (i - used).is_multiple_of(2) { 0xEC } else { 0x11 }));

    // Split into blocks, protect each, and weave them together.
    let l = layout(version, level);
    let mut rest = &data[..];
    let blocks: Vec<(&[u8], Vec<u8>)> = (0..l.blocks)
        .map(|i| {
            let (block, after) = rest.split_at(l.short - l.ecc + (i >= l.short_blocks) as usize);
            rest = after;
            (block, correction(block, l.ecc))
        })
        .collect();
    let mut woven = Vec::with_capacity(l.total);
    for i in 0..=l.short - l.ecc {
        woven.extend(blocks.iter().filter_map(|b| b.0.get(i)));
    }
    for i in 0..l.ecc {
        woven.extend(blocks.iter().map(|b| b.1[i]));
    }

    let mut plain = Grid::patterns(version);
    let path = plain.path();
    for (i, &at) in path.iter().enumerate() {
        plain.dark[at] = woven.get(i / 8).is_some_and(|b| b >> (7 - i % 8) & 1 == 1);
    }
    (0..8)
        .map(|m| {
            let mut g = plain.clone();
            for &at in &path {
                g.dark[at] ^= mask(m, at % g.size, at / g.size);
            }
            g.write_format(level, m);
            g
        })
        .min_by_key(Grid::penalty)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_format_and_version_bits() {
        // From the tables in the standard.
        assert_eq!(format_bits(M, 5), 0b100000011001110);
        assert_eq!(format_bits(L, 0), 0b111011111000100);
        assert_eq!(version_bits(7), 0b000111110010010100);
        assert_eq!(alignment_positions(7), [6, 22, 38]);
        assert_eq!(alignment_positions(32), [6, 34, 60, 86, 112, 138]);
        assert_eq!(alignment_positions(40), [6, 30, 58, 86, 114, 142, 170]);
    }

    #[test]
    fn known_correction_bytes() {
        // "HELLO WORLD" as version 1-M, a widely published example.
        let data = [32, 91, 11, 120, 209, 114, 220, 77, 67, 64, 236, 17, 236, 17, 236, 17];
        assert_eq!(correction(&data, 10), [196, 35, 39, 119, 235, 215, 231, 226, 93, 23]);
    }

    #[test]
    fn every_version_has_room_for_its_bytes() {
        for v in 1..=40 {
            assert_eq!(Grid::patterns(v).path().len(), data_modules(v), "version {v}");
        }
    }

    #[test]
    fn the_limits_are_those_of_the_standard() {
        assert_eq!(encode(&"7".repeat(7089)).unwrap().size, 177);
        assert!(encode(&"7".repeat(7090)).is_none());
        assert_eq!(encode(&"x".repeat(2953)).unwrap().size, 177);
        assert!(encode(&"x".repeat(2954)).is_none());
        assert_eq!(encode("").unwrap().size, 21);
    }

    #[test]
    #[ignore = "writes files to target/samples"]
    fn write_samples() {
        let dir = std::path::Path::new("target/samples/qr");
        std::fs::create_dir_all(dir).unwrap();
        for v in 1..=40 {
            let l = layout(v, M);
            let text: String = (0..l.total - l.ecc * l.blocks - 3).map(|i| (b'a' + (i * 7 % 26) as u8) as char).collect();
            for (name, text) in [("b", text.clone()), ("n", text.bytes().map(|b| (b'0' + b % 10) as char).collect())] {
                let g = encode(&text).unwrap();
                std::fs::write(dir.join(format!("{name}{v}.png")), crate::codec::png::encode(&g.picture(4))).unwrap();
                std::fs::write(dir.join(format!("{name}{v}.txt")), text).unwrap();
            }
        }
    }
}
