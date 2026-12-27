//! Hostile input for everything that reads data from outside: damaged and dishonest image
//! files, QR codes made to waste time, garbled settings and history files.
//!
//! Every round is made from a number, so a failure can be repeated. The usual test run does
//! a short pass. For a long one, with other numbers every time:
//! `PERFECTPIX_ATTACK=60 cargo test attack` spends 60 seconds on each.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::{Cell, RefCell};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Once;
use std::time::{Duration, Instant};

pub use crate::codec::testing::Rng;

// ---- Watching memory ----

/// Counts what each thread asks for, to catch small files that claim large amounts.
pub struct Counting;

thread_local! {
    static LARGEST: Cell<usize> = const { Cell::new(0) };
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let _ = LARGEST.try_with(|m| m.set(m.get().max(l.size())));
        unsafe { System.alloc(l) }
    }

    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        let _ = LARGEST.try_with(|m| m.set(m.get().max(l.size())));
        unsafe { System.alloc_zeroed(l) }
    }

    unsafe fn realloc(&self, p: *mut u8, l: Layout, size: usize) -> *mut u8 {
        let _ = LARGEST.try_with(|m| m.set(m.get().max(size)));
        unsafe { System.realloc(p, l, size) }
    }

    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) }
    }
}

/// The largest single piece of memory this thread asked for while `f` ran.
pub fn largest_request<R>(f: impl FnOnce() -> R) -> (R, usize) {
    LARGEST.set(0);
    let r = f();
    (r, LARGEST.get())
}

// ---- Running rounds ----

thread_local! {
    /// Where the last panic on this thread happened, while it is being watched for.
    static CAUGHT: RefCell<Option<String>> = const { RefCell::new(None) };
    static WATCHING: Cell<bool> = const { Cell::new(false) };
}

fn watch_panics() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let usual = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if WATCHING.get() {
                CAUGHT.set(Some(info.to_string().replace('\n', " ")));
            } else {
                usual(info);
            }
        }));
    });
}

/// Runs `f` for many numbers and fails at the end with every different panic it caused, and
/// with the slowest round when that took longer than `most`.
pub fn attack(name: &str, rounds: u64, most: Duration, mut f: impl FnMut(&mut Rng)) {
    watch_panics();
    let long = std::env::var("PERFECTPIX_ATTACK").ok().and_then(|s| s.parse().ok()).map(Duration::from_secs_f64);
    let again: Option<u64> = std::env::var("PERFECTPIX_ROUND").ok().and_then(|s| s.parse().ok());
    let (long, rounds) = if again.is_some() { (None, 1) } else { (long, rounds) };
    let first = match long {
        _ if again.is_some() => again.unwrap_or_default(),
        Some(_) => std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos() as u64,
        None => 1,
    };
    let start = Instant::now();
    let mut found: Vec<(String, u64)> = Vec::new();
    let mut slowest = (Duration::ZERO, 0);
    let mut n = 0;
    while long.map_or(n < rounds, |l| start.elapsed() < l) {
        let seed = first.wrapping_add(n);
        let mut r = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        (0..4).for_each(|_| {
            r.next();
        });
        let began = Instant::now();
        WATCHING.set(true);
        let result = catch_unwind(AssertUnwindSafe(|| f(&mut r)));
        WATCHING.set(false);
        slowest = slowest.max((began.elapsed(), seed));
        if result.is_err() {
            let what = CAUGHT.take().unwrap_or_default();
            if found.len() < 20 && !found.iter().any(|(w, _)| w.chars().take(60).eq(what.chars().take(60))) {
                found.push((what, seed));
            }
        }
        n += 1;
    }
    if long.is_some() {
        println!("{name}: {n} rounds, slowest {:?} for {}", slowest.0, slowest.1);
    }
    let list: String = found.iter().map(|(w, s)| format!("\n  round {s}: {w}")).collect();
    assert!(found.is_empty(), "{name}: {} different panics in {n} rounds{list}", found.len());
    // The limits are for an ordinary PC. A slow machine can ask for more patience.
    let patience = std::env::var("PERFECTPIX_PATIENCE").ok().and_then(|s| s.parse().ok()).unwrap_or(1);
    assert!(slowest.0 <= most * patience, "{name}: round {} took {:?}", slowest.1, slowest.0);
}

impl Rng {
    /// 0 up to but not including `n`.
    pub fn below(&mut self, n: usize) -> usize {
        self.next() as usize % n.max(1)
    }

