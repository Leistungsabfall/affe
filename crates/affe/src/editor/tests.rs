//! Rendering and editing tests of [`EditorView`] driven through a `Ui` on a virtual terminal.

use igel::terminal::Backend;
use igel::{Key, KeyCode, Modifiers, Ui, WidgetId};

use super::EditorView;
use super::margins::{LINE_PREFIX_WIDTH, line_number_width};
use crate::clipboard::SharedClipboard;
use crate::file::testutil::TempDir;
use crate::testutil::Harness;
use crate::theme::affe_stylesheet;
use igel::widgets::MemoryClipboard;

fn test_clipboard() -> SharedClipboard {
    SharedClipboard::new(MemoryClipboard::new())
}

/// An editor on a virtual terminal. `width` and `height` are those of the *text area*: the
/// terminal is made wide enough for the margins of the initial text (line numbers, the 2-column
/// git prefix, the scrollbar and the minimap), so the geometry tests keep their numbers, and
/// [`rows`](Fixture::rows) and [`cell`](Fixture::cell) report positions inside the text area.
struct Fixture {
    h: Harness<Ui<()>>,
    id: WidgetId,
    /// Columns left of the text area.
    left: u16,
}

impl Fixture {
    fn new(text: &str, width: u16, height: u16) -> Fixture {
        Fixture::with(
            EditorView::new("test.txt", text, false, test_clipboard()),
            width,
            height,
        )
    }

    fn read_only(text: &str, width: u16, height: u16) -> Fixture {
        Fixture::with(
            EditorView::new("test.txt", text, true, test_clipboard()),
            width,
            height,
        )
    }

    fn with(editor: EditorView, width: u16, height: u16) -> Fixture {
        let left = line_number_width(editor.buffer().line_count()) + LINE_PREFIX_WIDTH;
        let mut ui = Ui::new();
        ui.set_stylesheet(affe_stylesheet());
        let id = ui.add(editor);
        ui.set_root(id);
        ui.focus(id);
        Fixture {
            h: Harness::new(ui, width + left + 2, height),
            id,
            left,
        }
    }

    /// Resizes the terminal so that the text area becomes `width` x `height`.
    fn resize(&mut self, width: u16, height: u16) {
        self.h.resize(width + self.left + 2, height);
    }

    /// The terminal cursor relative to the text area.
    fn cell(&self) -> Option<(u16, u16)> {
        self.h.tb.cursor().map(|(x, y)| (x - self.left, y))
    }

    fn editor(&self) -> &EditorView {
        self.h.app.get::<EditorView>(self.id).unwrap()
    }

    fn editor_mut(&mut self) -> &mut EditorView {
        self.h.app.get_mut::<EditorView>(self.id).unwrap()
    }

    fn text(&self) -> String {
        self.editor().buffer().text()
    }

    fn cursor(&self) -> (usize, usize) {
        self.editor().buffer().cursor_line_col()
    }

    /// The text area rows without trailing blanks (the margins cut off).
    fn rows(&self) -> Vec<String> {
        self.h
            .lines()
            .iter()
            .map(|line| line.chars().skip(usize::from(self.left)).collect())
            .collect()
    }
}

// ---- rendering snapshots ---------------------------------------------------------------------

#[test]
fn empty_buffer() {
    let f = Fixture::new("", 12, 3);
    insta::assert_snapshot!(f.h.snapshot());
}

#[test]
fn soft_wrapped_lines() {
    let f = Fixture::new("short\nabcdefghijklmnopqrstuvwxyz0123\nend", 10, 6);
    insta::assert_snapshot!(f.h.snapshot());
}

#[test]
fn wide_characters_at_the_wrap_boundary() {
    // Width 6: "abcde" leaves one cell, the wide 世 moves to the next row.
    let f = Fixture::new("abcde世界xy\n🐵🐵🐵🐵", 6, 5);
    insta::assert_snapshot!(f.h.snapshot());
}

#[test]
fn tabs_are_expanded() {
    let f = Fixture::new("\tx\na\tb\nabc\td", 12, 4);
    insta::assert_snapshot!(f.h.snapshot());
}

#[test]
fn scrolled_to_keep_the_cursor_visible() {
    let text: String = (1..=20).map(|i| format!("line {i}\n")).collect();
    let mut f = Fixture::new(&text, 12, 5);
    f.h.press_n(KeyCode::Down, 12);
    insta::assert_snapshot!(f.h.snapshot());
}

#[test]
fn read_only_view_shows_the_text_and_cursor() {
    let mut f = Fixture::read_only("keep me\nas is", 14, 3);
    f.h.type_text("zzz");
    f.h.press(KeyCode::Enter);
    f.h.press(KeyCode::Backspace);
    assert_eq!(f.text(), "keep me\nas is");
    insta::assert_snapshot!(f.h.snapshot());
}

#[test]
fn selection_is_drawn_reversed() {
    let mut f = Fixture::new("hello world", 14, 2);
    f.editor_mut().buffer_mut().select(2, 7);
    f.h.draw();
    insta::assert_snapshot!(f.h.snapshot());
}

// ---- margins ---------------------------------------------------------------------------------

