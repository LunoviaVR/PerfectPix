//! Reading what a monitor shows straight from the graphics card.
//!
//! The ordinary way of copying the screen cuts off everything brighter than white on a
//! monitor in HDR mode, and sees nothing of programs that take over the whole screen.

use std::ffi::c_void;
use std::time::{Duration, Instant};

use crate::com::{Com, check, import};
use crate::gfx::Rect;
use crate::gfx::bitmap::par_chunks;
use crate::win32::*;

const FACTORY1: GUID = GUID(0x770A_AE78, 0xF26F, 0x4DBA, [0xA8, 0x29, 0x25, 0x3C, 0x83, 0xD1, 0xB3, 0x87]);
const OUTPUT5: GUID = GUID(0x80A0_7424, 0xAB52, 0x42EB, [0x83, 0x3C, 0x0C, 0x42, 0xFD, 0x28, 0x2D, 0x98]);
const OUTPUT6: GUID = GUID(0x0683_46E8, 0xAAEC, 0x4B84, [0xAD, 0xD7, 0x13, 0x7F, 0x51, 0x3F, 0x77, 0xA1]);
const TEXTURE2D: GUID = GUID(0x6F15_AAF2, 0xD208, 0x4E89, [0x9A, 0xB4, 0x48, 0x95, 0x35, 0xD3, 0x4F, 0x9C]);

// Method numbers in IDXGIFactory1, IDXGIAdapter1, IDXGIOutput5, IDXGIOutput6 and
// IDXGIOutputDuplication.
const ENUM_ADAPTERS1: usize = 12;
const ENUM_OUTPUTS: usize = 7;
const DUPLICATE_OUTPUT1: usize = 26;
const GET_DESC1: usize = 27;
const ACQUIRE_NEXT_FRAME: usize = 8;
const RELEASE_FRAME: usize = 14;
// In ID3D11Device, ID3D11DeviceContext and ID3D11Texture2D.
const CREATE_TEXTURE2D: usize = 5;
const MAP: usize = 14;
const UNMAP: usize = 15;
const COPY_RESOURCE: usize = 47;
const TEXTURE_DESC: usize = 10;

const FORMAT_HALF: u32 = 10; // DXGI_FORMAT_R16G16B16A16_FLOAT
const FORMAT_BGRA: u32 = 87; // DXGI_FORMAT_B8G8R8A8_UNORM
const WAIT_TIMEOUT: HRESULT = 0x887A_0027_u32 as HRESULT;

#[repr(C)]
#[derive(Default)]
struct OutputDesc {
    name: [u16; 32],
    rect: RECT,
    attached: BOOL,
    rotation: u32,
    monitor: HMONITOR,
    bits: u32,
    color_space: u32,
    primaries: [f32; 8],
    luminance: [f32; 3],
}

#[repr(C)]
#[derive(Default)]
struct TextureDesc {
    width: u32,
    height: u32,
    mips: u32,
    layers: u32,
    format: u32,
    samples: [u32; 2],
    usage: u32,
    bind: u32,
    cpu_access: u32,
    misc: u32,
}

#[repr(C)]
struct Mapped {
    data: *const c_void,
    pitch: u32,
    depth_pitch: u32,
}

#[repr(C)]
#[derive(Default)]
struct FrameInfo {
    last_present: i64,
    last_mouse: i64,
    frames: u32,
    coalesced: BOOL,
    masked: BOOL,
    pointer: [i32; 3],
    metadata: u32,
    shape: u32,
}

