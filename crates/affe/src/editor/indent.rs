//! The line-structure commands: Enter, Ctrl+N, Tab, Shift+Tab, Backspace and Delete. Ports of
//! `handle_enter`, `handle_jump_to_new_line`, `handle_tab`, `handle_backtab`, `handle_backspace`,
//! `handle_delete`, `indent_selection` and `unindent_selection`.
//!
//! All functions work on the [`TextBuffer`] alone, so they are unit-tested without a terminal.
//! Each command is **one undo step** (Python saves an undo snapshot before each of these keys);
//! commands that make several edits wrap them in [`TextBuffer::transaction`], which also records
//! the final cursor and selection for redo.
//!
//! The toolbar and completion branches of Python's Enter/Tab/Shift+Tab/Backspace are not here:
//! the toolbars are separate widgets that get their keys first ([`crate::find::toolbar`]), and the
//! completion engine (Task 18) is routed before these functions are called, see
//! [`super::commands`].
//!
//! # Python behaviour that is reproduced
//!
//! - A *selection* is "an anchor exists", even an empty one (see [`super::navigation`]): Enter,
//!   Tab, Shift+Tab, Backspace and Delete with an empty selection take their selection branch.
//!   For Backspace/Delete that merely drops the selection without deleting anything; Tab indents
//!   (and selects) the whole line.
//! - Enter counts *spaces* (U+0020) for its smart rules and copies *all* leading white space
//!   (tabs included) in the plain case.
//! - Unindenting removes chars blindly (not only spaces) from every selected line.

use igel::TextBuffer;

use super::pairs::in_between_matching;
use super::text_helper::{
    indentation, is_blank, leading_spaces_until_cursor, leading_whitespace, selected_lines, spaces,
    spaces_after_cursor, spaces_before_cursor,
};

/// The indentation width of Tab, Shift+Tab and the smart Enter.
pub const INDENT: usize = 4;

/// `buffer.newline()`: a line break followed by the leading white space of the cursor's line.
fn newline(buf: &mut TextBuffer) {
    let (line, _) = buf.cursor_line_col();
    let indent = leading_whitespace(buf, line);
    buf.insert(&format!("\n{indent}"));
}

/// Deletes the selection (an empty one deletes nothing) and leaves the selection mode.
fn cut_selection(buf: &mut TextBuffer) {
    buf.delete_selection();
    buf.clear_selection();
}

/// Enter (`handle_enter`, without the toolbar and completion branches):
///
/// 1. With a selection: delete it, then a plain newline (no smart rules).
/// 2. Otherwise, if nothing but spaces follows the cursor directly or the cursor is between a
///    matching pair, insert `\n` plus the number of *leading spaces up to the cursor* (when
///    spaces follow) and, between a pair, an indented middle line and a closing line, leaving
///    the cursor at the end of the middle line.
/// 3. Otherwise a plain newline that keeps the current line's indentation.
pub fn enter(buf: &mut TextBuffer) {
    buf.transaction(|buf| {
        if buf.selection_anchor().is_some() {
            cut_selection(buf);
            newline(buf);
            return;
        }
        let spaces_after = spaces_after_cursor(buf);
        let between = in_between_matching(buf);
        if spaces_after == 0 && !between {
            newline(buf);
            return;
        }
        let leading = leading_spaces_until_cursor(buf);
        let mut text = String::from("\n");
        let mut back = 0;
        if spaces_after > 0 {
            text.push_str(&spaces(leading));
        }
        if between {
            text.push_str(&spaces(leading + INDENT));
            text.push('\n');
            text.push_str(&spaces(leading));
            back = leading + 1;
        }
        buf.insert(&text);
        let cursor = buf.cursor();
        buf.set_cursor(cursor - back);
    });
}

/// Ctrl+N (`handle_jump_to_new_line`): to the end of the line, then a line break followed by as
/// many spaces as the line starts with.
///
/// Python moves the cursor without leaving the selection and then cuts it, which deletes the text
/// between the anchor and the end of the line. The README describes the key as "jump to
/// beginning of next line", so the Rust editor leaves the selection first instead.
pub fn jump_to_new_line(buf: &mut TextBuffer) {
    buf.transaction(|buf| {
        buf.clear_selection();
        buf.move_line_end();
        let leading = leading_spaces_until_cursor(buf);
        buf.insert(&format!("\n{}", spaces(leading)));
    });
}

/// Tab without completion (`handle_tab`): indents the lines of a selection, else inserts four
/// spaces (never a tab character).
pub fn tab(buf: &mut TextBuffer) {
    if buf.selection_anchor().is_some() {
        indent_selection(buf);
    } else {
        buf.insert(&spaces(INDENT));
    }
}

