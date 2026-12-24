//! Auto-pairing and type-over of brackets and quotes: a port of `handle_char` and its helpers
//! (`add_special_chars_pair`, `in_between_matching_special_chars`, `is_opening_special_char`, …).
//!
//! The decisions look at the graphemes around the **cursor** (the end of the selection, if there
//! is one), exactly like Python; the selection itself is only replaced by whatever gets inserted.
//! The undo grouping follows the buffer's typing rules: an auto-inserted pair is typed like two
//! characters, so it joins the typing run it starts in and ends it by moving the cursor back
//! between the two characters.

use igel::TextBuffer;

use super::navigation::{self, Direction};
use super::text_helper::{grapheme_after, grapheme_before, is_space};

/// The closing counterpart of an opening bracket or quote (`special_char_mapping`).
pub fn closing_of(opening: &str) -> Option<&'static str> {
    Some(match opening {
        "[" => "]",
        "(" => ")",
        "{" => "}",
        "\"" => "\"",
        "'" => "'",
        _ => return None,
    })
}

fn is_opening_bracket(c: char) -> bool {
    matches!(c, '{' | '(' | '[')
}

fn is_closing_bracket(s: &str) -> bool {
    matches!(s, "}" | ")" | "]")
}

fn is_quote(c: char) -> bool {
    matches!(c, '"' | '\'')
}

/// `in_between_matching_special_chars`: the cursor sits between an opening character and its
/// matching closing one, like `(|)` or `"|"`. Also the test of
/// `is_cursor_surrounded_by_matching_special_chars`.
pub fn in_between_matching(buf: &TextBuffer) -> bool {
    closing_of(&grapheme_before(buf)).is_some_and(|closing| closing == grapheme_after(buf))
}

/// Types `c` the way the editor does (`handle_char`):
///
/// - A quote with white space (or a text/line edge) on both sides of the cursor inserts the pair.
/// - An opening bracket inserts the pair when the next grapheme is white space or an edge, when
///   the cursor is between a matching pair, or when the next grapheme is a closing bracket
///   other than the matching one.
/// - A closing bracket or quote that equals the next grapheme moves over it.
/// - Anything else is inserted, replacing the selection.
pub fn type_char(buf: &mut TextBuffer, c: char) {
    let before = grapheme_before(buf);
    let after = grapheme_after(buf);
    let typed = c.to_string();

    if is_quote(c) && is_space(&before) && is_space(&after) {
        return add_pair(buf, c);
    }
    if is_opening_bracket(c) {
        if is_space(&after) || in_between_matching(buf) {
            return add_pair(buf, c);
        }
        let matching = closing_of(&typed).is_some_and(|closing| closing == after);
        if is_closing_bracket(&after) && !matching {
            return add_pair(buf, c);
        }
    }
    if (is_closing_bracket(&typed) || is_quote(c)) && after == typed {
        navigation::arrow(buf, Direction::Right);
        return;
    }
    buf.type_char(c);
}

