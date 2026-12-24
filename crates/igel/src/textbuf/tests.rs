use proptest::prelude::*;

use super::*;
use crate::text::graphemes;

const FLAG_AR: &str = "\u{1F1E6}\u{1F1F7}";
const FLAG_DE: &str = "\u{1F1E9}\u{1F1EA}";
const FAMILY: &str = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{200D}\u{1F466}";

/// A buffer holding `text` with the cursor at the end of the document.
fn buf_at_end(text: &str) -> TextBuffer {
    let mut b = TextBuffer::new(text);
    b.move_doc_end();
    b
}

/// Types `s` one char at a time.
fn type_str(b: &mut TextBuffer, s: &str) {
    for c in s.chars() {
        assert!(b.type_char(c));
    }
}

fn undo_all(b: &mut TextBuffer) {
    while b.undo() {}
}

fn redo_all(b: &mut TextBuffer) {
    while b.redo() {}
}

// ----- cursor movement over emoji (ported from 149165e:test/test_emoji_width.py) -----------------------

#[test]
fn right_at_end_of_flag_lines_does_not_move_cursor() {
    // Python: Buffer(document=Document('🇦🇷\n🇩🇪\n')), cursor at the end.
    let text = format!("{FLAG_AR}\n{FLAG_DE}\n");
    let mut b = buf_at_end(&text);
    assert_eq!(b.cursor_line_col(), (2, 0));
    let end = b.cursor();
    assert_eq!(end, b.len_chars());
    for _ in 0..2 {
        assert!(!b.move_right());
        assert_eq!(b.cursor(), end);
        assert_eq!(b.cursor_line_col(), (2, 0));
    }
}

#[test]
fn flags_move_as_one_grapheme() {
    let text = format!("{FLAG_AR}\n{FLAG_DE}\n");
    let mut b = TextBuffer::new(&text);
    let mut stops = vec![b.cursor()];
    while b.move_right() {
        stops.push(b.cursor());
    }
    // flag(2) \n flag(2) \n
    assert_eq!(stops, [0, 2, 3, 5, 6]);
    let mut back = vec![b.cursor()];
    while b.move_left() {
        back.push(b.cursor());
    }
    assert_eq!(back, [6, 5, 3, 2, 0]);
}

#[test]
fn flags_do_not_pair_across_a_newline() {
    // A lone regional indicator at the end of a line must not join the next line's.
    let mut b = TextBuffer::new("\u{1F1E6}\n\u{1F1E7}");
    assert!(b.move_right());
    assert_eq!(b.cursor(), 1);
    assert!(b.move_right());
    assert_eq!(b.cursor(), 2);
}

#[test]
fn three_regional_indicators_are_a_flag_and_a_single() {
    let mut b = TextBuffer::new("\u{1F1E6}\u{1F1E7}\u{1F1E8}");
    b.move_right();
    assert_eq!(b.cursor(), 2);
    b.move_right();
    assert_eq!(b.cursor(), 3);
}

#[test]
fn zwj_family_keycap_and_combining_marks_are_single_steps() {
    for (cluster, chars) in [
        (FAMILY, 7),
        ("1\u{FE0F}\u{20E3}", 3),
        ("e\u{301}", 2),
        ("\u{1F469}\u{1F3FD}\u{200D}\u{1F4BB}", 4),
    ] {
        let text = format!("a{cluster}b");
        let mut b = TextBuffer::new(&text);
        b.move_right();
        assert_eq!(b.cursor(), 1);
        b.move_right();
        assert_eq!(b.cursor(), 1 + chars, "{cluster:?}");
        b.move_right();
        assert_eq!(b.cursor(), 2 + chars);
        b.move_left();
        b.move_left();
        assert_eq!(b.cursor(), 1, "{cluster:?}");
    }
}

#[test]
fn crlf_is_one_grapheme() {
    // Python: GraphemeString('a\r\nb') has 3 graphemes.
    let mut b = TextBuffer::new("a\r\nb");
    let mut stops = vec![];
    while b.move_right() {
        stops.push(b.cursor());
    }
    assert_eq!(stops, [1, 3, 4]);
    assert!(!b.is_grapheme_boundary(2));
    assert_eq!(b.set_cursor(2), 1);
    // The line content ends before the whole `\r\n`.
    assert_eq!(b.line_end(0), 1);
    assert_eq!(b.line(0).as_deref(), Some("a"));
    assert_eq!(b.line(1).as_deref(), Some("b"));
}

#[test]
fn set_cursor_clamps_and_snaps_down() {
    let text = format!("x{FLAG_AR}y");
    let mut b = TextBuffer::new(&text);
    assert_eq!(b.set_cursor(2), 1); // inside the flag
    assert_eq!(b.set_cursor(3), 3);
    assert_eq!(b.set_cursor(999), b.len_chars());
}

