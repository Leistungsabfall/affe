//! Fuzzy word completion (Requirement 36): the port of `FuzzyWordCompleter`,
//! `get_autocomplete_suggestions` and the completion part of prompt_toolkit's `Buffer`.
//!
//! - [`index`]: the incremental [`WordIndex`], the words of the document in suggestion order.
//! - [`rank`]: which words are candidates and the fuzzy match.
//! - this module: [`Completer`], the state of the completion (a flag and the open popup) and what
//!   happens to the buffer while one browses the suggestions.
//!
//! The popup itself is igel's `ListPopup`, floated at the cursor by the application
//! ([`crate::app`]) from [`Completer::popup`]; the keys are routed by the editor
//! ([`crate::editor`], `KeyContext::Completion`) into the methods below.
//!
//! # The two states (Python's net behaviour)
//!
//! Python keeps *two* things, and so does [`Completer`]:
//!
//! - **`active`** is `FuzzyWordCompleter.completion_active`, a flag set by Ctrl+Space. While it
//!   is set, typing a word char opens the popup (`complete_while_typing`), and typing anything
//!   else clears it. It is also what Esc looks at (Requirement 26.1).
//! - **the popup** is `Buffer.complete_state`: the list and the selected item. Any change of the
//!   text or of the cursor position drops it, whoever made the change (a click, Backspace, an
//!   arrow key, undo, …). The flag does *not* follow: after Ctrl+Space and a Left, the popup is
//!   gone, but the flag is still set, so the next word char typed shows suggestions again and the
//!   next Esc "cancels" the completion (it does nothing visible, but is consumed). That is
//!   Python's behaviour and is kept. [`Completer::validate`] implements the dropping: the state
//!   remembers the revision and cursor its own last edit left behind, and is dropped when they
//!   differ.
//!
//! Completion is never started in a read-only buffer (it could not insert anything).
//!
//! # What completion does to the text
//!
//! Like prompt_toolkit, selecting a suggestion *inserts it*: the prefix (and any suggestion
//! inserted before) is replaced by the item and the cursor goes behind it; selecting "nothing"
//! (the end of the cycle) or cancelling puts the original text back. The edit is a single
//! `replace_range` (one undo step) that is *withdrawn* with `TextBuffer::undo_discard` before the
//! next one is applied. So browsing leaves no undo steps and no redo entry behind, and **a
//! suggestion that stays is exactly one undo step** (undo restores the prefix and the cursor).
//! A typed prefix followed by an accepted suggestion are two steps: the typing run and the
//! replacement.
//!
//! # Differences from Python
//!
//! - Ties of the case-insensitive sort are ordered by the word itself (`Bar` before `bar`);
//!   Python left them in the arbitrary order of a `set`.
//! - A prefix is the run of word chars that ends at the cursor, and the char before the cursor is
//!   one scalar value, not a grapheme (they differ only for a word followed by a combining mark).
//! - The index is built on the first Ctrl+Space and kept up to date from then on (see [`index`]),
//!   instead of splitting the whole text on every keystroke.
//! - A click on an item selects it and closes the popup (Python: `go_to_completion` then
//!   `complete_state = None`, flag kept); the wheel scrolls the view without selecting.

pub mod index;
pub mod rank;

#[cfg(test)]
mod tests;

use igel::TextBuffer;

use crate::editor::navigation::is_word_char;
use crate::editor::overlays::word::under_cursor;
pub use index::WordIndex;

/// The open popup: the suggestions and which one is inserted.
#[derive(Debug, Clone)]
struct State {
    /// A new number for every list, so that the view knows when to replace its items.
    id: u64,
    items: Vec<String>,
    /// The inserted suggestion; `None` shows the original text.
    selected: Option<usize>,
    /// Where the prefix starts.
    start: usize,
    /// Where the cursor was when the popup opened (behind the prefix).
    origin: usize,
    /// The revision and cursor the last edit of ours left; anything else means the text moved on.
    expected: (u64, usize),
}

