//! Storms of random input against every window, without opening any: clicks, drags, keys and
//! sizes in orders nobody would think of. See `crate::attack` for how rounds work.

use super::editor::Editor;
use super::overlay::Overlay;
use super::popup::{self, Countdown, Menu, Toast};
use super::*;
use crate::attack::{Rng, attack};
use crate::capture::{Monitor, OpenWindow};
use crate::codec::testing::screenshot_like;
use crate::ui::View;
use crate::ui::behind::Behind;
use crate::window::{Button, Event, Mods};
use std::time::{Duration, Instant};

const LIMIT: Duration = Duration::from_secs(8);

fn setup(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("perfectpix-storm-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    init(dir.clone());
    dir
}

fn mods(r: &mut Rng) -> Mods {
    let mut m = Mods::default();
    if r.one_in(4) {
        (m.ctrl, m.shift, m.alt) = (r.one_in(2), r.one_in(2), r.one_in(4));
    }
    m
}

const KEYS: [i32; 24] = [
    VK_TAB, VK_TAB, VK_TAB, VK_RETURN, VK_RETURN, VK_SPACE, VK_SPACE, VK_ESCAPE, VK_DELETE, VK_BACK, VK_LEFT, VK_RIGHT,
    VK_UP, VK_DOWN, VK_HOME, VK_END, VK_SNAPSHOT, 0x5A, 0x5A, 0x59, 0x43, 0x56, 0x58, 0x41,
];

/// One thing a person, a driver or another program could do to a window.
fn event(r: &mut Rng, (w, h): (i32, i32), at: &mut (i32, i32)) -> Event {
    let near = |r: &mut Rng, v: i32| v + r.below(41) as i32 - 20;
    *at = match r.below(12) {
        0..=3 => (near(r, at.0), near(r, at.1)),
        4..=9 => (r.below(w.max(1) as usize) as i32, r.below(h.max(1) as usize) as i32),
        10 => (r.below(6000) as i32 - 3000, r.below(6000) as i32 - 3000),
        _ => *at,
    };
    let (x, y) = *at;
    let button = r.pick(&[Button::Left, Button::Left, Button::Left, Button::Left, Button::Right, Button::Middle]);
    match r.below(40) {
        0..=9 => Event::Move { x, y },
        10..=16 => Event::Down { button, x, y, double: r.one_in(5) },
        17..=22 => Event::Up { button, x, y },
        23..=24 => Event::Wheel { x, y, notches: r.pick(&[1.0, -1.0, 0.1, 5.0, -273.0, 273.0]) },
        25..=29 => Event::Key { vk: r.pick(&KEYS) },
        30..=33 => Event::Key { vk: 0x30 + r.below(43) as i32 },
        34 => Event::Key { vk: r.below(256) as i32 },
        35..=36 => Event::Char(r.pick(&['a', '9', ' ', '%', 'é', '\u{1F600}', '\u{0301}', '\u{202E}', '\n', '\u{8}', '\\', '='])),
        37 => r.pick(&[Event::Leave, Event::CaptureLost, Event::Focus(false), Event::Focus(true), Event::Frame]),
        38 => Event::Close,
        _ => Event::Timer(1),
    }
}

thread_local! {
    /// The frame that took longest so far, and what it followed.
    static SLOWEST: RefCell<(Duration, String)> = RefCell::default();
}

/// Draws a frame and notes how long that took.
fn timed<V: View>(host: &mut Host<V>, buf: &mut Bitmap, scale: f32, after: &str) {
    let start = Instant::now();
    host.frame(buf, scale, 0);
    let took = start.elapsed();
    if took > Duration::from_millis(250) {
        println!("{took:?} after {after} at {}x{} times {scale}", buf.w, buf.h);
    }
    SLOWEST.with_borrow_mut(|s| {
        if took > s.0 {
            *s = (took, format!("{after} at {}x{} times {scale}", buf.w, buf.h));
        }
    });
}

fn tell_slowest(name: &str) {
    SLOWEST.with_borrow(|s| println!("{name}: slowest frame {:?} after {}", s.0, s.1));
}

/// Sends events to a view as its window would, at sizes that change along the way.
fn storm<V: View>(r: &mut Rng, host: &mut Host<V>, steps: usize, mut check: impl FnMut(&V)) {
    let sizes = [(960, 760), (900, 500), (400, 116), (1, 1), (3, 900), (900, 3), (120, 90), (1500, 420)];
    let mut size = r.pick(&sizes);
    let mut scale = r.pick(&[1.0, 1.0, 1.25, 1.5, 3.0]);
    let mut buf = Bitmap::new(size.0, size.1, 0);
    let mut at = (0, 0);
    host.feed(Event::Resize, Mods::default());
    host.frame(&mut buf, scale, 0);
    for _ in 0..steps {
        let mut after = "resizing".to_string();
        if r.one_in(60) {
            (size, scale) = (r.pick(&sizes), r.pick(&[1.0, 1.0, 1.25, 1.5, 3.0]));
            buf = Bitmap::new(size.0, size.1, 0);
            host.feed(Event::Resize, Mods::default());
        } else {
            let (m, e) = (mods(r), event(r, size, &mut at));
            after = format!("{e:?} {m:?}");
            host.feed(e, m);
        }
        timed(host, &mut buf, scale, &after);
        if r.one_in(2) {
            timed(host, &mut buf, scale, &after);
        }
        check(&host.view);
        while next_command().is_some() {}
    }
}

#[test]
fn attack_main_window() {
    let dir = setup("main");
    for i in 0..7 {
        let path = dir.join(format!("{i}.{}", ["png", "mp4"][i % 2]));
        if i % 3 > 0 {
            std::fs::write(&path, b"x").unwrap();
        }
        with(|a| a.history.add(sys::now(), (4, 4), path, screenshot_like(1 + 90 * i as i32, 200)));
    }
    attack("main window", 8, LIMIT, |r| {
        let page = r.pick(&[Page::Capture, Page::History, Page::Code, Page::Hotkeys, Page::Settings]);
        let th = r.pick::<fn() -> Theme>(&[|| theme::DARK, || theme::LIGHT.solid()]);
        storm(r, &mut Host::new(MainView::new(page), th), 120, |_| {});
        let s = settings();
        assert!(s.file_name.len() < 20_000);
    });
    tell_slowest("main window");
    std::fs::remove_dir_all(dir).unwrap();
}

/// What another version of the program sends about its windows, or something that is not one.
#[test]
fn attack_handover() {
    const NAMES: [&str; 12] =
        ["window", "rect", "shown", "front", "page", "code", "scroll", "focus", "caret", "text", "zoom", "image"];
    const VALUES: [&str; 12] = [
        "main 1", "pin 2", "0 0 900 600", "maximized", "code", "history", "3 NaN", "7 1e30", "2 9", "aé\u{1F600}b", "2 2", "",
    ];
    let dir = setup("handover");
    attack("handover", 300, LIMIT, |r| {
        let mut text = "PerfectPix 1\nwindow main 5\nrect 1 2 900 600\n".to_owned();
        for _ in 0..r.below(20) {
            let value = if r.one_in(3) { format!("{} {}", r.nasty(), r.nasty()) } else { r.pick(&VALUES).into() };
            text.push_str(&format!("{} {value}\n", r.pick(&NAMES)));
        }
        let mut d = text.into_bytes();
        if r.one_in(3) {
            r.damage(&mut d);
        }
        let n = if r.one_in(9) { r.next() } else { d.len() as u32 };
        let mut all = n.to_le_bytes().to_vec();
        all.extend(d);
        let more = r.below(200);
        all.extend(r.bytes(more));
        for words in super::handover::receive(&mut &all[..]).into_iter().flatten().map(|m| m.words()) {
            let mut host = Host::new(MainView::restored(&words), || theme::DARK);
            host.restore(&words);
            storm(r, &mut host, 2, |_| {});
        }
    });
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn attack_editor() {
    let dir = setup("editor");
    attack("editor", 14, LIMIT, |r| {
        let (w, h) = r.pick(&[(600, 300), (600, 300), (300, 200), (1, 1), (1, 700), (700, 1), (3, 3), (40, 2000)]);
        let mut host = Host::new(Editor::new(Arc::new(screenshot_like(w, h)), None), || theme::DARK);
        storm(r, &mut host, 220, |e| e.check());
    });
    tell_slowest("editor");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn attack_panels() {
    let dir = setup("panels");
    attack("panels", 40, LIMIT, |r| {
        let image = Arc::new(screenshot_like(1 + r.below(300) as i32, 1 + r.below(300) as i32));
        let thumb = image.thumbnail(THUMB_W, THUMB_H);
        let long = "word ".repeat(r.below(400)) + "\r\n\u{202E}\0";
        let saved = r.pick(&[0, 1, 2]);
        let saved = [None, Some(Ok(dir.join("a.png"))), Some(Err(long.clone()))][saved].clone();
        let toast = match r.below(5) {
            0 => Toast::capture(image, thumb, saved, Some(r.one_in(2)), (i32::MAX, i32::MIN)),
            1 => Toast::recording(thumb, Err(long), Some(false)),
            2 => Toast::error(&long, &long),
            3 => Toast::read(Reading::Text, &long),
            _ => Toast::color(Color(r.next())),
        };
        let behind = || Some(Behind::still(screenshot_like(480, 196), (40, 40), 24.0));
        storm(r, &mut Host { behind: behind(), ..Host::new(toast, || theme::DARK) }, 25, |_| {});
        let menu = Menu { items: popup::tray_items() };
        storm(r, &mut Host { behind: behind(), ..Host::new(menu, || theme::LIGHT) }, 25, |_| {});
        let count = Countdown::new(Action::Region, r.pick(&[0, 1, 60]));
        storm(r, &mut Host { behind: behind(), ..Host::new(count, || theme::LIGHT) }, 15, |_| {});
        let bar = job::Bar::sample(r.pick(&[job::Kind::Recording, job::Kind::Scrolling]), r.pick(&[0, 59, 360_000]), i32::MAX);
        storm(r, &mut Host { behind: behind(), ..Host::new(bar, || theme::DARK) }, 15, |_| {});
    });
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn attack_overlay() {
    let dir = setup("overlay");
    attack("overlay", 25, LIMIT, |r| {
        let (w, h) = r.pick(&[(800, 500), (800, 500), (1, 1), (5, 700), (0, 0)]);
        let shot = Arc::new(screenshot_like(w, h));
        let origin = r.pick(&[(0, 0), (-1920, 343), (-32_000, 32_000)]);
        let any = |r: &mut Rng| {
            let mut n = || r.pick(&[-5, 0, 1, 40, 700, 5000, i32::MAX / 2]);
            Rect::new(origin.0 + n(), origin.1 + n(), n(), n())
        };
        let windows = (0..r.below(4)).map(|i| OpenWindow { hwnd: i as HWND + 1, rect: any(r) }).collect();
        let monitors = (0..r.below(3))
            .map(|_| {
                let rect = any(r);
                Monitor { rect, work: rect, scale: r.pick(&[1.0, 1.5, 3.0]) }
            })
            .collect();
        let mode = r.pick(&[Mode::Region, Mode::Color, Mode::Ruler]);
        let mut o = Overlay::new(mode, shot, origin, windows, monitors, r.one_in(2), (r.nasty() as i32 / 4, 300));
        let mut buf = Bitmap::new(w, h, 0);
        o.draw(&mut buf, true);
        let mut at = (0, 0);
        for _ in 0..60 {
            let (e, m) = (event(r, (w, h), &mut at), mods(r));
            o.handle(e, m, r.one_in(5));
            let all = r.one_in(20);
            o.draw(&mut buf, all);
            while next_command().is_some() {}
        }
    });
    std::fs::remove_dir_all(dir).unwrap();
}

/// Work must not grow with how long someone has been at it.
#[test]
fn a_very_long_pen_stroke_stays_quick() {
    let dir = setup("stroke");
    let mut host = Host::new(Editor::new(Arc::new(screenshot_like(1600, 900)), None), || theme::DARK);
    let mut buf = Bitmap::new(1500, 900, 0);
    let mut send = |e| {
        host.feed(e, Mods::default());
        host.frame(&mut buf, 1.0, 0);
    };
    send(Event::Key { vk: 'P' as i32 });
    send(Event::Down { button: Button::Left, x: 700, y: 500, double: false });
    // Other programs can only make it slower, so the quicker ones tell more.
    fn usual(host: &mut Host<Editor>, buf: &mut Bitmap) -> Duration {
        let one = |i: i32| {
            let start = Instant::now();
            host.feed(Event::Move { x: 640 + i % 2 * 40, y: 480 + i }, Mods::default());
            host.frame(buf, 1.0, 0);
            start.elapsed()
        };
        let mut all: Vec<Duration> = (0..60).map(one).collect();
        all.sort();
        all[15]
    }
    let early = usual(&mut host, &mut buf);
    // Someone who scribbles for many minutes.
    host.view.scribble(50_000);
    let late = usual(&mut host, &mut buf);
    println!("one more point: {early:?} at first, {late:?} after 50,000");
    assert!(late < early * 4 + Duration::from_millis(10), "{early:?} became {late:?}");
    std::fs::remove_dir_all(dir).unwrap();
}

/// Opens and closes every kind of window over and over, and looks at what stays behind.
#[test]
#[ignore = "opens real windows"]
fn windows_leave_nothing_behind() {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn PeekMessageW(m: *mut MSG, h: HWND, from: u32, to: u32, remove: u32) -> BOOL;
        fn GetGuiResources(process: HANDLE, what: u32) -> u32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn K32GetProcessMemoryInfo(process: HANDLE, out: *mut [usize; 10], size: u32) -> BOOL;
        fn GetProcessHandleCount(process: HANDLE, out: *mut u32) -> BOOL;
    }
    let held = || unsafe {
        let (me, mut memory, mut handles) = (GetCurrentProcess(), [0usize; 10], 0u32);
        K32GetProcessMemoryInfo(me, &mut memory, size_of_val(&memory) as u32);
        GetProcessHandleCount(me, &mut handles);
        // The last field that is filled in is the private memory.
        (GetGuiResources(me, 0) as i32, GetGuiResources(me, 1) as i32, handles as i32, (memory[9].max(memory[8]) >> 20) as i32)
    };
    let pump = |ms: u64| {
        let end = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < end {
            unsafe {
                let mut m = std::mem::zeroed();
                while PeekMessageW(&mut m, 0, 0, 0, 1) != 0 {
                    TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    let dir = setup("windows");
    let image = Arc::new(screenshot_like(1200, 700));
    let screen = Rect::new(0, 0, 1200, 700);
    let round = |n: i32| {
        show_main(if n % 2 == 0 { Page::Settings } else { Page::Capture });
        open_editor(image.clone(), None);
        pin::open(image.clone(), Some((50, 50)));
        show_toast(Toast::error("A title", "And some words"));
        let menu = Menu::open(popup::tray_items());
        let monitors = vec![Monitor { rect: screen, work: screen, scale: 1.0 }];
        let o = Overlay::new(Mode::Region, image.clone(), (0, 0), vec![], monitors, true, (300, 300));
        let options = Options { pos: Some((0, 0)), size: (1200, 700), exact: true, style: WS_POPUP, ..Options::default() };
        let over = window::open(options, |_| Box::new(o)).unwrap();
        pump(60);
        unsafe {
            PostMessageW(over, WM_KEYDOWN, VK_ESCAPE as usize, 0);
            PostMessageW(menu, WM_KEYDOWN, VK_ESCAPE as usize, 0);
        }
        pump(30);
        window::all().into_iter().for_each(|h| unsafe {
            DestroyWindow(h);
        });
        pump(10);
        assert!(window::all().is_empty());
        while next_command().is_some() {}
        rest();
    };
    (0..12).for_each(round);
    let before = held();
    (0..150).for_each(round);
    let after = held();
    println!("GDI objects, windows and the like, handles, MB: {before:?}, 900 windows later {after:?}");
    assert!(after.0 <= before.0 + 4 && after.1 <= before.1 + 4 && after.2 <= before.2 + 12 && after.3 <= before.3 + 25);
    std::fs::remove_dir_all(dir).unwrap();
}

/// Moves a mouse over a window for some seconds, a thousand times a second, and looks at how
/// evenly the picture follows. Returns the pictures a second.
fn chase(name: &str, h: HWND, seconds: u64, area: Rect) -> usize {
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
    let (ready, moved, stop) = (AtomicBool::new(true), AtomicBool::new(false), AtomicBool::new(false));
    let start = Instant::now();
    // Large loops, at the speed of a quick hand.
    let at = |t: f32| {
        let x = area.x as f32 + area.w as f32 * (0.5 + 0.42 * (t * 2.2).cos());
        let y = area.y as f32 + area.h as f32 * (0.5 + 0.42 * (t * 3.1).sin());
        (y as isize) << 16 | x as isize & 0xFFFF
    };
    let send = || unsafe { PostMessageW(h, WM_MOUSEMOVE, 0, at(start.elapsed().as_secs_f32())) };
    let mut busy = vec![];
    window::SHOWN.take();
    std::thread::scope(|s| {
        s.spawn(|| {
            while !stop.load(SeqCst) {
                // Windows, too, keeps only the last move that nobody has asked for yet.
                moved.store(true, SeqCst);
                if ready.swap(false, SeqCst) {
                    moved.store(false, SeqCst);
                    send();
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        });
        let begin = Instant::now();
        while begin.elapsed() < Duration::from_secs(seconds) {
            unsafe {
                let mut m = std::mem::zeroed();
                GetMessageW(&mut m, 0, 0, 0);
                if m.message == WM_MOUSELEAVE {
                    continue; // the real mouse is somewhere else
                }
                let start = Instant::now();
                DispatchMessageW(&m);
                if m.message == WM_MOUSEMOVE {
                    busy.push(start.elapsed().as_secs_f64() * 1000.0);
                    // When the mouse went on meanwhile, the next move is there at once.
                    if moved.swap(false, SeqCst) {
                        send();
                    } else {
                        ready.store(true, SeqCst);
                    }
                }
            }
        }
        stop.store(true, SeqCst);
    });
    let shown = window::SHOWN.take();
    let mut gaps: Vec<f64> = shown.windows(2).map(|p| (p[1] - p[0]).as_secs_f64() * 1000.0).collect();
    gaps.sort_by(f64::total_cmp);
    busy.sort_by(f64::total_cmp);
    let of = |v: &[f64]| {
        let part = |p: f64| v.get((v.len().saturating_sub(1) as f64 * p) as usize).copied().unwrap_or(f64::NAN);
        format!("{:.1} ms (99%: {:.1}, longest {:.1})", part(0.5), part(0.99), part(1.0))
    };
    let rate = shown.len() / seconds as usize;
    let late = gaps.iter().filter(|g| **g > 1000.0 / 180.0).count();
    println!("{name}: {rate} pictures a second, {late} late at 180 Hz, every {}, move {}", of(&gaps), of(&busy));
    rate
}

/// Whether windows as large as the ones in use follow a fast mouse. They are real, but
/// cannot be seen. `PERFECTPIX_BUSY=8` gives the test four processors, which that many other
/// threads keep busy.
/// `cargo test --release windows_are_smooth -- --ignored --nocapture`
#[test]
#[ignore = "measures time"]
fn windows_are_smooth() {
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
    static YES: BOOL = 1;
    const CLOAK: u32 = 13;
    const SHOW_ONLY: i32 = 8;
    let hidden = |h: HWND| unsafe {
        assert_eq!(DwmSetWindowAttribute(h, CLOAK, (&raw const YES).cast(), 4), 0);
        ShowWindow(h, SHOW_ONLY);
        h
    };
    let dir = setup("smooth");
    let over = std::sync::Arc::new(AtomicBool::new(false));
    let threads = std::env::var("PERFECTPIX_BUSY").ok().and_then(|n| n.parse().ok()).unwrap_or(0);
    if threads > 0 {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn SetProcessAffinityMask(process: HANDLE, mask: usize) -> BOOL;
        }
        assert_ne!(unsafe { SetProcessAffinityMask(GetCurrentProcess(), 0xF0) }, 0);
    }
    let load: Vec<_> = (0..threads)
        .map(|_| {
            let over = over.clone();
            std::thread::spawn(move || while !over.load(SeqCst) { std::hint::spin_loop() })
        })
        .collect();

    let monitors = crate::capture::monitors();
    let all = monitors.iter().fold(Rect::default(), |a, m| a.union(&m.rect));
    let main = monitors.iter().find(|m| m.rect.contains(1, 1)).unwrap().rect;
    let win = |x, y, w, h| OpenWindow { hwnd: 1, rect: Rect::new(main.x + x, main.y + y, w, h) };
    let windows = vec![win(500, 300, 900, 700), win(0, 0, 1800, 1000)];
    let image = Arc::new(super::screens::picture(all.w, all.h, 2));
    let o = Overlay::new(Mode::Region, image, (all.x, all.y), windows, monitors, true, (main.x + 300, main.y + 300));
    let quiet = Options { ex_style: WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, exact: true, ..Options::default() };
    let options = Options { pos: Some((all.x, all.y)), size: (all.w, all.h), style: WS_POPUP, ..quiet };
    let h = hidden(window::open(options, |_| Box::new(o)).unwrap());
    let area = main.offset(-all.x, -all.y);
    let mut rates = vec![chase("overlay, pointing", h, 3, area)];
    unsafe { PostMessageW(h, WM_LBUTTONDOWN, 1, (area.y as isize + 40) << 16 | (area.x as isize + 40)) };
    rates.push(chase("overlay, dragging", h, 3, area));
    unsafe { DestroyWindow(h) };

    let picture = Arc::new(super::screens::picture(2560, 1440, 1));
    for (name, w, high) in [("editor", 1400, 900), ("editor, whole screen", main.w, main.h - 48)] {
        let quiet = Options { ex_style: WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, exact: true, ..Options::default() };
        let options = Options { pos: Some((main.x, main.y)), size: (w, high), kind: window::Kind::Framed, ..quiet };
        let editor = Host::new(Editor::new(picture.clone(), None), || crate::ui::theme::DARK);
        let h = hidden(window::open(options, |_| Box::new(editor)).unwrap());
        let area = Rect::new(60, 200, w - 120, high - 260);
        rates.push(chase(&format!("{name}, pointing"), h, 2, area));
        unsafe {
            PostMessageW(h, WM_KEYDOWN, 'P' as usize, 0);
            PostMessageW(h, WM_LBUTTONDOWN, 1, 300 << 16 | 300);
        }
        rates.push(chase(&format!("{name}, drawing"), h, 2, area));
        unsafe { DestroyWindow(h) };
    }
    over.store(true, SeqCst);
    load.into_iter().for_each(|t| t.join().unwrap());
    std::fs::remove_dir_all(dir).unwrap();
    assert!(threads > 0 || rates.iter().all(|r| *r > 60), "{rates:?}");
}
