//! Changing to a new version while the app is in use. The new program starts out of sight,
//! draws the open windows as they are, appears in the same places, and only then does the old
//! one end. If anything goes wrong before that, the old one simply carries on.
//!
//! They talk through the standard streams of the new program:
//!
//! | New | Old |
//! | --- | --- |
//! | `ready` | the open windows, see `pack`, at a moment when nobody is typing |
//! | `drawn <window>` | gives that window the keyboard if it had it, then `go` |
//! | `shown` | what was asked for in the meantime, one word per line, and the end |
//!
//! Later versions have to understand what this one sends. Lines they do not know are skipped.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, Command as Process, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{Sender, channel};
use std::thread::{Builder, JoinHandle};
use std::time::{Duration, Instant};

use super::main_view::{MainView, Page};
use super::{Command, Unfinished, Update, controller, current_theme, job, pin, post, settings, with};
use crate::capture;
use crate::gfx::{Bitmap, Rect};
use crate::sys;
use crate::ui::{self, Host, theme, word};
use crate::update::Version;
use crate::win32::*;
use crate::window::{self, Kept};

const FIRST_LINE: &str = "PerfectPix 1";

type Packet = (Vec<u8>, Vec<Arc<Bitmap>>);

// ---- What is sent ----

/// The open windows as text: after the first line, `window <kind> <handle>` starts each of
/// them, and `<name> <value>` says more about it. The length of the text goes first, and the
/// pixels of the pictures named in it follow.
fn pack(all: Vec<(HWND, Kept)>, front: HWND) -> Packet {
    let mut text = format!("{FIRST_LINE}\n");
    let mut images = Vec::new();
    for (h, k) in all {
        let (r, shown) = place_of(h);
        let mut say = |name: &str, value: String| {
            let value: String = value.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
            text.push_str(&format!("{name} {value}\n"));
        };
        say("window", format!("{} {h}", k.kind));
        say("rect", format!("{} {} {} {}", r.x, r.y, r.w, r.h));
        say("shown", shown.into());
        if h == front {
            say("front", "yes".into());
        }
        for (name, value) in k.words {
            say(name, value);
        }
        if let Some(b) = k.image {
            say("image", format!("{} {}", b.w, b.h));
            images.push(b);
        }
    }
    let mut out = (text.len() as u32).to_le_bytes().to_vec();
    out.extend_from_slice(text.as_bytes());
    (out, images)
}

/// Where a window is when it is neither minimised nor maximised, and which of these it is.
fn place_of(h: HWND) -> (Rect, &'static str) {
    let mut r = RECT::default();
    let mut p = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
    unsafe {
        let shown = if IsIconic(h) != 0 { "minimized" } else if IsZoomed(h) != 0 { "maximized" } else { "normal" };
        GetWindowRect(h, &mut r);
        let mut by = (0, 0);
        if shown != "normal" && GetWindowPlacement(h, &mut p) != 0 {
            r = p.rcNormalPosition;
            // It is counted from the corner of the part that the taskbar leaves free.
            let m = capture::monitor_at(r.left, r.top);
            by = (m.work.x - m.rect.x, m.work.y - m.rect.y);
        }
        (Rect::new(r.left, r.top, r.right - r.left, r.bottom - r.top).offset(by.0, by.1), shown)
    }
}

fn send(to: &mut impl Write, (text, images): Packet) -> io::Result<()> {
    to.write_all(&text)?;
    for b in images {
        // Any four bytes are fine as bytes.
        to.write_all(unsafe { std::slice::from_raw_parts(b.px.as_ptr().cast(), b.px.len() * 4) })?;
    }
    to.flush()
}

/// A window of the version before.
#[derive(Default)]
pub struct Moved {
    kind: String,
    old: HWND,
    words: Vec<(String, String)>,
    image: Option<Arc<Bitmap>>,
}

#[cfg(test)]
impl Moved {
    pub fn words(self) -> Vec<(String, String)> {
        self.words
    }
}

