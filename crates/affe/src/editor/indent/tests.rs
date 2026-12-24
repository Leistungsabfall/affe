//! Buffer-level tests of the line-structure commands, ported from `149165e:test/test_handlers.py`
//! (`test_handle_enter`, `…_jump_to_new_line`, `…_tab`, `…_backtab`, `…_backspace`,
//! `…_delete`) and `149165e:test/test_text_helper.py` (`test_indent_selection`,
//! `test_unindent_selection`).

use igel::TextBuffer;

use super::super::navigation::{Direction, shift_arrow};
use super::*;

/// A buffer with the cursor at char index `cursor`.
fn at(text: &str, cursor: usize) -> TextBuffer {
    let mut buf = TextBuffer::new(text);
    buf.set_cursor(cursor);
    buf
}

/// `start_or_extend_selection` once per direction.
fn extend(buf: &mut TextBuffer, directions: &[Direction]) {
    for &d in directions {
        shift_arrow(buf, d);
    }
}

/// The text and the cursor.
fn state(buf: &TextBuffer) -> (String, usize) {
    (buf.text(), buf.cursor())
}

use Direction::{Down, Left, Right, Up};

// ---- Enter -----------------------------------------------------------------------------------

#[test]
fn enter_cases_of_the_python_tests() {
    // (text, cursor, expected text, expected cursor): `test_handle_enter`
    let cases: &[(&str, usize, &str, usize)] = &[
        ("", 0, "\n", 1),
        ("12", 0, "\n12", 1),
        ("12", 1, "1\n2", 2),
        ("12", 2, "12\n", 3),
        ("  ", 2, "  \n  ", 5),
        ("    ", 4, "    \n    ", 9),
        ("  \n  ", 2, "  \n  \n  ", 5),
        (" \n  ", 1, " \n \n  ", 3),
        ("  \n ", 2, "  \n  \n ", 5),
        ("  ", 0, "\n  ", 1),
        ("    ", 2, "  \n    ", 5),
        ("{}", 0, "\n{}", 1),
        ("{}", 1, "{\n    \n}", 6),
        ("{}", 2, "{}\n", 3),
        ("    {}", 5, "    {\n        \n    }", 14),
        ("}", 0, "\n}", 1),
        ("    }", 4, "    \n    }", 9),
    ];
    for &(text, cursor, expected, expected_cursor) in cases {
        let mut buf = at(text, cursor);
        enter(&mut buf);
        assert_eq!(
            state(&buf),
            (expected.to_string(), expected_cursor),
            "Enter in {text:?} at {cursor}"
        );
        assert_eq!(buf.selection_anchor(), None);
    }
}

#[test]
fn enter_between_each_kind_of_pair_splits_it() {
    for pair in ["()", "[]", "{}", "\"\"", "''"] {
        let mut buf = at(&format!("  {pair}"), 3);
        enter(&mut buf);
        let (open, close) = pair.split_at(1);
        assert_eq!(buf.text(), format!("  {open}\n      \n  {close}"), "{pair}");
        assert_eq!(buf.cursor_line_col(), (1, 6), "{pair}");
    }
}

#[test]
fn enter_without_smart_rules_copies_tabs_too() {
    let mut buf = at("\tfoo", 4);
    enter(&mut buf);
    assert_eq!(buf.text(), "\tfoo\n\t");
}

#[test]
fn enter_with_trailing_spaces_uses_the_leading_spaces_up_to_the_cursor() {
    // The cursor is behind the text, so only the leading spaces count, not the cursor column.
    let mut buf = at("  foo  ", 5);
    enter(&mut buf);
    assert_eq!(buf.text(), "  foo\n    ");
}

