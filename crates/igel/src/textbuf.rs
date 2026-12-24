//! The editable text buffer shared by the Editor and the single-line input widgets.
//!
//! [`TextBuffer`] wraps a [`ropey::Rope`] and adds the state an editor needs: a cursor, a selection
//! anchor, a preferred column for vertical movement, a revision counter, an edit log for background
//! workers, a read-only flag, and undo/redo with typing-run grouping (Requirement 9).
//!
//! # Positions
//!
//! * All positions are **char indices** into the rope (`0..=len_chars()`).
//! * The cursor and the selection anchor always lie on **grapheme cluster boundaries** (as defined
//!   by [`crate::text::graphemes`]). `\r\n` is one grapheme even though the buffer is expected to
//!   be LF-normalised. [`TextBuffer::set_cursor`] snaps *down* to the start of the cluster it lands
//!   in; edits that leave the cursor inside a cluster (for example typing `a` in front of an
//!   existing combining mark) snap it *up* to the end of the cluster, so continued typing appears
//!   after what was just typed.
//! * Lines are separated by `'\n'` only (the `ropey` Unicode line-break features are disabled), so
//!   `line_count() == text.split('\n').count()`, exactly like prompt_toolkit's `Document.lines`.
//!   A trailing `\n` therefore yields a final empty line.
//! * A *column* in [`TextBuffer::char_to_line_col`] / [`TextBuffer::line_col_to_char`] counts
//!   chars. [`TextBuffer::grapheme_col`] counts grapheme clusters and [`TextBuffer::display_col`]
//!   counts terminal cells.
//!
//! Boundary queries work on the line containing the position (ASCII neighbours take a fast path),
//! so they cost *O(length of the line)* in the worst case.
//!
//! # Preferred column
//!
//! Like prompt_toolkit's `Buffer.preferred_column`, the remembered column is counted in
//! **grapheme clusters** from the start of the line. [`TextBuffer::move_up`] and
//! [`TextBuffer::move_down`] remember the column they started from and return to it on the next
//! vertical move when the intermediate lines were shorter. Any other cursor change and any edit
//! forgets it. Like prompt_toolkit, moving up from the first line or down from the last line
//! does not jump to the start/end of the document: the cursor stays on that line (at the preferred
//! column, clamped to the line) and the call returns `false` if nothing moved.
//!
//! # Edits and the edit log
//!
//! Every text change funnels through one primitive, [`TextBuffer::replace_range`]. Each change
//! bumps [`TextBuffer::revision`] by exactly one (undo and redo included) and appends an
//! [`EditLogEntry`] describing the changed range and the line-count delta. Workers keep the
//! revision they last processed and call [`TextBuffer::edits_since`]; if the log has dropped
//! entries they still need ([`EDIT_LOG_CAPACITY`] bounds its length) they receive
//! [`EditLogTruncated`] and must resynchronise from a [`TextBuffer::snapshot`].
//!
//! Every edit clears the selection (as prompt_toolkit does when its text changes) and the
//! preferred column, and clears the redo stack. Empty edits (nothing removed, nothing inserted) and
//! edits on a read-only buffer are no-ops that return `false`.
//!
//! # Undo and redo
//!
//! The undo stack stores operations (start, removed text, inserted text), never copies of the
//! whole document, plus the cursor and selection before and after each *group*.
//!
//! * [`TextBuffer::type_char`] is the typing entry point. A run of typed printable characters is
//!   **one** undo step, for as long as nothing else happens in between: any cursor or selection
//!   change, any other edit command, undo/redo, or [`TextBuffer::break_undo_group`] ends the run.
//!   Spaces are printable and do not end a run, so a typed sentence is a single step (the choice
//!   is "an uninterrupted run of typed characters", not "one word"). Control characters
//!   (`\n`, `\t`, …) typed through `type_char` are treated as commands: they are their own step
//!   and end the run.
//! * Every other edit ([`insert`](TextBuffer::insert), deletes, [`replace_range`](TextBuffer::replace_range),
//!   [`replace_selection`](TextBuffer::replace_selection), …) is its own undo step.
//! * [`TextBuffer::transaction`] makes several edits one undo step (indent a selection, atomic
//!   Backspace on a bracket pair, …). Cursor and selection set inside the closure are part of the
//!   recorded "after" state.
//! * Navigation and selection changes never touch the redo stack; any edit clears it.
//! * Undo and redo restore the recorded cursor and selection exactly.
//!
//! The undo history is not capped.