/// The other side of `send`. `None` if nothing usable comes.
pub fn receive(from: &mut impl Read) -> Option<Vec<Moved>> {
    const MOST_TEXT: u64 = 4 << 20;
    const MOST_WINDOWS: usize = 200;
    let mut n = [0; 4];
    from.read_exact(&mut n).ok()?;
    let n = u32::from_le_bytes(n) as u64;
    let mut text = Vec::new();
    from.take(n.min(MOST_TEXT)).read_to_end(&mut text).ok()?;
    let text = String::from_utf8(text).ok().filter(|t| t.len() as u64 == n)?;
    let mut lines = text.lines();
    if lines.next() != Some(FIRST_LINE) {
        return None;
    }
    let mut all: Vec<Moved> = Vec::new();
    for l in lines {
        let (name, value) = l.split_once(' ').unwrap_or((l, ""));
        if name == "window" {
            let (kind, old) = value.split_once(' ')?;
            all.push(Moved { kind: kind.into(), old: old.parse().ok()?, ..Moved::default() });
        } else {
            all.last_mut()?.words.push((name.into(), value.into()));
        }
    }
    for m in &mut all {
        if let Some(size) = word(&m.words, "image") {
            let (w, h) = size.split_once(' ')?;
            m.image = Some(Arc::new(pixels(from, w.parse().ok()?, h.parse().ok()?)?));
        }
    }
    all.truncate(MOST_WINDOWS);
    Some(all)
}

fn pixels(from: &mut impl Read, w: i32, h: i32) -> Option<Bitmap> {
    const MOST_PIXELS: u64 = 300_000_000;
    let n = (w.max(0) as u64) * (h.max(0) as u64);
    if n == 0 || n > MOST_PIXELS {
        return None;
    }
    // Takes memory only for what really arrives.
    let mut px: Vec<u32> = Vec::new();
    let mut part = vec![0u8; 1 << 20];
    while (px.len() as u64) < n {
        let bytes = ((n - px.len() as u64) * 4).min(part.len() as u64) as usize;
        from.read_exact(&mut part[..bytes]).ok()?;
        px.try_reserve(bytes / 4).ok()?;
        px.extend(part[..bytes].as_chunks().0.iter().map(|b| u32::from_le_bytes(*b)));
    }
    Some(Bitmap { w, h, px })
}

/// Four numbers that make a rectangle a window can have.
fn rect(s: &str) -> Option<Rect> {
    let mut n = s.split(' ').map(|n| n.parse::<i32>().ok());
    let mut next = |least: i32, most: i32| Some(n.next()??.clamp(least, most));
    Some(Rect::new(next(-60_000, 60_000)?, next(-60_000, 60_000)?, next(1, 32_000)?, next(1, 32_000)?))
}

// ---- The old version ----

#[derive(Clone, Copy, PartialEq)]
enum Stage {
    Starting,
    /// It runs, and waits for the windows.
    Waiting,
    /// It has them. Ours stay as they are until its own are there.
    Moving,
}

/// The new version, while this one still runs.
pub struct Successor {
    id: u64,
    child: Child,
    to: Option<Sender<Packet>>,
    writer: Option<JoinHandle<()>>,
    stage: Stage,
    since: Instant,
}

impl Successor {
    fn start(dir: &Path) -> io::Result<Successor> {
        let mut child = Process::new(std::env::current_exe()?)
            .arg("--data")
            .arg(dir)
            .arg("--take-over")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let id = child.id() as u64;
        let (input, output) = (child.stdin.take(), child.stdout.take());
        let (to, packets) = channel::<Packet>();
        // Both on threads of their own: neither a large picture nor silence may hold us up.
        let writer = Builder::new().spawn(move || {
            let Some(mut input) = input else { return };
            for p in packets {
                if send(&mut input, p).is_err() {
                    return;
                }
            }
        })?;
        Builder::new().spawn(move || {
            const MOST: u64 = 10_000;
            let lines = output.map(|o| BufReader::new(o.take(MOST)).lines());
            for l in lines.into_iter().flatten().map_while(Result::ok) {
                post(Command::Heard { id, said: Some(l) });
            }
            post(Command::Heard { id, said: None });
        })?;
        Ok(Successor { id, child, to: Some(to), writer: Some(writer), stage: Stage::Starting, since: Instant::now() })
    }

