//! DEFLATE decompression with a zlib wrapper.

use super::{NO_MEMORY, Result};
use super::deflate::{CODE_LENGTH_ORDER, adler32};

const BAD: &str = "The compressed image data is damaged.";
const FAST_BITS: u32 = 10;

struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
    acc: u64,
    n: u32,
}

impl BitReader<'_> {
    fn refill(&mut self) {
        while self.n <= 56 {
            // Zeros past the end let lookups peek freely; `take` catches real overruns.
            let b = self.data.get(self.pos).copied().unwrap_or(0);
            self.acc |= (b as u64) << self.n;
            self.pos += 1;
            self.n += 8;
        }
    }

    fn take(&mut self, bits: u32) -> Result<u32> {
        if self.n < bits {
            self.refill();
        }
        let v = self.acc as u32 & ((1u64 << bits) - 1) as u32;
        self.acc >>= bits;
        self.n -= bits;
        // Whole bytes still buffered were not consumed yet.
        if self.pos - (self.n / 8) as usize > self.data.len() { Err(BAD) } else { Ok(v) }
    }

    fn align(&mut self) {
        let drop = self.n % 8;
        self.acc >>= drop;
        self.n -= drop;
        self.pos -= (self.n / 8) as usize;
        self.acc = 0;
        self.n = 0;
    }
}

struct Huffman {
    /// `symbol << 4 | length` for codes of up to FAST_BITS bits, 0 otherwise.
    fast: Vec<u16>,
    count: [u16; 16],
    symbols: Vec<u16>,
}

impl Huffman {
    fn new(lens: &[u8]) -> Result<Huffman> {
        let mut count = [0u16; 16];
        lens.iter().for_each(|&l| count[l as usize] += 1);
        count[0] = 0;
        let mut left = 1i32;
        for &c in &count[1..] {
            left = (left << 1) - c as i32;
            if left < 0 {
                return Err(BAD);
            }
        }
        let mut offset = [0u16; 16];
        let mut code = [0u32; 16];
        for l in 1..16 {
            offset[l] = offset[l - 1] + count[l - 1];
            code[l] = (code[l - 1] + count[l - 1] as u32) << 1;
        }
        let mut symbols = vec![0u16; lens.len()];
        let mut fast = vec![0u16; 1 << FAST_BITS];
        for (s, &l) in lens.iter().enumerate().filter(|(_, l)| **l > 0) {
            let (li, bits) = (l as usize, l as u32);
            symbols[offset[li] as usize] = s as u16;
            offset[li] += 1;
            if bits <= FAST_BITS {
                let first = (code[li].reverse_bits() >> (32 - bits)) as usize;
                for slot in (first..1 << FAST_BITS).step_by(1 << bits) {
                    fast[slot] = (s as u16) << 4 | l as u16;
                }
            }
            code[li] += 1;
        }
        Ok(Huffman { fast, count, symbols })
    }