#[test]
fn enter_with_a_selection_cuts_it_and_adds_a_plain_newline() {
    // "abc", select "bc" (shift+right twice from 1)
    let mut buf = at("abc", 1);
    extend(&mut buf, &[Right, Right]);
    enter(&mut buf);
    assert_eq!(state(&buf), ("a\n".to_string(), 2));
    assert_eq!(buf.selection_anchor(), None);

    let mut buf = at("abc", 1);
    extend(&mut buf, &[Right]);
    enter(&mut buf);
    assert_eq!(state(&buf), ("a\nc".to_string(), 2));

    // The indentation comes from the line the cut leaves the cursor on.
    let mut buf = at("  a\nb", 3);
    buf.select(3, 5);
    enter(&mut buf);
    assert_eq!(buf.text(), "  a\n  ");
}

#[test]
fn enter_with_an_empty_selection_is_a_plain_newline() {
    // Python's `has_selection()` is true for an empty selection, which skips the smart rules.
    let mut buf = at("{}", 1);
    buf.start_selection();
    enter(&mut buf);
    assert_eq!(buf.text(), "{\n}");
    assert_eq!(buf.selection_anchor(), None);
}

#[test]
fn enter_is_one_undo_step_and_restores_the_cursor() {
    let mut buf = at("  {}", 3);
    enter(&mut buf);
    assert_eq!(buf.undo_depth(), 1);
    buf.undo();
    assert_eq!(state(&buf), ("  {}".to_string(), 3));
    buf.redo();
    assert_eq!(
        buf.cursor_line_col(),
        (1, 6),
        "redo restores the cursor on the middle line"
    );

    let mut buf = at("abc", 1);
    extend(&mut buf, &[Right, Right]);
    enter(&mut buf);
    assert_eq!(buf.undo_depth(), 1, "cut and newline are one step");
    buf.undo();
    assert_eq!(buf.text(), "abc");
    assert_eq!(buf.selection_range(), Some(1..3));
}

// ---- Ctrl+N ----------------------------------------------------------------------------------

#[test]
fn jump_to_new_line_cases_of_the_python_tests() {
    // `test_handle_jump_to_new_line`
    let cases: &[(&str, usize, &str, usize)] = &[
        ("", 0, "\n", 1),
        ("    ", 4, "    \n    ", 9),
        ("    (", 5, "    (\n    ", 10),
        ("a", 0, "a\n", 2),
        ("aaaabbbb", 4, "aaaabbbb\n", 9),
        ("    aaaabbbb", 8, "    aaaabbbb\n    ", 17),
    ];
    for &(text, cursor, expected, expected_cursor) in cases {
        let mut buf = at(text, cursor);
        jump_to_new_line(&mut buf);
        assert_eq!(
            state(&buf),
            (expected.to_string(), expected_cursor),
            "{text:?}"
        );
    }
}

#[test]
fn jump_to_new_line_in_the_middle_of_a_text_and_with_a_selection() {
    let mut buf = at("  a\nb", 3);
    jump_to_new_line(&mut buf);
    assert_eq!(state(&buf), ("  a\n  \nb".to_string(), 6));
    // A selection is left, not deleted (Python would cut from the anchor to the end of the line).
    let mut buf = at("foo bar baz", 4);
    extend(&mut buf, &[Right, Right, Right]);
    jump_to_new_line(&mut buf);
    assert_eq!(buf.text(), "foo bar baz\n");
    assert_eq!(buf.selection_anchor(), None);
    assert_eq!(buf.undo_depth(), 1);
    buf.undo();
    assert_eq!(
        buf.selection_range(),
        Some(4..7),
        "undo restores the original selection"
    );
}

// ---- Tab -------------------------------------------------------------------------------------

#[test]
fn tab_cases_of_the_python_tests() {
    // `test_handle_tab` (without selection)
    let cases: &[(&str, usize, &str, usize)] = &[
        ("", 0, "    ", 4),
        ("    ", 0, "        ", 4),
        ("    ", 4, "        ", 8),
        ("a", 0, "    a", 4),
        ("a", 1, "a    ", 5),
    ];
    for &(text, cursor, expected, expected_cursor) in cases {
        let mut buf = at(text, cursor);
        tab(&mut buf);
        assert_eq!(
            state(&buf),
            (expected.to_string(), expected_cursor),
            "{text:?}"
        );
    }
}

