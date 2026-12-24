//! Text queries around the cursor shared by the editing commands: ports of the small helpers of
//! `149165e:src/util/text_helper.py` (`get_char_before_cursor`, `get_spaces_before_cursor`,
//! `get_leading_spaces_until_cursor`, `is_space`, `get_indentation_for_line`, …).
//!
//! Python counts in graphemes (its patched prompt_toolkit uses grapheme strings), so "the
//! character before the cursor" is a whole grapheme here too. Spaces are counted with
//! `str.lstrip(' ')`/`rstrip(' ')`, i.e. only U+0020 counts, whereas indentation of a *line*
//! ([`indentation`]) counts every leading white-space char, like `str.lstrip()`.

use igel::TextBuffer;

use super::save::is_whitespace;

/// The grapheme before the cursor, or `""` at the start of the text. A line break counts, so a
/// cursor at the start of a line sees `"\n"`.
pub(super) fn grapheme_before(buf: &TextBuffer) -> String {
    let cursor = buf.cursor();
    buf.slice(buf.prev_boundary(cursor)..cursor)
}

/// The grapheme after the cursor, or `""` at the end of the text.
pub(super) fn grapheme_after(buf: &TextBuffer) -> String {
    let cursor = buf.cursor();
    buf.slice(cursor..buf.next_boundary(cursor))
}

/// Python's `is_space`: every char is white space (so the empty string, a text edge, is "space").
pub(super) fn is_space(s: &str) -> bool {
    s.chars().all(is_whitespace)
}

/// The text of the cursor's line before the cursor.
pub(super) fn line_until_cursor(buf: &TextBuffer) -> String {
    let (line, _) = buf.cursor_line_col();
    buf.slice(buf.line_start(line)..buf.cursor())
}

/// The text of the cursor's line after the cursor.
pub(super) fn line_after_cursor(buf: &TextBuffer) -> String {
    let (line, _) = buf.cursor_line_col();
    buf.slice(buf.cursor()..buf.line_end(line))
}

/// The number of U+0020 characters directly before the cursor (`get_spaces_before_cursor`).
pub(super) fn spaces_before_cursor(buf: &TextBuffer) -> usize {
    line_until_cursor(buf)
        .chars()
        .rev()
        .take_while(|&c| c == ' ')
        .count()
}

/// The number of U+0020 characters directly after the cursor (`get_spaces_after_cursor`).
pub(super) fn spaces_after_cursor(buf: &TextBuffer) -> usize {
    line_after_cursor(buf)
        .chars()
        .take_while(|&c| c == ' ')
        .count()
}

/// The number of leading U+0020 characters of the line up to the cursor
/// (`get_leading_spaces_until_cursor`). When the cursor is inside the indentation this is the
/// column of the cursor, not the whole indentation.
pub(super) fn leading_spaces_until_cursor(buf: &TextBuffer) -> usize {
    line_until_cursor(buf)
        .chars()
        .take_while(|&c| c == ' ')
        .count()
}

/// The number of leading white-space chars of line `line` (`get_indentation_for_line`).
pub(super) fn indentation(buf: &TextBuffer, line: usize) -> usize {
    let start = buf.line_start(line);
    let end = buf.line_end(line);
    (start..end)
        .take_while(|&i| buf.char_at(i).is_some_and(is_whitespace))
        .count()
}

/// The leading white space of line `line` (Python's `leading_whitespace_in_current_line`).
pub(super) fn leading_whitespace(buf: &TextBuffer, line: usize) -> String {
    let start = buf.line_start(line);
    buf.slice(start..start + indentation(buf, line))
}

/// Whether line `line` is empty or only white space.
pub(super) fn is_blank(buf: &TextBuffer, line: usize) -> bool {
    indentation(buf, line) == buf.line_len(line)
}

/// The first and last line touched by the selection (`get_start_line_index_of_selection` and
/// `get_end_line_index_of_selection`), also for an empty selection; `None` without one.
pub(super) fn selected_lines(buf: &TextBuffer) -> Option<(usize, usize)> {
    let anchor = buf.selection_anchor()?;
    let a = buf.char_to_line_col(anchor).0;
    let c = buf.cursor_line_col().0;
    Some((a.min(c), a.max(c)))
}

/// `n` U+0020 characters.
pub(super) fn spaces(n: usize) -> String {
    " ".repeat(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str, cursor: usize) -> TextBuffer {
        let mut buf = TextBuffer::new(text);
        buf.set_cursor(cursor);
        buf
    }

    #[test]
    fn neighbours_are_graphemes_and_edges_are_empty() {
        let buf = at("a❤\u{fe0f}b", 0);
        assert_eq!(grapheme_before(&buf), "");
        assert_eq!(grapheme_after(&buf), "a");
        let buf = at("a❤\u{fe0f}b", 1);
        assert_eq!(grapheme_before(&buf), "a");
        assert_eq!(grapheme_after(&buf), "❤\u{fe0f}");
        let buf = at("a❤\u{fe0f}b", 4);
        assert_eq!(grapheme_before(&buf), "b");
        assert_eq!(grapheme_after(&buf), "");
    }

    #[test]
    fn is_space_matches_python() {
        // `test_is_space`
        for s in ["", " ", "\t", "\n", "  "] {
            assert!(is_space(s), "{s:?}");
        }
        for s in ["a", "}", "_", "aa"] {
            assert!(!is_space(s), "{s:?}");
        }
    }

    #[test]
    fn space_counts_only_count_u0020() {
        // `test_get_spaces_before_cursor` / `after` / `leading`
        let buf = at("a   b", 4);
        assert_eq!(spaces_before_cursor(&buf), 3);
        assert_eq!(spaces_after_cursor(&buf), 0);
        let buf = at("a   b", 1);
        assert_eq!(spaces_before_cursor(&buf), 0);
        assert_eq!(spaces_after_cursor(&buf), 3);
        let buf = at("\t  x", 3);
        assert_eq!(spaces_before_cursor(&buf), 2);
        assert_eq!(leading_spaces_until_cursor(&buf), 0, "a tab is not a space");
        let buf = at("  ab\n    cd", 5 + 2);
        assert_eq!(
            leading_spaces_until_cursor(&buf),
            2,
            "cursor inside the indentation"
        );
        let buf = at("    x", 5);
        assert_eq!(leading_spaces_until_cursor(&buf), 4);
    }

    #[test]
    fn indentation_counts_all_leading_white_space() {
        // `test_get_indentation_for_line`
        let buf = TextBuffer::new("a\n  b\n\t c\n   \n");
        let counts: Vec<usize> = (0..buf.line_count())
            .map(|l| indentation(&buf, l))
            .collect();
        assert_eq!(counts, [0, 2, 2, 3, 0]);
        assert_eq!(leading_whitespace(&buf, 2), "\t ");
        assert!(is_blank(&buf, 3) && is_blank(&buf, 4) && !is_blank(&buf, 1));
    }

    #[test]
    fn selected_lines_cover_both_ends_and_empty_selections() {
        let mut buf = TextBuffer::new("a\nb\nc");
        assert_eq!(selected_lines(&buf), None);
        buf.select(4, 1);
        assert_eq!(selected_lines(&buf), Some((0, 2)));
        buf.select(2, 2);
        assert_eq!(selected_lines(&buf), Some((1, 1)));
    }
}
