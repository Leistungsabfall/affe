//! Ctrl+T: toggles the case of the selection or of the word under the cursor
//! (`handle_toggle_case` of the Python editor).
//!
//! The text becomes lower case when it is entirely upper case and upper case otherwise. The
//! resulting range is selected again with the direction the selection had (a word under the
//! cursor is selected forwards, cursor at its end). The replacement is **one undo step**; undo
//! restores the previous selection, or the cursor without selection when a word was picked.
//!
//! Python reselects with the *old* offsets, which is wrong when the new text has another length
//! (`ß` ↔ `SS`); here the new range is selected.

use igel::TextBuffer;

use super::navigation::word_bounds;

/// Toggles the case of the non-empty selection, or of the word under the cursor if there is no
/// non-empty selection. Does nothing when there is neither.
pub fn toggle_case(buf: &mut TextBuffer) {
    let (range, forward) = match buf.selection_range() {
        Some(range) => (
            range,
            buf.selection_anchor().is_some_and(|a| a < buf.cursor()),
        ),
        None => {
            let (before, after) = word_bounds(buf);
            if before == 0 && after == 0 {
                return;
            }
            let mut start = buf.cursor();
            for _ in 0..before {
                start = buf.prev_boundary(start);
            }
            let mut end = buf.cursor();
            for _ in 0..after {
                end = buf.next_boundary(end);
            }
            (start..end, true)
        }
    };
    let text = buf.slice(range.clone());
    let toggled = if text == text.to_uppercase() {
        text.to_lowercase()
    } else {
        text.to_uppercase()
    };
    let end = range.start + toggled.chars().count();
    buf.transaction(|buf| {
        if toggled != text {
            buf.replace_range(range.clone(), &toggled);
        }
        if forward {
            buf.select(range.start, end);
        } else {
            buf.select(end, range.start);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::super::navigation::{Direction, shift_arrow};
    use super::*;

    fn at(text: &str, cursor: usize) -> TextBuffer {
        let mut buf = TextBuffer::new(text);
        buf.set_cursor(cursor);
        buf
    }

    fn state(buf: &TextBuffer) -> (String, usize, bool) {
        (buf.text(), buf.cursor(), buf.selection_range().is_some())
    }

    #[test]
    fn cases_of_the_python_tests() {
        // (text, cursor, shift+right presses, expected text, expected cursor): `test_handle_toggle_case`
        let cases: &[(&str, usize, usize, &str, usize)] = &[
            ("a", 0, 0, "A", 1),
            ("a", 1, 0, "A", 1),
            ("ab", 0, 1, "Ab", 1),
            ("AB", 0, 1, "aB", 1),
            ("ab", 0, 2, "AB", 2),
            ("AB", 0, 2, "ab", 2),
            ("aB", 0, 2, "AB", 2),
            ("Ab", 0, 2, "AB", 2),
            ("Import foo", 0, 0, "IMPORT foo", 6),
            ("Import foo", 8, 0, "Import FOO", 10),
        ];
        for &(text, cursor, presses, expected, expected_cursor) in cases {
            let mut buf = at(text, cursor);
            for _ in 0..presses {
                shift_arrow(&mut buf, Direction::Right);
            }
            toggle_case(&mut buf);
            assert_eq!(
                state(&buf),
                (expected.to_string(), expected_cursor, true),
                "{text:?} at {cursor} with {presses} selected"
            );
        }
    }

    #[test]
    fn nothing_happens_without_a_word_or_selection() {
        let mut buf = at("", 0);
        toggle_case(&mut buf);
        assert_eq!(state(&buf), (String::new(), 0, false));
        assert_eq!(buf.selection_anchor(), None);
        let mut buf = at("a  b", 2);
        toggle_case(&mut buf);
        assert_eq!(buf.text(), "a  b");
        assert_eq!(buf.selection_anchor(), None);
    }

    #[test]
    fn toggling_twice_goes_upper_then_lower() {
        let mut buf = at("Import foo", 0);
        toggle_case(&mut buf);
        assert_eq!(buf.text(), "IMPORT foo");
        toggle_case(&mut buf);
        assert_eq!(state(&buf), ("import foo".to_string(), 6, true));
    }

    #[test]
    fn the_selection_direction_is_kept() {
        let mut buf = at("ab cd", 2);
        shift_arrow(&mut buf, Direction::Left);
        shift_arrow(&mut buf, Direction::Left);
        toggle_case(&mut buf);
        assert_eq!(buf.text(), "AB cd");
        assert_eq!((buf.selection_anchor(), buf.cursor()), (Some(2), 0));
    }

    #[test]
    fn the_result_is_selected_when_the_length_changes() {
        let mut buf = at("straße", 0);
        buf.select(0, 6);
        toggle_case(&mut buf);
        assert_eq!(buf.text(), "STRASSE");
        assert_eq!(buf.selection_range(), Some(0..7));
    }

    #[test]
    fn a_digit_only_word_is_selected_but_not_edited() {
        let mut buf = at("x 123", 3);
        toggle_case(&mut buf);
        assert_eq!(buf.text(), "x 123");
        assert_eq!(buf.selection_range(), Some(2..5));
        assert_eq!(buf.undo_depth(), 0);
    }

    #[test]
    fn toggling_is_one_undo_step_with_the_selection_restored() {
        let mut buf = at("foo bar", 0);
        buf.select(4, 7);
        toggle_case(&mut buf);
        assert_eq!(buf.text(), "foo BAR");
        assert_eq!(buf.undo_depth(), 1);
        buf.undo();
        assert_eq!(buf.text(), "foo bar");
        assert_eq!(buf.selection_range(), Some(4..7));
        buf.redo();
        assert_eq!(buf.selection_range(), Some(4..7));
    }

    #[test]
    fn read_only_buffers_are_not_edited() {
        let mut buf = TextBuffer::with_read_only("abc", true);
        buf.select(0, 3);
        toggle_case(&mut buf);
        assert_eq!(buf.text(), "abc");
    }
}