/// A view of the open popup for the widget that shows it.
#[derive(Debug, Clone, Copy)]
pub struct Popup<'a> {
    /// Changes whenever the list of suggestions is replaced.
    pub id: u64,
    /// The suggestions, best first.
    pub items: &'a [String],
    /// The suggestion that is currently inserted.
    pub selected: Option<usize>,
}

/// The completion of one buffer; see the module documentation.
#[derive(Debug, Default)]
pub struct Completer {
    index: Option<WordIndex>,
    active: bool,
    state: Option<State>,
    lists: u64,
}

impl Completer {
    /// A completer with nothing active (the index is built on the first request).
    pub fn new() -> Completer {
        Completer::default()
    }

    /// Forgets everything derived from the text: the word index (built again on the next
    /// request), the popup and the flag. For when the whole text was replaced.
    pub fn reset(&mut self) {
        self.index = None;
        self.state = None;
        self.active = false;
    }

    /// `FuzzyWordCompleter.completion_active`: whether typing word chars shows suggestions and Esc
    /// has a completion to cancel.
    pub fn is_active(&self) -> bool {
        self.active
    }

    /// `is_autocompletion_active`: whether the popup is open (it only opens with suggestions).
    pub fn has_popup(&self) -> bool {
        self.state.is_some()
    }

