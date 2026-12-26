//! What the program has drawn: `alacritty_terminal`'s emulator, plus the one thing it leaves
//! out. It gives every code point its own width, so a flag or a family would take up to eleven
//! columns and shift the rest of the row. Here a whole grapheme shares one cell, two wide, as the
//! programs that draw emoji expect.

use std::sync::{
    mpsc::Sender,
    {Arc, Mutex},
};

use alacritty_terminal::{
    event::{Event, EventListener},
    grid::{Dimensions, Scroll},
    index::{Column, Line, Point},
    term::{cell::Cell as TermCell, cell::Flags, Config, TermMode},
    vte::ansi::{
        Attr, CharsetIndex, ClearMode, Color as TermColor, CursorShape, CursorStyle, Handler,
        Hyperlink, KeyboardModes, KeyboardModesApplyBehavior, LineClearMode, Mode, ModifyOtherKeys,
        NamedColor, PrivateMode, Processor, Rgb, ScpCharPath, ScpUpdateMode, StandardCharset,
        TabulationClearMode,
    },
    Term,
};
use helix_core::unicode::segmentation::UnicodeSegmentation;
use helix_view::graphics::{Color, Modifier, Rect, UnderlineStyle};
use tui::buffer::SYMBOL_CAPACITY;
use unicode_width_of_clusters::{UnicodeWidthChar, UnicodeWidthStr};

use crate::ide::paint::{self, Paint, C};

const SCROLLBACK: usize = 5000;
/// Grapheme cluster mode: a program that asks learns that it is always on.
const CLUSTERS: u16 = 2027;

/// The colours a program is told when it asks what the terminal's are.
#[derive(Clone, Copy)]
pub struct Colors {
    pub text: C,
    pub background: C,
}

impl Default for Colors {
    fn default() -> Self {
        Self {
            text: paint::hex(0xE6EDF0),
            background: paint::hex(0x263640),
        }
    }
}

/// Sends the program what the emulator answers.
#[derive(Clone)]
pub struct Answers {
    pub input: Sender<Vec<u8>>,
    pub colors: Arc<Mutex<Colors>>,
}

impl Answers {
    fn send(&self, text: String) {
        let _ = self.input.send(text.into_bytes());
    }
}

impl EventListener for Answers {
    fn send_event(&self, event: Event) {
        match event {
            Event::PtyWrite(text) => self.send(text),
            Event::ColorRequest(index, answer) => {
                let colors = *self.colors.lock().unwrap();
                let color = match index {
                    i if i == NamedColor::Foreground as usize => Some(colors.text),
                    i if i == NamedColor::Background as usize => Some(colors.background),
                    i => u8::try_from(i)
                        .ok()
                        .and_then(|i| paint::rgb(Color::Indexed(i))),
                };
                if let Some([r, g, b]) = color {
                    self.send(answer(Rgb {
                        r: r as u8,
                        g: g as u8,
                        b: b as u8,
                    }));
                }
            }
            _ => {}
        }
    }
}

struct Size {
    rows: usize,
    columns: usize,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.rows
    }
    fn screen_lines(&self) -> usize {
        self.rows
    }
    fn columns(&self) -> usize {
        self.columns
    }
}

/// The grapheme printed last, which what comes next may belong to.
#[derive(Default)]
struct Cluster {
    /// Its cell, and `None` once anything else has happened.
    at: Option<Point>,
    text: String,
}

pub struct Screen {
    term: Term<Answers>,
    parser: Processor,
    cluster: Cluster,
    answers: Answers,
}

impl Screen {
    pub fn new(rows: u16, columns: u16, answers: Answers) -> Self {
        let config = Config {
            scrolling_history: SCROLLBACK,
            kitty_keyboard: true,
            ..Config::default()
        };
        let size = Size {
            rows: rows.max(1) as usize,
            columns: columns.max(2) as usize,
        };
        Self {
            term: Term::new(config, &size, answers.clone()),
            parser: Processor::new(),
            cluster: Cluster::default(),
            answers,
        }
    }

