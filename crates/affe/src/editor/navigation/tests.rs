//! Buffer-level tests of the movement and selection commands. Most cases are ported from
//! `149165e:test/test_handlers.py` and `149165e:test/test_text_helper.py`; positions are grapheme indices there
//! and char indices here, which are the same for the ASCII texts used (the emoji cases go through
//! [`at`]).

use igel::TextBuffer;
use proptest::prelude::*;

use super::Direction::{Down, Left, Right, Up};
use super::*;

/// A buffer with the cursor after `graphemes` grapheme clusters.
fn at(text: &str, graphemes: usize) -> TextBuffer {
    let mut buf = TextBuffer::new(text);
    for _ in 0..graphemes {
        buf.move_right();
    }
    buf
}

/// The selection as `(anchor, cursor)`, including an empty one; `None` without a selection.
fn state(buf: &TextBuffer) -> Option<(usize, usize)> {
    buf.selection_anchor().map(|a| (a, buf.cursor()))
}

fn selected(buf: &TextBuffer) -> String {
    buf.selected_text().unwrap_or_default()
}

const TEXT: &str = "abcd\nefg";

// ---- arrows ----------------------------------------------------------------------------------

#[test]
fn arrows_in_an_empty_buffer_do_nothing() {
    for dir in [Left, Right, Up, Down] {
        let mut buf = TextBuffer::new("");
        arrow(&mut buf, dir);
        assert_eq!((buf.cursor(), buf.selection_anchor()), (0, None));
    }
}

#[test]
fn arrows_move_without_a_selection() {
    // (start, direction, expected cursor): `test_handle_arrow`.
    let cases = [
        (2, Left, 1),
        (2, Right, 3),
        (2, Up, 2),
        (4 + 1 + 1, Down, 4 + 1 + 1),
        (4 + 1, Left, 4),
        (4, Right, 4 + 1),
        (4, Up, 4),
        (4 + 1 + 2, Up, 2),
        (4 + 1 + 3, Down, 4 + 1 + 3),
        (1, Down, 4 + 1 + 1),
    ];
    for (start, dir, expected) in cases {
        let mut buf = at(TEXT, 0);
        buf.set_cursor(start);
        arrow(&mut buf, dir);
        assert_eq!(buf.cursor(), expected, "{dir:?} from {start}");
        assert_eq!(buf.selection_anchor(), None);
    }
}

#[test]
fn arrows_move_by_grapheme_clusters() {
    for s in ["👍", "❤️"] {
        let mut buf = at(s, 0);
        arrow(&mut buf, Right);
        assert_eq!(buf.cursor(), s.chars().count());
        arrow(&mut buf, Left);
        assert_eq!(buf.cursor(), 0);
    }
    let mut buf = at("a❤️", 2);
    arrow(&mut buf, Left);
    assert_eq!(buf.cursor(), 1);
}

#[test]
fn left_and_right_collapse_a_selection_to_its_edges() {
    // `test_cursor_is_moved_to_start_of_selection` / `..._end_...`: Right after a backwards
    // selection lands on its end, Left after a forwards one on its start.
    let mut buf = at("abcd", 3);
    shift_arrow(&mut buf, Left);
    shift_arrow(&mut buf, Left);
    assert_eq!(state(&buf), Some((3, 1)));
    arrow(&mut buf, Right);
    assert_eq!((buf.cursor(), buf.selection_anchor()), (3, None));

    let mut buf = at("abcd", 1);
    shift_arrow(&mut buf, Right);
    shift_arrow(&mut buf, Right);
    arrow(&mut buf, Left);
    assert_eq!((buf.cursor(), buf.selection_anchor()), (1, None));
    // And the other two combinations.
    let mut buf = at("abcd", 1);
    shift_arrow(&mut buf, Right);
    shift_arrow(&mut buf, Right);
    arrow(&mut buf, Right);
    assert_eq!(buf.cursor(), 3);
    let mut buf = at("abcd", 3);
    shift_arrow(&mut buf, Left);
    shift_arrow(&mut buf, Left);
    arrow(&mut buf, Left);
    assert_eq!(buf.cursor(), 1);
}