/// The name of each monitor in HDR mode, and how bright it shows ordinary white, where 1
/// stands for 80 nits.
fn hdr_monitors() -> Vec<([u16; 32], f32)> {
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Path {
        source_adapter: [u32; 2],
        source: u32,
        _a: [u32; 2],
        target_adapter: [u32; 2],
        target: u32,
        _b: [u32; 10],
    }
    #[repr(C)]
    struct Query<T> {
        kind: u32,
        size: u32,
        adapter: [u32; 2],
        id: u32,
        answer: T,
    }
    fn ask<T: Default>(kind: u32, adapter: [u32; 2], id: u32) -> Option<T> {
        let mut q = Query { kind, size: size_of::<Query<T>>() as u32, adapter, id, answer: T::default() };
        (unsafe { DisplayConfigGetDeviceInfo((&raw mut q).cast()) } == 0).then_some(q.answer)
    }
    const { assert!(size_of::<Path>() == 72) };
    const ONLY_ACTIVE: u32 = 2;
    let (mut n, mut m) = (0u32, 0u32);
    let mut paths: Vec<Path> = Vec::new();
    unsafe {
        if GetDisplayConfigBufferSizes(ONLY_ACTIVE, &mut n, &mut m) != 0 {
            return Vec::new();
        }
        paths.resize(n as usize, Path::default());
        let mut modes = vec![[0u64; 8]; m as usize];
        let none = std::ptr::null_mut();
        if QueryDisplayConfig(ONLY_ACTIVE, &mut n, paths.as_mut_ptr().cast(), &mut m, modes.as_mut_ptr().cast(), none) != 0 {
            return Vec::new();
        }
        paths.truncate(n as usize);
    }
    let one = |p: &Path| {
        // Newer versions of Windows name the mode. Before that there were two bits: more than
        // ordinary colour is on, but only to manage ordinary colour.
        let hdr = match ask::<[u32; 4]>(15, p.target_adapter, p.target) {
            Some(color) => color[3] == 2,
            None => ask::<[u32; 3]>(9, p.target_adapter, p.target)?[0] & 6 == 2,
        };
        if !hdr {
            return None;
        }
        let name: [u16; 32] = ask(1, p.source_adapter, p.source)?;
        let white: [u32; 1] = ask(11, p.target_adapter, p.target).unwrap_or([1000]);
        Some((name, white[0].max(1000) as f32 / 1000.0))
    };
    paths.iter().filter_map(one).collect()
}

/// One monitor, read from the graphics card.
pub struct Screen {
    rect: Rect,
    rotation: u32,
    /// How bright ordinary white is.
    white: f32,
    /// Only when the picture comes as brightness instead of ordinary pixels.
    tone: Option<Tone>,
    context: Com,
    device: Com,
    feed: Com,
    /// The latest picture, where the processor can read it.
    copy: Option<Com>,
}

/// Opens the monitors in `area` that need it: those in HDR mode, and `unseen`, one that
/// came out black. Whatever fails is left out, so the ordinary copy stays.
pub fn screens(area: Rect, unseen: Option<Rect>) -> Vec<Screen> {
    let hdr = hdr_monitors();
    if hdr.is_empty() && unseen.is_none() {
        return Vec::new();
    }
    let choose = |d: &OutputDesc, rect: Rect| {
        if !rect.intersects(&area) {
            return None;
        }
        let own = hdr.iter().find(|(name, _)| *name == d.name).map(|m| m.1);
        own.or((unseen == Some(rect)).then_some(1.0))
    };
    open(choose).unwrap_or_default()
}

/// Opens every monitor for which `choose` gives a white level.
fn open(choose: impl Fn(&OutputDesc, Rect) -> Option<f32>) -> Result<Vec<Screen>, String> {
    type CreateFactory = unsafe extern "system" fn(*const GUID, *mut *mut c_void) -> HRESULT;
    let create: CreateFactory = unsafe { import("dxgi.dll", c"CreateDXGIFactory1") }.ok_or("No DXGI.")?;
    let factory = Com::made(|p| unsafe { create(&FACTORY1, p) })?;
    let mut out = Vec::new();
    for a in 0.. {
        let Ok(adapter) = Com::made(|p| unsafe { factory.call(ENUM_ADAPTERS1, (a as u32, p)) }) else { break };
        for o in 0.. {
            let Ok(output) = Com::made(|p| unsafe { adapter.call(ENUM_OUTPUTS, (o as u32, p)) }) else { break };
            let mut d = OutputDesc::default();
            let Ok(six) = output.cast(&OUTPUT6) else { continue };
            if check(unsafe { six.call(GET_DESC1, (&raw mut d,)) }).is_err() || d.attached == 0 {
                continue;
            }
            let rect = Rect::new(d.rect.left, d.rect.top, d.rect.right - d.rect.left, d.rect.bottom - d.rect.top);
            if let Some(white) = choose(&d, rect) {
                out.extend(Screen::open(&adapter, &output, rect, d.rotation, white));
            }
        }
    }
    Ok(out)
}