/// `n` lines "line 1" .. "line n" without a final newline.
fn numbered_lines(n: usize) -> String {
    (1..=n)
        .map(|i| format!("line {i}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The style of the terminal cell `(x, y)`, as `(fg, bg)` hex strings.
fn colors(f: &Fixture, x: u16, y: u16) -> (Option<igel::Color>, Option<igel::Color>) {
    let style = f.h.tb.style_at(x, y);
    (style.fg, style.bg)
}

fn rgb(v: u8) -> Option<igel::Color> {
    Some(igel::Color::Rgb(v, v, v))
}

/// The terminal column of the scrollbar.
fn bar_x(f: &Fixture, width: u16) -> u16 {
    f.left + width
}

/// The rows of the scrollbar column drawn with the button style (`#888`).
fn thumb_rows(f: &Fixture, width: u16, height: u16) -> Vec<u16> {
    let x = bar_x(f, width);
    (0..height)
        .filter(|&y| f.h.tb.style_at(x, y).bg == rgb(0x88))
        .collect()
}

#[test]
fn line_numbers_of_a_short_document() {
    // Width 3: ' 1 '; the line with the cursor is highlighted; the rows below the document are
    // blank in the margin style.
    let f = Fixture::new("one\ntwo\nthree", 12, 5);
    insta::assert_snapshot!(f.h.snapshot());
}

#[test]
fn line_numbers_of_two_digit_documents() {
    // 10 lines: the margin is 4 wide, numbers right-justified (' 9 ' padded to ' ' + ' 9 ').
    let mut f = Fixture::new(&numbered_lines(12), 12, 12);
    f.h.press_n(KeyCode::Down, 9);
    insta::assert_snapshot!(f.h.snapshot());
}

#[test]
fn line_numbers_of_three_digit_documents() {
    let mut f = Fixture::new(&numbered_lines(100), 12, 5);
    f.h.press_n(KeyCode::Down, 99);
    insta::assert_snapshot!(f.h.snapshot());
}

#[test]
fn line_numbers_of_four_digit_documents() {
    let text = numbered_lines(1000);
    let mut f = Fixture::new(&text, 12, 4);
    let at = f.editor().buffer().line_start(998);
    f.editor_mut().buffer_mut().set_cursor(at);
    f.h.draw();
    // Four digits: 6 columns of line numbers and 2 of git prefix.
    assert_eq!(f.left, 8);
    insta::assert_snapshot!(f.h.snapshot());
}

#[test]
fn wrapped_continuation_rows_show_a_bold_arrow() {
    // The cursor is in the middle of a wrapped line: its first row is highlighted as the current
    // line, the continuation rows are not (and are bold).
    let mut f = Fixture::new("a\nabcdefghijklmnopqrstuv\nb", 10, 6);
    f.h.press(KeyCode::Down);
    f.h.press_n(KeyCode::Right, 12);
    insta::assert_snapshot!(f.h.snapshot());
    // A row of the line after the continuation shows its own number again.
    assert_eq!(f.rows()[4], "b");
}

#[test]
fn a_partly_scrolled_line_shows_its_number_on_the_top_row() {
    // Python's NumberedMargin compares with the displayed row above only, so the first displayed
    // row always carries a number, even when it continues a line scrolled out of view.
    let mut f = Fixture::new("abcdefghijklmnopq\nz", 4, 3);
    f.h.press(KeyCode::End); // the cursor goes to the 5th row of line 1: scrolled by 2 rows
    let lines = f.h.lines();
    // (Between the numbers and the text: the two blank columns of the git prefix.)
    assert_eq!(lines[0], " 1   ijkl");
    assert_eq!(lines[1], " ↳   mnop");
    assert_eq!(lines[2], " ↳   q");
}

#[test]
fn line_numbers_with_a_trailing_newline_and_wide_text() {
    // The empty line after the final newline is a line of its own and gets a number.
    let f = Fixture::new("a\n🐵🐵🐵\n", 6, 5);
    insta::assert_snapshot!(f.h.snapshot());
}

#[test]
fn the_text_wraps_at_the_width_left_by_the_margins() {
    // The terminal is 6 + 3 + 2 + 2 columns wide (text, line numbers, git prefix, scrollbar and
    // minimap): 6 left for the text.
    let f = Fixture::new("abcdefghij", 6, 3);
    assert_eq!(f.h.tb.size().unwrap().0, 13);
    assert_eq!(f.rows(), ["abcdef", "ghij", ""]);
    assert_eq!(f.h.lines()[1], " ↳   ghij");
}

#[test]
fn the_margin_widens_when_the_line_count_gains_a_digit() {
    // 9 lines: 3 columns of numbers and 6 of text, so "abcdef" fits one row. A 10th line makes
    // the margin 4 wide and the text 5: the line wraps.
    let mut f = Fixture::new(&["abcdef"; 9].join("\n"), 6, 20);
    assert_eq!(f.h.lines()[0], " 1   abcdef");
    f.h.press(KeyCode::End);
    f.h.press(KeyCode::Enter); // a new empty line 2
    let lines = f.h.lines();
    assert_eq!(lines[0], "  1   abcde");
    assert_eq!(lines[1], "  ↳   f");
}

#[test]
fn the_terminal_cursor_lands_after_the_margin() {
    let mut f = Fixture::new("abc\nxy", 10, 3);
    // 3 columns of line numbers and 2 of git prefix.
    assert_eq!(f.h.tb.cursor(), Some((5, 0)));
    f.h.press(KeyCode::End);
    assert_eq!(f.h.tb.cursor(), Some((8, 0)));
    f.h.press(KeyCode::Down);
    assert_eq!(f.h.tb.cursor(), Some((7, 1)));
    // A cursor after a full row is on the (virtual) next row, in the first text column.
    let mut f = Fixture::new("abcd", 4, 3);
    f.h.press(KeyCode::End);
    assert_eq!(f.h.tb.cursor(), Some((5, 1)));
    assert_eq!(f.h.lines()[1], " ↳");
}

#[test]
fn page_movement_uses_the_reduced_text_width() {
    // Text width 4: every 6-char line is 2 rows; a 5-row window fits 2 lines.
    let mut f = Fixture::new("abcdef\nabcdef\nabcdef\nabcdef", 4, 5);
    assert_eq!(f.h.tb.size().unwrap().0, 11);
    f.h.press(KeyCode::PageDown);
    assert_eq!(f.cursor(), (2, 0));
}

#[test]
fn the_editor_survives_a_terminal_narrower_than_its_margins() {
    for width in [0, 1, 2, 3, 4, 5] {
        let mut ui = Ui::<()>::new();
        ui.set_stylesheet(affe_stylesheet());
        let id = ui.add(EditorView::new(
            "t.txt",
            "abc\ndef",
            false,
            test_clipboard(),
        ));
        ui.set_root(id);
        ui.focus(id);
        let mut h = Harness::new(ui, width, 2);
        h.type_text("x");
        h.press(KeyCode::Down);
    }
}

#[test]
fn the_scrollbar_thumb_follows_the_scroll_position() {
    let height = 10;
    let mut f = Fixture::new(&numbered_lines(100), 12, height);
    let (track, thumb) = (rgb(0x44), rgb(0x88));
    // Top: 10 of 100 lines are visible -> one row at the top.
    assert_eq!(thumb_rows(&f, 12, height), [0]);
    assert_eq!(colors(&f, bar_x(&f, 12), 1).1, track);
    assert_eq!(colors(&f, bar_x(&f, 12), 0).1, thumb);
    // Middle: the cursor at line 50 scrolls so that it is at the bottom (top line 40).
    f.h.press_n(KeyCode::Down, 49);
    assert_eq!(thumb_rows(&f, 12, height), [4]);
    // End: the last line is visible, the thumb touches the bottom.
    f.h.press_n(KeyCode::Down, 50);
    assert_eq!(thumb_rows(&f, 12, height), [9]);
    // The scrollbar is a single column right of the text, followed by the one of the git
    // minimap; nothing is drawn further right.
    assert_eq!(f.h.tb.size().unwrap().0, bar_x(&f, 12) + 2);
}

#[test]
fn a_document_that_fits_has_a_full_height_thumb() {
    let f = Fixture::new("a\nb\nc", 8, 6);
    assert_eq!(thumb_rows(&f, 8, 6), [0, 1, 2, 3, 4, 5]);
    // Even the empty buffer (one empty line) fills the bar.
    let f = Fixture::new("", 8, 4);
    assert_eq!(thumb_rows(&f, 8, 4), [0, 1, 2, 3]);
}

#[test]
fn wrapped_rows_count_their_line_once_in_the_scrollbar() {
    // 30 lines of 2 rows each in a 10-row window: 5 lines visible -> int(10 * 5 / 30) = 1 row,
    // not the 3 that counting rows would give.
    let text = ["abcdef"; 30].join("\n");
    let f = Fixture::new(&text, 4, 10);
    assert_eq!(thumb_rows(&f, 4, 10), [0]);
}

#[test]
fn the_scrollbar_has_the_scrollbar_styles() {
    let f = Fixture::new(&numbered_lines(100), 12, 10);
    let x = bar_x(&f, 12);
    assert_eq!(colors(&f, x, 0), (rgb(0xcc), rgb(0x88)));
    assert_eq!(colors(&f, x, 5), (rgb(0xcc), rgb(0x44)));
}

// ---- cursor and scrolling --------------------------------------------------------------------

#[test]
fn terminal_cursor_follows_the_buffer_cursor() {
    let mut f = Fixture::new("ab世c\nxyz", 10, 3);
    assert_eq!(f.cell(), Some((0, 0)));
    f.h.press_n(KeyCode::Right, 2);
    assert_eq!(f.cell(), Some((2, 0))); // on the wide 世: its first cell
    f.h.press(KeyCode::Right);
    assert_eq!(f.cell(), Some((4, 0))); // after it
    f.h.press(KeyCode::Down);
    // The preferred column is the third grapheme: the end of "xyz".
    assert_eq!(f.cell(), Some((3, 1)));
}

#[test]
fn cursor_after_a_full_row_goes_to_the_next_row() {
    let mut f = Fixture::new("abcd", 4, 3);
    f.h.press(KeyCode::End);
    assert_eq!(f.cell(), Some((0, 1)));
    assert_eq!(f.rows()[0], "abcd");
}

#[test]
fn cursor_in_a_wrapped_line() {
    let mut f = Fixture::new("abcdefghij", 4, 4);
    f.h.press_n(KeyCode::Right, 6);
    assert_eq!(f.cell(), Some((2, 1)));
}

#[test]
fn typing_at_the_bottom_scrolls_a_wrapped_line() {
    let mut f = Fixture::new("", 5, 2);
    f.h.type_text("abcdefghijklm");
    assert_eq!(f.rows(), ["fghij", "klm"]);
    assert_eq!(f.cell(), Some((3, 1)));
}

#[test]
fn going_back_up_scrolls_up() {
    let text: String = (1..=10).map(|i| format!("{i}\n")).collect();
    let mut f = Fixture::new(&text, 5, 3);
    f.h.press_n(KeyCode::Down, 9);
    assert_eq!(f.rows(), ["8", "9", "10"]);
    f.h.press_n(KeyCode::Up, 9);
    assert_eq!(f.rows(), ["1", "2", "3"]);
}

#[test]
fn resizing_keeps_the_cursor_visible() {
    let mut f = Fixture::new("abcdefghijklmnopqrstuvwxyz", 30, 3);
    f.h.press(KeyCode::End);
    assert_eq!(f.cell(), Some((26, 0)));
    f.resize(8, 2);
    // 26 chars in rows of 8 are 4 rows; the cursor after the last char is on the last one.
    assert_eq!(f.rows(), ["qrstuvwx", "yz"]);
    assert_eq!(f.cell(), Some((2, 1)));
}

// ---- editing ---------------------------------------------------------------------------------

#[test]
fn typing_inserts_at_the_cursor() {
    let mut f = Fixture::new("", 20, 3);
    f.h.type_text("héllo 世界");
    assert_eq!(f.text(), "héllo 世界");
    f.h.press_n(KeyCode::Left, 2);
    f.h.type_text("X");
    assert_eq!(f.text(), "héllo X世界");
}

#[test]
fn backspace_and_delete_remove_one_grapheme() {
    let mut f = Fixture::new("ae\u{301}b", 20, 2);
    f.h.press_n(KeyCode::Right, 2);
    f.h.press(KeyCode::Backspace);
    assert_eq!(f.text(), "ab");
    f.h.press(KeyCode::Home);
    f.h.press(KeyCode::Delete);
    assert_eq!(f.text(), "b");
    f.h.press(KeyCode::Backspace); // at the start: nothing
    assert_eq!(f.text(), "b");
}

#[test]
fn backspace_joins_lines() {
    let mut f = Fixture::new("ab\ncd", 20, 3);
    f.h.press(KeyCode::Down);
    f.h.press(KeyCode::Home);
    f.h.press(KeyCode::Backspace);
    assert_eq!(f.text(), "abcd");
    assert_eq!(f.cursor(), (0, 2));
}

#[test]
fn enter_copies_the_indentation_of_the_current_line() {
    let mut f = Fixture::new("  \tfoo", 20, 4);
    f.h.press(KeyCode::End);
    f.h.press(KeyCode::Enter);
    assert_eq!(f.text(), "  \tfoo\n  \t");
    assert_eq!(f.cursor(), (1, 3));
    f.h.type_text("bar");
    assert_eq!(f.text(), "  \tfoo\n  \tbar");
    let mut f = Fixture::new("plain", 20, 3);
    f.h.press(KeyCode::Enter);
    assert_eq!(f.text(), "\nplain");
}

#[test]
fn arrows_move_and_keep_the_preferred_column() {
    let mut f = Fixture::new("abcdef\nab\nabcdef", 20, 4);
    f.h.press_n(KeyCode::Right, 5);
    f.h.press(KeyCode::Down);
    assert_eq!(f.cursor(), (1, 2));
    f.h.press(KeyCode::Down);
    assert_eq!(f.cursor(), (2, 5));
    f.h.press(KeyCode::Up);
    f.h.press(KeyCode::Up);
    assert_eq!(f.cursor(), (0, 5));
    f.h.press_n(KeyCode::Left, 5);
    f.h.press(KeyCode::Left); // at the document start
    assert_eq!(f.cursor(), (0, 0));
    f.h.press(KeyCode::Right);
    assert_eq!(f.cursor(), (0, 1));
}

#[test]
fn right_and_left_cross_line_boundaries() {
    let mut f = Fixture::new("ab\ncd", 20, 3);
    f.h.press_n(KeyCode::Right, 3);
    assert_eq!(f.cursor(), (1, 0));
    f.h.press(KeyCode::Left);
    assert_eq!(f.cursor(), (0, 2));
}

#[test]
fn home_and_end_use_the_logical_line() {
    // A wrapped line: Home/End jump to the start/end of the whole line, not of the row.
    let mut f = Fixture::new("abcdefghij\nxy", 4, 5);
    f.h.press_n(KeyCode::Right, 6);
    f.h.press(KeyCode::Home);
    assert_eq!(f.cursor(), (0, 0));
    f.h.press(KeyCode::End);
    assert_eq!(f.cursor(), (0, 10));
    f.h.press(KeyCode::Down);
    f.h.press(KeyCode::Home);
    assert_eq!(f.cursor(), (1, 0));
}

#[test]
fn page_down_and_up_move_by_the_window_height() {
    let text: String = (1..=30).map(|i| format!("l{i}\n")).collect();
    let mut f = Fixture::new(&text, 10, 6);
    f.h.press(KeyCode::PageDown);
    // Python: lines are added while the total stays below the window height (6) -> 5 lines.
    assert_eq!(f.cursor(), (5, 0));
    f.h.press(KeyCode::PageDown);
    assert_eq!(f.cursor(), (10, 0));
    f.h.press(KeyCode::PageUp);
    assert_eq!(f.cursor(), (5, 0));
    f.h.press(KeyCode::PageUp);
    f.h.press(KeyCode::PageUp);
    assert_eq!(f.cursor(), (0, 0));
    // The view follows the cursor.
    f.h.press_n(KeyCode::PageDown, 3);
    assert_eq!(f.cursor(), (15, 0));
    assert_eq!(f.rows()[5], "l16");
}

#[test]
fn page_down_at_the_end_stops_on_the_last_line() {
    let mut f = Fixture::new("a\nb\nc", 10, 10);
    f.h.press(KeyCode::PageDown);
    assert_eq!(f.cursor(), (2, 0));
}

#[test]
fn page_movement_counts_wrapped_rows() {
    // Each of the 4 lines is 2 rows tall at width 4; a 5-row window fits 2 lines (4 < 5).
    let mut f = Fixture::new("abcdef\nabcdef\nabcdef\nabcdef", 4, 5);
    f.h.press(KeyCode::PageDown);
    assert_eq!(f.cursor(), (2, 0));
}

#[test]
fn undo_and_redo() {
    let mut f = Fixture::new("", 20, 2);
    f.h.type_text("hello");
    f.h.press(KeyCode::Enter);
    f.h.type_text("x");
    f.h.ctrl('z');
    assert_eq!(f.text(), "hello\n");
    f.h.ctrl('z');
    assert_eq!(f.text(), "hello");
    f.h.ctrl('z');
    assert_eq!(f.text(), "");
    f.h.ctrl('y');
    f.h.ctrl('y');
    assert_eq!(f.text(), "hello\n");
}

#[test]
fn paste_normalizes_line_endings() {
    let mut f = Fixture::new("ab", 20, 5);
    f.h.press(KeyCode::Right);
    f.h.paste("1\r\n2\r3\n4");
    assert_eq!(f.text(), "a1\n2\n3\n4b");
    assert_eq!(f.cursor(), (3, 1));
}

#[test]
fn keys_the_editor_does_not_use_are_not_consumed() {
    let mut f = Fixture::new("x", 20, 2);
    // Esc and Ctrl+S belong to the application; Alt+x and F-keys are not text.
    for key in [
        Key::plain(KeyCode::Esc),
        Key::ctrl(KeyCode::Char('s')),
        Key::alt(KeyCode::Char('x')),
        Key::plain(KeyCode::F(7)),
    ] {
        f.h.key(key);
    }
    assert_eq!(f.text(), "x");
}

// ---- navigation and selection keys -----------------------------------------------------------

impl Fixture {
    fn shift(&mut self, code: KeyCode) {
        self.h.key(Key::shift(code));
    }

    fn ctrl(&mut self, c: char) {
        self.h.ctrl(c);
    }

    fn ctrl_key(&mut self, code: KeyCode) {
        self.h.key(Key::ctrl(code));
    }

    fn ctrl_shift(&mut self, code: KeyCode) {
        self.h
            .key(Key::new(code, Modifiers::CTRL | Modifiers::SHIFT));
    }

    /// The raw `(anchor, cursor)` of the selection state, in chars.
    fn selection(&self) -> Option<(usize, usize)> {
        let buffer = self.editor().buffer();
        buffer.selection_anchor().map(|a| (a, buffer.cursor()))
    }

    fn selected(&self) -> String {
        self.editor().buffer().selected_text().unwrap_or_default()
    }
}

#[test]
fn shift_arrows_select_and_arrows_collapse_the_selection() {
    let mut f = Fixture::new("abcd\nefg", 20, 3);
    f.h.press_n(KeyCode::Right, 2);
    f.shift(KeyCode::Right);
    f.shift(KeyCode::Right);
    assert_eq!((f.selected().as_str(), f.cursor()), ("cd", (0, 4)));
    f.shift(KeyCode::Left);
    assert_eq!(f.selected(), "c");
    f.shift(KeyCode::Left);
    assert_eq!(f.selection(), None); // back at the anchor
    f.shift(KeyCode::Left);
    f.shift(KeyCode::Left);
    assert_eq!(f.selected(), "ab");
    f.h.press(KeyCode::Right); // collapses to the end of the selection
    assert_eq!((f.selection(), f.cursor()), (None, (0, 2)));
    f.shift(KeyCode::Down);
    f.h.press(KeyCode::Left);
    assert_eq!((f.selection(), f.cursor()), (None, (0, 2)));
}

#[test]
fn up_and_down_exit_the_selection_and_move_from_the_cursor() {
    let mut f = Fixture::new("abcd\nefg\nhi", 20, 4);
    f.shift(KeyCode::Right);
    f.shift(KeyCode::Right);
    f.shift(KeyCode::Right);
    f.h.press(KeyCode::Down);
    assert_eq!((f.selection(), f.cursor()), (None, (1, 3)));
    f.shift(KeyCode::Up);
    f.h.press(KeyCode::Up);
    assert_eq!((f.selection(), f.cursor()), (None, (0, 3)));
}

#[test]
fn home_and_end_exit_the_selection() {
    let mut f = Fixture::new("hello world", 20, 2);
    f.ctrl_key(KeyCode::Right);
    f.shift(KeyCode::Right);
    assert!(f.selection().is_some());
    f.h.press(KeyCode::Home);
    assert_eq!((f.selection(), f.cursor()), (None, (0, 0)));
    f.shift(KeyCode::Right);
    f.h.press(KeyCode::End);
    assert_eq!((f.selection(), f.cursor()), (None, (0, 11)));
}

#[test]
fn shift_home_and_end_select_to_the_line_edges() {
    let mut f = Fixture::new("one two\nthree four", 20, 3);
    f.h.press_n(KeyCode::Right, 4);
    f.shift(KeyCode::End);
    assert_eq!((f.selected().as_str(), f.cursor()), ("two", (0, 7)));
    f.h.press(KeyCode::Home);
    f.h.press_n(KeyCode::Right, 4);
    f.shift(KeyCode::Home);
    assert_eq!((f.selected().as_str(), f.cursor()), ("one ", (0, 0)));
    // With a selection: re-anchor and extend over the whole first line / last line.
    f.shift(KeyCode::Down);
    f.shift(KeyCode::End);
    assert_eq!(f.selected(), "two\nthree four");
    f.shift(KeyCode::Home);
    assert_eq!(
        (f.selected().as_str(), f.cursor()),
        ("one two\nthree four", (0, 0))
    );
}

#[test]
fn ctrl_arrows_jump_over_words_and_extend_a_selection() {
    let mut f = Fixture::new("foo.bar baz", 20, 2);
    f.ctrl_key(KeyCode::Right);
    assert_eq!(f.cursor(), (0, 3));
    f.ctrl_key(KeyCode::Right);
    assert_eq!(f.cursor(), (0, 4));
    f.ctrl_key(KeyCode::Right);
    assert_eq!(f.cursor(), (0, 7));
    f.ctrl_key(KeyCode::Left);
    assert_eq!(f.cursor(), (0, 4));
    assert_eq!(f.selection(), None);
    // Extends an active selection.
    f.shift(KeyCode::Right);
    f.ctrl_key(KeyCode::Right);
    assert_eq!(f.selected(), "bar");
    f.ctrl_key(KeyCode::Left);
    f.ctrl_key(KeyCode::Left);
    assert_eq!(f.selected(), ".");
}

#[test]
fn ctrl_shift_arrows_select_by_words() {
    let mut f = Fixture::new("foo bar", 20, 2);
    f.ctrl_shift(KeyCode::Right);
    assert_eq!(f.selected(), "foo");
    f.ctrl_shift(KeyCode::Right);
    assert_eq!(f.selected(), "foo ");
    f.ctrl_shift(KeyCode::Left);
    f.ctrl_shift(KeyCode::Left);
    assert_eq!(f.selection(), None);
}

#[test]
fn ctrl_home_end_and_ctrl_page_keys_go_to_the_document_edges() {
    let text: String = (1..=30).map(|i| format!("l{i}\n")).collect();
    let mut f = Fixture::new(&text, 10, 6);
    f.h.press_n(KeyCode::Down, 3);
    f.shift(KeyCode::Right);
    f.ctrl_key(KeyCode::End);
    assert_eq!((f.selection(), f.cursor()), (None, (30, 0)));
    f.shift(KeyCode::Up);
    f.ctrl_key(KeyCode::Home);
    assert_eq!((f.selection(), f.cursor()), (None, (0, 0)));
    f.ctrl_key(KeyCode::PageDown);
    assert_eq!(f.cursor(), (30, 0));
    f.ctrl_key(KeyCode::PageUp);
    assert_eq!(f.cursor(), (0, 0));
    // The view follows.
    f.ctrl_key(KeyCode::End);
    assert_eq!(f.rows()[5], "");
    assert_eq!(f.rows()[4], "l30");
}

#[test]
fn page_keys_exit_the_selection_and_shift_pages_by_half() {
    let text: String = (1..=30).map(|i| format!("l{i}\n")).collect();
    let mut f = Fixture::new(&text, 10, 8);
    f.shift(KeyCode::Down);
    f.h.press(KeyCode::PageDown);
    // Lines are added from line 1 while the total stays below the 8 rows: 7 lines.
    assert_eq!((f.selection(), f.cursor()), (None, (8, 0)));
    f.shift(KeyCode::Right);
    f.h.press(KeyCode::PageUp);
    assert_eq!((f.selection(), f.cursor()), (None, (1, 0)));
    // Shift+PgDn: half of the 8 rows -> lines are added while below 4 -> 3 lines.
    f.h.key(Key::shift(KeyCode::PageDown));
    assert_eq!(f.cursor(), (4, 0));
    f.h.key(Key::shift(KeyCode::PageUp));
    assert_eq!(f.cursor(), (1, 0));
    // A selection is exited by the half-page keys as well.
    f.shift(KeyCode::Right);
    f.h.key(Key::shift(KeyCode::PageDown));
    assert_eq!(f.selection(), None);
}

#[test]
fn ctrl_a_selects_everything_and_ctrl_w_the_word() {
    let mut f = Fixture::new("foo bar\nbaz", 20, 3);
    f.ctrl('a');
    assert_eq!(
        (f.selected().as_str(), f.cursor()),
        ("foo bar\nbaz", (1, 3))
    );
    f.h.press(KeyCode::Home);
    f.h.press(KeyCode::Right);
    f.ctrl('w');
    assert_eq!((f.selected().as_str(), f.cursor()), ("baz", (1, 3)));
    // With the cursor after "baz" Python finds the word again and reselects it.
    f.ctrl('w');
    assert_eq!(f.selected(), "baz");
    // No word: nothing happens.
    let mut f = Fixture::new("   ", 20, 2);
    f.h.press(KeyCode::Right);
    f.ctrl('w');
    assert_eq!(f.selection(), None);
    // An empty buffer has nothing to select.
    let mut f = Fixture::new("", 20, 2);
    f.ctrl('a');
    assert_eq!(f.selection(), None);
}

#[test]
fn navigation_keeps_the_undo_and_redo_history() {
    let mut f = Fixture::new("", 20, 3);
    f.h.type_text("abc def");
    f.h.ctrl('z');
    assert!(f.editor().buffer().can_redo());
    let keys = [
        Key::plain(KeyCode::Left),
        Key::plain(KeyCode::Right),
        Key::plain(KeyCode::Up),
        Key::plain(KeyCode::Down),
        Key::plain(KeyCode::Home),
        Key::plain(KeyCode::End),
        Key::plain(KeyCode::PageUp),
        Key::plain(KeyCode::PageDown),
        Key::shift(KeyCode::Left),
        Key::shift(KeyCode::Right),
        Key::shift(KeyCode::Home),
        Key::shift(KeyCode::End),
        Key::shift(KeyCode::PageUp),
        Key::ctrl(KeyCode::Left),
        Key::ctrl(KeyCode::Right),
        Key::ctrl(KeyCode::Home),
        Key::ctrl(KeyCode::End),
        Key::ctrl(KeyCode::Char('a')),
        Key::ctrl(KeyCode::Char('w')),
    ];
    for key in keys {
        f.h.key(key);
        assert!(
            f.editor().buffer().can_redo(),
            "{key:?} cleared the redo stack"
        );
    }
    assert_eq!(f.text(), "");
    f.h.ctrl('y');
    assert_eq!(f.text(), "abc def");
}

#[test]
fn selection_counts_are_graphemes_and_lines() {
    let mut f = Fixture::new("ab\ncd\n世❤\u{fe0f}👍e\u{301}", 20, 4);
    assert_eq!(f.editor().selection_counts(), None);
    f.shift(KeyCode::Right);
    assert_eq!(f.editor().selection_counts(), Some((1, 1)));
    f.ctrl('a');
    // 2 + 1 + 2 + 1 + 4 graphemes (世, ❤️, 👍, é).
    assert_eq!(f.editor().selection_counts(), Some((10, 3)));
    f.h.press(KeyCode::Home);
    // An empty selection (Shift+Right at the end of the text) counts as nothing.
    f.ctrl_key(KeyCode::End);
    f.shift(KeyCode::Right);
    assert_eq!(f.selection().map(|(a, c)| a == c), Some(true));
    assert_eq!(f.editor().selection_counts(), None);
}

#[test]
fn selection_in_a_single_line() {
    let mut f = Fixture::new("hello world", 14, 2);
    f.ctrl_key(KeyCode::Right);
    f.h.press(KeyCode::Right);
    f.ctrl_shift(KeyCode::Right);
    insta::assert_snapshot!(f.h.snapshot());
}

#[test]
fn selection_across_lines_marks_the_selected_line_breaks() {
    let mut f = Fixture::new("first\n\nthird line\nfourth", 14, 5);
    f.h.press_n(KeyCode::Right, 3);
    f.shift(KeyCode::Down);
    f.shift(KeyCode::Down);
    insta::assert_snapshot!(f.h.snapshot());
}

#[test]
fn selection_in_a_wrapped_line() {
    let mut f = Fixture::new("abcdefghijklmnopqrstuvwxyz\nend", 10, 5);
    f.h.press_n(KeyCode::Right, 8);
    f.shift(KeyCode::End);
    f.shift(KeyCode::Right);
    insta::assert_snapshot!(f.h.snapshot());
}

#[test]
fn selection_with_wide_characters() {
    let mut f = Fixture::new("ab世界cd🐵e\nxyz", 8, 4);
    f.h.press_n(KeyCode::Right, 1);
    f.ctrl_shift(KeyCode::Right);
    f.shift(KeyCode::Down);
    insta::assert_snapshot!(f.h.snapshot());
}

// ---- unsaved detection and saving ------------------------------------------------------------

#[test]
fn unsaved_follows_the_text_not_the_edit_history() {
    let mut f = Fixture::new("abc", 20, 2);
    assert!(!f.editor().is_unsaved());
    f.h.type_text("d");
    assert!(f.editor().is_unsaved());
    f.h.press(KeyCode::Backspace); // back to the saved text by editing
    assert!(!f.editor().is_unsaved());
    f.h.type_text("d");
    assert!(f.editor().is_unsaved());
    f.h.ctrl('z'); // ... and by undo
    assert!(!f.editor().is_unsaved());
    f.h.ctrl('y');
    assert!(f.editor().is_unsaved());
}

#[test]
fn row_col_is_one_based_and_counts_chars() {
    let mut f = Fixture::new("a\ne\u{301}x", 20, 3);
    assert_eq!(f.editor().cursor_row_col(), (1, 1));
    f.h.press(KeyCode::Down);
    f.h.press(KeyCode::End);
    // "é" is two chars (like Python's code points): the cursor after "éx" is at col 4.
    assert_eq!(f.editor().cursor_row_col(), (2, 4));
}

fn saved_editor(dir: &TempDir, name: &str, text: &str, content: &str) -> Fixture {
    let path = dir.join(name);
    std::fs::write(&path, content).unwrap();
    Fixture::with(EditorView::new(path, text, false, test_clipboard()), 20, 5)
}

#[test]
fn save_round_trip() {
    let dir = TempDir::new();
    let mut f = saved_editor(&dir, "a.txt", "one  \ntwo", "one  \ntwo");
    f.h.press(KeyCode::Down);
    f.h.press(KeyCode::End);
    f.h.type_text("  ");
    assert!(f.editor().is_unsaved());
    let path = f.editor().path().to_path_buf();
    f.editor_mut().save(&super::save::StripAll).unwrap();
    // Trailing whitespace stripped, final newline added, the cursor stays on (row 1, col 3).
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "one\ntwo\n");
    assert_eq!(f.text(), "one\ntwo\n");
    assert_eq!(f.cursor(), (1, 3));
    assert!(!f.editor().is_unsaved());
    // Typing afterwards is unsaved again; saving again writes the new text.
    f.h.type_text("!");
    assert!(f.editor().is_unsaved());
    f.editor_mut().save(&super::save::StripAll).unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "one\ntwo!\n");
}

#[test]
fn save_writes_utf8_with_lf_endings() {
    let dir = TempDir::new();
    let mut f = saved_editor(&dir, "u.txt", "héllo 🐵\nx\n", "caf\u{e9}\r\n");
    f.editor_mut().save(&super::save::StripAll).unwrap();
    assert_eq!(
        std::fs::read(dir.join("u.txt")).unwrap(),
        "héllo 🐵\nx\n".as_bytes()
    );
}

#[cfg(unix)]
#[test]
fn save_keeps_inode_and_permissions() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let dir = TempDir::new();
    let mut f = saved_editor(&dir, "p.txt", "a", "a");
    let path = dir.join("p.txt");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
    let before = std::fs::metadata(&path).unwrap();
    f.h.type_text("b");
    f.editor_mut().save(&super::save::StripAll).unwrap();
    let after = std::fs::metadata(&path).unwrap();
    assert_eq!(before.ino(), after.ino());
    assert_eq!(after.permissions().mode() & 0o777, 0o640);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "ba\n");
}

