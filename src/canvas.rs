//! Drawing surface helpers: text on a ratatui buffer and a braille canvas with
//! 2x4 dots per terminal cell.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use unicode_width::UnicodeWidthChar;

use crate::theme::{Rgb, color};

pub struct Painter<'a> {
    pub buf: &'a mut Buffer,
    pub truecolor: bool,
}

impl Painter<'_> {
    pub fn put(&mut self, x: u16, y: u16, ch: char, fg: Rgb, bg: Rgb) {
        let tc = self.truecolor;
        if let Some(cell) = self.buf.cell_mut((x, y)) {
            cell.set_char(ch)
                .set_fg(color(fg, tc))
                .set_bg(color(bg, tc));
        }
    }

    /// Write `s`, clipped to `max` columns. Returns the number of columns used.
    pub fn text(&mut self, x: u16, y: u16, s: &str, max: u16, fg: Rgb, bg: Rgb) -> u16 {
        let mut n = 0;
        for (ch, width) in s.chars().filter_map(printable) {
            if n + width > max {
                break;
            }
            self.put(x + n, y, ch, fg, bg);
            // A wide character covers the following cell as well.
            if width == 2 {
                self.put(x + n + 1, y, ' ', fg, bg);
            }
            n += width;
        }
        n
    }

    pub fn fill(&mut self, r: Rect, bg: Rgb) {
        for y in r.top()..r.bottom() {
            for x in r.left()..r.right() {
                self.put(x, y, ' ', bg, bg);
            }
        }
    }
}

/// Printable form of a character and the number of cells it takes.
fn printable(ch: char) -> Option<(char, u16)> {
    // Control, bidi and zero width format characters show as a dot.
    let disguise = matches!(ch,
        '\u{ad}' | '\u{61c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
        | '\u{2060}'..='\u{206f}' | '\u{feff}');
    if ch.is_control() || disguise {
        return Some(('·', 1));
    }
    // Combining marks are omitted.
    match ch.width() {
        Some(w @ 1..) => Some((ch, w as u16)),
        _ => None,
    }
}

/// Cells `text` needs for `s`.
pub fn columns(s: &str) -> u16 {
    s.chars()
        .filter_map(printable)
        .fold(0, |sum, (_, w)| sum.saturating_add(w))
}

const DOTS: [[u8; 4]; 2] = [[0x01, 0x02, 0x04, 0x40], [0x08, 0x10, 0x20, 0x80]];

#[derive(Clone, Copy)]
struct Cell {
    mask: u8,
    fg: Rgb,
    bg: Option<Rgb>,
    weight: f32,
}

pub struct Braille {
    pub cols: u16,
    pub rows: u16,
    cells: Vec<Cell>,
}

impl Braille {
    pub fn new(cols: u16, rows: u16) -> Self {
        let empty = Cell {
            mask: 0,
            fg: Rgb(0, 0, 0),
            bg: None,
            weight: -1.0,
        };
        Self {
            cols,
            rows,
            cells: vec![empty; cols as usize * rows as usize],
        }
    }

    /// Size in dots.
    pub fn width(&self) -> i32 {
        self.cols as i32 * 2
    }

    pub fn height(&self) -> i32 {
        self.rows as i32 * 4
    }

    /// Light a dot; `(0, 0)` is top left. Within one cell the colour of the
    /// dot with the highest `weight` wins.
    pub fn dot(&mut self, x: i32, y: i32, fg: Rgb, weight: f32) {
        if x < 0 || y < 0 || x >= self.width() || y >= self.height() {
            return;
        }
        let c = &mut self.cells[(y / 4) as usize * self.cols as usize + (x / 2) as usize];
        c.mask |= DOTS[(x % 2) as usize][(y % 4) as usize];
        if weight >= c.weight {
            c.weight = weight;
            c.fg = fg;
        }
    }

    pub fn tint(&mut self, col: u16, row: u16, bg: Rgb) {
        if col < self.cols && row < self.rows {
            self.cells[row as usize * self.cols as usize + col as usize].bg = Some(bg);
        }
    }

    pub fn glyph(mask: u8) -> char {
        char::from_u32(0x2800 + mask as u32).unwrap_or(' ')
    }

    pub fn blit(&self, p: &mut Painter, x: u16, y: u16, bg: Rgb) {
        for row in 0..self.rows {
            for col in 0..self.cols {
                let c = self.cells[row as usize * self.cols as usize + col as usize];
                let back = c.bg.unwrap_or(bg);
                let ch = if c.mask == 0 {
                    ' '
                } else {
                    Self::glyph(c.mask)
                };
                p.put(x + col, y + row, ch, c.fg, back);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dots_map_to_braille_bits() {
        let mut b = Braille::new(1, 1);
        for x in 0..2 {
            for y in 0..4 {
                b.dot(x, y, Rgb(1, 1, 1), 0.0);
            }
        }
        assert_eq!(Braille::glyph(b.cells[0].mask), '⣿');
    }

    #[test]
    fn out_of_range_dots_are_ignored() {
        let mut b = Braille::new(2, 2);
        b.dot(-1, 0, Rgb(0, 0, 0), 0.0);
        b.dot(4, 0, Rgb(0, 0, 0), 0.0);
        b.dot(0, 8, Rgb(0, 0, 0), 0.0);
        assert!(b.cells.iter().all(|c| c.mask == 0));
    }

    #[test]
    fn wide_and_invisible_characters_keep_the_columns_straight() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 8, 1));
        let mut p = Painter {
            buf: &mut buf,
            truecolor: true,
        };
        let used = p.text(0, 0, "日\u{202e}a本b", 5, Rgb(0, 0, 0), Rgb(0, 0, 0));
        assert_eq!(used, 4, "the second wide character does not fit");
        let cells: Vec<&str> = (0..4).map(|x| buf[(x, 0)].symbol()).collect();
        assert_eq!(cells, ["日", " ", "·", "a"]);
    }

    #[test]
    fn combining_marks_are_dropped_not_dotted() {
        assert_eq!(columns("Mu\u{308}ller"), 6);
        assert_eq!(columns("a\u{200b}b"), 3);
    }

    #[test]
    fn control_characters_are_replaced() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 3, 1));
        Painter {
            buf: &mut buf,
            truecolor: true,
        }
        .text(0, 0, "a\x1bb", 3, Rgb(0, 0, 0), Rgb(0, 0, 0));
        assert_eq!(buf[(1, 0)].symbol(), "·");
    }
}