impl Screen {
    fn open(adapter: &Com, output: &Com, rect: Rect, rotation: u32, white: f32) -> Result<Screen, String> {
        type CreateDevice = unsafe extern "system" fn(
            *mut c_void, u32, isize, u32, *const u32, u32, u32, *mut *mut c_void, *mut u32, *mut *mut c_void,
        ) -> HRESULT;
        const SDK_VERSION: u32 = 7;
        let create: CreateDevice = unsafe { import("d3d11.dll", c"D3D11CreateDevice") }.ok_or("No Direct3D.")?;
        let mut context = std::ptr::null_mut();
        let (none, any) = (std::ptr::null(), std::ptr::null_mut());
        let device = Com::made(|p| unsafe { create(adapter.raw(), 0, 0, 0, none, 0, SDK_VERSION, p, any, &mut context) })?;
        let context = Com::own(context).ok_or("No Direct3D.")?;
        // Windows hands out the one it already has, so nothing gets converted on the way.
        let formats = [FORMAT_HALF, FORMAT_BGRA];
        let five = output.cast(&OUTPUT5)?;
        let feed = Com::made(|p| unsafe { five.call(DUPLICATE_OUTPUT1, (device.raw(), 0u32, 2u32, formats.as_ptr(), p)) })?;
        let mut s = Screen { rect, rotation, white, tone: None, context, device, feed, copy: None };
        let end = Instant::now() + Duration::from_millis(400);
        while s.copy.is_none() {
            s.refresh(50)?;
            if Instant::now() > end {
                return Err("The monitor shows nothing new.".into());
            }
        }
        Ok(s)
    }

    /// Takes over the latest picture if there is a new one.
    fn refresh(&mut self, wait: u32) -> Result<(), String> {
        let mut info = FrameInfo::default();
        let mut frame = std::ptr::null_mut();
        let hr = unsafe { self.feed.call(ACQUIRE_NEXT_FRAME, (wait, &raw mut info, &raw mut frame)) };
        if hr == WAIT_TIMEOUT {
            return Ok(());
        }
        check(hr)?;
        let frame = Com::own(frame);
        // Without a time only the pointer moved, and the picture may be empty.
        let done = match &frame {
            Some(f) if info.last_present != 0 => self.keep(f),
            _ => Ok(()),
        };
        drop(frame);
        unsafe { self.feed.call(RELEASE_FRAME, ()) };
        done
    }

    fn keep(&mut self, frame: &Com) -> Result<(), String> {
        let texture = frame.cast(&TEXTURE2D)?;
        if self.copy.is_none() {
            const STAGING: u32 = 3;
            const CPU_READ: u32 = 0x20000;
            let mut d = TextureDesc::default();
            unsafe { texture.call(TEXTURE_DESC, (&raw mut d,)) };
            let turned = matches!(self.rotation, 2 | 4);
            let size = if turned { (self.rect.h, self.rect.w) } else { (self.rect.w, self.rect.h) };
            if (d.width as i32, d.height as i32) != size || !matches!(d.format, FORMAT_HALF | FORMAT_BGRA) {
                return Err("The monitor changed.".into());
            }
            self.tone = (d.format == FORMAT_HALF).then(|| Tone::new(self.white));
            d = TextureDesc { mips: 1, layers: 1, usage: STAGING, bind: 0, cpu_access: CPU_READ, misc: 0, ..d };
            let data: *const c_void = std::ptr::null();
            self.copy = Some(Com::made(|p| unsafe { self.device.call(CREATE_TEXTURE2D, (&raw const d, data, p)) })?);
        }
        if let Some(copy) = &self.copy {
            unsafe { self.context.call(COPY_RESOURCE, (copy.raw(), texture.raw())) };
        }
        Ok(())
    }

