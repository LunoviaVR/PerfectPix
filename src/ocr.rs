//! Reading the text in a picture with the recognizer that comes with Windows. It runs on
//! this computer; nothing is sent anywhere.

use std::ffi::c_void;
use std::time::{Duration, Instant};

use crate::com::{Com, check, import};
use crate::gfx::{Bitmap, Rect};
use crate::win32::*;

const ENGINE_STATICS: GUID = GUID(0x5BFFA85A, 0x3384, 0x3540, [0x99, 0x40, 0x69, 0x91, 0x20, 0xD4, 0x28, 0xA8]);
const BITMAP_STATICS: GUID = GUID(0xDF0385DB, 0x672F, 0x4A9D, [0x80, 0x6E, 0xC2, 0x44, 0x2F, 0x34, 0x3E, 0x86]);
const BUFFER_STATICS: GUID = GUID(0x320B7E22, 0x3CB0, 0x4CDF, [0x86, 0x63, 0x1D, 0x28, 0x91, 0x00, 0x65, 0xEB]);
const ASYNC_INFO: GUID = GUID(0x00000036, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);

// Method numbers of the Windows Runtime interfaces, by the object they belong to.
const ENGINE_MAX_SIZE: usize = 6;
const ENGINE_FROM_PROFILE: usize = 10;
const ENGINE_RECOGNIZE: usize = 6;
const BITMAP_FROM_BUFFER: usize = 9;
const BUFFER_FROM_BYTES: usize = 9;
const ASYNC_STATUS: usize = 7;
const ASYNC_ERROR: usize = 8;
const ASYNC_RESULTS: usize = 8;
const RESULT_LINES: usize = 6;
const LIST_GET: usize = 6;
const LIST_SIZE: usize = 7;
const LINE_TEXT: usize = 7;

const BGRA8: i32 = 87;

type HString = *mut c_void;

#[derive(Clone, Copy)]
struct Runtime {
    factory: unsafe extern "system" fn(HString, *const GUID, *mut *mut c_void) -> HRESULT,
    make: unsafe extern "system" fn(*const u16, u32, *mut HString) -> HRESULT,
    chars: unsafe extern "system" fn(HString, *mut u32) -> *const u16,
    free: unsafe extern "system" fn(HString) -> HRESULT,
    leave: unsafe extern "system" fn(),
}

impl Runtime {
    /// Joins this thread to the Windows Runtime.
    fn enter() -> Option<Runtime> {
        const MULTI_THREADED: u32 = 1;
        unsafe {
            let enter: unsafe extern "system" fn(u32) -> HRESULT = import("combase.dll", c"RoInitialize")?;
            let rt = Runtime {
                factory: import("combase.dll", c"RoGetActivationFactory")?,
                make: import("combase.dll", c"WindowsCreateString")?,
                chars: import("combase.dll", c"WindowsGetStringRawBuffer")?,
                free: import("combase.dll", c"WindowsDeleteString")?,
                leave: import("combase.dll", c"RoUninitialize")?,
            };
            (enter(MULTI_THREADED) >= 0).then_some(rt)
        }
    }

    fn statics(&self, class: &str, iid: &GUID) -> Result<Com, String> {
        let name: Vec<u16> = class.encode_utf16().collect();
        let mut s = std::ptr::null_mut();
        unsafe {
            check((self.make)(name.as_ptr(), name.len() as u32, &mut s))?;
            let made = Com::made(|p| (self.factory)(s, iid, p));
            (self.free)(s);
            made
        }
    }

    fn text(&self, from: &Com, method: usize) -> Result<String, String> {
        let mut s: HString = std::ptr::null_mut();
        unsafe {
            check(from.call(method, (&mut s as *mut HString,)))?;
            let mut n = 0;
            let p = (self.chars)(s, &mut n);
            let out = if n == 0 { String::new() } else { String::from_utf16_lossy(std::slice::from_raw_parts(p, n as usize)) };
            (self.free)(s);
            Ok(out)
        }
    }
}

/// Returns the text line by line, empty when there is none.
pub fn read(image: &Bitmap) -> Result<String, String> {
    if image.w == 0 || image.h == 0 {
        return Ok(String::new());
    }
    let work = || {
        let rt = Runtime::enter().ok_or("This version of Windows cannot read text.")?;
        let text = recognize(&rt, image);
        unsafe { (rt.leave)() };
        text
    };
    std::thread::scope(|s| {
        // On a thread of its own, because the caller's may be set up differently.
        let reading = std::thread::Builder::new().spawn_scoped(s, work).map_err(|e| e.to_string())?;
        reading.join().unwrap_or_else(|_| Err("Reading the text failed.".into()))
    })
}

fn recognize(rt: &Runtime, image: &Bitmap) -> Result<String, String> {
    let engines = rt.statics("Windows.Media.Ocr.OcrEngine", &ENGINE_STATICS)?;
    let mut most = 0u32;
    unsafe { check(engines.call(ENGINE_MAX_SIZE, (&mut most as *mut u32,)))? };
    let engine = Com::made(|p| unsafe { engines.call(ENGINE_FROM_PROFILE, (p,)) })
        .map_err(|_| "Windows has no text recognition for your languages. Add one under Language in its Settings.")?;
    let most = most as i32;
    // The recognizer is made for photographed pages. In a test with text from 11 to 28
    // pixels high, it made half as many mistakes on screenshots enlarged three times.
    let fit = (most as f32 / image.w as f32).min(3.0);
    let mut out = String::new();
    for band in bands(image, (most as f32 / fit) as i32) {
        let part = image.crop(band);
        let size = |v: i32| ((v as f32 * fit) as i32).clamp(1, most);
        read_part(rt, &engine, &part.resampled(size(part.w), size(part.h)), &mut out)?;
    }
    Ok(out.trim_end().to_string())
}