    pub fn process(&mut self, bytes: &[u8]) {
        let mut printer = Printer {
            term: &mut self.term,
            cluster: &mut self.cluster,
            answers: &self.answers,
        };
        self.parser.advance(&mut printer, bytes);
    }

    /// True while the program is in the middle of a frame it asked to have shown at once.
    pub fn holding_back(&self) -> bool {
        self.parser.sync_bytes_count() > 0
    }

    /// Show a frame whose end never came.
    pub fn flush_overdue(&mut self) {
        use alacritty_terminal::vte::ansi::Timeout;
        let overdue = self
            .parser
            .sync_timeout()
            .sync_timeout()
            .is_some_and(|at| at <= std::time::Instant::now());
        if overdue && self.parser.sync_timeout().pending_timeout() {
            let mut printer = Printer {
                term: &mut self.term,
                cluster: &mut self.cluster,
                answers: &self.answers,
            };
            self.parser.stop_sync(&mut printer);
        }
    }

    pub fn size(&self) -> (u16, u16) {
        (self.term.screen_lines() as u16, self.term.columns() as u16)
    }

    pub fn resize(&mut self, rows: u16, columns: u16) {
        self.cluster.at = None;
        self.term.resize(Size {
            rows: rows.max(1) as usize,
            columns: columns.max(2) as usize,
        });
    }

    pub fn mode(&self) -> TermMode {
        *self.term.mode()
    }

    /// Lines the view is above the newest.
    pub fn scrolled(&self) -> usize {
        self.term.grid().display_offset()
    }

    /// Scroll back by `lines`, or forward when negative. 0 goes back to the newest.
    pub fn scroll(&mut self, lines: i32) {
        self.term.scroll_display(match lines {
            0 => Scroll::Bottom,
            n => Scroll::Delta(n),
        });
    }

    /// The program is gone: if it left anything to read, or failed, say below it how it ended
    /// and hide the cursor. False when there is nothing to keep, as after a full-screen program
    /// that was quit.
    pub fn finish(&mut self, code: u32) -> bool {
        self.scroll(0);
        let blank = self.term.grid().history_size() == 0
            && (0..self.size().0 as usize)
                .all(|row| self.row(row).all(|cell| matches!(cell.c, ' ' | '\0')));
        if code == 0 && blank {
            return false;
        }
        let new_line = match self.term.grid().cursor.point.column.0 {
            0 => "",
            _ => "\r\n",
        };
        let note = format!("{new_line}\x1b[0m\x1b[2m[exit {code} · enter closes]\x1b[0m\x1b[?25l");
        self.process(note.as_bytes());
        true
    }

    /// Where the program wants its cursor, from the top left of the view, and its shape.
    pub fn cursor(&self) -> Option<(u16, u16, CursorShape)> {
        if !self.mode().contains(TermMode::SHOW_CURSOR) || self.scrolled() > 0 {
            return None;
        }
        let shape = self.term.cursor_style().shape;
        let at = self.term.grid().cursor.point;
        (shape != CursorShape::Hidden).then_some((at.line.0 as u16, at.column.0 as u16, shape))
    }

    fn row(&self, row: usize) -> impl Iterator<Item = &TermCell> {
        let line = Line(row as i32 - self.scrolled() as i32);
        let grid = self.term.grid();
        (0..grid.columns()).map(move |column| &grid[line][Column(column)])
    }

