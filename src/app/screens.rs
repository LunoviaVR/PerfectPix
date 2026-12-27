//! Draws every screen to `target/screens` without opening a window, to look them over:
//! `cargo test screens -- --ignored`

use super::effects::Effects;
use super::marks::{BoxKind, Mark, Shape};
use super::overlay::Overlay;
use super::popup::{self, Countdown, Menu, Toast};
use super::*;
use crate::capture::{Monitor, OpenWindow};
use crate::codec::testing::Rng;
use crate::gfx::Canvas;
use crate::text::{self, Face, Font};
use crate::ui::View;
use crate::ui::behind::Behind;
use crate::window::{Button, Event, Mods};

const NONE: Mods = Mods { ctrl: false, shift: false, alt: false, win: false };

fn write(name: &str, b: &Bitmap) {
    std::fs::create_dir_all("target/screens").unwrap();
    std::fs::write(format!("target/screens/{name}.png"), png::encode(b)).unwrap();
}

/// Feeds `events` one frame at a time, then saves the last frame.
fn shot<V: View>(name: &str, view: V, th: fn() -> Theme, size: (i32, i32), scale: f32, events: Vec<Event>) {
    draw(name, Host::new(view, th), size, scale, events);
}

/// The same for a panel, which floats over a picture.
fn panel<V: View>(name: &str, view: V, th: fn() -> Theme, (w, h): (f32, f32), radius: f32, events: Vec<Event>) {
    let behind = Behind::still(desktop(w as i32 + 80, h as i32 + 80, th().dark), (40, 40), radius);
    draw(name, Host { behind: Some(behind), ..Host::new(view, th) }, (w as i32, h as i32), 1.0, events);
}

/// Something colourful to look through glass at.
fn desktop(w: i32, h: i32, dark: bool) -> Bitmap {
    let mut b = Bitmap::new(w, h, 0);
    for y in 0..h {
        for x in 0..w {
            let (u, v) = (x as f32 / 420.0, y as f32 / 420.0);
            let a = (u * 2.1 + (v * 1.7).sin()).sin() * 0.5 + 0.5;
            let c = (v * 1.9 - (u * 1.3).cos()).cos() * 0.5 + 0.5;
            let (from, to, third) = if dark { (0x16_2A5C, 0x7A_2E8C, 0xE0_6A3C) } else { (0x7F_C4F5, 0xF0_9AB8, 0xFF_E0A0) };
            b.px[(y * w + x) as usize] = Color::rgb(from).mix(Color::rgb(to), a).mix(Color::rgb(third), c * c * 0.8).0;
        }
    }
    b
}

fn draw<V: View>(name: &str, mut host: Host<V>, (w, h): (i32, i32), scale: f32, events: Vec<Event>) {
    host.input.frame.active = true;
    let dark = (host.theme)().dark;
    let mut buf = Bitmap::new((w as f32 * scale) as i32, (h as f32 * scale) as i32, 0);
    host.feed(Event::Resize, NONE);
    host.frame(&mut buf, scale, 0);
    for e in events {
        host.feed(e, NONE);
        host.frame(&mut buf, scale, 0);
        host.frame(&mut buf, scale, 0);
    }
    if buf.px.iter().all(|p| p >> 24 == 255) {
        return write(name, &buf);
    }
    // What Windows and the screen add: the desktop behind it, blurred for a whole window.
    let m = if host.behind.is_some() { 40 } else { 0 };
    let mut b = desktop(buf.w + 2 * m, buf.h + 2 * m, dark);
    if let Some(p) = &host.behind {
        let shadow = p.shadow(buf.rect(), &(host.theme)(), scale);
        let d = (shadow.w - buf.w) / 2;
        Canvas::new(&mut b).paint(&shadow, m - d, m - d);
    } else {
        let mist = if dark { Color::rgb(0x36_3636) } else { Color::rgb(0xD8_D8D8) };
        b.px.iter_mut().for_each(|p| *p = Color(*p).mix(mist, 0.45).0);
    }
    Canvas::new(&mut b).paint(&buf, m, m);
    write(name, &b);
}