/// Splits a long picture into parts the recognizer accepts, between lines of text.
fn bands(image: &Bitmap, most: i32) -> Vec<Rect> {
    let mut out = Vec::new();
    let mut y = 0;
    while image.h - y > most {
        let busy = |y: &i32| {
            let row = image.row(*y);
            row.windows(2).filter(|p| p[0] != p[1]).count()
        };
        let end = (y + most * 3 / 4..y + most).rev().min_by_key(busy).unwrap_or(y + most).max(y + 1);
        out.push(Rect::new(0, y, image.w, end - y));
        y = end;
    }
    out.push(Rect::new(0, y, image.w, image.h - y));
    out
}

fn read_part(rt: &Runtime, engine: &Com, image: &Bitmap, out: &mut String) -> Result<(), String> {
    let bytes: Vec<u8> = image.px.iter().flat_map(|p| (p | 0xFF00_0000).to_le_bytes()).collect();
    let buffers = rt.statics("Windows.Security.Cryptography.CryptographicBuffer", &BUFFER_STATICS)?;
    let bitmaps = rt.statics("Windows.Graphics.Imaging.SoftwareBitmap", &BITMAP_STATICS)?;
    unsafe {
        let buffer = Com::made(|p| buffers.call(BUFFER_FROM_BYTES, (bytes.len() as u32, bytes.as_ptr(), p)))?;
        let bitmap = Com::made(|p| bitmaps.call(BITMAP_FROM_BUFFER, (buffer.raw(), BGRA8, image.w, image.h, p)))?;
        let work = Com::made(|p| engine.call(ENGINE_RECOGNIZE, (bitmap.raw(), p)))?;
        let info = work.cast(&ASYNC_INFO)?;
        let start = Instant::now();
        loop {
            let mut status = 0i32;
            check(info.call(ASYNC_STATUS, (&mut status as *mut i32,)))?;
            match status {
                0 if start.elapsed() > Duration::from_secs(60) => return Err("Windows took too long.".into()),
                0 => std::thread::sleep(Duration::from_millis(5)),
                1 => break,
                _ => {
                    let mut hr = 0;
                    info.call(ASYNC_ERROR, (&mut hr as *mut HRESULT,));
                    check(hr)?;
                    return Err("Reading the text was cancelled.".into());
                }
            }
        }
        let result = Com::made(|p| work.call(ASYNC_RESULTS, (p,)))?;
        let lines = Com::made(|p| result.call(RESULT_LINES, (p,)))?;
        let mut n = 0u32;
        check(lines.call(LIST_SIZE, (&mut n as *mut u32,)))?;
        for i in 0..n {
            let line = Com::made(|p| lines.call(LIST_GET, (i, p)))?;
            out.push_str(&join_ideographs(&rt.text(&line, LINE_TEXT)?));
            out.push_str("\r\n");
        }
    }
    Ok(())
}

/// The recognizer puts a space between "words", and takes every Chinese or Japanese
/// character for one.
fn join_ideographs(s: &str) -> String {
    let wide = |c: char| matches!(c, '\u{3000}'..='\u{30FF}' | '\u{3400}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}' | '\u{FF00}'..='\u{FFEF}');
    let c: Vec<char> = s.chars().collect();
    (0..c.len())
        .filter(|&i| !(c[i] == ' ' && i > 0 && i + 1 < c.len() && wide(c[i - 1]) && wide(c[i + 1])))
        .map(|i| c[i])
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gfx::{Canvas, Color};
    use crate::text::{self, Face, Font};

    #[test]
    fn only_spaces_between_ideographs_go() {
        assert_eq!(join_ideographs("画 面 を 保 存 PNG file"), "画面を保存 PNG file");
        assert_eq!(join_ideographs("a b "), "a b ");
    }

    #[test]
    fn long_pictures_are_split_between_lines() {
        let mut b = Bitmap::new(50, 1000, 0xFFFF_FFFF);
        let mut cv = Canvas::new(&mut b);
        for i in 0..50 {
            cv.fill(Rect::new(5, i * 20, 9, 15), Color::BLACK);
        }
        let parts = bands(&b, 300);
        assert_eq!(parts.iter().map(|r| r.h).sum::<i32>(), 1000);
        for r in &parts[1..] {
            assert!(r.y % 20 >= 15, "cut through a line at {}", r.y);
        }
    }

    /// Needs a recognizer for English, which most computers have but servers may not.
    #[test]
    #[ignore = "depends on the languages installed in Windows"]
    fn reads_screen_text() {
        let lines = ["Take a screenshot of the window", "Saved 38 files", "Total 1,249.50 (20% off)"];
        for (back, front) in [(0xFFFFFF, 0x202020), (0x15161A, 0xE8E8EC)] {
            let mut b = Bitmap::new(420, 100, Color::rgb(back).0);
            let mut cv = Canvas::new(&mut b);
            for (i, s) in lines.iter().enumerate() {
                let f = Font::new(Face::Regular, 14.0);
                text::draw(&mut cv, f, s, 12, 10 + i as i32 * 28, Color::rgb(front));
            }
            assert_eq!(read(&b).unwrap().lines().collect::<Vec<_>>(), lines);
        }
        let big = Bitmap::new(2560, 1440, 0xFF20_2020);
        let t = Instant::now();
        assert_eq!(read(&big).unwrap(), "");
        eprintln!("a full screen took {:?}", t.elapsed());
        assert_eq!(read(&Bitmap::new(300, 100, 0xFFFF_FFFF)).unwrap(), "");
    }
}
