//! Recording part of the screen to a video or an animated image.

use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{RecvTimeoutError, channel, sync_channel};
use std::time::{Duration, Instant};

use super::job::{self, Job, Kind};
use super::{Command, post, settings, with};
use crate::capture::{Grabber, Source, virtual_screen};
use crate::codec::gif::Gif;
use crate::gfx::{Bitmap, Rect};
use crate::history::{THUMB_H, THUMB_W};
use crate::mp4::{self, Mp4};
use crate::naming;
use crate::settings::Video;
use crate::sys;
use crate::win32::*;

/// How a recording ended.
#[derive(Clone)]
pub struct Recorded {
    /// `None` when the person threw it away.
    pub saved: Option<Result<PathBuf, String>>,
    pub thumb: Bitmap,
    pub size: (i32, i32),
    pub time: sys::Time,
}

/// Encoders refuse very small pictures.
const LEAST: i32 = 128;
/// A recording ends when the screen could not be seen for this long.
const UNSEEN: Duration = Duration::from_secs(20);

/// The nearest area that can be recorded: large enough, on the screen, with even sides.
fn usable(area: Rect, screen: Rect) -> Rect {
    let side = |at: i32, len: i32, from: i32, to: i32| {
        let len = len.max(LEAST).min(to - from).max(0) & !1;
        (at.clamp(from, (to - len).max(from)), len)
    };
    let (x, w) = side(area.x, area.w, screen.x, screen.right());
    let (y, h) = side(area.y, area.h, screen.y, screen.bottom());
    Rect::new(x, y, w, h)
}

pub fn start(area: Rect, source: &Source) {
    let area = usable(area, virtual_screen());
    let time = sys::now();
    let counter = with(|a| a.settings.count());
    post(Command::SettingsChanged);
    let s = settings();
    let c = naming::Context { time, size: (area.w, area.h), source, counter };
    let path = naming::target(&s, &c).with_extension(s.record_format.extension());
    let (format, fps, cursor) = (s.record_format, s.record_fps, s.record_cursor);
    let stopped = Recorded {
        saved: Some(Err("It stopped unexpectedly.".into())), thumb: Bitmap::default(), size: (area.w, area.h), time,
    };
    job::start(Kind::Recording, area, Command::Recorded(Box::new(stopped)), move |job| {
        // The selection overlay needs a moment to leave the screen.
        std::thread::sleep(Duration::from_millis(120));
        let mut thumb = Bitmap::default();
        let mut size = (area.w, area.h);
        // Creating the file is what reserves its name.
        let saved = naming::write_new(&path, &[]).map_err(|e| e.to_string()).and_then(|path| {
            let done = record(job, area, format, fps, cursor, &path, &mut thumb, &mut size);
            if job.discarded() || done.is_err() {
                let _ = std::fs::remove_file(&path); // our own unfinished file
            }
            done.map(|()| path)
        });
        let saved = (!job.discarded()).then_some(saved);
        Command::Recorded(Box::new(Recorded { saved, thumb, size, time }))
    });
}

enum Encoder {
    Mp4(Mp4),
    Gif(Gif<BufWriter<File>>),
}

impl Encoder {
    fn frame(&mut self, px: &[u32], at: Duration) -> Result<(), String> {
        match self {
            Encoder::Mp4(e) => e.frame(px, at),
            Encoder::Gif(e) => e.frame(px, at.as_millis() as u64 / 10).map_err(|e| e.to_string()),
        }
    }

    fn finish(self, at: Duration) -> Result<(), String> {
        match self {
            Encoder::Mp4(e) => e.finish(),
            Encoder::Gif(e) => e.finish(at.as_millis() as u64 / 10).map(drop).map_err(|e| e.to_string()),
        }
    }
}

/// The size to store: the captured one, or the largest that fits the format.
fn stored_size(format: Video, w: i32, h: i32) -> (i32, i32) {
    let (mw, mh) = mp4::MAX_SIZE;
    if format == Video::Gif || (w <= mw && h <= mh) {
        return (w, h);
    }
    let s = (mw as f64 / w as f64).min(mh as f64 / h as f64);
    ((w as f64 * s) as i32 & !1, (h as f64 * s) as i32 & !1)
}

