//! The theme list. Narrow, so the theme can be seen behind it as you move through the list.

use helix_core::{unicode::segmentation::UnicodeSegmentation, Position};
use helix_view::{
    graphics::{CursorKind, Rect},
    input::{MouseButton, MouseEventKind},
    keyboard::KeyModifiers,
    Editor,
};
use tui::buffer::Buffer as Surface;

use super::{
    look::{self, Look},
    paint::*,
};
use crate::{
    alt,
    compositor::{Component, Compositor, Context, Event, EventResult},
    ctrl, key, shift,
};

pub const ID: &str = "ph-theme-list";

struct Row {
    name: String,
    /// "light" or "dark".
    kind: &'static str,
}

pub struct ThemeList {
    rows: Vec<Row>,
    /// The rows that match, best first.
    found: Vec<usize>,
    query: String,
    selected: usize,
    /// First row on the screen, and where the rows are.
    top: usize,
    list: Rect,
    cursor: Position,
}

/// Letters of `q` in order somewhere in `s`; lower is better.
fn score(s: &str, q: &str) -> Option<usize> {
    if let Some(at) = s.find(q) {
        return Some(at);
    }
    let mut rest = s.chars();
    q.chars()
        .all(|c| rest.any(|x| x == c))
        .then_some(1000 + s.len())
}

/// Every word has to match, and `!word` leaves out whatever contains it.
fn matches(row: &Row, query: &str) -> Option<usize> {
    let name = row.name.to_lowercase();
    let mut total = 0;
    for word in query.split_whitespace() {
        match word.strip_prefix('!') {
            Some("") => {}
            Some(no) => {
                if name.contains(no) || row.kind.contains(no) {
                    return None;
                }
            }
            None => {
                total += score(&name, word).or(row.kind.contains(word).then_some(1000))?;
            }
        }
    }
    Some(total)
}

impl ThemeList {
    pub fn new(editor: &Editor) -> Self {
        let rows: Vec<Row> = look::names()
            .into_iter()
            .filter_map(|name| {
                let theme = look::load(&editor.theme_loader, &name)?;
                let kind = if look::is_light(&theme) {
                    "light"
                } else {
                    "dark"
                };
                Some(Row { name, kind })
            })
            .collect();
        let now = editor.theme.name();
        Self {
            selected: rows.iter().position(|r| r.name == now).unwrap_or(0),
            found: (0..rows.len()).collect(),
            rows,
            query: String::new(),
            top: 0,
            list: Rect::default(),
            cursor: Position::default(),
        }
    }

    fn area(screen: Rect) -> Rect {
        let w = 38.min(screen.width);
        let h = (screen.height * 7 / 10)
            .max(10)
            .min(screen.height.saturating_sub(2));
        Rect::new(
            (screen.width - w) / 2,
            ((screen.height - h) / 2).max(1),
            w,
            h,
        )
    }

    fn search(&mut self) {
        let query = self.query.to_lowercase();
        let mut found: Vec<(usize, usize)> = (0..self.rows.len())
            .filter_map(|i| Some((matches(&self.rows[i], &query)?, i)))
            .collect();
        found.sort();
        self.found = found.into_iter().map(|(_, i)| i).collect();
        (self.selected, self.top) = (0, 0);
    }

    fn name(&self) -> Option<&str> {
        let i = *self.found.get(self.selected)?;
        Some(&self.rows[i].name)
    }

    /// Show the selected theme. `keep` makes it the user's choice.
    fn wear(&self, editor: &mut Editor, keep: bool) {
        let Some(theme) = self.name().and_then(|n| editor.theme_loader.load(n).ok()) else {
            return;
        };
        let result = if keep {
            editor.set_theme(theme)
        } else {
            editor.set_theme_preview(theme)
        };
        if let Err(err) = result {
            editor.set_error(err.to_string());
        }
    }

    fn step(&mut self, by: isize, editor: &mut Editor) {
        let n = self.found.len() as isize;
        if n > 0 {
            self.selected = (self.selected as isize + by).rem_euclid(n) as usize;
            self.wear(editor, false);
        }
    }

    fn close(&self, editor: &mut Editor) -> EventResult {
        if let Err(err) = editor.unset_theme_preview() {
            editor.set_error(err.to_string());
        }
        Self::remove()
    }

    fn choose(&self, editor: &mut Editor) -> EventResult {
        if self.name().is_none() {
            return self.close(editor);
        }
        self.wear(editor, true);
        Self::remove()
    }

    fn remove() -> EventResult {
        EventResult::Consumed(Some(Box::new(|compositor: &mut Compositor, _| {
            compositor.remove(ID);
        })))
    }

    fn typed(&mut self, editor: &mut Editor) {
        self.search();
        self.wear(editor, false);
    }
}

