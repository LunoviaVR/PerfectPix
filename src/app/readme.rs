//! Draws the pictures in the README with the app's own renderer, showing made-up content:
//! `cargo test draw_for_readme -- --ignored`

use super::effects::Effects;
use super::marks::{BoxKind, Mark, Shape};
use super::overlay::Overlay;
use super::popup::Toast;
use super::*;
use crate::capture::{Monitor, OpenWindow};
use crate::codec::gif::Gif;
use crate::gfx::Canvas;
use crate::text::{self, Face, Font};
use crate::ui::View;
use crate::ui::behind::Behind;
use crate::window::{Button, Event, Mods};

const NONE: Mods = Mods { ctrl: false, shift: false, alt: false, win: false };
const FOLDER: &str = "docs/screenshots";
const SCALE: f32 = 1.5;

type Pick = fn() -> Theme;
const THEMES: [(&str, Pick); 2] = [("dark", || theme::DARK), ("light", || theme::LIGHT)];

fn write(name: &str, b: &Bitmap) {
    std::fs::write(format!("{FOLDER}/{name}.png"), png::encode(b)).unwrap();
}

// ---- Things to take pictures of ----

const INK: u32 = 0x2B_2420;
const SOFT: u32 = 0x8C_827A;
const COFFEE: u32 = 0x9A_5B34;

/// Draws in the units of a page that is stretched to any size.
struct Sheet<'a> {
    cv: Canvas<'a>,
    s: f32,
}

impl Sheet<'_> {
    fn r(&self, x: f32, y: f32, w: f32, h: f32) -> Rect {
        let at = |v: f32| (v * self.s).round() as i32;
        Rect::new(at(x), at(y), at(x + w) - at(x), at(y + h) - at(y))
    }

    fn fill(&mut self, x: f32, y: f32, w: f32, h: f32, c: u32) {
        let r = self.r(x, y, w, h);
        self.cv.fill(r, Color::rgb(c));
    }

    fn card(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, c: u32) {
        let r = self.r(x, y, w, h);
        self.cv.squircle(r, radius * self.s, Color::rgb(c));
    }

    fn say(&mut self, face: Face, px: f32, s: &str, x: f32, y: f32, c: u32) -> f32 {
        let f = Font::new(face, px * self.s);
        text::draw(&mut self.cv, f, s, (x * self.s) as i32, (y * self.s) as i32, Color::rgb(c));
        text::width(f, s) as f32 / self.s
    }
}

/// A picture of `w` by `h` units, drawn at `s` pixels each.
fn page(w: f32, h: f32, s: f32, back: u32, f: impl FnOnce(&mut Sheet)) -> Bitmap {
    let mut b = Bitmap::new((w * s) as i32, (h * s) as i32, Color::rgb(back).0);
    f(&mut Sheet { cv: Canvas::new(&mut b), s });
    b
}