#[test]
fn collapsing_never_moves_further_than_the_selection_edge() {
    // A multi-line selection collapses to the exact edges, wherever the cursor is.
    let mut buf = at("ab\ncdef\nghi", 4);
    buf.select(9, 1);
    arrow(&mut buf, Left);
    assert_eq!(buf.cursor(), 1);
    buf.select(9, 1);
    arrow(&mut buf, Right);
    assert_eq!(buf.cursor(), 9);
    buf.select(1, 9);
    arrow(&mut buf, Left);
    assert_eq!(buf.cursor(), 1);
}

#[test]
fn up_and_down_leave_the_selection_and_move_from_the_cursor() {
    let mut buf = at("ab\ncdef\nghi", 0);
    buf.select(1, 5); // cursor on line 1, column 2
    arrow(&mut buf, Down);
    assert_eq!(buf.selection_anchor(), None);
    assert_eq!(buf.cursor_line_col(), (2, 2));
    buf.select(9, 4); // cursor on line 1, column 1
    arrow(&mut buf, Up);
    assert_eq!(buf.cursor_line_col(), (0, 1));
}

#[test]
fn an_empty_selection_collapses_like_python() {
    // Shift+Up on the first line starts a selection that selects nothing; Left and Right then
    // keep the cursor where it is (`start + 1`, `- 1` cancel out)...
    let mut buf = at(TEXT, 2);
    shift_arrow(&mut buf, Up);
    assert_eq!(state(&buf), Some((2, 2)));
    arrow(&mut buf, Left);
    assert_eq!((buf.cursor(), buf.selection_anchor()), (2, None));
    let mut buf = at(TEXT, 2);
    shift_arrow(&mut buf, Up);
    arrow(&mut buf, Right);
    assert_eq!((buf.cursor(), buf.selection_anchor()), (2, None));
    // ... except at the very end (Left) and very start (Right), where the clamping makes them
    // plain arrow presses.
    let mut buf = at("abc", 3);
    shift_arrow(&mut buf, Right);
    assert_eq!(state(&buf), Some((3, 3)));
    arrow(&mut buf, Left);
    assert_eq!((buf.cursor(), buf.selection_anchor()), (2, None));
    let mut buf = at("abc", 0);
    shift_arrow(&mut buf, Left);
    assert_eq!(state(&buf), Some((0, 0)));
    arrow(&mut buf, Right);
    assert_eq!((buf.cursor(), buf.selection_anchor()), (1, None));
}

// ---- Shift+arrows ----------------------------------------------------------------------------

#[test]
fn shift_arrows_in_an_empty_buffer_select_nothing() {
    for dir in [Left, Right, Up, Down] {
        let mut buf = TextBuffer::new("");
        shift_arrow(&mut buf, dir);
        assert_eq!((buf.cursor(), buf.selection_anchor()), (0, None));
    }
}

#[test]
fn shift_arrows_start_a_selection_where_the_cursor_was() {
    // `test_handle_shift_arrow`: (start, direction, expected cursor); always a selection.
    let cases = [
        (2, Left, 1),
        (2, Right, 3),
        (2, Up, 2),
        (4 + 1 + 1, Down, 4 + 1 + 1),
        (4 + 1, Left, 4),
        (4, Right, 4 + 1),
        (4, Up, 4),
        (4 + 1 + 2, Up, 2),
        (4 + 1 + 3, Down, 4 + 1 + 3),
        (1, Down, 4 + 1 + 1),
    ];
    for (start, dir, expected) in cases {
        let mut buf = at(TEXT, 0);
        buf.set_cursor(start);
        shift_arrow(&mut buf, dir);
        assert_eq!(state(&buf), Some((start, expected)), "{dir:?} from {start}");
    }
}

