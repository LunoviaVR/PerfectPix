//! MP4 video through Media Foundation, the H.264 encoder that comes with Windows. It uses
//! the graphics card's encoder when there is one.

use std::ffi::c_void;
use std::path::Path;
use std::time::Duration;

use crate::com::{Com, check, import};
use crate::gfx::bitmap::par_chunks;
use crate::win32::*;

/// H.264 as Windows encodes it ends here; larger recordings are scaled down.
pub const MAX_SIZE: (i32, i32) = (4096, 2304);

const MAJOR_TYPE: GUID = GUID(0x48EBA18E, 0xF8C9, 0x4687, [0xBF, 0x11, 0x0A, 0x74, 0xC9, 0xF9, 0x6A, 0x8F]);
const SUBTYPE: GUID = GUID(0xF7E34C9A, 0x42E8, 0x4714, [0xB7, 0x4B, 0xCB, 0x29, 0xD7, 0x2C, 0x35, 0xE5]);
const AVG_BITRATE: GUID = GUID(0x20332624, 0xFB0D, 0x4D9E, [0xBD, 0x0D, 0xCB, 0xF6, 0x78, 0x6C, 0x10, 0x2E]);
const INTERLACE_MODE: GUID = GUID(0xE2724BB8, 0xE676, 0x4806, [0xB4, 0xB2, 0xA8, 0xD6, 0xEF, 0xB4, 0x4C, 0xCD]);
const FRAME_SIZE: GUID = GUID(0x1652C33D, 0xD6B2, 0x4012, [0xB8, 0x34, 0x72, 0x03, 0x08, 0x49, 0xA3, 0x7D]);
const FRAME_RATE: GUID = GUID(0xC459A2E8, 0x3D2C, 0x4E44, [0xB1, 0x32, 0xFE, 0xE5, 0x15, 0x6C, 0x7B, 0xB0]);
const PIXEL_ASPECT: GUID = GUID(0xC6376A1E, 0x8D0A, 0x4027, [0xBE, 0x45, 0x6D, 0x9A, 0x0A, 0xD3, 0x9B, 0xB6]);
const STRIDE: GUID = GUID(0x644B4E48, 0x1E02, 0x4516, [0xB0, 0xEB, 0xC0, 0x1C, 0xA9, 0xD4, 0x9A, 0xC6]);
const PROFILE: GUID = GUID(0xAD76A80B, 0x2D5C, 0x4E0B, [0xB3, 0x75, 0x64, 0xE5, 0x20, 0x13, 0x70, 0x36]);
const NOMINAL_RANGE: GUID = GUID(0xC21B8EE5, 0xB956, 0x4071, [0x8D, 0xAF, 0x32, 0x5E, 0xDF, 0x5C, 0xAB, 0x11]);
const YUV_MATRIX: GUID = GUID(0x3E23D450, 0x2C75, 0x4D25, [0xA0, 0x0E, 0xB9, 0x16, 0x70, 0xD1, 0x23, 0x27]);
const PRIMARIES: GUID = GUID(0xDBFBE4D7, 0x0740, 0x4EE0, [0x81, 0x92, 0x85, 0x0A, 0xB0, 0xE2, 0x19, 0x35]);
const TRANSFER: GUID = GUID(0x5FB0FCE9, 0xBE5C, 0x4935, [0xA8, 0x11, 0xEC, 0x83, 0x8F, 0x8E, 0xED, 0x93]);
const HARDWARE: GUID = GUID(0xA634A91C, 0x822B, 0x41B9, [0xA4, 0x94, 0x4D, 0xE4, 0x64, 0x36, 0x12, 0xB0]);

/// Video format identifiers are a four-letter code followed by the same tail.
const fn video_format(code: &[u8; 4]) -> GUID {
    GUID(u32::from_le_bytes(*code), 0, 0x10, [0x80, 0, 0, 0xAA, 0, 0x38, 0x9B, 0x71])
}

const VIDEO: GUID = video_format(b"vids");
const H264: GUID = video_format(b"H264");
const NV12: GUID = video_format(b"NV12");