    fn decode(&self, r: &mut BitReader) -> Result<usize> {
        if r.n < 15 {
            r.refill();
        }
        let hit = self.fast[r.acc as usize & ((1 << FAST_BITS) - 1)];
        if hit != 0 {
            r.take(hit as u32 & 15)?;
            return Ok((hit >> 4) as usize);
        }
        // Longer codes: walk the canonical ranges one bit at a time.
        let (mut code, mut first, mut index) = (0i32, 0i32, 0i32);
        for l in 1..16 {
            code |= r.take(1)? as i32;
            let count = self.count[l] as i32;
            if code - count < first {
                return Ok(self.symbols[(index + code - first) as usize] as usize);
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err(BAD)
    }
}

/// Decompresses to exactly `expected` bytes; anything else is an error.
pub fn zlib_decompress(z: &[u8], expected: usize) -> Result<Vec<u8>> {
    if z.len() < 6 || z[0] & 15 != 8 || !(z[0] as u32 * 256 + z[1] as u32).is_multiple_of(31) || z[1] & 32 != 0 {
        return Err(BAD);
    }
    let mut r = BitReader { data: &z[2..], pos: 0, acc: 0, n: 0 };
    // Two bits can stand for 258 bytes, and nothing packs tighter than that.
    if expected / 1032 > z.len() {
        return Err(BAD);
    }
    let mut out: Vec<u8> = Vec::new();
    out.try_reserve_exact(expected).map_err(|_| NO_MEMORY)?;
    let mut fixed: Option<(Huffman, Huffman)> = None;
    loop {
        let last = r.take(1)? == 1;
        match r.take(2)? {
            0 => {
                r.align();
                let at = r.pos;
                let head = r.data.get(at..at + 4).ok_or(BAD)?;
                let n = u16::from_le_bytes([head[0], head[1]]);
                if n != !u16::from_le_bytes([head[2], head[3]]) {
                    return Err(BAD);
                }
                let body = r.data.get(at + 4..at + 4 + n as usize).ok_or(BAD)?;
                if out.len() + body.len() > expected {
                    return Err(BAD);
                }
                out.extend_from_slice(body);
                r.pos = at + 4 + n as usize;
            }
            1 => {
                if fixed.is_none() {
                    let mut l = [8u8; 288];
                    l[144..256].fill(9);
                    l[256..280].fill(7);
                    fixed = Some((Huffman::new(&l)?, Huffman::new(&[5; 30])?));
                }
                let (lit, dist) = fixed.as_ref().ok_or(BAD)?;
                block(&mut r, &mut out, expected, lit, dist)?;
            }
            2 => {
                let (lit, dist) = dynamic_tables(&mut r)?;
                block(&mut r, &mut out, expected, &lit, &dist)?;
            }
            _ => return Err(BAD),
        }
        if last {
            break;
        }
    }
    r.align();
    let sum = r.data.get(r.pos..r.pos + 4).ok_or(BAD)?;
    if out.len() != expected || adler32(&out).to_be_bytes() != sum {
        return Err(BAD);
    }
    Ok(out)
}

fn dynamic_tables(r: &mut BitReader) -> Result<(Huffman, Huffman)> {
    let hlit = r.take(5)? as usize + 257;
    let hdist = r.take(5)? as usize + 1;
    let hclen = r.take(4)? as usize + 4;
    let mut cl = [0u8; 19];
    for &i in &CODE_LENGTH_ORDER[..hclen] {
        cl[i] = r.take(3)? as u8;
    }
    let cl = Huffman::new(&cl)?;
    let mut lens = Vec::with_capacity(hlit + hdist);
    while lens.len() < hlit + hdist {
        let (v, n) = match cl.decode(r)? {
            16 => (*lens.last().ok_or(BAD)?, 3 + r.take(2)?),
            17 => (0, 3 + r.take(3)?),
            18 => (0, 11 + r.take(7)?),
            s => (s as u8, 1),
        };
        lens.extend(std::iter::repeat_n(v, n as usize));
    }
    if lens.len() != hlit + hdist {
        return Err(BAD);
    }
    Ok((Huffman::new(&lens[..hlit])?, Huffman::new(&lens[hlit..])?))
}

fn block(r: &mut BitReader, out: &mut Vec<u8>, max: usize, lit: &Huffman, dist: &Huffman) -> Result<()> {
    loop {
        let s = lit.decode(r)?;
        if s < 256 {
            if out.len() == max {
                return Err(BAD);
            }
            out.push(s as u8);
            continue;
        }
        if s == 256 {
            return Ok(());
        }
        let len = match s - 257 {
            c @ 0..=7 => c + 3,
            28 => 258,
            c @ 8..=27 => {
                let extra = c as u32 / 4 - 1;
                ((4 + c % 4) << extra) + 3 + r.take(extra)? as usize
            }
            _ => return Err(BAD),
        };
        let d = match dist.decode(r)? {
            c @ 0..=3 => c + 1,
            c @ 4..=29 => {
                let extra = c as u32 / 2 - 1;
                ((2 + c % 2) << extra) + 1 + r.take(extra)? as usize
            }
            _ => return Err(BAD),
        };
        if d > out.len() || out.len() + len > max {
            return Err(BAD);
        }
        let from = out.len() - d;
        if d >= len {
            out.extend_from_within(from..from + len);
        } else {
            for i in 0..len {
                out.push(out[from + i]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_stream_made_by_zlib() {
        // python: zlib.compress(b"hello hello hello hello"), a fixed-Huffman block.
        let z = [
            0x78, 0x9C, 0xCB, 0x48, 0xCD, 0xC9, 0xC9, 0x57, 0xC8, 0x40, 0x27, 0x01, 0x68, 0x03, 0x08, 0xB1,
        ];
        let want = b"hello hello hello hello";
        assert_eq!(zlib_decompress(&z, want.len()).unwrap(), want);
    }

    #[test]
    fn damage_is_an_error_and_never_a_panic() {
        let data: Vec<u8> = (0..20_000u32).map(|i| ((i * i) >> 7) as u8).collect();
        let good = super::super::deflate::zlib_compress(&data);
        for i in 0..good.len() {
            let mut z = good.clone();
            z[i] ^= 0x55;
            assert!(zlib_decompress(&z, data.len()).is_err());
        }
        for cut in 0..good.len() {
            assert!(zlib_decompress(&good[..cut], data.len()).is_err());
        }
    }
}