#[test]
fn tab_with_a_selection_indents_and_keeps_the_selection() {
    let mut buf = at("a", 0);
    extend(&mut buf, &[Right]);
    tab(&mut buf);
    assert_eq!(state(&buf), ("    a".to_string(), 5));
    assert_eq!(buf.selection_anchor(), Some(0));

    let mut buf = at("a", 1);
    extend(&mut buf, &[Left]);
    tab(&mut buf);
    assert_eq!(state(&buf), ("    a".to_string(), 0));
    assert_eq!(buf.selection_anchor(), Some(5));
}

#[test]
fn each_tab_is_its_own_undo_step() {
    let mut buf = at("", 0);
    tab(&mut buf);
    tab(&mut buf);
    assert_eq!(buf.undo_depth(), 2);
    buf.undo();
    assert_eq!(buf.text(), "    ");
}

// ---- Shift+Tab -------------------------------------------------------------------------------

#[test]
fn backtab_cases_of_the_python_tests() {
    // `test_handle_backtab` (without selection), including the "leading spaces" branch.
    let cases: &[(&str, usize, &str, usize)] = &[
        ("", 0, "", 0),
        ("a", 0, "a", 0),
        ("    ", 0, "", 0),
        ("    ", 4, "", 0),
        ("     ", 5, "    ", 4),
        ("     ", 4, " ", 0),
        ("    a", 4, "a", 0),
        ("     a", 4 + 1, "    a", 4),
        ("    a", 4 + 1, "a", 1),
        ("     a", 4 + 1 + 1, "    a", 4 + 1),
        (" ", 0, "", 0),
        (" ", 1, "", 0),
        ("        ", 0, "    ", 0),
        ("        ", 4, "    ", 0),
        ("        ", 8, "    ", 4),
        ("a     b", 1, "a b", 1),
        ("a     b", 5, "a b", 1),
        ("ab", 1, "ab", 1),
    ];
    for &(text, cursor, expected, expected_cursor) in cases {
        let mut buf = at(text, cursor);
        backtab(&mut buf);
        assert_eq!(
            state(&buf),
            (expected.to_string(), expected_cursor),
            "Shift+Tab in {text:?} at {cursor}"
        );
    }
}

#[test]
fn backtab_removes_the_modulo_of_spaces_before_then_after_the_cursor() {
    // 6 spaces before the cursor: remove 6 % 4 = 2; 8: remove 4.
    let mut buf = at("      x", 6);
    backtab(&mut buf);
    assert_eq!(state(&buf), ("    x".to_string(), 4));
    let mut buf = at("x       y", 1);
    backtab(&mut buf); // 7 after the cursor: at least 4 -> remove 4
    assert_eq!(buf.text(), "x   y");
    let mut buf = at("x   y", 1);
    backtab(&mut buf); // 3 after: remove 3 % 4
    assert_eq!(buf.text(), "xy");
}

#[test]
fn backtab_behind_the_text_of_an_indented_line_removes_leading_spaces_requirement_10_5() {
    // `    a|` -> `a|`: n % 4 (or 4) leading spaces go, the cursor stays on the same character.
    for (text, cursor, expected, expected_cursor) in [
        ("    a", 5, "a", 1),
        ("     a", 6, "    a", 5),
        ("  ab", 3, "ab", 1),
        ("x\n      ab", 10, "x\n    ab", 8),
    ] {
        let mut buf = at(text, cursor);
        backtab(&mut buf);
        assert_eq!(
            state(&buf),
            (expected.to_string(), expected_cursor),
            "{text:?} at {cursor}"
        );
        assert_eq!(buf.undo_depth(), 1);
    }
    // Without leading spaces there is nothing to remove.
    let mut buf = at("ab", 2);
    backtab(&mut buf);
    assert_eq!(state(&buf), ("ab".to_string(), 2));
    assert_eq!(buf.undo_depth(), 0);
}

