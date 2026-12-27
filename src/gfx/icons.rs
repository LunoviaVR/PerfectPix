//! Every icon in the app, drawn as strokes on a 24-unit grid.

use super::bitmap::{Bitmap, Rect};
use super::canvas::{Canvas, Color, Pt};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Region,
    Window,
    Monitor,
    Screens,
    Repeat,
    Picker,
    Camera,
    History,
    Sliders,
    Select,
    Rectangle,
    Ellipse,
    Line,
    Arrow,
    Pen,
    Marker,
    Text,
    Step,
    Blur,
    Pixelate,
    Crop,
    Undo,
    Redo,
    Copy,
    Save,
    Folder,
    Pin,
    Trash,
    Close,
    Link,
    Power,
    Warning,
    Record,
    Play,
    Scroll,
    Lines,
    Code,
    Ruler,
    Effects,
    TurnLeft,
    TurnRight,
    Mirror,
    Flip,
}

/// Points along a circular arc, angles in degrees clockwise from the right.
fn arc(cx: f32, cy: f32, r: f32, from: f32, to: f32) -> Vec<Pt> {
    let n = (((to - from).abs() / 12.0).ceil() as usize).max(2);
    (0..=n)
        .map(|i| {
            let a = (from + (to - from) * i as f32 / n as f32).to_radians();
            (cx + r * a.cos(), cy + r * a.sin())
        })
        .collect()
}

