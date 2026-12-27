//! Text measuring and drawing. Windows rasterises the glyphs; we keep the coverage and
//! blend it ourselves, so text obeys the same clip and colours as everything else.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use crate::gfx::{Canvas, Color, Rect};
use crate::win32::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Face {
    Regular,
    Strong,
    /// For large titles.
    Display,
    Mono,
    /// The signs on the buttons of a window.
    Symbol,
}

/// A face at a pixel size (the em height, like CSS `font-size`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Font {
    pub face: Face,
    pub px: i32,
}

impl Font {
    pub fn new(face: Face, px: f32) -> Font {
        Font { face, px: (px.round() as i32).clamp(1, 1000) }
    }
}

struct Loaded {
    handle: HANDLE,
    height: i32,
}

struct Mask {
    w: i32,
    h: i32,
    cov: Vec<u8>,
}

struct Engine {
    dc: HDC,
    fonts: HashMap<Font, Loaded>,
    masks: HashMap<(Font, String), Rc<Mask>>,
    /// Bytes in `masks`.
    kept: usize,
}

thread_local! {
    static ENGINE: RefCell<Engine> = RefCell::new(Engine {
        dc: unsafe { CreateCompatibleDC(0) },
        fonts: HashMap::new(),
        masks: HashMap::new(),
        kept: 0,
    });
}

const SYSTEM_FONT: i32 = 13;
const MOST_FONTS: usize = 150;
const MOST_MASKS: usize = 1500;
const MOST_KEPT: usize = 24 << 20;
/// Windows measures at most 8192 letters at once.
const MOST_LETTERS: usize = 4096;

/// Room around the measured box for glyphs that lean out of it.
const PAD: i32 = 3;

impl Engine {
    fn select(&mut self, f: Font) -> i32 {
        let dc = self.dc;
        if self.fonts.len() >= MOST_FONTS && !self.fonts.contains_key(&f) {
            // Windows gives each program only so many.
            unsafe { SelectObject(dc, GetStockObject(SYSTEM_FONT)) };
            self.fonts.drain().for_each(|(_, l)| unsafe {
                DeleteObject(l.handle);
            });
        }
        let l = self.fonts.entry(f).or_insert_with(|| {
            let (names, weight): (&[&str], i32) = match f.face {
                Face::Regular => (&["Segoe UI Variable Text", "Segoe UI"], 400),
                Face::Strong => (&["Segoe UI Variable Text Semibold", "Segoe UI Semibold", "Segoe UI"], 600),
                Face::Display => (&["Segoe UI Variable Display Semibold", "Segoe UI Semibold", "Segoe UI"], 600),
                Face::Symbol => (&["Segoe Fluent Icons", "Segoe MDL2 Assets"], 400),
                Face::Mono => (&["Cascadia Mono", "Consolas"], 400),
            };
            let mut handle = 0;
            for name in names {
                if handle != 0 {
                    unsafe {
                        SelectObject(dc, GetStockObject(SYSTEM_FONT));
                        DeleteObject(handle);
                    }
                }
                // GDI substitutes silently, so ask what it actually picked.
                handle = unsafe { CreateFontW(-f.px, 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, 4, 0, wide(name).as_ptr()) };
                let mut got = [0u16; 64];
                unsafe {
                    SelectObject(dc, handle);
                    GetTextFaceW(dc, 64, got.as_mut_ptr());
                }
                if from_wide(&got).eq_ignore_ascii_case(name) {
                    break;
                }
            }
            let mut tm = [0i32; 16]; // TEXTMETRICW is 60 bytes and starts with tmHeight
            unsafe {
                SelectObject(dc, handle);
                GetTextMetricsW(dc, tm.as_mut_ptr().cast());
            }
            Loaded { handle, height: tm[0] }
        });
        unsafe { SelectObject(dc, l.handle) };
        l.height
    }

    fn width(&mut self, f: Font, s: &str) -> i32 {
        self.select(f);
        let u: Vec<u16> = s.encode_utf16().collect();
        u.chunks(MOST_LETTERS)
            .map(|u| {
                let mut size = POINT::default();
                unsafe { GetTextExtentPoint32W(self.dc, u.as_ptr(), u.len() as i32, &mut size) };
                size.x
            })
            .fold(0, i32::saturating_add)
    }