use std::collections::VecDeque;
use std::ops::Range;

pub use ropey::Rope;
use ropey::RopeSlice;

use crate::text::{grapheme_width, graphemes, str_width};

/// Maximum number of [`EditLogEntry`] values retained by a buffer.
pub const EDIT_LOG_CAPACITY: usize = 4096;

/// A description of one change to the rope, as seen by background workers.
///
/// Entries are produced for every text change, including undo and redo. Ranges refer to the
/// document *before* the change; the inserted text occupies `start..start + inserted_chars` after
/// it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditLogEntry {
    /// The buffer revision after this change (revisions are consecutive).
    pub revision: u64,
    /// Char index where the change starts.
    pub start: usize,
    /// Number of chars removed at `start`.
    pub removed_chars: usize,
    /// Number of chars inserted at `start`.
    pub inserted_chars: usize,
    /// Byte offset of `start`.
    pub start_byte: usize,
    /// Number of bytes removed.
    pub removed_bytes: usize,
    /// Number of bytes inserted.
    pub inserted_bytes: usize,
    /// The (0-based) line containing `start`.
    pub start_line: usize,
    /// The column of `start` in its line, in chars.
    pub start_col: usize,
    /// Number of `\n` removed: the removed text spans `removed_newlines + 1` lines, the first of
    /// them `start_line`.
    pub removed_newlines: usize,
    /// Number of `\n` inserted.
    pub inserted_newlines: usize,
    /// Change in the number of lines: newlines inserted minus newlines removed.
    pub line_delta: i64,
}

impl EditLogEntry {
    /// The removed bytes, in the document before the change.
    pub fn old_byte_range(&self) -> Range<usize> {
        self.start_byte..self.start_byte + self.removed_bytes
    }

    /// The inserted bytes, in the document after the change.
    pub fn new_byte_range(&self) -> Range<usize> {
        self.start_byte..self.start_byte + self.inserted_bytes
    }
}

/// Returned by [`TextBuffer::edits_since`] when entries the caller needs were already dropped from
/// the bounded log. The caller must resynchronise from a [`TextBuffer::snapshot`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditLogTruncated;

impl std::fmt::Display for EditLogTruncated {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the edit log no longer covers the requested revision")
    }
}

impl std::error::Error for EditLogTruncated {}

/// A consistent, cheap copy of the document for a worker thread.
#[derive(Debug, Clone)]
pub struct Snapshot {
    /// The buffer revision the rope corresponds to.
    pub revision: u64,
    /// The document (an O(1) clone of the buffer's rope).
    pub rope: Rope,
}

/// The cursor and selection anchor, as recorded around undo groups.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CursorState {
    /// The cursor, as a char index.
    pub cursor: usize,
    /// The selection anchor, if a selection was started.
    pub anchor: Option<usize>,
}

/// One recorded text operation: replacing `removed` with `inserted` at char index `start`.
#[derive(Debug, Clone)]
struct Edit {
    start: usize,
    removed: String,
    inserted: String,
    removed_chars: usize,
    inserted_chars: usize,
}

/// One undo step: one or more edits applied and reverted atomically.
#[derive(Debug, Clone)]
struct UndoGroup {
    edits: Vec<Edit>,
    before: CursorState,
    after: CursorState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditKind {
    /// Produced by [`TextBuffer::type_char`]; may merge into the current typing run.
    Typed,
    /// Any other edit; always its own undo step (unless inside a transaction).
    Command,
}

/// A rope-backed editable text buffer; see the [module documentation](self).
#[derive(Debug, Clone)]
pub struct TextBuffer {
    rope: Rope,
    cursor: usize,
    anchor: Option<usize>,
    preferred_col: Option<usize>,
    revision: u64,
    read_only: bool,
    edit_log: VecDeque<EditLogEntry>,
    undo_stack: Vec<UndoGroup>,
    redo_stack: Vec<UndoGroup>,
    /// True while the top of the undo stack is a typing run that the next typed char may extend.
    typing_open: bool,
    tx_depth: usize,
    tx_before: CursorState,
    tx_group_open: bool,
}

impl Default for TextBuffer {
    fn default() -> Self {
        Self::new("")
    }
}

impl TextBuffer {
    // ----- construction and read access -------------------------------------------------------

    /// Creates a writable buffer holding `text`, with the cursor at the start. Revision is 0 and
    /// the undo history is empty.
    pub fn new(text: &str) -> Self {
        Self::with_read_only(text, false)
    }

