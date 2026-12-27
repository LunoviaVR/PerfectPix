//! Colours and materials. Everything neutral is a tint of what is behind it; the one accent
//! is highlighter yellow, which always carries dark text so it stays readable everywhere.

use crate::gfx::{Color, Glass};

#[derive(Clone, Copy)]
pub struct Theme {
    pub dark: bool,
    /// Off when Windows is set to show no transparency.
    pub clear: bool,
    /// Off when Windows is set to show no animations.
    pub motion: bool,
    /// The window itself, over the blurred desktop that Windows puts behind it.
    pub bg: Color,
    /// The floating sidebar, which lets more of the desktop through.
    pub side: Color,
    /// Groups of settings, pictures and tiles. This and the next three are tints that work
    /// on every surface.
    pub card: Color,
    /// Controls, as they are, under the pointer, and pressed.
    pub fill: Color,
    pub hover: Color,
    pub held: Color,
    /// The chosen part of a segmented control.
    pub raised: Color,
    pub line: Color,
    pub text: Color,
    pub dim: Color,
    pub accent: Color,
    pub on_accent: Color,
    /// The accent as a thin line, where it has to stand out by itself.
    pub mark: Color,
    pub danger: Color,
    /// Marks keyboard focus; visible on every surface above.
    pub focus: Color,
    pub shadow: Color,
    /// Panels with text on them.
    pub glass: Glass,
    /// Small groups of buttons on top of a picture.
    pub thin: Glass,
}

pub const ACCENT: Color = Color::rgb(0xFF_CF3F);
pub const ON_ACCENT: Color = Color::rgb(0x1E_1A08);

const WHITE: Color = Color::WHITE;
const BLACK: Color = Color::BLACK;

pub const DARK: Theme = Theme {
    dark: true,
    clear: true,
    motion: true,
    bg: Color::rgb(0x18_1A1E).alpha(202),
    side: Color::rgb(0x22_242A).alpha(150),
    card: WHITE.alpha(14),
    fill: WHITE.alpha(22),
    hover: WHITE.alpha(36),
    held: WHITE.alpha(50),
    raised: WHITE.alpha(48),
    line: WHITE.alpha(28),
    text: Color::rgb(0xF5_F5F7),
    dim: Color::rgb(0xC9_CCD4),
    accent: ACCENT,
    on_accent: ON_ACCENT,
    mark: ACCENT,
    danger: Color::rgb(0xFF_B5AC),
    focus: WHITE,
    shadow: BLACK.alpha(120),
    glass: Glass { floor: 30.0, ceil: 60.0, chroma: 0.72, blur: 15.0, bend: 16.0, rim: 0.42 },
    thin: Glass { floor: 28.0, ceil: 80.0, chroma: 0.75, blur: 7.0, bend: 14.0, rim: 0.5 },
};

pub const LIGHT: Theme = Theme {
    dark: false,
    clear: true,
    motion: true,
    bg: Color::rgb(0xF5_F6F9).alpha(200),
    side: Color::rgb(0xFF_FFFF).alpha(168),
    card: WHITE.alpha(130),
    fill: BLACK.alpha(14),
    hover: BLACK.alpha(24),
    held: BLACK.alpha(36),
    raised: WHITE.alpha(240),
    line: BLACK.alpha(26),
    text: Color::rgb(0x1A_1B1F),
    dim: Color::rgb(0x46_4A52),
    accent: ACCENT,
    on_accent: ON_ACCENT,
    mark: Color::rgb(0x8F_5E00),
    danger: Color::rgb(0x9E_1C12),
    focus: Color::rgb(0x1A_1B1F),
    shadow: BLACK.alpha(70),
    glass: Glass { floor: 218.0, ceil: 250.0, chroma: 0.5, blur: 15.0, bend: 16.0, rim: 0.9 },
    thin: Glass { floor: 206.0, ceil: 248.0, chroma: 0.55, blur: 7.0, bend: 14.0, rim: 0.9 },
};

impl Theme {
    /// The same theme without anything showing through.
    pub fn solid(mut self) -> Theme {
        let flat = if self.dark { 36.0 } else { 248.0 };
        self.clear = false;
        self.bg = Color::rgb(if self.dark { 0x1C_1D21 } else { 0xEF_F0F4 });
        self.side = Color::rgb(if self.dark { 0x26_282D } else { 0xFB_FBFD });
        self.glass = Glass { floor: flat, ceil: flat, chroma: 0.0, ..self.glass };
        self.thin = self.glass;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gfx::canvas::blend;

    fn luminance(c: Color) -> f64 {
        let (r, g, b) = c.channels();
        let f = |v: u8| {
            let v = v as f64 / 255.0;
            if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(b)
    }

    fn contrast(a: Color, b: Color) -> f64 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    /// What Windows' own blur makes of a black, white or strongly coloured desktop, as
    /// measured on the screen.
    fn desktops(dark: bool) -> [u32; 8] {
        if dark {
            [0x36_3636, 0x92_9292, 0xFF_0707, 0x28_28FF, 0x00_B700, 0x98_9800, 0x00_A9A9, 0xDF_00DF]
        } else {
            [0x87_8787, 0xE3_E3E3, 0xFF_7B7B, 0x83_83FF, 0x5F_FF5F, 0xF3_F300, 0x45_FFFF, 0xFF_73FF]
        }
    }

    fn over(top: Color, below: Color) -> Color {
        Color(blend(below.0, top.0, 255))
    }

    /// Every surface that text can be on, over everything that can be behind it.
    fn surfaces(t: &Theme) -> Vec<(&'static str, Color)> {
        let mut base = Vec::new();
        for d in desktops(t.dark).map(Color::rgb) {
            base.push(("window", over(t.bg, d)));
            base.push(("sidebar", over(t.side, d)));
        }
        for i in 0..125 {
            let c = [i % 5, i / 5 % 5, i / 25].map(|v| v as f32 * 63.75);
            for (name, g) in [("glass", t.glass), ("thin glass", t.thin)] {
                let [r, g, b] = g.tint(c).map(|v| v as u32);
                base.push((name, Color::rgb(r << 16 | g << 8 | b)));
            }
        }
        base
    }

    #[test]
    fn text_is_readable_over_any_desktop_or_picture() {
        for t in [DARK, LIGHT, DARK.solid(), LIGHT.solid()] {
            let mut poor = Vec::new();
            for (name, s) in surfaces(&t) {
                for (on, s) in [("bare", s), ("card", over(t.card, s)), ("fill", over(t.fill, s)), ("hover", over(t.hover, s))] {
                    let mut need = |ink: Color, least: f64, what: &str| {
                        let c = contrast(ink, s);
                        if c < least {
                            poor.push(format!("{c:.2} instead of {least} for {what} on {name} ({on}, {:06X})", s.0 & 0xFF_FFFF));
                        }
                    };
                    need(t.text, 4.5, "text");
                    need(t.focus, 3.0, "focus");
                    // On what the pointer is over, everything is written in the main colour.
                    if on != "hover" && (name == "window" || name == "glass") {
                        need(t.dim, 4.5, "dim text");
                        need(t.danger, 4.5, "warnings");
                        need(t.mark, 3.0, "marks");
                    }
                }
            }
            poor.sort();
            let worst = poor[..poor.len().min(8)].join("\n");
            assert!(poor.is_empty(), "dark={}, {} cases, worst first:\n{worst}", t.dark, poor.len());
            assert!(contrast(t.on_accent, t.accent) >= 7.0);
        }
    }
}