    pub fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }

    pub fn pick<T: Copy>(&mut self, all: &[T]) -> T {
        all[self.below(all.len())]
    }

    /// Numbers that tend to be trouble.
    pub fn nasty(&mut self) -> i64 {
        let edge = [
            0, 1, -1, 2, 7, 8, 9, 127, 128, 255, 256, 32_767, 32_768, 65_535, 65_536, i32::MAX as i64, i32::MIN as i64,
            u32::MAX as i64, i64::MAX, i64::MIN,
        ];
        if self.one_in(3) { self.next() as i64 } else { self.pick(&edge) }
    }

    pub fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| self.next() as u8).collect()
    }

    /// Damages a file the way a bad download or a mean person would.
    pub fn damage(&mut self, d: &mut Vec<u8>) {
        for _ in 0..1 + self.below(8) {
            if d.is_empty() {
                return;
            }
            let at = self.below(d.len());
            match self.below(8) {
                0..=2 => d[at] = self.next() as u8,
                3 => d[at] ^= 1 << self.below(8),
                4 => d[at] = self.pick(&[0, 0xFF, 0x7F, 0x80]),
                5 => d.truncate(at),
                6 => {
                    let part = d[at..(at + self.below(64)).min(d.len())].to_vec();
                    d.splice(at..at, part);
                }
                _ => {
                    let n = self.below(16);
                    d.drain(at..(at + n).min(d.len()));
                }
            }
        }
    }
}

const QUICK: Duration = Duration::from_secs(2);

mod images {
    use super::*;
    use crate::codec::deflate::zlib_compress;
    use crate::codec::inflate::zlib_decompress;
    use crate::codec::testing::screenshot_like;
    use crate::codec::{Format, bmp, decode, jpeg, png};
    use crate::gfx::Bitmap;

    fn picture(r: &mut Rng, most: usize) -> Bitmap {
        let (w, h) = (1 + r.below(most) as i32, 1 + r.below(most) as i32);
        if r.one_in(2) {
            return screenshot_like(w, h);
        }
        let mut b = Bitmap::new(w, h, 0);
        b.px.iter_mut().for_each(|p| *p = 0xFF00_0000 | r.next());
        b
    }

    /// A file that is right in every way except for what the caller does to its parts.
    fn png_of(head: &[u8], parts: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
        let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        png::chunk(&mut out, b"IHDR", head);
        parts.iter().for_each(|(k, b)| png::chunk(&mut out, k, b));
        png::chunk(&mut out, b"IEND", &[]);
        out
    }

    fn header(w: u32, h: u32, rest: [u8; 5]) -> Vec<u8> {
        [&w.to_be_bytes()[..], &h.to_be_bytes(), &rest].concat()
    }

    #[test]
    fn attack_png_layouts() {
        attack("png layouts", 400, QUICK, |r| {
            let (kind, depth) = (r.pick(&[0, 2, 3, 4, 6, 6, 1, 7]), r.pick(&[1, 2, 4, 8, 8, 16, 3, 0]));
            let (w, h) = (1 + r.below(70), 1 + r.below(40));
            let channels = [1, 1, 3, 1, 2, 1, 4, 1][kind as usize];
            let row = (w * channels * depth as usize).div_ceil(8) + 1;
            let mut raw = r.bytes(row * h);
            if !r.one_in(4) {
                raw.iter_mut().step_by(row).for_each(|f| *f %= 5);
            }
            if r.one_in(5) {
                raw.truncate(r.below(raw.len()));
            }
            let mut z = zlib_compress(&raw);
            if r.one_in(5) {
                r.damage(&mut z);
            }
            let (colors, clear) = (r.below(800), r.below(300));
            let (plte, trns) = (r.bytes(colors), r.bytes(clear));
            let head = header(w as u32, h as u32, [depth, kind, 0, 0, r.one_in(20) as u8]);
            let _ = decode(&png_of(&head, &[(b"PLTE", &plte), (b"tRNS", &trns), (b"IDAT", &z)]));
        });
    }

    #[test]
    fn attack_damaged_files() {
        attack("damaged files", 1500, QUICK, |r| {
            let b = picture(r, 60);
            let quality = 1 + r.below(100) as u8;
            let mut d = r.pick(&Format::ALL).encode(&b, quality).unwrap();
            r.damage(&mut d);
            if let Ok(b) = decode(&d) {
                assert_eq!(b.px.len(), b.w as usize * b.h as usize);
            }
        });
    }

