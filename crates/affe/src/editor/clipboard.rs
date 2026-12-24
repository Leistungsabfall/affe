//! Ctrl+C, Ctrl+X, Ctrl+V and the bracketed paste (`handle_copy`, `handle_cut` and `handle_paste`
//! of `149165e:src/handlers/keys.py`; Requirements 22 and 10.3).
//!
//! The text goes through the [`SharedClipboard`](crate::clipboard::SharedClipboard) the editor was
//! created with: the system clipboard in the application, a `MemoryClipboard` in tests. Python
//! also lets these handlers work on the find and replace toolbars; those are `LineInput`s in the
//! Rust editor and get clones of the same handle from [`EditorView::clipboard`], so
//! nothing here depends on them.
//!
//! # Semantics
//!
//! - **Ctrl+C** with a non-empty selection copies it (the selection stays). Without one it copies
//!   the *whole current line including its line break* and leaves that line selected (from the
//!   start of the line to the start of the next one, so the status bar counts the break). An empty
//!   buffer and an empty line copy nothing and change nothing. It never edits and works on a
//!   read-only buffer.
//! - **Ctrl+X** with a non-empty selection cuts it. Without one, on an empty line it puts `"\n"`
//!   on the clipboard and deletes one character (the line break; at the very end of the text
//!   there is nothing to delete, but the clipboard still gets `"\n"`, as in Python), otherwise it
//!   cuts the whole line including its line break. An empty buffer does nothing. Each cut is one
//!   undo step. A read-only buffer is left alone *and* the clipboard is not touched.
//! - **Ctrl+V** replaces the selection (or inserts at the cursor) with the clipboard text as one
//!   undo step. An empty clipboard still removes the selection (Python cuts it first); an
//!   unreadable clipboard (`None`) changes nothing.
//! - **Bracketed paste** does the same with the pasted text. Both normalize `\r\n` and a lone `\r`
//!   to `\n`. Python only normalized the bracketed paste, and a clipboard with a lone `\r` put a
//!   raw CR into the buffer; Property 19 asks for the normalization in both.
//!
//! # Requirement 10.3: the last line without a newline
//!
//! Python made Ctrl+C on the last line of a text without a trailing newline *insert* a newline
//! into the buffer. Here the clipboard gets `line + "\n"` and the text is untouched. The line is
//! then shown selected *without* the line break that does not exist: from the start of the line to
//! its end, the cursor at the end of the line (Python's selection ended after the inserted
//! newline, at the end of the text).

use igel::widgets::ClipboardProvider;

use super::EditorView;
use crate::file::normalize_newlines;

impl EditorView {
    /// A handle to the clipboard the editor uses, for the text inputs of the toolbars.
    pub fn clipboard(&self) -> crate::clipboard::SharedClipboard {
        self.clipboard.clone()
    }

    /// Ctrl+C.
    pub(super) fn copy(&mut self) {
        if self.buffer.is_empty() {
            return;
        }
        if let Some(text) = self.buffer.selected_text() {
            self.clipboard.set_text(&text);
            return;
        }
        let (line, _) = self.buffer.cursor_line_col();
        if self.buffer.line_len(line) == 0 {
            return;
        }
        let start = self.buffer.line_start(line);
        let end = self.buffer.line_end(line);
        let mut text = self.buffer.slice(start..end);
        text.push('\n');
        // The selection ends after the line break; the last line has none (Requirement 10.3).
        let select_to = (end + 1).min(self.buffer.len_chars());
        self.buffer.select(start, select_to);
        self.clipboard.set_text(&text);
    }

    /// Ctrl+X.
    pub(super) fn cut(&mut self) {
        if self.buffer.is_read_only() || self.buffer.is_empty() {
            return;
        }
        if let Some(text) = self.buffer.selected_text() {
            self.buffer.delete_selection();
            self.clipboard.set_text(&text);
            return;
        }
        self.buffer.clear_selection();
        let (line, _) = self.buffer.cursor_line_col();
        if self.buffer.line_len(line) == 0 {
            self.clipboard.set_text("\n");
            self.buffer.delete_forward(1);
            return;
        }
        let start = self.buffer.line_start(line);
        let end = (self.buffer.line_end(line) + 1).min(self.buffer.len_chars());
        let text = self.buffer.slice(start..end);
        self.buffer.delete_range(start..end);
        self.clipboard.set_text(&text);
    }