#[test]
fn backtab_with_a_selection_unindents() {
    let mut buf = at("a", 0);
    extend(&mut buf, &[Right]);
    backtab(&mut buf);
    assert_eq!((buf.text(), buf.cursor()), ("a".to_string(), 1));
    assert!(buf.selection_anchor().is_some());

    let mut buf = at("    a", 4);
    extend(&mut buf, &[Right]);
    backtab(&mut buf);
    assert_eq!((buf.text(), buf.cursor()), ("a".to_string(), 1));
    assert!(buf.selection_anchor().is_some());
}

// ---- Backspace / Delete ----------------------------------------------------------------------

#[test]
fn backspace_cases_of_the_python_tests() {
    // `test_handle_backspace` (without selection)
    let cases: &[(&str, usize, &str, usize)] = &[
        ("", 0, "", 0),
        (" ", 0, " ", 0),
        (" ", 1, "", 0),
        ("   ", 1, "  ", 0),
        ("   ", 2, " ", 0),
        ("   ", 3, "", 0),
        ("    ", 4, "", 0),
        ("     ", 5, "    ", 4),
        ("        ", 4, "    ", 0),
        ("        ", 8, "    ", 4),
        ("    ab", 6, "    a", 5),
        ("    a", 5, "    ", 4),
        ("a{}", 3, "a{", 2),
        ("a{}", 2, "a", 1),
        ("a{}", 1, "{}", 0),
        ("a         ", 10, "a        ", 9),
        ("a        ", 9, "a       ", 8),
        ("a       ", 8, "a      ", 7),
        ("a      ", 7, "a     ", 6),
        ("a     ", 6, "a    ", 5),
        ("a    ", 5, "a   ", 4),
        ("a   ", 4, "a  ", 3),
        ("a  ", 3, "a ", 2),
        ("👍", 1, "", 0),
        ("a👍", 2, "a", 1),
        ("❤\u{fe0f}", 1, "", 0),
        ("a❤\u{fe0f}", 2, "a", 1),
    ];
    for &(text, cursor, expected, expected_cursor) in cases {
        // The positions count graphemes, like the Python tests.
        let mut buf = at_graphemes(text, cursor);
        backspace(&mut buf);
        assert_eq!(
            (buf.text(), buf.grapheme_col(buf.cursor())),
            (expected.to_string(), expected_cursor),
            "Backspace in {text:?} at {cursor}"
        );
    }
}

/// A buffer with the cursor after `graphemes` grapheme clusters.
fn at_graphemes(text: &str, graphemes: usize) -> TextBuffer {
    let mut buf = TextBuffer::new(text);
    for _ in 0..graphemes {
        buf.move_right();
    }
    buf
}

#[test]
fn backspace_on_whitespace_only_lines_snaps_but_not_on_lines_with_text() {
    let mut buf = at("x\n      ", 2 + 6);
    backspace(&mut buf);
    assert_eq!(buf.text(), "x\n    ", "6 spaces: remove 6 % 4 = 2");
    let mut buf = at("a    b", 5);
    backspace(&mut buf);
    assert_eq!(buf.text(), "a   b", "a line with text deletes one char");
}

#[test]
fn backspace_between_a_pair_deletes_both_as_one_undo_step() {
    for pair in ["()", "[]", "{}", "\"\"", "''"] {
        let mut buf = at(&format!("a{pair}b"), 2);
        backspace(&mut buf);
        assert_eq!(buf.text(), "ab", "{pair}");
        assert_eq!(buf.undo_depth(), 1);
        buf.undo();
        assert_eq!(state(&buf), (format!("a{pair}b"), 2));
    }
}

