//! Reusable animated widgets: panel frame, area graph, ring gauge and bar.

use std::f32::consts::PI;

use ratatui::layout::Rect;

use crate::anim::{Particles, smooth};
use crate::canvas::{Braille, Painter};
use crate::theme::{Rgb, Theme, gradient};

const WHITE: Rgb = Rgb(255, 255, 255);

/// Everything a widget needs to know about the current frame.
#[derive(Clone, Copy)]
pub struct Frame {
    pub theme: Theme,
    /// Seconds since start, drives shimmer and pulses.
    pub time: f32,
    /// Progress from the last sample to the next one, `0.0..=1.0`.
    pub phase: f32,
    pub animate: bool,
}

impl Frame {
    fn wave(&self, offset: f32, speed: f32) -> f32 {
        if self.animate {
            (self.time * speed + offset).sin() * 0.5 + 0.5
        } else {
            0.0
        }
    }
}

/// Draw a rounded frame with a travelling highlight and return the inner area.
pub fn panel(p: &mut Painter, f: &Frame, r: Rect, key: &str, title: &str, info: &str) -> Rect {
    let t = f.theme;
    p.fill(r, t.bg);
    if r.width < 4 || r.height < 3 {
        return Rect::new(r.x, r.y, 0, 0);
    }
    let perimeter = 2.0 * (r.width + r.height) as f32;
    let head = if f.animate {
        (f.time * 24.0 + r.x as f32 * 7.0) % perimeter
    } else {
        -100.0
    };
    let edge = |distance: f32| {
        let glow = (1.0 - (head - distance).abs() / 14.0).max(0.0);
        t.border.mix(t.accent, glow)
    };
    let (w, h) = (r.width, r.height);
    for i in 0..w {
        let top = edge(i as f32);
        let bottom = edge((w + h) as f32 + (w - 1 - i) as f32);
        p.put(r.x + i, r.y, '─', top, t.bg);
        p.put(r.x + i, r.bottom() - 1, '─', bottom, t.bg);
    }
    for j in 1..h - 1 {
        p.put(r.right() - 1, r.y + j, '│', edge((w + j) as f32), t.bg);
        p.put(
            r.x,
            r.y + j,
            '│',
            edge((2 * w + h) as f32 + (h - j) as f32),
            t.bg,
        );
    }
    p.put(r.x, r.y, '╭', edge(0.0), t.bg);
    p.put(r.right() - 1, r.y, '╮', edge(w as f32), t.bg);
    p.put(r.x, r.bottom() - 1, '╰', edge((2 * w + h) as f32), t.bg);
    p.put(
        r.right() - 1,
        r.bottom() - 1,
        '╯',
        edge((w + h) as f32),
        t.bg,
    );

    let mut x = r.x + 2;
    let room = |x: u16| (r.right() - 2).saturating_sub(x);
    x += p.text(x, r.y, " ", room(x), t.text, t.bg);
    x += p.text(x, r.y, key, room(x), t.accent, t.bg);
    x += p.text(x, r.y, " ", room(x), t.text, t.bg);
    for (i, ch) in title.chars().enumerate() {
        let c = gradient(&t.load[..3], i as f32 / title.len().max(2) as f32);
        x += p.text(x, r.y, ch.encode_utf8(&mut [0; 4]), room(x), c, t.bg);
    }
    p.text(x, r.y, " ", room(x), t.text, t.bg);
    let len = crate::canvas::columns(info);
    if len > 0 && x + len + 4 < r.right() {
        p.text(
            r.right() - len - 3,
            r.y,
            &format!(" {info} "),
            len + 2,
            t.dim,
            t.bg,
        );
    }
    Rect::new(r.x + 1, r.y + 1, r.width - 2, r.height - 2)
}

