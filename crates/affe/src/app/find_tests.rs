//! Tests of the find and replace toolbars driven through the whole application: key events in,
//! screen, focus, buffer and files out.

use std::path::PathBuf;
use std::time::Instant;

use igel::widgets::{Checkbox, LineInput, MemoryClipboard};
use igel::{App, Event, Key, KeyCode, Modifiers, MouseButton, MouseEvent, MouseKind, WidgetId};

use super::{AffeApp, AppOptions, Msg};
use crate::clipboard::SharedClipboard;
use crate::file::testutil::TempDir;
use crate::find::toolbar::FindBars;
use crate::testutil::Harness;

/// A file with `content` in a fresh directory and an app editing it.
struct Fixture {
    h: Harness<AffeApp>,
    path: PathBuf,
    clipboard: SharedClipboard,
    _dir: TempDir,
}

impl Fixture {
    fn new(content: &str) -> Fixture {
        Fixture::build(content, false, 80, 14)
    }

    fn sized(content: &str, width: u16, height: u16) -> Fixture {
        Fixture::build(content, false, width, height)
    }

    /// A fixture whose top bar shows a stable path (for snapshots).
    fn for_snapshot(content: &str, width: u16, height: u16) -> Fixture {
        let mut f = Fixture::build(content, false, width, height);
        let app = AffeApp::new(AppOptions {
            path: PathBuf::from("notes.txt"),
            text: content.to_owned(),
            read_only: false,
            emoji: "🐵",
            clipboard: f.clipboard.clone(),
        });
        f.h = Harness::new(app, width, height + 1);
        f
    }

    fn build(content: &str, read_only: bool, width: u16, height: u16) -> Fixture {
        let dir = TempDir::new();
        let path = dir.join("notes.txt");
        std::fs::write(&path, content).unwrap();
        let clipboard = SharedClipboard::new(MemoryClipboard::new());
        let app = AffeApp::new(AppOptions {
            path: path.clone(),
            text: content.to_owned(),
            read_only,
            emoji: "🐵",
            clipboard: clipboard.clone(),
        });
        Fixture {
            // One row taller than asked for: the permanent menu bar takes the first row, so
            // the rest has the size the test asks for.
            h: Harness::new(app, width, height + 1),
            path,
            clipboard,
            _dir: dir,
        }
    }

    fn bars(&self) -> FindBars {
        self.h.app.bars()
    }

    fn text(&self) -> String {
        self.h.app.editor().buffer().text()
    }

    fn cursor(&self) -> usize {
        self.h.app.editor().buffer().cursor()
    }

    fn selection(&self) -> Option<(usize, usize)> {
        let buf = self.h.app.editor().buffer();
        buf.selection_anchor().map(|a| (a, buf.cursor()))
    }

    fn info(&self) -> String {
        // The part of the bottom bar's right text before the position.
        let right = self.h.app.bar_texts(false).1;
        right
            .split("     ")
            .next()
            .unwrap_or_default()
            .trim()
            .to_owned()
    }

    fn focused(&self) -> Option<WidgetId> {
        self.h.app.ui().focused()
    }

    fn field_text(&self, id: WidgetId) -> String {
        self.h.app.ui().get::<LineInput<Msg>>(id).unwrap().text()
    }

    fn find_text(&self) -> String {
        self.field_text(self.bars().find_field)
    }

    fn is_invalid(&self) -> bool {
        self.h
            .app
            .ui()
            .get::<LineInput<Msg>>(self.bars().find_field)
            .unwrap()
            .is_invalid()
    }

    fn match_case(&self) -> bool {
        self.h
            .app
            .ui()
            .get::<Checkbox<Msg>>(self.bars().match_case)
            .unwrap()
            .checked()
    }

    fn bars_visible(&self) -> (bool, bool) {
        (self.h.app.find_visible, self.h.app.replace_visible)
    }

    fn rows_of_toolbars(&self) -> u16 {
        let bars = self.bars();
        let ui = self.h.app.ui();
        ui.rect(bars.find_bar).height + ui.rect(bars.replace_bar).height
    }

    /// Ctrl+F, then `query`.
    fn find(&mut self, query: &str) {
        self.h.ctrl('f');
        self.h.type_text(query);
    }

    fn press_f(&mut self, n: u8) {
        self.h.press(KeyCode::F(n));
    }

    fn click(&mut self, x: u16, y: u16) {
        for kind in [
            MouseKind::Down(MouseButton::Left),
            MouseKind::Up(MouseButton::Left),
        ] {
            self.h.send(Event::Mouse(MouseEvent {
                kind,
                x,
                y,
                mods: Modifiers::NONE,
                time: Instant::now(),
            }));
        }
    }

