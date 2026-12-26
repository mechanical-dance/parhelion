//! ph: folded lines.
//!
//! A fold hides whole lines: from the start of the line after its first line to the start of the
//! next line in sight. The first line stays as it is, line break included, so there is always a
//! line break right before and at the end of what is hidden. A fold with its first line is inside
//! what another one hides, or apart from it.

use std::ops::Range;

use crate::{
    chars::char_is_line_ending, graphemes::prev_grapheme_boundary,
    line_ending::line_end_char_index, ChangeSet, Range as Selected, Rope, RopeSlice, Selection,
};

/// What one view of a document has folded.
#[derive(Debug, Default, Clone)]
pub struct Folds {
    /// Sorted by start, an outer fold before those inside it.
    all: Vec<Range<usize>>,
    /// Those that aren't inside another, which are the ones that show.
    outer: Vec<Range<usize>>,
}

/// Whether a cursor or a selection has a part of a fold but not all of it.
fn opens(fold: &Range<usize>, range: &Selected) -> bool {
    let (from, to) = (range.from(), range.to());
    if from == to {
        return fold.contains(&from);
    }
    from < fold.end && fold.start < to && (fold.start <= from || to < fold.end)
}

/// One edit in the old text: what goes, and what comes instead.
struct Piece {
    from: usize,
    to: usize,
    with: String,
}

impl Folds {
    /// The hidden ranges, sorted and apart from each other.
    pub fn hidden(&self) -> &[Range<usize>] {
        &self.outer
    }

    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    fn settle(&mut self) {
        self.all
            .sort_by_key(|fold| (fold.start, std::cmp::Reverse(fold.end)));
        self.outer.clear();
        // The folds around the current one, and where they end.
        let mut around: Vec<Range<usize>> = Vec::new();
        self.all.retain(|fold| {
            while around.pop_if(|last| last.end < fold.start).is_some() {}
            match around.last() {
                Some(last) if last.start == fold.start || last.end < fold.end => return false,
                Some(_) => {}
                None => self.outer.push(fold.clone()),
            }
            around.push(fold.clone());
            true
        });
    }

    /// Whether the lines after `line` are folded, also inside another fold.
    pub fn starts_after(&self, text: RopeSlice, line: usize) -> bool {
        let start = text.line_to_char(line + 1);
        self.all
            .binary_search_by_key(&start, |fold| fold.start)
            .is_ok()
    }

    /// Hide these lines, first and last. One that would cut through a fold replaces it.
    pub fn add(&mut self, text: RopeSlice, lines: impl IntoIterator<Item = (usize, usize)>) {
        let mut new: Vec<_> = lines
            .into_iter()
            .filter(|&(first, last)| 0 < first && first <= last && last + 1 < text.len_lines())
            .map(|(first, last)| text.line_to_char(first)..text.line_to_char(last + 1))
            .collect();
        new.sort_by_key(|fold| (fold.start, std::cmp::Reverse(fold.end)));
        self.all.retain(|old| {
            !new.iter()
                .take_while(|fold| fold.start <= old.end)
                .any(|fold| {
                    let apart = fold.end < old.start || old.end < fold.start;
                    let inside = old.start < fold.start && fold.end <= old.end
                        || fold.start < old.start && old.end <= fold.end;
                    !apart && !inside
                })
        });
        self.all.extend(new);
        self.settle();
    }

    /// Drop the folds for which this is true. Whether there were any.
    pub fn open(&mut self, mut which: impl FnMut(&Range<usize>) -> bool) -> bool {
        let before = self.all.len();
        self.all.retain(|fold| !which(fold));
        let opened = self.all.len() != before;
        if opened {
            self.settle();
        }
        opened
    }