    fn say(&self, p: Packet) {
        if let Some(to) = &self.to {
            let _ = to.send(p); // if it is gone, we hear about that
        }
    }

    fn enter(&mut self, s: Stage) {
        (self.stage, self.since) = (s, Instant::now());
    }

    /// Leaves everything to it.
    fn finish(mut self, late: &[String]) {
        self.say((late.iter().flat_map(|l| format!("{l}\n").into_bytes()).collect(), vec![]));
        self.to = None;
        let _ = self.writer.take().map(JoinHandle::join);
    }
}

impl Drop for Successor {
    fn drop(&mut self) {
        if self.to.is_some() {
            let _ = self.child.kill(); // it was not needed after all
        }
    }
}

/// Whether everything that is open can move, and nothing is on its way.
fn can_move() -> bool {
    let free = with(|a| a.quitting.is_none() && a.opening == 0 && !a.restore_main);
    free && job::active().is_none()
        && Unfinished::count() == 0
        && super::QUEUE.lock().unwrap_or_else(|e| e.into_inner()).is_empty()
        && window::all().into_iter().all(|h| window::keep(h).is_some())
}

/// Whether the change is happening right now.
pub fn under_way() -> bool {
    with(|a| a.next.is_some())
}

/// Moves the change to the new version along, once that is in place.
pub fn go_on() {
    const SOON: u32 = 100;
    const LATER: u32 = 1000;
    let Update::Ready(v) = super::update() else { return };
    let Some((stage, time)) = with(|a| a.next.as_ref().map(|n| (n.stage, n.since.elapsed()))) else {
        if !can_move() {
            return controller::go_on_after(LATER);
        }
        let dir = with(|a| a.dir.clone());
        return match Successor::start(&dir) {
            Ok(n) => {
                with(|a| a.next = Some(n));
                super::refresh_main();
                controller::go_on_after(SOON);
            }
            Err(_) => failed(v),
        };
    };
    match stage {
        Stage::Starting if time > Duration::from_secs(30) => failed(v),
        Stage::Moving if time > Duration::from_secs(5) => failed(v),
        Stage::Starting | Stage::Moving => controller::go_on_after(SOON),
        Stage::Waiting if !can_move() => {
            with(|a| a.next = None);
            super::refresh_main();
            controller::go_on_after(LATER);
        }
        Stage::Waiting if !window::hands_off() => controller::go_on_after(SOON),
        Stage::Waiting => move_out(),
    }
}

fn move_out() {
    super::save_settings();
    window::freeze(true);
    let all = window::all().into_iter().filter_map(|h| Some((h, window::keep(h)?))).collect();
    let packet = pack(all, unsafe { GetForegroundWindow() });
    with(|a| {
        if let Some(n) = &mut a.next {
            n.say(packet);
            n.enter(Stage::Moving);
        }
    });
    controller::go_on_after(100);
}

/// The new version `said` something, or ended.
pub fn heard(id: u64, said: Option<&str>) {
    if with(|a| a.next.as_ref().is_none_or(|n| n.id != id)) {
        return;
    }
    match said {
        Some("ready") => {
            with(|a| a.next.iter_mut().for_each(|n| n.enter(Stage::Waiting)));
            go_on();
        }
        Some("shown") => {
            for h in window::all() {
                sys::cloak(h, true);
            }
            let (next, late) = with(|a| {
                a.moved = true;
                (a.next.take(), std::mem::take(&mut a.late))
            });
            if let Some(n) = next {
                n.finish(&late);
            }
            controller::quit();
        }
        Some(s) => {
            let theirs: Option<HWND> = s.strip_prefix("drawn ").and_then(|h| h.parse().ok());
            let Some(theirs) = theirs else { return };
            if window::is_open(unsafe { GetForegroundWindow() }) {
                unsafe {
                    AllowSetForegroundWindow(id as u32);
                    SetForegroundWindow(theirs);
                }
            }
            with(|a| a.next.iter().for_each(|n| n.say((b"go\n".to_vec(), vec![]))));
        }
        None => {
            if let Update::Ready(v) = super::update() {
                failed(v);
            }
        }
    }
}