    /// The centre of a widget as of the last frame.
    fn centre(&self, id: WidgetId) -> (u16, u16) {
        let r = self.h.app.ui().rect(id);
        (r.x + r.width / 2, r.y)
    }
}

fn key_shift_tab() -> Key {
    Key::plain(KeyCode::BackTab)
}

// ---- layout -----------------------------------------------------------------------------------

#[test]
fn toolbars_take_no_rows_while_hidden() {
    let f = Fixture::new("hello\n");
    assert_eq!(f.rows_of_toolbars(), 0);
    assert_eq!(f.bars_visible(), (false, false));
}

#[test]
fn ctrl_f_shows_the_find_toolbar_below_the_editor() {
    let mut f = Fixture::for_snapshot("hello\nworld\n", 80, 12);
    f.h.ctrl('f');
    assert_eq!(f.bars_visible(), (true, false));
    assert_eq!(f.rows_of_toolbars(), 3);
    insta::assert_snapshot!("find_toolbar_empty", f.h.snapshot());
}

#[test]
fn ctrl_r_shows_both_toolbars_find_above_replace() {
    let mut f = Fixture::for_snapshot("hello\nworld\n", 80, 14);
    f.h.ctrl('r');
    assert_eq!(f.bars_visible(), (true, true));
    assert_eq!(f.rows_of_toolbars(), 6);
    let ui = f.h.app.ui();
    assert!(ui.rect(f.bars().find_bar).y < ui.rect(f.bars().replace_bar).y);
    insta::assert_snapshot!("find_and_replace_toolbars", f.h.snapshot());
}

#[test]
fn a_query_with_matches_shows_the_current_match_and_the_info() {
    let mut f = Fixture::for_snapshot("one two\nthree two\nfour\n", 80, 12);
    f.find("two");
    assert_eq!(f.cursor(), 4);
    assert_eq!(f.info(), "(match 1 of 2)");
    assert!(!f.is_invalid());
    insta::assert_snapshot!("find_two_matches", f.h.snapshot());
}

#[test]
fn a_query_without_matches_uses_the_no_match_style() {
    let mut f = Fixture::for_snapshot("one two\n", 80, 10);
    f.find("zzz");
    assert!(f.is_invalid());
    assert_eq!(f.info(), "(no matches)");
    insta::assert_snapshot!("find_no_match", f.h.snapshot());
    // Editing the query back to something that matches restores the style.
    f.h.press_n(KeyCode::Backspace, 3);
    assert!(!f.is_invalid());
    assert_eq!(f.info(), "");
}

// ---- Ctrl+F and Ctrl+R ------------------------------------------------------------------------

impl Fixture {
    fn editor_focused(&self) -> bool {
        self.focused() == Some(self.h.app.editor)
    }

    fn selected_in(&self, field: WidgetId) -> Option<std::ops::Range<usize>> {
        self.h
            .app
            .ui()
            .get::<LineInput<Msg>>(field)
            .unwrap()
            .buffer()
            .selection_range()
    }

    /// Clicks into the text area of the editor (focuses it and moves the cursor). Screen row 0 is
    /// the menu bar and row 1 the top status bar, so the first text row is 2. `x` counts from
    /// the end of the 3-column line numbers, so the 2-column git prefix is added here.
    fn click_editor(&mut self, x: u16, y: u16) {
        if !self.editor_focused() {
            // Clicking an unfocused editor only moves the focus (Python's `focus_on_click`).
            self.click(3, 2);
        }
        self.click(x + 2, y);
        assert!(self.editor_focused());
    }
}

#[test]
fn ctrl_f_focuses_the_find_field_and_goes_to_the_match_at_the_cursor() {
    let mut f = Fixture::new("xx abc\n");
    assert!(f.editor_focused());
    f.find("abc");
    assert_eq!(f.focused(), Some(f.bars().find_field));
    assert_eq!(f.cursor(), 3);
}

#[test]
fn ctrl_f_selects_the_previous_query_so_typing_replaces_it() {
    let mut f = Fixture::new("one two three\n");
    f.find("two");
    f.h.press(KeyCode::Esc);
    assert_eq!(f.bars_visible(), (false, false));
    assert!(f.editor_focused());
    f.h.ctrl('f');
    assert_eq!(f.find_text(), "two", "the query is kept");
    assert_eq!(f.selected_in(f.bars().find_field), Some(0..3));
    f.h.type_text("three");
    assert_eq!(f.find_text(), "three", "typing overwrote it");
    assert_eq!(f.cursor(), 8);
    // Pressing Ctrl+F again while the field has the focus selects the query again.
    f.h.ctrl('f');
    assert_eq!(f.selected_in(f.bars().find_field), Some(0..5));
}