#[test]
fn cursor_after_edit_snaps_up_past_a_joined_cluster() {
    let mut b = TextBuffer::new("\u{301}");
    // Typing `a` in front of a combining mark joins them; the cursor goes after the cluster.
    assert!(b.type_char('a'));
    assert_eq!(b.cursor(), 2);
    assert!(b.is_grapheme_boundary(b.cursor()));
}

#[test]
fn delete_removes_whole_graphemes() {
    let text = format!("a{FAMILY}{FLAG_DE}");
    let mut b = buf_at_end(&text);
    assert!(b.delete_backward(1));
    assert_eq!(b.text(), format!("a{FAMILY}"));
    assert!(b.delete_backward(1));
    assert_eq!(b.text(), "a");
    b.move_doc_start();
    assert!(b.delete_forward(1));
    assert_eq!(b.text(), "");
    assert!(!b.delete_forward(1));
    assert!(!b.delete_backward(1));
}

// ----- positions and lines ---------------------------------------------------------------------

#[test]
fn line_conversions() {
    let b = TextBuffer::new("ab\n\ncde\n");
    assert_eq!(b.line_count(), 4);
    assert_eq!(b.line(0).as_deref(), Some("ab"));
    assert_eq!(b.line(1).as_deref(), Some(""));
    assert_eq!(b.line(3).as_deref(), Some(""));
    assert_eq!(b.line(4), None);
    assert_eq!(b.line_len(2), 3);
    assert_eq!(b.char_to_line_col(0), (0, 0));
    assert_eq!(b.char_to_line_col(2), (0, 2));
    assert_eq!(b.char_to_line_col(3), (1, 0));
    assert_eq!(b.char_to_line_col(5), (2, 1));
    assert_eq!(b.char_to_line_col(99), (3, 0));
    assert_eq!(b.line_col_to_char(2, 1), 5);
    assert_eq!(b.line_col_to_char(2, 99), 7); // clamped to the content end
    assert_eq!(b.line_col_to_char(99, 0), 8);
    assert_eq!(TextBuffer::new("").line_count(), 1);
}

#[test]
fn only_lf_is_a_line_break() {
    // Matches Python's `text.split('\n')`: other Unicode separators stay inside the line.
    let b = TextBuffer::new("a\u{B}b\u{C}c\u{85}d\u{2028}e\rf");
    assert_eq!(b.line_count(), 1);
}

#[test]
fn display_and_grapheme_columns() {
    let text = format!("a{FLAG_AR}e\u{301}\u{65E5}x");
    let b = TextBuffer::new(&text);
    let end = b.len_chars();
    assert_eq!(b.grapheme_col(end), 5);
    assert_eq!(b.display_col(end), 1 + 2 + 1 + 2 + 1);
    // Hit-testing: both cells of the wide flag map to its start.
    assert_eq!(b.char_at_display_col(0, 1), 1);
    assert_eq!(b.char_at_display_col(0, 2), 1);
    assert_eq!(b.char_at_display_col(0, 3), 3);
    assert_eq!(b.char_at_display_col(0, 99), end);
}

// ----- preferred column ------------------------------------------------------------------------

#[test]
fn preferred_column_survives_short_lines() {
    let mut b = TextBuffer::new("abcdef\nab\nabcdef");
    b.set_cursor(5);
    assert!(b.move_down(1));
    assert_eq!(b.cursor_line_col(), (1, 2));
    assert!(b.move_down(1));
    assert_eq!(b.cursor_line_col(), (2, 5));
    assert!(b.move_up(2));
    assert_eq!(b.cursor_line_col(), (0, 5));
}

#[test]
fn preferred_column_is_forgotten_by_other_movement_and_edits() {
    let mut b = TextBuffer::new("abcdef\nab\nabcdef");
    b.set_cursor(5);
    b.move_down(1);
    b.move_left(); // col 1; the remembered column is gone
    b.move_down(1);
    assert_eq!(b.cursor_line_col(), (2, 1));

    let mut b = TextBuffer::new("abcdef\nab\nabcdef");
    b.set_cursor(5);
    b.move_down(1);
    b.type_char('X'); // edit forgets it
    b.move_down(1);
    assert_eq!(b.cursor_line_col(), (2, 3));
}

#[test]
fn vertical_movement_counts_graphemes_not_chars() {
    let text = format!("{FAMILY}{FLAG_DE}x\n123456789");
    let mut b = TextBuffer::new(&text);
    b.move_right();
    b.move_right(); // after family and flag: grapheme column 2
    assert!(b.move_down(1));
    assert_eq!(b.cursor_line_col(), (1, 2));
    assert!(b.move_up(1));
    assert_eq!(b.cursor(), 7 + 2);
}

