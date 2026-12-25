//! Colours and the few strokes everything is drawn with. Ported from the prototype (`ph-look`).

use helix_view::graphics::{Color, Modifier, Rect, Style};
use tui::buffer::Buffer as Surface;

use super::look::Look;

/// A colour that can be mixed.
pub type C = [f32; 3];

pub const fn hex(h: u32) -> C {
    [
        (h >> 16 & 255) as f32,
        (h >> 8 & 255) as f32,
        (h & 255) as f32,
    ]
}

pub fn mix(a: C, b: C, t: f32) -> C {
    let t = t.clamp(0.0, 1.0);
    [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t)
}

/// A colour some way round a ring of colours.
pub fn around(ring: &[C; 6], t: f32) -> C {
    let t = t.rem_euclid(1.0) * 6.0;
    let (i, f) = (t as usize % 6, t.fract());
    mix(ring[i], ring[(i + 1) % 6], f * f * (3.0 - 2.0 * f))
}

/// Signed distance to a rounded box centred on the origin (negative inside).
pub fn round_box(u: f32, v: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let (qx, qy) = (u.abs() - hw + r, v.abs() - hh + r);
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r
}

/// Relative luminance. Under 0.18 counts as dark.
pub fn light(c: C) -> f32 {
    let f = |v: f32| {
        let v = v / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * f(c[0]) + 0.7152 * f(c[1]) + 0.0722 * f(c[2])
}

pub fn is_dark(c: C) -> bool {
    light(c) < 0.18
}

pub fn contrast(a: C, b: C) -> f32 {
    let (a, b) = (light(a), light(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// `c`, moved away from the background until it can be read on it.
pub fn seen(c: C, bg: C, least: f32) -> C {
    let far = if is_dark(bg) { [255.0; 3] } else { [0.0; 3] };
    (0..=20)
        .map(|i| mix(c, far, i as f32 / 20.0))
        .find(|&c| contrast(c, bg) >= least)
        .unwrap_or(far)
}

/// The colour a theme means. The terminal's own colours are guessed; its default is `None`.
pub fn rgb(c: Color) -> Option<C> {
    Some(hex(match c {
        Color::Reset => return None,
        Color::Rgb(r, g, b) => return Some([r as f32, g as f32, b as f32]),
        Color::Black => 0x1D2831,
        Color::Red => 0xD9736A,
        Color::Green => 0x7DBB91,
        Color::Yellow => 0xD9B96A,
        Color::Blue => 0x6AA5D9,
        Color::Magenta => 0xB08BD0,
        Color::Cyan => 0x6ABFC4,
        Color::Gray => 0x5C6F79,
        Color::LightRed => 0xF0938A,
        Color::LightGreen => 0x9BD8AE,
        Color::LightYellow => 0xF0D48C,
        Color::LightBlue => 0x8CC3F0,
        Color::LightMagenta => 0xE0AEE0,
        Color::LightCyan => 0x8FDDE0,
        Color::LightGray => 0xA9B8BD,
        Color::White => 0xE6EDF0,
        Color::Indexed(n) => return indexed(n),
    }))
}

/// The 256-colour palette: 16 terminal colours, a 6x6x6 cube, 24 greys.
fn indexed(n: u8) -> Option<C> {
    const FIRST: [Color; 16] = [
        Color::Black,
        Color::Red,
        Color::Green,
        Color::Yellow,
        Color::Blue,
        Color::Magenta,
        Color::Cyan,
        Color::LightGray,
        Color::Gray,
        Color::LightRed,
        Color::LightGreen,
        Color::LightYellow,
        Color::LightBlue,
        Color::LightMagenta,
        Color::LightCyan,
        Color::White,
    ];
    match n {
        0..=15 => rgb(FIRST[n as usize]),
        16..=231 => {
            let n = n - 16;
            let step = |v: u8| if v == 0 { 0.0 } else { v as f32 * 40.0 + 55.0 };
            Some([step(n / 36), step(n / 6 % 6), step(n % 6)])
        }
        _ => Some([(n - 232) as f32 * 10.0 + 8.0; 3]),
    }
}

pub fn ink(c: C) -> Color {
    Color::Rgb(c[0].round() as u8, c[1].round() as u8, c[2].round() as u8)
}

/// Text in a colour, on whatever is behind it.
pub fn text(c: C, bold: bool) -> Style {
    let style = Style::default().fg(ink(c));
    if bold {
        style.add_modifier(Modifier::BOLD)
    } else {
        style
    }
}

pub fn has(r: Rect, x: u16, y: u16) -> bool {
    x >= r.x && x < r.right() && y >= r.y && y < r.bottom()
}

/// Draws on Helix's surface in a theme's look. Everything is clipped to the screen.
pub struct Paint<'a> {
    pub surface: &'a mut Surface,
    pub look: Look,
}

impl<'a> Paint<'a> {
    pub fn new(surface: &'a mut Surface, look: Look) -> Self {
        Self { surface, look }
    }

    /// The common background is left to the terminal when the theme does that.
    fn back(&self, c: C) -> Color {
        if self.look.clear && c == self.look.base {
            Color::Reset
        } else {
            ink(c)
        }
    }

    fn cells(&self, r: Rect) -> impl Iterator<Item = (u16, u16)> {
        let r = r.intersection(self.surface.area);
        (r.y..r.bottom()).flat_map(move |y| (r.x..r.right()).map(move |x| (x, y)))
    }

    /// A flat surface: covers letters too.
    pub fn fill(&mut self, r: Rect, c: C) {
        let bg = self.back(c);
        for at in self.cells(r) {
            let cell = &mut self.surface[at];
            cell.reset();
            cell.set_bg(bg);
        }
    }

    /// Change the background only.
    pub fn tint(&mut self, r: Rect, c: C, t: f32) {
        for at in self.cells(r) {
            let old = rgb(self.surface[at].bg).unwrap_or(self.look.base);
            self.surface[at].set_bg(ink(mix(old, c, t)));
        }
    }

    /// Put another colour behind what stands on the common background, and leave the rest.
    pub fn lift(&mut self, r: Rect, c: C) {
        let bg = self.back(c);
        for at in self.cells(r) {
            let old = self.surface[at].bg;
            if old == Color::Reset || old == ink(self.look.base) {
                self.surface[at].set_bg(bg);
            }
        }
    }

    pub fn set(&mut self, x: u16, y: u16, symbol: &str, c: C) {
        if let Some(cell) = self.surface.get_mut(x, y) {
            cell.set_symbol(symbol);
            cell.set_fg(ink(c));
            cell.modifier = Modifier::empty();
        }
    }

    /// Text up to column `end` (exclusive), with "…" when it is cut. Returns where it ended.
    pub fn put(&mut self, x: u16, y: u16, end: u16, s: &str, style: Style) -> u16 {
        let room = end.saturating_sub(x);
        self.surface
            .set_stringn(x, y, &cut(s, room), room as usize, style)
            .0
    }

    /// Text that ends at column `end` (exclusive).
    pub fn right(&mut self, end: u16, y: u16, s: &str, style: Style) {
        self.put(end.saturating_sub(width(s)), y, end, s, style);
    }

    /// Mark the selected row of a list. Fainter, and without its bar, while the list has no
    /// focus.
    pub fn pick(&mut self, row: Rect, focused: bool) {
        let chosen = self.look.chosen();
        self.tint(row, chosen, if focused { 1.0 } else { 0.5 });
        if focused && row.width > 0 {
            self.set(row.x, row.y, "▎", self.look.accent);
        }
    }

    /// A plain thin outline.
    pub fn outline(&mut self, r: Rect, c: C) {
        if r.width < 2 || r.height < 2 {
            return;
        }
        let (x1, y1) = (r.right() - 1, r.bottom() - 1);
        for x in r.x..=x1 {
            self.set(x, r.y, "─", c);
            self.set(x, y1, "─", c);
        }
        for y in r.y..=y1 {
            self.set(r.x, y, "│", c);
            self.set(x1, y, "│", c);
        }
        for (x, y, corner) in [
            (r.x, r.y, "┌"),
            (x1, r.y, "┐"),
            (r.x, y1, "└"),
            (x1, y1, "┘"),
        ] {
            self.set(x, y, corner, c);
        }
    }

    /// A menu or picker: a thin edge all round and a shadow half a cell deep.
    pub fn float(&mut self, r: Rect) {
        self.fill(r, self.look.float);
        self.float_edge(r);
    }

    /// The edge and shadow of [`Self::float`], for something that is already drawn.
    pub fn float_edge(&mut self, r: Rect) {
        let look = self.look;
        if r.width < 2 || r.height < 2 {
            return;
        }
        for at in self.cells(Rect::new(r.x + 1, r.bottom(), r.width - 1, 1)) {
            let cell = &mut self.surface[at];
            let under = rgb(cell.bg).unwrap_or(look.base);
            if cell.symbol.as_str() == " " {
                cell.set_symbol("▀");
                cell.set_fg(ink(mix(under, look.shadow, 0.32)));
            } else {
                cell.set_bg(ink(mix(under, look.shadow, 0.16)));
            }
        }
        for x in r.x..r.right() {
            if let Some(y) = r.y.checked_sub(1) {
                self.set(x, y, "▁", mix(look.edge, look.accent, 0.5));
            }
            self.set(x, r.bottom() - 1, "▁", look.shadow);
        }
        for y in r.y..r.bottom() {
            self.set(r.x, y, "▏", mix(look.edge, look.accent, 0.2));
            self.set(r.right() - 1, y, "▕", look.shadow);
        }
    }

    /// The one quiet line at the bottom of the screen: what can be done here.
    pub fn hint(&mut self, s: &str) {
        let screen = self.surface.area;
        if screen.height == 0 {
            return;
        }
        let row = Rect::new(0, screen.height - 1, screen.width, 1);
        self.fill(row, self.look.base);
        let faint = text(self.look.faint, false);
        self.put(1, row.y, screen.width.saturating_sub(1), s, faint);
    }
}

pub fn width(s: &str) -> u16 {
    use helix_core::unicode::width::UnicodeWidthStr;
    s.width().min(u16::MAX as usize) as u16
}

/// `s` in at most `room` columns.
pub fn cut(s: &str, room: u16) -> std::borrow::Cow<'_, str> {
    use helix_core::unicode::{segmentation::UnicodeSegmentation, width::UnicodeWidthStr};
    if width(s) <= room {
        return s.into();
    }
    let mut left = room as usize;
    let mut out = String::new();
    for g in s.graphemes(true) {
        if g.width() + 1 > left {
            break;
        }
        left -= g.width();
        out.push_str(g);
    }
    if room > 0 {
        out.push('…');
    }
    out.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_cut_to_the_room_there_is() {
        assert_eq!(cut("hello", 5), "hello");
        assert_eq!(cut("hello", 4), "hel…");
        assert_eq!(cut("日本語", 4), "日…");
        assert_eq!(cut("hello", 0), "");
    }

    #[test]
    fn nothing_is_drawn_off_the_screen() {
        let mut surface = Surface::empty(Rect::new(0, 0, 4, 3));
        let mut p = Paint::new(&mut surface, Look::of(&Default::default()));
        for r in [
            Rect::new(0, 0, 4, 3),
            Rect::new(2, 1, 9, 9),
            Rect::new(8, 8, 2, 2),
        ] {
            p.float(r);
            p.outline(r, [0.0; 3]);
            p.tint(r, [9.0; 3], 0.5);
            p.lift(r, [9.0; 3]);
        }
        p.put(9, 9, 20, "off", text([0.0; 3], true));
        p.hint("a hint that is longer than the screen");
    }

    #[test]
    fn the_palette_matches_xterm() {
        assert_eq!(rgb(Color::Indexed(16)), Some([0.0; 3]));
        assert_eq!(rgb(Color::Indexed(196)), Some([255.0, 0.0, 0.0]));
        assert_eq!(rgb(Color::Indexed(255)), Some([238.0; 3]));
    }
}