/// Shift+Tab without completion (`handle_backtab`): unindents the lines of a selection;
/// otherwise removes `n % 4` (or 4) of the `n` spaces before the cursor, or, with none before
/// it, up to four of the spaces after the cursor (4 if there are at least 4, else all).
///
/// With neither (a cursor behind the text of an indented line, `    a|`), the `n` leading
/// spaces of the line up to the cursor decide: `n % 4` (or 4) of them are removed from the
/// start of the line and the cursor stays on the same character (Requirement 10.5).
pub fn backtab(buf: &mut TextBuffer) {
    if buf.selection_anchor().is_some() {
        unindent_selection(buf);
        return;
    }
    let before = spaces_before_cursor(buf);
    let after = spaces_after_cursor(buf);
    let cursor = buf.cursor();
    if before > 0 {
        let n = match before % INDENT {
            0 => INDENT,
            rest => rest,
        };
        buf.delete_range(cursor - n..cursor);
    } else if after > 0 {
        let n = if after >= INDENT {
            INDENT
        } else {
            after % INDENT
        };
        buf.delete_range(cursor..cursor + n);
    } else {
        let leading = leading_spaces_until_cursor(buf);
        if leading > 0 {
            let n = match leading % INDENT {
                0 => INDENT,
                rest => rest,
            };
            let (line, _) = buf.cursor_line_col();
            let start = buf.line_start(line);
            buf.delete_range(start..start + n);
        }
    }
}

/// Backspace (`handle_backspace`, without the toolbar branch): deletes the selection; between
/// a matching pair deletes both characters; on a white-space-only line behind `n` spaces deletes
/// `n % 4` (or 4) of them; otherwise deletes one grapheme.
pub fn backspace(buf: &mut TextBuffer) {
    if buf.selection_anchor().is_some() {
        cut_selection(buf);
        return;
    }
    let cursor = buf.cursor();
    if in_between_matching(buf) {
        buf.delete_range(cursor - 1..cursor + 1);
        return;
    }
    let (line, _) = buf.cursor_line_col();
    let before = spaces_before_cursor(buf);
    if before > 0 && is_blank(buf, line) {
        let n = match before % INDENT {
            0 => INDENT,
            rest => rest,
        };
        buf.delete_range(cursor - n..cursor);
    } else {
        buf.delete_backward(1);
    }
}

/// Delete (`handle_delete`, without the "menu focused" branch): deletes the selection, else the
/// grapheme after the cursor.
pub fn delete(buf: &mut TextBuffer) {
    if buf.selection_anchor().is_some() {
        cut_selection(buf);
    } else {
        buf.delete_forward(1);
    }
}

/// Selects `first_line..=last_line` from column 0 to the end of the last line, in the direction
/// of the original selection (`forward`: the cursor ends up at the end).
fn select_lines(buf: &mut TextBuffer, first_line: usize, last_line: usize, forward: bool) {
    let start = buf.line_start(first_line);
    let end = buf.line_end(last_line);
    if start == end {
        buf.set_cursor(start);
        buf.clear_selection();
    } else if forward {
        buf.select(start, end);
    } else {
        buf.select(end, start);
    }
}

/// Indents every line touched by the selection by four spaces (empty lines too) and selects
/// them again from column 0 of the first to the end of the last, keeping the direction
/// (`indent_selection`). One undo step. Does nothing without a selection.
pub fn indent_selection(buf: &mut TextBuffer) {
    let Some((first, last)) = selected_lines(buf) else {
        return;
    };
    let forward = buf.selection_anchor().is_some_and(|a| a < buf.cursor());
    buf.transaction(|buf| {
        for line in (first..=last).rev() {
            let start = buf.line_start(line);
            buf.replace_range(start..start, &spaces(INDENT));
        }
        select_lines(buf, first, last, forward);
    });
}

/// Removes `min(4, smallest indentation of the non-empty touched lines)` chars from the start of
/// every touched line and selects the lines again like [`indent_selection`]
/// (`unindent_selection`). One undo step. Does nothing without a selection.
///
/// Python raises `ValueError` (`min()` of nothing) when every touched line is empty; the Rust
/// editor leaves the text and the selection alone then.
pub fn unindent_selection(buf: &mut TextBuffer) {
    let Some((first, last)) = selected_lines(buf) else {
        return;
    };
    let forward = buf.selection_anchor().is_some_and(|a| a < buf.cursor());
    let smallest = (first..=last)
        .filter(|&line| buf.line_len(line) > 0)
        .map(|line| indentation(buf, line))
        .min();
    let Some(smallest) = smallest else {
        return;
    };
    let remove = smallest.min(INDENT);
    buf.transaction(|buf| {
        if remove > 0 {
            for line in (first..=last).rev() {
                let start = buf.line_start(line);
                let n = remove.min(buf.line_len(line));
                buf.delete_range(start..start + n);
            }
        }
        select_lines(buf, first, last, forward);
    });
}

#[cfg(test)]
mod tests;
