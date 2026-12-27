//! Baseline JPEG encoding and decoding.

use super::{MAX_PIXELS, NO_MEMORY, Result};
use crate::gfx::Bitmap;

const BAD: &str = "This JPEG file is damaged.";
/// The format has 16 bits for each side.
pub const MOST_SIDE: i32 = 65_535;

const ZIGZAG: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

const LUMA_Q: [u8; 64] = [
    16, 11, 10, 16, 24, 40, 51, 61, 12, 12, 14, 19, 26, 58, 60, 55, 14, 13, 16, 24, 40, 57, 69, 56,
    14, 17, 22, 29, 51, 87, 80, 62, 18, 22, 37, 56, 68, 109, 103, 77, 24, 35, 55, 64, 81, 104, 113,
    92, 49, 64, 78, 87, 103, 121, 120, 101, 72, 92, 95, 98, 112, 100, 103, 99,
];

const CHROMA_Q: [u8; 64] = [
    17, 18, 24, 47, 99, 99, 99, 99, 18, 21, 26, 66, 99, 99, 99, 99, 24, 26, 56, 99, 99, 99, 99, 99,
    47, 66, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
    99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
];

// The example Huffman tables from Annex K of the specification.
const DC_LUMA: ([u8; 16], &[u8]) =
    ([0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0], &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]);
const DC_CHROMA: ([u8; 16], &[u8]) =
    ([0, 3, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0], &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]);
const AC_LUMA: ([u8; 16], &[u8]) = (
    [0, 2, 1, 3, 3, 2, 4, 3, 5, 5, 4, 4, 0, 0, 1, 0x7D],
    &[
        0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21, 0x31, 0x41, 0x06, 0x13, 0x51, 0x61,
        0x07, 0x22, 0x71, 0x14, 0x32, 0x81, 0x91, 0xA1, 0x08, 0x23, 0x42, 0xB1, 0xC1, 0x15, 0x52,
        0xD1, 0xF0, 0x24, 0x33, 0x62, 0x72, 0x82, 0x09, 0x0A, 0x16, 0x17, 0x18, 0x19, 0x1A, 0x25,
        0x26, 0x27, 0x28, 0x29, 0x2A, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3A, 0x43, 0x44, 0x45,
        0x46, 0x47, 0x48, 0x49, 0x4A, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5A, 0x63, 0x64,
        0x65, 0x66, 0x67, 0x68, 0x69, 0x6A, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7A, 0x83,
        0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8A, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99,
        0x9A, 0xA2, 0xA3, 0xA4, 0xA5, 0xA6, 0xA7, 0xA8, 0xA9, 0xAA, 0xB2, 0xB3, 0xB4, 0xB5, 0xB6,
        0xB7, 0xB8, 0xB9, 0xBA, 0xC2, 0xC3, 0xC4, 0xC5, 0xC6, 0xC7, 0xC8, 0xC9, 0xCA, 0xD2, 0xD3,
        0xD4, 0xD5, 0xD6, 0xD7, 0xD8, 0xD9, 0xDA, 0xE1, 0xE2, 0xE3, 0xE4, 0xE5, 0xE6, 0xE7, 0xE8,
        0xE9, 0xEA, 0xF1, 0xF2, 0xF3, 0xF4, 0xF5, 0xF6, 0xF7, 0xF8, 0xF9, 0xFA,
    ],
);
const AC_CHROMA: ([u8; 16], &[u8]) = (
    [0, 2, 1, 2, 4, 4, 3, 4, 7, 5, 4, 4, 0, 1, 2, 0x77],
    &[
        0x00, 0x01, 0x02, 0x03, 0x11, 0x04, 0x05, 0x21, 0x31, 0x06, 0x12, 0x41, 0x51, 0x07, 0x61,
        0x71, 0x13, 0x22, 0x32, 0x81, 0x08, 0x14, 0x42, 0x91, 0xA1, 0xB1, 0xC1, 0x09, 0x23, 0x33,
        0x52, 0xF0, 0x15, 0x62, 0x72, 0xD1, 0x0A, 0x16, 0x24, 0x34, 0xE1, 0x25, 0xF1, 0x17, 0x18,
        0x19, 0x1A, 0x26, 0x27, 0x28, 0x29, 0x2A, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3A, 0x43, 0x44,
        0x45, 0x46, 0x47, 0x48, 0x49, 0x4A, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5A, 0x63,
        0x64, 0x65, 0x66, 0x67, 0x68, 0x69, 0x6A, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7A,
        0x82, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8A, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97,
        0x98, 0x99, 0x9A, 0xA2, 0xA3, 0xA4, 0xA5, 0xA6, 0xA7, 0xA8, 0xA9, 0xAA, 0xB2, 0xB3, 0xB4,
        0xB5, 0xB6, 0xB7, 0xB8, 0xB9, 0xBA, 0xC2, 0xC3, 0xC4, 0xC5, 0xC6, 0xC7, 0xC8, 0xC9, 0xCA,
        0xD2, 0xD3, 0xD4, 0xD5, 0xD6, 0xD7, 0xD8, 0xD9, 0xDA, 0xE2, 0xE3, 0xE4, 0xE5, 0xE6, 0xE7,
        0xE8, 0xE9, 0xEA, 0xF2, 0xF3, 0xF4, 0xF5, 0xF6, 0xF7, 0xF8, 0xF9, 0xFA,
    ],
);