/// The week of a café that does not exist.
fn report(s: f32) -> Bitmap {
    page(1200.0, 720.0, s, 0xF6_F2EC, |p| {
        p.say(Face::Display, 34.0, "Café Lumen", 44.0, 30.0, INK);
        p.say(Face::Regular, 17.0, "Weekly report, 14 to 20 December", 46.0, 76.0, SOFT);
        let cards = [("Revenue", "€8,420", "+12%"), ("Orders", "1,204", "+9%"), ("Average order", "€6.99", "+3%"), ("New regulars", "38", "+15%")];
        for (i, (name, value, change)) in cards.into_iter().enumerate() {
            let x = 44.0 + i as f32 * 284.0;
            p.card(x, 118.0, 264.0, 112.0, 18.0, 0xFF_FFFF);
            p.say(Face::Regular, 15.0, name, x + 20.0, 134.0, SOFT);
            let w = p.say(Face::Display, 34.0, value, x + 20.0, 164.0, INK);
            p.say(Face::Strong, 15.0, change, x + 32.0 + w, 182.0, 0x3C_8D5A);
        }
        p.card(44.0, 250.0, 690.0, 430.0, 18.0, 0xFF_FFFF);
        p.say(Face::Strong, 18.0, "Revenue by day", 68.0, 270.0, INK);
        for i in 0..4 {
            p.fill(68.0, 330.0 + i as f32 * 95.0, 642.0, 1.0, 0xEC_E6DE);
        }
        let days = [("Mon", 920), ("Tue", 980), ("Wed", 1010), ("Thu", 1080), ("Fri", 1290), ("Sat", 1890), ("Sun", 1250)];
        for (i, (day, v)) in days.into_iter().enumerate() {
            let (x, h) = (86.0 + i as f32 * 91.0, v as f32 * 0.142);
            p.card(x, 615.0 - h, 56.0, h, 9.0, if day == "Sat" { COFFEE } else { 0xDC_BFA6 });
            p.say(Face::Regular, 14.0, day, x + 14.0, 628.0, SOFT);
            p.say(Face::Strong, 13.0, &format!("€{v}"), x + 8.0, 592.0 - h, if day == "Sat" { COFFEE } else { SOFT });
        }
        p.card(754.0, 250.0, 402.0, 205.0, 18.0, 0xFF_FFFF);
        p.say(Face::Strong, 18.0, "Loyalty cards", 778.0, 270.0, INK);
        for (i, (name, mail)) in [("Mira Okafor", "mira@example.com"), ("Jonas Lind", "jonas@example.com"), ("Aiko Tanaka", "aiko@example.com")].into_iter().enumerate() {
            let y = 312.0 + i as f32 * 44.0;
            p.card(778.0, y, 30.0, 30.0, 14.0, [0xE8_B26A, 0x8F_B3A0, 0xC7_9BB5][i]);
            p.say(Face::Regular, 16.0, name, 822.0, y + 4.0, INK);
            p.say(Face::Regular, 14.0, mail, 966.0, y + 6.0, SOFT);
        }
        p.card(754.0, 475.0, 402.0, 205.0, 18.0, 0xFF_FFFF);
        p.say(Face::Strong, 18.0, "Best sellers", 778.0, 495.0, INK);
        for (i, (name, n)) in [("Flat white", 412), ("Cinnamon bun", 268), ("Filter coffee", 231)].into_iter().enumerate() {
            let y = 538.0 + i as f32 * 44.0;
            p.say(Face::Regular, 16.0, name, 778.0, y, INK);
            p.card(910.0, y + 5.0, 180.0, 12.0, 6.0, 0xF1_EAE2);
            p.card(910.0, y + 5.0, 180.0 * n as f32 / 412.0, 12.0, 6.0, COFFEE);
            p.say(Face::Strong, 15.0, &n.to_string(), 1106.0, y, INK);
        }
    })
}

/// Hills in the evening.
fn landscape(w: i32, h: i32) -> Bitmap {
    let mut b = Bitmap::new(w, h, 0);
    let (fw, fh) = (w as f32, h as f32);
    let hills = [(0.58, 0.10, 1.7, 0x7E_6A9C), (0.68, 0.08, 2.9, 0x5A_4C82), (0.80, 0.07, 2.2, 0x37_3363), (0.91, 0.05, 3.7, 0x1C_1F42)];
    for y in 0..h {
        for x in 0..w {
            let (u, v) = (x as f32 / fw, y as f32 / fh);
            let mut c = Color::rgb(0x3D_4E8F).mix(Color::rgb(0xF2_9A72), (v * 1.7).min(1.0)).mix(Color::rgb(0xFF_DDA0), ((v - 0.35) * 2.4).clamp(0.0, 0.8));
            let sun = ((x as f32 - fw * 0.66).hypot(y as f32 - fh * 0.42) / fh - 0.075) * fh;
            c = c.mix(Color::rgb(0xFF_F3D6), (0.32 - sun / fh).clamp(0.0, 0.3)).mix(Color::rgb(0xFF_F8E8), (0.5 - sun).clamp(0.0, 1.0));
            for (i, (at, rise, often, tint)) in hills.into_iter().enumerate() {
                let i = i as f32;
                let top = at - rise * ((u * often * 3.1 + i * 1.9).sin() * 0.6 + (u * often * 7.3 + i).sin() * 0.25 + (u * often * 17.0).sin() * 0.06);
                c = c.mix(Color::rgb(tint), ((v - top) * fh + 0.5).clamp(0.0, 1.0));
            }
            b.px[(y * w + x) as usize] = c.0;
        }
    }
    b
}

