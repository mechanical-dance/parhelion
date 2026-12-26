//! Editing: duplicating and moving the cursor's line, word and line jumps for typing, and the
//! view toggles. Joining lines is Helix's own `J`.

use helix_core::{folds, line_ending::get_line_ending, Range, RopeSlice, Selection, Transaction};
use helix_view::editor::{
    Config, ConfigEvent, LineNumber, WhitespaceRender, WhitespaceRenderValue,
};

use crate::commands::Context;

// ---------------------------------------------------------------- lines

/// The lines of a text. A line break at the very end does not start another one.
fn lines(text: RopeSlice) -> usize {
    let n = text.len_lines();
    n - (n > 1 && text.line_to_char(n - 1) == text.len_chars()) as usize
}

/// A line without its break, and the break.
fn parts(text: RopeSlice, line: usize) -> (String, &'static str) {
    let slice = text.line(line);
    let end = get_line_ending(&slice);
    let body = slice.len_chars() - end.map_or(0, |e| e.len_chars());
    (
        slice.slice(..body).to_string(),
        end.map_or("", |e| e.as_str()),
    )
}

/// What to replace to edit the line of the primary cursor, and where the cursor goes.
type Edit = (usize, usize, String, usize);

/// Change the text around the primary cursor's line, keeping the cursor's column, and make it one
/// step to undo, also in the middle of typing.
fn line_edit(cx: &mut Context, edit: impl FnOnce(RopeSlice, usize, usize, &str) -> Option<Edit>) {
    let (view, doc) = current!(cx.editor);
    doc.append_changes_to_history(view);
    let text = doc.text().slice(..);
    let cursor = doc.cursor_in_sight(view.id, &doc.selection(view.id).primary());
    let line = text.char_to_line(cursor);
    if line >= lines(text) {
        return;
    }
    let column = cursor - text.line_to_char(line);
    let Some((from, to, with, cursor)) = edit(text, line, column, doc.line_ending.as_str()) else {
        return;
    };
    let change = Transaction::change(
        doc.text(),
        [(from, to, Some(with.as_str().into()))].into_iter(),
    );
    doc.apply(&change, view.id);
    doc.set_selection(view.id, Selection::point(cursor));
    doc.append_changes_to_history(view);
}

pub fn duplicate_line(cx: &mut Context) {
    line_edit(cx, |text, line, column, break_| {
        let (body, end) = parts(text, line);
        let after = text.line_to_char(line) + text.line(line).len_chars();
        // The last line may have no break to copy.
        let (with, start) = match end {
            "" => (format!("{break_}{body}"), after + break_.chars().count()),
            end => (format!("{body}{end}"), after),
        };
        Some((after, after, with, start + column))
    });
}

/// Swap `upper` with the line below it and put the cursor on `target`. Each place keeps its break.
fn swap(text: RopeSlice, upper: usize, target: usize, column: usize) -> Edit {
    let (first, first_end) = parts(text, upper);
    let (second, second_end) = parts(text, upper + 1);
    let from = text.line_to_char(upper);
    let to = text.line_to_char(upper + 1) + text.line(upper + 1).len_chars();
    let (moved, start) = match target == upper {
        true => (&second, from),
        false => (
            &first,
            from + second.chars().count() + first_end.chars().count(),
        ),
    };
    let cursor = start + column.min(moved.chars().count());
    let with = format!("{second}{first_end}{first}{second_end}");
    (from, to, with, cursor)
}

pub fn swap_line_up(cx: &mut Context) {
    line_edit(cx, |text, line, column, _| {
        let above = line.checked_sub(1)?;
        // The cursor goes with its line, which is now the upper one.
        let (from, to, with, _) = swap(text, above, above, 0);
        let (body, _) = parts(text, line);
        Some((from, to, with, from + column.min(body.chars().count())))
    });
}

pub fn swap_line_down(cx: &mut Context) {
    line_edit(cx, |text, line, column, _| {
        (line + 1 < lines(text)).then(|| swap(text, line, line + 1, column))
    });
}

// ---------------------------------------------------------------- jumps while typing

#[derive(PartialEq)]
enum Class {
    Word,
    Blank,
    Punctuation,
}

fn class(c: char) -> Class {
    if c.is_alphanumeric() || c == '_' {
        Class::Word
    } else if c.is_whitespace() {
        Class::Blank
    } else {
        Class::Punctuation
    }
}

/// The end of the current or next word.
fn word_right(text: RopeSlice, mut at: usize) -> usize {
    let len = text.len_chars();
    while at < len && class(text.char(at)) == Class::Blank {
        at += 1;
    }
    if at < len {
        let run = class(text.char(at));
        while at < len && class(text.char(at)) == run {
            at += 1;
        }
    }
    at
}

/// The start of the current or previous word.
fn word_left(text: RopeSlice, mut at: usize) -> usize {
    while at > 0 && class(text.char(at - 1)) == Class::Blank {
        at -= 1;
    }
    if at > 0 {
        let run = class(text.char(at - 1));
        while at > 0 && class(text.char(at - 1)) == run {
            at -= 1;
        }
    }
    at
}