    /// Ctrl+V.
    pub(super) fn paste(&mut self) {
        if self.buffer.is_read_only() {
            return;
        }
        if let Some(text) = self.clipboard.text() {
            self.buffer.replace_selection(&normalize_newlines(&text));
        }
    }

    /// A bracketed paste of the terminal.
    pub(super) fn paste_text(&mut self, text: &str) {
        if !self.buffer.is_read_only() {
            self.buffer.replace_selection(&normalize_newlines(text));
        }
    }
}

#[cfg(test)]
mod tests {
    use igel::widgets::{ClipboardProvider, MemoryClipboard};
    use igel::{Key, KeyCode};
    use proptest::prelude::*;

    use super::*;
    use crate::clipboard::SharedClipboard;

    /// An editor on a memory clipboard holding `"previous"`.
    struct Ed {
        view: EditorView,
        clip: MemoryClipboard,
    }

    impl Ed {
        fn new(text: &str, cursor: usize) -> Ed {
            Ed::with(text, cursor, false)
        }

        fn with(text: &str, cursor: usize, read_only: bool) -> Ed {
            let mut clip = MemoryClipboard::new();
            clip.set_text("previous");
            let mut view =
                EditorView::new("t.txt", text, read_only, SharedClipboard::new(clip.clone()));
            view.buffer.set_cursor(cursor);
            Ed { view, clip }
        }

        fn key(&mut self, key: Key) -> &mut Ed {
            self.view.handle_key(key);
            self
        }

        fn shift(&mut self, code: KeyCode) -> &mut Ed {
            self.key(Key::shift(code))
        }

        fn copy(&mut self) -> &mut Ed {
            self.key(Key::ctrl(KeyCode::Char('c')))
        }

        fn cut(&mut self) -> &mut Ed {
            self.key(Key::ctrl(KeyCode::Char('x')))
        }

        fn paste(&mut self) -> &mut Ed {
            self.key(Key::ctrl(KeyCode::Char('v')))
        }

        fn text(&self) -> String {
            self.view.buffer.text()
        }

        fn cursor(&self) -> usize {
            self.view.buffer.cursor()
        }

        fn clip(&self) -> String {
            self.clip.contents()
        }

        fn selected(&self) -> Option<String> {
            self.view.buffer.selected_text()
        }
    }

    /// (text, cursor, shift keys, text after, cursor after, clipboard)
    type CutCase<'a> = (&'a str, usize, &'a [KeyCode], &'a str, usize, &'a str);

    const DOC: &str = "ab\ncdef\nghi";

    /// Moves the cursor of the shift-selection like the Python tests.
    fn select(ed: &mut Ed, keys: &[KeyCode]) {
        for &k in keys {
            ed.shift(k);
        }
    }

    // ---- Ctrl+X (test_handle_cut) --------------------------------------------------------------

    #[test]
    fn cut_cases_of_the_python_tests() {
        use KeyCode::{Down, Left, Right, Up};
        // (text, cursor, shift keys, text after, cursor after, clipboard)
        let cases: &[CutCase] = &[
            ("a", 0, &[], "", 0, "a"),
            ("a", 1, &[], "", 0, "a"),
            (DOC, 1, &[Right], "a\ncdef\nghi", 1, "b"),
            (DOC, 1, &[Down], "adef\nghi", 1, "b\nc"),
            (DOC, 3, &[Left], "abcdef\nghi", 2, "\n"),
            (DOC, 10, &[Up], "ab\ncdi", 5, "ef\ngh"),
            (DOC, 10, &[Up, Left], "ab\nci", 4, "def\ngh"),
            ("\nb", 0, &[], "b", 0, "\n"),
            ("a\n", 2, &[], "a\n", 2, "\n"),
            ("a\nb", 0, &[], "b", 0, "a\n"),
            ("a\nb", 1, &[], "b", 0, "a\n"),
            ("a\nb", 2, &[], "a\n", 2, "b"),
            ("a\nb", 3, &[], "a\n", 2, "b"),
        ];
        for &(text, cursor, keys, after, cursor_after, clip) in cases {
            let mut ed = Ed::new(text, cursor);
            select(&mut ed, keys);
            ed.cut();
            let case = format!("{text:?} at {cursor} with {keys:?}");
            assert_eq!(ed.text(), after, "{case}");
            assert_eq!(ed.cursor(), cursor_after, "{case}");
            assert_eq!(ed.clip(), clip, "{case}");
            assert!(ed.view.buffer.selection_anchor().is_none(), "{case}");
        }
    }