fn code(s: f32) -> Bitmap {
    const LINES: [&[(&str, u32)]; 13] = [
        &[("/// Turns a drag in any direction into a rectangle.", 0x7F_8A78)],
        &[("pub fn ", 0xC7_92EA), ("from_corners", 0x82_AAFF), ("(a: Point, b: Point) -> Rect {", 0xD6_DEEB)],
        &[("    let ", 0xC7_92EA), ("(x, y) = (a.x.", 0xD6_DEEB), ("min", 0x82_AAFF), ("(b.x), a.y.", 0xD6_DEEB), ("min", 0x82_AAFF), ("(b.y));", 0xD6_DEEB)],
        &[("    let ", 0xC7_92EA), ("(w, h) = (a.x - b.x, a.y - b.y);", 0xD6_DEEB)],
        &[("    Rect", 0xFF_CB6B), (" { x, y, w: w.", 0xD6_DEEB), ("abs", 0x82_AAFF), ("(), h: h.", 0xD6_DEEB), ("abs", 0x82_AAFF), ("() }", 0xD6_DEEB)],
        &[("}", 0xD6_DEEB)],
        &[],
        &[("#[test]", 0xFF_CB6B)],
        &[("fn ", 0xC7_92EA), ("any_direction_works", 0x82_AAFF), ("() {", 0xD6_DEEB)],
        &[("    let ", 0xC7_92EA), ("r = ", 0xD6_DEEB), ("from_corners", 0x82_AAFF), ("((", 0xD6_DEEB), ("90", 0xF7_8C6C), (", ", 0xD6_DEEB), ("80", 0xF7_8C6C), ("), (", 0xD6_DEEB), ("10", 0xF7_8C6C), (", ", 0xD6_DEEB), ("20", 0xF7_8C6C), ("));", 0xD6_DEEB)],
        &[("    assert_eq!", 0x82_AAFF), ("(r, Rect::", 0xD6_DEEB), ("new", 0x82_AAFF), ("(", 0xD6_DEEB), ("10", 0xF7_8C6C), (", ", 0xD6_DEEB), ("20", 0xF7_8C6C), (", ", 0xD6_DEEB), ("80", 0xF7_8C6C), (", ", 0xD6_DEEB), ("60", 0xF7_8C6C), ("));", 0xD6_DEEB)],
        &[("}", 0xD6_DEEB)],
        &[],
    ];
    page(760.0, 460.0, s, 0x1B_1F2B, |p| {
        p.fill(0.0, 0.0, 760.0, 40.0, 0x15_1822);
        p.fill(0.0, 0.0, 150.0, 40.0, 0x1B_1F2B);
        p.say(Face::Regular, 15.0, "rect.rs", 48.0, 9.0, 0xD6_DEEB);
        for (i, line) in LINES.into_iter().enumerate() {
            let y = 60.0 + i as f32 * 29.0;
            p.say(Face::Mono, 16.0, &format!("{:>2}", i + 1), 20.0, y, 0x4B_5266);
            let mut x = 62.0;
            for (part, c) in line {
                x += p.say(Face::Mono, 16.0, part, x, y, *c);
            }
        }
    })
}

fn article(s: f32, tall: bool) -> Bitmap {
    let h = if tall { 1500.0 } else { 700.0 };
    page(1100.0, h, s, 0xFF_FFFF, |p| {
        let r = p.r(0.0, 0.0, 1100.0, 300.0);
        p.cv.blit_scaled(&landscape(r.w, r.h), r);
        p.say(Face::Display, 46.0, "Three days in the hills", 160.0, 330.0, INK);
        p.say(Face::Regular, 18.0, "A slow walk from hut to hut, and what to pack for it", 162.0, 392.0, SOFT);
        let f = Font::new(Face::Regular, 21.0 * p.s);
        let words = "The path starts behind the old station and climbs through beech woods for an hour. After that the trees \
            thin out, the wind picks up, and you can see the whole valley. Bring water, because the first spring \
            is at the second hut. Bring a hat, because there is no shade after noon. The hut serves soup until eight. ";
        for (i, line) in text::wrap(f, &words.repeat(4), (780.0 * p.s) as i32).iter().enumerate() {
            let y = 446.0 + i as f32 * 34.0 + (i / 5) as f32 * 18.0;
            if y < h - 50.0 {
                text::draw(&mut p.cv, f, line, (160.0 * p.s) as i32, (y * p.s) as i32, Color::rgb(0x4A_423D));
            }
        }
    })
}