    /// Open what the cursors are in. A selection has all of a fold, its first line's break
    /// included, or nothing of it; any other opens it.
    pub fn open_for(&mut self, selection: &Selection) -> bool {
        let ranges = selection.ranges();
        !self.all.is_empty()
            && self.open(|fold| {
                let near = ranges.partition_point(|range| range.to() < fold.start);
                ranges[near..]
                    .iter()
                    .take_while(|range| range.from() < fold.end)
                    .any(|range| opens(fold, range))
            })
    }

    /// The first of these folds that a selection would open.
    pub fn opened_by(hidden: &[Range<usize>], range: Selected) -> Option<&Range<usize>> {
        hidden[hidden.partition_point(|fold| fold.end <= range.from())..]
            .iter()
            .take_while(|fold| fold.start <= range.to())
            .find(|fold| opens(fold, &range))
    }

    /// Move along with an edit. A fold whose hidden text it touches opens, and so does one that
    /// would no longer follow its first line.
    pub fn edited(&mut self, old: &Rope, new: &Rope, changes: &ChangeSet) {
        if self.all.is_empty() {
            return;
        }
        let pieces = self.pieces(old, changes);
        // What the pieces before each one add up to.
        let mut moved = vec![0isize];
        for piece in &pieces {
            let by = piece.with.chars().count() as isize - (piece.to - piece.from) as isize;
            moved.push(moved[moved.len() - 1] + by);
        }
        let text = old.slice(..);
        self.all.retain_mut(|fold| {
            // The first piece that ends at or after the last character of the first line.
            let near = pieces.partition_point(|piece| piece.to + 2 < fold.start);
            let shift = |fold: &Range<usize>, by: isize| {
                (fold.start as isize + by) as usize..(fold.end as isize + by) as usize
            };
            if pieces.get(near).is_none_or(|piece| piece.from >= fold.end) {
                *fold = shift(fold, moved[near]);
                return true;
            }
            let break_at = line_end_char_index(&text, text.char_to_line(fold.start) - 1);
            let last_break = prev_grapheme_boundary(text, fold.end);
            let mut before = near;
            for piece in &pieces[near..] {
                if piece.from >= fold.end {
                    break;
                }
                let breaks = piece.with.contains(char_is_line_ending);
                if piece.to < break_at
                    || piece.to == break_at && !(breaks && piece.from == piece.to)
                {
                    before += 1;
                } else if piece.from != last_break
                    || piece.from != piece.to
                    || text.slice(last_break..fold.end) != piece.with[..first_break(&piece.with)]
                {
                    return false;
                }
                // What is left is a line opened below the last hidden one: a break in front of the
                // one that is there. Nothing hidden changes.
            }
            *fold = shift(fold, moved[before]);
            true
        });
        let new = new.slice(..);
        // The text can lose the line break at its end, which every fold needs.
        self.all.retain(|fold| {
            fold.end <= new.len_chars()
                && new.line_to_char(new.char_to_line(fold.start)) == fold.start
                && new.line_to_char(new.char_to_line(fold.end)) == fold.end
        });
        self.settle();
    }

    /// The edits, in order. Formatters like to replace the whole text, so the lines that stay the
    /// same in a replacement are found first.
    fn pieces(&self, old: &Rope, changes: &ChangeSet) -> Vec<Piece> {
        let mut pieces = Vec::new();
        for (from, to, with) in changes.changes_iter() {
            let with = with.unwrap_or_default();
            let folded = self
                .outer
                .get(self.outer.partition_point(|fold| fold.end <= from))
                .is_some_and(|fold| fold.start <= to);
            if !folded || from == to || !with.contains('\n') {
                let with = with.to_string();
                pieces.push(Piece { from, to, with });
                continue;
            }
            let before = Rope::from(old.slice(from..to));
            let diff = crate::diff::compare_ropes(&before, &Rope::from(with.as_str()));
            pieces.extend(diff.changes_iter().map(|(a, b, with)| Piece {
                from: from + a,
                to: from + b,
                with: with.unwrap_or_default().to_string(),
            }));
        }
        pieces
    }
}

