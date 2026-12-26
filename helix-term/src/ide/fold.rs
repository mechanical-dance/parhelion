//! Folding: the commands, the placeholder and what the drawing of the text needs to know. What is
//! folded is kept by the document for each view (`helix_view::Document::fold`).

use std::ops::Range;

use helix_core::{
    doc_formatter::FormattedGrapheme, folds, visual_offset_from_block, Position, Range as Selected,
    RopeSlice, Selection,
};
use helix_view::{
    graphics::{Rect, Style},
    Document, Editor, Theme, View, ViewId,
};

use super::{
    blocks::{self, Block},
    look::Look,
    paint::{has, ink},
};
use crate::{
    commands::Context,
    ui::{
        document::{LinePos, TextRenderer},
        text_decorations::Decoration,
    },
};

const PLACEHOLDER: &str = "⋯";

// ---------------------------------------------------------------- commands

fn cursor_lines(doc: &Document, view: ViewId) -> Vec<usize> {
    let ranges = doc.selection(view).iter();
    let mut lines: Vec<_> = ranges
        .map(|range| doc.cursor_line_in_sight(view, range))
        .collect();
    lines.dedup();
    lines
}

pub(super) fn is_folded(doc: &Document, view: ViewId, line: usize) -> bool {
    let text = doc.text().slice(..);
    doc.folds(view)
        .is_some_and(|folds| line + 1 < text.len_lines() && folds.starts_after(text, line))
}

pub(super) fn lines(block: Block) -> (usize, usize) {
    (block.first + 1, block.last)
}

/// The innermost blocks around these lines that aren't folded yet.
fn fold_around(cx: &mut Context, cursors: &[usize]) {
    let (view, doc) = current!(cx.editor);
    let text = doc.text().slice(..);
    let new: Vec<_> = cursors
        .iter()
        .filter_map(|&line| {
            blocks::around(text, doc.syntax(), line)
                .into_iter()
                .find(|block| !is_folded(doc, view.id, block.first))
        })
        .map(lines)
        .collect();
    if new.is_empty() {
        cx.editor.set_status("No block here");
        return;
    }
    doc.fold(view.id, new);
}

/// Whether there was anything to open at these lines.
fn expand_at(cx: &mut Context, cursors: &[usize]) -> bool {
    let (view, doc) = current!(cx.editor);
    let text = doc.text().clone();
    doc.unfold(view.id, |fold| {
        let first = text.char_to_line(fold.start) - 1;
        cursors.binary_search(&first).is_ok()
    })
}

pub fn fold_block(cx: &mut Context) {
    let (view, doc) = current_ref!(cx.editor);
    let cursors = cursor_lines(doc, view.id);
    fold_around(cx, &cursors);
}

pub fn expand_block(cx: &mut Context) {
    let (view, doc) = current_ref!(cx.editor);
    let cursors = cursor_lines(doc, view.id);
    if !expand_at(cx, &cursors) {
        cx.editor.set_status("Nothing is folded here");
    }
}

pub fn toggle_fold(cx: &mut Context) {
    let (view, doc) = current_ref!(cx.editor);
    let cursors = cursor_lines(doc, view.id);
    if !expand_at(cx, &cursors) {
        fold_around(cx, &cursors);
    }
}

pub fn fold_all(cx: &mut Context) {
    let (view, doc) = current!(cx.editor);
    let all = blocks::all(doc.text().slice(..), doc.syntax());
    if all.is_empty() {
        cx.editor.set_status("There is nothing to fold");
        return;
    }
    doc.unfold(view.id, |_| true);
    doc.fold(view.id, all.into_iter().map(lines));
}

pub fn expand_all(cx: &mut Context) {
    let (view, doc) = current!(cx.editor);
    doc.unfold(view.id, |_| true);
}

/// Open the folds that these deletions reach into, unless they take nothing but blanks and line
/// breaks from them. Whether there were any.
pub fn show_first(doc: &mut Document, view: ViewId, deletions: &[(usize, usize)]) -> bool {
    let text = doc.text().clone();
    doc.unfold(view, |fold| {
        deletions.iter().any(|&(from, to)| {
            let (from, to) = (from.max(fold.start), to.min(fold.end));
            from < to && !text.slice(from..to).chars().all(char::is_whitespace)
        })
    })
}

