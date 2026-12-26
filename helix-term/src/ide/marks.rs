//! The marks beside the line numbers: which lines can be folded, and which are.

use std::{cell::RefCell, collections::HashMap, ops::Range, rc::Rc};

use helix_core::{Language, RopeSlice};
use helix_view::{editor::GutterType, graphics::Style, Document, DocumentId, Editor, View, ViewId};

use super::{
    blocks, fold,
    look::Look,
    paint::{has, ink},
};
use crate::ui::{
    document::{LinePos, TextRenderer},
    text_decorations::Decoration,
};

const OPEN: &str = "▾";
const FOLDED: &str = "▸";

/// What the answer for a view depends on. A new language replaces the syntax tree without a new
/// version of the text.
#[derive(PartialEq)]
struct Asked {
    doc: DocumentId,
    version: i32,
    language: Option<Language>,
    lines: Vec<Range<usize>>,
}

/// The lines that a block starts on, and what was asked for them.
type Kept = (Asked, Rc<[usize]>);

/// The lines in sight that a block starts on, for each view. Kept until another question is
/// asked, since most frames are drawn for something else.
#[derive(Default)]
pub struct Marks(RefCell<HashMap<ViewId, Kept>>);

impl Marks {
    fn get(
        &self,
        view: ViewId,
        asked: Asked,
        find: impl FnOnce(&Asked) -> Vec<usize>,
    ) -> Rc<[usize]> {
        let mut kept = self.0.borrow_mut();
        if let Some((_, starts)) = kept.get(&view).filter(|(before, _)| *before == asked) {
            return starts.clone();
        }
        let starts: Rc<[usize]> = find(&asked).into();
        kept.insert(view, (asked, starts.clone()));
        starts
    }

    /// `runs` are the lines in sight, from `fold::runs`. `None` when there is no room for marks.
    pub fn draw<'a>(
        &self,
        editor: &Editor,
        doc: &'a Document,
        view: &View,
        runs: &[(usize, u16)],
    ) -> Option<impl Decoration + 'a> {
        let x = view.area.x + column(view, doc)?;
        self.0
            .borrow_mut()
            .retain(|&view, _| editor.tree.contains(view));
        let asked = Asked {
            doc: doc.id(),
            version: doc.version(),
            language: doc.syntax().map(|syntax| syntax.root_language()),
            lines: unfolded(doc.text().slice(..), runs),
        };
        let starts = self.get(view.id, asked, |asked| {
            blocks::starts(doc.text().slice(..), doc.syntax(), &asked.lines)
        });
        let look = Look::of(&editor.theme);
        let (open, folded) = (ink(look.mark), ink(look.dim));
        let view = view.id;
        Some(move |renderer: &mut TextRenderer, pos: LinePos| {
            if !pos.first_visual_line {
                return;
            }
            let (mark, color) = if fold::is_folded(doc, view, pos.doc_line) {
                (FOLDED, folded)
            } else if starts.binary_search(&pos.doc_line).is_ok() {
                (OPEN, open)
            } else {
                return;
            };
            renderer.set_string(x, pos.visual_line, mark, Style::default().fg(color));
        })
    }
}

/// The lines in these runs, without the folded one that each but the last ends with.
fn unfolded(text: RopeSlice, runs: &[(usize, u16)]) -> Vec<Range<usize>> {
    let lines = runs.iter().enumerate().map(|(i, &(anchor, lines))| {
        let first = text.char_to_line(anchor);
        let folded = (i + 1 < runs.len()) as usize;
        let last = (first + lines as usize).saturating_sub(folded);
        first..last.min(text.len_lines())
    });
    lines.filter(|lines| !lines.is_empty()).collect()
}

/// The column of the marks in a view: the space behind the line numbers.
fn column(view: &View, doc: &Document) -> Option<u16> {
    if view.gutter_offset(doc) == 0 {
        return None;
    }
    let gutters = view.gutters();
    let numbers = gutters.iter().position(|g| *g == GutterType::LineNumbers)?;
    if gutters.get(numbers + 1) != Some(&GutterType::Spacer) {
        return None;
    }
    let before = gutters[..=numbers].iter();
    Some(before.map(|gutter| gutter.width(view, doc) as u16).sum())
}

/// The view and the line whose mark would be at this place on the screen.
fn line_at(editor: &Editor, x: u16, y: u16) -> Option<(ViewId, usize)> {
    editor.tree.views().find_map(|(view, _)| {
        let doc = &editor.documents[&view.doc];
        let inner = view.inner_area(doc);
        if x != view.area.x + column(view, doc)? || !has(inner, inner.x, y) {
            return None;
        }
        let text = doc.text().slice(..);
        let at = view.pos_at_screen_coords(doc, y, inner.x, true)?;
        let line = text.char_to_line(at);
        // Not on the other rows of a wrapped line, and not below the text.
        let start = view.screen_coords_at_pos(doc, text, text.line_to_char(line))?;
        (start.row == (y - inner.y) as usize).then_some((view.id, line))
    })
}

/// Fold or expand the block whose mark was clicked. False when there is none here.
pub fn click(editor: &mut Editor, x: u16, y: u16) -> bool {
    let Some((view, line)) = line_at(editor, x, y) else {
        return false;
    };
    let doc = doc_mut!(editor, &view!(editor, view).doc);
    let text = doc.text().clone();
    let text = text.slice(..);
    if fold::is_folded(doc, view, line) {
        let start = text.line_to_char(line + 1);
        doc.unfold(view, |fold| fold.start == start);
    } else {
        let blocks = blocks::around(text, doc.syntax(), line);
        let Some(&block) = blocks.iter().find(|block| block.first == line) else {
            return false;
        };
        doc.fold(view, [fold::lines(block)]);
    }
    editor.focus(view);
    true
}

#[cfg(test)]
#[allow(clippy::single_range_in_vec_init)]
mod tests {
    use super::*;
    use helix_core::Rope;

    #[test]
    fn asks_again_only_when_something_changed() {
        let marks = Marks::default();
        let asked = |version, lines| Asked {
            doc: DocumentId::default(),
            version,
            language: None,
            lines: vec![lines],
        };
        let mut times = 0;
        for (version, lines, expected) in [
            (0, 0..5, 1),
            (0, 0..5, 1),
            (0, 1..6, 2),
            (1, 1..6, 3),
            (1, 1..6, 3),
        ] {
            marks.get(ViewId::default(), asked(version, lines), |_| {
                times += 1;
                vec![]
            });
            assert_eq!(times, expected);
        }
    }

    #[test]
    fn folded_lines_are_not_looked_up() {
        let text = Rope::from("0\n1\n2\n3\n4\n5\n6\n7\n8\n9\n");
        let text = text.slice(..);
        assert_eq!(unfolded(text, &[(4, 5)]), [2..7]);
        assert_eq!(unfolded(text, &[(4, 50)]), [2..11]);
        // Lines 1 to 3, and 6, are hidden.
        assert_eq!(unfolded(text, &[(0, 1), (8, 2), (14, 2)]), [4..5, 7..9]);
    }
}