#[test]
fn vertical_movement_stays_put_at_document_edges() {
    let mut b = TextBuffer::new("abc\ndef");
    b.set_cursor(2);
    assert!(!b.move_up(1));
    assert_eq!(b.cursor(), 2);
    b.set_cursor(6);
    assert!(!b.move_down(1));
    assert_eq!(b.cursor(), 6);
}

#[test]
fn line_and_document_movement() {
    let mut b = TextBuffer::new("ab\ncd");
    b.set_cursor(4);
    b.move_line_start();
    assert_eq!(b.cursor(), 3);
    b.move_line_end();
    assert_eq!(b.cursor(), 5);
    b.move_doc_start();
    b.move_line_end();
    assert_eq!(b.cursor(), 2);
    b.move_doc_end();
    assert_eq!(b.cursor(), 5);
}

// ----- selection -------------------------------------------------------------------------------

#[test]
fn selection_range_and_text() {
    let mut b = TextBuffer::new("hello world");
    assert_eq!(b.selection_range(), None);
    b.set_cursor(6);
    b.start_selection();
    assert_eq!(b.selection_range(), None); // empty
    b.set_cursor(11);
    assert_eq!(b.selection_range(), Some(6..11));
    assert_eq!(b.selected_text().as_deref(), Some("world"));
    b.set_cursor(2);
    assert_eq!(b.selection_range(), Some(2..6)); // ordered
    b.clear_selection();
    assert_eq!(b.selected_text(), None);
    b.select_all();
    assert_eq!(b.selection_range(), Some(0..11));
}

#[test]
fn replace_and_delete_selection() {
    let mut b = TextBuffer::new("hello world");
    b.select(0, 5);
    assert!(b.replace_selection("bye"));
    assert_eq!(b.text(), "bye world");
    assert_eq!((b.cursor(), b.selection_anchor()), (3, None));
    b.select(4, 9);
    assert!(b.delete_selection());
    assert_eq!(b.text(), "bye ");
    assert_eq!(b.cursor(), 4);
    assert!(!b.delete_selection());
}

#[test]
fn typing_replaces_the_selection() {
    let mut b = TextBuffer::new("hello");
    b.select(1, 4);
    assert!(b.type_char('X'));
    assert_eq!(b.text(), "hXo");
    assert_eq!(
        b.cursor_state(),
        CursorState {
            cursor: 2,
            anchor: None
        }
    );
    assert!(b.undo());
    assert_eq!(b.text(), "hello");
    assert_eq!(
        b.cursor_state(),
        CursorState {
            cursor: 4,
            anchor: Some(1)
        }
    );
}

// ----- undo grouping (Requirement 9.1, 9.2) -----------------------------------------------------

#[test]
fn typed_run_is_one_undo_step() {
    let mut b = TextBuffer::new("ab");
    b.set_cursor(1);
    type_str(&mut b, "xyz");
    assert_eq!(b.text(), "axyzb");
    assert_eq!(b.undo_depth(), 1);
    assert!(b.undo());
    assert_eq!(b.text(), "ab");
    assert_eq!(
        b.cursor_state(),
        CursorState {
            cursor: 1,
            anchor: None
        }
    );
    assert!(!b.undo());
    assert!(b.redo());
    assert_eq!(b.text(), "axyzb");
    assert_eq!(b.cursor(), 4);
}

#[test]
fn spaces_continue_a_typed_run() {
    let mut b = TextBuffer::new("");
    type_str(&mut b, "hello big world");
    assert_eq!(b.undo_depth(), 1);
}

#[test]
fn cursor_jump_ends_the_typed_run() {
    let mut b = TextBuffer::new("");
    type_str(&mut b, "ab");
    b.move_left();
    type_str(&mut b, "cd");
    assert_eq!(b.text(), "acdb");
    assert_eq!(b.undo_depth(), 2);
    b.undo();
    assert_eq!(b.text(), "ab");
    b.undo();
    assert_eq!(b.text(), "");
}

#[test]
fn moving_and_coming_back_still_splits_the_run() {
    let mut b = TextBuffer::new("");
    type_str(&mut b, "ab");
    b.move_left();
    b.move_right();
    type_str(&mut b, "cd");
    assert_eq!(b.undo_depth(), 2);
}

#[test]
fn selection_change_ends_the_typed_run() {
    let mut b = TextBuffer::new("");
    type_str(&mut b, "ab");
    b.start_selection();
    b.clear_selection();
    type_str(&mut b, "cd");
    assert_eq!(b.undo_depth(), 2);
}

#[test]
fn redundant_navigation_does_not_split_the_run() {
    let mut b = TextBuffer::new("");
    type_str(&mut b, "ab");
    b.move_right(); // already at the end
    b.set_cursor(2);
    type_str(&mut b, "cd");
    assert_eq!(b.undo_depth(), 1);
}