#[test]
fn shift_arrow_back_to_the_anchor_clears_the_selection() {
    let mut buf = at(TEXT, 2);
    shift_arrow(&mut buf, Left);
    assert!(buf.selection_anchor().is_some());
    shift_arrow(&mut buf, Right);
    assert_eq!((buf.cursor(), buf.selection_anchor()), (2, None));
}

#[test]
fn shift_left_extends_over_line_breaks() {
    // `test_start_or_extend_selection`, 'ab\ncdef\nghi' from 5.
    let expected = [
        (4, "d"),
        (3, "cd"),
        (2, "\ncd"),
        (1, "b\ncd"),
        (0, "ab\ncd"),
        (0, "ab\ncd"),
    ];
    let mut buf = at("ab\ncdef\nghi", 5);
    for (cursor, text) in expected {
        shift_arrow(&mut buf, Left);
        assert_eq!((buf.cursor(), selected(&buf).as_str()), (cursor, text));
    }
}

#[test]
fn shift_right_extends_over_line_breaks() {
    let expected = [
        (6, "e"),
        (7, "ef"),
        (8, "ef\n"),
        (9, "ef\ng"),
        (10, "ef\ngh"),
        (11, "ef\nghi"),
        (11, "ef\nghi"),
    ];
    let mut buf = at("ab\ncdef\nghi", 5);
    for (cursor, text) in expected {
        shift_arrow(&mut buf, Right);
        assert_eq!((buf.cursor(), selected(&buf).as_str()), (cursor, text));
    }
}

#[test]
fn shift_up_and_down_extend_by_lines_and_stop_at_the_ends() {
    let mut buf = at("ab\ncdef\nghi", 9);
    shift_arrow(&mut buf, Up);
    assert_eq!((buf.cursor(), selected(&buf).as_str()), (4, "def\ng"));
    shift_arrow(&mut buf, Up);
    assert_eq!((buf.cursor(), selected(&buf).as_str()), (1, "b\ncdef\ng"));
    shift_arrow(&mut buf, Up);
    assert_eq!((buf.cursor(), selected(&buf).as_str()), (1, "b\ncdef\ng"));

    let mut buf = at("ab\ncdef\nghi", 2);
    shift_arrow(&mut buf, Down);
    assert_eq!((buf.cursor(), selected(&buf).as_str()), (5, "\ncd"));
    shift_arrow(&mut buf, Down);
    shift_arrow(&mut buf, Down);
    assert_eq!((buf.cursor(), selected(&buf).as_str()), (10, "\ncdef\ngh"));
}

#[test]
fn shift_right_selects_one_grapheme_cluster() {
    for s in ["👍", "❤️"] {
        let mut buf = at(s, 0);
        shift_arrow(&mut buf, Right);
        assert_eq!(selected(&buf), s);
    }
}

#[test]
fn shift_arrows_only_move_when_at_the_end_of_the_text() {
    // Shift+Right at the end keeps an empty selection (it still counts as "a selection").
    let mut buf = at("abc", 3);
    shift_arrow(&mut buf, Right);
    assert_eq!(state(&buf), Some((3, 3)));
    assert_eq!(buf.selected_text(), None);
    // A further press with the cursor still on the anchor drops it.
    shift_arrow(&mut buf, Right);
    assert_eq!(buf.selection_anchor(), None);
}

// ---- Home / End / Ctrl+Home / Ctrl+End -------------------------------------------------------

#[test]
fn home_and_end_exit_the_selection() {
    let mut buf = at("asdf", 0);
    select_to_line_end(&mut buf);
    home(&mut buf);
    assert_eq!((buf.cursor(), buf.selection_anchor()), (0, None));
    let mut buf = at("asdf", 4);
    select_to_line_start(&mut buf);
    end(&mut buf);
    assert_eq!((buf.cursor(), buf.selection_anchor()), (4, None));
}

#[test]
fn home_and_end_are_absolute_line_edges() {
    let mut buf = at("  ab\ncd", 3);
    home(&mut buf);
    assert_eq!(buf.cursor(), 0); // not the first non-blank
    end(&mut buf);
    assert_eq!(buf.cursor(), 4);
    end(&mut buf);
    assert_eq!(buf.cursor(), 4);
}

