//! Mouse tests: synthetic, timestamped events through a `Ui` on a virtual terminal.

use std::time::{Duration, Instant};

use igel::widgets::{Button, MemoryClipboard};
use igel::{
    Dimension, Event, HSplit, Key, KeyCode, Modifiers, MouseButton, MouseEvent, MouseKind, Ui,
    WheelDirection, WidgetId,
};
use proptest::prelude::*;

use super::{ACCELERATION, lines_for_step, lines_for_steps};
use crate::clipboard::SharedClipboard;
use crate::editor::EditorView;
use crate::editor::margins::{LINE_PREFIX_WIDTH, line_number_width};
use crate::testutil::Harness;
use crate::theme::affe_stylesheet;

fn clipboard() -> SharedClipboard {
    SharedClipboard::new(MemoryClipboard::new())
}

/// An editor on a virtual terminal whose text area is `width` x `height` cells. Positions are
/// given relative to the text area (`x` may be negative for the margins; `width` is the
/// scrollbar column; the minimap is the one after it), times in milliseconds after a fixed origin.
struct Fixture {
    h: Harness<Ui<()>>,
    id: WidgetId,
    left: u16,
    origin: Instant,
}

impl Fixture {
    fn new(text: &str, width: u16, height: u16) -> Fixture {
        Fixture::build(text, false, width, height)
    }

    fn read_only(text: &str, width: u16, height: u16) -> Fixture {
        Fixture::build(text, true, width, height)
    }

    fn build(text: &str, read_only: bool, width: u16, height: u16) -> Fixture {
        let editor = EditorView::new("test.txt", text, read_only, clipboard());
        // Everything left of the text: the line numbers and the git prefix.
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
            origin: Instant::now(),
        }
    }

    fn editor(&self) -> &EditorView {
        self.h.app.get::<EditorView>(self.id).unwrap()
    }

    fn cursor(&self) -> (usize, usize) {
        self.editor().buffer().cursor_line_col()
    }

    fn selected(&self) -> Option<String> {
        self.editor().buffer().selected_text()
    }

    /// Whether a selection exists at all (it may be empty).
    fn has_anchor(&self) -> bool {
        self.editor().buffer().selection_anchor().is_some()
    }

    fn scroll_line(&self) -> usize {
        self.editor().scroll.line
    }

    fn send(&mut self, kind: MouseKind, x: i32, y: u16, ms: u64) {
        let screen_x = (i32::from(self.left) + x).max(0) as u16;
        self.h.send(Event::Mouse(MouseEvent {
            kind,
            x: screen_x,
            y,
            mods: Modifiers::NONE,
            time: self.origin + Duration::from_millis(ms),
        }));
    }

    fn down(&mut self, x: i32, y: u16, ms: u64) {
        self.send(MouseKind::Down(MouseButton::Left), x, y, ms);
    }

    fn drag(&mut self, x: i32, y: u16, ms: u64) {
        self.send(MouseKind::Drag(MouseButton::Left), x, y, ms);
    }

    fn up(&mut self, x: i32, y: u16, ms: u64) {
        self.send(MouseKind::Up(MouseButton::Left), x, y, ms);
    }

    /// Press and release at `ms` (a click as the terminal reports it).
    fn click(&mut self, x: i32, y: u16, ms: u64) {
        self.down(x, y, ms);
        self.up(x, y, ms);
    }

    fn wheel(&mut self, direction: WheelDirection, count: u32, ms: u64) {
        self.send(MouseKind::Wheel { direction, count }, 0, 1, ms);
    }

    fn key(&mut self, code: KeyCode) {
        self.h.press(code);
    }
}

fn numbered(n: usize) -> String {
    (0..n).map(|i| format!("line {i}\n")).collect()
}

// ---- hit mapping through the screen -----------------------------------------------------------

#[test]
fn a_click_places_the_cursor() {
    let mut f = Fixture::new("hello\nworld\n", 20, 5);
    f.click(3, 1, 0);
    assert_eq!(f.cursor(), (1, 3));
    assert!(!f.has_anchor(), "a plain click leaves no selection");
    assert_eq!(
        f.h.tb.cursor(),
        Some((f.left + 3, 1)),
        "the terminal cursor follows"
    );
}

#[test]
fn clicks_right_of_a_line_land_on_its_end() {
    let mut f = Fixture::new("hi\nthere\n", 20, 5);
    f.click(15, 0, 0);
    assert_eq!(f.cursor(), (0, 2));
}

