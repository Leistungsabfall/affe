//! Cursor and selection movement on a [`TextBuffer`]: ports of `handle_arrow`,
//! `start_or_extend_selection`, `handle_select_rest_of_line`, `select_next_word`,
//! `handle_select_all` and `handle_select_word_under_cursor` of the Python editor.
//!
//! The functions work on the buffer alone (the page movement, which needs the window height, is
//! in [`super::commands`]), so they can be tested without a terminal. None of them edits the
//! text, so none of them touches the undo or redo history.
//!
//! # Selection model
//!
//! Like prompt_toolkit's `selection_state`, a selection exists as soon as an *anchor* is set, even
//! while the anchor equals the cursor (an *empty* selection). Python relies on this: Shift+Up on the
//! first line or Shift+Right at the end of the text starts a selection that selects nothing, and
//! the next keys still treat it as "a selection". [`TextBuffer::selection_anchor`] is the raw
//! anchor; [`TextBuffer::selection_range`] is the non-empty range.
//!
//! # Python quirks that are reproduced
//!
//! - **Arrows with a selection** exit it and then, for Left, set the cursor to `start + 1` and
//!   move left (and for Right: `end - 1`, then right). The net effect is that the cursor lands on
//!   the start (Left) or end (Right) of the selection; only an *empty* selection at the very end
//!   (Left) or very start (Right) of the text behaves like a plain arrow press. Up and Down exit
//!   the selection and move from the *cursor*, not from the selection's edge.
//! - **Ctrl+Left/Right** never start or clear a selection: with one active it is extended or
//!   shrunk (an empty selection is kept when the cursor comes back to the anchor).
//! - **Ctrl+W** reselects when a selection exists and the cursor is inside (not at the start of)
//!   a word, because Python tests `start >= 0 and selected_text`.
//!
//! Where Python is silent the Rust editor adds Ctrl+Shift+Left/Right, see [`shift_word_jump`].

use igel::TextBuffer;
use igel::text::graphemes;

use super::save::is_whitespace;

/// A movement direction (Python's `Direction`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

/// Python's `\w` for `str` patterns: letters, digits (any script) and `_`.
pub fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Whether the grapheme starting at `idx` begins with a word character (`re.match(r'\w+', g)`).
fn word_at(buf: &TextBuffer, idx: usize) -> bool {
    buf.char_at(idx).is_some_and(is_word_char)
}

/// `move_cursor`: one grapheme left or right, or one logical line up or down (keeping the
/// preferred column). Leaves the selection alone.
pub fn move_cursor(buf: &mut TextBuffer, direction: Direction) {
    match direction {
        Direction::Left => {
            buf.move_left();
        }
        Direction::Right => {
            buf.move_right();
        }
        Direction::Up => {
            buf.move_up(1);
        }
        Direction::Down => {
            buf.move_down(1);
        }
    }
}

/// A plain arrow key (`handle_arrow` without the completion menu).
///
/// With a selection (even an empty one) the key first exits it; Left then lands on the start of
/// the selection and Right on its end (see the module docs for the exact Python rule).
pub fn arrow(buf: &mut TextBuffer, direction: Direction) {
    if let Some(anchor) = buf.selection_anchor() {
        let cursor = buf.cursor();
        let (start, end) = (anchor.min(cursor), anchor.max(cursor));
        buf.clear_selection();
        match direction {
            Direction::Left => {
                buf.set_cursor(buf.next_boundary(start));
            }
            Direction::Right => {
                buf.set_cursor(buf.prev_boundary(end));
            }
            Direction::Up | Direction::Down => {}
        }
    }
    move_cursor(buf, direction);
}

/// Shift+arrow (`start_or_extend_selection`): starts a selection at the cursor (only if the text
/// is not empty) or extends the existing one; the selection is dropped when the cursor returns to
/// the anchor.
pub fn shift_arrow(buf: &mut TextBuffer, direction: Direction) {
    if buf.selection_anchor().is_some() {
        move_cursor(buf, direction);
        drop_selection_at_anchor(buf);
    } else {
        if !buf.is_empty() {
            buf.start_selection();
        }
        move_cursor(buf, direction);
    }
}

fn drop_selection_at_anchor(buf: &mut TextBuffer) {
    if buf.selection_anchor() == Some(buf.cursor()) {
        buf.clear_selection();
    }
}

