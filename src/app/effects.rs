//! Adjustments to a whole picture, and the frame that can go around it.

use std::sync::Arc;

use crate::gfx::bitmap::par_chunks;
use crate::gfx::canvas::blend;
use crate::gfx::{Bitmap, Color, Rect};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tone {
    #[default]
    None,
    Gray,
    Sepia,
    Invert,
}

impl Tone {
    pub const ALL: [Tone; 4] = [Tone::None, Tone::Gray, Tone::Sepia, Tone::Invert];
}

/// What can be behind a framed picture: two colours that blend from corner to corner.
pub const BACKDROPS: [(u32, u32, &str); 8] = [
    (0xFF_FFFF, 0xFF_FFFF, "White"),
    (0x15_161A, 0x15_161A, "Black"),
    (0xE9_E4DA, 0xCF_C6B4, "Sand"),
    (0x7F_C4F5, 0x3A_6FD8, "Sky"),
    (0x5B_5FE0, 0xC0_4FB5, "Dusk"),
    (0x5C_CB8F, 0x1E_7F86, "Meadow"),
    (0xFF_CF3F, 0xF0_6A3C, "Ember"),
    (0x5A_6472, 0x2A_303A, "Slate"),
];

/// Everything is 0 when a picture is left as it is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Effects {
    /// These three go from -100 to 100.
    pub brightness: i32,
    pub contrast: i32,
    pub saturation: i32,
    pub tone: Tone,
    pub blur: i32,
    pub sharpen: i32,
    pub padding: i32,
    pub corners: i32,
    pub shadow: i32,
    pub border: i32,
    pub backdrop: usize,
}

impl Effects {
    fn recolors(&self) -> bool {
        (self.brightness, self.contrast, self.saturation, self.tone) != (0, 0, 0, Tone::None)
    }

    fn has_frame(&self) -> bool {
        self.padding > 0 || self.corners > 0 || self.border > 0
    }

    pub fn is_plain(&self) -> bool {
        !self.recolors() && !self.has_frame() && self.blur == 0 && self.sharpen == 0
    }

    /// How far the picture moves right and down to make room for the frame.
    pub fn inset(&self) -> i32 {
        self.padding + self.border
    }

    pub fn render(&self, source: &Arc<Bitmap>) -> Arc<Bitmap> {
        if self.is_plain() {
            return source.clone();
        }
        let mut b = if self.recolors() { self.recolored(source) } else { (**source).clone() };
        let all = b.rect();
        if self.sharpen > 0 {
            sharpen(&mut b, self.sharpen);
        }
        if self.blur > 0 {
            b.blur_rect(all, self.blur);
        }
        Arc::new(if self.has_frame() { self.framed(&b) } else { b })
    }

    fn recolored(&self, source: &Bitmap) -> Bitmap {
        let gain = 1.0 + self.contrast as f32 / if self.contrast > 0 { 50.0 } else { 100.0 };
        let level: [i32; 256] = std::array::from_fn(|v| {
            let v = (v as f32 - 127.5) * gain + 127.5 + self.brightness as f32 * 1.6;
            v.round().clamp(0.0, 255.0) as i32
        });
        // In 256ths: how much of the difference to grey is kept.
        let vivid = 256 + self.saturation * 256 / if self.saturation > 0 { 60 } else { 100 };
        let tone = self.tone;
        let mut b = Bitmap::new(source.w, source.h, 0);
        let w = b.w as usize;
        par_chunks(&mut b.px, w, |y, row| {
            for (p, from) in row.iter_mut().zip(source.row(y as i32)) {
                let c = [16, 8, 0].map(|s| level[(from >> s & 255) as usize]);
                let grey = (c[0] * 77 + c[1] * 150 + c[2] * 29 + 128) >> 8;
                let c = c.map(|v| (grey + (((v - grey) * vivid) >> 8)).clamp(0, 255));
                let grey = (c[0] * 77 + c[1] * 150 + c[2] * 29 + 128) >> 8;
                let c = match tone {
                    Tone::None => c,
                    Tone::Gray => [grey; 3],
                    Tone::Sepia => [(grey * 274) >> 8, (grey * 244) >> 8, (grey * 190) >> 8].map(|v| v.min(255)),
                    Tone::Invert => c.map(|v| 255 - v),
                };
                *p = 0xFF00_0000 | (c[0] << 16 | c[1] << 8 | c[2]) as u32;
            }
        });
        b
    }