#[test]
fn clicks_below_the_text_use_the_last_row_at_the_same_column() {
    // Python clamps only `y`: the column of the click is kept.
    let mut f = Fixture::new("hi\nthere", 20, 6);
    f.click(3, 5, 0);
    assert_eq!(f.cursor(), (1, 3));
    f.click(19, 4, 1000);
    assert_eq!(f.cursor(), (1, 5), "far right: the end of the last line");
    // A final newline makes the empty last line the target.
    let mut f = Fixture::new("hi\n", 20, 6);
    f.click(3, 4, 0);
    assert_eq!(f.cursor(), (1, 0));
}

#[test]
fn clicks_on_wrapped_rows_map_to_the_right_position() {
    let mut f = Fixture::new("abcdefghij\nxyz", 4, 6);
    f.click(1, 1, 0);
    assert_eq!(f.cursor(), (0, 5), "second row of the first line");
    f.click(1, 2, 1000);
    assert_eq!(f.cursor(), (0, 9), "third row");
    f.click(3, 3, 2000);
    assert_eq!(f.cursor(), (1, 3), "next line");
}

#[test]
fn clicks_on_wide_graphemes_and_tabs_hit_the_char_under_the_cell() {
    let mut f = Fixture::new("a世b\n\tx\n", 20, 5);
    f.click(1, 0, 0);
    assert_eq!(f.cursor(), (0, 1));
    f.click(2, 0, 1000); // the right half of 世
    assert_eq!(f.cursor(), (0, 1));
    f.click(3, 0, 2000);
    assert_eq!(f.cursor(), (0, 2));
    // A tab fills cells 0..4 of line 1; x is cell 4.
    f.click(2, 1, 3000);
    assert_eq!(f.cursor(), (1, 0));
    f.click(4, 1, 4000);
    assert_eq!(f.cursor(), (1, 1));
}

#[test]
fn every_cell_of_the_tab_glyph_hits_the_tab() {
    // The tab is drawn as `──►` over cells 1..4 (see the overlays); the layout the glyph is
    // drawn on is the one the clicks are mapped with.
    let mut f = Fixture::new("a\tb\n", 20, 3);
    for (i, x) in (1..4).enumerate() {
        f.click(x, 0, 1000 * i as u64);
        assert_eq!(f.cursor(), (0, 1), "cell {x}");
    }
    f.click(4, 0, 5000);
    assert_eq!(f.cursor(), (0, 2));
}

#[test]
fn clicks_follow_the_scrolled_viewport() {
    let mut f = Fixture::new(numbered(50).trim_end(), 20, 5);
    f.h.key(Key::ctrl(KeyCode::End));
    assert!(f.scroll_line() > 0);
    let top = f.scroll_line();
    f.click(2, 0, 0);
    assert_eq!(f.cursor(), (top, 2));
    f.click(2, 4, 1000);
    assert_eq!(f.cursor(), (top + 4, 2));
}

#[test]
fn a_click_in_the_margins_goes_to_column_zero_of_the_line() {
    let mut f = Fixture::new("hello\nworld\n", 20, 5);
    f.click(3, 0, 0);
    f.click(-2, 1, 1000); // inside the line-number margin
    assert_eq!(f.cursor(), (1, 0));
    assert!(!f.has_anchor());
    // The very first margin column too, and a margin cell of a row below the text.
    f.click(-3, 0, 2000);
    assert_eq!(f.cursor(), (0, 0));
    f.click(-1, 4, 3000);
    assert_eq!(f.cursor(), (2, 0));
}

#[test]
fn a_click_in_the_git_prefix_goes_to_column_zero_of_the_line() {
    let mut f = Fixture::new("hello\nworld\n", 20, 5);
    f.click(3, 0, 0);
    // The two columns right of the line numbers, left of the text.
    f.click(-1, 1, 1000);
    assert_eq!(f.cursor(), (1, 0));
    f.click(3, 1, 2000);
    f.click(-2, 0, 3000);
    assert_eq!(f.cursor(), (0, 0));
    // A double click there selects the whole line, like in the other margins.
    f.click(-1, 1, 4000);
    f.click(-1, 1, 4100);
    assert_eq!(f.selected().as_deref(), Some("world"));
}