fn board(s: f32) -> Bitmap {
    page(1100.0, 660.0, s, 0xEE_F1F6, |p| {
        p.say(Face::Display, 32.0, "Garden show", 40.0, 28.0, 0x23_2A3A);
        let columns: [(&str, u32, &[&str]); 3] = [
            ("To do", 0x8A_94A8, &["Print the plant labels", "Ask Ines about the tent", "Order more twine"]),
            ("Doing", 0x3E_7BD6, &["Paint the entrance sign", "Plan the stalls"]),
            ("Done", 0x3C_9A62, &["Book the hall", "Choose the date", "Send the invitations", "Find a band"]),
        ];
        for (i, (name, tint, cards)) in columns.into_iter().enumerate() {
            let x = 40.0 + i as f32 * 346.0;
            p.card(x, 96.0, 326.0, 530.0, 18.0, 0xE1_E6EE);
            p.card(x + 20.0, 118.0, 12.0, 12.0, 6.0, tint);
            p.say(Face::Strong, 17.0, name, x + 42.0, 112.0, 0x23_2A3A);
            for (j, card) in cards.iter().enumerate() {
                let y = 152.0 + j as f32 * 96.0;
                p.card(x + 14.0, y, 298.0, 82.0, 13.0, 0xFF_FFFF);
                p.say(Face::Regular, 17.0, card, x + 32.0, y + 14.0, 0x23_2A3A);
                p.card(x + 32.0, y + 50.0, 62.0 + (j * 23 % 40) as f32, 14.0, 7.0, Color::rgb(tint).mix(Color::WHITE, 0.6).0 & 0xFF_FFFF);
            }
        }
    })
}

fn map(s: f32) -> Bitmap {
    page(1000.0, 620.0, s, 0xF1_EDE4, |p| {
        let k = p.s;
        let at = |pts: &[(f32, f32)]| -> Vec<(f32, f32)> { pts.iter().map(|q| (q.0 * k, q.1 * k)).collect() };
        p.card(90.0, 70.0, 260.0, 190.0, 40.0, 0xC9_E2B8);
        p.card(640.0, 380.0, 300.0, 180.0, 50.0, 0xC9_E2B8);
        let river = at(&[(-20.0, 420.0), (180.0, 380.0), (330.0, 440.0), (520.0, 400.0), (640.0, 260.0), (820.0, 200.0), (1020.0, 220.0)]);
        p.cv.polyline(&river, 46.0 * k, Color::rgb(0xA9_D3EA));
        let roads: [&[(f32, f32)]; 6] = [
            &[(0.0, 300.0), (400.0, 290.0), (1000.0, 330.0)], &[(430.0, 0.0), (450.0, 320.0), (400.0, 620.0)],
            &[(700.0, 0.0), (690.0, 300.0), (760.0, 620.0)], &[(0.0, 540.0), (420.0, 520.0), (1000.0, 590.0)],
            &[(180.0, 0.0), (200.0, 620.0)], &[(440.0, 120.0), (1000.0, 90.0)],
        ];
        for (width, c) in [(17.0, 0xDD_D5C6), (13.0, 0xFF_FFFF)] {
            roads.iter().for_each(|r| p.cv.polyline(&at(r), width * k, Color::rgb(c)));
        }
        let walk = at(&[(200.0, 536.0), (196.0, 296.0), (446.0, 292.0), (450.0, 122.0), (694.0, 108.0)]);
        p.cv.polyline(&walk, 7.0 * k, Color::rgb(0x2F_7DE1));
        p.cv.circle((694.0 * k, 108.0 * k), 15.0 * k, Color::rgb(0xE5_4B3C));
        p.cv.circle((694.0 * k, 108.0 * k), 6.0 * k, Color::WHITE);
        p.say(Face::Strong, 18.0, "North Park", 172.0, 152.0, 0x4F_7A45);
        p.say(Face::Strong, 18.0, "Museum", 716.0, 78.0, INK);
        p.say(Face::Regular, 15.0, "2.4 km, 31 min", 246.0, 262.0, 0x2F_7DE1);
    })
}

fn terminal(s: f32) -> Bitmap {
    page(820.0, 500.0, s, 0x10_1216, |p| {
        let lines = [
            ("> cargo build --release", 0xF2_F2F2), ("   Compiling perfectpix", 0x7F_D48A), ("    Finished `release` profile [optimized]", 0x7F_D48A),
            ("", 0), ("> cargo test", 0xF2_F2F2), ("test codec::png::tests::round_trip ... ok", 0xB9_BEC8), ("test hotkey::tests::labels ... ok", 0xB9_BEC8),
            ("test qr::tests::reads_what_it_writes ... ok", 0xB9_BEC8), ("test stitch::tests::finds_the_overlap ... ok", 0xB9_BEC8), ("", 0),
            ("test result: ok. 0 failed", 0x7F_D48A), (">", 0xF2_F2F2),
        ];
        for (i, (line, c)) in lines.into_iter().enumerate() {
            p.say(Face::Mono, 17.0, line, 28.0, 26.0 + i as f32 * 37.0, c);
        }
    })
}