    /// Creates a buffer holding `text`, optionally read-only.
    pub fn with_read_only(text: &str, read_only: bool) -> Self {
        let cursor = CursorState {
            cursor: 0,
            anchor: None,
        };
        TextBuffer {
            rope: Rope::from_str(text),
            cursor: 0,
            anchor: None,
            preferred_col: None,
            revision: 0,
            read_only,
            edit_log: VecDeque::new(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            typing_open: false,
            tx_depth: 0,
            tx_before: cursor,
            tx_group_open: false,
        }
    }

    /// The whole document as a `String`.
    pub fn text(&self) -> String {
        self.rope.to_string()
    }

    /// The text in the char range `range` (clamped to the document).
    pub fn slice(&self, range: Range<usize>) -> String {
        let len = self.len_chars();
        let end = range.end.min(len);
        let start = range.start.min(end);
        self.rope.slice(start..end).to_string()
    }

    /// The underlying rope.
    pub fn rope(&self) -> &Rope {
        &self.rope
    }

    /// The char at `idx`, if in range.
    pub fn char_at(&self, idx: usize) -> Option<char> {
        self.rope.get_char(idx)
    }

    /// The number of chars in the document.
    pub fn len_chars(&self) -> usize {
        self.rope.len_chars()
    }

    /// True if the document is empty.
    pub fn is_empty(&self) -> bool {
        self.rope.len_chars() == 0
    }

    /// The number of lines; always at least 1 (`text.split('\n').count()`).
    pub fn line_count(&self) -> usize {
        self.rope.len_lines()
    }

    /// The char index where `line` starts (clamped to the last line).
    pub fn line_start(&self, line: usize) -> usize {
        self.rope.line_to_char(line.min(self.line_count() - 1))
    }

    /// The char index where the content of `line` ends: just before its `\n` (or `\r\n`), or the
    /// end of the document for the last line.
    pub fn line_end(&self, line: usize) -> usize {
        let line = line.min(self.line_count() - 1);
        let start = self.rope.line_to_char(line);
        if line + 1 >= self.line_count() {
            return self.len_chars();
        }
        let mut end = self.rope.line_to_char(line + 1) - 1; // before the '\n'
        if end > start && self.rope.char(end - 1) == '\r' {
            end -= 1;
        }
        end
    }

    /// The number of chars in the content of `line` (terminator excluded).
    pub fn line_len(&self, line: usize) -> usize {
        self.line_end(line) - self.line_start(line)
    }

    /// The content of `line` as a rope slice (terminator excluded).
    pub fn line_slice(&self, line: usize) -> RopeSlice<'_> {
        self.rope.slice(self.line_start(line)..self.line_end(line))
    }

    /// The content of `line` (terminator excluded), or `None` if the line does not exist.
    pub fn line(&self, line: usize) -> Option<String> {
        (line < self.line_count()).then(|| self.line_slice(line).to_string())
    }

    /// Converts a char index (clamped) to `(line, col)`, with `col` counted in chars.
    pub fn char_to_line_col(&self, idx: usize) -> (usize, usize) {
        let idx = idx.min(self.len_chars());
        let line = self.rope.char_to_line(idx);
        (line, idx - self.rope.line_to_char(line))
    }

    /// Converts `(line, col)` to a char index. `line` is clamped to the last line and `col`
    /// (in chars) to the length of the line content. The result is *not* snapped to a grapheme
    /// boundary; pass it through [`set_cursor`](Self::set_cursor) for that.
    pub fn line_col_to_char(&self, line: usize, col: usize) -> usize {
        let line = line.min(self.line_count() - 1);
        self.line_start(line) + col.min(self.line_len(line))
    }

    /// The column of `idx` counted in grapheme clusters from the start of its line. `idx` is
    /// expected to be on a grapheme boundary.
    pub fn grapheme_col(&self, idx: usize) -> usize {
        let (line, _) = self.char_to_line_col(idx);
        let start = self.line_start(line);
        let prefix = self
            .rope
            .slice(start..idx.min(self.len_chars()))
            .to_string();
        graphemes(&prefix).count()
    }

    /// The column of `idx` in terminal cells from the start of its line (see
    /// [`str_width`]; tabs are zero-width here and must be expanded by the view).
    pub fn display_col(&self, idx: usize) -> usize {
        let (line, _) = self.char_to_line_col(idx);
        let start = self.line_start(line);
        let prefix = self
            .rope
            .slice(start..idx.min(self.len_chars()))
            .to_string();
        str_width(&prefix)
    }

