//! Rendered Markdown drawn in the editor area (`markdown_view` command).
//!
//! The buffer's text is split at headings into sections; each section can be
//! folded. Scrolling, folding and `/` search work on the rendered lines.

use std::sync::Arc;

use arc_swap::ArcSwap;
use helix_core::syntax;
use helix_view::{
    graphics::{Rect, Style},
    input::{KeyCode, KeyEvent, KeyModifiers},
    Theme, ViewId,
};
use tui::{
    buffer::Buffer as Surface,
    text::{Span, Spans, Text},
    widgets::{Paragraph, Widget, Wrap},
};

use super::markdown::Markdown;

pub struct Section {
    /// Heading level (1-6); 0 for text before the first heading.
    level: usize,
    /// Rendered lines. For a heading section, line 0 is the heading.
    lines: Vec<Spans<'static>>,
    /// Markdown source of the section, kept so the lines can be rendered again.
    source: String,
    collapsed: bool,
}

#[derive(PartialEq, Eq)]
pub enum Action {
    None,
    Close,
    /// Not a viewer key: the editor handles it and the viewer stays open.
    Pass,
}

pub struct Preview {
    /// The split the viewer is drawn in; keys reach it only while this split is focused.
    pub view: ViewId,
    title: String,
    sections: Vec<Section>,
    loader: Arc<ArcSwap<syntax::Loader>>,
    /// The theme styles the lines were rendered with.
    styles: Vec<Style>,
    /// First visible row.
    top: usize,
    /// The selected row, always inside the rows shown.
    cursor: usize,
    /// Body height in screen lines, set on each render.
    height: usize,
    /// Body width in columns, set on each render.
    width: u16,
    /// The search being typed, if any.
    input: Option<String>,
    /// Matches as (section, line) pairs, and the current one.
    matches: Vec<(usize, usize)>,
    current: usize,
    status: String,
}

/// The theme styles the rendered lines depend on: the keys `Markdown` reads,
/// plus the statusline and background used by this view.
fn theme_styles(theme: &Theme) -> Vec<Style> {
    [
        Markdown::TEXT_STYLE,
        Markdown::BLOCK_STYLE,
        Markdown::RULE_STYLE,
        Markdown::UNNUMBERED_LIST_STYLE,
        Markdown::NUMBERED_LIST_STYLE,
    ]
    .into_iter()
    .chain(Markdown::HEADING_STYLES)
    .chain(["ui.background", "ui.statusline"])
    .map(|key| theme.get(key))
    .collect()
}

/// Split the source at headings (outside code fences).
fn split_sections(source: &str) -> Vec<(usize, String)> {
    let mut out: Vec<(usize, String)> = vec![(0, String::new())];
    let mut in_fence = false;
    for line in source.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
        }
        let level = if in_fence { 0 } else { heading_level(trimmed) };
        if level > 0 {
            out.push((level, String::new()));
        }
        let current = &mut out.last_mut().expect("at least one section").1;
        current.push_str(line);
        current.push('\n');
    }
    out
}

fn heading_level(line: &str) -> usize {
    let hashes = line.chars().take_while(|c| *c == '#').count();
    if (1..=6).contains(&hashes) && line[hashes..].starts_with(' ') {
        hashes
    } else {
        0
    }
}

fn render_text(
    text: &str,
    loader: &Arc<ArcSwap<syntax::Loader>>,
    theme: &Theme,
) -> Vec<Spans<'static>> {
    let markdown = Markdown::new(text.to_string(), loader.clone());
    markdown
        .parse(Some(theme))
        .lines
        .into_iter()
        .map(|line| {
            Spans::from(
                line.0
                    .into_iter()
                    .map(|span| Span::styled(span.content.into_owned(), span.style))
                    .collect::<Vec<_>>(),
            )
        })
        .collect()
}