type Block = [f32; 64];

/// `DCT[u][x]` is the orthonormal 8-point cosine basis.
fn dct_basis() -> [[f32; 8]; 8] {
    std::array::from_fn(|u| {
        std::array::from_fn(|x| {
            let k = if u == 0 { (0.125f64).sqrt() } else { 0.5 };
            (k * ((2 * x + 1) as f64 * u as f64 * std::f64::consts::PI / 16.0).cos()) as f32
        })
    })
}

fn forward_dct(b: &Block, m: &[[f32; 8]; 8]) -> Block {
    let mut t = [0f32; 64];
    let mut o = [0f32; 64];
    for y in 0..8 {
        for u in 0..8 {
            t[y * 8 + u] = (0..8).map(|x| b[y * 8 + x] * m[u][x]).sum();
        }
    }
    for v in 0..8 {
        for y in 0..8 {
            for u in 0..8 {
                o[v * 8 + u] += t[y * 8 + u] * m[v][y];
            }
        }
    }
    o
}

fn inverse_dct(b: &Block, m: &[[f32; 8]; 8]) -> Block {
    let mut t = [0f32; 64];
    let mut o = [0f32; 64];
    for v in 0..8 {
        for u in 0..8 {
            let c = b[v * 8 + u];
            if c != 0.0 {
                for x in 0..8 {
                    t[v * 8 + x] += c * m[u][x];
                }
            }
        }
    }
    for y in 0..8 {
        for v in 0..8 {
            for x in 0..8 {
                o[y * 8 + x] += t[v * 8 + x] * m[v][y];
            }
        }
    }
    o
}

struct Writer {
    out: Vec<u8>,
    acc: u32,
    n: u32,
}

impl Writer {
    fn bits(&mut self, v: u32, n: u32) {
        self.acc = self.acc << n | v;
        self.n += n;
        while self.n >= 8 {
            let b = (self.acc >> (self.n - 8)) as u8;
            self.out.push(b);
            if b == 0xFF {
                self.out.push(0);
            }
            self.n -= 8;
        }
        self.acc &= (1 << self.n) - 1;
    }

    fn segment(&mut self, marker: u8, body: &[u8]) {
        self.out.extend_from_slice(&[0xFF, marker]);
        self.out.extend_from_slice(&(body.len() as u16 + 2).to_be_bytes());
        self.out.extend_from_slice(body);
    }
}

/// (code, length) for every symbol of a table.
fn encoder_table(t: &([u8; 16], &[u8])) -> [(u16, u8); 256] {
    let mut out = [(0, 0); 256];
    let (mut code, mut k) = (0u16, 0);
    for (i, &n) in t.0.iter().enumerate() {
        for _ in 0..n {
            out[t.1[k] as usize] = (code, i as u8 + 1);
            code += 1;
            k += 1;
        }
        code <<= 1;
    }
    out
}

fn scaled_table(base: &[u8; 64], quality: u8) -> [u8; 64] {
    let q = quality.clamp(1, 100) as u32;
    let s = if q < 50 { 5000 / q } else { 200 - 2 * q };
    base.map(|v| ((v as u32 * s + 50) / 100).clamp(1, 255) as u8)
}