    /// The open popup.
    pub fn popup(&self) -> Option<Popup<'_>> {
        self.state.as_ref().map(|s| Popup {
            id: s.id,
            items: &s.items,
            selected: s.selected,
        })
    }

    /// Where the popup is anchored: the cursor position when it opened, or the cursor if that is
    /// further left (prompt_toolkit's menu position: `min(cursor_position,
    /// original_document.cursor_position)`). So the popup stays in place while one browses.
    pub fn menu_anchor(&self, buf: &TextBuffer) -> Option<usize> {
        self.state.as_ref().map(|s| s.origin.min(buf.cursor()))
    }

    /// The word index, once built.
    pub fn index(&self) -> Option<&WordIndex> {
        self.index.as_ref()
    }

    /// Drops the popup if the text or the cursor changed since the completion's own last edit
    /// (`_text_changed` and `_cursor_position_changed` of the buffer). The flag stays.
    pub fn validate(&mut self, buf: &TextBuffer) {
        if self
            .state
            .as_ref()
            .is_some_and(|s| s.expected != (buf.revision(), buf.cursor()))
        {
            self.state = None;
        }
    }

    /// Keeps the index up to date after an edit (a no-op until the first request). Cheap: it reads
    /// the lines that changed.
    pub fn maintain(&mut self, buf: &TextBuffer) {
        if let Some(index) = &mut self.index {
            index.sync(buf);
        }
    }

    /// Ctrl+Space without an open popup (`start_completion(select_first=False)`): sets the flag
    /// and opens the popup for the word before the cursor (an empty prefix after a non-word
    /// char), selecting nothing. With no suggestions there is no popup, but the flag stays.
    /// Does nothing in a read-only buffer.
    pub fn request(&mut self, buf: &TextBuffer) {
        if buf.is_read_only() {
            return;
        }
        self.active = true;
        self.state = None;
        self.suggest(buf);
    }

    /// The buffer received inserted text (a typed char, Enter, Tab, a bracketed paste: whatever
    /// calls `insert_text` in Python): the old popup is gone, and with the flag set the
    /// suggestions are made anew for the word before the cursor, or, if the char before the
    /// cursor is not a word char, the completion ends (`get_completions`).
    pub fn after_insert(&mut self, buf: &TextBuffer) {
        self.state = None;
        if !self.active {
            return;
        }
        if char_before_cursor(buf).is_some_and(is_word_char) {
            self.suggest(buf);
        } else {
            self.active = false;
        }
    }

    /// Enter: closes the popup and ends the completion, keeping the inserted text.
    pub fn close(&mut self) {
        self.state = None;
        self.active = false;
    }

    /// Esc (`handle_exit`): ends the completion and puts the original text back if a suggestion
    /// is inserted.
    pub fn cancel(&mut self, buf: &mut TextBuffer) {
        self.active = false;
        self.validate(buf);
        if self.state.is_some() {
            self.go_to(buf, None);
            self.state = None;
        }
    }

    /// Tab, Down, Ctrl+Space (`complete_next`): the next suggestion; after the last, the original
    /// text.
    pub fn select_next(&mut self, buf: &mut TextBuffer) {
        let Some(state) = &self.state else { return };
        let next = match state.selected {
            None => Some(0),
            Some(i) if i + 1 < state.items.len() => Some(i + 1),
            Some(_) => None,
        };
        self.go_to(buf, next);
    }

    /// Shift+Tab, Up (`complete_previous`): the previous suggestion; before the first, the
    /// original text.
    pub fn select_prev(&mut self, buf: &mut TextBuffer) {
        let Some(state) = &self.state else { return };
        let prev = match state.selected {
            None => state.items.len().checked_sub(1),
            Some(0) => None,
            Some(i) => Some(i - 1),
        };
        self.go_to(buf, prev);
    }

    /// A click on item `index` of the popup (`go_to_completion(y)`, then `complete_state =
    /// None`): inserts it and closes the popup; the flag stays.
    pub fn pick(&mut self, buf: &mut TextBuffer, index: usize) {
        self.validate(buf);
        if self.state.as_ref().is_some_and(|s| index < s.items.len()) {
            self.go_to(buf, Some(index));
            self.state = None;
        }
    }

    /// Inserts suggestion `index` (or restores the original text for `None`).
    fn go_to(&mut self, buf: &mut TextBuffer, index: Option<usize>) {
        let Some(state) = &mut self.state else { return };
        if state.selected.is_some() {
            buf.undo_discard();
        }
        state.selected = index;
        if let Some(i) = index {
            // The selection is gone with any text change (`_text_changed`); drop it before the
            // edit so that withdrawing the edit does not bring it back.
            buf.clear_selection();
            let item = &state.items[i];
            buf.replace_range(state.start..buf.cursor(), item);
            // The cursor goes behind the suggestion, also for an empty prefix (where
            // `replace_range` would leave it in front of the inserted text).
            buf.set_cursor(state.start + item.chars().count());
        }
        state.expected = (buf.revision(), buf.cursor());
    }

    /// Makes the suggestions for the word before the cursor and opens the popup with them.
    fn suggest(&mut self, buf: &TextBuffer) {
        let cursor = buf.cursor();
        let prefix = prefix_before_cursor(buf);
        let prefix_chars = prefix.chars().count();
        let index = self.index.get_or_insert_with(|| WordIndex::build(buf));
        index.sync(buf);
        let before = buf.slice(buf.line_start(buf.cursor_line_col().0)..cursor);
        let after = buf.slice(cursor..buf.line_end(buf.cursor_line_col().0));
        let word = under_cursor(&before, &after, buf.selection_range().is_some());
        let items = index.suggestions(&prefix, &word);
        self.state = if items.is_empty() {
            None
        } else {
            self.lists += 1;
            Some(State {
                id: self.lists,
                items,
                selected: None,
                start: cursor - prefix_chars,
                origin: cursor,
                expected: (buf.revision(), cursor),
            })
        };
    }
}

/// The char before the cursor (a line break at the start of a line).
fn char_before_cursor(buf: &TextBuffer) -> Option<char> {
    buf.cursor().checked_sub(1).and_then(|i| buf.char_at(i))
}

/// The run of word chars that ends at the cursor (`get_prefix`: the last `\w+` before the cursor,
/// which is the run touching the cursor, or nothing when the char before it is not a word char).
fn prefix_before_cursor(buf: &TextBuffer) -> String {
    let mut start = buf.cursor();
    while start > 0 && buf.char_at(start - 1).is_some_and(is_word_char) {
        start -= 1;
    }
    buf.slice(start..buf.cursor())
}