    /// Writes this monitor's part of `area` into `out`, which holds all of `area`.
    pub fn draw(&mut self, out: &mut [u32], area: Rect) -> Result<(), String> {
        const READ: u32 = 1;
        self.refresh(0)?;
        let Some(copy) = &self.copy else { return Ok(()) };
        let part = self.rect.intersect(&area);
        if part.is_empty() {
            return Ok(());
        }
        let mut m = Mapped { data: std::ptr::null(), pitch: 0, depth_pitch: 0 };
        check(unsafe { self.context.call(MAP, (copy.raw(), 0u32, READ, 0u32, &raw mut m)) })?;
        let (r, rotation) = (self.rect, self.rotation);
        let rows = if matches!(rotation, 2 | 4) { r.w } else { r.h } as usize;
        let first = ((part.y - area.y) * area.w) as usize;
        let out = &mut out[first..][..(part.h * area.w) as usize];
        // Calls `f` with each pixel to write and where to read it.
        let each = |out: &mut [u32], per_row: usize, f: &(dyn Fn(&mut u32, usize) + Sync)| {
            par_chunks(out, area.w as usize, |y, row| {
                let y = part.y - r.y + y as i32;
                for (x, p) in row[(part.x - area.x) as usize..][..part.w as usize].iter_mut().enumerate() {
                    let (sx, sy) = unturned(rotation, (r.w, r.h), part.x - r.x + x as i32, y);
                    f(p, sy as usize * per_row + sx as usize);
                }
            });
        };
        if let Some(tone) = &mut self.tone {
            let per_row = m.pitch as usize / 8;
            let px = unsafe { std::slice::from_raw_parts(m.data.cast::<u64>(), per_row * rows) };
            tone.adapt(px, per_row, if matches!(rotation, 2 | 4) { r.h } else { r.w } as usize);
            let tone = &*tone;
            each(out, per_row, &|p, i| *p = tone.map(px[i]));
        } else {
            let per_row = m.pitch as usize / 4;
            let px = unsafe { std::slice::from_raw_parts(m.data.cast::<u32>(), per_row * rows) };
            each(out, per_row, &|p, i| *p = px[i]);
        }
        unsafe { self.context.call(UNMAP, (copy.raw(), 0u32)) };
        Ok(())
    }
}

/// Where the pixel at `x`, `y` of a monitor of size `w` x `h` is in its unturned picture.
fn unturned(rotation: u32, (w, h): (i32, i32), x: i32, y: i32) -> (i32, i32) {
    match rotation {
        2 => (y, w - 1 - x),
        3 => (w - 1 - x, h - 1 - y),
        4 => (h - 1 - y, x),
        _ => (x, y),
    }
}

/// Up to here colours stay exactly as they are; what is brighter shares the rest.
const KNEE: f32 = 0.7;

/// Turns HDR pixels into ordinary ones. White stays white as long as nothing is brighter.
struct Tone {
    /// For every 16-bit float: its brightness, where 1 is ordinary white.
    linear: Vec<f32>,
    /// And the ordinary value that shows the same, when nothing has to make room.
    plain: Vec<u8>,
    /// From brightness, in 65535ths, to ordinary values.
    encode: Vec<u8>,
    /// The brightest there is to show, at least 1.
    peak: f32,
    settled: bool,
}

fn half_to_f32(h: u16) -> f32 {
    let (e, m) = (h >> 10 & 31, (h & 1023) as f32);
    let v = match e {
        0 => m * 2f32.powi(-24),
        31 => 65504.0,
        _ => (1.0 + m / 1024.0) * 2f32.powi(e as i32 - 15),
    };
    if h >> 15 == 1 { -v } else { v }
}

fn encode(v: f32) -> u8 {
    let v = v.clamp(0.0, 1.0);
    let s = if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
    (s * 255.0 + 0.5) as u8
}

/// Bends everything above the knee so that `peak` ends at 1.
fn bend(v: f32, peak: f32) -> f32 {
    if v <= KNEE {
        return v;
    }
    let t = (v - KNEE) / (1.0 - KNEE);
    let most = (peak - KNEE) / (1.0 - KNEE);
    (KNEE + (1.0 - KNEE) * t * (1.0 + t / (most * most)) / (1.0 + t)).min(1.0)
}