#[test]
fn saving_a_read_only_file_does_nothing() {
    let dir = TempDir::new();
    let path = dir.join("ro.txt");
    std::fs::write(&path, "orig").unwrap();
    let mut f = Fixture::with(
        EditorView::new(&path, "orig", true, test_clipboard()),
        20,
        3,
    );
    f.editor_mut().save(&super::save::StripAll).unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "orig");
    assert!(!f.editor().is_unsaved());
}

#[test]
fn saving_a_new_file_creates_it() {
    let dir = TempDir::new();
    let path = dir.join("new.txt");
    let mut f = Fixture::with(EditorView::new(&path, "", false, test_clipboard()), 20, 3);
    f.h.type_text("hi");
    f.editor_mut().save(&super::save::StripAll).unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "hi\n");
}

#[test]
fn a_failed_save_keeps_the_text_unsaved() {
    let dir = TempDir::new();
    // The parent directory does not exist: the write fails.
    let path = dir.join("missing/dir/file.txt");
    let mut f = Fixture::with(EditorView::new(&path, "", false, test_clipboard()), 20, 3);
    f.h.type_text("hi");
    assert!(f.editor_mut().save(&super::save::StripAll).is_err());
    assert!(f.editor().is_unsaved());
}

// ---- editing commands ------------------------------------------------------------------------