/// Value of a sample history at dot column `x` of a `width` dot wide graph that
/// scrolls `step` dots per sample.
pub fn sample_at(history: &[f32], x: i32, width: i32, step: f32, phase: f32) -> Option<f32> {
    let n = history.len() as i32;
    let right = (width - 1) as f32 + step * (1.0 - phase);
    let u = (n - 1) as f32 - (right - x as f32) / step;
    if n == 0 || u < 0.0 {
        return None;
    }
    let i = (u.floor() as i32).min(n - 1);
    let at = |k: i32| history[k.clamp(0, n - 1) as usize];
    Some(smooth(
        at(i - 1),
        at(i),
        at(i + 1),
        at(i + 2),
        (u - i as f32).clamp(0.0, 1.0),
    ))
}

pub struct Graph<'a> {
    pub history: &'a [f32],
    /// Value that fills the graph completely.
    pub max: f32,
    pub stops: &'a [Rgb],
    /// Grow downwards from the top edge.
    pub flip: bool,
}

/// Smoothly scrolling filled curve with glowing crest, shimmer and grid.
pub fn graph(p: &mut Painter, f: &Frame, r: Rect, g: &Graph, sparks: Option<&Particles>) {
    if r.width == 0 || r.height == 0 {
        return;
    }
    let t = f.theme;
    let mut c = Braille::new(r.width, r.height);
    let (w, h) = (c.width(), c.height());
    let y_of = |level: i32| if g.flip { level } else { h - 1 - level };

    for quarter in 1..4 {
        let y = h * quarter / 4;
        for x in (0..w).step_by(6) {
            c.dot(x, y, t.border.mix(t.bg, 0.35), 0.0);
        }
    }

    let mut crest = vec![0i32; w as usize];
    for x in 0..w {
        let Some(v) = sample_at(g.history, x, w, 2.0, f.phase) else {
            continue;
        };
        let share = (v / g.max.max(f32::EPSILON)).clamp(0.0, 1.0);
        // At least one dot so an idle value still draws a line.
        let top = ((share * h as f32).round() as i32).clamp(1, h);
        crest[x as usize] = top;
        let age = x as f32 / w as f32;
        for level in 0..top {
            let height = level as f32 / h as f32;
            let base = gradient(g.stops, height * 0.8 + share * 0.2);
            let band = f.wave(x as f32 * 0.11 + level as f32 * 0.19, 3.2).powi(6) * 0.22;
            let depth = 0.45 + 0.55 * (level + 1) as f32 / top as f32;
            let fade = 0.45 + 0.55 * age;
            let mut col = t.bg.mix(base, depth * fade).mix(WHITE, band * age);
            if level == top - 1 {
                col = base.mix(WHITE, 0.35 + 0.25 * age);
            }
            // Dithered body below a solid crest gives the fill its texture.
            let solid = level >= top - 3 || (x + level) % 2 == 0 || level < 1;
            if solid {
                c.dot(x, y_of(level), col, height);
            }
        }
    }

    for col in 0..r.width {
        let top = crest[col as usize * 2].max(crest[col as usize * 2 + 1]);
        let colour = gradient(g.stops, top as f32 / h as f32);
        for row in 0..r.height {
            let level = if g.flip {
                row as i32 * 4
            } else {
                h - 4 - row as i32 * 4
            };
            let under = top - level;
            let strength = if under >= 4 {
                0.10 + 0.08 * (1.0 - (under as f32 / h as f32))
            } else if under > 0 {
                0.09
            } else if under > -4 && top > 1 {
                0.05
            } else {
                continue;
            };
            c.tint(col, row, t.bg.mix(colour, strength));
        }
    }

    if let Some(sparks) = sparks {
        for s in &sparks.items {
            let x = (s.x * (w - 1) as f32) as i32;
            let y = ((1.0 - s.y) * (h - 1) as f32) as i32;
            let colour = gradient(g.stops, s.heat).mix(WHITE, s.life * 0.7);
            c.dot(x, y, t.bg.mix(colour, s.life.min(1.0)), 2.0);
        }
    }
    c.blit(p, r.x, r.y, t.bg);
}