#[test]
fn ctrl_f_exits_the_selection_and_hides_the_replace_toolbar() {
    let mut f = Fixture::new("abc abc\n");
    f.h.ctrl('r');
    assert_eq!(f.bars_visible(), (true, true));
    f.h.ctrl('f');
    assert_eq!(f.bars_visible(), (true, false));
    assert_eq!(f.rows_of_toolbars(), 3);
    assert_eq!(f.focused(), Some(f.bars().find_field));

    let mut f = Fixture::new("abc abc\n");
    f.h.ctrl('a');
    assert!(f.selection().is_some());
    f.h.ctrl('f');
    assert_eq!(f.selection(), None);
}

#[test]
fn ctrl_r_focuses_the_replace_field_and_selects_both_fields() {
    let mut f = Fixture::new("abc\n");
    f.find("b");
    f.h.press(KeyCode::Esc);
    f.h.ctrl('r');
    assert_eq!(f.bars_visible(), (true, true));
    assert_eq!(f.focused(), Some(f.bars().replace_field));
    assert_eq!(f.selected_in(f.bars().find_field), Some(0..1));
    f.h.type_text("x");
    assert_eq!(f.field_text(f.bars().replace_field), "x");
    f.h.ctrl('r');
    assert_eq!(f.selected_in(f.bars().replace_field), Some(0..1));
}

#[test]
fn ctrl_f_and_ctrl_r_work_from_inside_the_toolbars() {
    let mut f = Fixture::new("abc\n");
    f.h.ctrl('r');
    f.h.press(KeyCode::Tab); // Up button
    f.h.ctrl('f');
    assert_eq!(f.bars_visible(), (true, false));
    assert_eq!(f.focused(), Some(f.bars().find_field));
    f.h.ctrl('r');
    assert_eq!(f.focused(), Some(f.bars().replace_field));
}

// ---- Tab order --------------------------------------------------------------------------------

#[test]
fn tab_order_of_the_find_toolbar_alone() {
    let mut f = Fixture::new("abc\n");
    f.h.ctrl('f');
    let b = f.bars();
    let expected = [b.up, b.down, b.match_case, b.close, b.find_field, b.up];
    for id in expected {
        f.h.press(KeyCode::Tab);
        assert_eq!(f.focused(), Some(id));
    }
    // And back with Shift+Tab.
    let expected = [
        b.find_field,
        b.close,
        b.match_case,
        b.down,
        b.up,
        b.find_field,
    ];
    for id in expected {
        f.h.key(key_shift_tab());
        assert_eq!(f.focused(), Some(id));
    }
}

#[test]
fn tab_order_with_the_replace_toolbar() {
    let mut f = Fixture::new("abc\n");
    f.h.ctrl('r');
    let b = f.bars();
    assert_eq!(f.focused(), Some(b.replace_field));
    let forward = [
        b.up,
        b.down,
        b.match_case,
        b.close,
        b.replace,
        b.replace_all,
        b.find_field,
        b.replace_field,
        b.up,
    ];
    for id in forward {
        f.h.press(KeyCode::Tab);
        assert_eq!(f.focused(), Some(id));
    }
    let backward = [
        b.replace_field,
        b.find_field,
        b.replace_all,
        b.replace,
        b.close,
        b.match_case,
        b.down,
        b.up,
        b.replace_field,
    ];
    for id in backward {
        f.h.key(key_shift_tab());
        assert_eq!(f.focused(), Some(id));
    }
}

#[test]
fn tab_order_changes_when_the_replace_toolbar_is_shown_and_hidden() {
    let mut f = Fixture::new("abc\n");
    let b = f.bars();
    f.h.ctrl('r');
    f.h.key(key_shift_tab());
    assert_eq!(f.focused(), Some(b.find_field));
    f.h.press(KeyCode::Tab);
    assert_eq!(
        f.focused(),
        Some(b.replace_field),
        "find field -> replace field"
    );
    f.h.ctrl('f');
    f.h.press(KeyCode::Tab);
    assert_eq!(
        f.focused(),
        Some(b.up),
        "find field -> Up when only the find toolbar is shown"
    );
}

#[test]
fn tab_in_the_editor_still_indents_when_the_toolbars_are_hidden_or_unfocused() {
    let mut f = Fixture::new("abc\n");
    f.h.press(KeyCode::Tab);
    assert_eq!(f.text(), "    abc\n");
    f.h.ctrl('f');
    f.h.press(KeyCode::Esc);
    f.h.press(KeyCode::Tab);
    assert_eq!(f.text(), "        abc\n");
}

