//! ph: what each view of a document has folded.

use std::ops::Range;

use helix_core::{
    folds::{self, Folds},
    Range as Selected, RopeSlice, Selection,
};
use helix_stdx::rope::RopeSliceExt;

use crate::{Document, DocumentId, ViewId};

/// What a view had folded before a look at other places, such as the matches of a search that is
/// still being typed.
pub struct Folded {
    place: (DocumentId, ViewId),
    /// The text these are for.
    version: i32,
    folds: Folds,
    selection: Selection,
}

impl Document {
    pub fn folds(&self, view: ViewId) -> Option<&Folds> {
        self.folds.get(&view)
    }

    /// The hidden ranges in a view, sorted and apart from each other.
    pub fn hidden(&self, view: ViewId) -> &[Range<usize>] {
        self.folds.get(&view).map_or(&[], Folds::hidden)
    }

    /// Where the cursor of a selection shows. One that ends with a folded block has it at the end
    /// of the block's first line, where the text has the last line that is hidden.
    pub fn cursor_in_sight(&self, view: ViewId, range: &Selected) -> usize {
        let text = self.text().slice(..);
        folds::in_sight(text, self.hidden(view), range.cursor(text))
    }

    /// The line that cursor is on.
    pub fn cursor_line_in_sight(&self, view: ViewId, range: &Selected) -> usize {
        self.text().char_to_line(self.cursor_in_sight(view, range))
    }

    /// Hide these lines, first and last. Cursors in them go to the line before.
    pub fn fold(&mut self, view: ViewId, lines: impl IntoIterator<Item = (usize, usize)>) {
        let text = self.text().clone();
        let text = text.slice(..);
        let all = self.folds.entry(view).or_default();
        all.add(text, lines);
        let hidden = all.hidden().to_vec();

        let selection = self.selection(view).clone().transform(|range| {
            let open = Folds::opened_by(&hidden, range);
            open.map_or(range, |fold| Selected::point(first_line(text, fold)))
        });
        self.set_selection(view, selection);
        // The top row can't be a hidden line.
        let mut offset = self.view_offset(view);
        if let Some(fold) = folds::hiding(&hidden, offset.anchor) {
            offset.anchor = text.line_to_char(text.char_to_line(fold.start) - 1);
            offset.vertical_offset = 0;
            self.set_view_offset(view, offset);
        }
    }

    /// Open the folds for which this is true. Whether there were any.
    pub fn unfold(&mut self, view: ViewId, which: impl FnMut(&Range<usize>) -> bool) -> bool {
        let all = self.folds.get_mut(&view);
        all.is_some_and(|folds| folds.open(which))
    }

    /// `None` when nothing is folded.
    pub fn folded(&self, view: ViewId) -> Option<Folded> {
        let folds = self.folds.get(&view).filter(|folds| !folds.is_empty())?;
        Some(Folded {
            place: (self.id(), view),
            version: self.version(),
            folds: folds.clone(),
            selection: self.selection(view).clone(),
        })
    }

    /// Go back after a look at other places, and fold again what it has opened. Not when the text
    /// has changed since.
    pub fn refold(&mut self, folded: &Option<Folded>) {
        let Some(folded) = folded else { return };
        let (doc, view) = folded.place;
        if doc == self.id() && folded.version == self.version() && self.folds.contains_key(&view) {
            self.folds.insert(view, folded.folds.clone());
            self.set_selection(view, folded.selection.clone());
        }
    }

    /// Open what the cursors have landed in.
    pub(crate) fn unfold_at_cursors(&mut self, view: ViewId) {
        if let (Some(folds), Some(selection)) =
            (self.folds.get_mut(&view), self.selections.get(&view))
        {
            folds.open_for(selection);
        }
    }
}

/// Where the text of a fold's first line starts.
fn first_line(text: RopeSlice, fold: &Range<usize>) -> usize {
    let line = text.char_to_line(fold.start) - 1;
    let indent = text.line(line).first_non_whitespace_char().unwrap_or(0);
    text.line_to_char(line) + indent
}