#[test]
fn a_click_in_the_minimap_column_goes_to_the_end_of_the_row() {
    let mut f = Fixture::new("hello\nworld!!\n", 20, 5);
    f.click(21, 1, 0);
    assert_eq!(f.cursor(), (1, 7));
    // On a wrapped row that is not the last of its line: its last grapheme.
    let mut f = Fixture::new("abcdefghij", 4, 5);
    f.click(5, 0, 0);
    assert_eq!(f.cursor(), (0, 3));
}

// ---- scrollbar ---------------------------------------------------------------------------------
//
// `numbered(100)` has 101 lines (the last one empty). In a window of 10 rows the button is one row
// high (`int(10 * 10 / 101) = 0`, at least 1); its top is `int(10 * line / 101)`.

#[test]
fn dragging_the_scrollbar_button_scrolls_and_moves_the_cursor_into_view() {
    let mut f = Fixture::new(&numbered(100), 20, 10);
    f.down(20, 0, 0); // the button, at row 0
    assert_eq!(f.scroll_line(), 0, "grabbing the button does not scroll");
    f.drag(20, 5, 10);
    // The first line whose button starts at row 5: ceil(5 * 101 / 10) = 51.
    assert_eq!(f.scroll_line(), 51);
    assert_eq!(
        f.cursor(),
        (51, 0),
        "the cursor moved to the top of the window"
    );
    f.drag(20, 2, 20);
    assert_eq!(f.scroll_line(), 21);
    f.up(20, 2, 30);
    assert_eq!(f.scroll_line(), 21);
    assert!(!f.has_anchor(), "the release is not a click");
    // Drawn where it was dragged to.
    assert!(f.h.lines()[0].contains("line 21"));
}

#[test]
fn dragging_the_button_to_the_bottom_shows_the_end_and_back_to_the_top() {
    let mut f = Fixture::new(&numbered(100), 20, 10);
    f.down(20, 0, 0);
    f.drag(20, 30, 10); // far below the bar
    assert_eq!(
        f.scroll_line(),
        91,
        "the last 10 lines, 91..=100, are shown"
    );
    assert_eq!(f.cursor(), (91, 0));
    f.drag(20, 0, 20);
    assert_eq!(f.scroll_line(), 0);
    assert_eq!(
        f.cursor(),
        (9, 0),
        "the cursor moved to the last row of the window"
    );
    f.up(20, 0, 30);
}

#[test]
fn a_press_on_the_track_moves_the_button_under_the_pointer() {
    let mut f = Fixture::new(&numbered(100), 20, 10);
    f.down(20, 6, 0);
    // ceil(6 * 101 / 10) = 61, and int(10 * 61 / 101) = 6.
    assert_eq!(f.scroll_line(), 61);
    f.drag(20, 7, 10); // the grab continues from there
    assert_eq!(f.scroll_line(), 71);
    f.up(20, 7, 20);
    assert_eq!(f.scroll_line(), 71);
}

#[test]
fn a_visible_cursor_and_its_selection_stay_when_scrolling() {
    // 31 lines in 10 rows: the button is rows 0..3 (int(10 * 10 / 31) = 3).
    let mut f = Fixture::new(&numbered(30), 20, 10);
    f.click(2, 6, 0);
    f.h.key(Key::new(KeyCode::Right, Modifiers::SHIFT));
    assert_eq!(f.selected().as_deref(), Some("n"));
    f.down(20, 0, 1000);
    f.drag(20, 1, 1010);
    // ceil(1 * 31 / 10) = 4: lines 4..=13 are shown, the cursor on line 6 stays visible.
    assert_eq!(f.scroll_line(), 4);
    assert_eq!(f.cursor(), (6, 3));
    assert_eq!(f.selected().as_deref(), Some("n"), "the selection is kept");
    f.drag(20, 5, 1020);
    // ceil(5 * 31 / 10) = 16: line 6 is above the window now.
    assert_eq!(f.scroll_line(), 16);
    assert_eq!(f.cursor(), (16, 0));
    assert!(
        !f.has_anchor(),
        "a cursor that had to move drops the selection"
    );
    f.up(20, 5, 1030);
}

#[test]
fn grabbing_the_button_without_moving_it_keeps_the_scroll() {
    // The cursor on line 14 scrolls to line 5; its button starts at row int(10 * 5 / 31) = 1,
    // like the one of line 4 (the first line whose button starts there).
    let mut f = Fixture::new(&numbered(30), 20, 10);
    for _ in 0..14 {
        f.key(KeyCode::Down);
    }
    assert_eq!(f.scroll_line(), 5);
    f.down(20, 1, 0);
    f.up(20, 1, 10);
    assert_eq!(f.scroll_line(), 5);
    assert_eq!(f.cursor(), (14, 0));
}