// ---- Enter, F2/F3, Up/Down ----------------------------------------------------------------------

#[test]
fn enter_in_the_find_field_goes_to_the_next_match_excluding_the_current_one() {
    let mut f = Fixture::new("a b a b a\n");
    f.find("a");
    assert_eq!(f.cursor(), 0);
    f.h.press(KeyCode::Enter);
    assert_eq!(f.cursor(), 4);
    f.h.press(KeyCode::Enter);
    assert_eq!(f.cursor(), 8);
    f.h.press(KeyCode::Enter);
    assert_eq!(f.cursor(), 0, "wraps around");
    assert_eq!(f.info(), "(match 1 of 3)");
    assert_eq!(
        f.focused(),
        Some(f.bars().find_field),
        "focus stays in the field"
    );
}

#[test]
fn enter_in_an_empty_find_field_does_nothing() {
    let mut f = Fixture::new("abc\n");
    f.h.press(KeyCode::Right);
    f.h.ctrl('f');
    let before = f.cursor();
    f.h.press(KeyCode::Enter);
    assert_eq!(f.cursor(), before);
    assert_eq!(f.text(), "abc\n", "no newline was inserted either");
}

#[test]
fn f3_and_f2_move_to_the_next_and_previous_match_with_wrap_around() {
    let mut f = Fixture::new("a b a b a\n");
    f.find("a");
    f.press_f(3);
    assert_eq!(f.cursor(), 4);
    f.press_f(3);
    f.press_f(3);
    assert_eq!(f.cursor(), 0, "F3 wraps");
    f.press_f(2);
    assert_eq!(f.cursor(), 8, "F2 wraps backwards");
    f.press_f(2);
    assert_eq!(f.cursor(), 4);
}

#[test]
fn f2_and_f3_work_from_every_toolbar_widget_and_not_from_the_editor() {
    let mut f = Fixture::new("a b a b a\n");
    f.h.ctrl('r');
    f.h.key(key_shift_tab());
    f.h.type_text("a");
    assert_eq!(f.cursor(), 0);
    for _ in 0..7 {
        f.h.press(KeyCode::Tab);
        f.press_f(3);
    }
    assert_eq!(f.cursor(), 4, "7 more matches from 0: 4, 8, 0, 4, 8, 0, 4");
    // From the editor the function keys do nothing.
    f.click_editor(3, 2);
    let at = f.cursor();
    f.press_f(3);
    f.press_f(2);
    assert_eq!(f.cursor(), at);
}

#[test]
fn the_up_and_down_buttons_search_backwards_and_forwards() {
    let mut f = Fixture::new("a b a b a\n");
    f.find("a");
    f.h.press(KeyCode::Tab); // Up
    f.h.press(KeyCode::Enter);
    assert_eq!(f.cursor(), 8);
    f.h.press(KeyCode::Tab); // Down
    f.h.press(KeyCode::Enter);
    assert_eq!(f.cursor(), 0);
    f.h.press(KeyCode::Char(' '));
    assert_eq!(f.cursor(), 4, "Space activates a button too");
}

#[test]
fn editing_the_query_goes_to_the_next_match_including_the_current_position() {
    let mut f = Fixture::new("xx foo\nfoobar foo\n");
    f.h.press_n(KeyCode::Right, 3);
    f.h.ctrl('f');
    f.h.type_text("f");
    assert_eq!(f.cursor(), 3);
    f.h.type_text("oob");
    assert_eq!(f.cursor(), 7, "the first match at or after the cursor");
    f.h.press(KeyCode::Backspace);
    assert_eq!(f.cursor(), 7, "still on a match: stays");
}

#[test]
fn a_query_that_matches_nothing_does_not_move_the_cursor() {
    let mut f = Fixture::new("one two\n");
    f.h.press_n(KeyCode::Right, 2);
    f.find("z");
    assert_eq!(f.cursor(), 2);
    assert!(f.is_invalid());
}

// ---- Match Case -------------------------------------------------------------------------------

#[test]
fn toggling_match_case_reevaluates_the_query() {
    let mut f = Fixture::new("Foo foo\n");
    f.find("foo");
    assert_eq!(f.cursor(), 0);
    assert_eq!(f.info(), "(match 1 of 2)");
    f.h.press_n(KeyCode::Tab, 3); // Match Case
    assert_eq!(f.focused(), Some(f.bars().match_case));
    f.h.press(KeyCode::Char(' '));
    assert!(f.match_case());
    assert_eq!(
        f.cursor(),
        4,
        "moves to the next match, including the current position"
    );
    assert_eq!(f.info(), "(match 1 of 1)");
    f.h.press(KeyCode::Char(' '));
    assert!(!f.match_case());
    assert_eq!(f.info(), "(match 2 of 2)");
}