#[test]
fn other_commands_end_the_run_and_are_their_own_steps() {
    let mut b = TextBuffer::new("");
    type_str(&mut b, "abc");
    assert!(b.delete_backward(1));
    assert!(b.delete_backward(1));
    type_str(&mut b, "xy");
    assert!(b.insert("PASTE"));
    assert!(b.insert("\n"));
    assert_eq!(b.text(), "axyPASTE\n");
    // run, bs, bs, run, paste, newline
    assert_eq!(b.undo_depth(), 6);
    let expect = ["axyPASTE", "axy", "a", "ab", "abc", ""];
    for e in expect {
        assert!(b.undo());
        assert_eq!(b.text(), e);
    }
    assert!(!b.undo());
}

#[test]
fn control_chars_typed_are_separate_steps() {
    let mut b = TextBuffer::new("");
    type_str(&mut b, "ab");
    assert!(b.type_char('\n'));
    type_str(&mut b, "cd");
    assert_eq!(b.undo_depth(), 3);
}

#[test]
fn break_undo_group_splits_the_run() {
    let mut b = TextBuffer::new("");
    type_str(&mut b, "ab");
    b.break_undo_group();
    type_str(&mut b, "cd");
    assert_eq!(b.undo_depth(), 2);
}

#[test]
fn undo_restores_cursor_and_selection_exactly() {
    let mut b = TextBuffer::new("one two three");
    b.select(4, 7);
    let before = b.cursor_state();
    assert!(b.replace_selection("2"));
    let after = b.cursor_state();
    assert_eq!(
        after,
        CursorState {
            cursor: 5,
            anchor: None
        }
    );
    b.move_doc_end();
    b.undo();
    assert_eq!(b.text(), "one two three");
    assert_eq!(b.cursor_state(), before);
    b.redo();
    assert_eq!(b.text(), "one 2 three");
    assert_eq!(b.cursor_state(), after);
}

#[test]
fn undo_discard_withdraws_a_step_without_leaving_a_redo_entry() {
    let mut b = TextBuffer::new("");
    type_str(&mut b, "fo");
    assert_eq!(b.undo_depth(), 1);
    // A preview: applied, withdrawn, applied again, withdrawn again.
    for word in ["foo", "foobar"] {
        assert!(b.replace_range(0..2, word));
        assert_eq!(b.undo_depth(), 2);
        assert!(b.undo_discard());
        assert_eq!((b.text().as_str(), b.cursor()), ("fo", 2));
        assert_eq!((b.undo_depth(), b.redo_depth()), (1, 0));
    }
    // The revision still counts every change, so that edit-log consumers see them.
    assert_eq!(b.revision(), 2 + 4);
    // Nothing to withdraw on an empty history; a read-only buffer refuses.
    assert!(!TextBuffer::new("x").undo_discard());
    let mut ro = TextBuffer::with_read_only("x", true);
    assert!(!ro.undo_discard());
}

#[test]
fn transaction_is_one_step_with_recorded_cursor_and_selection() {
    let mut b = TextBuffer::new("a\nb\nc");
    b.select(0, 5);
    let before = b.cursor_state();
    b.transaction(|b| {
        b.replace_range(4..4, "    ");
        b.replace_range(2..2, "    ");
        b.replace_range(0..0, "    ");
        b.select(0, b.len_chars());
    });
    assert_eq!(b.text(), "    a\n    b\n    c");
    assert_eq!(b.undo_depth(), 1);
    let after = b.cursor_state();
    assert_eq!(after.anchor, Some(0));
    assert!(b.undo());
    assert_eq!(b.text(), "a\nb\nc");
    assert_eq!(b.cursor_state(), before);
    assert!(b.redo());
    assert_eq!(b.text(), "    a\n    b\n    c");
    assert_eq!(b.cursor_state(), after);
}

#[test]
fn empty_transaction_records_nothing() {
    let mut b = TextBuffer::new("abc");
    b.transaction(|b| b.set_cursor(2));
    assert_eq!(b.undo_depth(), 0);
}

// ----- redo stack (Requirement 9.3, 9.4) ---------------------------------------------------------

#[test]
fn redo_survives_navigation_and_selection() {
    let mut b = TextBuffer::new("");
    type_str(&mut b, "abc");
    b.insert("\ndef");
    b.undo();
    b.undo();
    assert_eq!(b.redo_depth(), 2);

    b.move_right();
    b.move_doc_end();
    b.set_cursor(0);
    b.move_line_end();
    b.move_up(1);
    b.move_down(3);
    b.select_all();
    b.start_selection();
    b.clear_selection();
    assert_eq!(b.redo_depth(), 2);

    assert!(b.redo());
    assert_eq!(b.text(), "abc");
    assert!(b.redo());
    assert_eq!(b.text(), "abc\ndef");
}