#[test]
fn a_document_that_fits_is_not_scrolled_by_the_scrollbar() {
    let mut f = Fixture::new("hello\nworld\n", 20, 5);
    f.down(20, 1, 0);
    f.drag(20, 4, 10);
    f.up(20, 4, 20);
    assert_eq!(f.scroll_line(), 0);
    assert_eq!(f.cursor(), (0, 0));
    assert!(!f.has_anchor());
}

#[test]
fn the_scrollbar_works_while_another_widget_has_the_focus() {
    let editor = EditorView::new("test.txt", &numbered(100), false, clipboard());
    let left = line_number_width(editor.buffer().line_count()) + LINE_PREFIX_WIDTH;
    let mut ui: Ui<()> = Ui::new();
    ui.set_stylesheet(affe_stylesheet());
    let button_id = ui.add(Button::<()>::new("OK"));
    let id = ui.add(editor);
    let root = ui.add(
        HSplit::new()
            .child(id, Dimension::fill())
            .child(button_id, Dimension::fixed(1)),
    );
    ui.set_root(root);
    ui.focus(button_id);
    // The editor is 10 rows high; its scrollbar is the column right of 20 text columns.
    let mut h = Harness::new(ui, left + 20 + 2, 11);
    let origin = Instant::now();
    let send = |h: &mut Harness<Ui<()>>, kind, y: u16, ms: u64| {
        h.send(Event::Mouse(MouseEvent {
            kind,
            x: left + 20,
            y,
            mods: Modifiers::NONE,
            time: origin + Duration::from_millis(ms),
        }));
    };
    send(&mut h, MouseKind::Down(MouseButton::Left), 0, 0);
    send(&mut h, MouseKind::Drag(MouseButton::Left), 5, 10);
    assert_eq!(h.app.get::<EditorView>(id).unwrap().scroll.line, 51);
    send(&mut h, MouseKind::Up(MouseButton::Left), 5, 20);
    assert_eq!(h.app.focused(), Some(id), "the release focuses the editor");
}

#[test]
fn dragging_a_text_selection_over_the_scrollbar_still_selects() {
    let mut f = Fixture::new("hello\nworld\n", 20, 5);
    f.down(1, 0, 0);
    f.drag(20, 1, 10); // the pointer over the scrollbar column: the end of that row
    f.up(20, 1, 20);
    assert_eq!(f.selected().as_deref(), Some("ello\nworld"));
}

proptest! {
    /// Wherever the button is dragged, the cursor ends up inside the window and the document is
    /// never scrolled past its end.
    #[test]
    fn scrollbar_drags_keep_the_cursor_visible(
        lines in 1usize..150,
        moves in proptest::collection::vec(0u16..14, 1..8),
    ) {
        let mut f = Fixture::new(&numbered(lines), 12, 10);
        f.down(12, moves[0], 0);
        for (i, &y) in moves.iter().enumerate() {
            f.drag(12, y, 10 * i as u64 + 10);
            prop_assert!(f.scroll_line() + 10 <= (lines + 1).max(10));
        }
        f.up(12, *moves.last().unwrap(), 1000);
        let (line, _) = f.cursor();
        prop_assert!(line >= f.scroll_line() && line < f.scroll_line() + 10);
        // Rendering again does not scroll: the cursor already was in view.
        let before = f.scroll_line();
        f.h.draw();
        prop_assert_eq!(f.scroll_line(), before);
    }
}

#[test]
fn only_the_left_button_acts() {
    let mut f = Fixture::new("hello\nworld\n", 20, 5);
    f.send(MouseKind::Down(MouseButton::Right), 3, 1, 0);
    f.send(MouseKind::Up(MouseButton::Right), 3, 1, 10);
    f.send(MouseKind::Down(MouseButton::Middle), 3, 1, 20);
    f.send(MouseKind::Moved, 3, 1, 30);
    assert_eq!(f.cursor(), (0, 0));
    assert!(!f.has_anchor());
}

// ---- press, drag, release ----------------------------------------------------------------------

#[test]
fn a_press_starts_an_empty_selection() {
    let mut f = Fixture::new("hello\nworld\n", 20, 5);
    f.down(2, 0, 0);
    assert_eq!(f.cursor(), (0, 2));
    assert!(f.has_anchor());
    assert_eq!(f.selected(), None, "nothing is selected yet");
}