#[test]
fn document_start_and_end_exit_the_selection() {
    let mut buf = at("ab\ncd\nef", 4);
    buf.select(3, 4);
    document_start(&mut buf);
    assert_eq!((buf.cursor(), buf.selection_anchor()), (0, None));
    buf.select(1, 2);
    document_end(&mut buf);
    assert_eq!((buf.cursor(), buf.selection_anchor()), (8, None));
}

// ---- Shift+Home / Shift+End ------------------------------------------------------------------

#[test]
fn shift_home_and_end_in_an_empty_buffer_do_nothing() {
    let mut buf = TextBuffer::new("");
    select_to_line_start(&mut buf);
    select_to_line_end(&mut buf);
    assert_eq!(buf.selection_anchor(), None);
}

#[test]
fn shift_home_selects_to_the_line_start_unless_already_there() {
    let mut buf = at("a", 0);
    select_to_line_start(&mut buf);
    assert_eq!(buf.selection_anchor(), None);

    let mut buf = at("a", 1);
    select_to_line_start(&mut buf);
    assert_eq!(state(&buf), Some((1, 0)));

    let mut buf = at("abc def\n ghi jkl \nmno", 4);
    select_to_line_start(&mut buf);
    assert_eq!(state(&buf), Some((4, 0)));
}

#[test]
fn shift_end_selects_to_the_line_end_unless_already_there() {
    let mut buf = at("a", 1);
    select_to_line_end(&mut buf);
    assert_eq!(buf.selection_anchor(), None);

    let mut buf = at("a", 0);
    select_to_line_end(&mut buf);
    assert_eq!(state(&buf), Some((0, 1)));

    // The end of the line is before its line break, trailing blanks included.
    let mut buf = at("abc def\n ghi jkl \nmno", 7 + 1 + 1);
    select_to_line_end(&mut buf);
    assert_eq!(state(&buf), Some((9, 7 + 1 + 1 + 8)));
}

#[test]
fn shift_end_with_a_selection_reanchors_at_its_minimum() {
    // 'abcdef', anchor 0, three Shift+Right, then Shift+End.
    let mut buf = at("abcdef", 0);
    for _ in 0..3 {
        shift_arrow(&mut buf, Right);
    }
    select_to_line_end(&mut buf);
    assert_eq!(state(&buf), Some((0, 6)));
    // Backwards selection 3..2: re-anchored at 2.
    let mut buf = at("abcdef", 3);
    shift_arrow(&mut buf, Left);
    select_to_line_end(&mut buf);
    assert_eq!(state(&buf), Some((2, 6)));
    // Over lines: from the minimum to the end of the *last* selected line.
    let mut buf = at("abc\ndef", 2);
    shift_arrow(&mut buf, Down);
    select_to_line_end(&mut buf);
    assert_eq!(state(&buf), Some((2, 7)));
}

#[test]
fn shift_home_with_a_selection_reanchors_at_its_maximum() {
    let mut buf = at("abcdef", 6);
    for _ in 0..3 {
        shift_arrow(&mut buf, Left);
    }
    select_to_line_start(&mut buf);
    assert_eq!(state(&buf), Some((6, 0)));
    let mut buf = at("abcdef", 5);
    shift_arrow(&mut buf, Left);
    select_to_line_start(&mut buf);
    assert_eq!(state(&buf), Some((5, 0)));
    // Forwards selection 3..4: re-anchored at 4.
    let mut buf = at("abcdef", 3);
    shift_arrow(&mut buf, Right);
    select_to_line_start(&mut buf);
    assert_eq!(state(&buf), Some((4, 0)));
    // Over lines: to column 0 of the *first* selected line.
    let mut buf = at("abc\ndef", 5);
    shift_arrow(&mut buf, Up);
    select_to_line_start(&mut buf);
    assert_eq!(state(&buf), Some((5, 0)));
    let mut buf = at("abc\ndef", 2);
    shift_arrow(&mut buf, Down);
    select_to_line_start(&mut buf);
    assert_eq!(state(&buf), Some((6, 0)));
}

