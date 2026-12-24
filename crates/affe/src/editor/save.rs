//! The text rewrite that precedes writing the file (`strip_whitespace_lines` and
//! `ensure_newline_at_end` of `handle_save` in the Python editor).
//!
//! Python strips trailing whitespace from every line that is not "already in git unchanged" and
//! appends a final newline unless the last line is unchanged in git. The git knowledge comes from
//! [`crate::git::GitSaveRules`]; [`StripAll`] answers "not in git" for every line, which strips
//! everything (an untracked file, or no git information).

use igel::TextBuffer;

/// Which lines the save rewrite must leave alone.
pub trait SaveRules {
    /// Whether line `line` (0-based, in the current text) is tracked by git and unchanged, so its
    /// trailing whitespace (or missing final newline) must not be touched. Python's
    /// `already_in_git(index)`: `false` for untracked files and for lines with a git mark.
    fn already_in_git(&self, line: usize) -> bool;
}

/// The rules without git: every line is stripped and the final newline is ensured.
#[derive(Debug, Clone, Copy, Default)]
pub struct StripAll;

impl SaveRules for StripAll {
    fn already_in_git(&self, _line: usize) -> bool {
        false
    }
}

/// Python's `str.isspace` for one character: Unicode white space plus the ASCII separators
/// `\x1c`..=`\x1f` (which Rust's [`char::is_whitespace`] does not include).
pub fn is_whitespace(c: char) -> bool {
    c.is_whitespace() || ('\x1c'..='\x1f').contains(&c)
}

/// Strips trailing whitespace from the lines `rules` does not protect and ensures the text ends
/// with a newline (unless the last line is protected or the text is empty), keeping the cursor at
/// the same `(row, col)` (clamped to the new line length), like the Python editor.
///
/// All edits form **one undo step**, and nothing is touched (no undo entry, selection kept) if
/// the text is already clean. A read-only buffer is left alone.
pub fn prepare_for_save(buffer: &mut TextBuffer, rules: &dyn SaveRules) {
    if buffer.is_read_only() {
        return;
    }
    let (row, col) = buffer.cursor_line_col();
    buffer.transaction(|buf| {
        // Back to front: edits in a line do not move the start of the lines before it.
        for line in (0..buf.line_count()).rev() {
            if rules.already_in_git(line) {
                continue;
            }
            let start = buf.line_start(line);
            let end = buf.line_end(line);
            let mut keep = end;
            while keep > start && buf.char_at(keep - 1).is_some_and(is_whitespace) {
                keep -= 1;
            }
            if keep < end {
                buf.replace_range(keep..end, "");
            }
        }
        let len = buf.len_chars();
        if len > 0
            && buf.char_at(len - 1) != Some('\n')
            && !rules.already_in_git(buf.line_count() - 1)
        {
            buf.replace_range(len..len, "\n");
        }
        let target = buf.line_col_to_char(row, col);
        buf.set_cursor(target);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prepared(text: &str, cursor: usize) -> TextBuffer {
        let mut buf = TextBuffer::new(text);
        buf.set_cursor(cursor);
        prepare_for_save(&mut buf, &StripAll);
        buf
    }

    #[test]
    fn strips_trailing_whitespace_on_every_line() {
        let buf = prepared("a  \n\tb \t\n   \nc", 0);
        assert_eq!(buf.text(), "a\n\tb\n\nc\n");
    }

    #[test]
    fn appends_a_final_newline_only_when_missing() {
        assert_eq!(prepared("abc", 0).text(), "abc\n");
        assert_eq!(prepared("abc\n", 0).text(), "abc\n");
        assert_eq!(prepared("", 0).text(), "");
        assert_eq!(prepared("abc  ", 0).text(), "abc\n");
    }

    #[test]
    fn python_whitespace_includes_ascii_separators_and_nbsp() {
        assert_eq!(prepared("a\u{1f}\u{a0} \n", 0).text(), "a\n");
        assert!(is_whitespace('\u{85}'));
        assert!(!is_whitespace('x'));
    }

    #[test]
    fn cursor_keeps_its_row_and_col_and_is_clamped() {
        // Cursor at col 5 of "ab   " (inside the stripped part): clamped to col 2.
        let buf = prepared("ab   \nxy", 5);
        assert_eq!(buf.cursor_line_col(), (0, 2));
        // Cursor at the end of the last line stays there although a newline was appended.
        let buf = prepared("ab\nxy", 5);
        assert_eq!(buf.cursor_line_col(), (1, 2));
        // Rows below stripped lines keep their position.
        let buf = prepared("a  \nbcd  \nefg", 13);
        assert_eq!(buf.cursor_line_col(), (2, 3));
    }

    #[test]
    fn the_rewrite_is_one_undo_step_and_undo_restores_the_text() {
        let mut buf = prepared("a  \nb  \nc", 0);
        assert_eq!(buf.undo_depth(), 1);
        assert!(buf.undo());
        assert_eq!(buf.text(), "a  \nb  \nc");
    }

    #[test]
    fn a_clean_text_is_not_touched() {
        let mut buf = TextBuffer::new("a\nb\n");
        buf.select(0, 1);
        let revision = buf.revision();
        prepare_for_save(&mut buf, &StripAll);
        assert_eq!(buf.revision(), revision);
        assert_eq!(buf.undo_depth(), 0);
        assert!(buf.selection_range().is_some(), "selection is kept");
    }

    #[test]
    fn read_only_buffers_are_left_alone() {
        let mut buf = TextBuffer::with_read_only("a  ", true);
        prepare_for_save(&mut buf, &StripAll);
        assert_eq!(buf.text(), "a  ");
    }

    #[test]
    fn rules_can_protect_lines_and_the_final_newline() {
        struct Protect(Vec<usize>);
        impl SaveRules for Protect {
            fn already_in_git(&self, line: usize) -> bool {
                self.0.contains(&line)
            }
        }
        let mut buf = TextBuffer::new("a  \nb  \nc  ");
        prepare_for_save(&mut buf, &Protect(vec![0, 2]));
        // Lines 0 and 2 are untouched, and so is the missing final newline (line 2 is protected).
        assert_eq!(buf.text(), "a  \nb\nc  ");
        let mut buf = TextBuffer::new("a  \nb  ");
        prepare_for_save(&mut buf, &Protect(vec![0]));
        assert_eq!(buf.text(), "a  \nb\n");
    }
}