fn palette(s: f32) -> Bitmap {
    page(900.0, 560.0, s, 0xFA_FAF8, |p| {
        p.say(Face::Display, 30.0, "Autumn poster", 40.0, 28.0, INK);
        let colors = [0x2E_3A4E, 0x5B_7B7A, 0xA9_B18F, 0xE9_C46A, 0xE7_8F4F, 0xC4_4536, 0x77_2F3B, 0xF1_E4CF];
        for (i, c) in colors.into_iter().enumerate() {
            let (x, y) = (40.0 + (i % 4) as f32 * 208.0, 96.0 + (i / 4) as f32 * 222.0);
            p.card(x, y, 192.0, 160.0, 22.0, c);
            p.say(Face::Mono, 16.0, &Color::rgb(c).hex(), x + 6.0, y + 170.0, SOFT);
        }
    })
}

// ---- Around them ----

/// A wallpaper of soft light.
fn wallpaper(w: i32, h: i32, dark: bool) -> Bitmap {
    let mut b = Bitmap::new(w, h, 0);
    let (from, to, third) = if dark { (0x12_2450, 0x5B_2F8E, 0x2B_7C9E) } else { (0x8C_C8F2, 0xF2_A6BE, 0xFF_E2A8) };
    let (from, to, third) = (Color::rgb(from), Color::rgb(to), Color::rgb(third));
    for y in 0..h {
        for x in 0..w {
            let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
            let a = (u * 2.6 + (v * 2.2).sin() * 1.3).sin() * 0.5 + 0.5;
            let c = (v * 2.4 - (u * 2.0).cos() * 1.2).cos() * 0.5 + 0.5;
            b.px[(y * w + x) as usize] = from.mix(to, a).mix(third, c * c * 0.7).0;
        }
    }
    b
}

fn frames<V: View>(host: &mut Host<V>, size: (f32, f32), scale: f32, events: Vec<Event>) -> Bitmap {
    host.input.frame.active = true;
    let mut buf = Bitmap::new((size.0 * scale) as i32, (size.1 * scale) as i32, 0);
    host.feed(Event::Resize, NONE);
    host.frame(&mut buf, scale, 0);
    for e in events {
        host.feed(e, NONE);
        host.frame(&mut buf, scale, 0);
        host.frame(&mut buf, scale, 0);
    }
    buf
}

/// A window on the wallpaper, the way Windows shows it.
fn window_shot<V: View>(name: &str, view: V, size: (f32, f32), th: Pick, events: Vec<Event>) {
    const AROUND: f32 = 44.0;
    let t = th();
    let buf = frames(&mut Host::new(view, th), size, SCALE, events);
    let m = (AROUND * SCALE) as i32;
    let mut b = wallpaper(buf.w + 2 * m, buf.h + 2 * m, t.dark);
    let r = Rect::new(m, m, buf.w, buf.h);
    // Windows blurs the wallpaper behind the glass, and this one has nothing to blur.
    let mut glass = Bitmap::new(r.w, r.h, 0);
    Canvas::new(&mut glass).blit(&b, -m, -m);
    let mist = Color::rgb(if t.dark { 0x30_3034 } else { 0xE2_E2E4 });
    glass.px.iter_mut().for_each(|p| *p = Color(*p).mix(mist, if t.dark { 0.5 } else { 0.42 }).0);
    let mut cv = Canvas::new(&mut glass);
    cv.paint(&buf, 0, 0);
    let mut cv = Canvas::new(&mut b);
    cv.squircle_shadow(r, 9.0 * SCALE, 34.0 * SCALE, (12.0 * SCALE) as i32, Color::BLACK.alpha(if t.dark { 130 } else { 80 }));
    cv.inlay(glass, r, 9.0 * SCALE);
    cv.squircle_stroke(r, 9.0 * SCALE, 1.0, if t.dark { Color::WHITE.alpha(40) } else { Color::BLACK.alpha(36) });
    write(name, &b);
}

/// Paints a floating panel onto `b`.
fn float<V: View>(b: &mut Bitmap, view: V, th: Pick, r: Rect, radius: f32, scale: f32) {
    let behind = Behind::still(b.clone(), (r.x, r.y), radius);
    let mut host = Host { behind: Some(behind), ..Host::new(view, th) };
    let buf = frames(&mut host, (r.w as f32 / scale, r.h as f32 / scale), scale, vec![]);
    if let Some(p) = &host.behind {
        let shadow = p.shadow(buf.rect(), &th(), scale);
        let d = (shadow.w - buf.w) / 2;
        Canvas::new(b).paint(&shadow, r.x - d, r.y - d);
    }
    Canvas::new(b).paint(&buf, r.x, r.y);
}