/// Home: exits the selection and goes to the start of the logical line.
pub fn home(buf: &mut TextBuffer) {
    buf.clear_selection();
    buf.move_line_start();
}

/// End: exits the selection and goes to the end of the logical line.
pub fn end(buf: &mut TextBuffer) {
    buf.clear_selection();
    buf.move_line_end();
}

/// Ctrl+Home / Ctrl+PgUp: exits the selection and goes to the start of the document.
pub fn document_start(buf: &mut TextBuffer) {
    buf.clear_selection();
    buf.move_doc_start();
}

/// Ctrl+End / Ctrl+PgDn: exits the selection and goes to the end of the document.
pub fn document_end(buf: &mut TextBuffer) {
    buf.clear_selection();
    buf.move_doc_end();
}

/// Shift+Home (`handle_select_rest_of_line(Left)`).
///
/// Without a selection: selects from the cursor to the start of the line (nothing happens at
/// column 0). With a selection: re-anchors it at its maximum position and extends it to column 0
/// of its first line.
pub fn select_to_line_start(buf: &mut TextBuffer) {
    if let Some(anchor) = buf.selection_anchor() {
        let cursor = buf.cursor();
        let first_line = buf.char_to_line_col(anchor.min(cursor)).0;
        buf.set_cursor(anchor.max(cursor));
        buf.start_selection();
        buf.set_cursor(buf.line_start(first_line));
    } else {
        let (line, _) = buf.cursor_line_col();
        if buf.cursor() != buf.line_start(line) {
            buf.start_selection();
            buf.move_line_start();
        }
    }
}

/// Shift+End (`handle_select_rest_of_line(Right)`), the mirror image of [`select_to_line_start`]:
/// re-anchors at the minimum position and extends to the end of the last selected line.
pub fn select_to_line_end(buf: &mut TextBuffer) {
    if let Some(anchor) = buf.selection_anchor() {
        let cursor = buf.cursor();
        let last_line = buf.char_to_line_col(anchor.max(cursor)).0;
        buf.set_cursor(anchor.min(cursor));
        buf.start_selection();
        buf.set_cursor(buf.line_end(last_line));
    } else {
        let (line, _) = buf.cursor_line_col();
        if buf.cursor() != buf.line_end(line) {
            buf.start_selection();
            buf.move_line_end();
        }
    }
}

/// Ctrl+Left / Ctrl+Right (`select_next_word`): moves to the next boundary between a run of word
/// characters and a run of anything else (whitespace, punctuation, symbols and line breaks all
/// count as "not a word"). The class of the run is that of the grapheme the move starts on (the
/// one before the cursor when going left, the one under it when going right); the cursor stops
/// where the class changes, or at the start/end of the document. A selection is left as it is, so
/// an active one follows the cursor.
pub fn word_jump(buf: &mut TextBuffer, forward: bool) {
    let len = buf.len_chars();
    let mut pos = buf.cursor();
    if forward {
        if pos == len {
            return;
        }
        let initial = word_at(buf, pos);
        loop {
            let next = buf.next_boundary(pos);
            if next >= len {
                pos = len;
                break;
            }
            pos = next;
            if word_at(buf, pos) != initial {
                break;
            }
        }
    } else {
        if pos == 0 {
            return;
        }
        let initial = word_at(buf, buf.prev_boundary(pos));
        loop {
            let prev = buf.prev_boundary(pos);
            if prev == 0 {
                pos = 0;
                break;
            }
            pos = prev;
            if word_at(buf, buf.prev_boundary(pos)) != initial {
                break;
            }
        }
    }
    buf.set_cursor(pos);
}

/// Ctrl+Shift+Left / Ctrl+Shift+Right: [`word_jump`] that starts a selection (non-empty text) or
/// extends the active one, and drops it when the cursor is back at the anchor, like
/// [`shift_arrow`].
///
/// Python does not bind these keys (prompt_toolkit maps them to `Keys.Ignore`); requirement 21.2
/// asks for the extension, so the Rust editor adds it.
pub fn shift_word_jump(buf: &mut TextBuffer, forward: bool) {
    if buf.selection_anchor().is_none() && !buf.is_empty() {
        buf.start_selection();
    }
    word_jump(buf, forward);
    drop_selection_at_anchor(buf);
}

/// Ctrl+A: selects the whole text, cursor at the end. Nothing happens in an empty buffer.
pub fn select_all(buf: &mut TextBuffer) {
    if !buf.is_empty() {
        buf.select_all();
    }
}