/// Draws `icon` centred in `r`, `size` pixels across.
pub fn draw(cv: &mut Canvas, icon: Icon, r: Rect, size: f32, c: Color) {
    let k = size / 24.0;
    let ox = r.x as f32 + (r.w as f32 - size) / 2.0;
    let oy = r.y as f32 + (r.h as f32 - size) / 2.0;
    let t = (1.7 * k).max(1.1);
    let m = |(x, y): Pt| (ox + x * k, oy + y * k);
    let mut path = |pts: &[Pt]| {
        let v: Vec<Pt> = pts.iter().map(|&p| m(p)).collect();
        cv.polyline(&v, t, c);
    };
    let rect = |x0: f32, y0: f32, x1: f32, y1: f32| [(x0, y0), (x1, y0), (x1, y1), (x0, y1), (x0, y0)];
    match icon {
        Icon::Region => {
            path(&[(4.0, 8.5), (4.0, 4.0), (8.5, 4.0)]);
            path(&[(15.5, 4.0), (20.0, 4.0), (20.0, 8.5)]);
            path(&[(20.0, 15.5), (20.0, 20.0), (15.5, 20.0)]);
            path(&[(8.5, 20.0), (4.0, 20.0), (4.0, 15.5)]);
            path(&[(12.0, 9.0), (12.0, 15.0)]);
            path(&[(9.0, 12.0), (15.0, 12.0)]);
        }
        Icon::Window => {
            path(&rect(3.5, 5.0, 20.5, 19.0));
            path(&[(3.5, 9.5), (20.5, 9.5)]);
            path(&[(6.6, 7.25), (6.7, 7.25)]);
        }
        Icon::Monitor => {
            path(&rect(3.0, 4.5, 21.0, 16.0));
            path(&[(12.0, 16.0), (12.0, 20.0)]);
            path(&[(8.0, 20.0), (16.0, 20.0)]);
        }
        Icon::Screens => {
            path(&rect(2.5, 7.0, 13.5, 16.0));
            path(&[(16.5, 7.0), (21.5, 7.0), (21.5, 16.0), (16.5, 16.0)]);
            path(&[(5.5, 19.5), (18.5, 19.5)]);
        }
        Icon::Repeat => {
            path(&arc(12.0, 12.0, 7.5, -50.0, 235.0));
            path(&[(17.2, 2.8), (17.0, 6.4), (20.6, 6.9)]);
        }
        Icon::Picker => {
            path(&[(13.0, 6.5), (17.5, 11.0)]);
            path(&[(14.5, 8.0), (5.0, 17.5), (4.5, 19.5), (6.5, 19.0), (16.0, 9.5)]);
            path(&[(15.5, 8.5), (18.6, 5.4)]);
            path(&[(17.6, 4.8), (19.2, 6.4)]);
        }
        Icon::Camera => {
            path(&[
                (3.5, 8.0), (7.5, 8.0), (9.3, 5.2), (14.7, 5.2), (16.5, 8.0), (20.5, 8.0),
                (20.5, 18.8), (3.5, 18.8), (3.5, 8.0),
            ]);
            path(&arc(12.0, 13.0, 3.3, 0.0, 360.0));
        }
        Icon::History => {
            path(&arc(12.0, 12.0, 8.2, 0.0, 360.0));
            path(&[(12.0, 7.3), (12.0, 12.2), (15.2, 14.2)]);
        }
        Icon::Sliders => {
            for (y, x) in [(6.5, 15.5), (12.0, 8.5), (17.5, 13.5)] {
                path(&[(3.5, y), (x - 2.2, y)]);
                path(&[(x + 2.2, y), (20.5, y)]);
                path(&arc(x, y, 2.2, 0.0, 360.0));
            }
        }
        Icon::Select => path(&[
            (6.0, 3.8), (6.0, 18.2), (9.9, 14.8), (12.4, 20.2), (14.8, 19.1), (12.4, 13.9),
            (17.6, 13.6), (6.0, 3.8),
        ]),
        Icon::Rectangle => path(&rect(4.0, 6.0, 20.0, 18.0)),
        Icon::Ellipse => {
            let pts: Vec<Pt> = arc(0.0, 0.0, 1.0, 0.0, 360.0)
                .iter()
                .map(|p| (12.0 + p.0 * 8.5, 12.0 + p.1 * 6.5))
                .collect();
            path(&pts);
        }
        Icon::Record => {
            path(&arc(12.0, 12.0, 8.2, 0.0, 360.0));
            path(&arc(12.0, 12.0, 2.6, 0.0, 360.0));
            path(&arc(12.0, 12.0, 1.0, 0.0, 360.0));
        }
        Icon::Play => path(&[(7.5, 4.8), (19.0, 12.0), (7.5, 19.2), (7.5, 4.8)]),
        Icon::Scroll => {
            path(&[(5.0, 8.5), (5.0, 3.5), (19.0, 3.5), (19.0, 8.5)]);
            path(&[(12.0, 7.5), (12.0, 20.0)]);
            path(&[(8.0, 16.2), (12.0, 20.4), (16.0, 16.2)]);
        }
        Icon::Lines => {
            path(&[(4.0, 8.0), (4.0, 4.0), (8.0, 4.0)]);
            path(&[(20.0, 16.0), (20.0, 20.0), (16.0, 20.0)]);
            path(&[(8.0, 9.0), (18.0, 9.0)]);
            path(&[(6.0, 12.5), (18.0, 12.5)]);
            path(&[(6.0, 16.0), (13.0, 16.0)]);
        }
        Icon::Code => {
            for (x, y) in [(4.0, 4.0), (14.0, 4.0), (4.0, 14.0)] {
                path(&rect(x, y, x + 6.0, y + 6.0));
            }
            path(&[(14.0, 14.0), (17.0, 14.0), (17.0, 17.0)]);
            path(&[(20.0, 14.0), (20.1, 14.0)]);
            path(&[(14.0, 17.5), (14.0, 20.0), (16.5, 20.0)]);
            path(&[(20.0, 17.5), (20.0, 20.0)]);
        }
        Icon::Ruler => {
            path(&rect(2.5, 8.0, 21.5, 16.0));
            for (x, y) in [(6.3, 11.0), (10.1, 12.5), (13.9, 11.0), (17.7, 12.5)] {
                path(&[(x, 8.0), (x, y)]);
            }
        }
        Icon::Effects => {
            path(&[(4.5, 19.5), (13.5, 10.5)]);
            path(&[(16.0, 3.0), (16.0, 8.0)]);
            path(&[(13.5, 5.5), (18.5, 5.5)]);
            path(&[(20.0, 11.0), (20.0, 14.0)]);
            path(&[(18.5, 12.5), (21.5, 12.5)]);
            path(&[(8.0, 4.5), (8.0, 7.5)]);
            path(&[(6.5, 6.0), (9.5, 6.0)]);
        }
        Icon::TurnLeft | Icon::TurnRight => {
            // A corner arrow over a sheet, drawn once and mirrored for the other way.
            let m = |x: f32| if icon == Icon::TurnRight { 24.0 - x } else { x };
            path(&[(m(9.0), 10.5), (m(20.0), 10.5), (m(20.0), 20.0), (m(9.0), 20.0), (m(9.0), 10.5)]);
            path(&[(m(16.0), 5.5), (m(8.5), 5.5), (m(5.0), 8.0), (m(5.0), 14.0)]);
            path(&[(m(2.3), 11.4), (m(5.0), 14.3), (m(7.7), 11.4)]);
        }
        Icon::Mirror => {
            path(&[(12.0, 3.5), (12.0, 20.5)]);
            path(&[(8.5, 7.0), (8.5, 17.5), (3.0, 17.5), (8.5, 7.0)]);
            path(&[(15.5, 7.0), (15.5, 17.5), (21.0, 17.5), (15.5, 7.0)]);
        }
        Icon::Flip => {
            path(&[(3.5, 12.0), (20.5, 12.0)]);
            path(&[(7.0, 8.5), (17.5, 8.5), (17.5, 3.0), (7.0, 8.5)]);
            path(&[(7.0, 15.5), (17.5, 15.5), (17.5, 21.0), (7.0, 15.5)]);
        }
        Icon::Line => path(&[(5.0, 19.0), (19.0, 5.0)]),
        Icon::Arrow => {
            path(&[(5.0, 19.0), (18.6, 5.4)]);
            path(&[(10.0, 5.0), (19.0, 5.0), (19.0, 14.0)]);
        }
        Icon::Pen => {
            path(&[(4.5, 19.5), (5.6, 15.2), (16.2, 4.6), (19.4, 7.8), (8.8, 18.4), (4.5, 19.5)]);
            path(&[(13.8, 7.0), (17.0, 10.2)]);
        }
        Icon::Marker => {
            path(&[(8.0, 11.5), (14.8, 4.7), (19.3, 9.2), (12.5, 16.0), (8.0, 11.5)]);
            path(&[(8.0, 11.5), (7.0, 14.5), (9.5, 17.0), (12.5, 16.0)]);
            path(&[(4.0, 20.2), (20.0, 20.2)]);
        }
        Icon::Text => {
            path(&[(5.0, 7.6), (5.0, 5.0), (19.0, 5.0), (19.0, 7.6)]);
            path(&[(12.0, 5.0), (12.0, 19.0)]);
            path(&[(9.3, 19.0), (14.7, 19.0)]);
        }
        Icon::Step => {
            path(&arc(12.0, 12.0, 8.2, 0.0, 360.0));
            path(&[(10.2, 9.6), (12.4, 8.0), (12.4, 16.0)]);
        }
        Icon::Blur => {
            path(&[(12.0, 3.6), (7.4, 9.8)]);
            path(&[(12.0, 3.6), (16.6, 9.8)]);
            path(&arc(12.0, 13.6, 5.95, -40.0, 220.0));
            path(&arc(12.0, 13.6, 2.7, 80.0, 170.0));
        }
        Icon::Pixelate => {
            // Checkerboard: outlines this small need only a line through them to be solid.
            for (x, y) in [(5.0, 5.0), (15.6, 5.0), (10.3, 10.3), (5.0, 15.6), (15.6, 15.6)] {
                path(&rect(x, y, x + 3.4, y + 3.4));
                path(&[(x, y + 1.7), (x + 3.4, y + 1.7)]);
            }
        }
        Icon::Crop => {
            path(&[(7.0, 3.0), (7.0, 17.0), (21.0, 17.0)]);
            path(&[(3.0, 7.0), (17.0, 7.0), (17.0, 21.0)]);
        }
        Icon::Undo => {
            path(&[(8.5, 4.8), (4.5, 8.8), (8.5, 12.8)]);
            path(&[(4.5, 8.8), (14.5, 8.8)]);
            path(&arc(14.5, 13.8, 5.0, -90.0, 90.0));
            path(&[(14.5, 18.8), (9.0, 18.8)]);
        }
        Icon::Redo => {
            path(&[(15.5, 4.8), (19.5, 8.8), (15.5, 12.8)]);
            path(&[(19.5, 8.8), (9.5, 8.8)]);
            path(&arc(9.5, 13.8, 5.0, 270.0, 90.0));
            path(&[(9.5, 18.8), (15.0, 18.8)]);
        }
        Icon::Copy => {
            path(&rect(8.5, 8.5, 20.0, 20.0));
            path(&[(5.5, 15.5), (4.0, 15.5), (4.0, 4.0), (15.5, 4.0), (15.5, 5.5)]);
        }
        Icon::Save => {
            path(&[(12.0, 3.8), (12.0, 15.0)]);
            path(&[(7.5, 10.6), (12.0, 15.1), (16.5, 10.6)]);
            path(&[(4.0, 15.5), (4.0, 20.0), (20.0, 20.0), (20.0, 15.5)]);
        }
        Icon::Folder => path(&[
            (3.5, 18.8), (3.5, 5.5), (9.5, 5.5), (11.6, 8.2), (20.5, 8.2), (20.5, 18.8), (3.5, 18.8),
        ]),
        Icon::Pin => {
            path(&[(8.5, 4.0), (15.5, 4.0)]);
            path(&[(9.5, 4.0), (9.5, 10.2), (6.5, 14.2), (17.5, 14.2), (14.5, 10.2), (14.5, 4.0)]);
            path(&[(12.0, 14.2), (12.0, 20.5)]);
        }
        Icon::Trash => {
            path(&[(4.5, 6.8), (19.5, 6.8)]);
            path(&[(9.0, 6.8), (9.0, 4.0), (15.0, 4.0), (15.0, 6.8)]);
            path(&[(6.4, 6.8), (7.2, 20.0), (16.8, 20.0), (17.6, 6.8)]);
            path(&[(10.3, 10.6), (10.5, 16.4)]);
            path(&[(13.7, 10.6), (13.5, 16.4)]);
        }
        Icon::Close => {
            path(&[(6.5, 6.5), (17.5, 17.5)]);
            path(&[(17.5, 6.5), (6.5, 17.5)]);
        }
        Icon::Link => {
            path(&[(10.0, 14.0), (14.0, 10.0)]);
            path(&[(11.2, 7.2), (13.9, 4.5), (19.5, 10.1), (16.8, 12.8)]);
            path(&[(12.8, 16.8), (10.1, 19.5), (4.5, 13.9), (7.2, 11.2)]);
        }
        Icon::Power => {
            path(&arc(12.0, 13.0, 7.2, -50.0, 230.0));
            path(&[(12.0, 3.8), (12.0, 11.5)]);
        }
        Icon::Warning => {
            path(&[(12.0, 4.0), (21.0, 19.5), (3.0, 19.5), (12.0, 4.0)]);
            path(&[(12.0, 10.0), (12.0, 13.8)]);
            path(&[(12.0, 16.6), (12.0, 16.7)]);
        }
    }
}