    #[test]
    fn attack_noise() {
        attack("noise", 3000, QUICK, |r| {
            let n = r.below(600);
            let mut d = r.bytes(n);
            let start: &[u8] = r.pick(&[&[0xFF, 0xD8, 0xFF, 0xC0][..], b"BM", &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]]);
            d.splice(0..0, start.iter().copied());
            let _ = decode(&d);
            let mut z = vec![0x78, 0x9C];
            z.extend(&d[2..]);
            let _ = zlib_decompress(&z, r.below(5000));
        });
    }

    /// Nothing a file says about itself may make us ask for memory it cannot fill.
    #[test]
    fn attack_dishonest_sizes() {
        attack("dishonest sizes", 60, QUICK, |r| {
            let (w, h) = r.pick(&[(17_000u32, 17_000u32), (300_000_000, 1), (1, 300_000_000), (65_500, 4_500), (3, 99_000_000)]);
            let small = zlib_compress(&r.bytes(100));
            let mut files = vec![png_of(&header(w, h, [8, 6, 0, 0, 0]), &[(b"IDAT", &small)])];
            files.push(png_of(&header(w, h, [1, 0, 0, 0, 0]), &[(b"IDAT", &small)]));
            let mut j = jpeg::encode(&screenshot_like(16, 16), 80);
            let at = j.windows(2).position(|p| p == [0xFF, 0xC0]).unwrap();
            j[at + 5..at + 9].copy_from_slice(&[(h >> 8) as u8 | 1, h as u8, (w >> 8) as u8 | 1, w as u8]);
            files.push(j);
            let mut b = bmp::encode(&screenshot_like(16, 16));
            b[18..22].copy_from_slice(&w.to_le_bytes());
            b[22..26].copy_from_slice(&h.to_le_bytes());
            files.push(b);
            for f in files {
                let (result, most) = largest_request(|| decode(&f));
                let kind = f[1] as char;
                assert!(most < 64 << 20, "{kind} of {w}x{h} in {} bytes asked for {} MB", f.len(), most >> 20);
                assert!(kind == '\u{D8}' || result.is_err(), "{kind} of {w}x{h} was believed");
            }
        });
    }

    #[test]
    fn attack_what_we_write_ourselves() {
        attack("round trips", 150, QUICK, |r| {
            let b = picture(r, 130);
            for f in [Format::Png, Format::Bmp] {
                assert!(decode(&f.encode(&b, 0).unwrap()).unwrap() == b, "{f:?} of {}x{}", b.w, b.h);
            }
            let j = decode(&jpeg::encode(&b, 1 + r.below(100) as u8)).unwrap();
            assert_eq!((j.w, j.h), (b.w, b.h));
        });
    }

    /// A stream of a few hundred kilobytes that says very little, very often.
    #[test]
    fn attack_with_empty_blocks() {
        // Bits 0, 1 0 and seven zeros: a block with the fixed codes that ends at once.
        let mut z = vec![0x78, 0x9C];
        let (mut acc, mut n) = (0u32, 0);
        for _ in 0..400_000 {
            acc |= 0b010 << n;
            n += 10;
            while n >= 8 {
                z.push(acc as u8);
                acc >>= 8;
                n -= 8;
            }
        }
        let start = Instant::now();
        assert!(zlib_decompress(&z, 1000).is_err());
        assert!(start.elapsed() < QUICK, "{} bytes took {:?}", z.len(), start.elapsed());
    }

    #[test]
    fn pictures_of_any_shape_are_written_or_refused() {
        for (w, h) in [(70_000, 3), (3, 70_000), (65_535, 2), (65_536, 2)] {
            let b = screenshot_like(w, h);
            for f in Format::ALL {
                match f.encode(&b, 80) {
                    Ok(d) => {
                        let back = decode(&d).unwrap();
                        assert_eq!((back.w, back.h), (w, h), "{f:?}");
                    }
                    Err(_) => assert!(f == Format::Jpeg && w.max(h) > 65_535),
                }
            }
        }
    }
}

mod codes {
    use super::*;
    use crate::gfx::Bitmap;
    use crate::qr;

    const LIMIT: Duration = Duration::from_secs(6);

