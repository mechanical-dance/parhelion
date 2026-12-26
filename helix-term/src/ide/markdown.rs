//! The Markdown viewer (Space m): the file in a split, rendered, with a row for a cursor. It
//! folds at headings and searches what it shows.

use std::{collections::HashMap, sync::Arc};

use arc_swap::ArcSwap;
use helix_core::{
    syntax,
    unicode::{segmentation::UnicodeSegmentation, width::UnicodeWidthStr},
    Position,
};
use helix_view::{
    document::Mode,
    graphics::{CursorKind, Rect, Style},
    input::{KeyEvent, MouseEvent, MouseEventKind},
    keyboard::{KeyCode, KeyModifiers},
    DocumentId, Editor, Theme, ViewId,
};
use tui::text::{Span, Spans};

use super::{frame::Frame, paint::*};
use crate::{commands::Context, ui::EditorView, ui::Markdown};

const HINT: &str = "j k move  Tab fold  Shift+Tab fold all  / search  n N next  q close";

/// The theme scopes the rendering reads.
const SCOPES: [&str; 11] = [
    "ui.text",
    "markup.raw.inline",
    "punctuation.special",
    "markup.list.unnumbered",
    "markup.list.numbered",
    "markup.heading.1",
    "markup.heading.2",
    "markup.heading.3",
    "markup.heading.4",
    "markup.heading.5",
    "markup.heading.6",
];

struct Section {
    /// Of its heading, 1 to 6; 0 for what comes before the first.
    level: usize,
    source: String,
    /// Its heading, and how many sections before it have the same one: what it is known by when
    /// the file changes.
    name: (String, usize),
    /// Rendered. The first of a heading's section is the heading.
    lines: Vec<Spans<'static>>,
    folded: bool,
}

/// One row on the screen: a line of a section, or a part of one that had to wrap.
struct Row {
    section: usize,
    line: usize,
    part: usize,
    spans: Spans<'static>,
}

impl Row {
    fn text(&self) -> String {
        self.spans.0.iter().map(|s| s.content.as_ref()).collect()
    }
}

#[derive(PartialEq, Debug)]
enum Taken {
    /// Not the viewer's key.
    No,
    Yes,
    Close,
}

pub struct Preview {
    view: ViewId,
    doc: DocumentId,
    version: i32,
    styles: Vec<Style>,
    sections: Vec<Section>,
    /// What can be seen, for `size`.
    rows: Vec<Row>,
    /// Columns for text, and rows.
    size: (u16, u16),
    top: usize,
    cursor: usize,
    /// The search being typed.
    query: Option<String>,
    /// What was last searched for, and the lines that have it.
    needle: String,
    matches: Vec<(usize, usize)>,
    current: usize,
    /// Something to say on the bottom line.
    said: Option<String>,
}

/// Cut at headings, leaving alone what looks like one inside a code block.
fn split(source: &str) -> Vec<(usize, String)> {
    let mut out = vec![(0, String::new())];
    let mut fenced = false;
    for line in source.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fenced = !fenced;
        }
        let hashes = trimmed.chars().take_while(|&c| c == '#').count();
        if !fenced && (1..=6).contains(&hashes) && trimmed[hashes..].starts_with(' ') {
            out.push((hashes, String::new()));
        }
        let (_, text) = out.last_mut().expect("there is always one");
        text.push_str(line);
        text.push('\n');
    }
    out
}

fn render(
    source: &str,
    loader: &Arc<ArcSwap<syntax::Loader>>,
    theme: &Theme,
) -> Vec<Spans<'static>> {
    let markdown = Markdown::new(source.replace('\t', "    "), loader.clone());
    let lines = markdown.parse(Some(theme)).lines.into_iter().map(|line| {
        let spans = line.0.into_iter();
        let owned = spans.map(|s| Span::styled(s.content.into_owned(), s.style));
        Spans::from(owned.collect::<Vec<_>>())
    });
    lines.collect()
}