    /// The char index of the grapheme in `line` that covers terminal cell `cell_col` (for mouse
    /// hit-testing). Clicking either cell of a wide grapheme yields its start; columns beyond the
    /// line yield the end of its content.
    pub fn char_at_display_col(&self, line: usize, cell_col: usize) -> usize {
        let line = line.min(self.line_count() - 1);
        let content = self.line_slice(line).to_string();
        let mut chars = 0;
        let mut cells = 0;
        for g in graphemes(&content) {
            let w = grapheme_width(g);
            if cells + w > cell_col {
                break;
            }
            cells += w;
            chars += g.chars().count();
        }
        self.line_start(line) + chars
    }

    // ----- revision, edit log, snapshot, read-only -------------------------------------------

    /// The number of text changes applied so far (undo and redo count). Starts at 0.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The edits that happened after `revision`, oldest first. Empty if `revision` is current.
    ///
    /// The log keeps the last [`EDIT_LOG_CAPACITY`] entries; asking for older history returns
    /// [`EditLogTruncated`].
    pub fn edits_since(&self, revision: u64) -> Result<Vec<EditLogEntry>, EditLogTruncated> {
        if revision >= self.revision {
            return Ok(Vec::new());
        }
        match self.edit_log.front() {
            // Revisions in the log are consecutive, so the wanted entries are a suffix whose
            // start is found by arithmetic instead of a scan of the whole (4096 entries) log.
            Some(first) if first.revision <= revision + 1 => {
                let skip = (revision + 1 - first.revision) as usize;
                Ok(self.edit_log.iter().skip(skip).copied().collect())
            }
            _ => Err(EditLogTruncated),
        }
    }

