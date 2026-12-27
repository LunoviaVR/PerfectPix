//! What a floating panel is made of: glass over the piece of the screen behind it. The panel
//! hides from captures, so it can keep looking at what it covers.

use std::time::{Duration, Instant};

use super::Theme;
use crate::capture::Grabber;
use crate::gfx::{Bitmap, Canvas, Rect};

/// How far around itself a panel gathers light, in device-independent pixels.
const REACH: f32 = 48.0;
const APPEAR: f32 = 0.16;

pub struct Behind {
    /// Of the panel's corners, in device-independent pixels.
    pub radius: f32,
    /// How far the panel travels as it appears.
    pub rise: f32,
    seen: Bitmap,
    /// Where the panel is in `seen`.
    at: (i32, i32),
    eye: Option<Grabber>,
    every: Duration,
    looked: Instant,
    born: Instant,
    pane: Option<(PaneKey, Bitmap)>,
}

type PaneKey = (i32, i32, bool, bool);

impl Behind {
    /// Glass over a picture that never changes, with the panel's corner at `at`.
    pub fn still(seen: Bitmap, at: (i32, i32), radius: f32) -> Behind {
        let now = Instant::now();
        Behind { radius, rise: 0.0, seen, at, eye: None, every: Duration::MAX, looked: now, born: now, pane: None }
    }

    /// Glass over the screen, for a panel about to open at `r`.
    pub fn screen(r: Rect, scale: f32, radius: f32, every: Duration) -> Behind {
        let m = (REACH * scale) as i32;
        let mut b = Behind::still(Bitmap::new(1, 1, 0xFF80_8080), (m, m), radius);
        b.eye = Grabber::new(r.inset(-m));
        b.every = every;
        b.look();
        b
    }

    /// What a solid panel is above: nothing it would show.
    pub fn nothing(radius: f32) -> Behind {
        Behind::still(Bitmap::new(1, 1, 0xFF80_8080), (0, 0), radius)
    }

    /// Stops looking at the screen, for when the panel would only see itself.
    pub fn close_eye(&mut self) {
        self.eye = None;
    }

    /// Takes another look when it is time. Returns how long until the next one.
    pub fn refresh(&mut self) -> Option<Duration> {
        self.eye.as_ref()?;
        let waited = self.looked.elapsed();
        if waited < self.every {
            return Some(self.every - waited);
        }
        self.look();
        Some(self.every)
    }

    fn look(&mut self) {
        self.looked = Instant::now();
        let Some(eye) = &mut self.eye else { return };
        let (w, h) = eye.size();
        let Some(px) = eye.grab(false) else { return };
        let same = self.seen.px.len() == px.len() && self.seen.px.iter().zip(px).all(|(a, b)| (a ^ b) & 0xFF_FFFF == 0);
        if !same {
            self.seen = Bitmap { w, h, px: px.iter().map(|p| p | 0xFF00_0000).collect() };
            self.pane = None;
        }
    }

    pub fn draw(&mut self, cv: &mut Canvas, th: &Theme, scale: f32) {
        let r = cv.bmp.rect();
        let key = (r.w, r.h, th.dark, th.clear);
        if self.pane.as_ref().is_none_or(|p| p.0 != key) {
            let at = Rect::new(self.at.0, self.at.1, r.w, r.h);
            self.pane = Some((key, th.glass.pane(&self.seen, at, self.radius * scale, scale)));
        }
        if let Some((_, pane)) = &self.pane {
            cv.bmp.px.copy_from_slice(&pane.px);
        }
    }

    /// The shadow of a panel of this size, reaching equally far past every side.
    pub fn shadow(&self, r: Rect, th: &Theme, scale: f32) -> Bitmap {
        let m = (34.0 * scale) as i32;
        let mut b = Bitmap::new(r.w + 2 * m, r.h + 2 * m, 0);
        let own = Rect::new(m, m, r.w, r.h);
        Canvas::new(&mut b).squircle_shadow(own, self.radius * scale, 24.0 * scale, (8.0 * scale) as i32, th.shadow);
        b
    }

    /// How visible the panel is by now, how much lower it still is, and whether that is all.
    pub fn appearance(&self, motion: bool, scale: f32) -> (u8, i32, bool) {
        let t = (self.born.elapsed().as_secs_f32() / APPEAR).min(1.0);
        if !motion || t >= 1.0 {
            return (255, 0, true);
        }
        let eased = 1.0 - (1.0 - t).powi(3);
        ((eased * 255.0) as u8, ((1.0 - eased) * self.rise * scale) as i32, false)
    }
}