/// Break a line between words so that no part is wider than `width`.
fn wrap(spans: &[Span], width: usize) -> Vec<Spans<'static>> {
    let cells: Vec<(&str, Style)> = spans
        .iter()
        .flat_map(|s| s.content.graphemes(true).map(move |g| (g, s.style)))
        .collect();
    let mut out = Vec::new();
    let mut start = 0;
    while start < cells.len() {
        let (mut end, mut used, mut space) = (start, 0, None);
        let indent = cells[start..].iter().take_while(|c| c.0 == " ").count();
        while end < cells.len() && used + cells[end].0.width() <= width {
            if cells[end].0 == " " && end >= start + indent {
                space = Some(end);
            }
            used += cells[end].0.width();
            end += 1;
        }
        if end == start {
            end += 1;
        } else if end < cells.len() && cells[end].0 != " " {
            end = space.map_or(end, |at| at + 1);
        }
        let mut part: Vec<Span<'static>> = Vec::new();
        for &(g, style) in &cells[start..end] {
            match part.last_mut() {
                Some(span) if span.style == style => span.content.to_mut().push_str(g),
                _ => part.push(Span::styled(g.to_owned(), style)),
            }
        }
        out.push(Spans::from(part));
        start = end;
        while start < cells.len() && cells[start].0 == " " {
            start += 1;
        }
    }
    if out.is_empty() {
        out.push(Spans::default());
    }
    out
}

fn styles(theme: &Theme) -> Vec<Style> {
    SCOPES.iter().map(|s| theme.get(s)).collect()
}

impl Preview {
    fn new(editor: &Editor) -> Self {
        let (view, doc) = current_ref!(editor);
        let mut preview = Self {
            view: view.id,
            doc: doc.id(),
            version: doc.version(),
            styles: Vec::new(),
            sections: Vec::new(),
            rows: Vec::new(),
            size: (0, 0),
            top: 0,
            cursor: 0,
            query: None,
            needle: String::new(),
            matches: Vec::new(),
            current: 0,
            said: None,
        };
        preview.read(editor);
        preview
    }

    /// Render the document as it is now, but not again what is the same. What was folded stays
    /// folded, and the cursor in its section.
    fn read(&mut self, editor: &Editor) {
        let Some(doc) = editor.document(self.doc) else {
            return;
        };
        let text = doc.text().to_string();
        self.version = doc.version();
        let styles = styles(&editor.theme);
        let same_look = self.styles == styles;
        self.styles = styles;

        let here = self.rows.get(self.cursor).map(|row| row.section);
        let here = here.map(|section| self.sections[section].name.clone());
        let mut folded = HashMap::new();
        let mut rendered: HashMap<String, Vec<Spans<'static>>> = HashMap::new();
        for section in self.sections.drain(..) {
            folded.insert(section.name, section.folded);
            if same_look {
                rendered.insert(section.source, section.lines);
            }
        }
        let mut counts: HashMap<String, usize> = HashMap::new();
        for (level, source) in split(&text) {
            let heading = match level {
                0 => String::new(),
                _ => source.lines().next().unwrap_or_default().to_string(),
            };
            let count = counts.entry(heading.clone()).or_default();
            let name = (heading, *count);
            *count += 1;
            let lines = rendered.remove(&source);
            self.sections.push(Section {
                level,
                lines: lines.unwrap_or_else(|| render(&source, &editor.syn_loader, &editor.theme)),
                source,
                folded: folded.get(&name).copied().unwrap_or(false),
                name,
            });
        }
        let last = self.sections.len() - 1;
        let now = here.and_then(|name| self.sections.iter().position(|s| s.name == name));
        if let Some(row) = self.rows.get_mut(self.cursor) {
            row.section = now.unwrap_or(row.section.min(last));
        }
        self.find();
        self.current = self.current.min(self.matches.len().saturating_sub(1));
        self.lay_out();
    }

    /// The viewer is over as soon as its split is gone or shows something else, or when typing
    /// starts there: that would go into a file that can't be seen.
    fn alive(&self, editor: &Editor) -> bool {
        editor.tree.contains(self.view)
            && editor.tree.get(self.view).doc == self.doc
            && !(editor.tree.focus == self.view && editor.mode() == Mode::Insert)
    }