#[test]
fn any_edit_clears_redo() {
    type Action = fn(&mut TextBuffer) -> bool;
    let actions: [Action; 6] = [
        |b| b.type_char('z'),
        |b| b.insert("z"),
        |b| b.delete_backward(1),
        |b| b.delete_forward(1),
        |b| b.replace_range(0..1, "q"),
        |b| b.replace_selection("q"),
    ];
    for action in actions {
        let mut b = TextBuffer::new("abc");
        b.set_cursor(1);
        b.insert("x");
        b.undo();
        b.set_cursor(1);
        assert_eq!(b.redo_depth(), 1);
        assert!(action(&mut b));
        assert_eq!(b.redo_depth(), 0);
        assert!(!b.redo());
    }
}

#[test]
fn no_op_edits_keep_redo() {
    let mut b = TextBuffer::new("abc");
    b.insert("x");
    b.undo();
    assert!(!b.insert(""));
    assert!(!b.replace_range(1..1, ""));
    assert!(!b.delete_selection());
    b.move_doc_start();
    assert!(!b.delete_backward(1));
    assert_eq!(b.redo_depth(), 1);
    assert!(b.redo());
}

// ----- read-only ---------------------------------------------------------------------------------

#[test]
fn read_only_buffer_rejects_all_edits_but_allows_navigation() {
    let mut b = TextBuffer::with_read_only("abc\ndef", true);
    assert!(b.is_read_only());
    assert!(!b.insert("x"));
    assert!(!b.type_char('x'));
    assert!(!b.replace_range(0..1, "x"));
    assert!(!b.delete_forward(1));
    assert!(!b.delete_backward(1));
    b.select_all();
    assert!(!b.delete_selection());
    assert!(!b.replace_selection("x"));
    assert!(!b.undo());
    assert!(!b.redo());
    assert_eq!(b.text(), "abc\ndef");
    assert_eq!(b.revision(), 0);
    assert!(b.move_left());
    assert!(b.move_up(1));
}

#[test]
fn read_only_can_be_toggled() {
    let mut b = TextBuffer::new("abc");
    assert!(b.insert("x"));
    b.set_read_only(true);
    assert!(!b.undo());
    assert!(!b.can_undo());
    b.set_read_only(false);
    assert!(b.undo());
}

// ----- revision, edit log, snapshot ----------------------------------------------------------------

#[test]
fn revision_counts_every_change_including_undo_and_redo() {
    let mut b = TextBuffer::new("abc");
    assert_eq!(b.revision(), 0);
    type_str(&mut b, "xy"); // two changes, one undo step
    assert_eq!(b.revision(), 2);
    b.move_left();
    assert_eq!(b.revision(), 2);
    b.undo();
    assert_eq!(b.revision(), 3);
    b.redo();
    assert_eq!(b.revision(), 4);
}

#[test]
fn edit_log_describes_changes() {
    let mut b = TextBuffer::new("ab\ncd");
    b.set_cursor(1);
    b.insert("X\nY"); // +1 line
    b.delete_range(0..6); // removes "aX\nYb\n": -2 lines
    let log = b.edits_since(0).unwrap();
    assert_eq!(log.len(), 2);
    assert_eq!(
        log[0],
        EditLogEntry {
            revision: 1,
            start: 1,
            removed_chars: 0,
            inserted_chars: 3,
            start_byte: 1,
            removed_bytes: 0,
            inserted_bytes: 3,
            start_line: 0,
            start_col: 1,
            removed_newlines: 0,
            inserted_newlines: 1,
            line_delta: 1,
        }
    );
    assert_eq!(log[1].revision, 2);
    assert_eq!((log[1].start, log[1].removed_chars), (0, 6));
    assert_eq!(log[1].line_delta, -2);
    assert_eq!((log[1].removed_newlines, log[1].inserted_newlines), (2, 0));
    assert_eq!((log[1].start_line, log[1].start_col), (0, 0));
    assert_eq!(log[0].new_byte_range(), 1..4);
    assert_eq!(log[1].old_byte_range(), 0..6);
    assert_eq!(b.edits_since(1).unwrap(), log[1..]);
    assert!(b.edits_since(2).unwrap().is_empty());
    assert!(b.edits_since(99).unwrap().is_empty());
}

#[test]
fn edit_log_uses_byte_offsets_for_non_ascii_text() {
    let mut b = TextBuffer::new("\u{E9}\u{65E5}x");
    b.set_cursor(2);
    b.delete_forward(1);
    let e = b.edits_since(0).unwrap()[0];
    assert_eq!((e.start, e.start_byte, e.removed_bytes), (2, 5, 1));
}