/// The app mark: viewfinder corners around one bright pixel, on a graphite tile.
pub fn app_icon(size: i32) -> Bitmap {
    let mut b = Bitmap::new(size, size, 0);
    let s = size as f32;
    let small = size < 32;
    let mut cv = Canvas::new(&mut b);
    let (tile, radius) = (Rect::new(0, 0, size, size), s * 0.2237);
    for y in 0..size {
        let c = Color::rgb(0x34_373E).mix(Color::rgb(0x17_181C), y as f32 / s);
        cv.with_clip(Rect::new(0, y, size, 1), |cv| cv.squircle(tile, radius, c));
    }
    if size >= 40 {
        cv.rim(tile, radius, (s / 90.0).max(1.0), |(_, y)| Color::WHITE.alpha((40.0 + 60.0 * (-y).max(0.0)) as u8));
    }
    let t = (s * if small { 0.1 } else { 0.075 }).max(1.0).round() as i32;
    let pad = (s * 0.2).round() as i32;
    let arm = (s * 0.2).round() as i32;
    let far = size - pad;
    let white = Color::rgb(0xF4_F5F7);
    for (x, y, dx, dy) in [(pad, pad, 0, 0), (far - arm, pad, 1, 0), (pad, far - arm, 0, 1), (far - arm, far - arm, 1, 1)] {
        cv.fill(Rect::new(x, y + dy * (arm - t), arm, t), white);
        cv.fill(Rect::new(x + dx * (arm - t), y, t, arm), white);
    }
    let mut dot = (s * if small { 0.25 } else { 0.22 }).round() as i32;
    dot += (dot ^ size) & 1; // same parity as the tile, so it can sit dead centre
    let o = (size - dot) / 2;
    cv.squircle(Rect::new(o, o, dot, dot), dot as f32 * if small { 0.12 } else { 0.28 }, Color::rgb(0xFF_CF3F));
    b
}