/// 270 degree ring gauge with a pulsing head and the value in the middle.
pub fn ring(p: &mut Painter, f: &Frame, r: Rect, share: f32, label: &str, stops: &[Rgb]) {
    if r.width < 8 || r.height < 4 {
        return;
    }
    let t = f.theme;
    let share = share.clamp(0.0, 1.0);
    let body = r.height - 1;
    let mut c = Braille::new(r.width, body);
    let (w, h) = (c.width() as f32, c.height() as f32);
    // The open bottom of the ring lets it grow to ~1.7 radii of height.
    let radius = (w / 2.0 - 1.0).min((h - 1.0) / 1.72);
    let (cx, cy) = (
        (w - 1.0) / 2.0,
        radius + ((h - radius * 1.72) / 2.0).max(0.0),
    );
    let thickness = (radius * 0.24).clamp(2.0, 5.0);
    let steps = (radius * 8.0) as i32;
    let pulse = f.wave(0.0, 4.0);
    for i in 0..=steps {
        let u = i as f32 / steps as f32;
        let angle = PI * 1.25 - u * PI * 1.5;
        let lit = u <= share && share > 0.0;
        let near = if lit {
            (1.0 - (share - u) / 0.12).max(0.0)
        } else {
            0.0
        };
        let flow = if lit {
            f.wave(-u * 14.0, 5.0).powi(4) * 0.25
        } else {
            0.0
        };
        let colour = if lit {
            gradient(stops, u).mix(WHITE, near * (0.35 + 0.4 * pulse) + flow)
        } else {
            t.border.mix(gradient(stops, u), 0.18)
        };
        let mut d = 0.0;
        while d < thickness {
            // The unlit track is only the two edges of the ring.
            if !lit && d > 0.0 && d + 0.6 < thickness {
                d += 0.6;
                continue;
            }
            let rr = radius - d;
            let x = (cx + angle.cos() * rr).round() as i32;
            let y = (cy - angle.sin() * rr).round() as i32;
            c.dot(x, y, colour, if lit { 1.0 + near } else { 0.0 });
            d += 0.6;
        }
    }
    c.blit(p, r.x, r.y, t.bg);

    let value = format!("{:.0}%", share * 100.0);
    let len = value.len() as u16;
    let text_y = r.y + ((cy / 4.0) as u16).min(body - 1);
    let colour = gradient(stops, share).mix(WHITE, 0.3);
    p.text(
        r.x + r.width.saturating_sub(len) / 2,
        text_y,
        &value,
        r.width,
        colour,
        t.bg,
    );
    let len = (label.chars().count() as u16).min(r.width);
    p.text(
        r.x + (r.width - len) / 2,
        r.bottom() - 1,
        label,
        len,
        t.dim,
        t.bg,
    );
}

/// One line bar with eighth block precision and a shimmer running over it.
#[allow(clippy::too_many_arguments)]
pub fn bar(
    p: &mut Painter,
    f: &Frame,
    x: u16,
    y: u16,
    width: u16,
    share: f32,
    stops: &[Rgb],
    back: Rgb,
) {
    const PART: [char; 8] = [' ', '▏', '▎', '▍', '▌', '▋', '▊', '▉'];
    let t = f.theme;
    let cells = share.clamp(0.0, 1.0) * width as f32;
    for i in 0..width {
        let fill = (cells - i as f32).clamp(0.0, 1.0);
        let shine = f.wave(-(i as f32) * 0.45 + y as f32, 3.0).powi(8) * 0.35;
        let colour = gradient(stops, i as f32 / width.max(1) as f32).mix(WHITE, shine);
        let ch = if fill >= 1.0 {
            '█'
        } else {
            PART[(fill * 8.0) as usize]
        };
        if fill * 8.0 < 1.0 {
            p.put(x + i, y, '·', back.mix(t.border, 0.9), back);
        } else {
            p.put(x + i, y, ch, colour, back.mix(t.border, 0.3));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newest_sample_reaches_the_right_edge_at_the_end_of_a_phase() {
        let h = [0.0, 10.0, 80.0];
        assert_eq!(sample_at(&h, 19, 20, 2.0, 1.0), Some(80.0));
        assert_eq!(sample_at(&h, 19, 20, 2.0, 0.0), Some(10.0));
        assert_eq!(sample_at(&h, 0, 20, 2.0, 1.0), None);
        assert_eq!(sample_at(&[], 5, 20, 2.0, 0.5), None);
    }
}