/// Captures on this thread and encodes on another, so a slow moment in one does not hold
/// up the other. Frames are skipped, never queued up, when encoding cannot follow.
#[allow(clippy::too_many_arguments)]
fn record(
    job: &Job,
    area: Rect,
    format: Video,
    fps: u32,
    cursor: bool,
    path: &Path,
    thumb: &mut Bitmap,
    size: &mut (i32, i32),
) -> Result<(), String> {
    // Hundredths of a second are the finest step GIF has, and viewers dislike less than 3.
    let fps = if format == Video::Gif { fps.min(30) } else { fps };
    *size = stored_size(format, area.w, area.h);
    let size = *size;
    let n = area.w as usize * area.h as usize;
    let (full, incoming) = sync_channel::<(Vec<u32>, Duration)>(3);
    let (recycle, free) = channel::<Vec<u32>>();
    std::thread::scope(|scope| {
        let encoding = std::thread::Builder::new().spawn_scoped(scope, move || -> Result<Bitmap, String> {
            unsafe { CoInitializeEx(std::ptr::null(), 0) };
            let mut encoder = match format {
                Video::Mp4 => Encoder::Mp4(Mp4::create(path, size.0, size.1, fps)?),
                Video::Gif => {
                    let file = File::create(path).map_err(|e| e.to_string())?;
                    let made = Gif::new(BufWriter::with_capacity(1 << 18, file), size.0, size.1);
                    Encoder::Gif(made.map_err(|e| e.to_string())?)
                }
            };
            // Capturing starts with these, so not before the encoder is ready.
            for _ in 0..3 {
                let _ = recycle.send(vec![0; n]);
            }
            let mut thumb = None;
            let mut last = Duration::ZERO;
            for (px, at) in incoming {
                let b = Bitmap { w: area.w, h: area.h, px };
                if size == (area.w, area.h) {
                    encoder.frame(&b.px, at)?;
                } else {
                    encoder.frame(&b.resized(size.0, size.1).px, at)?;
                }
                thumb.get_or_insert_with(|| b.thumbnail(THUMB_W, THUMB_H));
                last = at;
                let _ = recycle.send(b.px);
            }
            encoder.finish(last + Duration::from_secs(1) / fps)?;
            thumb.ok_or_else(|| "The screen could not be captured.".into())
        });
        let encoding = encoding.map_err(|e| e.to_string())?;

        // Keeps the screen from turning off meanwhile. Ends with this thread.
        unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_DISPLAY_REQUIRED) };
        let mut grabber = Grabber::new(area);
        let mut seen_last = Instant::now();
        let mut spare = None;
        let step = Duration::from_secs(1) / fps;
        let mut start = None;
        let mut due = Instant::now();
        while !job.stopped() {
            let mut px = match spare.take().map_or_else(|| free.recv_timeout(Duration::from_millis(100)), Ok) {
                Ok(px) => px,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => break, // the encoder gave up
            };
            let at = start.get_or_insert_with(Instant::now).elapsed();
            let Some(seen) = grabber.as_mut().and_then(|g| g.grab(cursor)) else {
                // Windows hides the screen while it asks for a password or permission.
                if seen_last.elapsed() > UNSEEN {
                    break;
                }
                spare = Some(px);
                std::thread::sleep(Duration::from_millis(100));
                grabber = Grabber::new(area);
                continue;
            };
            seen_last = Instant::now();
            px.copy_from_slice(seen);
            if full.send((px, at)).is_err() {
                break;
            }
            due += step;
            let now = Instant::now();
            if due > now {
                std::thread::sleep(due - now);
            } else {
                due = now;
            }
        }
        drop(full);
        *thumb = encoding.join().unwrap_or_else(|_| Err("The encoder stopped unexpectedly.".into()))?;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn areas_become_recordable() {
        let screen = Rect::new(-1920, 0, 6400, 1544);
        assert_eq!(usable(Rect::new(10, 20, 301, 201), screen), Rect::new(10, 20, 300, 200));
        assert_eq!(usable(Rect::new(4470, 1530, 9, 9), screen), Rect::new(4352, 1416, 128, 128));
        assert_eq!(usable(Rect::new(-5000, -5, 9000, 9000), screen), screen);
        assert_eq!(stored_size(Video::Mp4, 2560, 1440), (2560, 1440));
        let (w, h) = stored_size(Video::Mp4, 6400, 1544);
        assert!((4094..=4096).contains(&w) && h % 2 == 0 && (w as f64 / h as f64 - 6400.0 / 1544.0).abs() < 0.01);
    }
}