#[test]
fn toggling_match_case_to_a_query_without_matches_shows_the_no_match_style() {
    let mut f = Fixture::new("Foo\n");
    f.find("FOO");
    assert!(!f.is_invalid());
    f.h.press_n(KeyCode::Tab, 3);
    f.h.press(KeyCode::Enter);
    assert!(f.match_case());
    assert!(f.is_invalid());
    assert_eq!(f.info(), "(no matches)");
    assert_eq!(f.cursor(), 0, "not moved");
}

// ---- editor changes -----------------------------------------------------------------------------

#[test]
fn editor_changes_reevaluate_the_style_and_info_without_moving_the_cursor() {
    let mut f = Fixture::new("abc\nxyz\n");
    f.find("qq");
    assert!(f.is_invalid());
    f.click_editor(10, 2);
    let at = f.cursor();
    assert_eq!(at, 3);
    f.h.type_text("qq");
    assert_eq!(f.cursor(), at + 2, "the cursor is where typing left it");
    assert!(!f.is_invalid(), "the query matches now");
    assert_eq!(
        f.info(),
        "(1 match)",
        "the cursor is after the match, not on it"
    );
    f.h.press(KeyCode::Backspace);
    assert_eq!(f.cursor(), at + 1);
    assert!(f.is_invalid());
    assert_eq!(f.info(), "(no matches)");
    f.h.ctrl('z');
    assert!(!f.is_invalid(), "undo re-evaluates too");
}

#[test]
fn info_shows_the_count_while_the_cursor_is_not_on_a_match() {
    let mut f = Fixture::new("ab ab\nxyz\n");
    f.find("ab");
    assert_eq!(f.info(), "(match 1 of 2)");
    f.click_editor(8, 3);
    assert_eq!(f.info(), "(2 matches)");
    f.h.press(KeyCode::Home);
    f.h.press(KeyCode::Up);
    f.h.press_n(KeyCode::Right, 3);
    assert_eq!(f.info(), "(match 2 of 2)");
    let mut f = Fixture::new("ab xyz\n");
    f.find("ab");
    f.click_editor(8, 2);
    assert_eq!(f.info(), "(1 match)");
}

#[test]
fn the_selection_info_returns_when_the_find_toolbar_is_hidden() {
    let mut f = Fixture::new("abc abc\n");
    f.find("abc");
    f.h.press(KeyCode::Esc);
    assert_eq!(f.selection(), Some((3, 0)));
    assert_eq!(f.info(), "(selected chars: 3, lines: 1)");
}

// ---- Close and Esc ----------------------------------------------------------------------------

#[test]
fn esc_in_a_toolbar_closes_both_and_selects_the_match_with_the_cursor_at_its_start() {
    let mut f = Fixture::new("one two three\n");
    f.h.ctrl('r');
    f.h.key(key_shift_tab());
    f.h.type_text("two");
    assert_eq!(f.cursor(), 4);
    f.h.press(KeyCode::Esc);
    assert_eq!(f.bars_visible(), (false, false));
    assert_eq!(f.rows_of_toolbars(), 0);
    assert!(f.editor_focused());
    assert_eq!(
        f.selection(),
        Some((7, 4)),
        "anchor at the match end, cursor at its start"
    );
    assert!(!f.h.app.should_quit());
}

#[test]
fn the_close_button_does_the_same_as_esc() {
    let mut f = Fixture::new("one two three\n");
    f.find("TWO");
    f.h.press_n(KeyCode::Tab, 4); // Close
    assert_eq!(f.focused(), Some(f.bars().close));
    f.h.press(KeyCode::Enter);
    assert_eq!(f.bars_visible(), (false, false));
    assert!(f.editor_focused());
    assert_eq!(f.selection(), Some((7, 4)));
}

#[test]
fn closing_searches_from_the_cursor_and_does_not_wrap() {
    // The cursor is after the only match (it was moved by a click in the editor, then the focus
    // went back to the find field by a click on it): nothing is selected.
    let mut f = Fixture::new("two one\n");
    f.find("two");
    f.click_editor(10, 2);
    let field = f.centre(f.bars().find_field);
    f.click(field.0, field.1);
    assert_eq!(f.focused(), Some(f.bars().find_field));
    assert_eq!(f.cursor(), 7);
    f.h.press(KeyCode::Esc);
    assert_eq!(f.selection(), None);
    assert!(f.editor_focused());
    assert_eq!(f.cursor(), 7);

    // With a match after the cursor, that one is selected, not the first.
    let mut f = Fixture::new("two one two\n");
    f.find("two");
    f.click_editor(7, 2);
    assert_eq!(f.cursor(), 4);
    let field = f.centre(f.bars().find_field);
    f.click(field.0, field.1);
    f.h.press(KeyCode::Esc);
    assert_eq!(f.selection(), Some((11, 8)));
}