impl Fixture {
    /// An editor for a file called `name` (it picks the comment markers).
    fn named(name: &str, text: &str) -> Fixture {
        Fixture::with(EditorView::new(name, text, false, test_clipboard()), 30, 8)
    }

    /// Puts the cursor at `(line, col)` (chars) without a selection.
    fn goto(&mut self, line: usize, col: usize) {
        let buffer = self.editor_mut().buffer_mut();
        buffer.clear_selection();
        let pos = buffer.line_col_to_char(line, col);
        buffer.set_cursor(pos);
        self.h.draw();
    }

    fn undo_depth(&self) -> usize {
        self.editor().buffer().undo_depth()
    }
}

#[test]
fn typing_brackets_and_quotes_pairs_and_types_over() {
    let mut f = Fixture::new("", 30, 3);
    f.h.type_text("foo(bar[1], \"x\") {");
    assert_eq!(f.text(), "foo(bar[1], \"x\") {}");
    assert_eq!(f.cursor(), (0, 18));
    f.h.press(KeyCode::Enter);
    f.h.type_text("'a'");
    assert_eq!(f.text(), "foo(bar[1], \"x\") {\n    'a'\n}");
    assert_eq!(f.cursor(), (1, 7));
}

#[test]
fn typing_over_a_selection_replaces_it_and_pairs_use_the_cursor_neighbours() {
    let mut f = Fixture::new("hello world", 30, 3);
    f.editor_mut().buffer_mut().select(0, 5);
    f.h.type_text("J");
    assert_eq!(f.text(), "J world");
    f.editor_mut().buffer_mut().select(2, 7);
    f.h.type_text("(");
    // The cursor sat at the end of the text, so the pair is inserted there (Python rule).
    assert_eq!(f.text(), "J ()");
}