impl Tone {
    fn new(white: f32) -> Tone {
        let linear: Vec<f32> = (0..=u16::MAX).map(|h| (half_to_f32(h) / white).max(0.0)).collect();
        let plain = linear.iter().map(|&v| encode(v)).collect();
        let encode = (0..=u16::MAX).map(|v| encode(v as f32 / 65535.0)).collect();
        Tone { linear, plain, encode, peak: 1.0, settled: false }
    }

    /// Finds the brightest part, leaving out specks. Later pictures of a recording can only
    /// raise it, and do so gradually, because a change is seen as flicker.
    fn adapt(&mut self, px: &[u64], per_row: usize, w: usize) {
        // Positive floats sort like whole numbers, so their upper bits make a histogram.
        let mut count = [0u32; 512];
        let mut n = 0;
        for row in px.chunks(per_row).step_by(3) {
            for p in &row[..w.min(row.len())] {
                let brightest = (*p as i16).max((p >> 16) as i16).max((p >> 32) as i16);
                count[(brightest.max(0) >> 6) as usize] += 1;
            }
            n += w as u32;
        }
        let mut specks = n / 5000;
        let top = (0..512).rev().find(|&i| {
            let enough = count[i] > specks;
            specks = specks.saturating_sub(count[i]);
            enough
        });
        let found = self.linear[top.map_or(0, |i| (i << 6 | 63).min(0x7BFF))];
        // One step of the histogram is 6% at most: too little to call it brighter than white.
        let found = if found < 1.07 { 1.0 } else { found };
        if !self.settled {
            self.peak = found;
        } else if found > self.peak {
            self.peak += (found - self.peak) * 0.15;
        }
        self.settled = true;
    }