#[test]
fn esc_in_the_editor_hides_the_toolbars_without_selecting() {
    let mut f = Fixture::new("one two\n");
    f.h.ctrl('r');
    f.h.type_text("x");
    f.h.key(key_shift_tab());
    f.h.type_text("two");
    f.click_editor(3, 2);
    assert!(f.editor_focused());
    f.h.press(KeyCode::Esc);
    assert_eq!(f.bars_visible(), (false, false));
    assert_eq!(f.selection(), None);
    assert!(!f.h.app.should_quit());
    assert!(!f.h.app.ui().has_modal());
}

#[test]
fn the_esc_chain_hides_the_toolbars_before_the_unsaved_dialog_and_before_exiting() {
    // Unsaved text: toolbars first, then the dialog.
    let mut f = Fixture::new("abc\n");
    f.h.type_text("x");
    f.h.ctrl('f');
    f.click_editor(5, 2);
    f.h.press(KeyCode::Esc);
    assert_eq!(f.bars_visible(), (false, false));
    assert!(!f.h.app.ui().has_modal(), "no dialog yet");
    f.h.press(KeyCode::Esc);
    assert!(f.h.app.ui().has_modal(), "now the unsaved-changes dialog");
    assert!(!f.h.app.should_quit());

    // Saved text: toolbars first, then exit.
    let mut f = Fixture::new("abc\n");
    f.h.ctrl('f');
    f.click_editor(5, 2);
    f.h.press(KeyCode::Esc);
    assert!(!f.h.app.should_quit());
    f.h.press(KeyCode::Esc);
    assert!(f.h.app.should_quit());
}

#[test]
fn esc_in_a_toolbar_with_unsaved_changes_closes_the_toolbars_only() {
    let mut f = Fixture::new("abc\n");
    f.h.type_text("x");
    f.find("abc");
    f.h.press(KeyCode::Esc);
    assert_eq!(f.bars_visible(), (false, false));
    assert!(!f.h.app.ui().has_modal());
    assert!(!f.h.app.should_quit());
}

// ---- Replace ----------------------------------------------------------------------------------

impl Fixture {
    /// Ctrl+R with the find text `find` and the replacement `with`; the focus ends in the
    /// replace field.
    fn open_replace(&mut self, find: &str, with: &str) {
        self.h.ctrl('r');
        self.h.type_text(with);
        self.h.key(key_shift_tab());
        self.h.type_text(find);
        self.h.press(KeyCode::Tab);
        assert_eq!(self.focused(), Some(self.bars().replace_field));
    }
}

#[test]
fn enter_in_the_replace_field_replaces_the_current_match_and_moves_on() {
    let mut f = Fixture::new("a b a b\n");
    f.open_replace("a", "x");
    assert_eq!(f.cursor(), 0);
    f.h.press(KeyCode::Enter);
    assert_eq!(f.text(), "x b a b\n");
    assert_eq!(f.cursor(), 4, "on the next match");
    f.h.press(KeyCode::Enter);
    assert_eq!(f.text(), "x b x b\n");
    f.h.press(KeyCode::Enter);
    assert_eq!(f.text(), "x b x b\n", "nothing left to replace");
    assert_eq!(f.info(), "(no matches)");
    assert_eq!(f.focused(), Some(f.bars().replace_field));
}

#[test]
fn f4_and_the_replace_button_replace_one_match() {
    let mut f = Fixture::new("a a a\n");
    f.open_replace("a", "bb");
    f.press_f(4);
    assert_eq!(f.text(), "bb a a\n");
    f.h.press_n(KeyCode::Tab, 5); // Replace button
    assert_eq!(f.focused(), Some(f.bars().replace));
    f.h.press(KeyCode::Enter);
    assert_eq!(f.text(), "bb bb a\n");
}

#[test]
fn f5_and_the_replace_all_button_replace_everything() {
    let mut f = Fixture::new("a a a\nA\n");
    f.open_replace("a", "bb");
    f.press_f(5);
    assert_eq!(f.text(), "bb bb bb\nbb\n");

    let mut f = Fixture::new("a a a\nA\n");
    f.open_replace("a", "bb");
    f.h.press_n(KeyCode::Tab, 6); // Replace All button
    assert_eq!(f.focused(), Some(f.bars().replace_all));
    f.h.press(KeyCode::Enter);
    assert_eq!(f.text(), "bb bb bb\nbb\n");
}