/// Where the line break that a text starts with ends, in bytes.
fn first_break(text: &str) -> usize {
    if text.starts_with("\r\n") {
        2
    } else {
        text.starts_with(['\n', '\r']) as usize
    }
}

/// The fold that hides `at`, of those from [`Folds::hidden`].
pub fn hiding(hidden: &[Range<usize>], at: usize) -> Option<&Range<usize>> {
    let next = hidden.partition_point(|fold| fold.end <= at);
    hidden.get(next).filter(|fold| fold.start <= at)
}

/// The line break of a fold's first line, the place in sight right before what is hidden.
pub fn break_before(text: RopeSlice, fold: &Range<usize>) -> usize {
    prev_grapheme_boundary(text, fold.start)
}

/// The place in sight for `at`: itself, or the end of the first line of the fold it is in.
pub fn in_sight(text: RopeSlice, hidden: &[Range<usize>], at: usize) -> usize {
    hiding(hidden, at).map_or(at, |fold| break_before(text, fold))
}

/// The line in sight for `line`: itself, or the first line of the fold it is in.
pub fn first_line(text: RopeSlice, hidden: &[Range<usize>], line: usize) -> usize {
    text.char_to_line(in_sight(text, hidden, text.line_to_char(line)))
}

/// Where a line in sight ends, with all that is hidden behind it.
pub fn line_end(text: RopeSlice, hidden: &[Range<usize>], line: usize) -> usize {
    let end = text.line_to_char((line + 1).min(text.len_lines()));
    hiding(hidden, end).map_or(end, |fold| fold.end)
}

/// The line `by` lines in sight away from `line`, or as far as there are any.
pub fn line_in_sight(text: RopeSlice, hidden: &[Range<usize>], line: usize, by: isize) -> usize {
    let mut line = line;
    let mut left = by.unsigned_abs();
    if by >= 0 {
        let next = hidden.partition_point(|fold| fold.start <= text.line_to_char(line));
        for fold in &hidden[next..] {
            let first = text.char_to_line(fold.start);
            if line + left < first {
                break;
            }
            left -= first - line;
            line = text.char_to_line(fold.end);
        }
        (line + left).min(text.len_lines() - 1)
    } else {
        let next = hidden.partition_point(|fold| fold.end <= text.line_to_char(line));
        for fold in hidden[..next].iter().rev() {
            let after = text.char_to_line(fold.end);
            if line - after >= left {
                break;
            }
            // One more, to the first line of the fold.
            left -= line - after + 1;
            line = text.char_to_line(fold.start) - 1;
        }
        line.saturating_sub(left)
    }
}

/// How many lines between two lines in sight are hidden.
pub fn hidden_between(text: RopeSlice, hidden: &[Range<usize>], a: usize, b: usize) -> usize {
    let (from, to) = (text.line_to_char(a.min(b)), text.line_to_char(a.max(b)));
    hidden[hidden.partition_point(|fold| fold.start < from)..]
        .iter()
        .take_while(|fold| fold.end <= to)
        .map(|fold| text.char_to_line(fold.end) - text.char_to_line(fold.start))
        .sum()
}