    /// Draw the view with its top left corner at `area`'s. `text` is what the theme writes in.
    pub fn draw(&self, area: Rect, p: &mut Paint, text: C) {
        let (rows, _) = self.size();
        for row in 0..rows.min(area.height) {
            for (column, cell) in self.row(row as usize).enumerate() {
                if column >= area.width as usize {
                    break;
                }
                let Some(target) = p.surface.get_mut(area.x + column as u16, area.y + row) else {
                    continue;
                };
                let flags = cell.flags;
                let mut symbol = [0; SYMBOL_CAPACITY];
                let (symbol, width) = if flags.intersects(
                    Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER | Flags::HIDDEN,
                ) {
                    (" ", 1)
                } else {
                    let wide = flags.contains(Flags::WIDE_CHAR) && column + 1 < area.width as usize;
                    (symbol_of(cell, &mut symbol), 1 + wide as u8)
                };
                target.set_symbol_with_width(symbol, width);
                target.fg = color(cell.fg).unwrap_or_else(|| paint::ink(text));
                if let Some(bg) = color(cell.bg) {
                    target.bg = bg;
                }
                let mut modifier = Modifier::empty();
                for (flag, add) in [
                    (Flags::BOLD, Modifier::BOLD),
                    (Flags::DIM, Modifier::DIM),
                    (Flags::ITALIC, Modifier::ITALIC),
                    (Flags::INVERSE, Modifier::REVERSED),
                    (Flags::STRIKEOUT, Modifier::CROSSED_OUT),
                ] {
                    modifier.set(add, flags.contains(flag));
                }
                target.modifier = modifier;
                target.underline_style = if flags.contains(Flags::UNDERCURL) {
                    UnderlineStyle::Curl
                } else if flags.contains(Flags::DOUBLE_UNDERLINE) {
                    UnderlineStyle::DoubleLine
                } else if flags.contains(Flags::DOTTED_UNDERLINE) {
                    UnderlineStyle::Dotted
                } else if flags.contains(Flags::DASHED_UNDERLINE) {
                    UnderlineStyle::Dashed
                } else if flags.contains(Flags::UNDERLINE) {
                    UnderlineStyle::Line
                } else {
                    UnderlineStyle::Reset
                };
                if let Some(underline) = cell.underline_color().and_then(color) {
                    target.underline_color = underline;
                }
            }
        }
    }

    /// The view as text, one line a row.
    #[cfg(test)]
    pub fn text(&self) -> String {
        let mut out = String::new();
        for row in 0..self.size().0 as usize {
            let mut line = String::new();
            for cell in self.row(row) {
                if !cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                    let mut symbol = [0; SYMBOL_CAPACITY];
                    line.push_str(symbol_of(cell, &mut symbol));
                }
            }
            out.push_str(line.trim_end());
            out.push('\n');
        }
        out
    }
}

/// The grapheme in a cell, as much of it as a cell of ph's screen holds.
fn symbol_of<'a>(cell: &TermCell, buffer: &'a mut [u8; SYMBOL_CAPACITY]) -> &'a str {
    // A tab is remembered where it began; the columns it crossed are spaces.
    let first = if cell.c == '\t' { ' ' } else { cell.c };
    let mut length = 0;
    for &c in std::iter::once(&first).chain(cell.zerowidth().into_iter().flatten()) {
        if length + c.len_utf8() > SYMBOL_CAPACITY {
            break;
        }
        length += c.encode_utf8(&mut buffer[length..]).len();
    }
    std::str::from_utf8(&buffer[..length]).expect("whole characters were written")
}

/// The terminal's own 16 colours stay the terminal's. `None` is its default.
fn color(color: TermColor) -> Option<Color> {
    Some(match color {
        TermColor::Spec(Rgb { r, g, b }) => Color::Rgb(r, g, b),
        TermColor::Indexed(n) => Color::Indexed(n),
        TermColor::Named(name) => match name {
            n if (n as usize) < 16 => Color::Indexed(n as u8),
            NamedColor::DimBlack => Color::Indexed(0),
            NamedColor::DimRed => Color::Indexed(1),
            NamedColor::DimGreen => Color::Indexed(2),
            NamedColor::DimYellow => Color::Indexed(3),
            NamedColor::DimBlue => Color::Indexed(4),
            NamedColor::DimMagenta => Color::Indexed(5),
            NamedColor::DimCyan => Color::Indexed(6),
            NamedColor::DimWhite => Color::Indexed(7),
            _ => return None,
        },
    })
}

/// The emulator with graphemes kept whole. Everything but printing passes straight through.
struct Printer<'a> {
    term: &'a mut Term<Answers>,
    cluster: &'a mut Cluster,
    answers: &'a Answers,
}