#[test]
fn smart_enter_between_braces_splits_them() {
    let mut f = Fixture::new("    {}", 30, 5);
    f.h.press(KeyCode::End);
    f.h.press(KeyCode::Left);
    f.h.press(KeyCode::Enter);
    assert_eq!(f.text(), "    {\n        \n    }");
    assert_eq!(f.cursor(), (1, 8));
}

#[test]
fn smart_enter_with_a_selection_cuts_and_with_trailing_spaces_indents() {
    let mut f = Fixture::new("abc", 30, 3);
    f.h.press(KeyCode::Right);
    f.h.key(Key::shift(KeyCode::Right));
    f.h.key(Key::shift(KeyCode::Right));
    f.h.press(KeyCode::Enter);
    assert_eq!(f.text(), "a\n");
    assert_eq!(f.selection(), None);

    let mut f = Fixture::new("  ab   ", 30, 3);
    f.h.press(KeyCode::Home);
    f.h.press_n(KeyCode::Right, 4);
    f.h.press(KeyCode::Enter);
    assert_eq!(f.text(), "  ab\n     ");
}

#[test]
fn ctrl_n_opens_a_line_below_with_the_indentation() {
    let mut f = Fixture::new("    foo(bar)\nnext", 30, 4);
    f.goto(0, 6);
    f.ctrl('n');
    assert_eq!(f.text(), "    foo(bar)\n    \nnext");
    assert_eq!(f.cursor(), (1, 4));
}

#[test]
fn tab_inserts_four_spaces_and_shift_tab_snaps_back() {
    let mut f = Fixture::new("x", 30, 3);
    f.h.press(KeyCode::Tab);
    assert_eq!(f.text(), "    x");
    f.h.press(KeyCode::End);
    f.h.press(KeyCode::Tab);
    assert_eq!(f.text(), "    x    ");
    f.h.press(KeyCode::BackTab); // 4 spaces before the cursor
    assert_eq!(f.text(), "    x");
    f.goto(0, 6);
    f.h.press(KeyCode::Home);
    f.h.press_n(KeyCode::Right, 2);
    f.h.press(KeyCode::BackTab); // 2 spaces before the cursor: remove 2 % 4
    assert_eq!(f.text(), "  x");
    assert_eq!(f.cursor(), (0, 0));
}