#[test]
fn replace_all_respects_match_case() {
    let mut f = Fixture::new("a A a\n");
    f.open_replace("a", "x");
    f.h.press_n(KeyCode::Tab, 3); // Match Case
    f.h.press(KeyCode::Char(' '));
    f.press_f(5);
    assert_eq!(f.text(), "x A x\n");
}

#[test]
fn f4_and_f5_do_nothing_while_the_replace_toolbar_is_hidden() {
    let mut f = Fixture::new("a a\n");
    f.find("a");
    f.press_f(4);
    f.press_f(5);
    assert_eq!(f.text(), "a a\n");
}

#[test]
fn replace_all_inserts_the_replacement_literally_in_the_application() {
    let mut f = Fixture::new("x a y a\n");
    f.open_replace("a", "a\\1\\n");
    f.press_f(5);
    assert_eq!(f.text(), "x a\\1\\n y a\\1\\n\n");
    // And it reaches the disk like that.
    f.h.ctrl('s');
    assert_eq!(
        std::fs::read_to_string(&f.path).unwrap(),
        "x a\\1\\n y a\\1\\n\n"
    );
}

#[test]
fn replace_all_is_one_undo_step_in_the_application() {
    let mut f = Fixture::new("a a a\na a\n");
    f.open_replace("a", "bb");
    f.press_f(5);
    assert_eq!(f.text(), "bb bb bb\nbb bb\n");
    f.h.press(KeyCode::Esc); // close, focus the editor
    f.h.ctrl('z');
    assert_eq!(f.text(), "a a a\na a\n");
    assert!(!f.h.app.editor().is_unsaved());
    f.h.ctrl('y');
    assert_eq!(f.text(), "bb bb bb\nbb bb\n");
}

#[test]
fn replace_and_replace_all_are_blocked_in_a_read_only_buffer() {
    let mut f = Fixture::build("a a a\n", true, 80, 14);
    f.open_replace("a", "x");
    f.h.press(KeyCode::Enter);
    f.press_f(4);
    f.press_f(5);
    assert_eq!(f.text(), "a a a\n");
    assert_eq!(f.cursor(), 0);
    assert_eq!(f.h.app.editor().buffer().revision(), 0);
    // Finding still works.
    f.h.key(key_shift_tab());
    f.h.press(KeyCode::Enter);
    assert_eq!(f.cursor(), 2);
}

#[test]
fn the_mind_blown_easter_egg_triggers_for_equal_texts_with_matches_and_match_case() {
    let mut f = Fixture::new("Mind mind\n");
    f.open_replace("Mind", "Mind");
    // Match Case is off: an ordinary replacement.
    f.press_f(4);
    assert!(f.h.app.mind_blown().is_none());
    f.h.press_n(KeyCode::Tab, 3);
    f.h.press(KeyCode::Char(' ')); // Match Case on
    f.press_f(4);
    assert!(f.h.app.mind_blown().is_some(), "Replace");
    assert_eq!(f.text(), "Mind mind\n");
    f.h.press(KeyCode::Esc);
    assert!(f.h.app.mind_blown().is_none());
    f.press_f(5);
    assert!(f.h.app.mind_blown().is_some(), "Replace All too");
    assert_eq!(f.text(), "Mind mind\n");
    // Different replacement text: no egg.
    let mut f = Fixture::new("Mind mind\n");
    f.open_replace("Mind", "mind");
    f.h.press_n(KeyCode::Tab, 3);
    f.h.press(KeyCode::Char(' '));
    f.press_f(4);
    assert!(f.h.app.mind_blown().is_none());
    // No matches: no egg.
    let mut f = Fixture::new("abc\n");
    f.open_replace("Mind", "Mind");
    f.h.press_n(KeyCode::Tab, 3);
    f.h.press(KeyCode::Char(' '));
    f.press_f(4);
    assert!(f.h.app.mind_blown().is_none());
}

// ---- clipboard, mouse, odd sizes ----------------------------------------------------------------