/// `add_special_chars_pair`: replaces the selection with the pair and puts the cursor between
/// its two characters.
fn add_pair(buf: &mut TextBuffer, opening: char) {
    let closing = closing_of(&opening.to_string())
        .and_then(|s| s.chars().next())
        .expect("only called for characters that have a pair");
    let between = buf.selection_range().map_or(buf.cursor(), |r| r.start) + 1;
    buf.type_char(opening);
    buf.type_char(closing);
    buf.set_cursor(between);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `text` with the cursor after `cursor` chars, `c` typed; the result and the cursor.
    fn typed(text: &str, cursor: usize, c: char) -> (String, usize) {
        let mut buf = TextBuffer::new(text);
        buf.set_cursor(cursor);
        type_char(&mut buf, c);
        (buf.text(), buf.cursor())
    }

    #[test]
    fn handle_char_cases_of_the_python_tests() {
        // (text, cursor, typed char, expected text, expected cursor): `test_handle_char`
        let cases: &[(&str, usize, char, &str, usize)] = &[
            ("", 0, '{', "{}", 1),
            ("", 0, '(', "()", 1),
            ("", 0, '[', "[]", 1),
            ("", 0, '"', "\"\"", 1),
            ("", 0, '\'', "''", 1),
            ("", 0, '}', "}", 1),
            ("{", 0, '}', "}{", 1),
            ("{", 1, '}', "{}", 2),
            ("{}", 1, '}', "{}", 2),
            ("[", 1, '}', "[}", 2),
            ("[}", 1, '}', "[}", 2),
            ("[}", 1, ')', "[)}", 2),
            ("a}", 1, '}', "a}", 2),
            ("(", 1, ')', "()", 2),
            ("[", 1, ']', "[]", 2),
            ("\"", 1, '"', "\"\"", 2),
            ("'", 1, '\'', "''", 2),
            ("(a", 2, ')', "(a)", 3),
            ("(a)", 2, ')', "(a)", 3),
            ("\"\"", 1, '"', "\"\"", 2),
            ("\"\"", 1, ']', "\"]\"", 2),
            ("a", 0, '(', "(a", 1),
            ("a", 0, '"', "\"a", 1),
            ("a", 1, '(', "a()", 2),
            ("a", 1, '"', "a\"", 2),
            ("()", 1, '(', "(())", 2),
            ("(a", 1, '(', "((a", 2),
            ("(]", 1, '(', "(()]", 2),
            ("(\"", 1, '(', "((\"", 2),
            ("((", 1, '(', "(((", 2),
            (")", 0, '(', "()", 1),
        ];
        for &(text, cursor, c, expected, expected_cursor) in cases {
            assert_eq!(
                typed(text, cursor, c),
                (expected.to_string(), expected_cursor),
                "typing {c:?} in {text:?} at {cursor}"
            );
        }
    }

    #[test]
    fn emoji_are_typed_as_one_grapheme() {
        for e in ['👍', '❤'] {
            let (text, cursor) = typed("", 0, e);
            assert_eq!(text, e.to_string());
            assert_eq!(cursor, 1);
        }
    }

    #[test]
    fn newlines_and_edges_count_as_white_space_for_quotes() {
        // Between a line break and a line break (an empty line) a quote pairs...
        assert_eq!(typed("a\n\nb", 2, '"'), ("a\n\"\"\nb".to_string(), 3));
        // ...but next to a word it does not.
        assert_eq!(typed("a b", 1, '"'), ("a\" b".to_string(), 2));
        assert_eq!(typed("a b", 2, '"'), ("a \"b".to_string(), 3));
    }

    #[test]
    fn a_pair_replaces_the_selection() {
        // Selected "bc" in "a bc d" with the cursor after it: the cursor sees "c" and " ".
        let mut buf = TextBuffer::new("a bc d");
        buf.select(2, 4);
        type_char(&mut buf, '(');
        assert_eq!(buf.text(), "a () d");
        assert_eq!(buf.cursor(), 3);
        assert_eq!(buf.selection_anchor(), None);
        // A closing bracket equal to the next char "moves right", which with a selection means
        // exiting it with the cursor at its end (Python's arrow semantics).
        let mut buf = TextBuffer::new("(abc)");
        buf.select(1, 4);
        type_char(&mut buf, ')');
        assert_eq!((buf.text().as_str(), buf.cursor()), ("(abc)", 4));
        assert_eq!(buf.selection_anchor(), None);
        // Any other character replaces the selection (Requirement 16.4).
        let mut buf = TextBuffer::new("abc");
        buf.select(1, 3);
        type_char(&mut buf, 'x');
        assert_eq!(buf.text(), "ax");
    }

    #[test]
    fn in_between_matching_pairs() {
        // `test_in_between_matching_special_chars`
        for (text, cursor, expected) in [
            ("", 0, false),
            ("{}", 0, false),
            ("{}", 1, true),
            ("{}", 2, false),
            ("()", 1, true),
            ("[]", 1, true),
            ("\"\"", 1, true),
            ("''", 1, true),
            ("(]", 1, false),
        ] {
            let mut buf = TextBuffer::new(text);
            buf.set_cursor(cursor);
            assert_eq!(in_between_matching(&buf), expected, "{text:?} at {cursor}");
        }
    }

    #[test]
    fn an_auto_pair_joins_the_typing_run_and_undoes_in_one_step() {
        let mut buf = TextBuffer::new("");
        for c in "foo(".chars() {
            type_char(&mut buf, c);
        }
        assert_eq!(buf.text(), "foo()");
        assert_eq!(buf.undo_depth(), 1);
        for c in "bar".chars() {
            type_char(&mut buf, c);
        }
        type_char(&mut buf, ')'); // types over the closing bracket
        assert_eq!(buf.text(), "foo(bar)");
        assert_eq!(buf.undo_depth(), 2);
        buf.undo();
        assert_eq!(buf.text(), "foo()");
        buf.undo();
        assert_eq!(buf.text(), "");
    }
}