    /// Where it is drawn: its split, above the status line.
    fn area(&self, editor: &Editor) -> Rect {
        editor.tree.get(self.view).area.clip_bottom(1)
    }

    // ------------------------------------------------------------ rows

    /// Work out the rows again, keeping the cursor on what it was on.
    fn lay_out(&mut self) {
        let at = self.rows.get(self.cursor);
        let at = at.map(|r| (r.section, r.line, r.part));
        let width = (self.size.0 as usize).max(1);
        let mut rows = Vec::new();
        let mut hidden_below = None;
        for (section, s) in self.sections.iter().enumerate() {
            if hidden_below.is_some_and(|level| s.level > level) {
                continue;
            }
            hidden_below = s.folded.then_some(s.level);
            let shown = if s.folded { 1 } else { s.lines.len() };
            for (line, spans) in s.lines.iter().take(shown).enumerate() {
                let mut spans = spans.0.clone();
                if line == 0 && s.level > 0 {
                    spans.insert(0, Span::raw(if s.folded { "▸ " } else { "▾ " }));
                }
                for (part, spans) in wrap(&spans, width).into_iter().enumerate() {
                    rows.push(Row {
                        section,
                        line,
                        part,
                        spans,
                    });
                }
            }
        }
        self.rows = rows;
        if let Some((section, line, part)) = at {
            // The same row, or the last one before where it was.
            let found = self
                .rows
                .iter()
                .rposition(|r| (r.section, r.line, r.part) <= (section, line, part));
            self.cursor = found.unwrap_or(0);
        }
        self.cursor = self.cursor.min(self.rows.len().saturating_sub(1));
        self.follow();
    }

    fn page(&self) -> usize {
        (self.size.1 as usize).max(1)
    }

    fn max_top(&self) -> usize {
        self.rows.len().saturating_sub(self.page())
    }

    /// Whether two rows are parts of one line.
    fn one_line(&self, a: usize, b: usize) -> bool {
        let line = |i: usize| self.rows.get(i).map(|r| (r.section, r.line));
        line(a) == line(b)
    }

    /// Scroll so that the cursor can be seen, with the whole line it is on if that fits.
    fn follow(&mut self) {
        let mut last = self.cursor;
        while last + 1 < self.rows.len() && self.one_line(last + 1, self.cursor) {
            last += 1;
        }
        let low = (last + 1).saturating_sub(self.page()).min(self.cursor);
        self.top = self.top.clamp(low, self.cursor).min(self.max_top());
    }

    /// Move by lines of the text, however many rows each takes.
    fn move_cursor(&mut self, by: isize) {
        let starts = self.rows.iter().enumerate().filter(|(_, r)| r.part == 0);
        let starts: Vec<usize> = starts.map(|(i, _)| i).collect();
        let at = starts.partition_point(|&i| i <= self.cursor);
        let to = at.saturating_sub(1).saturating_add_signed(by);
        self.cursor = starts
            .get(to.min(starts.len().saturating_sub(1)))
            .copied()
            .unwrap_or(0);
        self.follow();
    }

    /// Scroll with the wheel, taking the cursor along when it would leave.
    fn scroll(&mut self, by: isize) {
        self.top = self.top.saturating_add_signed(by).min(self.max_top());
        let last = (self.top + self.page() - 1).min(self.rows.len().saturating_sub(1));
        self.cursor = self.cursor.clamp(self.top.min(last), last);
    }

    fn row_of(&self, section: usize, line: usize) -> Option<usize> {
        self.rows
            .iter()
            .position(|r| r.section == section && r.line == line)
    }

    // ------------------------------------------------------------ folding

    /// The section, and those it is nested in, from the outside in.
    fn path(&self, section: usize) -> Vec<usize> {
        let mut path = vec![section];
        let mut level = self.sections[section].level;
        for i in (0..section).rev() {
            let l = self.sections[i].level;
            if l > 0 && l < level {
                path.push(i);
                level = l;
            }
        }
        path.reverse();
        path
    }

