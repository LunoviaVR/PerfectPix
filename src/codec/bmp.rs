//! Uncompressed BMP files, and the headerless variant the clipboard uses.

use super::{MAX_PIXELS, NO_MEMORY, Result};
use crate::gfx::Bitmap;

const BAD: &str = "This BMP file is damaged or uses an unsupported layout.";

/// BITMAPINFOHEADER plus bottom-up 24-bit rows: the CF_DIB clipboard format.
pub fn encode_dib(b: &Bitmap) -> Vec<u8> {
    let stride = (b.w as usize * 3).next_multiple_of(4);
    let size = stride * b.h as usize;
    let mut out = Vec::with_capacity(40 + size);
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&b.w.to_le_bytes());
    out.extend_from_slice(&b.h.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&(size as u32).to_le_bytes());
    out.extend_from_slice(&[0; 16]);
    for y in (0..b.h).rev() {
        for &p in b.row(y) {
            out.extend_from_slice(&[p as u8, (p >> 8) as u8, (p >> 16) as u8]);
        }
        out.resize(out.len().next_multiple_of(4), 0);
    }
    out
}

pub fn encode(b: &Bitmap) -> Vec<u8> {
    let dib = encode_dib(b);
    let mut out = Vec::with_capacity(14 + dib.len());
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&(14 + dib.len() as u32).to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&dib);
    out
}

pub fn decode(d: &[u8]) -> Result<Bitmap> {
    let u32_at = |i: usize| Ok(u32::from_le_bytes(d.get(i..i + 4).ok_or(BAD)?.try_into().unwrap()));
    let start = u32_at(10)? as usize;
    let (w, h) = (u32_at(18)? as i32, u32_at(22)? as i32);
    let depth = u32_at(26)? >> 16;
    let compression = u32_at(30)?;
    let bytes = match (depth, compression) {
        (24, 0) => 3,
        (32, 0 | 3) => 4,
        _ => return Err(BAD),
    };
    let rows = h.unsigned_abs() as usize;
    if w <= 0 || rows == 0 || w as u64 * rows as u64 > MAX_PIXELS {
        return Err(BAD);
    }
    let stride = (w as usize * bytes).next_multiple_of(4);
    let last = start.checked_add(stride * (rows - 1) + w as usize * bytes).ok_or(BAD)?;
    if last > d.len() {
        return Err(BAD);
    }
    let mut out = Bitmap::try_new(w, rows as i32).ok_or(NO_MEMORY)?;
    for y in 0..rows {
        let from = if h > 0 { rows - 1 - y } else { y };
        let at = start.checked_add(from * stride).ok_or(BAD)?;
        let line = d.get(at..at + w as usize * bytes).ok_or(BAD)?;
        for (o, p) in out.row_mut(y as i32).iter_mut().zip(line.chunks_exact(bytes)) {
            *o = 0xFF00_0000 | (p[2] as u32) << 16 | (p[1] as u32) << 8 | p[0] as u32;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::super::testing::screenshot_like;
    use super::*;

    #[test]
    fn round_trips_and_rejects_truncation() {
        for w in 1..6 {
            let b = screenshot_like(w, 7);
            let f = encode(&b);
            assert!(decode(&f).unwrap() == b);
            assert!(decode(&f[..f.len() - 4]).is_err());
        }
    }
}