#[test]
fn dragging_forward_selects_from_the_press() {
    let mut f = Fixture::new("hello\nworld\n", 20, 5);
    f.down(2, 0, 0);
    f.drag(3, 1, 10);
    assert_eq!(f.selected().as_deref(), Some("llo\nwor"));
    f.drag(4, 0, 20);
    assert_eq!(f.selected().as_deref(), Some("ll"));
    f.up(4, 0, 30);
    assert_eq!(
        f.selected().as_deref(),
        Some("ll"),
        "the release keeps the selection"
    );
    assert_eq!(f.cursor(), (0, 4));
}

#[test]
fn dragging_backward_selects_towards_the_start() {
    let mut f = Fixture::new("hello\nworld\n", 20, 5);
    f.down(3, 1, 0);
    f.drag(1, 0, 10);
    f.up(1, 0, 20);
    assert_eq!(f.selected().as_deref(), Some("ello\nwor"));
    assert_eq!(f.cursor(), (0, 1), "the cursor is at the pointer");
}

#[test]
fn a_release_without_movement_clears_the_selection() {
    let mut f = Fixture::new("hello\nworld\n", 20, 5);
    f.down(2, 0, 0);
    f.drag(4, 0, 10);
    f.drag(2, 0, 20); // back to where it started
    f.up(2, 0, 30);
    assert!(!f.has_anchor());
    // Without the drag in between as well.
    f.click(3, 1, 1000);
    assert!(!f.has_anchor());
    assert_eq!(f.cursor(), (1, 3));
}

#[test]
fn a_release_elsewhere_moves_the_cursor_there() {
    // The release sets the cursor, even if no drag event came before (e.g. a lost report).
    let mut f = Fixture::new("hello\nworld\n", 20, 5);
    f.down(1, 0, 0);
    f.up(4, 1, 10);
    assert_eq!(f.selected().as_deref(), Some("ello\nworl"));
}

#[test]
fn dragging_outside_the_window_uses_the_nearest_row_and_margin() {
    let mut f = Fixture::new("hello\nworld\n", 20, 5);
    f.down(2, 0, 0);
    f.drag(3, 4, 10); // far below the text: the last row (the empty last line)
    assert_eq!(f.cursor(), (2, 0));
    f.drag(-2, 1, 20); // over the margin: column 0 of the line
    assert_eq!(f.cursor(), (1, 0));
    f.drag(30, 0, 30); // past the scrollbar
    assert_eq!(f.cursor(), (0, 5));
    f.up(30, 0, 40);
    assert_eq!(f.selected().as_deref(), Some("llo"));
}

#[test]
fn the_pointer_stays_captured_until_release() {
    // Drag events keep arriving over other widgets; afterwards the drag is over.
    let mut f = Fixture::new("hello\nworld\n", 20, 5);
    f.down(2, 0, 0);
    f.up(2, 0, 10);
    f.drag(5, 1, 20); // a stray drag after the release does nothing
    assert_eq!(f.cursor(), (0, 2));
}

#[test]
fn dragging_works_on_a_read_only_buffer() {
    let mut f = Fixture::read_only("hello\nworld\n", 20, 5);
    f.down(1, 0, 0);
    f.drag(3, 1, 10);
    f.up(3, 1, 20);
    assert_eq!(f.selected().as_deref(), Some("ello\nwor"));
    assert_eq!(f.editor().buffer().text(), "hello\nworld\n");
}

// ---- double click ------------------------------------------------------------------------------

#[test]
fn a_double_click_selects_the_word() {
    let mut f = Fixture::new("foo bar+baz\n", 20, 5);
    f.click(5, 0, 0);
    assert!(!f.has_anchor());
    f.click(5, 0, 100);
    assert_eq!(f.selected().as_deref(), Some("bar"));
    assert_eq!(f.cursor(), (0, 7), "the cursor is at the end of the word");
    // A third quick click is another double click and selects the same word.
    f.click(5, 0, 200);
    assert_eq!(f.selected().as_deref(), Some("bar"));
    // A run of symbols is a word as well.
    f.click(7, 0, 1000);
    f.click(7, 0, 1100);
    assert_eq!(f.selected().as_deref(), Some("+"));
}

#[test]
fn a_slow_or_distant_second_click_is_not_a_double_click() {
    let mut f = Fixture::new("foo bar\n", 20, 5);
    f.click(5, 0, 0);
    f.click(5, 0, 300);
    assert!(!f.has_anchor(), "exactly 0.3 s is too slow");
    f.click(1, 0, 400);
    assert!(!f.has_anchor(), "another cell");
    f.click(1, 0, 450);
    assert_eq!(f.selected().as_deref(), Some("foo"));
}