    /// Put the cursor on the heading of a section, or on that of what hides it.
    fn go_to_heading(&mut self, section: usize) {
        let mut path = self.path(section).into_iter().rev();
        self.cursor = path.find_map(|s| self.row_of(s, 0)).unwrap_or(0);
        self.follow();
    }

    fn fold(&mut self) {
        let Some(section) = self.rows.get(self.cursor).map(|r| r.section) else {
            return;
        };
        let s = &mut self.sections[section];
        if s.level == 0 {
            self.said = Some("There is no heading to fold here".into());
            return;
        }
        s.folded = !s.folded;
        let folded = s.folded;
        self.lay_out();
        if folded {
            self.go_to_heading(section);
        }
    }

    /// Open everything if anything is folded, else fold it all.
    fn fold_all(&mut self) {
        let Some(section) = self.rows.get(self.cursor).map(|r| r.section) else {
            return;
        };
        let any = self.sections.iter().any(|s| s.folded);
        for s in self.sections.iter_mut().filter(|s| s.level > 0) {
            s.folded = !any;
        }
        self.lay_out();
        self.go_to_heading(section);
    }

    // ------------------------------------------------------------ search

    /// Look for the needle in everything, folded or not.
    fn find(&mut self) {
        self.matches.clear();
        if self.needle.is_empty() {
            return;
        }
        for (section, s) in self.sections.iter().enumerate() {
            for (line, spans) in s.lines.iter().enumerate() {
                let text: String = spans.0.iter().map(|s| s.content.as_ref()).collect();
                if text.to_lowercase().contains(&self.needle) {
                    self.matches.push((section, line));
                }
            }
        }
    }

    fn search(&mut self, query: &str) {
        self.needle = query.to_lowercase();
        self.find();
        if self.needle.is_empty() {
            return;
        }
        // The first from the cursor down, else the first of all.
        let here = self.rows.get(self.cursor);
        let here = here.map_or((0, 0), |r| (r.section, r.line));
        self.current = self.matches.iter().position(|&m| m >= here).unwrap_or(0);
        if self.matches.is_empty() {
            self.said = Some(format!("Nothing has \"{query}\""));
        } else {
            self.show_match();
        }
    }

    /// Go to the current match, unfolding whatever hides it.
    fn show_match(&mut self) {
        let (section, line) = self.matches[self.current];
        let mut path = self.path(section);
        // A match in a heading needs only what is around it open.
        if line == 0 {
            path.pop();
        }
        for s in path {
            self.sections[s].folded = false;
        }
        self.lay_out();
        let parts = self.rows.iter().enumerate();
        let mut parts = parts.filter(|(_, r)| r.section == section && r.line == line);
        let first = parts.next().map_or(0, |(i, _)| i);
        let has = |r: &Row| r.text().to_lowercase().contains(&self.needle);
        self.cursor = match has(&self.rows[first]) {
            true => first,
            false => parts.find(|(_, r)| has(r)).map_or(first, |(i, _)| i),
        };
        self.follow();
        self.said = Some(format!(
            "Match {} of {}",
            self.current + 1,
            self.matches.len()
        ));
    }

    /// The next or previous match; without a search, the next or previous heading.
    fn step(&mut self, back: bool) {
        let n = self.matches.len();
        if n > 0 {
            self.current = (self.current + if back { n - 1 } else { 1 }) % n;
            self.show_match();
            return;
        }
        let heading = |r: &Row| r.line == 0 && r.part == 0 && self.sections[r.section].level > 0;
        let found = match back {
            false => (self.cursor + 1..self.rows.len()).find(|&i| heading(&self.rows[i])),
            true => (0..self.cursor).rev().find(|&i| heading(&self.rows[i])),
        };
        match found {
            Some(i) => {
                self.cursor = i;
                self.follow();
            }
            None => {
                let which = if back { "first" } else { "last" };
                self.said = Some(format!("This is the {which} heading"));
            }
        }
    }

    // ------------------------------------------------------------ keys