#[test]
fn tab_and_shift_tab_with_a_selection_indent_and_unindent_the_lines() {
    let mut f = Fixture::new("a\nb\nc", 30, 4);
    f.h.key(Key::shift(KeyCode::Down));
    f.h.press(KeyCode::Tab);
    assert_eq!(f.text(), "    a\n    b\nc");
    assert_eq!(f.selection(), Some((0, 11)));
    f.h.press(KeyCode::BackTab);
    assert_eq!(f.text(), "a\nb\nc");
    assert_eq!(f.selection(), Some((0, 3)));
    // One undo step per command.
    assert_eq!(f.undo_depth(), 2);
    f.ctrl('z');
    assert_eq!(f.text(), "    a\n    b\nc");
    f.ctrl('z');
    assert_eq!(f.text(), "a\nb\nc");
    assert_eq!(
        f.selection(),
        Some((0, 2)),
        "the selection from before the first Tab"
    );
}

#[test]
fn shift_tab_behind_the_text_of_an_indented_line_removes_leading_spaces_requirement_10_5() {
    let mut f = Fixture::new("    a", 30, 3);
    f.h.press(KeyCode::End);
    f.h.press(KeyCode::BackTab);
    assert_eq!(f.text(), "a");
    assert_eq!(f.cursor(), (0, 1));
}

#[test]
fn backspace_snaps_on_blank_lines_and_removes_pairs() {
    let mut f = Fixture::new("x\n      ", 30, 3);
    f.h.press(KeyCode::Down);
    f.h.press(KeyCode::End);
    f.h.press(KeyCode::Backspace);
    assert_eq!(f.text(), "x\n    ");
    f.h.press(KeyCode::Backspace);
    assert_eq!(f.text(), "x\n");

    let mut f = Fixture::new("", 30, 3);
    f.h.type_text("f(");
    assert_eq!(f.text(), "f()");
    f.h.press(KeyCode::Backspace);
    assert_eq!(f.text(), "f");
}

#[test]
fn delete_and_backspace_with_a_selection_cut_it() {
    let mut f = Fixture::new("abcd", 30, 3);
    f.editor_mut().buffer_mut().select(1, 3);
    f.h.press(KeyCode::Delete);
    assert_eq!(f.text(), "ad");
    f.editor_mut().buffer_mut().select(0, 1);
    f.h.press(KeyCode::Backspace);
    assert_eq!(f.text(), "d");
}

#[test]
fn ctrl_up_and_down_move_lines_and_keep_the_selection() {
    let mut f = Fixture::new("a\nb\nc", 30, 4);
    f.ctrl_key(KeyCode::Down);
    assert_eq!(f.text(), "b\na\nc");
    assert_eq!(f.cursor(), (1, 0));
    f.ctrl_key(KeyCode::Down);
    f.ctrl_key(KeyCode::Down); // already last: nothing
    assert_eq!(f.text(), "b\nc\na");
    f.h.key(Key::shift(KeyCode::Up));
    f.ctrl_key(KeyCode::Up);
    assert_eq!(f.text(), "c\na\nb");
    assert!(f.selection().is_some());
    assert_eq!(f.undo_depth(), 3);
}

#[test]
fn ctrl_t_toggles_the_case_of_the_word_or_selection_and_undoes_in_one_step() {
    let mut f = Fixture::new("let value = 1", 30, 3);
    f.goto(0, 6);
    f.ctrl('t');
    assert_eq!(f.text(), "let VALUE = 1");
    assert_eq!(f.selected(), "VALUE");
    f.ctrl('t');
    assert_eq!(f.text(), "let value = 1");
    f.ctrl('z');
    assert_eq!(f.text(), "let VALUE = 1");
    f.ctrl('z');
    assert_eq!(f.text(), "let value = 1");
    assert_eq!(f.selection(), None);
}

/// A file called `name` with `text`; Ctrl+K is pressed on the first line.
fn commented(name: &str, text: &str) -> (String, (usize, usize)) {
    let mut f = Fixture::named(name, text);
    f.ctrl('k');
    (f.text(), f.cursor())
}

#[test]
fn ctrl_k_comments_by_file_type_and_moves_to_the_next_line() {
    for (name, expected) in [
        ("main.py", "# x = 1\ny"),
        ("app.js", "// x = 1\ny"),
        ("index.html", "<!-- x = 1 -->\ny"),
        ("style.css", "/* x = 1 */\ny"),
        ("page.php", "// x = 1\ny"),
        ("notes.txt", "# x = 1\ny"),
    ] {
        let (text, cursor) = commented(name, "x = 1\ny");
        assert_eq!(text, expected, "{name}");
        assert_eq!(cursor, (1, 0), "{name}");
    }
}

#[test]
fn php_comments_have_no_closing_suffix_requirement_10_1() {
    let (text, _) = commented("index.php", "echo 1;");
    assert_eq!(text, "// echo 1;");
}

#[test]
fn ctrl_slash_toggles_the_comment_from_the_decoded_key_requirement_10_2() {
    let mut f = Fixture::named("main.py", "a\nb");
    f.h.key(Key::ctrl(KeyCode::Char('/')));
    assert_eq!(f.text(), "# a\nb");
    assert_eq!(f.cursor(), (1, 0));
    f.goto(0, 0);
    f.h.key(Key::ctrl(KeyCode::Char('/')));
    assert_eq!(f.text(), "a\nb");

    // The raw byte 0x1f arrives from crossterm as Ctrl+7; the key decoder turns it (and the
    // kitty reports of Ctrl+/ and Ctrl+_) into the key the editor handles.
    use crossterm::event::{KeyCode as Ck, KeyEvent, KeyModifiers};
    for (code, mods) in [
        (Ck::Char('7'), KeyModifiers::CONTROL),
        (Ck::Char('/'), KeyModifiers::CONTROL),
        (Ck::Char('_'), KeyModifiers::CONTROL),
    ] {
        let key = igel::normalize_key(KeyEvent::new(code, mods)).expect("a key");
        f.goto(0, 0);
        f.h.key(key);
        assert_eq!(f.text(), "# a\nb", "{code:?}");
        f.h.key(Key::ctrl(KeyCode::Char('z')));
        assert_eq!(f.text(), "a\nb");
    }
}

#[test]
fn multi_line_toggle_detects_the_mode_per_line_requirement_10_6() {
    let mut f = Fixture::named("main.py", "# a\n    # b\n\n# c");
    f.h.ctrl('a');
    f.ctrl('k');
    assert_eq!(f.text(), "a\n    b\n\nc");
    assert_eq!(f.selection(), None);
    assert_eq!(f.undo_depth(), 1);
    f.ctrl('z');
    assert_eq!(f.text(), "# a\n    # b\n\n# c");
    assert_eq!(
        f.editor().buffer().selection_range(),
        Some(0..f.text().len())
    );
}

#[test]
fn undoing_a_comment_toggle_takes_one_step() {
    let mut f = Fixture::named("page.html", "a\nb\nc");
    f.h.key(Key::shift(KeyCode::Down));
    f.ctrl('k');
    assert_eq!(f.text(), "<!-- a -->\n<!-- b -->\nc");
    f.ctrl('z');
    assert_eq!(f.text(), "a\nb\nc");
    f.ctrl('y');
    assert_eq!(f.text(), "<!-- a -->\n<!-- b -->\nc");
    // Ctrl+K from an empty selection's line.
    let mut f = Fixture::named("a.rs", "x");
    f.ctrl('k');
    f.ctrl('z');
    assert_eq!(f.text(), "x");
    assert_eq!(f.cursor(), (0, 0));
}

#[test]
fn enter_tab_and_commands_end_typing_runs() {
    let mut f = Fixture::new("", 30, 3);
    f.h.type_text("ab");
    f.h.press(KeyCode::Enter);
    f.h.type_text("cd");
    f.h.press(KeyCode::Tab);
    assert_eq!(f.text(), "ab\ncd    ");
    assert_eq!(f.undo_depth(), 4);
    f.ctrl('z');
    f.ctrl('z');
    assert_eq!(f.text(), "ab\n");
    f.ctrl('z');
    assert_eq!(f.text(), "ab");
}