#[test]
fn double_clicking_whitespace_selects_nothing() {
    let mut f = Fixture::new("foo   bar\n", 20, 5);
    f.click(4, 0, 0);
    f.click(4, 0, 50);
    assert!(!f.has_anchor());
    assert_eq!(f.cursor(), (0, 4));
}

#[test]
fn a_double_click_in_the_margin_selects_the_whole_line() {
    let mut f = Fixture::new("foo bar\n\nlast one", 20, 5);
    f.click(-2, 0, 0);
    f.click(-2, 0, 100);
    assert_eq!(
        f.selected().as_deref(),
        Some("foo bar"),
        "without the line break"
    );
    assert_eq!(f.cursor(), (0, 7));
    // The last line has no newline.
    f.click(-1, 2, 1000);
    f.click(-1, 2, 1100);
    assert_eq!(f.selected().as_deref(), Some("last one"));
    assert_eq!(f.cursor(), (2, 8));
    // An empty line has nothing to select.
    f.click(-1, 1, 2000);
    f.click(-1, 1, 2100);
    assert!(!f.has_anchor());
    assert_eq!(f.cursor(), (1, 0));
}

#[test]
fn a_double_click_replaces_a_dragged_selection() {
    // Press, drag away and release on the same cell the previous click released on.
    let mut f = Fixture::new("foo bar baz\n", 20, 5);
    f.click(5, 0, 0);
    f.down(5, 0, 50);
    f.drag(9, 0, 60);
    f.drag(5, 0, 70);
    f.up(5, 0, 80);
    assert_eq!(f.selected().as_deref(), Some("bar"));
}

#[test]
fn a_double_click_works_on_a_read_only_buffer() {
    let mut f = Fixture::read_only("foo bar\n", 20, 5);
    f.click(5, 0, 0);
    f.click(5, 0, 100);
    assert_eq!(f.selected().as_deref(), Some("bar"));
}

// ---- focus ---------------------------------------------------------------------------------------

#[test]
fn clicking_the_editor_while_another_widget_has_the_focus_only_focuses_it() {
    let editor = EditorView::new("test.txt", "hello\nworld\n", false, clipboard());
    let left = line_number_width(editor.buffer().line_count()) + LINE_PREFIX_WIDTH;
    let mut ui: Ui<()> = Ui::new();
    ui.set_stylesheet(affe_stylesheet());
    let button_id = ui.add(Button::<()>::new("OK"));
    let id = ui.add(editor);
    let root = ui.add(
        HSplit::new()
            .child(id, Dimension::fill())
            .child(button_id, Dimension::fixed(1)),
    );
    ui.set_root(root);
    ui.focus(button_id);
    let mut h = Harness::new(ui, 30, 6);
    let origin = Instant::now();
    let send = |h: &mut Harness<Ui<()>>, kind, ms: u64| {
        h.send(Event::Mouse(MouseEvent {
            kind,
            x: left + 3,
            y: 1,
            mods: Modifiers::NONE,
            time: origin + Duration::from_millis(ms),
        }));
    };

    send(&mut h, MouseKind::Down(MouseButton::Left), 0);
    assert_eq!(h.app.focused(), Some(button_id), "the press does not focus");
    send(&mut h, MouseKind::Up(MouseButton::Left), 10);
    assert_eq!(h.app.focused(), Some(id), "the release does");
    let editor = h.app.get::<EditorView>(id).unwrap();
    assert_eq!(
        editor.buffer().cursor_line_col(),
        (0, 0),
        "the cursor did not move"
    );
    assert!(editor.buffer().selection_anchor().is_none());

    // The next click is an ordinary one: and the first release did not count as a click.
    send(&mut h, MouseKind::Down(MouseButton::Left), 20);
    send(&mut h, MouseKind::Up(MouseButton::Left), 30);
    let editor = h.app.get::<EditorView>(id).unwrap();
    assert_eq!(editor.buffer().cursor_line_col(), (1, 3));
    assert!(
        editor.buffer().selection_anchor().is_none(),
        "no double click from the focusing release"
    );
}

// ---- wheel -------------------------------------------------------------------------------------