    /// The keys are those of the first viewer, `markdown_view.rs` on the old `main`, down to
    /// which ones it passes on. The user knows them by heart.
    fn key(&mut self, key: KeyEvent) -> Taken {
        if let Some(mut query) = self.query.take() {
            match key.code {
                KeyCode::Esc => {}
                KeyCode::Enter => self.search(&query),
                code => {
                    match code {
                        KeyCode::Backspace => {
                            query.pop();
                        }
                        KeyCode::Char(c) => query.push(c),
                        _ => {}
                    }
                    self.query = Some(query);
                }
            }
            return Taken::Yes;
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let ours = ctrl && matches!(key.code, KeyCode::Char('d' | 'u' | 'f' | 'b'));
        let held = KeyModifiers::CONTROL | KeyModifiers::ALT;
        if key.modifiers.intersects(held) && !ours {
            return Taken::No;
        }
        let page = self.page() as isize;
        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => return Taken::Close,
            KeyCode::Char('j') | KeyCode::Down => self.move_cursor(1),
            KeyCode::Char('k') | KeyCode::Up => self.move_cursor(-1),
            KeyCode::Char('d') if ctrl => self.move_cursor(page / 2),
            KeyCode::Char('u') if ctrl => self.move_cursor(-(page / 2)),
            KeyCode::Char('f') if ctrl => self.move_cursor(page),
            KeyCode::Char('b') if ctrl => self.move_cursor(-page),
            KeyCode::PageDown => self.move_cursor(page),
            KeyCode::PageUp => self.move_cursor(-page),
            KeyCode::Char('g') | KeyCode::Home => self.move_cursor(isize::MIN),
            KeyCode::Char('G') | KeyCode::End => self.move_cursor(isize::MAX),
            KeyCode::Tab if key.modifiers.contains(KeyModifiers::SHIFT) => self.fold_all(),
            KeyCode::Tab => self.fold(),
            KeyCode::Char('/') => self.query = Some(String::new()),
            KeyCode::Char('n') => self.step(false),
            KeyCode::Char('N') => self.step(true),
            _ => return Taken::No,
        }
        Taken::Yes
    }

    // ------------------------------------------------------------ drawing

    fn draw(&mut self, area: Rect, focused: bool, paint: &mut Paint, editor: &Editor) {
        let size = (area.width.saturating_sub(3), area.height);
        let changed = editor
            .document(self.doc)
            .is_some_and(|doc| doc.version() != self.version);
        if changed || self.styles != styles(&editor.theme) {
            self.size = size;
            self.read(editor);
        } else if self.size != size {
            self.size = size;
            self.lay_out();
        }
        paint
            .surface
            .clear_with(area, editor.theme.get("ui.background"));
        for (y, i) in (area.y..area.bottom()).zip(self.top..self.rows.len()) {
            let (mut x, end) = (area.x + 2, area.right().saturating_sub(1));
            for span in &self.rows[i].spans.0 {
                let room = end.saturating_sub(x) as usize;
                x = paint
                    .surface
                    .set_stringn(x, y, &span.content, room, span.style)
                    .0;
            }
            if self.one_line(i, self.cursor) {
                paint.pick(Rect::new(area.x, y, area.width, 1), focused);
            }
        }
    }
}

// ---------------------------------------------------------------- in the frame

impl Frame {
    pub fn open_preview(&mut self, editor: &Editor) {
        self.set_focus(None);
        self.preview = Some(Preview::new(editor));
    }

    /// The viewer, if keys go to it.
    fn reading(&mut self, editor: &Editor) -> Option<&mut Preview> {
        let focused = self.focus().is_none();
        self.preview
            .as_mut()
            .filter(|p| focused && p.alive(editor) && editor.tree.focus == p.view)
    }

    /// Offer the viewer a key. False leaves it to the editor.
    pub(super) fn preview_key(&mut self, key: KeyEvent, editor: &mut Editor) -> bool {
        let Some(preview) = self.reading(editor) else {
            return false;
        };
        let taken = preview.key(key);
        if taken == Taken::No {
            return false;
        }
        let said = preview.said.take();
        if taken == Taken::Close {
            self.preview = None;
        }
        editor.count = None;
        editor.status_msg = None;
        if let Some(said) = said {
            editor.set_status(said);
        }
        true
    }