// ---- word jumps ------------------------------------------------------------------------------

/// The Python `select_next_word` table: the jump from each position, chained.
const WORDS: &str = " \"a bc, def|ghi\n  \njk lm.no\n";

fn jump(text: &str, from: usize, forward: bool) -> usize {
    let mut buf = at(text, from);
    word_jump(&mut buf, forward);
    buf.cursor()
}

#[test]
fn ctrl_right_jumps_between_word_and_other_runs() {
    let stops = [0, 2, 3, 4, 6, 8, 11, 12, 15, 19, 21, 22, 24, 25, 27, 28, 28];
    for pair in stops.windows(2) {
        assert_eq!(jump(WORDS, pair[0], true), pair[1], "from {}", pair[0]);
    }
}

#[test]
fn ctrl_left_jumps_between_word_and_other_runs() {
    let stops = [28, 27, 25, 24, 22, 21, 19, 15, 12, 11, 8, 6, 4, 3, 2, 0, 0];
    for pair in stops.windows(2) {
        assert_eq!(jump(WORDS, pair[0], false), pair[1], "from {}", pair[0]);
    }
}

#[test]
fn word_jumps_in_an_empty_buffer_do_nothing() {
    assert_eq!(jump("", 0, true), 0);
    assert_eq!(jump("", 0, false), 0);
}

#[test]
fn digits_and_letters_are_one_word_class() {
    let mut buf = at("23, 45a67", 0);
    let mut stops = Vec::new();
    for _ in 0..3 {
        word_jump(&mut buf, true);
        stops.push(buf.cursor());
    }
    assert_eq!(stops, [2, 4, 9]);
}

#[test]
fn emoji_and_punctuation_and_whitespace_are_not_word_characters() {
    // 'ab' | ' 🐵! ' (one run) | 'cd'
    let text = "ab 🐵! cd";
    let mut buf = at(text, 0);
    let mut stops = Vec::new();
    for _ in 0..3 {
        word_jump(&mut buf, true);
        stops.push(buf.cursor());
    }
    assert_eq!(stops, [2, 6, 8]);
    let mut buf = at(text, 8);
    let mut stops = Vec::new();
    for _ in 0..3 {
        word_jump(&mut buf, false);
        stops.push(buf.cursor());
    }
    assert_eq!(stops, [6, 2, 0]);
}

#[test]
fn unicode_letters_and_underscores_are_word_characters() {
    // Python's `\w` here (not the ASCII alphabet of Ctrl+W).
    assert_eq!(jump("héllo_wörld 世界 x", 0, true), 11);
    assert_eq!(jump("héllo_wörld 世界 x", 11, true), 12);
    assert_eq!(jump("héllo_wörld 世界 x", 12, true), 14);
}

#[test]
fn a_combining_cluster_moves_as_one_unit() {
    // Graphemes: "é" (e + U+0301), "x", " ", "❤️" (two chars), "y". `jump` takes a grapheme
    // index and returns a char index.
    let text = "e\u{301}x ❤\u{fe0f}y";
    assert_eq!(jump(text, 0, true), 3); // after "éx"
    assert_eq!(jump(text, 2, true), 6); // over " ❤️" to "y"
    assert_eq!(jump(text, 4, false), 3); // back over "❤️ " to after "éx"
}

#[test]
fn word_jumps_extend_an_active_selection_without_creating_one() {
    let mut buf = at("ab cd", 0);
    word_jump(&mut buf, true);
    assert_eq!((buf.cursor(), buf.selection_anchor()), (2, None));
    buf.start_selection();
    word_jump(&mut buf, true);
    assert_eq!(state(&buf), Some((2, 3)));
    // Back at the anchor the (empty) selection stays, as in Python.
    word_jump(&mut buf, false);
    assert_eq!(state(&buf), Some((2, 2)));
}