#[test]
fn read_only_buffers_ignore_every_editing_key() {
    let mut f = Fixture::read_only("  a\nb", 30, 4);
    f.h.type_text("(\"x");
    for key in [
        Key::plain(KeyCode::Enter),
        Key::plain(KeyCode::Tab),
        Key::plain(KeyCode::BackTab),
        Key::plain(KeyCode::Backspace),
        Key::plain(KeyCode::Delete),
        Key::ctrl(KeyCode::Char('n')),
        Key::ctrl(KeyCode::Char('t')),
        Key::ctrl(KeyCode::Char('k')),
        Key::ctrl(KeyCode::Char('/')),
        Key::ctrl(KeyCode::Up),
        Key::ctrl(KeyCode::Down),
    ] {
        f.h.key(key);
        assert_eq!(f.text(), "  a\nb", "{key}");
    }
    f.ctrl('a');
    for key in [
        Key::plain(KeyCode::Tab),
        Key::plain(KeyCode::BackTab),
        Key::ctrl(KeyCode::Char('k')),
        Key::ctrl(KeyCode::Char('t')),
    ] {
        f.h.key(key);
        assert_eq!(f.text(), "  a\nb", "{key} with a selection");
    }
    assert_eq!(f.undo_depth(), 0);
    assert!(!f.editor().is_unsaved());
}

#[test]
fn editing_session_snapshot() {
    let mut f = Fixture::named("main.rs", "");
    f.h.type_text("fn main() {");
    f.h.press(KeyCode::Enter);
    f.h.type_text("let v = [1, 2];");
    f.h.press(KeyCode::Enter);
    f.h.type_text("println!(\"{:?}\", v);");
    f.h.key(Key::shift(KeyCode::Up));
    f.ctrl('k');
    insta::assert_snapshot!(f.h.snapshot());
}

// ---- overlays --------------------------------------------------------------------------------

const GREEN: Option<igel::Color> = Some(igel::Color::Rgb(0x66, 0xff, 0x66));
const GREY: Option<igel::Color> = Some(igel::Color::Rgb(0x77, 0x77, 0x77));
const YELLOW: Option<igel::Color> = Some(igel::Color::Rgb(0xff, 0xdd, 0x00));

impl Fixture {
    /// The style of the cell `(x, y)` of the text area.
    fn style(&self, x: u16, y: u16) -> igel::Style {
        self.h.tb.style_at(self.left + x, y)
    }

    /// The columns of row `y` of the text area whose foreground is `fg`.
    fn columns_with_fg(&self, y: u16, fg: Option<igel::Color>, width: u16) -> Vec<u16> {
        (0..width).filter(|&x| self.style(x, y).fg == fg).collect()
    }
}

#[test]
fn whitespace_tabs_and_brackets_screen() {
    let text = "  lead\tx\ntrail   \na  b c\nf(x[1]) {}\n\t\t";
    let mut f = Fixture::new(text, 20, 6);
    // On the `[` of `f(x[1])`: it and its `]` are highlighted.
    f.goto(3, 3);
    insta::assert_snapshot!(f.h.snapshot());
}

#[test]
fn leading_trailing_and_multiple_spaces_are_grey_dots() {
    let mut f = Fixture::new("  a  b c   \n", 14, 2);
    f.goto(0, 11); // past the text: no word under the cursor
    assert_eq!(f.rows()[0].trim_end(), "··a··b c···");
    assert_eq!(f.columns_with_fg(0, GREY, 14), [0, 1, 3, 4, 8, 9, 10]);
    // A tab is `─` cells and a `►`, in the tab style too.
    let mut f = Fixture::new("a\tb", 14, 2);
    f.goto(0, 3);
    assert_eq!(f.rows()[0].trim_end(), "a──►b");
    assert_eq!(f.columns_with_fg(0, GREY, 14), [1, 2, 3]);
}

#[test]
fn the_period_replaces_the_middle_dot_when_the_locale_is_not_utf8() {
    let mut f = Fixture::new("  a  b \n", 12, 2);
    f.goto(0, 7);
    f.editor_mut().set_unicode_glyphs(false);
    f.h.draw();
    assert_eq!(f.rows()[0].trim_end(), "..a..b.");
}

#[test]
fn every_visible_occurrence_of_the_word_under_the_cursor_is_green() {
    let mut f = Fixture::new("foo bar foo\nfoobar foo_x foo", 30, 3);
    f.goto(0, 1); // inside the first `foo`
    assert_eq!(f.columns_with_fg(0, GREEN, 30), [0, 1, 2, 8, 9, 10]);
    assert_eq!(f.columns_with_fg(1, GREEN, 30), [13, 14, 15]);
    // Right behind the word the cursor is not on it any more: nothing is highlighted.
    f.goto(0, 3);
    assert!(f.columns_with_fg(0, GREEN, 30).is_empty());
    assert!(f.columns_with_fg(1, GREEN, 30).is_empty());
    // With a selection the word touching the cursor from the left counts.
    f.editor_mut().buffer_mut().select(0, 3);
    f.h.draw();
    assert_eq!(f.columns_with_fg(0, GREEN, 30), [0, 1, 2, 8, 9, 10]);
}

#[test]
fn matching_brackets_are_yellow_bold_on_dark() {
    let mut f = Fixture::new("f(x[1]) {}", 14, 2);
    f.goto(0, 3);
    let bracket = |f: &Fixture, x| {
        let s = f.style(x, 0);
        (s.fg, s.bg, s.bold)
    };
    let dark = Some(igel::Color::Rgb(0x33, 0x33, 0x33));
    assert_eq!(bracket(&f, 3), (YELLOW, dark, Some(true)));
    assert_eq!(bracket(&f, 5), (YELLOW, dark, Some(true)));
    assert_ne!(f.style(4, 0).fg, YELLOW);
    // Right behind the closing bracket the bracket before the cursor counts.
    f.goto(0, 7);
    assert_eq!(f.columns_with_fg(0, YELLOW, 14), [1, 6]);
    // A mismatch highlights nothing.
    let mut f = Fixture::new("(]", 5, 2);
    f.goto(0, 0);
    assert!(f.columns_with_fg(0, YELLOW, 5).is_empty());
}

#[test]
fn a_selected_space_is_a_reversed_grey_dot() {
    let mut f = Fixture::new("a  b\n", 8, 2);
    f.editor_mut().buffer_mut().select(0, 3);
    f.h.draw();
    let dot = f.style(1, 0);
    assert_eq!((dot.fg, dot.reverse), (GREY, Some(true)));
    assert_eq!(f.rows()[0].trim_end(), "a··b");
}

#[test]
fn a_selected_line_break_of_a_full_row_wraps_like_the_cursor() {
    // Python appends the `↲` to the line, so a full row pushes it to the next row.
    let mut f = Fixture::new("abcd\nxy\nz", 4, 5);
    f.editor_mut().buffer_mut().select(0, 8);
    f.h.draw();
    assert_eq!(f.rows()[..4], ["abcd", "↲", "xy↲", "z"]);
    insta::assert_snapshot!(f.h.snapshot());
}

#[test]
fn overlay_work_is_bounded_by_the_viewport_and_cached_between_frames() {
    // A 100,000-line document: only the rows on screen go through the overlays, and the
    // document-wide results are computed once per state.
    let text: String = (0..100_000).map(|i| format!("line {i} (x)\n")).collect();
    let mut f = Fixture::new(&text, 30, 10);
    f.ctrl_key(KeyCode::End);
    let before = f.editor().overlay_stats();
    assert!(before.lines_computed <= 3 * 10, "{before:?}");
    f.goto(50_000, 11); // on the `(` of `line 50000 (x)`
    let after_jump = f.editor().overlay_stats();
    assert!(after_jump.lines_computed - before.lines_computed <= 2 * 10);
    assert!(after_jump.bracket_chars_read - before.bracket_chars_read <= 10_001);
    // Redrawing without a change recomputes the lines but not the cached results.
    for _ in 0..5 {
        f.h.draw();
    }
    let idle = f.editor().overlay_stats();
    assert_eq!(idle.word_computations, after_jump.word_computations);
    assert_eq!(idle.bracket_computations, after_jump.bracket_computations);
    assert_eq!(idle.lines_computed - after_jump.lines_computed, 5 * 10);
    assert_eq!(f.columns_with_fg(0, YELLOW, 30), [11, 13]);
}

// ---- git: the diff prefix and the minimap ------------------------------------------------------

mod git {
    use super::*;
    use crate::git::{GitMarks, GitSnapshot, Mark};
    use igel::Color;

    fn report(f: &mut Fixture, marks: &[(usize, Mark)]) {
        let snapshot = GitSnapshot {
            revision: f.editor().buffer().revision(),
            marks: GitMarks::new(marks.to_vec()),
            repo: None,
        };
        assert!(f.editor_mut().apply_git(snapshot));
        f.h.draw();
    }

    fn fg(f: &Fixture, x: u16, y: u16) -> Option<Color> {
        f.h.tb.style_at(x, y).fg
    }

    const GREEN: Option<Color> = Some(Color::Rgb(0, 0xbb, 0));
    const AMBER: Option<Color> = Some(Color::Rgb(0xee, 0xaa, 0));
    const RED: Option<Color> = Some(Color::Rgb(0xcc, 0, 0));