/// Take a step that knows nothing of folds, and take it again from the other side of a fold for
/// as long as it ends inside one. `None` when there is nothing on the other side.
pub fn step_over<T: Copy>(
    text: RopeSlice,
    hidden: &[Range<usize>],
    from: T,
    place: impl Fn(T) -> usize,
    at: impl Fn(usize) -> T,
    step: impl Fn(T) -> T,
) -> Option<T> {
    let start = in_sight(text, hidden, place(from));
    // A selection of the whole fold ends inside it, but its cursor is in front.
    let from = if start == place(from) {
        from
    } else {
        at(start)
    };
    let mut last = None;
    let mut to = step(from);
    while let Some(fold) = hiding(hidden, place(to)) {
        if last.replace(fold.start) == Some(fold.start) {
            return None;
        }
        // The line break at the end is like the one before the fold.
        to = step(at(if start < fold.start {
            prev_grapheme_boundary(text, fold.end)
        } else {
            break_before(text, fold)
        }));
    }
    Some(to)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        char_idx_at_visual_offset,
        doc_formatter::{DocumentFormatter, TextFormat},
        movement::{
            move_horizontally, move_next_word_end, move_next_word_start, move_prev_word_start,
            move_vertically, move_vertically_visual,
        },
        movement::{Direction, Movement},
        text_annotations::TextAnnotations,
        visual_offset_from_block, Transaction,
    };

    /// Numbers that look random and are the same each time.
    struct Dice(u64);

    impl Dice {
        fn roll(&mut self, n: usize) -> usize {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (self.0 >> 33) as usize % n
        }
    }

    fn some_text(dice: &mut Dice, end: &str) -> Rope {
        let words = [
            "a",
            "bcd",
            "éx",
            "  ",
            "日本",
            "\t",
            "long_word_here",
            "{",
            " ",
        ];
        let mut text = String::new();
        for _ in 0..4 + dice.roll(12) {
            for _ in 0..dice.roll(8) {
                text.push_str(words[dice.roll(words.len())]);
            }
            text.push_str(end);
        }
        Rope::from(text)
    }

    fn some_folds(dice: &mut Dice, text: &Rope) -> Folds {
        let mut folds = Folds::default();
        for _ in 0..1 + dice.roll(4) {
            let first = 1 + dice.roll(text.len_lines());
            folds.add(text.slice(..), [(first, first + dice.roll(4))]);
        }
        folds
    }

    /// The text without what is hidden, and where a place in it is in the whole text.
    fn without(text: &Rope, folds: &Folds) -> (Rope, Vec<usize>) {
        let mut places = Vec::new();
        let mut rest = String::new();
        for (i, c) in text.chars().enumerate() {
            if hiding(folds.hidden(), i).is_none() {
                rest.push(c);
                places.push(i);
            }
        }
        places.push(text.len_chars());
        (Rope::from(rest), places)
    }

    fn check(folds: &Folds, text: &Rope) {
        for (i, fold) in folds.all.iter().enumerate() {
            for at in [fold.start, fold.end] {
                let line = text.char_to_line(at);
                assert!(line > 0 && text.line_to_char(line) == at);
            }
            assert!(fold.start < fold.end);
            for other in &folds.all[i + 1..] {
                assert!(other.end <= fold.end || fold.end < other.start);
                assert!(fold.start < other.start, "{:?}", folds.all);
            }
        }
    }

    /// With text folded, everything has to be as in a text that never had those lines.
    #[test]
    fn hidden_lines_might_as_well_not_be_there() {
        let mut dice = Dice(7);
        for round in 0..500 {
            let text = some_text(&mut dice, if round % 3 == 0 { "\r\n" } else { "\n" });
            let folds = some_folds(&mut dice, &text);
            check(&folds, &text);
            let (rest, places) = without(&text, &folds);
            let (text, rest) = (text.slice(..), rest.slice(..));
            let mut with = TextAnnotations::default();
            with.add_folds(folds.hidden());
            let mut none = TextAnnotations::default();
            let format = TextFormat {
                soft_wrap: round % 2 == 0,
                ..TextFormat::default()
            };

            let start = dice.roll(rest.len_chars() + 1);
            let draw = |text, notes, at| {
                DocumentFormatter::new_at_prev_checkpoint(text, &format, notes, at)
                    .map(|g| (g.char_idx, g.line_idx, g.visual_pos, g.raw.to_string()))
                    .collect::<Vec<_>>()
            };
            let folded = draw(text, &with, places[start]);
            let expected: Vec<_> = draw(rest, &none, start)
                .into_iter()
                .map(|(at, _, pos, raw)| (places[at], text.char_to_line(places[at]), pos, raw))
                .collect();
            assert_eq!(folded, expected, "{text:?} {folds:?}");

            for _ in 0..10 {
                let at = |dice: &mut Dice| {
                    let at = dice.roll(rest.len_chars() + 1);
                    prev_grapheme_boundary(rest, crate::graphemes::next_grapheme_boundary(rest, at))
                };
                let (a, b) = (at(&mut dice), at(&mut dice));
                assert_eq!(
                    visual_offset_from_block(text, places[a], places[b], &format, &with).0,
                    visual_offset_from_block(rest, a, b, &format, &none).0,
                );
                let (row, col) = (dice.roll(20) as isize - 10, dice.roll(20));
                let (to, rows) =
                    char_idx_at_visual_offset(text, places[a], row, col, &format, &with);
                let (to2, rows2) = char_idx_at_visual_offset(rest, a, row, col, &format, &none);
                assert_eq!((to, rows), (places[to2], rows2));

                // The whole lines a place is in, with the cursor on the last break. That one is
                // hidden when the last line has a fold.
                let line = rest.char_to_line(a);
                let whole =
                    rest.line_to_char(line)..rest.line_to_char((line + 1).min(rest.len_lines()));
                let count = 1 + dice.roll(4);
                for dir in [Direction::Forward, Direction::Backward] {
                    for how in [Movement::Move, Movement::Extend] {
                        for go in [move_horizontally, move_vertically, move_vertically_visual] {
                            for from in [Selected::point(a), Selected::new(whole.start, whole.end)]
                            {
                                let to2 = go(rest, from, dir, count, how, &format, &mut none);
                                let from = Selected::new(places[from.anchor], places[from.head]);
                                let to = go(text, from, dir, count, how, &format, &mut with);
                                assert_eq!(
                                    in_sight(text, folds.hidden(), to.cursor(text)),
                                    places[to2.cursor(rest)],
                                    "{text:?} {folds:?} from {from:?} {count} {}",
                                    dir == Direction::Forward
                                );
                            }
                        }
                    }
                }
                for step in [
                    move_next_word_start,
                    move_next_word_end,
                    move_prev_word_start,
                ] {
                    for from in [Selected::point(a), Selected::new(whole.start, whole.end)] {
                        let to2 = step(rest, from, 1).cursor(rest);
                        let was = places[from.cursor(rest)];
                        let to = step_over(
                            text,
                            folds.hidden(),
                            Selected::new(places[from.anchor], places[from.head]),
                            |range| range.cursor(text),
                            Selected::point,
                            |range| step(text, range, 1),
                        );
                        let to = to.map(|to| in_sight(text, folds.hidden(), to.cursor(text)));
                        // With nothing below, a selection stays where a cursor goes to the end.
                        if from.head == rest.len_chars() {
                            continue;
                        }
                        assert_eq!(
                            to.unwrap_or(was),
                            places[to2],
                            "{text:?} {folds:?} {from:?}"
                        );
                    }
                }
                let line = rest.char_to_line(a);
                let by = dice.roll(20) as isize - 10;
                let to = (line as isize + by).clamp(0, rest.len_lines() as isize - 1) as usize;
                let real = |line| text.char_to_line(places[rest.line_to_char(line)]);
                assert_eq!(
                    line_in_sight(text, folds.hidden(), real(line), by),
                    real(to)
                );
                assert_eq!(
                    real(line).abs_diff(real(to))
                        - hidden_between(text, folds.hidden(), real(line), real(to)),
                    line.abs_diff(to)
                );
                let end = rest.line_to_char((line + 1).min(rest.len_lines()));
                assert_eq!(line_end(text, folds.hidden(), real(line)), places[end]);
                for hidden in folds.hidden() {
                    let last = text.char_to_line(hidden.end) - 1;
                    let first = text.char_to_line(hidden.start) - 1;
                    assert_eq!(first_line(text, folds.hidden(), last), first);
                    assert_eq!(first_line(text, folds.hidden(), first), first);
                }
            }
        }
    }

    /// Whatever is edited, what stays hidden is what was hidden, right after its first line.
    #[test]
    fn edits_never_hide_or_change_hidden_text() {
        let mut dice = Dice(11);
        let (mut kept, mut opened) = (0, 0);
        for round in 0..4000 {
            let end = if round % 3 == 0 { "\r\n" } else { "\n" };
            let text = some_text(&mut dice, end);
            let mut folds = some_folds(&mut dice, &text);
            let before = folds.clone();
            let mut changes = Vec::new();
            let mut at = 0;
            for _ in 0..1 + dice.roll(3) {
                let from = at + dice.roll(text.len_chars() - at + 1);
                let to = (from + [0, 0, 1, 2, 9][dice.roll(5)]).min(text.len_chars());
                let with = ["", "x", "x y", end, &format!("{end}x"), &format!("x{end}y")]
                    [dice.roll(6)]
                .to_string();
                if from < to || !with.is_empty() {
                    changes.push((from, to, Some(with.as_str().into())));
                }
                at = to + 1;
                if at > text.len_chars() {
                    break;
                }
            }
            if round % 5 == 0 {
                // All of it replaced, as some formatters do.
                let mut new = text.clone();
                Transaction::change(&text, changes.into_iter()).apply(&mut new);
                changes = vec![(0, text.len_chars(), Some(new.to_string().into()))];
            }
            let edit = Transaction::change(&text, changes.into_iter());
            let mut new = text.clone();
            assert!(edit.apply(&mut new));
            folds.edited(&text, &new, edit.changes());
            check(&folds, &new);
            let had: Vec<_> = before.all.iter().map(|f| text.slice(f.clone())).collect();
            let mut next = 0;
            for fold in &folds.all {
                let hidden = new.slice(fold.clone());
                let found = had[next..].iter().position(|h| *h == hidden);
                next += found.expect("what is hidden was hidden before") + 1;
            }
            kept += folds.all.len();
            opened += before.all.len() - folds.all.len();
        }
        assert!(kept > 1000 && opened > 1000, "{kept} {opened}");
    }

    #[test]
    fn a_selection_has_all_or_nothing() {
        // Hidden is 2..6.
        let text = Rope::from("a\nb\nc\nd\n");
        for (from, to, opens) in [
            (0, 1, false),
            (0, 2, false),
            (1, 2, false),
            (2, 2, true),
            (2, 3, true),
            (2, 6, true),
            (0, 3, true),
            (0, 6, false),
            (1, 7, false),
            (5, 7, true),
            (5, 6, true),
            (6, 6, false),
            (6, 7, false),
        ] {
            for range in [Selected::new(from, to), Selected::new(to, from)] {
                let mut folds = Folds::default();
                folds.add(text.slice(..), [(1, 2)]);
                let found = Folds::opened_by(folds.hidden(), range).is_some();
                assert_eq!(found, opens, "{from} {to}");
                assert_eq!(folds.open_for(&range.into()), opens, "{from} {to}");
            }
        }
    }

    #[test]
    fn a_fold_that_cuts_through_another_replaces_it() {
        let text = Rope::from("a\nb\nc\nd\ne\nf\n");
        let mut folds = Folds::default();
        folds.add(text.slice(..), [(1, 2), (4, 4)]);
        folds.add(text.slice(..), [(2, 3)]);
        // The first line of the last one would be hidden, so that one went too.
        assert_eq!(folds.all, std::slice::from_ref(&(4..8)));
        // Not the first line, and not the last one without a line break.
        folds.add(text.slice(..), [(0, 2), (3, 6), (5, 9)]);
        assert_eq!(folds.all, std::slice::from_ref(&(4..8)));
        assert!(folds.starts_after(text.slice(..), 1));
        assert!(!folds.starts_after(text.slice(..), 2));
    }
}