/// A stand-in for something worth capturing.
pub fn picture(w: i32, h: i32, seed: u64) -> Bitmap {
    let mut b = Bitmap::new(w, h, 0xFFF4_F1EA);
    let mut r = Rng(seed * 7919 + 1);
    let mut cv = Canvas::new(&mut b);
    let tint = Color::rgb([0x2B_5D8A, 0x8A_4B2B, 0x3E_7A52, 0x5B_4A8A][seed as usize % 4]);
    cv.fill(Rect::new(0, 0, w, h / 10), tint);
    text::draw(&mut cv, Font::new(Face::Strong, h as f32 * 0.05), "Quarterly notes", w / 30, h / 45, Color::WHITE);
    for i in 0..12 {
        let y = h / 6 + i * h / 16;
        let len = w / 3 + (r.next() % (w as u32 / 4)) as i32;
        cv.squircle(Rect::new(w / 30, y, len, h / 40), 3.0, Color::rgb(0xC9_C4B8));
        let bar = (r.next() % (h as u32 / 2)) as i32 + h / 10;
        cv.fill(Rect::new(w * 2 / 3 + i * w / 40, h * 9 / 10 - bar, w / 60, bar), tint);
    }
    b
}

fn click(x: i32, y: i32) -> Vec<Event> {
    let button = Button::Left;
    vec![Event::Move { x, y }, Event::Down { button, x, y, double: false }, Event::Up { button, x, y }]
}