#[test]
fn edit_log_is_bounded() {
    let mut b = TextBuffer::new("");
    for _ in 0..EDIT_LOG_CAPACITY + 10 {
        b.insert("a");
    }
    let rev = b.revision();
    assert_eq!(rev as usize, EDIT_LOG_CAPACITY + 10);
    assert_eq!(b.edits_since(rev - 5).unwrap().len(), 5);
    assert_eq!(b.edits_since(10).unwrap().len(), EDIT_LOG_CAPACITY);
    assert_eq!(b.edits_since(9), Err(EditLogTruncated));
    assert_eq!(b.edits_since(0), Err(EditLogTruncated));
}

#[test]
fn snapshot_is_unaffected_by_later_edits() {
    let mut b = TextBuffer::new("abc");
    let snap = b.snapshot();
    b.insert("x");
    assert_eq!(snap.revision, 0);
    assert_eq!(snap.rope.to_string(), "abc");
    assert_eq!(b.snapshot().revision, 1);
}

// ----- property tests ------------------------------------------------------------------------------

#[derive(Debug, Clone)]
enum Op {
    Type(char),
    Insert(String),
    DelBack(usize),
    DelFwd(usize),
    ReplaceRange(usize, usize, String),
    ReplaceSel(String),
    Left,
    Right,
    Up(usize),
    Down(usize),
    LineStart,
    LineEnd,
    DocStart,
    DocEnd,
    SetCursor(usize),
    StartSel,
    ClearSel,
    Select(usize, usize),
    BreakGroup,
    Undo,
    Redo,
}

impl Op {
    /// True for operations that change text when they return true.
    fn is_edit(&self) -> bool {
        matches!(
            self,
            Op::Type(_)
                | Op::Insert(_)
                | Op::DelBack(_)
                | Op::DelFwd(_)
                | Op::ReplaceRange(..)
                | Op::ReplaceSel(_)
        )
    }

    /// Applies the operation; returns whether it was an edit that changed the text.
    fn apply(&self, b: &mut TextBuffer) -> bool {
        match self {
            Op::Type(c) => b.type_char(*c),
            Op::Insert(s) => b.insert(s),
            Op::DelBack(n) => b.delete_backward(*n),
            Op::DelFwd(n) => b.delete_forward(*n),
            Op::ReplaceRange(a, z, s) => b.replace_range(*a..*z, s),
            Op::ReplaceSel(s) => b.replace_selection(s),
            Op::Left => {
                b.move_left();
                false
            }
            Op::Right => {
                b.move_right();
                false
            }
            Op::Up(n) => {
                b.move_up(*n);
                false
            }
            Op::Down(n) => {
                b.move_down(*n);
                false
            }
            Op::LineStart => {
                b.move_line_start();
                false
            }
            Op::LineEnd => {
                b.move_line_end();
                false
            }
            Op::DocStart => {
                b.move_doc_start();
                false
            }
            Op::DocEnd => {
                b.move_doc_end();
                false
            }
            Op::SetCursor(p) => {
                b.set_cursor(*p);
                false
            }
            Op::StartSel => {
                b.start_selection();
                false
            }
            Op::ClearSel => {
                b.clear_selection();
                false
            }
            Op::Select(a, c) => {
                b.select(*a, *c);
                false
            }
            Op::BreakGroup => {
                b.break_undo_group();
                false
            }
            Op::Undo => {
                b.undo();
                false
            }
            Op::Redo => {
                b.redo();
                false
            }
        }
    }
}

const PIECES: &[&str] = &[
    "a",
    "b",
    " ",
    "\n",
    "\n\n",
    "\u{E9}",
    "e\u{301}",
    "\u{301}",
    "\u{1F1E6}",
    "\u{1F1F7}",
    "\u{1F1E9}\u{1F1EA}",
    "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}",
    "\u{200D}",
    "\u{FE0F}",
    "1\u{FE0F}\u{20E3}",
    "\r\n",
    "\r",
    "\u{65E5}",
    "\u{1F600}",
];

fn piece_string() -> impl Strategy<Value = String> {
    prop::collection::vec(prop::sample::select(PIECES), 0..6).prop_map(|v| v.concat())
}

fn printable_char() -> impl Strategy<Value = char> {
    prop::sample::select(vec![
        'a',
        'b',
        ' ',
        '\u{E9}',
        '\u{301}',
        '\u{1F1E6}',
        '\u{1F1F7}',
        '\u{200D}',
        '\u{FE0F}',
        '\u{65E5}',
        '\u{1F600}',
    ])
}

fn typed_char() -> impl Strategy<Value = char> {
    prop_oneof![9 => printable_char(), 1 => prop::sample::select(vec!['\n', '\t'])]
}