impl Component for ThemeList {
    fn handle_event(&mut self, event: &Event, cx: &mut Context) -> EventResult {
        let editor = &mut *cx.editor;
        match event {
            Event::Key(key) => match *key {
                key!(Esc) | ctrl!('c') => return self.close(editor),
                key!(Enter) => return self.choose(editor),
                key!(Down) | key!(Tab) | ctrl!('n') => self.step(1, editor),
                key!(Up) | shift!(Tab) | ctrl!('p') => self.step(-1, editor),
                key!(Backspace) => {
                    if let Some((at, _)) = self.query.grapheme_indices(true).next_back() {
                        self.query.truncate(at);
                        self.typed(editor);
                    }
                }
                ctrl!('w') | alt!(Backspace) => {
                    let kept = self.query.trim_end();
                    let at = kept.rfind(' ').map_or(0, |i| i + 1);
                    self.query.truncate(at);
                    self.typed(editor);
                }
                ctrl!('u') => {
                    self.query.clear();
                    self.typed(editor);
                }
                k => {
                    if let (Some(c), true) =
                        (k.char(), (k.modifiers - KeyModifiers::SHIFT).is_empty())
                    {
                        self.query.push(c);
                        self.typed(editor);
                    }
                }
            },
            Event::Paste(s) => {
                self.query.push_str(s.lines().next().unwrap_or(""));
                self.typed(editor);
            }
            Event::Mouse(m) => match m.kind {
                MouseEventKind::Down(MouseButton::Left) => {
                    if !has(self.list, m.column, m.row) {
                        return self.close(editor);
                    }
                    let i = self.top + (m.row - self.list.y) as usize;
                    if i < self.found.len() {
                        self.selected = i;
                        return self.choose(editor);
                    }
                }
                MouseEventKind::ScrollDown if self.selected + 1 < self.found.len() => {
                    self.step(1, editor)
                }
                MouseEventKind::ScrollUp if self.selected > 0 => self.step(-1, editor),
                MouseEventKind::Moved => return EventResult::Ignored(None),
                _ => {}
            },
            _ => return EventResult::Ignored(None),
        }
        EventResult::Consumed(None)
    }

    fn render(&mut self, screen: Rect, surface: &mut Surface, cx: &mut Context) {
        let look = Look::of(&cx.editor.theme);
        let mut p = Paint::new(surface, look);
        let r = Self::area(screen);
        p.float(r);
        let end = r.right().saturating_sub(2);
        let count = format!("{} of {}", self.found.len(), self.rows.len());
        let stop = end.saturating_sub(width(&count) + 1);
        let faint = text(look.faint, false);
        let x = p.put(r.x + 2, r.y + 1, stop, "Theme", faint) + 1;
        let x = p.put(x, r.y + 1, stop, &self.query, text(look.text, true));
        self.cursor = Position::new(r.y as usize + 1, x as usize);
        p.right(end, r.y + 1, &count, faint);

        let list = r.clip_top(2).clip_bottom(1);
        self.list = list;
        let rows = list.height as usize;
        if rows == 0 {
            return;
        }
        self.top = self
            .top
            .min(self.selected)
            .max((self.selected + 1).saturating_sub(rows));
        for (n, &i) in self.found.iter().enumerate().skip(self.top).take(rows) {
            let y = list.y + (n - self.top) as u16;
            let (row, on) = (&self.rows[i], n == self.selected);
            if on {
                let at = Rect::new(list.x + 1, y, list.width.saturating_sub(2), 1);
                p.tint(at, look.accent, 0.15);
            }
            p.right(end, y, row.kind, faint);
            let ink = if on {
                look.text
            } else {
                mix(look.soft, look.text, 0.4)
            };
            let stop = end.saturating_sub(width(row.kind) + 1);
            p.put(list.x + 2, y, stop, &row.name, text(ink, on));
        }
        if self.found.is_empty() {
            let soft = text(look.soft, false);
            p.put(list.x + 2, list.y, end, "Nothing by that name", soft);
        }
        p.hint("type to narrow, !word to leave out  ↑↓ choose  enter keep  esc never mind");
    }

    fn cursor(&self, _: Rect, _: &Editor) -> (Option<Position>, CursorKind) {
        (Some(self.cursor), CursorKind::Bar)
    }

    fn id(&self) -> Option<&'static str> {
        Some(ID)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bang_leaves_matches_out() {
        let row = |name: &str, kind| Row {
            name: name.into(),
            kind,
        };
        let rows = [
            row("github_light", "light"),
            row("github_dark", "dark"),
            row("papercolor-light", "light"),
            row("nyxvamp-veil", "dark"),
            row("Flatwhite", "light"),
        ];
        let find = |q: &str| -> Vec<&str> {
            let all = rows.iter().filter(|r| matches(r, q).is_some());
            all.map(|r| r.name.as_str()).collect()
        };
        assert_eq!(find("!light"), ["github_dark", "nyxvamp-veil"]);
        assert_eq!(find("git !dark"), ["github_light"]);
        assert_eq!(find("light flat"), ["Flatwhite"]);
        assert_eq!(find("!").len(), 5);
        assert_eq!(find("nyx vl"), ["nyxvamp-veil"]);
    }
}