impl Preview {
    pub fn new(
        view: ViewId,
        title: String,
        source: &str,
        theme: &Theme,
        loader: &Arc<ArcSwap<syntax::Loader>>,
    ) -> Self {
        let sections = split_sections(source)
            .into_iter()
            .map(|(level, source)| Section {
                level,
                lines: render_text(&source, loader, theme),
                source,
                collapsed: false,
            })
            .collect();

        Self {
            view,
            title,
            sections,
            loader: loader.clone(),
            styles: theme_styles(theme),
            top: 0,
            cursor: 0,
            height: 0,
            width: 0,
            input: None,
            matches: Vec::new(),
            current: 0,
            status: String::new(),
        }
    }

    /// Re-render the lines if the theme's styles have changed. Folds and matches are kept.
    fn restyle(&mut self, theme: &Theme) {
        let styles = theme_styles(theme);
        if styles == self.styles {
            return;
        }
        for section in &mut self.sections {
            section.lines = render_text(&section.source, &self.loader, theme);
        }
        self.styles = styles;
    }

    /// Visible rows as (section, line) pairs. A collapsed section shows only its heading,
    /// and hides every section nested under it (sections with a deeper level).
    fn rows(&self) -> Vec<(usize, usize)> {
        let mut rows = Vec::new();
        let mut hiding_below: Option<usize> = None;
        for (si, section) in self.sections.iter().enumerate() {
            if let Some(level) = hiding_below {
                if section.level > level {
                    continue;
                }
                hiding_below = None;
            }
            if section.collapsed && section.level > 0 {
                hiding_below = Some(section.level);
                rows.push((si, 0));
            } else {
                rows.extend((0..section.lines.len()).map(|li| (si, li)));
            }
        }
        rows
    }

    fn row_of(&self, section: usize, line: usize) -> Option<usize> {
        self.rows().iter().position(|&pos| pos == (section, line))
    }

    /// Screen lines each row takes at the current width (long lines wrap).
    fn heights(&self) -> Vec<usize> {
        let width = (self.width as usize).max(1);
        self.rows()
            .iter()
            .map(|&(si, li)| {
                let cols: usize = self.sections[si].lines[li]
                    .0
                    .iter()
                    .map(|s| helix_core::unicode::width::UnicodeWidthStr::width(s.content.as_ref()))
                    .sum::<usize>()
                    + 3;
                cols.div_ceil(width).max(1)
            })
            .collect()
    }

    /// Index of the last row that fits in the body when drawing from `top`.
    fn last_visible(&self, top: usize, heights: &[usize]) -> usize {
        let height = self.height.max(1);
        let mut used = 0;
        let mut last = top;
        for (i, &h) in heights.iter().enumerate().skip(top) {
            if used + h > height && i > top {
                break;
            }
            used += h;
            last = i;
        }
        last
    }

    /// The smallest `top` from which the rows to the end still fit the body.
    fn max_top(&self) -> usize {
        let heights = self.heights();
        let height = self.height.max(1);
        let mut used = 0;
        let mut top = heights.len();
        while top > 0 && used + heights[top - 1] <= height {
            used += heights[top - 1];
            top -= 1;
        }
        top
    }

    fn clamp(&mut self) {
        self.top = self.top.min(self.max_top());
    }