/// Quality 1..=100. From 85 up colour is kept at full resolution, so thin coloured text
/// stays sharp; below that it is halved to save space.
pub fn encode(b: &Bitmap, quality: u8) -> Vec<u8> {
    let sub = if quality >= 85 { 1usize } else { 2 };
    let q = [scaled_table(&LUMA_Q, quality), scaled_table(&CHROMA_Q, quality)];
    let mut w = Writer { out: vec![0xFF, 0xD8], acc: 0, n: 0 };
    w.segment(0xE0, b"JFIF\0\x01\x01\0\0\x01\0\x01\0\0");
    for (id, t) in q.iter().enumerate() {
        let mut body = vec![id as u8];
        body.extend(ZIGZAG.iter().map(|&i| t[i]));
        w.segment(0xDB, &body);
    }
    let (bw, bh) = ((b.w as u16).to_be_bytes(), (b.h as u16).to_be_bytes());
    let s = (sub * 16 + sub) as u8;
    w.segment(
        0xC0,
        &[8, bh[0], bh[1], bw[0], bw[1], 3, 1, s, 0, 2, 0x11, 1, 3, 0x11, 1],
    );
    let tables = [(0x00, &DC_LUMA), (0x10, &AC_LUMA), (0x01, &DC_CHROMA), (0x11, &AC_CHROMA)];
    for (id, t) in tables {
        let mut body = vec![id];
        body.extend_from_slice(&t.0);
        body.extend_from_slice(t.1);
        w.segment(0xC4, &body);
    }
    w.segment(0xDA, &[3, 1, 0x00, 2, 0x11, 3, 0x11, 0, 63, 0]);

    let huff = tables.map(|(_, t)| encoder_table(t));
    let basis = dct_basis();
    let mut dc = [0i32; 3];
    let mcu = 8 * sub;
    let mut planes = vec![[0f32; 3]; mcu * mcu];
    for my in (0..b.h as usize).step_by(mcu) {
        for mx in (0..b.w as usize).step_by(mcu) {
            for y in 0..mcu {
                let row = b.row((my + y).min(b.h as usize - 1) as i32);
                for x in 0..mcu {
                    let p = row[(mx + x).min(b.w as usize - 1)];
                    let (r, g, bl) = ((p >> 16 & 255) as f32, (p >> 8 & 255) as f32, (p & 255) as f32);
                    planes[y * mcu + x] = [
                        0.299 * r + 0.587 * g + 0.114 * bl - 128.0,
                        -0.168_736 * r - 0.331_264 * g + 0.5 * bl,
                        0.5 * r - 0.418_688 * g - 0.081_312 * bl,
                    ];
                }
            }
            for by in 0..sub {
                for bx in 0..sub {
                    let block = std::array::from_fn(|i| {
                        planes[(by * 8 + i / 8) * mcu + bx * 8 + i % 8][0]
                    });
                    write_block(&mut w, &block, &q[0], &basis, &huff[0], &huff[1], &mut dc[0]);
                }
            }
            for c in 1..3 {
                let block = std::array::from_fn(|i| {
                    let (x, y) = (i % 8 * sub, i / 8 * sub);
                    let mut sum = 0.0;
                    for dy in 0..sub {
                        for dx in 0..sub {
                            sum += planes[(y + dy) * mcu + x + dx][c];
                        }
                    }
                    sum / (sub * sub) as f32
                });
                write_block(&mut w, &block, &q[1], &basis, &huff[2], &huff[3], &mut dc[c]);
            }
        }
    }
    if w.n > 0 {
        w.bits((1 << (8 - w.n)) - 1, 8 - w.n);
    }
    w.out.extend_from_slice(&[0xFF, 0xD9]);
    w.out
}