// Method numbers in IMFAttributes, IMFSample, IMFMediaBuffer and IMFSinkWriter.
const SET_UINT32: usize = 21;
const SET_UINT64: usize = 22;
const SET_GUID: usize = 24;
const SET_SAMPLE_TIME: usize = 36;
const SET_SAMPLE_DURATION: usize = 38;
const ADD_BUFFER: usize = 42;
const LOCK: usize = 3;
const UNLOCK: usize = 4;
const SET_LENGTH: usize = 6;
const ADD_STREAM: usize = 3;
const SET_INPUT_TYPE: usize = 4;
const BEGIN_WRITING: usize = 5;
const WRITE_SAMPLE: usize = 6;
const FINALIZE: usize = 11;

type Out = *mut *mut c_void;

/// Loaded on demand, because the N editions of Windows come without it.
struct Api {
    attributes: unsafe extern "system" fn(Out, u32) -> HRESULT,
    media_type: unsafe extern "system" fn(Out) -> HRESULT,
    sample: unsafe extern "system" fn(Out) -> HRESULT,
    buffer: unsafe extern "system" fn(u32, Out) -> HRESULT,
    writer: unsafe extern "system" fn(*const u16, *mut c_void, *mut c_void, Out) -> HRESULT,
    shutdown: unsafe extern "system" fn() -> HRESULT,
}

impl Api {
    fn load() -> Option<Api> {
        const VERSION: u32 = 0x0002_0070;
        const LITE: u32 = 1; // no sockets
        unsafe {
            let startup: unsafe extern "system" fn(u32, u32) -> HRESULT = import("mfplat.dll", c"MFStartup")?;
            let api = Api {
                attributes: import("mfplat.dll", c"MFCreateAttributes")?,
                media_type: import("mfplat.dll", c"MFCreateMediaType")?,
                sample: import("mfplat.dll", c"MFCreateSample")?,
                buffer: import("mfplat.dll", c"MFCreateMemoryBuffer")?,
                writer: import("mfreadwrite.dll", c"MFCreateSinkWriterFromURL")?,
                shutdown: import("mfplat.dll", c"MFShutdown")?,
            };
            (startup(VERSION, LITE) >= 0).then_some(api)
        }
    }
}

impl Drop for Api {
    fn drop(&mut self) {
        unsafe { (self.shutdown)() };
    }
}

pub struct Mp4 {
    // Dropped in this order: the writer has to go before Media Foundation does.
    writer: Com,
    api: Api,
    w: usize,
    h: usize,
    frame_time: i64,
}

fn describe(t: &Com, format: &GUID, (w, h): (i32, i32), fps: u32) -> Result<(), String> {
    let pair = |a: u32, b: u32| (a as u64) << 32 | b as u64;
    unsafe {
        check(t.call(SET_GUID, (&MAJOR_TYPE, &VIDEO)))?;
        check(t.call(SET_GUID, (&SUBTYPE, format)))?;
        check(t.call(SET_UINT64, (&FRAME_SIZE, pair(w as u32, h as u32))))?;
        check(t.call(SET_UINT64, (&FRAME_RATE, pair(fps, 1))))?;
        check(t.call(SET_UINT64, (&PIXEL_ASPECT, pair(1, 1))))?;
        // Progressive, and BT.709 with 16 to 235 as black to white, like most video.
        for (key, v) in [(&INTERLACE_MODE, 2u32), (&NOMINAL_RANGE, 2), (&YUV_MATRIX, 1), (&PRIMARIES, 2), (&TRANSFER, 5)] {
            check(t.call(SET_UINT32, (key, v)))?;
        }
    }
    Ok(())
}

impl Mp4 {
    /// Starts a file, replacing what is there. Width and height must be even.
    pub fn create(path: &Path, w: i32, h: i32, fps: u32) -> Result<Mp4, String> {
        let api = Api::load().ok_or("This Windows edition has no video encoder. Install the Media Feature Pack, or record GIF.")?;
        unsafe {
            let options = Com::made(|p| (api.attributes)(p, 1))?;
            check(options.call(SET_UINT32, (&HARDWARE, 1u32)))?;
            let name: Vec<u16> = crate::sys::wide_path(path);
            let writer = Com::made(|p| (api.writer)(name.as_ptr(), std::ptr::null_mut(), options.raw(), p))?;

            // About a tenth of a bit per pixel keeps text sharp.
            let rate = (w as u64 * h as u64 * fps as u64 / 9).clamp(1_500_000, 50_000_000) as u32;
            let target = Com::made(|p| (api.media_type)(p))?;
            describe(&target, &H264, (w, h), fps)?;
            check(target.call(SET_UINT32, (&AVG_BITRATE, rate)))?;
            check(target.call(SET_UINT32, (&PROFILE, 100u32)))?; // high
            let mut stream = 0u32;
            check(writer.call(ADD_STREAM, (target.raw(), &mut stream)))?;

            let source = Com::made(|p| (api.media_type)(p))?;
            describe(&source, &NV12, (w, h), fps)?;
            check(source.call(SET_UINT32, (&STRIDE, w as u32)))?;
            check(writer.call(SET_INPUT_TYPE, (0u32, source.raw(), std::ptr::null_mut::<c_void>())))?;
            check(writer.call(BEGIN_WRITING, ()))?;
            Ok(Mp4 { writer, api, w: w as usize, h: h as usize, frame_time: 10_000_000 / fps as i64 })
        }
    }