fn line_end(text: RopeSlice, at: usize) -> usize {
    let line = text.char_to_line(at);
    let slice = text.line(line);
    let end = get_line_ending(&slice).map_or(0, |e| e.len_chars());
    text.line_to_char(line) + slice.len_chars() - end
}

/// The first character that isn't blank, or the very start when already there.
fn line_start(text: RopeSlice, at: usize) -> usize {
    let start = text.line_to_char(text.char_to_line(at));
    let end = line_end(text, at);
    let first = (start..end)
        .find(|&i| class(text.char(i)) != Class::Blank)
        .unwrap_or(end);
    if at == first {
        start
    } else {
        first
    }
}

/// Move every cursor, selecting nothing.
fn jump(cx: &mut Context, to: fn(RopeSlice, usize) -> usize) {
    let (view, doc) = current!(cx.editor);
    let text = doc.text().slice(..);
    let hidden = doc.hidden(view.id);
    let selection = doc.selection(view.id).clone().transform(|range| {
        let from = doc.cursor_in_sight(view.id, &range);
        let there = folds::step_over(text, hidden, from, |at| at, |at| at, |at| to(text, at));
        there.map_or(range, Range::point)
    });
    doc.set_selection(view.id, selection);
}

pub fn caret_word_left(cx: &mut Context) {
    jump(cx, word_left);
}

pub fn caret_word_right(cx: &mut Context) {
    jump(cx, word_right);
}

pub fn caret_line_start(cx: &mut Context) {
    jump(cx, line_start);
}

pub fn caret_line_end(cx: &mut Context) {
    jump(cx, line_end);
}

// ---------------------------------------------------------------- toggles

/// Change a setting for this session and say what it is now.
fn set(cx: &mut Context, change: impl FnOnce(&mut Config) -> String) {
    let mut config = Config::clone(&cx.editor.config());
    let said = change(&mut config);
    let update = ConfigEvent::Update(Box::new(config));
    match cx.editor.config_events.0.send(update) {
        Ok(()) => cx.editor.set_status(said),
        Err(err) => cx.editor.set_error(err.to_string()),
    }
}

fn on(yes: bool) -> &'static str {
    if yes {
        "on"
    } else {
        "off"
    }
}

pub fn toggle_format_on_save(cx: &mut Context) {
    set(cx, |config| {
        config.auto_format = !config.auto_format;
        format!("Format on save: {}", on(config.auto_format))
    });
}

pub fn toggle_soft_wrap(cx: &mut Context) {
    set(cx, |config| {
        let now = !config.soft_wrap.enable.unwrap_or(false);
        config.soft_wrap.enable = Some(now);
        format!("Soft wrap: {}", on(now))
    });
}

pub fn toggle_inlay_hints(cx: &mut Context) {
    set(cx, |config| {
        config.lsp.display_inlay_hints = !config.lsp.display_inlay_hints;
        format!("Inlay hints: {}", on(config.lsp.display_inlay_hints))
    });
}

pub fn toggle_whitespace(cx: &mut Context) {
    set(cx, |config| {
        let all = WhitespaceRender::Basic(WhitespaceRenderValue::All);
        let shown = config.whitespace.render == all;
        config.whitespace.render = match shown {
            true => WhitespaceRender::Basic(WhitespaceRenderValue::None),
            false => all,
        };
        format!("Whitespace: {}", if shown { "hidden" } else { "shown" })
    });
}

pub fn toggle_relative_numbers(cx: &mut Context) {
    set(cx, |config| {
        let (next, name) = match config.line_number {
            LineNumber::Relative => (LineNumber::Absolute, "absolute"),
            LineNumber::Absolute => (LineNumber::Relative, "relative"),
        };
        config.line_number = next;
        format!("Line numbers: {name}")
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use helix_core::Rope;

    #[test]
    fn words_are_jumped_one_run_at_a_time() {
        let text = Rope::from("let naïve_x = a.b();\n  next");
        let text = text.slice(..);
        let mut at = 0;
        let mut ends = Vec::new();
        for _ in 0..5 {
            at = word_right(text, at);
            ends.push(at);
        }
        assert_eq!(ends, [3, 11, 13, 15, 16]);
        let end = text.len_chars();
        assert_eq!(word_left(text, end), 23);
        // Over the line break, to the punctuation before it.
        assert_eq!(word_left(text, 23), 17);
        assert_eq!(word_left(text, 0), 0);
        assert_eq!(word_right(text, end), end);
    }

    #[test]
    fn line_jumps_stop_at_the_indent_first() {
        let text = Rope::from("x\r\n    four\r\n\n");
        let text = text.slice(..);
        assert_eq!(line_start(text, 10), 7);
        assert_eq!(line_start(text, 7), 3);
        assert_eq!(line_start(text, 3), 7);
        assert_eq!(line_end(text, 4), 11);
        // An empty line.
        assert_eq!((line_start(text, 13), line_end(text, 13)), (13, 13));
    }

    #[test]
    fn the_last_break_starts_no_line() {
        for (text, n) in [("", 1), ("a", 1), ("a\n", 1), ("a\nb", 2), ("\n\n", 2)] {
            assert_eq!(lines(Rope::from(text).slice(..)), n, "{text:?}");
        }
    }
}