fn write_block(
    w: &mut Writer,
    block: &Block,
    q: &[u8; 64],
    basis: &[[f32; 8]; 8],
    dc_table: &[(u16, u8); 256],
    ac_table: &[(u16, u8); 256],
    last_dc: &mut i32,
) {
    let f = forward_dct(block, basis);
    let z: [i32; 64] = std::array::from_fn(|i| {
        let at = ZIGZAG[i];
        (f[at] / q[at] as f32).round() as i32
    });
    // A value is sent as its bit length, then the bits; negatives count up from zero.
    let magnitude = |v: i32| {
        let n = 32 - v.unsigned_abs().leading_zeros();
        (n, if v < 0 { (v + (1 << n) - 1) as u32 } else { v as u32 })
    };
    let symbol = |w: &mut Writer, t: &[(u16, u8); 256], s: usize| {
        w.bits(t[s].0 as u32, t[s].1 as u32);
    };
    let (n, bits) = magnitude(z[0] - *last_dc);
    *last_dc = z[0];
    symbol(w, dc_table, n as usize);
    w.bits(bits, n);
    let mut run = 0;
    for &v in &z[1..] {
        if v == 0 {
            run += 1;
            continue;
        }
        while run > 15 {
            symbol(w, ac_table, 0xF0);
            run -= 16;
        }
        let (n, bits) = magnitude(v);
        symbol(w, ac_table, run << 4 | n as usize);
        w.bits(bits, n);
        run = 0;
    }
    if run > 0 {
        symbol(w, ac_table, 0);
    }
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
    acc: u32,
    n: u32,
    /// Bits invented after the data ran out; a few are normal, many mean truncation.
    padding: u32,
}

impl Reader<'_> {
    fn fill(&mut self) {
        while self.n <= 24 {
            let b = match self.data.get(self.pos) {
                Some(0xFF) if self.data.get(self.pos + 1) == Some(&0) => {
                    self.pos += 2;
                    0xFF
                }
                Some(&b) if b != 0xFF => {
                    self.pos += 1;
                    b
                }
                _ => {
                    self.padding += 8;
                    0
                }
            };
            self.acc |= (b as u32) << (24 - self.n);
            self.n += 8;
        }
    }

    fn bits(&mut self, n: u32) -> i32 {
        if n == 0 {
            return 0;
        }
        self.fill();
        let v = self.acc >> (32 - n);
        self.acc <<= n;
        self.n -= n;
        v as i32
    }

    fn symbol(&mut self, t: &DecodeTable) -> Result<u8> {
        self.fill();
        let mut code = 0i32;
        for l in 0..16 {
            code = code << 1 | (self.acc >> 31) as i32;
            self.acc <<= 1;
            self.n -= 1;
            if code <= t.max[l] {
                return t.values.get((t.offset[l] + code) as usize).copied().ok_or(BAD);
            }
        }
        Err(BAD)
    }

    fn signed(&mut self, n: u32) -> i32 {
        let v = self.bits(n);
        if n > 0 && v < 1 << (n - 1) { v - (1 << n) + 1 } else { v }
    }
}

#[derive(Clone, Default)]
struct DecodeTable {
    max: [i32; 16],
    offset: [i32; 16],
    values: Vec<u8>,
}

#[derive(Clone, Default)]
struct Component {
    id: u8,
    h: usize,
    v: usize,
    q: usize,
    dc: usize,
    ac: usize,
    last_dc: i32,
    stride: usize,
    plane: Vec<u8>,
}