    #[test]
    fn attack_damaged_codes() {
        attack("damaged codes", 25, LIMIT, |r| {
            let text: String = (0..1 + r.below(300)).map(|_| char::from_u32(32 + r.below(200) as u32).unwrap_or('x')).collect();
            let Some(g) = qr::encode(&text) else { return };
            let mut b = g.picture(1 + r.below(6) as i32);
            for _ in 0..r.below(400) {
                let at = r.below(b.px.len());
                b.px[at] = 0xFF00_0000 | r.pick(&[0, 0xFF_FFFF, 0x80_8080]);
            }
            if r.one_in(3) {
                let (x, y) = (r.below(b.w as usize) as i32, r.below(b.h as usize) as i32);
                b.pixelate_rect(crate::gfx::Rect::new(x, y, 30, 30), 5);
            }
            if r.one_in(3) {
                b = b.resampled(1 + r.below(400) as i32, 1 + r.below(400) as i32);
            }
            qr::read::read(&b);
        });
    }

    #[test]
    fn attack_reading_noise() {
        attack("reading noise", 10, LIMIT, |r| {
            let mut b = Bitmap::new(1 + r.below(500) as i32, 1 + r.below(500) as i32, 0);
            let cell = 1 + r.below(6) as i32;
            let w = b.w;
            let colors: Vec<u32> = (0..300_000).map(|_| if r.one_in(2) { !0 } else { 0xFF00_0000 }).collect();
            for (i, p) in b.px.iter_mut().enumerate() {
                let (x, y) = (i as i32 % w / cell, i as i32 / w / cell);
                *p = colors[(y * 500 + x) as usize % colors.len()];
            }
            qr::read::read(&b);
        });
    }

    /// Thousands of the corner squares that a reader looks for, and no code.
    #[test]
    fn attack_a_wall_of_corners() {
        let square = |x: i32, y: i32| {
            let ring = (x - 3).abs().max((y - 3).abs());
            (0..7).contains(&x) && (0..7).contains(&y) && ring != 2
        };
        for (w, h, cell) in [(1920, 1080, 1), (2560, 1440, 2), (3840, 2160, 1)] {
            let mut b = Bitmap::new(w, h, !0);
            for (i, p) in b.px.iter_mut().enumerate() {
                let (x, y) = (i as i32 % w / cell % 8, i as i32 / w / cell % 8);
                *p = if square(x, y) { 0xFF00_0000 } else { !0 };
            }
            let start = Instant::now();
            qr::read::read(&b);
            assert!(start.elapsed() < LIMIT, "{w}x{h} took {:?}", start.elapsed());
        }
    }
}

mod files {
    use super::*;
    use crate::capture::Source;
    use crate::codec::Format;
    use crate::gfx::{Bitmap, Rect};
    use crate::history::History;
    use crate::naming;
    use crate::settings::Settings;
    use crate::sys::Time;
    use std::path::PathBuf;

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("perfectpix-attack-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn time(r: &mut Rng) -> Time {
        let mut n = || r.nasty() as u16;
        Time { year: n(), month: n(), day: n(), weekday: n(), hour: n(), minute: n(), second: n(), ms: n() }
    }