    fn framed(&self, picture: &Bitmap) -> Bitmap {
        let i = self.inset();
        let (w, h) = (picture.w + 2 * i, picture.h + 2 * i);
        let at = Rect::new(i, i, picture.w, picture.h);
        let most = picture.w.min(picture.h) as f32 / 2.0;
        let radius = (self.corners as f32).min(most);
        let plate = at.inset(-self.border);
        let outer = if radius > 0.0 { radius + self.border as f32 } else { 0.0 };
        let (c0, c1, _) = BACKDROPS[self.backdrop % BACKDROPS.len()];
        let (c0, c1) = (Color::rgb(c0), Color::rgb(c1));
        let line = c0.mix(c1, 0.5).ink().0;
        // The light comes from above, so the shadow falls a little lower.
        let (spread, fall) = (self.shadow as f32 * 0.9, (self.shadow as f32 * 0.18) as i32);
        let cast = plate.offset(0, fall);
        let k = radius.ceil() as i32;
        let mut out = Bitmap::new(w, h, 0);
        par_chunks(&mut out.px, w as usize, |y, row| {
            let y = y as i32;
            for (x, p) in row.iter_mut().enumerate() {
                let x = x as i32;
                // Straight copies wherever nothing blends.
                if at.contains(x, y) && ((y >= at.y + k && y < at.bottom() - k) || (x >= at.x + k && x < at.right() - k)) {
                    *p = picture.px[((y - at.y) * picture.w + x - at.x) as usize] | 0xFF00_0000;
                    continue;
                }
                let t = (x as f32 / w as f32 + y as f32 / h as f32) / 2.0;
                let mut c = if c0 == c1 { c0.0 } else { c0.mix(c1, t).0 };
                if self.shadow > 0 {
                    let v = 1.0 - (outside(cast, outer, x, y) / spread).clamp(0.0, 1.0);
                    c = blend(c, 0xFF00_0000, (v * v * 150.0) as u32);
                }
                let cover = |r, radius| ((0.5 - outside(r, radius, x, y)).clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
                if self.border > 0 {
                    c = blend(c, line, cover(plate, outer));
                }
                if at.contains(x, y) {
                    let own = picture.px[((y - at.y) * picture.w + x - at.x) as usize] | 0xFF00_0000;
                    c = blend(c, own, cover(at, radius));
                }
                *p = c | 0xFF00_0000;
            }
        });
        out
    }
}

/// Distance from the middle of a pixel to the edge of a rounded rectangle, negative inside.
fn outside(r: Rect, radius: f32, x: i32, y: i32) -> f32 {
    let (hw, hh) = (r.w as f32 / 2.0, r.h as f32 / 2.0);
    let dx = (x as f32 + 0.5 - r.x as f32 - hw).abs() - hw + radius;
    let dy = (y as f32 + 0.5 - r.y as f32 - hh).abs() - hh + radius;
    dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - radius
}

/// Adds back what a slight blur takes away.
fn sharpen(b: &mut Bitmap, amount: i32) {
    let mut soft = b.clone();
    soft.blur_rect(b.rect(), 1);
    let w = b.w as usize;
    par_chunks(&mut b.px, w, |y, row| {
        for (p, s) in row.iter_mut().zip(soft.row(y as i32)) {
            let c = [16, 8, 0].map(|k| {
                let (v, s) = ((*p >> k & 255) as i32, (s >> k & 255) as i32);
                (v + (v - s) * amount / 50).clamp(0, 255) as u32
            });
            *p = 0xFF00_0000 | c[0] << 16 | c[1] << 8 | c[2];
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::testing::screenshot_like;

    #[test]
    fn plain_effects_share_the_picture() {
        let b = Arc::new(screenshot_like(40, 30));
        let fx = Effects { backdrop: 3, shadow: 20, ..Effects::default() };
        assert!(Arc::ptr_eq(&fx.render(&b), &b), "a shadow needs a frame to fall on");
    }

    #[test]
    fn colours_change_as_named() {
        let one = |p: u32, fx: Effects| fx.render(&Arc::new(Bitmap::new(3, 3, 0xFF00_0000 | p))).px[4] & 0xFF_FFFF;
        let plain = Effects::default();
        assert_eq!(one(0x20_40F0, Effects { tone: Tone::Invert, ..plain }), 0xDF_BF0F);
        let grey = one(0x20_40F0, Effects { saturation: -100, ..plain });
        assert_eq!(grey, one(0x20_40F0, Effects { tone: Tone::Gray, ..plain }));
        assert_eq!((grey >> 16, grey >> 8 & 255), (grey & 255, grey & 255));
        assert!(one(0x80_8080, Effects { brightness: 20, ..plain }) > 0x90_9090);
        assert_eq!(one(0x40_4040, Effects { contrast: -100, ..plain }), 0x80_8080);
        assert_eq!(one(0xF0_F0F0, Effects { contrast: 100, ..plain }), 0xFF_FFFF);
        let vivid = one(0x80_6060, Effects { saturation: 50, ..plain });
        assert!(vivid >> 16 > 0x80 && vivid & 255 < 0x60, "{vivid:06X}");
    }

    #[test]
    fn the_frame_leaves_the_picture_alone() {
        let b = Arc::new(screenshot_like(200, 120));
        let fx = Effects { padding: 30, corners: 12, shadow: 40, border: 3, backdrop: 4, ..Effects::default() };
        let f = fx.render(&b);
        assert_eq!((f.w, f.h), (266, 186));
        let middle = Rect::new(0, 12, 200, 96);
        assert!(f.crop(middle.offset(33, 33)) == b.crop(middle));
        // The corner shows the border instead of the picture.
        let ink = Color::rgb(0x5B_5FE0).mix(Color::rgb(0xC0_4FB5), 0.5).ink().0;
        assert_eq!(f.get(33 + 100, 31), Some(ink));
        assert_ne!(f.get(33, 33), b.get(0, 0));
        assert!(f.px.iter().all(|p| p >> 24 == 255));
    }

    #[test]
    fn sharpening_raises_an_edge_and_blurring_lowers_it() {
        let mut b = Bitmap::new(40, 9, 0xFF60_6060);
        for y in 0..9 {
            b.row_mut(y)[20..].fill(0xFFA0_A0A0);
        }
        let b = Arc::new(b);
        let step = |fx: Effects| {
            let r = fx.render(&b);
            (r.get(20, 4).unwrap() & 255) as i32 - (r.get(19, 4).unwrap() & 255) as i32
        };
        assert!(step(Effects { sharpen: 50, ..Effects::default() }) > 0x40);
        assert!(step(Effects { blur: 3, ..Effects::default() }) < 0x20);
    }
}