    /// Nothing is pasted into a file that can't be seen.
    pub(super) fn preview_paste(&mut self, text: &str, editor: &Editor) -> bool {
        let Some(preview) = self.reading(editor) else {
            return false;
        };
        if let Some(query) = &mut preview.query {
            query.extend(text.chars().filter(|c| !c.is_control()));
        }
        true
    }

    /// The wheel and clicks over the viewer. None for anything else.
    pub(super) fn preview_mouse(&mut self, m: &MouseEvent, editor: &mut Editor) -> Option<ViewId> {
        let preview = self.preview.as_mut().filter(|p| p.alive(editor))?;
        if !has(preview.area(editor), m.column, m.row) {
            return None;
        }
        match m.kind {
            MouseEventKind::ScrollUp => preview.scroll(-3),
            MouseEventKind::ScrollDown => preview.scroll(3),
            MouseEventKind::Down(_) => {}
            MouseEventKind::Drag(_) | MouseEventKind::Up(_) if self.grab.is_none() => {}
            _ => return None,
        }
        Some(preview.view)
    }

    pub(super) fn draw_preview(&mut self, paint: &mut Paint, editor: &Editor) {
        if self.preview.as_ref().is_some_and(|p| !p.alive(editor)) {
            self.preview = None;
        }
        let focused = self.focus().is_none();
        self.search_cursor = None;
        self.reading = false;
        let screen = self.screen();
        let Some(preview) = &mut self.preview else {
            return;
        };
        let here = editor.tree.focus == preview.view;
        let area = preview.area(editor);
        preview.draw(area, focused && here, paint, editor);
        self.reading = focused && here;
        if let Some(query) = preview.query.as_ref().filter(|_| self.reading) {
            // After the slash on the bottom line.
            let at = Position::new(screen.height.saturating_sub(1) as usize, 0);
            let col = 2 + width(query) as usize;
            self.search_cursor = Some(Position { col, ..at });
        }
    }

    /// What the bottom line says while the viewer has the keys.
    pub(super) fn preview_hint(&self) -> Option<String> {
        let preview = self.preview.as_ref().filter(|_| self.reading)?;
        Some(match &preview.query {
            Some(query) => format!("/{query}"),
            None => HINT.into(),
        })
    }

    /// The terminal's cursor while the viewer has the keys: only in a search.
    pub(super) fn preview_cursor(&self) -> Option<(Option<Position>, CursorKind)> {
        let kind = match self.search_cursor {
            Some(_) => CursorKind::Bar,
            None => CursorKind::Hidden,
        };
        self.reading.then_some((self.search_cursor, kind))
    }
}

pub fn markdown_view(cx: &mut Context) {
    cx.callback.push(Box::new(|compositor, cx| {
        if let Some(view) = compositor.find::<EditorView>() {
            view.frame.open_preview(cx.editor);
        }
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headings_cut_outside_code_blocks() {
        let parts = split("intro\n# One\n```\n# not one\n```\n## Two\n#three\n");
        let levels: Vec<_> = parts.iter().map(|p| p.0).collect();
        assert_eq!(levels, [0, 1, 2]);
    }

    #[test]
    fn lines_wrap_between_words() {
        let wrapped = |text: &str, width| {
            let parts = wrap(&[Span::raw(text.to_owned())], width);
            parts.into_iter().map(String::from).collect::<Vec<_>>()
        };
        assert_eq!(wrapped("one two three", 8), ["one two ", "three"]);
        assert_eq!(wrapped("one two", 7), ["one two"]);
        assert_eq!(wrapped("abcdefgh", 3), ["abc", "def", "gh"]);
        assert_eq!(wrapped("    indented", 8), ["    inde", "nted"]);
        assert_eq!(wrapped("日本語です", 4), ["日本", "語で", "す"]);
        assert_eq!(wrapped("", 4), [""]);
    }
}