/// A desk with two windows on it, and where they are.
fn desk(s: f32, dark: bool) -> (Bitmap, [Rect; 2]) {
    let px = |v: f32| (v * s).round() as i32;
    let mut b = wallpaper(px(1200.0), px(675.0), dark);
    let mut put = |x: f32, y: f32, inside: Bitmap, title: &str, bar: u32, ink: u32| {
        let r = Rect::new(px(x), px(y), inside.w, inside.h + px(32.0));
        let mut w = Bitmap::new(r.w, r.h, Color::rgb(bar).0);
        let mut cv = Canvas::new(&mut w);
        cv.blit(&inside, 0, px(32.0));
        text::draw(&mut cv, Font::new(Face::Regular, 13.0 * s), title, px(14.0), px(7.0), Color::rgb(ink));
        for (i, c) in [0xE5_5B4F, 0xE9_B949, 0x5B_B974].into_iter().enumerate() {
            cv.circle((r.w as f32 - (18.0 + i as f32 * 20.0) * s, 16.0 * s), 5.5 * s, Color::rgb(c));
        }
        let mut cv = Canvas::new(&mut b);
        cv.squircle_shadow(r, 10.0 * s, 26.0 * s, px(9.0), Color::BLACK.alpha(110));
        cv.inlay(w, r, 10.0 * s);
        r
    };
    let back = put(560.0, 54.0, code(s * 0.76), "rect.rs", 0x15_1822, 0xD6_DEEB);
    let front = put(56.0, 128.0, report(s * 0.62), "Weekly report", 0xFF_FFFF, INK);
    (b, [front, back])
}

fn annotated() -> Editor {
    const K: f32 = 1.3;
    let mut e = Editor::new(Arc::new(report(K)), Some(r"C:\Weekly report.png".into()));
    let red = Color::rgb(0xFF_3B30);
    let mut add = |shape, color, size: f32| e.doc.marks.push(Mark { shape, color, size: size * K });
    let at = |x: f32, y: f32| (x * K, y * K);
    add(Shape::Box { kind: BoxKind::Pixelate, a: at(962.0, 312.0), b: at(1112.0, 432.0) }, red, 6.5);
    add(Shape::Box { kind: BoxKind::Rectangle, a: at(526.0, 316.0), b: at(612.0, 654.0) }, red, 5.0);
    add(Shape::Line { arrow: true, a: at(372.0, 392.0), b: at(516.0, 372.0) }, red, 6.5);
    add(Shape::Text { at: at(150.0, 372.0), text: "Live music!".into() }, red, 6.5);
    add(Shape::Stroke { marker: true, pts: vec![at(778.0, 549.0), at(872.0, 549.0)] }, Color::rgb(0xFF_CF3F), 6.5);
    for (n, x, y) in [(1, 300.0, 128.0), (2, 1148.0, 482.0)] {
        add(Shape::Step { at: at(x, y), n }, Color::rgb(0x1E_88F0), 6.5);
    }
    e
}

/// The arrow of the mouse, with its tip at (x, y).
fn pointer(b: &mut Bitmap, x: f32, y: f32, s: f32) {
    let at = |pts: &[(f32, f32)]| -> Vec<(f32, f32)> { pts.iter().map(|p| (x + p.0 * s, y + p.1 * s)).collect() };
    let mut cv = Canvas::new(b);
    for (c, grow) in [(Color::BLACK, 2.4), (Color::WHITE, 0.0)] {
        let shape = at(&[(0.0, 0.0), (0.0, 17.0), (4.6, 12.8), (12.0, 12.0)]);
        let tail = at(&[(4.0, 11.5), (7.6, 19.5)]);
        if grow > 0.0 {
            cv.polyline(&[&shape[..], &shape[..1]].concat(), grow * s, c);
            cv.line(tail[0], tail[1], (3.0 + grow) * s, c);
        }
        cv.convex(&shape[..3], c);
        cv.convex(&[shape[0], shape[2], shape[3]], c);
        cv.line(tail[0], tail[1], 3.0 * s, c);
    }
}

