//! Neon colour themes with truecolor output and a 256 colour fallback.

use ratatui::style::Color;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    pub fn mix(self, other: Rgb, t: f32) -> Rgb {
        let t = t.clamp(0.0, 1.0);
        let m = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
        Rgb(m(self.0, other.0), m(self.1, other.1), m(self.2, other.2))
    }

    /// Nearest colour of the xterm 6x6x6 cube or grey ramp.
    pub fn to_256(self) -> u8 {
        let Rgb(r, g, b) = self;
        let (max, min) = (r.max(g).max(b), r.min(g).min(b));
        if max - min < 10 {
            let avg = (r as u16 + g as u16 + b as u16) / 3;
            return match avg {
                0..=7 => 16,
                239.. => 231,
                _ => 232 + ((avg - 8) / 10).min(23) as u8,
            };
        }
        let c = |v: u8| {
            if v < 48 {
                0
            } else if v < 115 {
                1
            } else {
                (v - 35) / 40
            }
        };
        16 + 36 * c(r) + 6 * c(g) + c(b)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Theme {
    pub name: &'static str,
    pub bg: Rgb,
    pub border: Rgb,
    pub text: Rgb,
    pub dim: Rgb,
    /// Load gradient from idle to saturated.
    pub load: [Rgb; 4],
    pub down: [Rgb; 3],
    pub up: [Rgb; 3],
    pub accent: Rgb,
}

pub const THEMES: [Theme; 4] = [
    Theme {
        name: "prism",
        bg: Rgb(10, 11, 20),
        border: Rgb(58, 62, 104),
        text: Rgb(224, 228, 255),
        dim: Rgb(118, 124, 168),
        load: [
            Rgb(0, 229, 255),
            Rgb(123, 97, 255),
            Rgb(255, 64, 200),
            Rgb(255, 196, 64),
        ],
        down: [Rgb(0, 110, 255), Rgb(0, 229, 255), Rgb(150, 255, 230)],
        up: [Rgb(130, 40, 255), Rgb(255, 64, 200), Rgb(255, 170, 210)],
        accent: Rgb(0, 229, 255),
    },
    Theme {
        name: "aurora",
        bg: Rgb(6, 16, 18),
        border: Rgb(36, 82, 80),
        text: Rgb(218, 250, 240),
        dim: Rgb(100, 150, 145),
        load: [
            Rgb(30, 200, 140),
            Rgb(90, 255, 180),
            Rgb(120, 190, 255),
            Rgb(210, 140, 255),
        ],
        down: [Rgb(20, 140, 120), Rgb(60, 240, 180), Rgb(190, 255, 220)],
        up: [Rgb(60, 80, 220), Rgb(120, 170, 255), Rgb(210, 180, 255)],
        accent: Rgb(90, 255, 180),
    },
    Theme {
        name: "synthwave",
        bg: Rgb(20, 8, 30),
        border: Rgb(100, 40, 110),
        text: Rgb(255, 230, 250),
        dim: Rgb(170, 110, 170),
        load: [
            Rgb(90, 80, 255),
            Rgb(220, 50, 220),
            Rgb(255, 60, 120),
            Rgb(255, 220, 90),
        ],
        down: [Rgb(90, 40, 200), Rgb(60, 160, 255), Rgb(150, 240, 255)],
        up: [Rgb(180, 20, 130), Rgb(255, 90, 100), Rgb(255, 200, 100)],
        accent: Rgb(255, 80, 200),
    },
    Theme {
        name: "ember",
        bg: Rgb(18, 10, 8),
        border: Rgb(100, 54, 34),
        text: Rgb(255, 236, 220),
        dim: Rgb(170, 128, 108),
        load: [
            Rgb(180, 60, 30),
            Rgb(255, 110, 30),
            Rgb(255, 180, 40),
            Rgb(255, 245, 180),
        ],
        down: [Rgb(150, 50, 20), Rgb(255, 120, 40), Rgb(255, 210, 130)],
        up: [Rgb(120, 20, 50), Rgb(230, 50, 80), Rgb(255, 150, 140)],
        accent: Rgb(255, 150, 40),
    },
];

pub fn theme_index(name: &str) -> Option<usize> {
    THEMES
        .iter()
        .position(|t| t.name.eq_ignore_ascii_case(name))
}

/// Sample a multi stop gradient at `t` in `0.0..=1.0`.
pub fn gradient(stops: &[Rgb], t: f32) -> Rgb {
    let t = t.clamp(0.0, 1.0) * (stops.len() - 1) as f32;
    let i = (t.floor() as usize).min(stops.len().saturating_sub(2));
    stops[i].mix(stops[(i + 1).min(stops.len() - 1)], t - i as f32)
}

pub fn color(c: Rgb, truecolor: bool) -> Color {
    if truecolor {
        Color::Rgb(c.0, c.1, c.2)
    } else {
        Color::Indexed(c.to_256())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gradient_hits_both_ends() {
        let s = [Rgb(0, 0, 0), Rgb(100, 100, 100), Rgb(200, 0, 0)];
        assert_eq!(gradient(&s, 0.0), s[0]);
        assert_eq!(gradient(&s, 0.5), s[1]);
        assert_eq!(gradient(&s, 1.0), s[2]);
        assert_eq!(gradient(&s, 9.0), s[2]);
    }

    #[test]
    fn maps_to_xterm_palette() {
        assert_eq!(Rgb(0, 0, 0).to_256(), 16);
        assert_eq!(Rgb(255, 255, 255).to_256(), 231);
        assert_eq!(Rgb(255, 0, 0).to_256(), 196);
        assert_eq!(Rgb(0, 255, 0).to_256(), 46);
    }

    #[test]
    fn finds_themes_by_name() {
        assert_eq!(theme_index("Aurora"), Some(1));
        assert_eq!(theme_index("nope"), None);
    }
}