#[test]
fn the_wheel_jumps_to_the_edge_of_the_window_first() {
    let mut f = Fixture::new(&numbered(50), 20, 5);
    f.click(4, 2, 0); // line 2, column 4
    f.wheel(WheelDirection::Down, 1, 1000);
    assert_eq!(f.cursor(), (4, 0), "last visible line, column 0");
    assert_eq!(f.scroll_line(), 0, "the window did not move");
    // Now on the edge: the next step scrolls by one line (the first scroll is count 1).
    f.wheel(WheelDirection::Down, 1, 2000);
    assert_eq!(f.cursor(), (5, 0));
    assert_eq!(f.scroll_line(), 1);
    // Wheel up: the cursor is not on the first visible line, so it jumps there first.
    f.wheel(WheelDirection::Up, 1, 3000);
    assert_eq!(f.cursor(), (1, 0));
    f.wheel(WheelDirection::Up, 1, 4000);
    assert_eq!(f.cursor(), (0, 0));
    assert_eq!(f.scroll_line(), 0);
    f.wheel(WheelDirection::Up, 1, 5000);
    assert_eq!(f.cursor(), (0, 0), "the top of the document");
}

#[test]
fn the_wheel_accelerates_when_events_come_fast() {
    let mut f = Fixture::new(&numbered(200), 20, 5);
    f.wheel(WheelDirection::Down, 1, 1000); // jump to line 4
    f.wheel(WheelDirection::Down, 1, 2000); // first scroll: 1 line
    assert_eq!(f.cursor(), (5, 0));
    // 100 ms after: 1 + 2.5/100 = 1.
    f.wheel(WheelDirection::Down, 1, 2100);
    assert_eq!(f.cursor(), (6, 0));
    // 10 ms after: 1 + 2.5/10 = 1; 2 ms after: 1 + 2.5/2 = 2.
    f.wheel(WheelDirection::Down, 1, 2110);
    assert_eq!(f.cursor(), (7, 0));
    f.wheel(WheelDirection::Down, 1, 2112);
    assert_eq!(f.cursor(), (9, 0));
    // 1 ms after: 1 + 2.5/1 = 3.
    f.wheel(WheelDirection::Down, 1, 2113);
    assert_eq!(f.cursor(), (12, 0));
    assert_eq!(
        f.scroll_line(),
        8,
        "the window follows the cursor to its bottom row"
    );
    // Up accelerates the same way: jump to the top line, then 2 lines per 2 ms step.
    f.wheel(WheelDirection::Up, 1, 5000);
    assert_eq!(f.cursor(), (8, 0));
    f.wheel(WheelDirection::Up, 1, 6000);
    assert_eq!(f.cursor(), (7, 0));
    f.wheel(WheelDirection::Up, 1, 6002);
    assert_eq!(f.cursor(), (5, 0));
}

#[test]
fn a_merged_wheel_event_counts_as_that_many_steps() {
    let mut f = Fixture::new(&numbered(200), 20, 5);
    f.wheel(WheelDirection::Down, 1, 1000); // jump
    f.wheel(WheelDirection::Down, 1, 2000); // line 5
    // Three steps arriving 3 s after the last scroll: dt = 1 s each, 1 line each.
    f.wheel(WheelDirection::Down, 3, 5000);
    assert_eq!(f.cursor(), (8, 0));
    // Four steps within 4 ms: dt = 1 ms each, 1 + 2.5/1 = 3 lines each.
    f.wheel(WheelDirection::Down, 4, 5004);
    assert_eq!(f.cursor(), (20, 0));
}

#[test]
fn a_merged_wheel_event_spends_a_step_on_the_jump() {
    let mut f = Fixture::new(&numbered(200), 20, 5);
    f.click(1, 0, 0);
    // Step 1 jumps to the last visible line, steps 2 and 3 scroll 1 line each (no previous
    // scroll).
    f.wheel(WheelDirection::Down, 3, 1000);
    assert_eq!(f.cursor(), (6, 0));
}

#[test]
fn the_jump_does_not_count_as_a_scroll_for_the_timing() {
    let mut f = Fixture::new(&numbered(200), 20, 5);
    f.wheel(WheelDirection::Down, 1, 1000); // jump: no scroll time recorded yet
    f.wheel(WheelDirection::Down, 1, 1001); // first scroll: count 1 although 1 ms passed
    assert_eq!(f.cursor(), (5, 0));
}