    /// A cheap (O(1)) copy of the document together with its revision, for worker threads.
    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            revision: self.revision,
            rope: self.rope.clone(),
        }
    }

    /// True if all editing operations (including undo/redo) are disabled.
    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    /// Enables or disables the read-only flag. Does not change the history.
    pub fn set_read_only(&mut self, read_only: bool) {
        self.read_only = read_only;
    }

    // ----- cursor -----------------------------------------------------------------------------

    /// The cursor as a char index on a grapheme boundary.
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// The cursor as `(line, col)` with `col` in chars.
    pub fn cursor_line_col(&self) -> (usize, usize) {
        self.char_to_line_col(self.cursor)
    }

    /// The cursor and selection anchor together.
    pub fn cursor_state(&self) -> CursorState {
        CursorState {
            cursor: self.cursor,
            anchor: self.anchor,
        }
    }

    /// Moves the cursor to `pos`, clamped to the document and snapped down to a grapheme
    /// boundary. Returns the resulting position. The selection anchor is left alone, so an
    /// active selection grows or shrinks with the cursor.
    pub fn set_cursor(&mut self, pos: usize) -> usize {
        let pos = self.snap_down(pos);
        self.move_cursor_to(pos);
        self.cursor
    }

    fn move_cursor_to(&mut self, pos: usize) {
        if pos != self.cursor {
            self.cursor = pos;
            self.preferred_col = None;
            self.typing_open = false;
        }
    }

    /// Moves one grapheme left. Returns false at the start of the document.
    pub fn move_left(&mut self) -> bool {
        let to = self.prev_boundary(self.cursor);
        let moved = to != self.cursor;
        self.move_cursor_to(to);
        moved
    }

    /// Moves one grapheme right. Returns false at the end of the document.
    pub fn move_right(&mut self) -> bool {
        let to = self.next_boundary(self.cursor);
        let moved = to != self.cursor;
        self.move_cursor_to(to);
        moved
    }

    /// Moves to the start of the current line.
    pub fn move_line_start(&mut self) {
        let (line, _) = self.cursor_line_col();
        self.move_cursor_to(self.line_start(line));
    }

    /// Moves to the end of the content of the current line (before its newline).
    pub fn move_line_end(&mut self) {
        let (line, _) = self.cursor_line_col();
        self.move_cursor_to(self.line_end(line));
    }

    /// Moves to the start of the document.
    pub fn move_doc_start(&mut self) {
        self.move_cursor_to(0);
    }

    /// Moves to the end of the document.
    pub fn move_doc_end(&mut self) {
        self.move_cursor_to(self.len_chars());
    }

    /// Moves `count` lines up keeping the preferred column (see the module docs). Returns true
    /// if the cursor moved.
    pub fn move_up(&mut self, count: usize) -> bool {
        self.move_vertical(count, false)
    }

    /// Moves `count` lines down keeping the preferred column. Returns true if the cursor moved.
    pub fn move_down(&mut self, count: usize) -> bool {
        self.move_vertical(count, true)
    }

    fn move_vertical(&mut self, count: usize, down: bool) -> bool {
        let (line, _) = self.cursor_line_col();
        let col = self
            .preferred_col
            .unwrap_or_else(|| self.grapheme_col(self.cursor));
        let target_line = if down {
            line.saturating_add(count).min(self.line_count() - 1)
        } else {
            line.saturating_sub(count)
        };
        let target = self.char_at_grapheme_col(target_line, col);
        let moved = target != self.cursor;
        self.move_cursor_to(target);
        // `move_cursor_to` forgets the preferred column; vertical moves keep it.
        self.preferred_col = Some(col);
        moved
    }

    /// The char index of the `col`-th grapheme of `line`, clamped to the end of its content.
    fn char_at_grapheme_col(&self, line: usize, col: usize) -> usize {
        let content = self.line_slice(line).to_string();
        let mut chars = 0;
        for g in graphemes(&content).take(col) {
            chars += g.chars().count();
        }
        self.line_start(line) + chars
    }

    // ----- grapheme boundaries ----------------------------------------------------------------

    /// True if `idx` (clamped) is a grapheme cluster boundary.
    pub fn is_grapheme_boundary(&self, idx: usize) -> bool {
        let len = self.len_chars();
        if idx == 0 || idx >= len {
            return true;
        }
        let prev = self.rope.char(idx - 1);
        let next = self.rope.char(idx);
        if plain_ascii_pair(prev, next) || prev == '\n' {
            return true;
        }
        let (text, start) = self.line_string(self.rope.char_to_line(idx));
        let target = idx - start;
        let mut off = 0;
        for g in graphemes(&text) {
            if off >= target {
                return off == target;
            }
            off += g.chars().count();
        }
        off == target
    }

    /// The smallest grapheme boundary strictly greater than `idx`, or the end of the document.
    pub fn next_boundary(&self, idx: usize) -> usize {
        let len = self.len_chars();
        if idx + 1 >= len {
            return len;
        }
        if plain_ascii_pair(self.rope.char(idx), self.rope.char(idx + 1)) {
            return idx + 1;
        }
        let (text, start) = self.line_string(self.rope.char_to_line(idx));
        let target = idx - start;
        let mut off = 0;
        for g in graphemes(&text) {
            off += g.chars().count();
            if off > target {
                return start + off;
            }
        }
        len
    }

    /// The largest grapheme boundary strictly less than `idx`, or 0.
    pub fn prev_boundary(&self, idx: usize) -> usize {
        let idx = idx.min(self.len_chars());
        if idx <= 1 {
            return 0;
        }
        if plain_ascii_pair(self.rope.char(idx - 2), self.rope.char(idx - 1)) {
            return idx - 1;
        }
        let (text, start) = self.line_string(self.rope.char_to_line(idx - 1));
        let target = idx - start;
        let mut last = 0;
        let mut off = 0;
        for g in graphemes(&text) {
            if off >= target {
                break;
            }
            last = off;
            off += g.chars().count();
        }
        start + last
    }

    /// `idx` clamped to the document and moved down to the start of its grapheme cluster.
    fn snap_down(&self, idx: usize) -> usize {
        let idx = idx.min(self.len_chars());
        if self.is_grapheme_boundary(idx) {
            idx
        } else {
            self.prev_boundary(idx)
        }
    }

    /// `idx` clamped to the document and moved up to the end of its grapheme cluster.
    fn snap_up(&self, idx: usize) -> usize {
        let idx = idx.min(self.len_chars());
        if self.is_grapheme_boundary(idx) {
            idx
        } else {
            self.next_boundary(idx)
        }
    }

    /// The text of `line` including its terminator, and the char index where it starts.
    fn line_string(&self, line: usize) -> (String, usize) {
        let start = self.rope.line_to_char(line);
        (self.rope.line(line).to_string(), start)
    }

    // ----- selection --------------------------------------------------------------------------

    /// The raw selection anchor, if a selection was started (it may equal the cursor).
    pub fn selection_anchor(&self) -> Option<usize> {
        self.anchor
    }

    /// Starts a selection at the cursor (re-anchoring if one already exists).
    pub fn start_selection(&mut self) {
        self.set_anchor(Some(self.cursor));
    }

    /// Starts a selection at the cursor unless one is already active (for Shift+movement).
    pub fn extend_selection(&mut self) {
        if self.anchor.is_none() {
            self.start_selection();
        }
    }

    /// Removes the selection anchor.
    pub fn clear_selection(&mut self) {
        self.set_anchor(None);
    }

    /// Selects `anchor..cursor` (both clamped and snapped down to grapheme boundaries); the
    /// cursor ends up at `cursor`.
    pub fn select(&mut self, anchor: usize, cursor: usize) {
        let anchor = self.snap_down(anchor);
        self.set_cursor(cursor);
        self.set_anchor(Some(anchor));
    }

    /// Selects the whole document with the cursor at the end.
    pub fn select_all(&mut self) {
        self.select(0, self.len_chars());
    }

    fn set_anchor(&mut self, anchor: Option<usize>) {
        if anchor != self.anchor {
            self.anchor = anchor;
            self.typing_open = false;
        }
    }

    /// The ordered char range between the anchor and the cursor, or `None` when there is no
    /// anchor or the selection is empty.
    pub fn selection_range(&self) -> Option<Range<usize>> {
        let anchor = self.anchor?;
        (anchor != self.cursor).then(|| anchor.min(self.cursor)..anchor.max(self.cursor))
    }

    /// The selected text, if the selection is non-empty.
    pub fn selected_text(&self) -> Option<String> {
        self.selection_range().map(|r| self.slice(r))
    }

    // ----- edits ------------------------------------------------------------------------------

    /// The single edit primitive: replaces the chars in `range` (clamped) with `text`.
    ///
    /// The cursor is tracked through the change: unchanged if at or before the start of the
    /// range, shifted if after it, and moved to the end of the inserted text if it was inside.
    /// Ends the typing run and is its own undo step (or part of the current
    /// [`transaction`](Self::transaction)). Returns false if nothing changed (read-only buffer or
    /// an empty edit).
    pub fn replace_range(&mut self, range: Range<usize>, text: &str) -> bool {
        self.edit(range, text, None, EditKind::Command)
    }

    /// Inserts `text` at the cursor and leaves the cursor after it. Its own undo step (use this
    /// for paste); see [`type_char`](Self::type_char) for typing.
    pub fn insert(&mut self, text: &str) -> bool {
        let at = self.cursor;
        let after = at + text.chars().count();
        self.edit(at..at, text, Some(after), EditKind::Command)
    }

    /// Types one character: replaces the selection if there is one, else inserts at the cursor.
    /// Consecutive calls form one undo step (see the module docs). Control characters are
    /// treated like [`insert`](Self::insert).
    pub fn type_char(&mut self, c: char) -> bool {
        let mut buf = [0u8; 4];
        let s: &str = c.encode_utf8(&mut buf);
        let range = self.selection_range().unwrap_or(self.cursor..self.cursor);
        let after = range.start + 1;
        let kind = if c.is_control() {
            EditKind::Command
        } else {
            EditKind::Typed
        };
        self.edit(range, s, Some(after), kind)
    }

    /// Replaces the selection with `text` (or inserts at the cursor if nothing is selected) and
    /// leaves the cursor after the text. Its own undo step.
    pub fn replace_selection(&mut self, text: &str) -> bool {
        let range = self.selection_range().unwrap_or(self.cursor..self.cursor);
        let after = range.start + text.chars().count();
        self.edit(range, text, Some(after), EditKind::Command)
    }

    /// Deletes the selected text, leaving the cursor at its start. Returns false if nothing was
    /// selected.
    pub fn delete_selection(&mut self) -> bool {
        match self.selection_range() {
            Some(range) => {
                let start = range.start;
                self.edit(range, "", Some(start), EditKind::Command)
            }
            None => false,
        }
    }

    /// Deletes `range` (clamped), tracking the cursor like [`replace_range`](Self::replace_range).
    pub fn delete_range(&mut self, range: Range<usize>) -> bool {
        self.replace_range(range, "")
    }

    /// Deletes up to `n` graphemes before the cursor (Backspace) as one undo step.
    pub fn delete_backward(&mut self, n: usize) -> bool {
        let mut start = self.cursor;
        for _ in 0..n {
            if start == 0 {
                break;
            }
            start = self.prev_boundary(start);
        }
        let end = self.cursor;
        self.edit(start..end, "", Some(start), EditKind::Command)
    }

    /// Deletes up to `n` graphemes after the cursor (Delete) as one undo step.
    pub fn delete_forward(&mut self, n: usize) -> bool {
        let len = self.len_chars();
        let mut end = self.cursor;
        for _ in 0..n {
            if end >= len {
                break;
            }
            end = self.next_boundary(end);
        }
        let start = self.cursor;
        self.edit(start..end, "", Some(start), EditKind::Command)
    }

    fn edit(
        &mut self,
        range: Range<usize>,
        text: &str,
        cursor_after: Option<usize>,
        kind: EditKind,
    ) -> bool {
        if self.read_only {
            return false;
        }
        let len = self.len_chars();
        let end = range.end.min(len);
        let start = range.start.min(end);
        if start == end && text.is_empty() {
            return false;
        }

        let before = if self.tx_depth > 0 {
            self.tx_before
        } else {
            self.cursor_state()
        };
        let removed = self.rope.slice(start..end).to_string();
        let inserted_chars = text.chars().count();
        let removed_chars = end - start;
        let edit = Edit {
            start,
            removed,
            inserted: text.to_owned(),
            removed_chars,
            inserted_chars,
        };

        // Where the cursor goes if the caller did not say.
        let tracked = if self.cursor <= start {
            self.cursor
        } else if self.cursor >= end {
            self.cursor - removed_chars + inserted_chars
        } else {
            start + inserted_chars
        };

        // A typed char extends the run only if nothing moved since the run's last edit.
        let in_typing_run = kind == EditKind::Typed
            && self.tx_depth == 0
            && self.typing_open
            && self.anchor.is_none_or(|a| a == self.cursor)
            && self
                .undo_stack
                .last()
                .is_some_and(|g| g.after.cursor == self.cursor);
        self.record(edit, in_typing_run, before);

        self.apply(start, removed_chars, text);
        self.redo_stack.clear();
        self.anchor = None;
        self.preferred_col = None;
        self.cursor = self.snap_up(cursor_after.unwrap_or(tracked));
        self.typing_open = kind == EditKind::Typed && self.tx_depth == 0;
        if self.tx_depth == 0 {
            self.finish_group();
        }
        true
    }

    /// Adds `edit` to the undo history.
    fn record(&mut self, edit: Edit, in_typing_run: bool, before: CursorState) {
        if self.tx_depth > 0 {
            if self.tx_group_open {
                self.undo_stack
                    .last_mut()
                    .expect("open transaction group")
                    .edits
                    .push(edit);
            } else {
                self.push_group(edit, before);
                self.tx_group_open = true;
            }
        } else if in_typing_run {
            let group = self.undo_stack.last_mut().expect("open typing run");
            match group.edits.last_mut() {
                // Extend a pure insertion that ends exactly where this one starts.
                Some(last)
                    if edit.removed.is_empty()
                        && last.start + last.inserted_chars == edit.start =>
                {
                    last.inserted.push_str(&edit.inserted);
                    last.inserted_chars += edit.inserted_chars;
                }
                _ => group.edits.push(edit),
            }
        } else {
            self.push_group(edit, before);
        }
    }

    fn push_group(&mut self, edit: Edit, before: CursorState) {
        self.undo_stack.push(UndoGroup {
            edits: vec![edit],
            before,
            after: before,
        });
    }

    /// Stores the current cursor/selection as the "after" state of the newest undo group.
    fn finish_group(&mut self) {
        let state = self.cursor_state();
        if let Some(group) = self.undo_stack.last_mut() {
            group.after = state;
        }
    }

    /// Mutates the rope, bumps the revision and logs the change. No history or cursor handling.
    fn apply(&mut self, start: usize, remove_chars: usize, text: &str) {
        let end = start + remove_chars;
        let removed = self.rope.slice(start..end);
        let removed_newlines = removed.len_lines() - 1;
        let removed_bytes = removed.len_bytes();
        let inserted_newlines = text.bytes().filter(|&b| b == b'\n').count();
        let start_byte = self.rope.char_to_byte(start);
        let start_line = self.rope.char_to_line(start);
        let start_col = start - self.rope.line_to_char(start_line);

        if remove_chars > 0 {
            self.rope.remove(start..end);
        }
        if !text.is_empty() {
            self.rope.insert(start, text);
        }
        self.revision += 1;
        self.edit_log.push_back(EditLogEntry {
            revision: self.revision,
            start,
            removed_chars: remove_chars,
            inserted_chars: text.chars().count(),
            start_byte,
            removed_bytes,
            inserted_bytes: text.len(),
            start_line,
            start_col,
            removed_newlines,
            inserted_newlines,
            line_delta: inserted_newlines as i64 - removed_newlines as i64,
        });
        if self.edit_log.len() > EDIT_LOG_CAPACITY {
            self.edit_log.pop_front();
        }
    }

    // ----- undo / redo ------------------------------------------------------------------------

    /// Ends the current typing run so the next [`type_char`](Self::type_char) starts a new undo
    /// step.
    pub fn break_undo_group(&mut self) {
        self.typing_open = false;
    }

    /// Runs `f`, recording every edit it makes as a single undo step. The cursor and selection
    /// when `f` starts are the "before" state; those when it returns are the "after" state.
    /// Transactions nest (only the outermost one counts); undo/redo are ignored inside one.
    pub fn transaction<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        if self.tx_depth == 0 {
            self.tx_before = self.cursor_state();
            self.tx_group_open = false;
            self.typing_open = false;
        }
        self.tx_depth += 1;
        let result = f(self);
        self.tx_depth -= 1;
        if self.tx_depth == 0 {
            if self.tx_group_open {
                self.finish_group();
            }
            self.tx_group_open = false;
            self.typing_open = false;
        }
        result
    }

    /// Undoes the most recent undo step, restoring the cursor and selection recorded before it.
    /// Returns false if there is nothing to undo or the buffer is read-only.
    pub fn undo(&mut self) -> bool {
        if self.read_only || self.tx_depth > 0 {
            return false;
        }
        let Some(group) = self.undo_stack.pop() else {
            return false;
        };
        for edit in group.edits.iter().rev() {
            self.apply(edit.start, edit.inserted_chars, &edit.removed);
        }
        self.restore(group.before);
        self.redo_stack.push(group);
        true
    }

    /// Redoes the most recently undone step, restoring the cursor and selection recorded after
    /// it. Returns false if there is nothing to redo or the buffer is read-only.
    pub fn redo(&mut self) -> bool {
        if self.read_only || self.tx_depth > 0 {
            return false;
        }
        let Some(group) = self.redo_stack.pop() else {
            return false;
        };
        for edit in &group.edits {
            self.apply(edit.start, edit.removed_chars, &edit.inserted);
        }
        self.restore(group.after);
        self.undo_stack.push(group);
        true
    }

    fn restore(&mut self, state: CursorState) {
        let len = self.len_chars();
        self.cursor = state.cursor.min(len);
        self.anchor = state.anchor.map(|a| a.min(len));
        self.preferred_col = None;
        self.typing_open = false;
    }

    /// Undoes the most recent undo step like [`undo`](Self::undo), but forgets it instead of
    /// keeping it for redo. For previews that are applied, replaced and withdrawn again (the
    /// completion popup inserts the selected word and removes it when another is selected or the
    /// completion is cancelled): after the withdrawal the history is as if the preview had never
    /// been applied, provided the preview was the newest step and nothing was undone before it
    /// (every edit clears the redo stack, so the redo entry removed here is the preview's own).
    /// Returns false if there is nothing to undo or the buffer is read-only.
    pub fn undo_discard(&mut self) -> bool {
        if !self.undo() {
            return false;
        }
        self.redo_stack.pop();
        true
    }

    /// True if [`undo`](Self::undo) would do something.
    pub fn can_undo(&self) -> bool {
        !self.read_only && !self.undo_stack.is_empty()
    }

    /// True if [`redo`](Self::redo) would do something.
    pub fn can_redo(&self) -> bool {
        !self.read_only && !self.redo_stack.is_empty()
    }

    /// The number of undo steps available.
    pub fn undo_depth(&self) -> usize {
        self.undo_stack.len()
    }

    /// The number of redo steps available.
    pub fn redo_depth(&self) -> usize {
        self.redo_stack.len()
    }
}

/// True if there is always a grapheme boundary between two adjacent chars `a` and `b` because
/// both are ASCII and they are not `\r\n`.
fn plain_ascii_pair(a: char, b: char) -> bool {
    a.is_ascii() && b.is_ascii() && !(a == '\r' && b == '\n')
}

#[cfg(test)]
mod tests;