#[test]
fn ctrl_shift_word_jumps_start_extend_and_drop_the_selection() {
    let mut buf = at("ab cd", 0);
    shift_word_jump(&mut buf, true);
    assert_eq!(state(&buf), Some((0, 2)));
    shift_word_jump(&mut buf, true);
    assert_eq!(state(&buf), Some((0, 3)));
    shift_word_jump(&mut buf, false);
    shift_word_jump(&mut buf, false);
    assert_eq!(buf.selection_anchor(), None);
    assert_eq!(buf.cursor(), 0);
    // Nothing is selected in an empty buffer.
    let mut buf = TextBuffer::new("");
    shift_word_jump(&mut buf, true);
    assert_eq!(buf.selection_anchor(), None);
}

// ---- select all / select word ----------------------------------------------------------------

#[test]
fn select_all_selects_everything_with_the_cursor_at_the_end() {
    let mut buf = at("ab\ncd", 1);
    select_all(&mut buf);
    assert_eq!(state(&buf), Some((0, 5)));
    assert_eq!(selected(&buf), "ab\ncd");
}

#[test]
fn select_all_does_nothing_in_an_empty_buffer() {
    let mut buf = TextBuffer::new("");
    select_all(&mut buf);
    assert_eq!(buf.selection_anchor(), None);
}

#[test]
fn select_word_does_nothing_without_a_word() {
    let mut buf = TextBuffer::new("");
    select_word_under_cursor(&mut buf);
    assert_eq!(buf.selection_anchor(), None);
    // Between blanks, on an empty line, and after a blank at the end of a line.
    for (text, pos) in [("  ", 1), ("\n", 0), ("a \n b", 2)] {
        let mut buf = at(text, pos);
        select_word_under_cursor(&mut buf);
        assert_eq!(buf.selection_anchor(), None, "{text:?} at {pos}");
    }
}

#[test]
fn select_word_selects_the_word_or_symbol_run_at_the_cursor() {
    // `test_handle_select_word_under_cursor`.
    let mut buf = at("asdf;1234", 0);
    select_word_under_cursor(&mut buf);
    assert_eq!(state(&buf), Some((0, 4)));
    // With a selection and the cursor at the end of the word, nothing changes.
    select_word_under_cursor(&mut buf);
    assert_eq!(state(&buf), Some((0, 4)));

    let mut buf = at("asdf;1234", 2);
    shift_arrow(&mut buf, Right);
    select_word_under_cursor(&mut buf);
    assert_eq!((selected(&buf).as_str(), buf.cursor()), ("asdf", 4));

    let mut buf = at("asdf;1234", 6);
    select_word_under_cursor(&mut buf);
    assert_eq!((selected(&buf).as_str(), buf.cursor()), ("1234", 9));
}

#[test]
fn select_word_from_the_middle_and_the_edges_of_a_word() {
    let mut buf = at("foo bar_1 baz", 6);
    select_word_under_cursor(&mut buf);
    assert_eq!((selected(&buf).as_str(), buf.cursor()), ("bar_1", 9));
    // At the end of a word followed by a space the word before the cursor is selected.
    let mut buf = at("foo bar", 3);
    select_word_under_cursor(&mut buf);
    assert_eq!(selected(&buf), "foo");
    // At the start of a word the word after the cursor is selected.
    let mut buf = at("foo bar", 4);
    select_word_under_cursor(&mut buf);
    assert_eq!(selected(&buf), "bar");
}

#[test]
fn select_word_uses_the_ascii_alphabet_and_groups_symbols() {
    // `é` is not part of the alphabet: it is a run of its own (prompt_toolkit's regexes).
    let mut buf = at("abcé", 2);
    select_word_under_cursor(&mut buf);
    assert_eq!(selected(&buf), "abc");
    let mut buf = at("x ===> y", 4);
    select_word_under_cursor(&mut buf);
    assert_eq!(selected(&buf), "===>");
    // A word and a symbol touching at the cursor: the part after the cursor wins.
    let mut buf = at("a+b", 1);
    select_word_under_cursor(&mut buf);
    assert_eq!(selected(&buf), "+");
}