#[test]
fn backspace_and_delete_with_a_selection_cut_it() {
    for backward in [true, false] {
        let mut buf = at("abc", 2);
        extend(&mut buf, &[Left]);
        if backward {
            backspace(&mut buf);
        } else {
            delete(&mut buf);
        }
        assert_eq!(state(&buf), ("ac".to_string(), 1));
        assert_eq!(buf.selection_anchor(), None);
    }
}

#[test]
fn backspace_and_delete_with_an_empty_selection_only_leave_the_selection() {
    for backward in [true, false] {
        let mut buf = at("abc", 1);
        buf.start_selection();
        if backward {
            backspace(&mut buf);
        } else {
            delete(&mut buf);
        }
        assert_eq!(state(&buf), ("abc".to_string(), 1));
        assert_eq!(buf.selection_anchor(), None);
    }
}

#[test]
fn delete_cases_of_the_python_tests() {
    // `test_handle_delete` (without selection)
    let cases: &[(&str, usize, &str)] = &[
        ("", 0, ""),
        ("a", 0, ""),
        ("a", 1, "a"),
        ("a    b", 1, "a   b"),
        ("a   b", 1, "a  b"),
        ("a  b", 1, "a b"),
        ("a b", 1, "ab"),
        ("ab", 1, "a"),
        ("👍", 0, ""),
        ("a👍", 1, "a"),
        ("❤\u{fe0f}", 0, ""),
        ("a❤\u{fe0f}", 1, "a"),
    ];
    for &(text, cursor, expected) in cases {
        let mut buf = at(text, cursor);
        delete(&mut buf);
        assert_eq!(buf.text(), expected, "Delete in {text:?} at {cursor}");
        assert_eq!(buf.cursor(), cursor);
    }
}

// ---- indent / unindent selection -------------------------------------------------------------

/// `(text, cursor, directions to extend the selection, expected text, expected (anchor, cursor))`.
type SelectionCase = (
    &'static str,
    usize,
    &'static [Direction],
    &'static str,
    (usize, usize),
);

/// The selection as `(anchor, cursor)`.
fn selection(buf: &TextBuffer) -> Option<(usize, usize)> {
    buf.selection_anchor().map(|a| (a, buf.cursor()))
}

#[test]
fn indent_selection_cases_of_the_python_tests() {
    // (text, cursor, directions, expected text, expected (anchor, cursor)): `test_indent_selection`
    let cases: &[SelectionCase] = &[
        ("a", 0, &[Right], "    a", (0, 5)),
        ("a", 1, &[Left], "    a", (5, 0)),
        ("a\nb", 0, &[Down], "    a\n    b", (0, 11)),
        ("a\nb\nc", 2, &[Right], "a\n    b\nc", (2, 7)),
        ("a\nb\nc", 2, &[Down], "a\n    b\n    c", (2, 13)),
        ("a\nb\nc", 2, &[Up], "    a\n    b\nc", (11, 0)),
    ];
    for &(text, cursor, dirs, expected, expected_selection) in cases {
        let mut buf = at(text, cursor);
        extend(&mut buf, dirs);
        indent_selection(&mut buf);
        assert_eq!(buf.text(), expected, "{text:?}");
        assert_eq!(selection(&buf), Some(expected_selection), "{text:?}");
        assert_eq!(buf.undo_depth(), 1, "one undo step for {text:?}");
    }
}

#[test]
fn indent_selection_is_undone_in_one_step_with_the_selection() {
    let mut buf = at("a\nb\nc", 0);
    buf.select(0, 3);
    indent_selection(&mut buf);
    buf.undo();
    assert_eq!(buf.text(), "a\nb\nc");
    assert_eq!(selection(&buf), Some((0, 3)));
    buf.redo();
    assert_eq!(buf.text(), "    a\n    b\nc");
    assert_eq!(selection(&buf), Some((0, 11)));
}