#[test]
fn the_find_field_uses_the_shared_clipboard() {
    use igel::widgets::ClipboardProvider;
    let mut f = Fixture::new("hello world\n");
    f.h.ctrl('f');
    f.h.type_text("hello");
    f.h.ctrl('a');
    f.h.ctrl('c');
    assert_eq!(f.clipboard.text().as_deref(), Some("hello"));
    f.h.ctrl('x');
    assert_eq!(f.find_text(), "");
    f.h.ctrl('v');
    f.h.ctrl('v');
    assert_eq!(f.find_text(), "hellohello");
    // The editor's clipboard is the same: copy from the text, paste into the field.
    f.h.press(KeyCode::Esc);
    f.h.key(Key::shift(KeyCode::Right));
    f.h.key(Key::shift(KeyCode::Right));
    f.h.ctrl('c');
    assert_eq!(f.clipboard.text().as_deref(), Some("he"));
    f.h.ctrl('f');
    f.h.ctrl('v');
    assert_eq!(f.find_text(), "he");
}

#[test]
fn pasting_multiple_lines_into_the_find_field_keeps_it_one_line() {
    let mut f = Fixture::new("a b\nc\n");
    f.h.ctrl('f');
    f.h.paste("a\nb");
    assert_eq!(f.find_text(), "a b");
    assert_eq!(f.info(), "(match 1 of 1)");
}

#[test]
fn clicking_the_buttons_works() {
    let mut f = Fixture::new("a b a b a\n");
    f.find("a");
    assert_eq!(f.cursor(), 0);
    let down = f.centre(f.bars().down);
    f.click(down.0, down.1);
    assert_eq!(f.cursor(), 4);
    assert_eq!(
        f.focused(),
        Some(f.bars().down),
        "a click focuses the button"
    );
    let up = f.centre(f.bars().up);
    f.click(up.0, up.1);
    assert_eq!(f.cursor(), 0);
    let case = f.centre(f.bars().match_case);
    f.click(case.0, case.1);
    assert!(f.match_case());
    let close = f.centre(f.bars().close);
    f.click(close.0, close.1);
    assert_eq!(f.bars_visible(), (false, false));
    assert!(f.editor_focused());
    assert_eq!(f.selection(), Some((1, 0)));
}

#[test]
fn clicking_the_replace_buttons_works() {
    let mut f = Fixture::new("a a\n");
    f.open_replace("a", "b");
    let replace = f.centre(f.bars().replace);
    f.click(replace.0, replace.1);
    assert_eq!(f.text(), "b a\n");
    let all = f.centre(f.bars().replace_all);
    f.click(all.0, all.1);
    assert_eq!(f.text(), "b b\n");
}

#[test]
fn clicking_into_the_find_field_focuses_it() {
    let mut f = Fixture::new("abc\n");
    f.h.ctrl('f');
    f.click_editor(5, 2);
    let field = f.centre(f.bars().find_field);
    f.click(field.0, field.1);
    assert_eq!(f.focused(), Some(f.bars().find_field));
}

#[test]
fn the_toolbars_survive_tiny_screens() {
    for (w, h) in [(1, 1), (10, 4), (20, 8), (30, 5), (12, 12)] {
        let mut f = Fixture::sized("abc abc\n", w, h);
        f.h.ctrl('r');
        f.h.type_text("a");
        f.h.press(KeyCode::Tab);
        f.h.press(KeyCode::F(3));
        f.h.press(KeyCode::Esc);
    }
}

#[test]
fn non_ascii_queries_work_end_to_end() {
    let mut f = Fixture::new("İstanbul ß STRASSE straße 🐵\n");
    f.find("ẞ");
    assert_eq!(f.info(), "(match 1 of 2)");
    assert_eq!(f.cursor(), 9);
    f.h.ctrl('a');
    f.h.type_text("i");
    assert_eq!(f.cursor(), 0, "İ matches i; the search wrapped to it");
    assert_eq!(f.info(), "(match 1 of 1)");
    f.h.ctrl('a');
    f.h.type_text("🐵");
    assert_eq!(f.info(), "(match 1 of 1)");
    assert_eq!(f.cursor(), 26);
}

#[test]
fn typing_in_the_toolbar_fields_inserts_text_without_auto_pairing() {
    // Ported from `test_handle_char`: `{` is not paired in a toolbar, `a` goes at the cursor.
    let mut f = Fixture::new("abc\n");
    f.h.ctrl('r');
    f.h.type_text("{");
    assert_eq!(f.field_text(f.bars().replace_field), "{");
    f.h.type_text("(\"");
    assert_eq!(f.field_text(f.bars().replace_field), "{(\"");
    f.h.key(key_shift_tab());
    f.h.type_text("b");
    f.h.press(KeyCode::Home);
    f.h.type_text("a");
    assert_eq!(f.find_text(), "ab");
    f.h.press(KeyCode::Backspace);
    assert_eq!(f.find_text(), "b", "Backspace deletes one char");
    assert_eq!(f.text(), "abc\n", "the editor was not touched");
}