/// This version carries on. The new one is in place all the same, for the next start.
fn failed(v: Version) {
    let late = with(|a| {
        a.next = None;
        a.update = Update::NextTime(v);
        std::mem::take(&mut a.late)
    });
    window::freeze(false);
    for h in window::framed() {
        // What happened to it in the meantime went unnoticed.
        unsafe { SendMessageW(h, WM_NCACTIVATE, (GetForegroundWindow() == h) as usize, 0) };
    }
    super::refresh_main();
    late.iter().for_each(|l| controller::request(l));
    if settings().notify {
        super::show_toast(super::Toast::update_next_time(v));
    }
}

/// Keeps what is asked for during the change for the new version, and gives back the rest.
pub fn hold(c: Command) -> Option<Command> {
    if !with(|a| a.moved || a.next.as_ref().is_some_and(|n| n.stage == Stage::Moving)) {
        return Some(c);
    }
    let word = match &c {
        Command::Act { action, .. } => action.key(),
        Command::ShowMain(_) => "show",
        Command::Quit => "quit",
        Command::ShowMenu(_) | Command::ShowTrayMenu => return None,
        _ => return Some(c),
    };
    with(|a| a.late.push(word.into()));
    None
}

// ---- The new version ----

/// Runs this program in place of the one that started it.
pub fn take_over(dir: &Path) {
    let mut from = BufReader::new(io::stdin());
    warm_up();
    say("ready");
    // Nothing comes if the one before ended, or changed its mind.
    let Some(all) = receive(&mut from) else { return };
    controller::reserve(dir);
    super::init(dir.to_owned());
    let mut front = 0;
    let mut opened = Vec::new();
    for m in all {
        let was_in_front = word(&m.words, "front").is_some();
        if let Some(Some(h)) = sys::guarded(|| open(m)) {
            opened.push(h);
            front = if was_in_front { h } else { front };
        }
    }
    settle();
    say(&format!("drawn {front}"));
    let _ = from.by_ref().take(16).read_line(&mut String::new());
    settle(); // being in front changes how a window looks
    for &h in &opened {
        sys::cloak(h, false);
    }
    unsafe { DwmFlush() }; // now they are on the screen
    say("shown");
    let mut late = String::new();
    let _ = from.take(1000).read_to_string(&mut late);
    if !controller::succeed(dir) {
        return;
    }
    for h in opened {
        sys::may_animate(h, true);
    }
    controller::request("updated");
    late.lines().for_each(controller::request);
    controller::run(dir);
}

/// The one before may be gone, which is no reason to stop.
fn say(s: &str) {
    let mut out = io::stdout();
    let _ = writeln!(out, "{s}").and_then(|()| out.flush());
}

/// Draws a window for nobody, so that the letters are at hand when it matters.
fn warm_up() {
    pump(); // tells Windows that the program has started
    let mut scales: Vec<f32> = capture::monitors().iter().map(|m| m.scale).collect();
    scales.sort_by(f32::total_cmp);
    scales.dedup();
    for s in scales {
        let mut b = Bitmap::new((960.0 * s) as i32, (760.0 * s) as i32, 0);
        sys::guarded(|| Host::new(MainView::new(Page::Capture), || theme::DARK).frame(&mut b, s, 0));
    }
}