fn edit_op() -> impl Strategy<Value = Op> {
    prop_oneof![
        4 => typed_char().prop_map(Op::Type),
        2 => piece_string().prop_map(Op::Insert),
        2 => (1usize..4).prop_map(Op::DelBack),
        2 => (1usize..4).prop_map(Op::DelFwd),
        1 => (0usize..40, 0usize..40, piece_string()).prop_map(|(a, b, s)| Op::ReplaceRange(a, b, s)),
        1 => piece_string().prop_map(Op::ReplaceSel),
    ]
}

fn nav_op() -> impl Strategy<Value = Op> {
    prop_oneof![
        Just(Op::Left),
        Just(Op::Right),
        (1usize..4).prop_map(Op::Up),
        (1usize..4).prop_map(Op::Down),
        Just(Op::LineStart),
        Just(Op::LineEnd),
        Just(Op::DocStart),
        Just(Op::DocEnd),
        (0usize..40).prop_map(Op::SetCursor),
        Just(Op::StartSel),
        Just(Op::ClearSel),
        (0usize..40, 0usize..40).prop_map(|(a, b)| Op::Select(a, b)),
        Just(Op::BreakGroup),
    ]
}

fn any_op() -> impl Strategy<Value = Op> {
    prop_oneof![
        6 => edit_op(),
        4 => nav_op(),
        1 => Just(Op::Undo),
        1 => Just(Op::Redo),
    ]
}

fn ops_without_history() -> impl Strategy<Value = Vec<Op>> {
    prop::collection::vec(prop_oneof![3 => edit_op(), 2 => nav_op()], 0..40)
}

/// Char offsets of all grapheme boundaries, from an independent whole-text segmentation.
fn boundaries(text: &str) -> Vec<usize> {
    let mut v = vec![0];
    let mut off = 0;
    for g in graphemes(text) {
        off += g.chars().count();
        v.push(off);
    }
    v
}

fn check_invariants(b: &TextBuffer) {
    let text = b.text();
    let len = text.chars().count();
    assert_eq!(b.len_chars(), len);
    assert_eq!(b.line_count(), text.split('\n').count(), "{text:?}");
    let bounds = boundaries(&text);
    assert!(b.cursor() <= len);
    assert!(
        bounds.contains(&b.cursor()),
        "cursor {} in {text:?}",
        b.cursor()
    );
    if let Some(a) = b.selection_anchor() {
        assert!(a <= len);
        assert!(bounds.contains(&a), "anchor {a} in {text:?}");
    }
    for idx in 0..=len {
        assert_eq!(
            b.is_grapheme_boundary(idx),
            bounds.contains(&idx),
            "{idx} in {text:?}"
        );
    }
    // next/prev boundaries agree with the reference.
    for &p in &bounds {
        let next = bounds.iter().copied().find(|&x| x > p).unwrap_or(len);
        assert_eq!(b.next_boundary(p), next, "next of {p} in {text:?}");
        let prev = bounds.iter().copied().rev().find(|&x| x < p).unwrap_or(0);
        assert_eq!(b.prev_boundary(p), prev, "prev of {p} in {text:?}");
    }
    // Line bookkeeping.
    let lines: Vec<&str> = text.split('\n').collect();
    for (i, expected) in lines.iter().enumerate() {
        let expected = expected.strip_suffix('\r').filter(|_| i + 1 < lines.len());
        let line = b.line(i).unwrap();
        match expected {
            Some(e) => assert_eq!(line, e),
            None => assert_eq!(line, lines[i]),
        }
        let start = b.line_start(i);
        assert_eq!(b.char_to_line_col(start), (i, 0));
    }
}

