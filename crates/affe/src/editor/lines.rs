//! Ctrl+Up / Ctrl+Down: moves the cursor's line, or all lines touched by the selection, one line
//! up or down (`move_lines` and `handle_control_arrow` of the Python editor).
//!
//! The cursor keeps its column; a selection is kept and shifted with the lines, anchor and cursor
//! each keeping their column. Nothing happens
//! at the first line (up) or the last line (down). The move is a single edit of the buffer, so it
//! is one undo step, and undo restores the cursor and selection from before the move.

use igel::TextBuffer;

use super::text_helper::selected_lines;

/// Moves the lines up (`up`) or down. A selection (even an empty one) is re-created around the
/// moved lines.
pub fn move_lines(buf: &mut TextBuffer, up: bool) {
    if buf.is_read_only() {
        return;
    }
    let (cursor_line, cursor_col) = buf.cursor_line_col();
    let anchor = buf.selection_anchor().map(|a| buf.char_to_line_col(a));
    let (first, last) = selected_lines(buf).unwrap_or((cursor_line, cursor_line));

    if if up {
        first == 0
    } else {
        last + 1 == buf.line_count()
    } {
        return;
    }

    // The block `first..=last` swaps places with the line next to it.
    let block = buf.slice(buf.line_start(first)..buf.line_end(last));
    let (range, text) = if up {
        let above = buf.line(first - 1).unwrap_or_default();
        (
            buf.line_start(first - 1)..buf.line_end(last),
            format!("{block}\n{above}"),
        )
    } else {
        let below = buf.line(last + 1).unwrap_or_default();
        (
            buf.line_start(first)..buf.line_end(last + 1),
            format!("{below}\n{block}"),
        )
    };

    buf.transaction(|buf| {
        if buf.slice(range.clone()) != text {
            buf.replace_range(range, &text);
        }
        let shift = |line: usize| if up { line - 1 } else { line + 1 };
        let cursor = buf.line_col_to_char(shift(cursor_line), cursor_col);
        match anchor {
            Some((line, col)) => {
                let anchor = buf.line_col_to_char(shift(line), col);
                buf.select(anchor, cursor);
            }
            None => {
                buf.set_cursor(cursor);
            }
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

    fn extend(buf: &mut TextBuffer, direction: Direction, times: usize) {
        for _ in 0..times {
            shift_arrow(buf, direction);
        }
    }

    #[test]
    fn single_line_cases_of_the_python_tests() {
        // (text, cursor, up?, expected text, expected cursor): `test_move_lines`
        let cases: &[(&str, usize, bool, &str, usize)] = &[
            ("", 0, true, "", 0),
            ("", 0, false, "", 0),
            ("a", 1, true, "a", 1),
            ("a", 0, false, "a", 0),
            ("a\nb", 0, false, "b\na", 2),
            ("a\nb", 1, false, "b\na", 3),
            ("a\nb", 2, true, "b\na", 0),
            ("a\nb", 3, true, "b\na", 1),
            ("a\nb", 2, false, "a\nb", 2),
            ("a\nb", 1, true, "a\nb", 1),
            ("aa\nb", 1, false, "b\naa", 3),
            ("a\nbb", 3, true, "bb\na", 1),
        ];
        for &(text, cursor, up, expected, expected_cursor) in cases {
            let mut buf = at(text, cursor);
            move_lines(&mut buf, up);
            assert_eq!(
                (buf.text(), buf.cursor()),
                (expected.to_string(), expected_cursor),
                "{text:?} at {cursor}, up: {up}"
            );
            assert_eq!(buf.selection_anchor(), None);
        }
    }

    #[test]
    fn a_selection_moves_up_with_its_lines_until_the_first_line() {
        let mut buf = at("a\nb\nc\nd\ne", 4);
        extend(&mut buf, Direction::Right, 3);
        move_lines(&mut buf, true);
        assert_eq!((buf.text().as_str(), buf.cursor()), ("a\nc\nd\nb\ne", 5));
        assert!(buf.selection_anchor().is_some());
        move_lines(&mut buf, true);
        assert_eq!((buf.text().as_str(), buf.cursor()), ("c\nd\na\nb\ne", 3));
        assert!(buf.selection_anchor().is_some());
        move_lines(&mut buf, true);
        assert_eq!((buf.text().as_str(), buf.cursor()), ("c\nd\na\nb\ne", 3));
        assert!(buf.selection_anchor().is_some());
    }

    #[test]
    fn a_backwards_selection_moves_down_until_the_last_line() {
        let mut buf = at("a\nb\ncc\nd\ne", 5);
        extend(&mut buf, Direction::Left, 3);
        move_lines(&mut buf, false);
        assert_eq!((buf.text().as_str(), buf.cursor()), ("a\nd\nb\ncc\ne", 4));
        assert!(buf.selection_anchor().is_some());
        move_lines(&mut buf, false);
        assert_eq!((buf.text().as_str(), buf.cursor()), ("a\nd\ne\nb\ncc", 6));
        move_lines(&mut buf, false);
        assert_eq!((buf.text().as_str(), buf.cursor()), ("a\nd\ne\nb\ncc", 6));
        assert!(buf.selection_anchor().is_some());
    }

    #[test]
    fn empty_lines_and_trailing_newlines_move_like_any_other_line() {
        let mut buf = at("a\n\nb\nc", 3);
        extend(&mut buf, Direction::Right, 3);
        move_lines(&mut buf, true);
        assert_eq!((buf.text().as_str(), buf.cursor()), ("a\nb\nc\n", 5));
        assert!(buf.selection_anchor().is_some());

        let mut buf = at("a\nb\n", 0);
        extend(&mut buf, Direction::Right, 3);
        move_lines(&mut buf, false);
        assert_eq!((buf.text().as_str(), buf.cursor()), ("\na\nb", 4));
        assert!(buf.selection_anchor().is_some());
    }

    #[test]
    fn a_long_selection_moves_up_and_down_again() {
        let mut buf = at("\na\nbb\nccc", 1);
        extend(&mut buf, Direction::Right, 8);
        move_lines(&mut buf, true);
        assert_eq!(
            (buf.text().as_str(), buf.cursor()),
            ("a\nbb\nccc\n", 1 + 1 + 2 + 1 + 3)
        );
        assert_eq!(buf.selection_range(), Some(0..8));
        move_lines(&mut buf, false);
        assert_eq!(
            (buf.text().as_str(), buf.cursor()),
            ("\na\nbb\nccc", 1 + 1 + 1 + 2 + 1 + 3)
        );
        assert!(buf.selection_anchor().is_some());
    }

    #[test]
    fn the_cursor_keeps_its_column_on_the_moved_line() {
        let mut buf = at("abcdef\nxy", 6);
        move_lines(&mut buf, false);
        assert_eq!(buf.text(), "xy\nabcdef");
        assert_eq!(buf.cursor_line_col(), (1, 6));
        move_lines(&mut buf, true);
        assert_eq!(buf.text(), "abcdef\nxy");
        assert_eq!(buf.cursor_line_col(), (0, 6));
    }

    #[test]
    fn a_move_is_one_undo_step_and_undo_restores_the_selection() {
        let mut buf = at("a\nb\nc\nd", 2);
        buf.select(2, 5);
        move_lines(&mut buf, false);
        assert_eq!(buf.text(), "a\nd\nb\nc");
        assert_eq!(buf.undo_depth(), 1);
        buf.undo();
        assert_eq!(buf.text(), "a\nb\nc\nd");
        assert_eq!(buf.selection_range(), Some(2..5));
        buf.redo();
        assert_eq!(buf.text(), "a\nd\nb\nc");
        assert_eq!(buf.selection_range(), Some(4..7));
    }

    #[test]
    fn swapping_equal_lines_leaves_no_undo_step() {
        let mut buf = at("x\nx", 0);
        move_lines(&mut buf, false);
        assert_eq!((buf.text().as_str(), buf.cursor()), ("x\nx", 2));
        assert_eq!(buf.undo_depth(), 0);
    }

    #[test]
    fn read_only_buffers_do_not_move() {
        let mut buf = TextBuffer::with_read_only("a\nb", true);
        move_lines(&mut buf, false);
        assert_eq!(buf.text(), "a\nb");
    }
}
