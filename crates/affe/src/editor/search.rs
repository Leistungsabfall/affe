//! The editor side of find and replace: the commands of [`crate::find`] applied to this
//! editor's buffer, and the state the find highlight needs.
//!
//! The toolbars own the query (the text of the find field and *Match Case*); the application
//! passes it in with every command. The one thing the editor remembers is the query to
//! *highlight*, which the application sets while the find toolbar is shown and clears when it is
//! hidden ([`EditorView::set_find_highlight`]).

use std::rc::Rc;

use igel::TextBuffer;

use super::EditorView;
use crate::find::replace::{self, ReplaceOutcome};
use crate::find::{self, FindIndex, FindQuery, Matches};

/// The search cache and the highlighted query of an editor.
#[derive(Default)]
pub(super) struct FindState {
    index: FindIndex,
    /// The query whose matches are highlighted (`Some` while the find toolbar is shown).
    highlight: Option<FindQuery>,
}

impl FindState {
    /// The matches to highlight in this frame: `None` while the toolbar is hidden or the query is
    /// empty. A cache lookup unless the text or the query changed.
    pub(super) fn highlighted_matches(&mut self, buffer: &TextBuffer) -> Option<Rc<Matches>> {
        let query = self.highlight.as_ref()?;
        let matches = self.index.matches(buffer, query);
        (!matches.is_empty()).then_some(matches)
    }
}

impl EditorView {
    /// Highlights the matches of `query` (`Some`) or stops highlighting (`None`). Stopping also
    /// drops the cached copies of the document.
    pub fn set_find_highlight(&mut self, query: Option<FindQuery>) {
        if query.is_none() && self.find.highlight.is_some() {
            self.find.index.invalidate();
        }
        self.find.highlight = query;
    }

    /// Forgets the cached copies of the document and the matches (the text was replaced by one
    /// that the cache's revision key cannot tell from the old one).
    pub(super) fn invalidate_find_cache(&mut self) {
        self.find.index.invalidate();
    }

    /// The search info for the bottom bar (see [`FindIndex::info`]).
    pub fn find_info(&mut self, query: &FindQuery) -> String {
        self.find.index.info(&self.buffer, query)
    }

    /// The number of matches of `query` (`get_find_matches`).
    pub fn find_count(&mut self, query: &FindQuery) -> usize {
        self.find.index.count(&self.buffer, query)
    }

    /// Clears the selection (`buffer.exit_selection()`).
    pub fn exit_selection(&mut self) {
        self.buffer.clear_selection();
    }

    /// `move_cursor_to_next_match` (see [`find::move_to_next_match`]).
    pub fn find_move(
        &mut self,
        query: &FindQuery,
        keep_position_if_on_cursor: bool,
        backwards: bool,
    ) -> bool {
        find::move_to_next_match(
            &mut self.find.index,
            &mut self.buffer,
            query,
            keep_position_if_on_cursor,
            backwards,
        )
    }

    /// Selects the match at or after the cursor, for closing the toolbar (see
    /// [`find::select_match_at_cursor`]).
    pub fn find_select_at_cursor(&mut self, query: &FindQuery) -> bool {
        find::select_match_at_cursor(&mut self.find.index, &mut self.buffer, query)
    }

    /// Replace or Replace All (see [`replace::replace_match`]).
    pub fn replace(
        &mut self,
        query: &FindQuery,
        replace_text: &str,
        replace_all: bool,
    ) -> ReplaceOutcome {
        replace::replace_match(
            &mut self.find.index,
            &mut self.buffer,
            query,
            replace_text,
            replace_all,
        )
    }

    /// The work the search cache did so far (for tests).
    #[cfg(test)]
    pub fn find_stats(&self) -> find::Stats {
        self.find.index.stats
    }
}