    #[test]
    fn cut_in_an_empty_buffer_does_nothing() {
        let mut ed = Ed::new("", 0);
        ed.cut();
        assert_eq!((ed.text().as_str(), ed.clip().as_str()), ("", "previous"));
        assert_eq!(ed.view.buffer.undo_depth(), 0);
    }

    #[test]
    fn cut_removes_wide_and_emoji_text_whole() {
        let mut ed = Ed::new("🐵 日本\n🐵🐵\nz", 1);
        ed.cut();
        assert_eq!(
            (ed.text().as_str(), ed.clip().as_str()),
            ("🐵🐵\nz", "🐵 日本\n")
        );
        ed.cut();
        assert_eq!((ed.text().as_str(), ed.clip().as_str()), ("z", "🐵🐵\n"));
        assert_eq!(ed.cursor(), 0);
    }

    #[test]
    fn cut_is_one_undo_step_that_restores_text_and_cursor() {
        for (text, cursor, select_right) in [("one\ntwo\nthree", 5, false), ("one\ntwo", 1, true)] {
            let mut ed = Ed::new(text, cursor);
            if select_right {
                select(&mut ed, &[KeyCode::Right, KeyCode::Right]);
            }
            ed.cut();
            assert_eq!(ed.view.buffer.undo_depth(), 1);
            ed.key(Key::ctrl(KeyCode::Char('z')));
            assert_eq!(ed.text(), text);
            assert_eq!(ed.view.buffer.undo_depth(), 0);
        }
    }

    // ---- Ctrl+C (test_handle_copy) -------------------------------------------------------------

    #[test]
    fn copy_cases_with_a_selection_keep_the_selection() {
        use KeyCode::{Down, Left, Right, Up};
        // (cursor, shift keys, cursor after, clipboard)
        let cases: &[(usize, &[KeyCode], usize, &str)] = &[
            (1, &[Right], 2, "b"),
            (1, &[Down], 4, "b\nc"),
            (3, &[Left], 2, "\n"),
            (10, &[Up], 5, "ef\ngh"),
            (10, &[Up, Left], 4, "def\ngh"),
        ];
        for &(cursor, keys, cursor_after, clip) in cases {
            let mut ed = Ed::new(DOC, cursor);
            select(&mut ed, keys);
            ed.copy();
            let case = format!("{cursor} with {keys:?}");
            assert_eq!(ed.text(), DOC, "{case}");
            assert_eq!(ed.cursor(), cursor_after, "{case}");
            assert_eq!(ed.selected().as_deref(), Some(clip), "{case}");
            assert_eq!(ed.clip(), clip, "{case}");
            assert_eq!(ed.view.buffer.undo_depth(), 0, "{case}");
        }
    }

    #[test]
    fn copy_selects_a_single_character_with_shift_in_a_one_char_buffer() {
        let mut ed = Ed::new("a", 0);
        ed.shift(KeyCode::Right).copy();
        assert_eq!((ed.cursor(), ed.clip().as_str()), (1, "a"));
        assert_eq!(ed.selected().as_deref(), Some("a"));
        let mut ed = Ed::new("a", 1);
        ed.shift(KeyCode::Left).copy();
        assert_eq!((ed.cursor(), ed.clip().as_str()), (0, "a"));
        assert_eq!(ed.selected().as_deref(), Some("a"));
    }

    #[test]
    fn copy_without_selection_copies_the_whole_line_and_selects_it() {
        let mut ed = Ed::new("a\nb", 0);
        ed.copy();
        assert_eq!(ed.text(), "a\nb");
        assert_eq!(ed.cursor(), 2);
        assert_eq!(ed.view.buffer.selection_anchor(), Some(0));
        assert_eq!(ed.clip(), "a\n");
        // From the middle of a longer line: the whole line, not the rest of it.
        let mut ed = Ed::new("first\nsecond line\nthird", 9);
        ed.copy();
        assert_eq!(ed.clip(), "second line\n");
        assert_eq!(ed.selected().as_deref(), Some("second line\n"));
        assert_eq!(ed.view.buffer.undo_depth(), 0);
    }

