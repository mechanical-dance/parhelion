//! ph: what each view of a document has folded.

use std::ops::Range;

use helix_core::{
    folds::{self, Folds},
    Range as Selected, RopeSlice,
};
use helix_stdx::rope::RopeSliceExt;

use crate::{Document, ViewId};

impl Document {
    pub fn folds(&self, view: ViewId) -> Option<&Folds> {
        self.folds.get(&view)
    }

    /// The hidden ranges in a view, sorted and apart from each other.
    pub fn hidden(&self, view: ViewId) -> &[Range<usize>] {
        self.folds.get(&view).map_or(&[], Folds::hidden)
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