proptest! {
    /// Invariants hold after every operation of an arbitrary sequence, and the edit log's line
    /// deltas account for the line count.
    #[test]
    fn invariants_hold_for_random_operations(
        initial in piece_string(),
        ops in prop::collection::vec(any_op(), 0..60),
    ) {
        let mut b = TextBuffer::new(&initial);
        let initial_lines = b.line_count() as i64;
        check_invariants(&b);
        for op in &ops {
            op.apply(&mut b);
            check_invariants(&b);
        }
        let log = b.edits_since(0).unwrap();
        prop_assert_eq!(log.len() as u64, b.revision());
        let delta: i64 = log.iter().map(|e| e.line_delta).sum();
        prop_assert_eq!(initial_lines + delta, b.line_count() as i64);
        // The log is consecutive and its char counts account for the document length.
        let mut len = initial.chars().count() as i64;
        for (i, e) in log.iter().enumerate() {
            prop_assert_eq!(e.revision, i as u64 + 1);
            len += e.inserted_chars as i64 - e.removed_chars as i64;
        }
        prop_assert_eq!(len, b.len_chars() as i64);
    }

    /// Property 5: undoing a whole sequence restores the original text, and redoing all of it
    /// reproduces the content, cursor and selection right after the last edit.
    /// **Validates: Requirements 9.1, 9.2**
    #[test]
    fn undo_all_then_redo_all_is_identity(initial in piece_string(), ops in ops_without_history()) {
        let mut b = TextBuffer::new(&initial);
        let mut after_last_edit = None;
        for op in &ops {
            if op.apply(&mut b) {
                prop_assert!(op.is_edit());
                after_last_edit = Some((b.text(), b.cursor_state()));
            }
        }
        undo_all(&mut b);
        prop_assert_eq!(b.text(), initial.clone());
        redo_all(&mut b);
        match after_last_edit {
            Some((text, state)) => {
                prop_assert_eq!(b.text(), text);
                prop_assert_eq!(b.cursor_state(), state);
            }
            None => prop_assert_eq!(b.text(), initial),
        }
    }

    /// Property 1: a run of typed printable characters is undone by one undo.
    /// **Validates: Requirements 9.1**
    #[test]
    fn typed_run_undoes_in_one_step(
        initial in piece_string(),
        at in 0usize..40,
        typed in prop::collection::vec(printable_char(), 1..12),
    ) {
        let mut b = TextBuffer::new(&initial);
        b.set_cursor(at);
        let text = b.text();
        let state = b.cursor_state();
        for c in &typed {
            prop_assert!(b.type_char(*c));
        }
        prop_assert_eq!(b.undo_depth(), 1);
        prop_assert!(b.undo());
        prop_assert_eq!(b.text(), text);
        prop_assert_eq!(b.cursor_state(), state);
        prop_assert!(!b.undo());
    }

    /// Property 2: each non-typing edit is undone individually, restoring text, cursor and
    /// selection as they were just before it.
    /// **Validates: Requirements 9.2**
    #[test]
    fn command_edits_undo_individually(
        initial in piece_string(),
        steps in prop::collection::vec((nav_op(), prop::collection::vec(command_edit_op(), 1..3)), 0..8),
    ) {
        let mut b = TextBuffer::new(&initial);
        let mut before = Vec::new();
        for (nav, edits) in &steps {
            nav.apply(&mut b);
            for e in edits {
                let state = (b.text(), b.cursor_state());
                if e.apply(&mut b) {
                    before.push(state);
                }
            }
        }
        prop_assert_eq!(b.undo_depth(), before.len());
        while let Some((text, state)) = before.pop() {
            prop_assert!(b.undo());
            prop_assert_eq!(b.text(), text);
            prop_assert_eq!(b.cursor_state(), state);
        }
        prop_assert!(!b.undo());
    }

    /// Property 3: navigation and selection changes leave the redo stack alone and a later redo
    /// reproduces the undone edit.
    /// **Validates: Requirements 9.3**
    #[test]
    fn navigation_never_clears_redo(
        initial in piece_string(),
        edits in prop::collection::vec(edit_op(), 1..10),
        undos in 1usize..6,
        navs in prop::collection::vec(nav_op(), 0..20),
    ) {
        let mut b = TextBuffer::new(&initial);
        for e in &edits {
            e.apply(&mut b);
        }
        for _ in 0..undos {
            b.undo();
        }
        let redo_depth = b.redo_depth();
        let mut expected = b.clone();
        redo_all(&mut expected);
        for n in &navs {
            n.apply(&mut b);
        }
        prop_assert_eq!(b.redo_depth(), redo_depth);
        redo_all(&mut b);
        prop_assert_eq!(b.text(), expected.text());
    }

    /// Property 4: any text edit empties the redo stack.
    /// **Validates: Requirements 9.4**
    #[test]
    fn any_edit_clears_redo_stack(
        initial in piece_string(),
        seed_edits in prop::collection::vec(edit_op(), 1..6),
        nav in prop::collection::vec(nav_op(), 0..4),
        edit in edit_op(),
    ) {
        let mut b = TextBuffer::new(&initial);
        for e in &seed_edits {
            e.apply(&mut b);
        }
        undo_all(&mut b);
        for n in &nav {
            n.apply(&mut b);
        }
        if edit.apply(&mut b) {
            prop_assert_eq!(b.redo_depth(), 0);
        }
    }
}

fn command_edit_op() -> impl Strategy<Value = Op> {
    prop_oneof![
        piece_string().prop_map(Op::Insert),
        (1usize..4).prop_map(Op::DelBack),
        (1usize..4).prop_map(Op::DelFwd),
        (0usize..40, 0usize..40, piece_string()).prop_map(|(a, b, s)| Op::ReplaceRange(a, b, s)),
        piece_string().prop_map(Op::ReplaceSel),
    ]
}