pub fn decode(data: &[u8]) -> Result<Bitmap> {
    let mut quant = [[1f32; 64]; 4];
    let mut tables: [[DecodeTable; 4]; 2] = Default::default();
    let mut comps: Vec<Component> = Vec::new();
    let (mut w, mut h, mut restart) = (0usize, 0usize, 0usize);
    let mut pos = 2;
    let scan = loop {
        while data.get(pos) == Some(&0xFF) && data.get(pos + 1) == Some(&0xFF) {
            pos += 1;
        }
        if data.get(pos) != Some(&0xFF) {
            return Err(BAD);
        }
        let marker = *data.get(pos + 1).ok_or(BAD)?;
        let len = u16::from_be_bytes(data.get(pos + 2..pos + 4).ok_or(BAD)?.try_into().unwrap()) as usize;
        let body = data.get(pos + 4..pos + 2 + len.max(2)).ok_or(BAD)?;
        pos += 2 + len;
        match marker {
            0xDB => {
                let mut b = body;
                while let Some((&id, rest)) = b.split_first() {
                    let wide = id >> 4 != 0;
                    let n = if wide { 128 } else { 64 };
                    let vals = rest.get(..n).ok_or(BAD)?;
                    let t = quant.get_mut(id as usize & 15).ok_or(BAD)?;
                    for (i, &z) in ZIGZAG.iter().enumerate() {
                        t[z] = if wide {
                            u16::from_be_bytes([vals[2 * i], vals[2 * i + 1]]) as f32
                        } else {
                            vals[i] as f32
                        };
                    }
                    b = &rest[n..];
                }
            }
            0xC4 => {
                let mut b = body;
                while b.len() >= 17 {
                    let (class, id) = (b[0] as usize >> 4, b[0] as usize & 15);
                    let t = tables.get_mut(class).and_then(|t| t.get_mut(id)).ok_or(BAD)?;
                    let (mut code, mut k) = (0i32, 0i32);
                    for l in 0..16 {
                        let n = b[1 + l] as i32;
                        t.offset[l] = k - code;
                        code += n;
                        k += n;
                        t.max[l] = if n > 0 { code - 1 } else { -1 };
                        code <<= 1;
                    }
                    t.values = b.get(17..17 + k as usize).ok_or(BAD)?.to_vec();
                    b = &b[17 + k as usize..];
                }
            }
            0xC0 | 0xC1 => {
                if body.len() < 6 || body[0] != 8 || body.len() < 6 + 3 * body[5] as usize {
                    return Err(BAD);
                }
                h = u16::from_be_bytes([body[1], body[2]]) as usize;
                w = u16::from_be_bytes([body[3], body[4]]) as usize;
                comps = body[6..]
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .take(body[5] as usize)
                    .map(|c| Component {
                        id: c[0],
                        h: (c[1] >> 4) as usize,
                        v: (c[1] & 15) as usize,
                        q: c[2] as usize,
                        ..Default::default()
                    })
                    .collect();
            }
            0xC2..=0xCF => return Err("Progressive JPEG files are not supported yet."),
            0xDD => restart = u16::from_be_bytes(body.get(..2).ok_or(BAD)?.try_into().unwrap()) as usize,
            0xDA => {
                let n = *body.first().ok_or(BAD)? as usize;
                if n != comps.len() || body.len() < 1 + 2 * n {
                    return Err("This JPEG uses a layout that is not supported yet.");
                }
                for s in body[1..1 + 2 * n].as_chunks::<2>().0 {
                    let c = comps.iter_mut().find(|c| c.id == s[0]).ok_or(BAD)?;
                    (c.dc, c.ac) = ((s[1] >> 4) as usize, (s[1] & 15) as usize);
                }
                break &data[pos.min(data.len())..];
            }
            0xD9 => return Err(BAD),
            _ => {}
        }
    };
    let valid = |c: &Component| {
        (1..=4).contains(&c.h) && (1..=4).contains(&c.v) && c.q < 4 && c.dc < 4 && c.ac < 4
    };
    if w == 0 || h == 0 || w as u64 * h as u64 > MAX_PIXELS || !matches!(comps.len(), 1 | 3) || !comps.iter().all(valid) {
        return Err(BAD);
    }
    if comps.len() == 1 {
        (comps[0].h, comps[0].v) = (1, 1); // a lone component is never interleaved
    }
    let hmax = comps.iter().map(|c| c.h).max().unwrap_or(1);
    let vmax = comps.iter().map(|c| c.v).max().unwrap_or(1);
    let (mcus_x, mcus_y) = (w.div_ceil(8 * hmax), h.div_ceil(8 * vmax));
    // Every block takes two bits or more, so a short file cannot be a large picture.
    let blocks = mcus_x * mcus_y * comps.iter().map(|c| c.h * c.v).sum::<usize>();
    if blocks / 4 > scan.len() + 64 {
        return Err(BAD);
    }
    for c in &mut comps {
        c.stride = mcus_x * c.h * 8;
        let n = c.stride * mcus_y * c.v * 8;
        c.plane.try_reserve_exact(n).map_err(|_| NO_MEMORY)?;
        c.plane.resize(n, 0);
    }

    let basis = dct_basis();
    let mut r = Reader { data: scan, pos: 0, acc: 0, n: 0, padding: 0 };
    for m in 0..mcus_x * mcus_y {
        if restart > 0 && m > 0 && m % restart == 0 {
            (r.acc, r.n) = (0, 0);
            while r.pos + 1 < r.data.len() && !(r.data[r.pos] == 0xFF && (0xD0..=0xD7).contains(&r.data[r.pos + 1])) {
                r.pos += 1;
            }
            r.pos += 2;
            comps.iter_mut().for_each(|c| c.last_dc = 0);
        }
        for c in &mut comps {
            for b in 0..c.h * c.v {
                let mut f = [0f32; 64];
                let q = &quant[c.q];
                let n = r.symbol(&tables[0][c.dc])? as u32;
                if n > 15 {
                    return Err(BAD);
                }
                c.last_dc = c.last_dc.wrapping_add(r.signed(n));
                f[0] = c.last_dc as f32 * q[0];
                let mut k = 1;
                while k < 64 {
                    let s = r.symbol(&tables[1][c.ac])?;
                    let (run, n) = ((s >> 4) as usize, s as u32 & 15);
                    if n == 0 {
                        if run < 15 {
                            break;
                        }
                        k += 16;
                        continue;
                    }
                    k += run;
                    let v = r.signed(n);
                    let z = *ZIGZAG.get(k).ok_or(BAD)?;
                    f[z] = v as f32 * q[z];
                    k += 1;
                }
                if r.padding > 64 {
                    return Err(BAD);
                }
                let px = inverse_dct(&f, &basis);
                let x0 = (m % mcus_x * c.h + b % c.h) * 8;
                let y0 = (m / mcus_x * c.v + b / c.h) * 8;
                for (y, line) in px.as_chunks::<8>().0.iter().enumerate() {
                    let at = (y0 + y) * c.stride + x0;
                    for (o, v) in c.plane[at..at + 8].iter_mut().zip(line) {
                        *o = (v + 128.5).clamp(0.0, 255.0) as u8;
                    }
                }
            }
        }
    }

    let mut out = Bitmap::try_new(w as i32, h as i32).ok_or(NO_MEMORY)?;
    for y in 0..h {
        for (x, o) in out.row_mut(y as i32).iter_mut().enumerate() {
            let s = |c: &Component| {
                c.plane[y * c.v / vmax * c.stride + x * c.h / hmax] as f32
            };
            let l = s(&comps[0]);
            let (cb, cr) = match &comps[..] {
                [_, cb, cr] => (s(cb) - 128.0, s(cr) - 128.0),
                _ => (0.0, 0.0),
            };
            let c = |v: f32| (v + 0.5).clamp(0.0, 255.0) as u32;
            *o = 0xFF00_0000
                | c(l + 1.402 * cr) << 16
                | c(l - 0.344_136 * cb - 0.714_136 * cr) << 8
                | c(l + 1.772 * cb);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::super::testing::screenshot_like;
    use super::*;

    /// Mean absolute error per channel.
    fn error(a: &Bitmap, b: &Bitmap) -> f64 {
        assert_eq!((a.w, a.h), (b.w, b.h));
        let sum: u64 = a.px.iter().zip(&b.px).map(|(&a, &b)| {
            [16, 8, 0].iter().map(|s| (a >> s & 255).abs_diff(b >> s & 255) as u64).sum::<u64>()
        }).sum();
        sum as f64 / (a.px.len() * 3) as f64
    }

    fn smooth(w: i32, h: i32) -> Bitmap {
        let mut b = Bitmap::new(w, h, 0);
        for y in 0..h {
            for x in 0..w {
                let (r, g) = ((x * 2).min(255), (y * 3).min(255));
                b.row_mut(y)[x as usize] = 0xFF00_0000 | (r << 16 | g << 8 | (255 - r)) as u32;
            }
        }
        b
    }

    #[test]
    fn round_trips_closely_at_every_block_alignment() {
        for (w, h) in [(1, 1), (8, 8), (9, 17), (64, 48), (123, 77)] {
            let b = smooth(w, h);
            for (quality, limit) in [(95, 3.0), (80, 6.0)] {
                let e = error(&decode(&encode(&b, quality)).unwrap(), &b);
                assert!(e < limit, "{w}x{h} at quality {quality}: {e}");
            }
        }
    }

    #[test]
    fn quality_trades_size_for_error() {
        let b = screenshot_like(320, 240);
        let (hi, lo) = (encode(&b, 98), encode(&b, 30));
        assert!(hi.len() > 2 * lo.len());
        assert!(error(&decode(&hi).unwrap(), &b) < error(&decode(&lo).unwrap(), &b));
    }

    #[test]
    fn damage_never_panics() {
        let good = encode(&screenshot_like(60, 40), 90);
        for i in 2..good.len() {
            for v in [0x00, 0xFF, good[i] ^ 0x10] {
                let mut d = good.clone();
                d[i] = v;
                let _ = decode(&d);
            }
            let _ = decode(&good[..i]);
        }
    }
}
