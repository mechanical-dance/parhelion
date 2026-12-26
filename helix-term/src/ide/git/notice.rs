//! A box that says what went wrong, with the program's own words. It takes no keys: typing goes
//! on where it was, and Esc closes the box on its way there.

use helix_view::{
    graphics::Rect,
    input::{MouseEvent, MouseEventKind},
    keyboard::KeyCode,
};
use tui::buffer::Buffer as Surface;

use super::super::{look::Look, paint::*};
use crate::compositor::{Component, Compositor, Context, Event, EventResult};

pub const ID: &str = "ph-git-notice";

/// The most of the program's words that are shown: the last ones say why.
const LINES: usize = 12;

pub struct Notice {
    title: String,
    words: String,
    /// Where it was drawn.
    area: Rect,
}

impl Notice {
    pub fn new(title: String, words: &str) -> Self {
        Self {
            title,
            words: words.into(),
            area: Rect::default(),
        }
    }
}

/// `text` in lines of at most `room` columns.
fn wrap(text: &str, room: u16) -> Vec<String> {
    let mut lines = Vec::new();
    for line in text.lines() {
        let line = line.replace('\t', "    ");
        let mut now = String::new();
        for word in line.trim_end().split_inclusive(' ') {
            if width(&now) + width(word.trim_end()) > room && !now.is_empty() {
                lines.push(std::mem::take(&mut now).trim_end().to_string());
            }
            now.extend(word.chars().filter(|c| !c.is_control()));
        }
        lines.push(now);
    }
    lines
}

impl Component for Notice {
    fn handle_event(&mut self, event: &Event, _: &mut Context) -> EventResult {
        let close = || {
            Some(Box::new(|c: &mut Compositor, _: &mut Context| {
                c.remove(ID);
            }) as _)
        };
        match event {
            Event::Key(key) if key.code == KeyCode::Esc => EventResult::Ignored(close()),
            Event::Mouse(MouseEvent {
                kind: MouseEventKind::Down(_),
                column,
                row,
                ..
            }) if has(self.area, *column, *row) => EventResult::Consumed(close()),
            _ => EventResult::Ignored(None),
        }
    }

    fn render(&mut self, screen: Rect, surface: &mut Surface, cx: &mut Context) {
        let look = Look::of(&cx.editor.theme);
        let mut p = Paint::new(surface, look);
        let wide = screen.width.saturating_sub(4).min(84);
        let room = wide.saturating_sub(4);
        if room < 10 {
            return;
        }
        let title = wrap(&self.title, room);
        let mut words = wrap(self.words.trim(), room);
        let most = LINES.min(screen.height.saturating_sub(title.len() as u16 + 6) as usize);
        words.drain(..words.len().saturating_sub(most));
        let gap = !words.is_empty() as u16;
        let high = (title.len() + words.len()) as u16 + gap + 3;
        let r = Rect::new(
            screen.width.saturating_sub(wide + 2),
            screen.height.saturating_sub(high + 2),
            wide,
            high,
        )
        .intersection(screen);
        self.area = r;
        p.fill(r, look.float);
        p.outline(r, look.error);
        let end = r.right().saturating_sub(2);
        let mut y = r.y + 1;
        for line in &title {
            p.put(r.x + 2, y, end, line, text(look.text, true));
            y += 1;
        }
        y += gap;
        for line in &words {
            p.put(r.x + 2, y, end, line, text(look.soft, false));
            y += 1;
        }
        p.right(end, y, "esc close", text(look.faint, false));
    }

    fn id(&self) -> Option<&'static str> {
        Some(ID)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_lines_wrap() {
        assert_eq!(wrap("one two three\nfour", 8), ["one two", "three", "four"]);
    }
}