// ---------------------------------------------------------------- moving

/// Move by words as if what is hidden weren't there.
pub fn over(
    text: RopeSlice,
    hidden: &[Range<usize>],
    range: Selected,
    count: usize,
    step: impl Fn(RopeSlice, Selected, usize) -> Selected,
) -> Selected {
    if hidden.is_empty() {
        return step(text, range, count);
    }
    let mut range = range;
    for _ in 0..count {
        let next = folds::step_over(
            text,
            hidden,
            range,
            |range| range.cursor(text),
            Selected::point,
            |range| step(text, range, 1),
        );
        match next {
            Some(next) if next != range => range = next,
            _ => break,
        }
    }
    range
}

// ---------------------------------------------------------------- drawing

/// The runs of lines in sight from `anchor` on that fill `height` rows: where each starts, and
/// how many lines it has. Without folds that is one run of `height` lines.
pub fn runs(
    text: RopeSlice,
    hidden: &[Range<usize>],
    anchor: usize,
    height: u16,
) -> Vec<(usize, u16)> {
    let mut runs = Vec::new();
    let mut from = anchor;
    let mut left = height as usize;
    for fold in &hidden[hidden.partition_point(|fold| fold.start <= anchor)..] {
        let line = text.char_to_line(from);
        let lines = text.char_to_line(fold.start) - line;
        if lines >= left {
            break;
        }
        runs.push((from, lines as u16));
        left -= lines;
        from = fold.end;
    }
    runs.push((from, left as u16));
    runs
}

/// The column of the placeholder in a view: right after the cell for the line break. A line that
/// goes on past the edge has it on the edge.
fn column(line_break: usize, scrolled: usize, width: u16) -> Option<u16> {
    let x = (line_break + 1).checked_sub(scrolled)?;
    Some(x.min((width as usize).checked_sub(1)?) as u16)
}

/// Draws the placeholders.
pub struct Placeholders<'a> {
    text: RopeSlice<'a>,
    hidden: &'a [Range<usize>],
    /// The selection to show, if this view does.
    selection: Option<&'a Selection>,
    style: Style,
    selected: Style,
    next: usize,
    /// The column of the line break in the row being drawn, if hidden lines follow it.
    line_break: Option<(usize, Style)>,
}

impl<'a> Placeholders<'a> {
    /// `None` when nothing is folded.
    pub fn new(doc: &'a Document, view: &View, theme: &Theme, focused: bool) -> Option<Self> {
        let hidden = doc.hidden(view.id);
        if hidden.is_empty() {
            return None;
        }
        let style = Style::default().fg(ink(Look::of(theme).dim));
        let selected = theme
            .try_get_exact("ui.selection.primary")
            .unwrap_or_else(|| theme.get("ui.selection"));
        Some(Self {
            text: doc.text().slice(..),
            hidden,
            selection: focused.then(|| doc.selection(view.id)),
            style,
            selected: style.patch(selected),
            next: 0,
            line_break: None,
        })
    }

    fn anchor(&self) -> usize {
        let fold = self.hidden.get(self.next);
        fold.map_or(usize::MAX, |fold| folds::break_before(self.text, fold))
    }
}

impl Decoration for Placeholders<'_> {
    fn reset_pos(&mut self, pos: usize) -> usize {
        self.next = self.hidden.partition_point(|fold| fold.start <= pos);
        self.anchor()
    }

    fn decorate_grapheme(&mut self, _: &mut TextRenderer, grapheme: &FormattedGrapheme) -> usize {
        // Hints in front of the line break are at the same place in the text.
        if grapheme.is_virtual() {
            return grapheme.char_idx;
        }
        let fold = &self.hidden[self.next];
        let selected = self.selection.is_some_and(|selection| {
            let mut ranges = selection.iter();
            ranges.any(|r| r.from() <= grapheme.char_idx && fold.end <= r.to())
        });
        let style = if selected { self.selected } else { self.style };
        self.line_break = Some((grapheme.visual_pos.col, style));
        self.next += 1;
        self.anchor()
    }

    fn render_virt_lines(
        &mut self,
        renderer: &mut TextRenderer,
        pos: LinePos,
        _: Position,
    ) -> Position {
        let Some((line_break, style)) = self.line_break.take() else {
            return Position::new(0, 0);
        };
        if let Some(x) = column(line_break, renderer.offset.col, renderer.viewport.width) {
            let x = renderer.viewport.x + x;
            renderer.set_string(x, pos.visual_line, PLACEHOLDER, style);
        }
        // What else goes behind the line starts after it.
        Position::new(0, 2)
    }
}