/// Opens a window out of sight, right behind the one it replaces.
fn open(m: Moved) -> Option<HWND> {
    let r = rect(word(&m.words, "rect")?)?;
    let style = match word(&m.words, "shown") {
        Some("maximized") => WS_MAXIMIZE,
        Some("minimized") => WS_MINIMIZE,
        _ => 0,
    };
    let h = match (m.kind.as_str(), m.image) {
        ("main", _) => {
            let mut host = Host::new(MainView::restored(&m.words), current_theme);
            host.restore(&m.words);
            super::open_main(host, Some((r, style)))?
        }
        ("pin", Some(image)) => pin::restore(image, r, &m.words)?,
        _ => return None,
    };
    const ONLY_SHOW: u32 = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW;
    sys::cloak(h, true);
    sys::may_animate(h, false);
    unsafe {
        // Another scale than expected makes Windows resize it.
        if style == 0 && place_of(h).0 != r {
            SetWindowPos(h, 0, r.x, r.y, r.w, r.h, SWP_NOZORDER | SWP_NOACTIVATE);
        }
        if SetWindowPos(h, m.old, 0, 0, 0, 0, ONLY_SHOW) == 0 {
            SetWindowPos(h, 0, 0, 0, 0, 0, ONLY_SHOW);
        }
    }
    Some(h)
}

/// Lets the windows draw until nothing changes any more.
fn settle() {
    let start = Instant::now();
    while (pump() || !ui::settled()) && start.elapsed() < Duration::from_millis(800) {
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Handles the messages that are there. Returns whether there were any.
fn pump() -> bool {
    const REMOVE: u32 = 1;
    let mut any = false;
    unsafe {
        let mut m: MSG = std::mem::zeroed();
        while PeekMessageW(&mut m, 0, 0, 0, REMOVE) != 0 {
            TranslateMessage(&m);
            DispatchMessageW(&m);
            any = true;
        }
    }
    any
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(w: i32, h: i32) -> Arc<Bitmap> {
        Arc::new(Bitmap { w, h, px: (0..(w * h) as u32).map(|i| i.wrapping_mul(0x9E37_79B9)).collect() })
    }

    #[test]
    fn everything_arrives_as_it_was_sent() {
        let kept = |kind, words, image| Kept { kind, words, image };
        let all = vec![
            (11, kept("main", vec![("page", "history".into()), ("text", "a  b\nc".into()), ("empty", "".into())], None)),
            (12, kept("pin", vec![("zoom", "1.5".into())], Some(picture(700, 500)))),
            (13, kept("pin", vec![], Some(picture(1, 1)))),
        ];
        let mut bytes = Vec::new();
        send(&mut bytes, pack(all, 12)).unwrap();
        bytes.extend_from_slice(b"go\n");
        let mut from = &bytes[..];
        let got = receive(&mut from).unwrap();
        assert_eq!(from, b"go\n", "what comes after it is left alone");
        assert_eq!(got.iter().map(|m| (m.kind.as_str(), m.old)).collect::<Vec<_>>(), [("main", 11), ("pin", 12), ("pin", 13)]);
        assert_eq!(word(&got[0].words, "text"), Some("a  b c"));
        assert_eq!(word(&got[0].words, "empty"), Some(""));
        assert_eq!(got.iter().map(|m| word(&m.words, "front").is_some()).collect::<Vec<_>>(), [false, true, false]);
        assert!(got[0].image.is_none() && got[1].image.as_ref().unwrap().px == picture(700, 500).px);
        assert_eq!(got[2].image.as_ref().unwrap().w, 1);
        // It ends anywhere.
        for n in (0..200).chain([bytes.len() - 4, bytes.len() / 2]) {
            assert!(receive(&mut &bytes[..n]).is_none(), "{n}");
        }
    }

    #[test]
    fn places_stay_within_reason() {
        assert_eq!(rect("-5 7 800 600"), Some(Rect::new(-5, 7, 800, 600)));
        assert_eq!(rect("-5 7 800 600 and more"), Some(Rect::new(-5, 7, 800, 600)));
        assert_eq!(rect("0 0 -1 2000000000").map(|r| (r.w, r.h)), Some((1, 32_000)));
        for bad in ["", "1 2 3", "1 2 3 x", "1 2 3 99999999999"] {
            assert_eq!(rect(bad), None, "{bad}");
        }
    }
}
