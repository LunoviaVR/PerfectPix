//! PNG encoding and decoding.

use super::deflate::zlib_compress;
use super::inflate::zlib_decompress;
use super::{MAX_PIXELS, NO_MEMORY, Result};
use crate::gfx::Bitmap;
use crate::gfx::bitmap::par_chunks;

const SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
const BAD: &str = "This PNG file is damaged.";

const CRC_TABLE: [u32; 256] = {
    let mut t = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 == 1 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            k += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
};

fn crc32(parts: &[&[u8]]) -> u32 {
    let mut c = !0u32;
    for &b in parts.iter().copied().flatten() {
        c = CRC_TABLE[((c ^ b as u32) & 255) as usize] ^ (c >> 8);
    }
    !c
}

pub(crate) fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], body: &[u8]) {
    out.extend_from_slice(&(body.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(body);
    out.extend_from_slice(&crc32(&[kind, body]).to_be_bytes());
}

/// Encodes as 24-bit RGB, or 32-bit RGBA when any pixel is translucent.
pub fn encode(b: &Bitmap) -> Vec<u8> {
    let bpp = if b.px.iter().all(|p| p >> 24 == 255) { 3 } else { 4 };
    let row_bytes = b.w as usize * bpp;
    let unpack = |y: usize, out: &mut Vec<u8>| {
        out.clear();
        for &p in b.row(y as i32) {
            let v = [(p >> 16) as u8, (p >> 8) as u8, p as u8, (p >> 24) as u8];
            out.extend_from_slice(&v[..bpp]);
        }
    };
    let mut raw = vec![0u8; (row_bytes + 1) * b.h as usize];
    par_chunks(&mut raw, row_bytes + 1, |y, line| {
        let (mut cur, mut up) = (Vec::with_capacity(row_bytes), vec![0u8; row_bytes]);
        unpack(y, &mut cur);
        if y > 0 {
            unpack(y - 1, &mut up);
        }
        // The usual heuristic: keep the filter whose output is closest to zero.
        let mut best = u64::MAX;
        let mut trial = vec![0u8; row_bytes];
        for filter in 0..5u8 {
            apply_filter(filter, &cur, &up, bpp, &mut trial);
            let cost: u64 = trial.iter().map(|&v| (v as i8).unsigned_abs() as u64).sum();
            if cost < best {
                best = cost;
                line[0] = filter;
                line[1..].copy_from_slice(&trial);
            }
        }
    });

    let mut out = SIGNATURE.to_vec();
    let mut head = Vec::with_capacity(13);
    head.extend_from_slice(&(b.w as u32).to_be_bytes());
    head.extend_from_slice(&(b.h as u32).to_be_bytes());
    head.extend_from_slice(&[8, if bpp == 3 { 2 } else { 6 }, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &head);
    chunk(&mut out, b"sRGB", &[0]);
    chunk(&mut out, b"IDAT", &zlib_compress(&raw));
    chunk(&mut out, b"IEND", &[]);
    out
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let p = a as i32 + b as i32 - c as i32;
    let (pa, pb, pc) = ((p - a as i32).abs(), (p - b as i32).abs(), (p - c as i32).abs());
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

fn apply_filter(filter: u8, cur: &[u8], up: &[u8], bpp: usize, out: &mut [u8]) {
    let left = |i: usize| if i >= bpp { cur[i - bpp] } else { 0 };
    let corner = |i: usize| if i >= bpp { up[i - bpp] } else { 0 };
    for (i, o) in out.iter_mut().enumerate() {
        let guess = match filter {
            0 => 0,
            1 => left(i),
            2 => up[i],
            3 => ((left(i) as u16 + up[i] as u16) / 2) as u8,
            _ => paeth(left(i), up[i], corner(i)),
        };
        *o = cur[i].wrapping_sub(guess);
    }
}

/// Decodes any non-interlaced PNG. Transparent pixels are flattened onto white.
pub fn decode(data: &[u8]) -> Result<Bitmap> {
    decode_within(data, MAX_PIXELS)
}

/// The same, for pictures that are known to be small.
pub fn decode_within(data: &[u8], most: u64) -> Result<Bitmap> {
    let mut rest = data.strip_prefix(&SIGNATURE).ok_or(BAD)?;
    let mut head: Option<[u8; 13]> = None;
    let (mut idat, mut palette, mut trns) = (Vec::new(), &[][..], &[][..]);
    loop {
        let n = u32::from_be_bytes(rest.get(..4).ok_or(BAD)?.try_into().unwrap()) as usize;
        let kind = rest.get(4..8).ok_or(BAD)?;
        let body = rest.get(8..8usize.checked_add(n).ok_or(BAD)?).ok_or(BAD)?;
        let crc = rest.get(8 + n..12 + n).ok_or(BAD)?;
        if crc32(&[kind, body]).to_be_bytes() != crc {
            return Err(BAD);
        }
        match kind {
            b"IHDR" => head = Some(body.try_into().map_err(|_| BAD)?),
            b"PLTE" => palette = body,
            b"tRNS" => trns = body,
            b"IDAT" => idat.extend_from_slice(body),
            b"IEND" => break,
            _ => {}
        }
        rest = &rest[12 + n..];
    }
    let h = head.ok_or(BAD)?;
    let width = u32::from_be_bytes([h[0], h[1], h[2], h[3]]) as u64;
    let height = u32::from_be_bytes([h[4], h[5], h[6], h[7]]) as u64;
    let (depth, kind) = (h[8] as usize, h[9]);
    if width == 0 || height == 0 || width.saturating_mul(height) > most {
        return Err("This PNG is too large to open.");
    }
    if h[12] != 0 {
        return Err("Interlaced PNG files are not supported yet.");
    }
    let channels = match (kind, depth) {
        (0, 1 | 2 | 4 | 8 | 16) | (3, 1 | 2 | 4 | 8) => 1,
        (2, 8 | 16) => 3,
        (4, 8 | 16) => 2,
        (6, 8 | 16) => 4,
        _ => return Err(BAD),
    };
    let (w, h) = (width as usize, height as usize);
    let row_bytes = (w * channels * depth).div_ceil(8);
    let bpp = (channels * depth).div_ceil(8);
    let mut raw = zlib_decompress(&idat, (row_bytes + 1) * h)?;

    let mut out = Bitmap::try_new(w as i32, h as i32).ok_or(NO_MEMORY)?;
    let mut prev = vec![0u8; row_bytes];
    for (y, line) in raw.chunks_exact_mut(row_bytes + 1).enumerate() {
        let (filter, cur) = line.split_first_mut().ok_or(BAD)?;
        for i in 0..row_bytes {
            let left = if i >= bpp { cur[i - bpp] } else { 0 };
            let guess = match *filter {
                0 => 0,
                1 => left,
                2 => prev[i],
                3 => ((left as u16 + prev[i] as u16) / 2) as u8,
                4 => paeth(left, prev[i], if i >= bpp { prev[i - bpp] } else { 0 }),
                _ => return Err(BAD),
            };
            cur[i] = cur[i].wrapping_add(guess);
        }
        prev.copy_from_slice(cur);
        for (x, o) in out.row_mut(y as i32).iter_mut().enumerate() {
            // Sixteen-bit samples keep only their high byte.
            let s = |c: usize| cur[(x * channels + c) * depth / 8];
            let rgba = match kind {
                2 => [s(0), s(1), s(2), 255],
                4 => [s(0), s(0), s(0), s(1)],
                6 => [s(0), s(1), s(2), s(3)],
                _ => {
                    let v = if depth < 8 {
                        s(0) >> (8 - depth - x * depth % 8) & ((1 << depth) - 1)
                    } else {
                        s(0)
                    };
                    if kind == 3 {
                        let i = v as usize;
                        let c = palette.get(i * 3..i * 3 + 3).ok_or(BAD)?;
                        [c[0], c[1], c[2], trns.get(i).copied().unwrap_or(255)]
                    } else {
                        let g = if depth < 8 { (v as u32 * 255 / ((1 << depth) - 1)) as u8 } else { v };
                        [g, g, g, 255]
                    }
                }
            };
            let [r, g, b, a] = rgba.map(|v| v as u32);
            let flat = |c: u32| (c * a + 255 * (255 - a) + 127) / 255;
            *o = 0xFF00_0000 | flat(r) << 16 | flat(g) << 8 | flat(b);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::super::testing::screenshot_like;
    use super::*;

    #[test]
    fn round_trips() {
        for (w, h) in [(1, 1), (3, 200), (333, 217), (1280, 720)] {
            let b = screenshot_like(w, h);
            assert!(decode(&encode(&b)).unwrap() == b, "{w}x{h}");
        }
    }

    #[test]
    fn translucent_pixels_use_an_alpha_channel_and_decode_onto_white() {
        let b = Bitmap { w: 2, h: 1, px: vec![0x0000_0000, 0xFF10_2030] };
        let png = encode(&b);
        assert_eq!(png[25], 6);
        assert_eq!(decode(&png).unwrap().px, [0xFFFF_FFFF, 0xFF10_2030]);
    }

    #[test]
    fn known_checksum() {
        assert_eq!(crc32(&[b"1234", b"56789"]), 0xCBF4_3926);
    }

    #[test]
    fn truncated_files_are_errors() {
        let png = encode(&screenshot_like(40, 30));
        for cut in 0..png.len() - 12 {
            assert!(decode(&png[..cut]).is_err());
        }
    }
}