    #[test]
    fn marks_are_drawn_in_the_prefix_between_the_line_numbers_and_the_text() {
        let mut f = Fixture::new("one\ntwo\nthree\nfour\nfive\nsix", 12, 7);
        // Without marks: two blank columns.
        assert_eq!(f.h.lines()[0], " 1   one");
        report(
            &mut f,
            &[
                (0, Mark::Deleted),
                (1, Mark::Added),
                (2, Mark::Modified),
                (3, Mark::Deleted),
            ],
        );
        let lines = f.h.lines();
        // The prefix starts after the 3 columns of line numbers.
        assert_eq!(lines[0], " 1 █ one"); // a deletion on line 0: the full block
        assert_eq!(lines[1], " 2 █ two");
        assert_eq!(lines[2], " 3 █ three");
        assert_eq!(lines[3], " 4 ▂ four"); // elsewhere: the low block
        assert_eq!(lines[4], " 5   five");
        assert_eq!((fg(&f, 3, 0), fg(&f, 3, 1)), (RED, GREEN));
        assert_eq!((fg(&f, 3, 2), fg(&f, 3, 3)), (AMBER, RED));
        // The second column of the prefix and unmarked rows keep the base style.
        let base = f.h.tb.style_at(f.left + 9, 0);
        assert_eq!(f.h.tb.style_at(4, 1).fg, base.fg);
        assert_eq!(f.h.tb.style_at(4, 1).bg, base.bg);
        assert_eq!(f.h.tb.style_at(3, 4).fg, base.fg);
        // The mark glyph sits on the editor's background, not on the terminal default.
        assert_eq!(f.h.tb.style_at(3, 1).bg, base.bg);
        insta::assert_snapshot!(f.h.snapshot());
    }

    #[test]
    fn a_marked_line_shows_its_mark_on_every_wrapped_row() {
        let mut f = Fixture::new("short\nabcdefghijklmnopqrstuv\nend", 10, 6);
        report(&mut f, &[(1, Mark::Added), (2, Mark::Deleted)]);
        let lines = f.h.lines();
        assert_eq!(lines[1], " 2 █ abcdefghij");
        assert_eq!(lines[2], " ↳ █ klmnopqrst");
        assert_eq!(lines[3], " ↳ █ uv");
        // A deletion on a line that does not wrap is the low block.
        assert_eq!(lines[4], " 3 ▂ end");
        assert_eq!((fg(&f, 3, 2), fg(&f, 3, 3)), (GREEN, GREEN));
        insta::assert_snapshot!(f.h.snapshot());
    }

    #[test]
    fn a_deletion_mark_on_a_wrapped_line_uses_the_full_block_on_continuation_rows() {
        let mut f = Fixture::new("abcdefghijklmnopq\nz", 10, 4);
        report(&mut f, &[(0, Mark::Deleted), (1, Mark::Deleted)]);
        let lines = f.h.lines();
        // Line 0 is always the full block; line 1 is a single row, the low block.
        assert_eq!(lines[0], " 1 █ abcdefghij");
        assert_eq!(lines[1], " ↳ █ klmnopq");
        assert_eq!(lines[2], " 2 ▂ z");
        let mut g = Fixture::new("a\nabcdefghijklmnopq\nz", 10, 5);
        report(&mut g, &[(1, Mark::Deleted)]);
        let lines = g.h.lines();
        assert_eq!(
            lines[1], " 2 ▂ abcdefghij",
            "the first row of a line below line 0"
        );
        assert_eq!(lines[2], " ↳ █ klmnopq", "a continuation row");
        assert_eq!(fg(&g, 3, 2), RED);
    }

    #[test]
    fn the_prefix_follows_the_scroll_position() {
        let mut f = Fixture::new(&numbered_lines(30), 12, 5);
        report(&mut f, &[(22, Mark::Modified)]);
        f.h.press_n(KeyCode::Down, 24); // the cursor on line 24: lines 20..=24 are shown
        let lines = f.h.lines();
        assert_eq!(lines[2], " 23 █ line 23");
        assert_eq!(lines[1], " 22   line 22");
    }

    #[test]
    fn marks_move_with_the_text_between_two_reports() {
        let mut f = Fixture::new("a\nb\nc\n", 8, 5);
        report(&mut f, &[(1, Mark::Modified)]);
        assert_eq!(f.h.lines()[1], " 2 █ b");
        f.editor_mut().buffer_mut().set_cursor(0);
        f.h.press(KeyCode::Enter); // a new line above: the mark moves down with "b"
        let lines = f.h.lines();
        assert_eq!(lines[1], " 2   a");
        assert_eq!(lines[2], " 3 █ b");
        // Deleting the marked line drops its mark.
        f.h.press(KeyCode::Down); // the cursor is on "b" now
        f.h.press(KeyCode::Home);
        f.h.key(Key::shift(KeyCode::Down));
        f.h.press(KeyCode::Delete);
        assert!(f.editor().git().marks().is_empty());
        assert!(!f.h.lines().iter().any(|l| l.contains('█')));
    }

    #[test]
    fn a_report_for_an_older_revision_is_moved_to_the_current_text() {
        let mut f = Fixture::new("a\nb\nc\n", 8, 5);
        let old_revision = f.editor().buffer().revision();
        f.editor_mut().buffer_mut().set_cursor(0);
        f.h.press(KeyCode::Enter);
        f.h.press(KeyCode::Enter); // two lines above
        let snapshot = GitSnapshot {
            revision: old_revision,
            marks: GitMarks::new(vec![(2, Mark::Added)]),
            repo: None,
        };
        assert!(f.editor_mut().apply_git(snapshot));
        f.h.draw();
        assert_eq!(f.editor().git().marks().as_slice(), [(4, Mark::Added)]);
        assert_eq!(f.h.lines()[4], " 5 █ c");
    }

    /// The minimap column: the terminal column right of the scrollbar.
    fn minimap(f: &Fixture, width: u16, height: u16) -> Vec<u16> {
        let x = bar_x(f, width) + 1;
        (0..height)
            .filter(|&y| f.h.tb.style_at(x, y).bg == Some(Color::Rgb(0x22, 0xaa, 0xee)))
            .collect()
    }

    #[test]
    fn the_minimap_lights_the_rows_of_marked_lines_when_the_document_fits() {
        let mut f = Fixture::new(&numbered_lines(8), 12, 10);
        report(
            &mut f,
            &[(1, Mark::Added), (4, Mark::Deleted), (7, Mark::Modified)],
        );
        assert_eq!(minimap(&f, 12, 10), [1, 4, 7]);
        // The inactive rows are dark grey (#444), and the column is right of the scrollbar.
        let x = bar_x(&f, 12) + 1;
        assert_eq!(f.h.tb.size().unwrap().0, x + 1);
        assert_eq!(f.h.tb.style_at(x, 0).bg, Some(Color::Rgb(0x44, 0x44, 0x44)));
        assert_eq!(f.h.tb.style_at(x, 9).bg, Some(Color::Rgb(0x44, 0x44, 0x44)));
        insta::assert_snapshot!(f.h.snapshot());
    }

    #[test]
    fn the_minimap_scales_marked_lines_to_the_window_when_the_document_is_longer() {
        let mut f = Fixture::new(&numbered_lines(100), 12, 10);
        report(
            &mut f,
            &[
                (0, Mark::Added),
                (50, Mark::Added),
                (55, Mark::Modified),
                (99, Mark::Deleted),
            ],
        );
        // int(i / 100 * 10): 0, 5, 5, 9.
        assert_eq!(minimap(&f, 12, 10), [0, 5, 9]);
        // The minimap shows the whole document, whatever is scrolled into view.
        f.h.press_n(KeyCode::Down, 60);
        assert_eq!(minimap(&f, 12, 10), [0, 5, 9]);
        insta::assert_snapshot!(f.h.snapshot());
    }

    #[test]
    fn without_marks_the_minimap_is_dark() {
        let f = Fixture::new(&numbered_lines(100), 12, 10);
        assert_eq!(minimap(&f, 12, 10), []);
        let x = bar_x(&f, 12) + 1;
        assert_eq!(f.h.tb.style_at(x, 3).bg, Some(Color::Rgb(0x44, 0x44, 0x44)));
    }

    #[test]
    fn the_editor_publishes_its_text_once_per_changed_revision() {
        use crate::background::Shared;
        let mut f = Fixture::new("a\n", 12, 3);
        let shared = Shared::new(igel::Rope::new());
        f.editor_mut()
            .attach_background(std::sync::Arc::clone(&shared));
        assert_eq!(shared.text().0.to_string(), "a\n", "published at once");
        f.h.type_text("xy");
        let (text, revision) = shared.text();
        assert_eq!(text.to_string(), "xya\n");
        assert_eq!(revision, f.editor().buffer().revision());
        // Undo is a change, too.
        f.h.ctrl('z');
        assert_eq!(shared.text().0.to_string(), f.editor().buffer().text());
    }
}