impl Printer<'_> {
    /// Add `c` to the last grapheme, if it is part of it.
    fn join(&mut self, c: char) -> bool {
        let Some(at) = self.cluster.at else {
            return false;
        };
        if c.is_ascii() {
            return false;
        }
        let length = self.cluster.text.len();
        self.cluster.text.push(c);
        if self.cluster.text.graphemes(true).nth(1).is_some() {
            self.cluster.text.truncate(length);
            return false;
        }
        let columns = self.term.columns();
        let grid = self.term.grid_mut();
        let cell = &mut grid[at.line][at.column];
        cell.push_zerowidth(c);
        // A flag, or a symbol asked to look like an emoji, grows to two columns.
        if !cell.flags.contains(Flags::WIDE_CHAR)
            && self.cluster.text.width() > 1
            && at.column.0 + 1 < columns
        {
            cell.flags.insert(Flags::WIDE_CHAR);
            let mut spacer = cell.clone();
            spacer.c = ' ';
            spacer.extra = None;
            spacer.flags.remove(Flags::WIDE_CHAR);
            spacer.flags.insert(Flags::WIDE_CHAR_SPACER);
            grid[at.line][at.column + 1] = spacer;
            if at.column.0 + 2 < columns {
                grid.cursor.point.column = at.column + 2;
                grid.cursor.input_needs_wrap = false;
            } else {
                grid.cursor.point.column = at.column + 1;
                grid.cursor.input_needs_wrap = true;
            }
        }
        true
    }
}

macro_rules! pass {
    ($($name:ident($($arg:ident: $type:ty),*);)*) => {$(
        fn $name(&mut self, $($arg: $type),*) {
            self.cluster.at = None;
            Handler::$name(self.term, $($arg),*)
        }
    )*};
}