#[test]
#[ignore = "writes files to target/screens"]
fn draw_all() {
    let dir = std::env::temp_dir().join(format!("perfectpix-screens-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    init(dir.clone());
    type Pick = fn() -> Theme;
    let themes: [(&str, Pick); 2] = [("dark", || theme::DARK), ("light", || theme::LIGHT)];
    let pages = [
        ("capture", Page::Capture), ("history", Page::History), ("code-empty", Page::Code),
        ("hotkeys", Page::Hotkeys), ("settings", Page::Settings),
    ];
    shot("history-empty", MainView::new(Page::History), themes[0].1, (940, 640), 1.0, vec![]);
    for i in 0..9 {
        let b = picture(1200, if i % 3 == 0 { 1400 } else { 700 }, i);
        let path = dir.join(format!("shot_{i}_with a rather long name.png"));
        if i != 4 {
            std::fs::write(&path, b"x").unwrap(); // the missing one shows how that looks
        }
        with(|a| a.history.add(sys::now(), (b.w, b.h), path, b.thumbnail(THUMB_W, THUMB_H)));
    }
    with(|a| a.refused[1] = true);
    let hover = vec![Event::Move { x: 400, y: 200 }];
    let image = Arc::new(picture(1200, 700, 1));
    let thumb = image.thumbnail(THUMB_W, THUMB_H);
    for (t, th) in themes {
        for (name, page) in pages {
            shot(&format!("{name}-{t}"), MainView::new(page), th, (960, 760), 1.0, hover.clone());
        }
        let mut code = MainView::new(Page::Code);
        code.code_text = "https://example.com/some/page?with=parameters".into();
        shot(&format!("code-{t}"), code, th, (960, 760), 1.0, vec![]);
        let mp4 = dir.join("PerfectPix_2026-01-01_12-30-00.mp4");
        panel(&format!("toast-recorded-{t}"), Toast::recording(thumb.clone(), Ok(mp4), Some(true)), th, (400.0, 116.0), 24.0, vec![]);
        let read = Toast::read(Reading::Code, "https://example.com/some/page?with=parameters");
        panel(&format!("toast-link-{t}"), read, th, (400.0, 116.0), 24.0, vec![]);
        panel(&format!("toast-text-{t}"), Toast::read(Reading::Text, "Quarterly notes\r\nare due"), th, (400.0, 76.0), 24.0, vec![]);
        panel(&format!("bar-record-{t}"), job::Bar::sample(job::Kind::Recording, 83, 0), th, job::Bar::SIZE, job::Bar::RADIUS, vec![]);
        panel(&format!("bar-scroll-{t}"), job::Bar::sample(job::Kind::Scrolling, 3, 5230), th, job::Bar::SIZE, job::Bar::RADIUS, vec![]);
        let toast = |saved| Toast::capture(image.clone(), thumb.clone(), saved, Some(true), (0, 0));
        let saved = toast(Some(Ok(dir.join("PerfectPix_2026-01-01_12-30-00.png"))));
        panel(&format!("toast-saved-{t}"), saved, th, (400.0, 116.0), 24.0, vec![]);
        panel(&format!("toast-copied-{t}"), toast(None), th, (400.0, 116.0), 24.0, vec![]);
        let failed = toast(Some(Err("Access is denied. (os error 5)".into())));
        panel(&format!("toast-failed-{t}"), failed, th, (400.0, 116.0), 24.0, vec![]);
        let e = Toast::error("Nothing was copied", "Another program is using the clipboard. Try again.");
        panel(&format!("toast-error-{t}"), e, th, (400.0, 76.0), 24.0, vec![]);
        let taken = Toast::shortcuts_taken(&["Ctrl + Print Screen".into(), "Alt + Print Screen".into()]);
        panel(&format!("toast-taken-{t}"), taken, th, (400.0, 116.0), 24.0, vec![]);
        panel(&format!("toast-color-{t}"), Toast::color(Color::rgb(0x2B_5D8A)), th, (400.0, 76.0), 24.0, vec![]);
        let menu = Menu { items: popup::tray_items() };
        panel(&format!("menu-{t}"), menu, th, (330.0, 568.0), Menu::RADIUS, vec![Event::Move { x: 60, y: 60 }]);
        panel(&format!("countdown-{t}"), Countdown::new(Action::Region, 3), th, Countdown::SIZE, 24.0, vec![]);
    }
    let settings = || MainView::new(Page::Settings);
    let button = crate::window::Button::Left;
    let press = vec![Event::Down { button, x: 750, y: 275, double: false }, Event::Up { button, x: 750, y: 275 }];
    shot("hotkeys-listening", MainView::new(Page::Hotkeys), themes[0].1, (960, 760), 1.0, press);
    shot("settings-150", settings(), themes[0].1, (940, 640), 1.5, vec![]);
    shot("settings-small", settings(), themes[0].1, (900, 500), 1.0, vec![]);
    let down = Event::Wheel { x: 500, y: 300, notches: -40.0 };
    shot("settings-end", settings(), themes[0].1, (940, 640), 1.0, vec![down]);
    shot("capture-small", MainView::new(Page::Capture), themes[1].1, (900, 500), 1.0, vec![]);

    // With transparency turned off in Windows.
    let solid: [(&str, Pick); 2] = [("dark", || theme::DARK.solid()), ("light", || theme::LIGHT.solid())];
    for (t, th) in solid {
        shot(&format!("solid-capture-{t}"), MainView::new(Page::Capture), th, (960, 760), 1.0, vec![]);
        shot(&format!("solid-editor-{t}"), Editor::new(image.clone(), None), th, (980, 620), 1.0, vec![]);
    }

    // The editor with one of everything.
    for (t, th) in themes {
        let mut e = Editor::new(image.clone(), Some(dir.join("report.png")));
        let red = Color::rgb(0xFF_3B30);
        let mut add = |shape, color, size| e.doc.marks.push(Mark { shape, color, size });
        add(Shape::Box { kind: BoxKind::Blur, a: (30.0, 110.0), b: (400.0, 240.0) }, red, 6.5);
        add(Shape::Box { kind: BoxKind::Pixelate, a: (30.0, 270.0), b: (400.0, 380.0) }, red, 6.5);
        add(Shape::Box { kind: BoxKind::Rectangle, a: (780.0, 250.0), b: (1160.0, 650.0) }, red, 6.5);
        add(Shape::Box { kind: BoxKind::Ellipse, a: (20.0, 400.0), b: (420.0, 500.0) }, Color::rgb(0x2F_B457), 4.0);
        add(Shape::Line { arrow: true, a: (560.0, 560.0), b: (760.0, 420.0) }, red, 6.5);
        add(Shape::Line { arrow: false, a: (460.0, 640.0), b: (720.0, 640.0) }, Color::rgb(0x1E_88F0), 4.0);
        add(Shape::Stroke { marker: true, pts: vec![(40.0, 545.0), (380.0, 548.0)] }, Color::rgb(0xFF_CF3F), 6.5);
        add(Shape::Stroke { marker: false, pts: vec![(500.0, 160.0), (560.0, 120.0), (600.0, 190.0), (680.0, 130.0)] }, Color::rgb(0xA8_4FD8), 4.0);
        add(Shape::Text { at: (470.0, 470.0), text: "Why the jump?".into() }, red, 6.5);
        for (i, x) in [(1, 810.0), (2, 900.0), (13, 990.0)] {
            add(Shape::Step { at: (x, 200.0), n: i }, Color::rgb([0xFF_CF3F, 0x1E_88F0, 0xFF_3B30][i as usize % 3]), 6.5);
        }
        let (mut flat, all) = (std::mem::take(&mut e.flat), image.rect());
        e.doc.compose(&mut flat, all);
        write("marks", &flat);
        e.flat = flat;
        // V, then a click on the arrow's shaft to select it.
        let mut events = vec![Event::Key { vk: 'V' as i32 }];
        events.extend(click(545, 524));
        shot(&format!("editor-{t}"), e, th, (980, 720), 1.0, events);
    }
    for (t, th) in themes {
        let mut e = Editor::new(image.clone(), None);
        let shape = Shape::Line { arrow: true, a: (560.0, 560.0), b: (760.0, 420.0) };
        e.doc.marks.push(Mark { shape, color: Color::rgb(0xFF_3B30), size: 6.5 });
        let fx = effects::Effects { padding: 70, corners: 18, shadow: 60, backdrop: 4, saturation: 20, ..Default::default() };
        e.doc.set_effects(fx);
        e.flat = (*e.doc.base).clone();
        let all = e.flat.rect();
        e.doc.compose(&mut e.flat, all);
        e.panel = true;
        shot(&format!("effects-{t}"), e, th, (1100, 800), 1.0, vec![]);
    }
    let ask = vec![
        Event::Down { button: Button::Left, x: 300, y: 300, double: false },
        Event::Move { x: 420, y: 380 },
        Event::Up { button: Button::Left, x: 420, y: 380 },
        Event::Close,
    ];
    shot("editor-close", Editor::new(image.clone(), None), themes[0].1, (980, 620), 1.0, ask);
    let crop = vec![
        Event::Key { vk: 'C' as i32 },
        Event::Down { button: Button::Left, x: 300, y: 200, double: false },
        Event::Move { x: 620, y: 420 },
        Event::Up { button: Button::Left, x: 620, y: 420 },
    ];
    shot("editor-crop", Editor::new(image.clone(), None), themes[0].1, (980, 620), 1.0, crop);
    let mut typing = vec![Event::Key { vk: 'T' as i32 }];
    typing.extend(click(300, 300));
    typing.extend("Hello there".chars().map(Event::Char));
    shot("editor-text", Editor::new(image.clone(), None), themes[1].1, (820, 480), 1.0, typing);

    // The selection overlay over a fake desktop.
    for (name, mode) in [("overlay-region", Mode::Region), ("overlay-color", Mode::Color), ("overlay-ruler", Mode::Ruler)] {
        let area = Rect::new(0, 0, 1200, 700);
        let window = OpenWindow { hwnd: 1, rect: Rect::new(700, 100, 440, 400) };
        let mut o = Overlay::new(
            mode, image.clone(), (0, 0), vec![window], vec![Monitor { rect: area, work: area, scale: 1.0 }], true,
            (800, 300),
        );
        let mut buf = Bitmap::new(area.w, area.h, 0);
        o.draw(&mut buf, true);
        write(&format!("{name}-hover"), &buf);
        if mode != Mode::Color {
            o.handle(Event::Down { button: Button::Left, x: 200, y: 150, double: false }, NONE, false);
            o.handle(Event::Move { x: 640, y: 420 }, NONE, false);
            o.draw(&mut buf, false);
            write(&format!("{name}-drag"), &buf);
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// How long one redraw of the busiest windows takes: `cargo test --release frame_times -- --ignored --nocapture`
#[test]
#[ignore = "measures time"]
fn frame_times() {
    let dir = std::env::temp_dir().join(format!("perfectpix-times-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    init(dir.clone());
    fn time(name: &str, mut f: impl FnMut(i32)) {
        f(0);
        let mut all: Vec<f64> = (1..60)
            .map(|i| {
                let start = std::time::Instant::now();
                f(i);
                start.elapsed().as_secs_f64() * 1000.0
            })
            .collect();
        all.sort_by(f64::total_cmp);
        println!("{name}: {:.1} ms, slowest {:.1} ms", all[all.len() / 2], all[all.len() - 1]);
    }
    let window = |name: &str, host: &mut dyn FnMut(&mut Bitmap, Event), size: (i32, i32), e: fn(i32) -> Event| {
        let mut buf = Bitmap::new(size.0, size.1, 0);
        time(name, |i| host(&mut buf, e(i)));
    };
    let hover = |i| Event::Move { x: 300 + i * 4, y: 300 };
    let big = (2560, 1392);
    let image = Arc::new(picture(2560, 1440, 1));
    let mut main = Host::new(MainView::new(Page::Settings), || theme::DARK);
    window("main window, 960 x 760", &mut |b, e| { main.feed(e, NONE); main.frame(b, 1.0, 0); }, (960, 760), hover);
    window("main window, whole screen", &mut |b, e| { main.feed(e, NONE); main.frame(b, 1.0, 0); }, big, hover);
    let mut e = Host::new(Editor::new(image.clone(), None), || theme::DARK);
    e.view.panel = true;
    window("editor, 1400 x 900", &mut |b, v| { e.feed(v, NONE); e.frame(b, 1.0, 0); }, (1400, 900), hover);
    window("editor, whole screen", &mut |b, v| { e.feed(v, NONE); e.frame(b, 1.0, 0); }, big, hover);
    let huge = Arc::new(picture(6400, 1544, 2));
    let mut h = Host::new(Editor::new(huge, None), || theme::DARK);
    let mut buf = Bitmap::new(1400, 900, 0);
    time("editor, a slider on a picture of 6400 x 1544", |i| {
        h.view.set_effects(Effects { brightness: i % 100, contrast: 20, ..Effects::default() });
        h.frame(&mut buf, 1.0, 0);
    });
    time("editor, the blur slider on the same picture", |i| {
        h.view.set_effects(Effects { blur: 1 + i % 20, shadow: 40, padding: 60, corners: 20, ..Effects::default() });
        h.frame(&mut buf, 1.0, 0);
    });
    let mut sizes = Bitmap::default();
    time("editor while its window is resized", |i| {
        sizes = Bitmap::new(1400 + i, 900, 0);
        e.frame(&mut sizes, 1.0, 0);
    });
    let area = Rect::new(0, 0, 2560, 1440);
    let mut o = Overlay::new(
        Mode::Region, image.clone(), (0, 0), vec![], vec![Monitor { rect: area, work: area, scale: 1.0 }], true, (800, 300),
    );
    let mut buf = Bitmap::new(area.w, area.h, 0);
    o.draw(&mut buf, true);
    time("overlay, moving", |i| {
        o.handle(Event::Move { x: 300 + i * 9, y: 300 + i * 5 }, NONE, false);
        o.draw(&mut buf, false);
    });
    let mut toast = Host {
        behind: Some(Behind::still(desktop(480, 196, true), (40, 40), 24.0)),
        ..Host::new(Toast::error("Nothing was copied", "Another program is using the clipboard."), || theme::DARK)
    };
    window("notification", &mut |b, v| { toast.feed(v, NONE); toast.frame(b, 1.0, 0); }, (400, 116), hover);
    std::fs::remove_dir_all(dir).unwrap();
}