#[test]
fn the_wheel_clears_the_selection() {
    let mut f = Fixture::new(&numbered(50), 20, 5);
    f.down(1, 0, 0);
    f.drag(5, 2, 10);
    f.up(5, 2, 20);
    assert!(f.selected().is_some());
    f.wheel(WheelDirection::Down, 1, 1000);
    assert!(!f.has_anchor());
    f.key(KeyCode::Up);
    f.h.ctrl('a');
    assert!(f.selected().is_some());
    f.wheel(WheelDirection::Up, 1, 2000);
    assert!(!f.has_anchor());
}

#[test]
fn the_wheel_works_on_a_read_only_buffer() {
    let mut f = Fixture::read_only(&numbered(50), 20, 5);
    f.wheel(WheelDirection::Down, 1, 1000);
    f.wheel(WheelDirection::Down, 2, 3000);
    assert_eq!(f.cursor(), (6, 0));
    assert_eq!(f.scroll_line(), 2);
}

#[test]
fn scrolling_from_the_edge_line_keeps_the_column() {
    let mut f = Fixture::new(&numbered(50), 20, 5);
    f.click(5, 4, 0); // the last visible line, column 5
    f.wheel(WheelDirection::Down, 1, 1000);
    assert_eq!(
        f.cursor(),
        (5, 5),
        "no jump: the cursor was on the edge line"
    );
    f.wheel(WheelDirection::Down, 1, 2000);
    assert_eq!(f.cursor(), (6, 5));
}

#[test]
fn the_wheel_works_over_the_margins() {
    let mut f = Fixture::new(&numbered(50), 20, 5);
    f.send(
        MouseKind::Wheel {
            direction: WheelDirection::Down,
            count: 1,
        },
        -2,
        2,
        1000,
    );
    assert_eq!(f.cursor(), (4, 0));
    f.send(
        MouseKind::Wheel {
            direction: WheelDirection::Down,
            count: 1,
        },
        20,
        2,
        2000,
    );
    assert_eq!(f.cursor(), (5, 0));
}

// ---- the step arithmetic -----------------------------------------------------------------------

#[test]
fn lines_per_step_follow_the_acceleration() {
    let ms = |n| Some(Duration::from_millis(n));
    assert_eq!(lines_for_step(None), 1, "first event");
    assert_eq!(lines_for_step(Some(Duration::ZERO)), 1, "ZeroDivisionError");
    assert_eq!(lines_for_step(ms(2000)), 1);
    assert_eq!(lines_for_step(ms(100)), 1);
    assert_eq!(lines_for_step(ms(5)), 1);
    assert_eq!(lines_for_step(Some(ACCELERATION)), 2);
    assert_eq!(lines_for_step(ms(1)), 3);
    assert_eq!(lines_for_step(Some(Duration::from_micros(100))), 26);
    assert_eq!(lines_for_step(Some(Duration::from_nanos(1))), 2_500_001);
}

#[test]
fn merged_steps_spread_the_elapsed_time() {
    let t0 = Instant::now();
    let at = |ms| t0 + Duration::from_millis(ms);
    assert_eq!(lines_for_steps(0, Some(t0), at(5)), 0);
    assert_eq!(lines_for_steps(3, None, at(5)), 3);
    assert_eq!(lines_for_steps(3, Some(at(5)), at(5)), 3, "no time passed");
    // 2 ms per step: 1 + 2.5 / 2 = 2 lines each.
    assert_eq!(lines_for_steps(4, Some(t0), at(8)), 8);
    // A timestamp before the previous scroll counts as no previous scroll.
    assert_eq!(lines_for_steps(2, Some(at(9)), at(5)), 2);
}

proptest! {
    /// However the events are stamped and merged, the cursor stays inside the document, a wheel
    /// event never leaves a selection and the editor keeps the cursor on screen.
    #[test]
    fn wheel_sequences_keep_the_cursor_in_the_document(
        events in prop::collection::vec((any::<bool>(), 1u32..8, 0u64..400), 1..30)
    ) {
        let mut f = Fixture::new(&numbered(40), 20, 6);
        let mut ms = 0;
        for (down, count, gap) in events {
            ms += gap;
            let direction = if down { WheelDirection::Down } else { WheelDirection::Up };
            f.wheel(direction, count, ms);
            let (line, col) = f.cursor();
            prop_assert!(line <= 40);
            prop_assert_eq!(col, 0);
            prop_assert!(!f.has_anchor());
            let scroll = f.scroll_line();
            prop_assert!(scroll <= line && line < scroll + 6, "line {} scroll {}", line, scroll);
        }
    }
}