    /// Adds a frame shown from `at` after the start. Waits when the encoder is behind.
    pub fn frame(&mut self, px: &[u32], at: Duration) -> Result<(), String> {
        let (w, h) = (self.w, self.h);
        let bytes = w * h * 3 / 2;
        unsafe {
            let buffer = Com::made(|p| (self.api.buffer)(bytes as u32, p))?;
            let mut data: *mut u8 = std::ptr::null_mut();
            check(buffer.call(LOCK, (&mut data, std::ptr::null_mut::<u32>(), std::ptr::null_mut::<u32>())))?;
            to_nv12(px, w, std::slice::from_raw_parts_mut(data, bytes));
            check(buffer.call(UNLOCK, ()))?;
            check(buffer.call(SET_LENGTH, (bytes as u32,)))?;
            let sample = Com::made(|p| (self.api.sample)(p))?;
            check(sample.call(ADD_BUFFER, (buffer.raw(),)))?;
            check(sample.call(SET_SAMPLE_TIME, ((at.as_nanos() / 100) as i64,)))?;
            check(sample.call(SET_SAMPLE_DURATION, (self.frame_time,)))?;
            check(self.writer.call(WRITE_SAMPLE, (0u32, sample.raw())))
        }
    }

    /// Writes the index. Without it the file cannot be played.
    pub fn finish(self) -> Result<(), String> {
        check(unsafe { self.writer.call(FINALIZE, ()) })
    }
}

/// Converts to brightness for every pixel, then colour for every 2x2 block.
fn to_nv12(px: &[u32], w: usize, out: &mut [u8]) {
    let rgb = |p: u32| ((p >> 16 & 255) as i32, (p >> 8 & 255) as i32, (p & 255) as i32);
    let (luma, chroma) = out.split_at_mut(px.len());
    par_chunks(luma, w, |y, row| {
        for (o, &p) in row.iter_mut().zip(&px[y * w..]) {
            let (r, g, b) = rgb(p);
            *o = (((47 * r + 157 * g + 16 * b + 128) >> 8) + 16) as u8;
        }
    });
    par_chunks(chroma, w, |y, row| {
        let (a, b) = px[2 * y * w..][..2 * w].split_at(w);
        for ((o, a), b) in row.as_chunks_mut::<2>().0.iter_mut().zip(a.as_chunks::<2>().0).zip(b.as_chunks::<2>().0) {
            let (mut r, mut g, mut bl) = (2, 2, 2);
            for &p in a.iter().chain(b) {
                let c = rgb(p);
                (r, g, bl) = (r + c.0, g + c.1, bl + c.2);
            }
            let (r, g, bl) = (r >> 2, g >> 2, bl >> 2);
            o[0] = (((-26 * r - 86 * g + 112 * bl + 128) >> 8) + 128) as u8;
            o[1] = (((112 * r - 102 * g - 10 * bl + 128) >> 8) + 128) as u8;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_land_on_the_video_scale() {
        let convert = |p: u32| {
            let mut out = [0; 6];
            to_nv12(&[p; 4], 2, &mut out);
            (out[0], out[4], out[5])
        };
        assert_eq!(convert(0xFF00_0000), (16, 128, 128));
        assert_eq!(convert(0xFFFF_FFFF), (235, 128, 128));
        // Values for pure red, green and blue in BT.709, give or take rounding.
        for (p, want) in [(0xFF_0000, (63, 102, 240)), (0x00_FF00, (173, 42, 26)), (0x00_00FF, (32, 240, 118))] {
            let got = convert(p);
            let near = |a: u8, b: i32| (a as i32 - b).abs() <= 1;
            assert!(near(got.0, want.0) && near(got.1, want.1) && near(got.2, want.2), "{p:06X} {got:?}");
        }
    }
}