    #[test]
    fn copy_of_an_empty_buffer_or_an_empty_line_does_nothing() {
        let mut ed = Ed::new("", 0);
        ed.copy();
        assert_eq!(ed.clip(), "previous");
        let mut ed = Ed::new("abc\n\ndef", 4);
        ed.copy();
        assert_eq!((ed.text().as_str(), ed.cursor()), ("abc\n\ndef", 4));
        assert_eq!(ed.clip(), "previous");
        assert!(ed.view.buffer.selection_anchor().is_none());
    }

    #[test]
    fn requirement_10_3_copy_on_the_last_line_without_newline_does_not_edit_the_buffer() {
        for (text, cursor) in [
            ("a", 0),
            ("a", 1),
            ("x\nlast", 2),
            ("x\nlast", 6),
            ("x\nlast", 4),
        ] {
            let mut ed = Ed::new(text, cursor);
            let revision = ed.view.buffer.revision();
            ed.copy();
            let line = text.rsplit('\n').next().unwrap();
            assert_eq!(ed.clip(), format!("{line}\n"), "{text:?} at {cursor}");
            assert_eq!(ed.text(), text);
            assert_eq!(
                ed.view.buffer.revision(),
                revision,
                "the buffer was not edited"
            );
            assert!(!ed.view.is_unsaved());
            // The line (without the newline it does not have) is shown selected, cursor at the end.
            assert_eq!(ed.selected().as_deref(), Some(line));
            assert_eq!(ed.cursor(), text.chars().count());
        }
    }

    #[test]
    fn copy_works_on_a_read_only_buffer_but_cut_and_paste_do_not() {
        let mut ed = Ed::with("one\ntwo", 0, true);
        ed.copy();
        assert_eq!(ed.clip(), "one\n");
        ed.clip.clone().set_text("keep");
        ed.cut();
        ed.paste();
        ed.view.handle_paste("pasted");
        assert_eq!(
            (ed.text().as_str(), ed.clip().as_str()),
            ("one\ntwo", "keep")
        );
    }

    // ---- Ctrl+V and the bracketed paste (test_handle_paste) ------------------------------------

    #[test]
    fn paste_replaces_the_selection_or_inserts_at_the_cursor() {
        let mut ed = Ed::new("abc", 1);
        ed.clip.clone().set_text("XY");
        ed.shift(KeyCode::Right).paste();
        assert_eq!((ed.text().as_str(), ed.cursor()), ("aXYc", 3));
        assert!(ed.view.buffer.selection_anchor().is_none());
        ed.paste();
        assert_eq!((ed.text().as_str(), ed.cursor()), ("aXYXYc", 5));
    }

    #[test]
    fn paste_of_an_empty_clipboard_still_removes_the_selection() {
        let mut ed = Ed::new("abc", 1);
        ed.clip.clone().set_text("");
        ed.shift(KeyCode::Right).paste();
        assert_eq!(ed.text(), "ac");
        ed.paste();
        assert_eq!(ed.text(), "ac");
    }

    #[test]
    fn paste_normalizes_line_endings_of_the_clipboard() {
        let mut ed = Ed::new("", 0);
        ed.clip.clone().set_text("1\r\n2\r3\n4");
        ed.paste();
        assert_eq!(ed.text(), "1\n2\n3\n4");
    }

    #[test]
    fn bracketed_paste_cases_of_the_python_tests() {
        let mut ed = Ed::new("abc", 1);
        ed.shift(KeyCode::Right);
        ed.view.handle_paste("d");
        assert_eq!(ed.text(), "adc");
        assert!(ed.view.buffer.selection_anchor().is_none());
        for pasted in ["1\r2", "1\r\n2", "1\n2"] {
            let mut ed = Ed::new("abc", 0);
            ed.view.handle_paste(pasted);
            assert_eq!(ed.text(), "1\n2abc", "{pasted:?}");
            assert_eq!(ed.cursor(), 3);
        }
        // The clipboard is not involved.
        assert_eq!(ed.clip(), "previous");
    }