/// The length in chars of the match of prompt_toolkit's `_FIND_CURRENT_WORD_RE`
/// (`^([a-zA-Z0-9_]+|[^a-zA-Z0-9_\s]+)`) at the start of `text`, if any. Only ASCII letters,
/// digits and `_` are "word" characters here (unlike `\w`), so `é` and emoji form their own runs.
fn current_word_len(text: &str) -> Option<usize> {
    let is_alphabet = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let first = text.chars().next()?;
    let in_run: fn(char) -> bool = if is_alphabet(first) {
        |c| c.is_ascii_alphanumeric() || c == '_'
    } else if !is_whitespace(first) {
        |c| !(c.is_ascii_alphanumeric() || c == '_') && !is_whitespace(c)
    } else {
        return None;
    };
    Some(text.chars().take_while(|&c| in_run(c)).count())
}

/// `str` in prompt_toolkit's `string.ascii_letters + '0123456789_'`, for one grapheme.
fn in_alphabet(g: &str) -> bool {
    let mut chars = g.chars();
    matches!((chars.next(), chars.next()), (Some(c), None) if c.is_ascii_alphanumeric() || c == '_')
}

/// The number of graphemes in the first `chars` chars of `text` (a grapheme cut in the middle
/// counts, like `len(GraphemeString(text[:n]))`).
fn graphemes_in_prefix(text: &str, chars: usize) -> usize {
    let end = text
        .char_indices()
        .nth(chars)
        .map_or(text.len(), |(byte, _)| byte);
    graphemes(&text[..end]).count()
}

/// The bounds of the word under the cursor as `(graphemes before, graphemes after)`: a port of
/// `Document.find_boundaries_of_current_word` (current line only). `(0, 0)` if there is none.
pub(super) fn word_bounds(buf: &TextBuffer) -> (usize, usize) {
    let cursor = buf.cursor();
    let (line, _) = buf.cursor_line_col();
    let before = buf.slice(buf.line_start(line)..cursor);
    let after = buf.slice(cursor..buf.line_end(line));
    let before_graphemes: Vec<&str> = graphemes(&before).collect();
    let reversed: String = before_graphemes.iter().rev().copied().collect();

    let mut match_before = current_word_len(&reversed);
    let match_after = current_word_len(&after);
    // A word and a symbol run that touch at the cursor are two different things: keep the part
    // after the cursor only.
    if match_before.is_some()
        && match_after.is_some()
        && let (Some(c1), Some(c2)) = (before_graphemes.last(), graphemes(&after).next())
        && in_alphabet(c1) != in_alphabet(c2)
    {
        match_before = None;
    }
    (
        match_before.map_or(0, |n| graphemes_in_prefix(&reversed, n)),
        match_after.map_or(0, |n| graphemes_in_prefix(&after, n)),
    )
}

/// Ctrl+W (`handle_select_word_under_cursor`): selects the word under the cursor, with the
/// cursor at its end. A word is a run of ASCII letters/digits/`_` or a run of other non-space
/// characters (see [`current_word_len`]), on the current line.
///
/// Nothing happens without a word. With a non-empty selection nothing happens either, but only
/// when the cursor is at the start of its word (Python's `start >= 0` test); inside a word the
/// word is selected anew, replacing the selection.
pub fn select_word_under_cursor(buf: &mut TextBuffer) {
    let (before, after) = word_bounds(buf);
    if before == 0 && after == 0 {
        return;
    }
    if before == 0 && buf.selection_range().is_some() {
        return;
    }
    select_word_bounds(buf, before, after);
}

/// Selects the word under the cursor, cursor at its end, whatever the selection state: what a
/// double click does (Python moves the cursor by the bounds and starts a new selection).
/// Nothing happens without a word.
pub(super) fn select_word(buf: &mut TextBuffer) {
    let (before, after) = word_bounds(buf);
    if before != 0 || after != 0 {
        select_word_bounds(buf, before, after);
    }
}

fn select_word_bounds(buf: &mut TextBuffer, before: usize, after: usize) {
    let mut start = buf.cursor();
    for _ in 0..before {
        start = buf.prev_boundary(start);
    }
    let mut end = buf.cursor();
    for _ in 0..after {
        end = buf.next_boundary(end);
    }
    buf.select(start, end);
}

#[cfg(test)]
mod tests;