    fn map(&self, p: u64) -> u32 {
        let at = [p as u16, (p >> 16) as u16, (p >> 32) as u16];
        let v = at.map(|h| self.linear[h as usize]);
        let most = v[0].max(v[1]).max(v[2]);
        let c = if self.peak <= 1.0 || most <= KNEE {
            at.map(|h| self.plain[h as usize] as u32)
        } else {
            // All three by the same factor, so the colour stays the same.
            let k = bend(most, self.peak) / most * 65535.0;
            v.map(|v| self.encode[((v * k + 0.5) as usize).min(65535)] as u32)
        };
        0xFF00_0000 | c[0] << 16 | c[1] << 8 | c[2]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn half(v: f32) -> u16 {
        // The nearest one, found the slow way.
        let mut best = (f32::MAX, 0);
        for h in 0..0x7C00u16 {
            let d = (half_to_f32(h) - v).abs();
            if d < best.0 {
                best = (d, h);
            }
        }
        best.1
    }

    fn pixel(c: [f32; 3]) -> u64 {
        half(c[0]) as u64 | (half(c[1]) as u64) << 16 | (half(c[2]) as u64) << 32
    }

    fn decode(v: u8) -> f32 {
        let s = v as f32 / 255.0;
        if s <= 0.04045 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
    }

    #[test]
    fn floats_are_read() {
        for (h, v) in [(0x3C00, 1.0), (0x4000, 2.0), (0xC000, -2.0), (0x3800, 0.5), (0x0001, 5.960_464_5e-8), (0x7BFF, 65504.0)] {
            assert_eq!(half_to_f32(h), v);
        }
    }

    #[test]
    fn ordinary_colours_come_back_exactly() {
        for white in [1.0, 2.5, 6.0] {
            let mut t = Tone::new(white);
            let px: Vec<u64> = (0..=255).map(|v| pixel([decode(v) * white, decode(255 - v) * white, white])).collect();
            t.adapt(&px, 256, 256);
            assert_eq!(t.peak, 1.0, "white {white}");
            for (v, p) in px.iter().enumerate() {
                assert_eq!(t.map(*p), 0xFF00_00FF | (v as u32) << 16 | (255 - v as u32) << 8, "white {white}");
            }
        }
    }

    #[test]
    fn highlights_make_room_without_changing_dark_colours() {
        let mut t = Tone::new(2.5);
        // A tenth of the picture is six times as bright as white.
        let px: Vec<u64> = (0..1000).map(|i| if i % 10 == 0 { pixel([15.0, 7.5, 1.5]) } else { pixel([0.5; 3]) }).collect();
        t.adapt(&px, 1000, 1000);
        assert!((5.9..6.5).contains(&t.peak), "{}", t.peak);
        let grey = t.map(px[1]) & 255;
        assert_eq!(grey, encode(0.2) as u32);
        let steps: Vec<u32> = [0.7, 1.0, 2.0, 4.0, 6.0].iter().map(|v| t.map(pixel([v * 2.5; 3])) & 255).collect();
        assert!(steps.windows(2).all(|s| s[0] < s[1]), "{steps:?}");
        assert!(steps[1] > 230 && steps[4] >= 254, "{steps:?}");
        // Green stays half as strong as red.
        let c = t.map(px[0]);
        let (r, g) = (decode((c >> 16) as u8), decode((c >> 8) as u8));
        assert!((g / r - 0.5).abs() < 0.02, "{c:08X}");
        // Darker pictures later on do not change what white looks like.
        let peak = t.peak;
        t.adapt(&px[1..10], 9, 9);
        assert_eq!(t.peak, peak);
    }

    #[test]
    fn turned_monitors_are_turned_back() {
        // A picture of 3 x 2 on a monitor that stands on its side is 2 x 3 on the desktop.
        for rotation in [2, 4] {
            let mut seen: Vec<_> = (0..6).map(|i| unturned(rotation, (2, 3), i % 2, i / 2)).collect();
            seen.sort();
            assert_eq!(seen, [(0, 0), (0, 1), (1, 0), (1, 1), (2, 0), (2, 1)]);
        }
        // Turned a quarter clockwise, the picture's top left corner is at the top right.
        assert_eq!(unturned(2, (2, 3), 1, 0), (0, 0));
        assert_eq!(unturned(3, (3, 2), 2, 1), (0, 0));
        assert_eq!(unturned(4, (2, 3), 0, 2), (0, 0));
    }

    /// Reads every monitor both ways and compares, without showing or keeping anything.
    #[test]
    #[ignore = "reads the real screen"]
    fn both_ways_agree() {
        unsafe { SetProcessDpiAwarenessContext(PER_MONITOR_AWARE_V2) };
        let everything = crate::capture::virtual_screen();
        let monitors = crate::capture::monitors();
        println!("white on monitors in HDR mode: {:?}", hdr_monitors().iter().map(|m| m.1).collect::<Vec<_>>());
        let t = Instant::now();
        assert_eq!(screens(everything, None).len(), hdr_monitors().len());
        println!("looked for them in {:?}", t.elapsed());
        assert!(!screens(everything, Some(monitors[0].rect)).is_empty());
        let t = Instant::now();
        let all = open(|d, r| {
            println!("  {r:?}: colour space {}, {} bits, {:?} nits", d.color_space, d.bits, d.luminance);
            Some(1.0)
        }).unwrap();
        println!("{} monitors opened in {:?}", all.len(), t.elapsed());
        assert_eq!(all.len(), monitors.len());
        for mut s in all {
            let r = s.rect;
            let plain = crate::capture::grab(r, false).unwrap();
            let mut px = vec![0u32; (r.w * r.h) as usize];
            let t = Instant::now();
            s.draw(&mut px, r).unwrap();
            let took = t.elapsed();
            let off = |a: u32, b: u32| (0..3).map(|k| (a >> (8 * k) & 255).abs_diff(b >> (8 * k) & 255)).max().unwrap();
            let far = plain.px.iter().zip(&px).filter(|(a, b)| off(**a, **b) > 1).count();
            let exact = plain.px.iter().zip(&px).filter(|(a, b)| off(**a, **b) == 0).count();
            let n = px.len() as f64 / 100.0;
            let mean = |v: &[u32]| [16, 8, 0].map(|k| v.iter().map(|p| (p >> k & 255) as u64).sum::<u64>() / v.len() as u64);
            let (a, b) = (mean(&plain.px), mean(&px));
            assert!((0..3).all(|i| a[i].abs_diff(b[i]) < 6), "{a:?} and {b:?}");
            println!(
                "  {r:?} rotation {} peak {:?}: {took:?}, {:.2}% the same, {:.2}% more than 1 off",
                s.rotation, s.tone.as_ref().map(|t| t.peak), exact as f64 / n, far as f64 / n
            );
        }
    }
}