    #[test]
    fn paste_is_one_undo_step() {
        let mut ed = Ed::new("abc", 1);
        ed.clip.clone().set_text("one\ntwo");
        ed.shift(KeyCode::Right).paste();
        assert_eq!(ed.view.buffer.undo_depth(), 1);
        ed.key(Key::ctrl(KeyCode::Char('z')));
        assert_eq!(ed.text(), "abc");
        ed.view.handle_paste("x\ry");
        assert_eq!(ed.view.buffer.undo_depth(), 1);
    }

    #[test]
    fn cut_and_paste_move_a_line() {
        let mut ed = Ed::new("one\ntwo\nthree\n", 0);
        ed.cut(); // "one\n"
        ed.key(Key::plain(KeyCode::Down)).paste();
        assert_eq!(ed.text(), "two\none\nthree\n");
    }

    #[test]
    fn the_clipboard_handle_is_shared_with_the_editor() {
        let mut ed = Ed::new("abc", 0);
        let mut handle = ed.view.clipboard();
        handle.set_text("from outside");
        ed.paste();
        assert_eq!(ed.text(), "from outsideabc");
        ed.cut();
        assert_eq!(handle.text().as_deref(), Some("from outsideabc"));
    }

    // ---- properties 17 to 19 -------------------------------------------------------------------

    fn doc_and_range() -> impl Strategy<Value = (String, usize, usize)> {
        "[ab\n🐵é]{0,14}".prop_flat_map(|text| {
            let n = text.chars().count();
            (Just(text), 0..=n, 0..=n)
        })
    }

    fn char_slice(text: &str, from: usize, to: usize) -> String {
        text.chars().skip(from).take(to - from).collect()
    }

    proptest! {
        /// **Validates: Requirements 22.1**
        #[test]
        fn property_17_cut_removes_exactly_the_selection((text, a, b) in doc_and_range()) {
            prop_assume!(a != b);
            let (lo, hi) = (a.min(b), a.max(b));
            let mut ed = Ed::new(&text, a);
            ed.view.buffer.select(a, b);
            ed.cut();
            let expected = format!("{}{}", char_slice(&text, 0, lo), char_slice(&text, hi, text.chars().count()));
            prop_assert_eq!(ed.text(), expected);
            prop_assert_eq!(ed.clip(), char_slice(&text, lo, hi));
        }

        /// **Validates: Requirements 22.4, 22.5**
        #[test]
        fn property_18_copy_leaves_the_text_unchanged((text, a, b) in doc_and_range()) {
            let mut ed = Ed::new(&text, a);
            if a != b {
                ed.view.buffer.select(a, b);
            }
            ed.copy();
            prop_assert_eq!(ed.text(), text.clone());
            let clip = ed.clip();
            if a != b {
                prop_assert_eq!(clip, char_slice(&text, a.min(b), a.max(b)));
            } else if clip != "previous" {
                // A whole line, with the line break the last line may lack.
                prop_assert!(clip.ends_with('\n'));
                let line = clip.trim_end_matches('\n');
                prop_assert!(text.lines().any(|l| l == line) || text.split('\n').any(|l| l == line));
            }
        }

        /// **Validates: Requirements 22.6, 22.7**
        #[test]
        fn property_19_paste_inserts_exactly_the_clipboard(
            (text, a, b) in doc_and_range(),
            clip in "[xy\r\n]{0,6}",
        ) {
            let mut ed = Ed::new(&text, a);
            ed.clip.clone().set_text(&clip);
            if a != b {
                ed.view.buffer.select(a, b);
            }
            let (lo, hi) = (a.min(b), a.max(b));
            let normalized = clip.replace("\r\n", "\n").replace('\r', "\n");
            let expected = format!(
                "{}{}{}",
                char_slice(&text, 0, lo),
                normalized,
                char_slice(&text, hi, text.chars().count())
            );
            ed.paste();
            prop_assert_eq!(ed.text(), expected.clone());
            // The bracketed paste gives the same result.
            let mut ed = Ed::new(&text, a);
            if a != b {
                ed.view.buffer.select(a, b);
            }
            ed.view.handle_paste(&clip);
            prop_assert_eq!(ed.text(), expected);
        }
    }
}