impl Handler for Printer<'_> {
    fn input(&mut self, c: char) {
        if self.join(c) {
            return;
        }
        Handler::input(self.term, c);
        if c.width().unwrap_or(0) == 0 {
            return;
        }
        let grid = self.term.grid();
        let mut at = grid.cursor.point;
        if !grid.cursor.input_needs_wrap {
            at.column = Column(at.column.0.saturating_sub(1));
        }
        if grid[at.line][at.column]
            .flags
            .contains(Flags::WIDE_CHAR_SPACER)
        {
            at.column = Column(at.column.0.saturating_sub(1));
        }
        self.cluster.at = Some(at);
        self.cluster.text.clear();
        self.cluster.text.push(c);
    }

    fn report_private_mode(&mut self, mode: PrivateMode) {
        match mode {
            PrivateMode::Unknown(CLUSTERS) => self.answers.send(format!("\x1b[?{CLUSTERS};3$y")),
            mode => Handler::report_private_mode(self.term, mode),
        }
    }

    // Colour and links change between the parts of a grapheme without breaking it.
    fn terminal_attribute(&mut self, attr: Attr) {
        Handler::terminal_attribute(self.term, attr);
    }

    fn set_hyperlink(&mut self, link: Option<Hyperlink>) {
        Handler::set_hyperlink(self.term, link);
    }

    pass! {
        set_title(title: Option<String>);
        set_cursor_style(style: Option<CursorStyle>);
        set_cursor_shape(shape: CursorShape);
        goto(line: i32, column: usize);
        goto_line(line: i32);
        goto_col(column: usize);
        insert_blank(count: usize);
        move_up(count: usize);
        move_down(count: usize);
        identify_terminal(intermediate: Option<char>);
        device_status(arg: usize);
        move_forward(columns: usize);
        move_backward(columns: usize);
        move_down_and_cr(rows: usize);
        move_up_and_cr(rows: usize);
        put_tab(count: u16);
        backspace();
        carriage_return();
        linefeed();
        bell();
        substitute();
        newline();
        set_horizontal_tabstop();
        scroll_up(lines: usize);
        scroll_down(lines: usize);
        insert_blank_lines(lines: usize);
        delete_lines(lines: usize);
        erase_chars(count: usize);
        delete_chars(count: usize);
        move_backward_tabs(count: u16);
        move_forward_tabs(count: u16);
        save_cursor_position();
        restore_cursor_position();
        clear_line(mode: LineClearMode);
        clear_screen(mode: ClearMode);
        clear_tabs(mode: TabulationClearMode);
        set_tabs(interval: u16);
        reset_state();
        reverse_index();
        set_mode(mode: Mode);
        unset_mode(mode: Mode);
        report_mode(mode: Mode);
        set_private_mode(mode: PrivateMode);
        unset_private_mode(mode: PrivateMode);
        set_scrolling_region(top: usize, bottom: Option<usize>);
        set_keypad_application_mode();
        unset_keypad_application_mode();
        set_active_charset(index: CharsetIndex);
        configure_charset(index: CharsetIndex, charset: StandardCharset);
        set_color(index: usize, color: Rgb);
        dynamic_color_sequence(prefix: String, index: usize, terminator: &str);
        reset_color(index: usize);
        clipboard_store(clipboard: u8, data: &[u8]);
        clipboard_load(clipboard: u8, terminator: &str);
        decaln();
        push_title();
        pop_title();
        text_area_size_pixels();
        text_area_size_chars();
        report_keyboard_mode();
        push_keyboard_mode(mode: KeyboardModes);
        pop_keyboard_modes(count: u16);
        set_keyboard_mode(mode: KeyboardModes, behavior: KeyboardModesApplyBehavior);
        set_modify_other_keys(mode: ModifyOtherKeys);
        report_modify_other_keys();
        set_scp(path: ScpCharPath, mode: ScpUpdateMode);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{channel, Receiver};

    use super::*;
    use crate::ide::look::Look;
    use tui::buffer::Buffer as Surface;

    pub fn screen(rows: u16, columns: u16) -> (Screen, Receiver<Vec<u8>>) {
        let (input, sent) = channel();
        let answers = Answers {
            input,
            colors: Default::default(),
        };
        (Screen::new(rows, columns, answers), sent)
    }

    fn drawn(screen: &Screen) -> Surface {
        let (rows, columns) = screen.size();
        let area = Rect::new(0, 0, columns, rows);
        let mut surface = Surface::empty(area);
        let mut paint = Paint::new(&mut surface, Look::of(&Default::default()));
        screen.draw(area, &mut paint, [200.0; 3]);
        surface
    }

    const EMOJI: [&str; 9] = [
        "👍🏽", // skin tone
        "🇳🇴", // flag
        "👨‍👩‍👧", // joined
        "👨🏽‍💻", // joined, with a skin tone
        "🏳️‍🌈", // joined, after a variation selector
        "❤️", // made an emoji by a variation selector
        "1️⃣", // keycap
        "👨🏽‍👩🏽‍👧🏽‍👦🏽", // longer than a cell of ph's screen holds
        "🏴󠁧󠁢󠁳󠁣󠁴󠁿", // flag made of tags
    ];

    #[test]
    fn an_emoji_takes_two_columns_and_shifts_nothing() {
        for emoji in EMOJI {
            let (mut s, _sent) = screen(2, 20);
            s.process(format!("a{emoji}b\x1b[6n").as_bytes());
            let surface = drawn(&s);
            let cell = &surface[(1, 0)];
            assert_eq!(cell.width(), 2, "{emoji}");
            assert!(
                emoji.starts_with(cell.symbol.as_str()),
                "{emoji}: {}",
                cell.symbol
            );
            assert_eq!(surface[(0, 0)].symbol.as_str(), "a");
            assert_eq!(surface[(3, 0)].symbol.as_str(), "b", "{emoji}");
            assert_eq!(s.cursor().map(|c| (c.0, c.1)), Some((0, 4)), "{emoji}");
        }
    }

    #[test]
    fn graphemes_hold_together_however_the_bytes_arrive() {
        for emoji in EMOJI {
            let (mut s, _sent) = screen(2, 20);
            for byte in format!("{emoji}\x1b[31m|").bytes() {
                s.process(&[byte]);
            }
            assert_eq!(drawn(&s)[(2, 0)].symbol.as_str(), "|", "{emoji}");
        }
        // Colour between the parts does not break them.
        let (mut s, _sent) = screen(2, 20);
        s.process("👍\x1b[31m🏽|".as_bytes());
        assert_eq!(s.text().lines().next(), Some("👍🏽|"));
    }

    #[test]
    fn neighbours_stay_apart() {
        let (mut s, _sent) = screen(3, 20);
        s.process("🇳🇴🇸🇪🇩|\r\n👍👍|\r\ne\u{301}x|".as_bytes());
        let surface = drawn(&s);
        assert_eq!(surface[(0, 0)].symbol.as_str(), "🇳🇴");
        assert_eq!(surface[(2, 0)].symbol.as_str(), "🇸🇪");
        assert_eq!(surface[(4, 0)].symbol.as_str(), "🇩");
        assert_eq!(surface[(5, 0)].symbol.as_str(), "|");
        assert_eq!(surface[(4, 1)].symbol.as_str(), "|");
        assert_eq!(surface[(0, 2)].symbol.as_str(), "e\u{301}");
        assert_eq!(surface[(2, 2)].symbol.as_str(), "|");
        // Moving the cursor in between ends a grapheme.
        let (mut s, _sent) = screen(2, 20);
        s.process("👍\x1b[1;5H🏽".as_bytes());
        assert_eq!(drawn(&s)[(4, 0)].symbol.as_str(), "🏽");
    }

    #[test]
    fn emoji_at_the_end_of_a_row() {
        for emoji in EMOJI {
            for columns in [3, 4, 5] {
                let (mut s, _sent) = screen(4, columns);
                s.process(format!("abc{emoji}{emoji}z").as_bytes());
                drawn(&s);
                assert!(s.text().contains('z'), "{emoji} {columns}: {}", s.text());
            }
        }
    }

    #[test]
    fn a_program_gets_its_questions_answered() {
        let (mut s, sent) = screen(5, 20);
        s.process(b"ab\x1b[6n\x1b[c\x1b[?2027$p\x1b[?u\x1b[>1u\x1b[?u");
        let answers: Vec<String> = sent
            .try_iter()
            .map(|a| String::from_utf8(a).unwrap())
            .collect();
        assert_eq!(
            answers,
            [
                "\x1b[1;3R",
                "\x1b[?6c",
                "\x1b[?2027;3$y",
                "\x1b[?0u",
                "\x1b[?1u"
            ]
        );
        s.process(b"\x1b]11;?\x07");
        assert_eq!(sent.try_recv().unwrap(), b"\x1b]11;rgb:2626/3636/4040\x07");
    }

    #[test]
    fn old_lines_can_be_scrolled_back_to() {
        let (mut s, _sent) = screen(3, 10);
        for n in 0..10 {
            s.process(format!("{n}\r\n").as_bytes());
        }
        assert_eq!(s.text(), "8\n9\n\n");
        s.scroll(3);
        assert_eq!((s.scrolled(), s.text().as_str()), (3, "5\n6\n7\n"));
        assert_eq!(s.cursor(), None);
        s.scroll(0);
        assert_eq!(s.scrolled(), 0);
    }

    #[test]
    fn resizing_keeps_the_text() {
        let line = "hello 👨‍👩‍👧 world";
        let (mut s, _sent) = screen(4, 20);
        s.process(format!("{line}\r\n$ ").as_bytes());
        // Too narrow for the line: it wraps, and its start moves up out of view.
        s.resize(6, 8);
        s.scroll(20);
        assert!(
            s.text().starts_with("hello 👨‍👩‍👧\n world\n$"),
            "{:?}",
            s.text()
        );
        s.scroll(0);
        s.resize(4, 20);
        assert_eq!(s.text(), format!("{line}\n$\n\n\n"));
        s.resize(0, 0);
        drawn(&s);
    }
}
