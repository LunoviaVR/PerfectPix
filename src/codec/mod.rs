//! Image file formats, written from their specifications. Pure Rust with no OS calls.

pub mod bmp;
pub mod deflate;
pub mod gif;
pub mod inflate;
pub mod jpeg;
pub mod png;

use crate::gfx::Bitmap;

pub type Result<T> = std::result::Result<T, &'static str>;

/// Largest image a decoder will allocate for, so a damaged header cannot exhaust memory.
pub(crate) const MAX_PIXELS: u64 = 300_000_000;
const NO_MEMORY: &str = "There is not enough memory to open this picture.";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Format {
    #[default]
    Png,
    Jpeg,
    Bmp,
}

impl Format {
    pub const ALL: [Format; 3] = [Format::Png, Format::Jpeg, Format::Bmp];

    pub fn extension(self) -> &'static str {
        match self {
            Format::Png => "png",
            Format::Jpeg => "jpg",
            Format::Bmp => "bmp",
        }
    }

    pub fn from_extension(ext: &str) -> Option<Format> {
        match ext.to_ascii_lowercase().as_str() {
            "png" => Some(Format::Png),
            "jpg" | "jpeg" => Some(Format::Jpeg),
            "bmp" => Some(Format::Bmp),
            _ => None,
        }
    }

    /// Whether pictures of this size can be stored at all.
    pub fn fits(self, b: &Bitmap) -> bool {
        self != Format::Jpeg || b.w.max(b.h) <= jpeg::MOST_SIDE
    }

    pub fn encode(self, b: &Bitmap, quality: u8) -> Result<Vec<u8>> {
        if !self.fits(b) {
            return Err("JPEG files cannot be longer than 65,535 pixels. Save it as PNG instead.");
        }
        Ok(match self {
            Format::Png => png::encode(b),
            Format::Jpeg => jpeg::encode(b, quality),
            Format::Bmp => bmp::encode(b),
        })
    }
}

/// Decodes by looking at the file's signature, not its name.
pub fn decode(data: &[u8]) -> Result<Bitmap> {
    match data {
        [0x89, b'P', b'N', b'G', ..] => png::decode(data),
        [0xFF, 0xD8, ..] => jpeg::decode(data),
        [b'B', b'M', ..] => bmp::decode(data),
        _ => Err("This is not a PNG, JPEG or BMP image."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes one image in every format so other programs can be tried on them.
    #[test]
    #[ignore = "writes files to target/samples"]
    fn write_samples() {
        let b = testing::screenshot_like(1001, 613);
        std::fs::create_dir_all("target/samples").unwrap();
        for (name, f, q) in [
            ("a.png", Format::Png, 0),
            ("a.bmp", Format::Bmp, 0),
            ("q95.jpg", Format::Jpeg, 95),
            ("q75.jpg", Format::Jpeg, 75),
        ] {
            std::fs::write(format!("target/samples/{name}"), f.encode(&b, q).unwrap()).unwrap();
        }
    }
}

#[cfg(test)]
pub(crate) mod testing {
    use crate::gfx::Bitmap;

    /// Small deterministic generator, enough for noise in tests.
    pub struct Rng(pub u64);

    impl Rng {
        pub fn next(&mut self) -> u32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 24) as u32
        }
    }

    /// Flat areas, gradients, hard edges and noise: roughly what screenshots contain.
    pub fn screenshot_like(w: i32, h: i32) -> Bitmap {
        let mut r = Rng(0x9E37_79B9_7F4A_7C15);
        let mut b = Bitmap::new(w, h, 0xFF20_2428);
        for y in 0..h {
            for x in 0..w {
                let p = match (x * 4 / w.max(1), y * 3 / h.max(1)) {
                    (0, _) => 0xF3_F3F3,
                    (1, 0) => ((x & 255) << 16 | (y & 255) << 8 | 128) as u32,
                    (2, _) if (x / 3 + y / 7) % 5 == 0 => 0x10_1010,
                    (3, 1) => r.next() & 0xFF_FFFF,
                    _ => 0x20_2428,
                };
                b.row_mut(y)[x as usize] = 0xFF00_0000 | p;
            }
        }
        b
    }
}