fn overlay(shot: &Arc<Bitmap>, windows: &[Rect], at: (i32, i32), scale: f32, mode: Mode) -> Overlay {
    let area = shot.rect();
    let windows = windows.iter().enumerate().map(|(i, &rect)| OpenWindow { hwnd: i as HWND + 1, rect }).collect();
    Overlay::new(mode, shot.clone(), (0, 0), windows, vec![Monitor { rect: area, work: area, scale }], true, at)
}

/// Choosing a region and what follows, as a short film.
fn film() {
    const FPS: u64 = 20;
    let (shot, windows) = desk(0.8, true);
    let (w, h) = (shot.w, shot.h);
    let shot = Arc::new(shot);
    let file = std::fs::File::create(format!("{FOLDER}/region.gif")).unwrap();
    let mut gif = Gif::new(std::io::BufWriter::new(file), w, h).unwrap();
    let mut n = 0;
    let mut show = |b: &Bitmap| {
        gif.frame(&b.px, n * 100 / FPS).unwrap();
        n += 1;
    };
    let glide = |a: (f32, f32), b: (f32, f32), t: f32| {
        let t = t * t * (3.0 - 2.0 * t);
        (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)
    };
    // From the code, over the report, to the corners of its chart.
    let report = windows[0];
    let on = |x: f32, y: f32| (report.x as f32 + x * 0.496, report.y as f32 + 25.6 + y * 0.496);
    let (start, from, to) = ((w as f32 * 0.80, h as f32 * 0.40), on(36.0, 242.0), on(742.0, 688.0));
    for _ in 0..12 {
        let mut b = (*shot).clone();
        pointer(&mut b, start.0, start.1, 0.9);
        show(&b);
    }
    let whole = |p: (f32, f32)| (p.0 as i32, p.1 as i32);
    let mut o = overlay(&shot, &windows, whole(start), 0.8, Mode::Region);
    let mut b = Bitmap::new(w, h, 0);
    let mut step = |o: &mut Overlay, e: Option<Event>| {
        if let Some(e) = e {
            o.handle(e, NONE, false);
        }
        o.draw(&mut b, true);
        show(&b);
    };
    (0..12).for_each(|_| step(&mut o, None));
    let mut go = |o: &mut Overlay, a, b, frames: i32| {
        for i in 1..=frames {
            let (x, y) = whole(glide(a, b, i as f32 / frames as f32));
            step(o, Some(Event::Move { x, y }));
        }
    };
    go(&mut o, start, from, 22);
    go(&mut o, from, from, 5);
    let (x, y) = whole(from);
    o.handle(Event::Down { button: Button::Left, x, y, double: false }, NONE, false);
    go(&mut o, from, to, 30);
    go(&mut o, to, to, 8);
    let chosen = o.selection().unwrap();
    let mut part = Bitmap::new(chosen.w, chosen.h, 0);
    Canvas::new(&mut part).blit(&shot, -chosen.x, -chosen.y);
    let thumb = part.thumbnail(THUMB_W, THUMB_H);
    let path = PathBuf::from(r"C:\2026-12-20_18-04-31.png");
    let toast = Toast::capture(Arc::new(part), thumb, Some(Ok(path)), Some(true), (0, 0));
    let mut last = (*shot).clone();
    let at = Rect::new(w - 320 - 13, h - 93 - 13, 320, 93);
    float(&mut last, toast, THEMES[0].1, at, 24.0, 0.8);
    pointer(&mut last, to.0, to.1, 0.9);
    show(&last);
    gif.finish((n + 48) * 100 / FPS).unwrap();
}