/// The view and the start of the fold whose placeholder is at this place on the screen.
fn placeholder_at(editor: &Editor, x: u16, y: u16) -> Option<(ViewId, usize)> {
    let (view, _) = editor.tree.views().find(|(view, _)| {
        let doc = &editor.documents[&view.doc];
        !doc.hidden(view.id).is_empty() && has(view.inner_area(doc), x, y)
    })?;
    let doc = &editor.documents[&view.doc];
    let text = doc.text().slice(..);
    let inner: Rect = view.inner_area(doc);
    let at = view.pos_at_screen_coords(doc, y, x, true)?;
    let hidden = doc.hidden(view.id);
    let fold = hidden.get(hidden.partition_point(|fold| fold.start <= at))?;
    if text.char_to_line(at) + 1 != text.char_to_line(fold.start) {
        return None;
    }
    let format = doc.text_format(inner.width, None);
    let notes = view.text_annotations(doc, None);
    let place = |at| visual_offset_from_block(text, at, at, &format, &notes).0;
    let line_break = place(folds::break_before(text, fold));
    let scrolled = doc.view_offset(view.id).horizontal_offset;
    let here = column(line_break.col, scrolled, inner.width) == Some(x - inner.x)
        && place(at).row == line_break.row;
    here.then_some((view.id, fold.start))
}

/// Open the fold whose placeholder was clicked. False when there is none here.
pub fn click(editor: &mut Editor, x: u16, y: u16) -> bool {
    let Some((view, start)) = placeholder_at(editor, x, y) else {
        return false;
    };
    editor.focus(view);
    let doc = doc_mut!(editor, &view!(editor, view).doc);
    doc.unfold(view, |fold| fold.start == start)
}

#[cfg(test)]
mod tests {
    use super::*;
    use helix_core::Rope;

    #[test]
    fn runs_of_lines_fill_the_view() {
        let text = Rope::from("0\n1\n2\n3\n4\n5\n6\n7\n8\n9\n");
        let runs = |hidden: &[Range<usize>], line: usize, height| -> Vec<_> {
            super::runs(text.slice(..), hidden, line * 2, height)
                .into_iter()
                .map(|(at, lines)| (at / 2, lines))
                .collect()
        };
        assert_eq!(runs(&[], 2, 5), [(2, 5)]);
        // Lines 1 to 3, and 6.
        let hidden = [2..8, 12..14];
        assert_eq!(runs(&hidden, 0, 1), [(0, 1)]);
        assert_eq!(runs(&hidden, 0, 2), [(0, 1), (4, 1)]);
        assert_eq!(runs(&hidden, 0, 5), [(0, 1), (4, 2), (7, 2)]);
        assert_eq!(runs(&hidden, 5, 9), [(5, 1), (7, 8)]);
        assert_eq!(runs(&hidden, 7, 3), [(7, 3)]);
    }

    #[test]
    fn the_placeholder_is_behind_the_line_or_on_the_edge() {
        assert_eq!(column(5, 0, 10), Some(6));
        assert_eq!(column(9, 0, 10), Some(9));
        assert_eq!(column(50, 0, 10), Some(9));
        assert_eq!(column(12, 10, 10), Some(3));
        assert_eq!(column(9, 10, 10), Some(0));
        assert_eq!(column(8, 10, 10), None);
        assert_eq!(column(1, 0, 0), None);
    }
}