#[test]
fn indent_selection_with_an_empty_selection_indents_and_selects_the_line() {
    let mut buf = at("ab", 1);
    buf.start_selection();
    tab(&mut buf);
    assert_eq!(buf.text(), "    ab");
    assert_eq!(
        selection(&buf),
        Some((6, 0)),
        "the empty selection counts as backwards"
    );
}

#[test]
fn unindent_selection_cases_of_the_python_tests() {
    // `test_unindent_selection`
    let cases: &[SelectionCase] = &[
        ("a", 0, &[Right], "a", (0, 1)),
        ("a", 1, &[Left], "a", (1, 0)),
        (" a", 1, &[Right], "a", (0, 1)),
        ("     a", 5, &[Right], " a", (0, 2)),
        ("a\n b", 2, &[Right], "a\nb", (2, 3)),
        ("a\n b", 3, &[Left], "a\nb", (3, 2)),
        ("a\n b\n     c", 0, &[Down, Down], "a\n b\n     c", (0, 11)),
        ("a\n b\n     c", 10, &[Up, Up], "a\n b\n     c", (11, 0)),
        ("a\n b\n     c", 2, &[Down], "a\nb\n    c", (2, 9)),
        ("a\n", 0, &[Down], "a\n", (0, 2)),
        (" a\n", 0, &[Down], "a\n", (0, 2)),
        ("    a\n", 0, &[Down], "a\n", (0, 2)),
        ("     a\n", 0, &[Down], " a\n", (0, 3)),
        ("a\n ", 0, &[Down], "a\n ", (0, 3)),
        ("a\n    ", 0, &[Down], "a\n    ", (0, 6)),
        ("a\n     ", 0, &[Down], "a\n     ", (0, 7)),
    ];
    for &(text, cursor, dirs, expected, expected_selection) in cases {
        let mut buf = at(text, cursor);
        extend(&mut buf, dirs);
        unindent_selection(&mut buf);
        assert_eq!(buf.text(), expected, "{text:?} at {cursor} {dirs:?}");
        assert_eq!(selection(&buf), Some(expected_selection), "{text:?}");
    }
}

#[test]
fn unindent_selection_removes_at_most_the_smallest_indentation_of_non_empty_lines() {
    // Indentations 8, (empty), 6: remove min(4, 6) = 4 chars from each line, the empty one stays.
    let mut buf = at("        a\n\n      b", 0);
    buf.select_all();
    unindent_selection(&mut buf);
    assert_eq!(buf.text(), "    a\n\n  b");
    // Indentations 8 and 2: remove 2.
    let mut buf = at("        a\n  b", 0);
    buf.select_all();
    unindent_selection(&mut buf);
    assert_eq!(buf.text(), "      a\nb");
}

#[test]
fn unindent_selection_of_empty_lines_only_does_nothing() {
    // Python raises ValueError here.
    let mut buf = at("\n\n", 0);
    buf.select(0, 1);
    unindent_selection(&mut buf);
    assert_eq!(buf.text(), "\n\n");
    assert_eq!(selection(&buf), Some((0, 1)));
    assert_eq!(buf.undo_depth(), 0);
}

#[test]
fn unindent_selection_is_one_undo_step() {
    let mut buf = at("    a\n    b", 0);
    buf.select(0, 11);
    unindent_selection(&mut buf);
    assert_eq!(buf.text(), "a\nb");
    assert_eq!(buf.undo_depth(), 1);
    buf.undo();
    assert_eq!(buf.text(), "    a\n    b");
}

#[test]
fn read_only_buffers_are_not_edited() {
    let mut buf = TextBuffer::with_read_only("  a", true);
    buf.select(0, 3);
    indent_selection(&mut buf);
    unindent_selection(&mut buf);
    enter(&mut buf);
    backspace(&mut buf);
    delete(&mut buf);
    assert_eq!(buf.text(), "  a");
}