#[test]
fn select_word_does_not_cross_lines() {
    let mut buf = at("ab\ncd", 3);
    select_word_under_cursor(&mut buf);
    assert_eq!(selected(&buf), "cd");
    let mut buf = at("ab\ncd", 2);
    select_word_under_cursor(&mut buf);
    assert_eq!(selected(&buf), "ab");
}

#[test]
fn select_word_with_a_selection_reselects_unless_at_the_word_start() {
    // Python tests `start >= 0 and selected_text`: only at the start of a word is the key
    // inert; inside a word the word replaces the selection.
    let mut buf = at("foo bar", 0);
    buf.select(1, 6);
    select_word_under_cursor(&mut buf);
    assert_eq!(state(&buf), Some((4, 7)));
    let mut buf = at("foo bar", 0);
    buf.select(1, 3); // cursor right after "foo"
    select_word_under_cursor(&mut buf);
    assert_eq!(state(&buf), Some((0, 3)));
    let mut buf = at("foo bar", 0);
    buf.select(6, 4); // cursor at the start of "bar": nothing before it
    select_word_under_cursor(&mut buf);
    assert_eq!(state(&buf), Some((6, 4)));
}

// ---- properties ------------------------------------------------------------------------------

/// Characters of every class the word jumps distinguish: ASCII and non-ASCII word characters,
/// blanks, a line break, punctuation and an emoji.
const ALPHABET: &[char] = &[
    'a', 'Z', '7', '_', 'é', '世', ' ', '\t', '\n', '.', ',', '-', '"', '🐵',
];

fn text_strategy() -> impl Strategy<Value = String> {
    prop::collection::vec(prop::sample::select(ALPHABET), 0..40)
        .prop_map(|chars| chars.into_iter().collect())
}

proptest! {
    /// Feature: affe-rust-rewrite, Property 14: Word navigation partitions the text into
    /// word/non-word runs.
    ///
    /// **Validates: Requirements 21.1**
    #[test]
    fn word_navigation_visits_exactly_the_run_boundaries(text in text_strategy(), start in 0usize..41) {
        let chars: Vec<char> = text.chars().collect();
        let len = chars.len();
        let start = start.min(len);
        // Boundaries between runs of different classes, plus the document edges.
        let boundaries: Vec<usize> = (1..len)
            .filter(|&i| is_word_char(chars[i - 1]) != is_word_char(chars[i]))
            .collect();

        // Ctrl+Right from `start` visits the later boundaries in order, then the end.
        let mut expected: Vec<usize> = boundaries.iter().copied().filter(|&b| b > start).collect();
        if start < len {
            expected.push(len);
        }
        let mut buf = at(&text, 0);
        buf.set_cursor(start);
        let mut visited = Vec::new();
        while buf.cursor() < len {
            word_jump(&mut buf, true);
            visited.push(buf.cursor());
        }
        prop_assert_eq!(visited, expected);

        // Ctrl+Left from the end visits the same boundaries in reverse, then the start.
        let mut expected: Vec<usize> = boundaries.iter().rev().copied().collect();
        if len > 0 {
            expected.push(0);
        }
        let mut buf = at(&text, 0);
        buf.move_doc_end();
        let mut visited = Vec::new();
        while buf.cursor() > 0 {
            word_jump(&mut buf, false);
            visited.push(buf.cursor());
        }
        prop_assert_eq!(visited, expected);
    }

    /// Feature: affe-rust-rewrite, Property 16: Select-all selects the whole document.
    ///
    /// **Validates: Requirements 22.8**
    #[test]
    fn select_all_spans_the_whole_document(text in text_strategy(), start in 0usize..41) {
        let mut buf = at(&text, 0);
        buf.set_cursor(start);
        select_all(&mut buf);
        if text.is_empty() {
            prop_assert_eq!(buf.selection_anchor(), None);
        } else {
            prop_assert_eq!(buf.selection_range(), Some(0..text.chars().count()));
            prop_assert_eq!(buf.selected_text(), Some(text.clone()));
        }
    }
}