#[test]
#[ignore = "writes the pictures of the README"]
fn draw_for_readme() {
    let dir = std::env::temp_dir().join(format!("perfectpix-readme-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::create_dir_all(FOLDER).unwrap();
    init(dir.clone());
    with(|a| {
        a.settings = Settings { folder: r"C:\Users\You\Pictures\PerfectPix".into(), ..Default::default() };
        a.settings.hotkeys[Action::Record as usize] = a.settings.hotkeys[Action::Record as usize].or(Some(Hotkey::new(false, true, false, VK_SNAPSHOT)));
        a.autostart = true;
        a.update = Update::Current;
    });
    let taken = [
        ("2026-12-17_08-15-40.png", palette(1.0)), ("2026-12-17_16-22-09.png", terminal(1.0)), ("2026-12-18_09-41-12.png", board(1.0)),
        ("2026-12-18_12-05-33.png", article(1.0, true)), ("2026-12-18_19-30-27.png", map(1.0)), ("2026-12-19_10-12-58.png", code(1.0)),
        ("2026-12-19_21-47-03.png", article(1.0, false)), ("2026-12-20_17-55-16.mp4", landscape(1280, 720)), ("2026-12-20_18-04-31.png", report(1.0)),
    ];
    for (name, b) in taken {
        let path = dir.join(name);
        std::fs::write(&path, b"x").unwrap();
        let n: Vec<u16> = name.split(['-', '_', '.']).filter_map(|p| p.parse().ok()).collect();
        let time = sys::Time { year: n[0], month: n[1], day: n[2], weekday: 0, hour: n[3], minute: n[4], second: n[5], ms: 0 };
        with(|a| a.history.add(time, (b.w, b.h), path, b.thumbnail(THUMB_W, THUMB_H)));
    }
    write("icon", &crate::gfx::icons::app_icon(256));
    film();
    for (t, th) in THEMES {
        let main = (960.0, 640.0);
        window_shot(&format!("capture-{t}"), MainView::new(Page::Capture), (960.0, 760.0), th, vec![]);
        window_shot(&format!("history-{t}"), MainView::new(Page::History), (960.0, 760.0), th, vec![]);
        window_shot(&format!("hotkeys-{t}"), MainView::new(Page::Hotkeys), main, th, vec![]);
        window_shot(&format!("settings-{t}"), MainView::new(Page::Settings), main, th, vec![Event::Key { vk: VK_END }]);
        let mut qr = MainView::new(Page::Code);
        qr.code_text = "https://github.com/LunoviaVR/PerfectPix".into();
        window_shot(&format!("qr-{t}"), qr, main, th, vec![]);

        let mut e = annotated();
        let mut flat = std::mem::take(&mut e.flat);
        let all = flat.rect();
        e.doc.compose(&mut flat, all);
        e.flat = flat;
        window_shot(&format!("editor-{t}"), e, (1100.0, 780.0), th, vec![]);

        let mut e = Editor::new(Arc::new(code(1.6)), Some(r"C:\rect.png".into()));
        let backdrop = if t == "dark" { 4 } else { 3 };
        e.doc.set_effects(Effects { padding: 90, corners: 26, shadow: 60, backdrop, ..Default::default() });
        e.flat = (*e.doc.base).clone();
        let all = e.flat.rect();
        e.doc.compose(&mut e.flat, all);
        e.panel = true;
        window_shot(&format!("effects-{t}"), e, (1100.0, 700.0), th, vec![]);

        // Panels: a recording, a capture, a color and a link.
        let mut b = wallpaper(1440, 540, t == "dark");
        let image = Arc::new(report(1.0));
        let mut put = |x: i32, y: i32, (w, h): (f32, f32), radius: f32, view: &mut dyn FnMut(&mut Bitmap, Rect, f32)| {
            view(&mut b, Rect::new(x, y, (w * SCALE) as i32, (h * SCALE) as i32), radius)
        };
        let saved = Some(Ok(PathBuf::from(r"C:\2026-12-20_18-04-31.png")));
        put(80, 70, (400.0, 116.0), 24.0, &mut |b, r, q| {
            let toast = Toast::capture(image.clone(), image.thumbnail(THUMB_W, THUMB_H), saved.clone(), Some(true), (0, 0));
            float(b, toast, th, r, q, SCALE)
        });
        put(760, 70, (400.0, 116.0), 24.0, &mut |b, r, q| {
            float(b, Toast::read(Reading::Code, "https://github.com/LunoviaVR/PerfectPix"), th, r, q, SCALE)
        });
        put(80, 340, (400.0, 76.0), 24.0, &mut |b, r, q| float(b, Toast::color(Color::rgb(0xE7_8F4F)), th, r, q, SCALE));
        put(760, 340, job::Bar::SIZE, job::Bar::RADIUS, &mut |b, r, q| float(b, job::Bar::sample(job::Kind::Recording, 83, 0), th, r, q, SCALE));
        write(&format!("panels-{t}"), &b);
    }
    let (shot, windows) = desk(1.35, true);
    let shot = Arc::new(shot);
    let mut o = overlay(&shot, &windows, (528, 506), 1.35, Mode::Ruler);
    o.handle(Event::Down { button: Button::Left, x: 528, y: 506, double: false }, NONE, false);
    o.handle(Event::Move { x: 575, y: 731 }, NONE, false);
    let mut b = Bitmap::new(shot.w, shot.h, 0);
    o.draw(&mut b, true);
    write("ruler", &b);
    std::fs::remove_dir_all(dir).unwrap();
}