    pub fn render(&mut self, area: Rect, surface: &mut Surface, theme: &Theme) {
        self.restyle(theme);
        surface.clear_with(area, theme.get("ui.background"));
        let body = Rect {
            height: area.height.saturating_sub(1),
            ..area
        };
        let bar = Rect {
            y: area.y + body.height,
            height: 1,
            ..area
        };
        self.height = body.height as usize;
        self.width = body.width;
        self.clamp();

        let rows = self.rows();
        let heights = self.heights();
        let last = if rows.is_empty() {
            0
        } else {
            self.last_visible(self.top, &heights).min(rows.len() - 1)
        };
        let shown = rows.len().min(last + 1).saturating_sub(self.top);
        let lines: Vec<Spans> = rows
            .iter()
            .skip(self.top)
            .take(shown)
            .enumerate()
            .map(|(i, &(si, li))| {
                let cursor_style = theme.get("ui.selection");
                let section = &self.sections[si];
                let is_cursor = self.top + i == self.cursor;
                let mut spans = section.lines[li].0.clone();
                if is_cursor {
                    for span in &mut spans {
                        span.style = span.style.patch(cursor_style);
                    }
                }
                if li == 0 && section.level > 0 {
                    let marker = if section.collapsed { "▸ " } else { "▾ " };
                    spans.insert(0, Span::raw(marker));
                }
                let (bar, bar_style) = if is_cursor {
                    ("▌", cursor_style)
                } else {
                    (" ", Style::default())
                };
                spans.insert(0, Span::styled(bar, bar_style));
                Spans::from(spans)
            })
            .collect();
        let text = Text::from(lines);
        Paragraph::new(&text).wrap(Wrap { trim: false }).render(body, surface);

        let bar_text = match &self.input {
            Some(query) => format!("/{query}"),
            None if !self.status.is_empty() => self.status.clone(),
            None => format!(
                "{}  {}/{}  j/k scroll  Tab fold  Shift-Tab fold all  / search  n/N next  q quit",
                self.title,
                self.cursor + 1,
                self.rows().len()
            ),
        };
        let style: Style = theme.get("ui.statusline");
        surface.set_style(bar, style);
        surface.set_stringn(bar.x, bar.y, &bar_text, bar.width as usize, style);
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> Action {
        if let Some(mut query) = self.input.take() {
            match key.code {
                KeyCode::Esc => {}
                KeyCode::Enter => self.search(query),
                KeyCode::Backspace => {
                    query.pop();
                    self.input = Some(query);
                }
                KeyCode::Char(c) => {
                    query.push(c);
                    self.input = Some(query);
                }
                _ => self.input = Some(query),
            }
            return Action::None;
        }

        self.status.clear();
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        // Only the viewer's own control keys are taken; other Ctrl/Alt chords pass through.
        let viewer_ctrl = matches!(key.code, KeyCode::Char('d' | 'u' | 'f' | 'b'));
        if key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) && !(ctrl && viewer_ctrl) {
            return Action::Pass;
        }
        let page = self.height.max(1);
        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => return Action::Close,
            KeyCode::Char('j') | KeyCode::Down => self.move_cursor(1),
            KeyCode::Char('k') | KeyCode::Up => self.move_cursor(-1),
            KeyCode::Char('d') if ctrl => self.move_cursor((page / 2) as isize),
            KeyCode::Char('u') if ctrl => self.move_cursor(-((page / 2) as isize)),
            KeyCode::Char('f') if ctrl => self.move_cursor(page as isize),
            KeyCode::Char('b') if ctrl => self.move_cursor(-(page as isize)),
            KeyCode::PageDown => self.move_cursor(page as isize),
            KeyCode::PageUp => self.move_cursor(-(page as isize)),
            KeyCode::Char('g') | KeyCode::Home => self.move_cursor(isize::MIN),
            KeyCode::Char('G') | KeyCode::End => self.move_cursor(isize::MAX),
            KeyCode::Tab if key.modifiers.contains(KeyModifiers::SHIFT) => self.toggle_all(),
            KeyCode::Tab => self.toggle_at_cursor(),
            KeyCode::Char('/') => {
                self.input = Some(String::new());
                self.status.clear();
            }
            KeyCode::Char('n') => self.step_match(true),
            KeyCode::Char('N') => self.step_match(false),
            // Not a viewer key (`:`, Space leader, window keys, F-keys): the editor handles it.
            _ => return Action::Pass,
        }
        self.clamp();
        Action::None
    }

    /// Section index of the row at `row`.
    fn section_at(&self, row: usize) -> usize {
        self.rows().get(row).map_or(0, |&(si, _)| si)
    }

    /// Move the cursor by `delta` rows, clamped to the rows shown, and keep it in view.
    fn move_cursor(&mut self, delta: isize) {
        let last = self.rows().len().saturating_sub(1) as isize;
        self.cursor = (self.cursor as isize).saturating_add(delta).clamp(0, last) as usize;
        self.follow();
    }

    /// Scroll the body by `delta` screen lines with the mouse wheel. The cursor stays in view.
    pub fn scroll(&mut self, delta: isize) {
        let max = self.max_top() as isize;
        self.top = (self.top as isize).saturating_add(delta).clamp(0, max) as usize;
        let heights = self.heights();
        let last = self.last_visible(self.top, &heights);
        self.cursor = self.cursor.clamp(self.top, last);
    }

    /// Scroll so the cursor row is fully inside the body.
    fn follow(&mut self) {
        let heights = self.heights();
        if self.cursor < self.top {
            self.top = self.cursor;
        } else {
            let height = self.height.max(1);
            while self.top < self.cursor
                && heights[self.top..=self.cursor].iter().sum::<usize>() > height
            {
                self.top += 1;
            }
        }
        self.clamp();
    }

    /// Fold or unfold the section under the cursor. Folding moves the cursor to its heading.
    fn toggle_at_cursor(&mut self) {
        let si = self.section_at(self.cursor);
        if self.sections[si].level == 0 {
            self.status = "intro has no heading to fold".into();
            return;
        }
        let collapsed = !self.sections[si].collapsed;
        self.sections[si].collapsed = collapsed;
        if collapsed {
            if let Some(row) = self.row_of(si, 0) {
                self.cursor = row;
            }
        }
        let heading = self.sections[si].source.lines().next().unwrap_or("").trim().to_string();
        self.status = format!("{} {heading}", if collapsed { "folded" } else { "unfolded" });
        self.follow();
    }

    /// Expand everything if any section is folded, otherwise fold them all.
    fn toggle_all(&mut self) {
        let any_collapsed = self.sections.iter().any(|s| s.collapsed);
        let si = self.section_at(self.cursor);
        for section in self.sections.iter_mut().filter(|s| s.level > 0) {
            section.collapsed = !any_collapsed;
        }
        self.cursor = self.row_of(si, 0).unwrap_or(0);
        self.follow();
    }

    fn search(&mut self, query: String) {
        let needle = query.to_lowercase();
        self.matches.clear();
        self.current = 0;
        if !needle.is_empty() {
            for (si, section) in self.sections.iter().enumerate() {
                for (li, line) in section.lines.iter().enumerate() {
                    let text: String = line.0.iter().map(|s| s.content.as_ref()).collect();
                    if text.to_lowercase().contains(&needle) {
                        self.matches.push((si, li));
                    }
                }
            }
        }
        if self.matches.is_empty() {
            self.status = format!("no matches for \"{query}\"");
        } else {
            self.jump_to_match();
        }
    }

    /// Move the cursor to the next or previous heading (no search active).
    fn step_heading(&mut self, forward: bool) {
        let headings: Vec<usize> = self
            .sections
            .iter()
            .enumerate()
            .filter(|(_, s)| s.level > 0)
            .filter_map(|(si, _)| self.row_of(si, 0))
            .collect();
        let target = if forward {
            headings.iter().copied().find(|&r| r > self.cursor)
        } else {
            headings.iter().copied().rev().find(|&r| r < self.cursor)
        };
        match target {
            Some(row) => {
                self.cursor = row;
                self.follow();
            }
            None => self.status = if forward { "last section" } else { "first section" }.into(),
        }
        self.clamp();
    }

    fn step_match(&mut self, forward: bool) {
        if self.matches.is_empty() {
            self.step_heading(forward);
            return;
        }
        let len = self.matches.len();
        self.current = if forward {
            (self.current + 1) % len
        } else {
            (self.current + len - 1) % len
        };
        self.jump_to_match();
    }

    /// Scroll to the current match, unfolding its section first.
    fn jump_to_match(&mut self) {
        let (si, li) = self.matches[self.current];
        self.sections[si].collapsed = false;
        if let Some(row) = self.row_of(si, li) {
            self.cursor = row;
        }
        self.follow();
        self.status = format!("match {}/{}", self.current + 1, self.matches.len());
        self.clamp();
    }
}