    fn mask(&mut self, f: Font, s: &str) -> Rc<Mask> {
        if let Some(m) = self.masks.get(&(f, s.to_owned())) {
            return m.clone();
        }
        let (w, h) = (self.width(f, s) + 2 * PAD, self.select(f));
        let u: Vec<u16> = s.encode_utf16().collect();
        let info = BITMAPINFOHEADER {
            biSize: 40,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        };
        let mut cov = vec![0; (w * h).max(0) as usize];
        unsafe {
            let mut bits = std::ptr::null_mut();
            let dib = CreateDIBSection(self.dc, &info, 0, &mut bits, 0, 0);
            if dib != 0 && !bits.is_null() {
                let old = SelectObject(self.dc, dib);
                SetBkMode(self.dc, 1);
                SetTextColor(self.dc, 0xFF_FFFF);
                TextOutW(self.dc, PAD, 0, u.as_ptr(), u.len() as i32);
                GdiFlush();
                let px = std::slice::from_raw_parts(bits as *const u32, cov.len());
                for (c, p) in cov.iter_mut().zip(px) {
                    *c = (p >> 8) as u8;
                }
                SelectObject(self.dc, old);
                DeleteObject(dib);
            }
        }
        let m = Rc::new(Mask { w, h, cov });
        self.kept += m.cov.len();
        if self.masks.len() > MOST_MASKS || self.kept > MOST_KEPT {
            self.masks.clear();
            self.kept = m.cov.len();
        }
        self.masks.insert((f, s.to_owned()), m.clone());
        m
    }
}

pub fn width(f: Font, s: &str) -> i32 {
    if s.is_empty() { 0 } else { ENGINE.with_borrow_mut(|e| e.width(f, s)) }
}

pub fn line_height(f: Font) -> i32 {
    ENGINE.with_borrow_mut(|e| e.select(f))
}

/// Draws one line with its top-left corner at (x, y).
pub fn draw(cv: &mut Canvas, f: Font, s: &str, x: i32, y: i32, c: Color) {
    if s.is_empty() || y >= cv.clip.bottom() || y.saturating_add(line_height(f)) <= cv.clip.y {
        return;
    }
    // Long lines are drawn in parts, and only those that show.
    let part = (4000 / f.px as usize).clamp(8, 200);
    let mut left = x;
    let mut rest = s;
    while !rest.is_empty() && left < cv.clip.right() {
        let end = rest.char_indices().nth(part).map_or(rest.len(), |(i, _)| i);
        // Between words if possible, as letters may join up.
        let end = if end == rest.len() { end } else { rest[..end].rfind(' ').map_or(end, |i| i + 1) };
        let (now, later) = rest.split_at(end);
        let w = if later.is_empty() && left >= cv.clip.x { 0 } else { width(f, now) };
        if later.is_empty() || left.saturating_add(w + PAD) > cv.clip.x {
            let m = ENGINE.with_borrow_mut(|e| e.mask(f, now));
            cv.mask(&m.cov, Rect::new(left.saturating_sub(PAD), y, m.w, m.h), c);
        }
        left = left.saturating_add(w);
        rest = later;
    }
}

/// More letters than fit on any screen are not even looked at.
fn start(s: &str) -> Vec<char> {
    s.chars().take(2000).collect()
}

/// Shortens `s` with an ellipsis until it fits in `max` pixels.
pub fn fit(f: Font, s: &str, max: i32) -> String {
    if s.len() <= 2000 && width(f, s) <= max {
        return s.to_owned();
    }
    let chars = start(s);
    let (mut lo, mut hi) = (0, chars.len());
    let cut = |n: usize| chars[..n].iter().collect::<String>().trim_end().to_owned() + "…";
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if width(f, &cut(mid)) <= max { lo = mid } else { hi = mid - 1 }
    }
    cut(lo)
}

/// Like `fit`, but drops the middle, so both ends of a path stay readable.
pub fn fit_middle(f: Font, s: &str, max: i32) -> String {
    if s.len() <= 2000 && width(f, s) <= max {
        return s.to_owned();
    }
    let chars = start(s);
    if chars.is_empty() {
        return String::new();
    }
    let cut = |n: usize| {
        let head = n / 2;
        let tail = chars.len() - (n - head);
        chars[..head].iter().chain(&['…']).chain(&chars[tail..]).collect::<String>()
    };
    let (mut lo, mut hi) = (0, chars.len() - 1);
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if width(f, &cut(mid)) <= max { lo = mid } else { hi = mid - 1 }
    }
    cut(lo)
}

/// Greedy word wrap.
pub fn wrap(f: Font, s: &str, max: i32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in s.split_whitespace() {
        let joined = if line.is_empty() { word.to_owned() } else { format!("{line} {word}") };
        if line.is_empty() || width(f, &joined) <= max {
            line = joined;
        } else {
            lines.push(std::mem::replace(&mut line, word.to_owned()));
        }
    }
    lines.push(line);
    lines
}