    #[test]
    fn attack_settings() {
        let dir = folder("settings");
        let file = dir.join("settings.txt");
        attack("settings", 300, QUICK, |r| {
            let good = Settings { last_region: Some(Rect::new(1, 2, 3, 4)), folder: "D:/x".into(), ..Default::default() };
            good.save(&file).unwrap();
            let mut lines: Vec<String> = std::fs::read_to_string(&file).unwrap().lines().map(str::to_owned).collect();
            for _ in 0..1 + r.below(12) {
                let i = r.below(lines.len());
                let name = lines[i].split('=').next().unwrap().to_owned();
                let n = 1 + r.below(5);
                let v: Vec<String> = (0..n).map(|_| r.nasty().to_string()).collect();
                lines[i] = format!("{name}={}", v.join(" "));
            }
            let mut d = lines.join("\n").into_bytes();
            if r.one_in(2) {
                r.damage(&mut d);
            }
            std::fs::write(&file, d).unwrap();
            let s = Settings::load(&file);
            assert!((10..=100).contains(&s.jpeg_quality) && s.delay_seconds <= 60 && (5..=60).contains(&s.record_fps));
            if let Some(area) = s.last_region {
                area.intersect(&Rect::new(-1920, 0, 6400, 1440));
            }
            s.save(&file).unwrap();
            assert!(Settings::load(&file) == s, "changed by saving and loading");
        });
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// What GitHub answers with, or somebody who pretends to be it.
    #[test]
    fn attack_update_answers() {
        const GOOD: [&str; 5] = [
            "https://github.com/a/b/releases/tag/v1.2.3", "https://release-assets.githubusercontent.com/a?b=c",
            "v12.0.99", "/a/b/releases/latest", "http://127.0.0.1:80/x",
        ];
        const PARTS: [&str; 14] =
            ["@", ":", "//", "/", "\\", "?", "#", ".", "github.com", ".githubusercontent.com", "https://", "v", "%00", "999999999999"];
        attack("update answers", 3000, QUICK, |r| {
            let mut s = r.pick(&GOOD).to_owned();
            for _ in 0..r.below(6) {
                let mut at = r.below(s.len() + 1);
                while !s.is_char_boundary(at) {
                    at -= 1;
                }
                let part = if r.one_in(3) { r.nasty().to_string() } else { r.pick(&PARTS).into() };
                s.insert_str(at, &part);
            }
            let mut d = s.clone().into_bytes();
            if r.one_in(2) {
                r.damage(&mut d);
            }
            crate::update::digest(&s);
            crate::update::digest(&String::from_utf8_lossy(&d));
        });
    }

    #[test]
    fn attack_history() {
        let dir = folder("history");
        let file = dir.join("history.tsv");
        attack("history", 150, QUICK, |r| {
            let mut text = String::new();
            for _ in 0..r.below(20) {
                let id = r.nasty();
                let t: Vec<String> = (0..8).map(|_| r.below(70_000).to_string()).collect();
                text += &format!("{id}\t{}\t{}x{}\tD:\\none\\{}.png\n", t.join(" "), r.nasty(), r.nasty(), r.next());
            }
            text += &format!("{}\t1 1 1 1 1 1 1 1\t5x5\tD:\\none.png\n", r.pick(&[u64::MAX, u64::MAX - 1, 7]));
            let mut d = text.into_bytes();
            if r.one_in(3) {
                r.damage(&mut d);
            }
            std::fs::write(&file, d).unwrap();
            let mut h = History::load(&dir);
            let at = time(r);
            let id = h.add(at, (3, 3), dir.join("a.png"), Bitmap::new(3, 3, !0));
            assert_eq!(h.entries.iter().filter(|e| e.id == id).count(), 1, "two entries with one number");
            for e in h.entries.clone() {
                let _ = (e.when(), e.name(), h.thumb(e.id));
            }
            h.remove(id);
            let n = h.entries.len();
            assert_eq!(History::load(&dir).entries.len(), n);
        });
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Titles come from other programs, so they may contain anything.
    #[test]
    fn attack_names() {
        let dir = folder("names");
        attack("names", 300, QUICK, |r| {
            let mut any = |most: usize| -> String {
                (0..r.below(most))
                    .map(|_| match r.below(6) {
                        0 => r.pick(&['/', '\\', ':', '.', ' ', '*', '?', '%', '\0', '\n', '"', '<', '|']),
                        1 => r.pick(&['\u{202E}', '\u{200F}', '\u{FEFF}', '\u{2066}', '\u{7F}', '\u{85}', '\u{FFFF}']),
                        2 => char::from_u32(0x1_F600 + r.below(60) as u32).unwrap(),
                        3 => char::from_u32(r.below(0xD800) as u32).unwrap(),
                        _ => (b'a' + r.below(26) as u8) as char,
                    })
                    .collect()
            };
            let source = Source { title: any(300), process: any(300) };
            let pattern = any(20);
            let s = Settings {
                folder: dir.clone(),
                subfolder: format!("{}/%t", any(12)),
                file_name: format!("{pattern}%t%pn%pn%t%i"),
                format: r.pick(&Format::ALL),
                ..Default::default()
            };
            let at = time(r);
            let c = naming::Context { time: at, size: (r.nasty() as i32, r.nasty() as i32), source: &source, counter: r.next() };
            let p = naming::target(&s, &c);
            assert!(p.starts_with(&dir) && !p.components().any(|c| c.as_os_str() == ".."), "{p:?}");
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            let hidden = |c: char| matches!(c, '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}');
            assert!(!name.chars().any(hidden), "{name:?} can pretend to be another kind of file");
            let made = naming::write_new(&p, b"x").unwrap_or_else(|e| panic!("{e} for {p:?}"));
            assert_eq!(std::fs::read(&made).unwrap(), b"x");
            assert!(made.starts_with(&dir));
        });
        std::fs::remove_dir_all(dir).unwrap();
    }
}

mod pixels {
    use super::*;
    use crate::gfx::{Bitmap, Canvas, Color, Rect};
    use crate::stitch::Stitcher;
    use crate::text::{self, Face, Font};

    fn number(r: &mut Rng) -> i32 {
        if r.one_in(6) { r.nasty() as i32 } else { r.below(300) as i32 - 80 }
    }

    fn real(r: &mut Rng) -> f32 {
        match r.below(12) {
            0 => r.nasty() as f32,
            1 => r.pick(&[1e9, -1e9, 1e20, 0.0, -0.0, 0.0001]),
            _ => r.below(4000) as f32 / 10.0 - 80.0,
        }
    }

    /// Shapes at any place and of any size, most of them partly or fully out of the picture.
    #[test]
    fn attack_drawing() {
        attack("drawing", 1500, QUICK, |r| {
            let mut b = Bitmap::new(r.below(200) as i32, r.below(200) as i32, 0xFF20_3040);
            let c = Color(r.next() << 8 | r.next() & 255);
            let rect = Rect::new(number(r), number(r), number(r), number(r));
            let (p, q) = ((real(r), real(r)), (real(r), real(r)));
            let (radius, t) = (real(r).abs(), real(r).abs());
            let mut cv = Canvas::new(&mut b);
            match r.below(16) {
                0 => cv.fill(rect, c),
                1 => cv.frame(rect, number(r), c),
                2 => cv.squircle(rect, radius, c),
                3 => cv.squircle_stroke(rect, radius, t, c),
                4 => cv.round_rect_stroke(rect, radius, t, c),
                5 => cv.circle(p, radius, c),
                6 => cv.ring(p, radius, t, c),
                7 => cv.ellipse((p.0, p.1, q.0, q.1), Some(t), c),
                8 => cv.line(p, q, t, c),
                9 => cv.polyline(&[p, q, (real(r), real(r)), p], t, c),
                10 => cv.convex(&[p, q, (real(r), real(r))], c),
                11 => b.blur_rect(rect, number(r)),
                12 => b.pixelate_rect(rect, number(r)),
                13 => {
                    let o = Bitmap::new(r.below(50) as i32, r.below(50) as i32, !0);
                    cv.blit(&o, number(r), number(r));
                    cv.paint(&o, number(r), number(r));
                }
                14 => {
                    b.crop(rect);
                    b.thumbnail(1 + r.below(100) as i32, 1 + r.below(100) as i32);
                }
                _ => {
                    let s: String = (0..r.below(40)).map(|_| char::from_u32(r.next() % 0x3000).unwrap_or('?')).collect();
                    text::draw(&mut cv, Font::new(Face::Regular, r.below(60) as f32), &s, number(r), number(r), c);
                }
            }
        });
    }

    #[test]
    fn attack_stitching() {
        attack("stitching", 60, QUICK, |r| {
            let (w, h) = (1 + r.below(300), 1 + r.below(200));
            let frame = |r: &mut Rng| -> Vec<u32> {
                let step = 1 + r.below(w * 2);
                let colors: Vec<u32> = (0..64).map(|_| r.next()).collect();
                (0..w * h).map(|i| colors[i / step % 64]).collect()
            };
            let mut s = Stitcher::new(&frame(r), w as i32);
            for _ in 0..6 {
                let expected = if r.one_in(2) { Some(r.nasty() as i32 / 2) } else { None };
                s.add(&frame(r), expected);
            }
            let b = s.finish();
            assert_eq!(b.px.len(), b.w as usize * b.h as usize);
        });
    }

    /// Someone pastes a book into a field.
    #[test]
    fn text_of_any_length_is_drawn_in_time() {
        let mut b = Bitmap::new(400, 100, !0);
        let f = Font::new(Face::Regular, 14.0);
        for n in [5_000, 100_000, 1_000_000] {
            let s = "word ".repeat(n / 5);
            let start = Instant::now();
            text::draw(&mut Canvas::new(&mut b), f, &s, 5, 5, Color::BLACK);
            text::fit(f, &s, 300);
            text::fit_middle(f, &s, 300);
            assert!(start.elapsed() < QUICK, "{n} letters took {:?}", start.elapsed());
        }
    }
}
