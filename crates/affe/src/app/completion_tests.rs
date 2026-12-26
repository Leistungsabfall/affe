//! Tests of the completion driven through the whole application: keys in; text, popup, screen
//! and undo history out.

use std::path::{Path, PathBuf};
use std::time::Instant;

use igel::widgets::MemoryClipboard;
use igel::{App, Event, Key, KeyCode, Modifiers, MouseButton, MouseEvent, MouseKind, Rect};

use super::{AffeApp, AppOptions};
use crate::clipboard::SharedClipboard;
use crate::testutil::Harness;

/// `foo` is completed from these words (sorted: `foobar`, `food`, `Foo2`, `bar_foo`).
const DOC: &str = "foobar Foo2 food bar_foo\n";

struct Fx {
    h: Harness<AffeApp>,
}

impl Fx {
    fn build(text: &str, read_only: bool, width: u16, height: u16) -> Fx {
        let app = AffeApp::new(AppOptions {
            path: PathBuf::from(Path::new("notes.txt")),
            text: text.to_owned(),
            read_only,
            emoji: "🐵",
            clipboard: SharedClipboard::new(MemoryClipboard::new()),
        });
        Fx {
            // One row taller than asked for: the permanent menu bar takes the first row, so
            // the rest has the size the test asks for.
            h: Harness::new(app, width, height + 1),
        }
    }

    /// An editor on `text` with the cursor at its end.
    fn at_end(text: &str, width: u16, height: u16) -> Fx {
        let mut f = Fx::build(text, false, width, height);
        f.h.key(Key::ctrl(KeyCode::End));
        f
    }

    /// `DOC` with `foo` typed at the end (a 40x10 screen).
    fn foo() -> Fx {
        let mut f = Fx::at_end(DOC, 40, 10);
        f.h.type_text("foo");
        f
    }

    fn ctrl_space(&mut self) {
        self.h.key(Key::ctrl(KeyCode::Char(' ')));
    }

    fn text(&self) -> String {
        self.h.app.editor().buffer().text()
    }

    /// The text of the last line.
    fn last_line(&self) -> String {
        let buf = self.h.app.editor().buffer();
        buf.line(buf.line_count() - 1).unwrap()
    }

    fn undo_depth(&self) -> usize {
        self.h.app.editor().buffer().undo_depth()
    }

    fn redo_depth(&self) -> usize {
        self.h.app.editor().buffer().redo_depth()
    }

    fn items(&self) -> Option<Vec<String>> {
        self.h.app.completion_popup().map(|p| p.0)
    }

    fn selected(&self) -> Option<usize> {
        self.h.app.completion_popup().and_then(|p| p.1)
    }

    fn rect(&self) -> Option<Rect> {
        self.h.app.completion_popup().map(|p| p.2)
    }

    fn active(&self) -> bool {
        self.h.app.editor().completion_active()
    }

    fn quit(&self) -> bool {
        self.h.app.should_quit()
    }

    fn click(&mut self, x: u16, y: u16) {
        let time = Instant::now();
        for kind in [
            MouseKind::Down(MouseButton::Left),
            MouseKind::Up(MouseButton::Left),
        ] {
            self.h.send(Event::Mouse(MouseEvent {
                kind,
                x,
                y,
                mods: Modifiers::NONE,
                time,
            }));
        }
    }
}

// ---- opening, browsing, closing ----------------------------------------------------------------

#[test]
fn ctrl_space_opens_the_popup_below_the_cursor_without_selecting() {
    let mut f = Fx::foo();
    assert_eq!(f.items(), None, "typing alone does not open it");
    f.ctrl_space();
    assert_eq!(f.items().unwrap(), ["foobar", "food", "Foo2", "bar_foo"]);
    assert_eq!(f.selected(), None);
    assert!(f.active());
    assert_eq!(f.last_line(), "foo");
    // Anchored at the cursor cell: the next row, the same column, as wide as the longest item
    // plus a space on each side and the scrollbar column.
    let (cx, cy) = f.h.tb.cursor().unwrap();
    let rect = f.rect().unwrap();
    assert_eq!(
        (rect.x, rect.y, rect.width, rect.height),
        (cx, cy + 1, 10, 4)
    );
    insta::assert_snapshot!("popup_below_the_cursor", f.h.snapshot());
}

#[test]
fn tab_and_down_select_the_next_item_and_shift_tab_and_up_the_previous() {
    let mut f = Fx::foo();
    f.ctrl_space();
    let before = f.undo_depth();
    for (key, line, selected) in [
        (Key::plain(KeyCode::Tab), "foobar", Some(0)),
        (Key::plain(KeyCode::Down), "food", Some(1)),
        (Key::plain(KeyCode::Tab), "Foo2", Some(2)),
        (Key::plain(KeyCode::Down), "bar_foo", Some(3)),
        (Key::plain(KeyCode::Tab), "foo", None), // past the end: the original text
        (Key::plain(KeyCode::Up), "bar_foo", Some(3)), // before the start: the last item
        (Key::plain(KeyCode::BackTab), "Foo2", Some(2)),
        (
            Key::new(KeyCode::BackTab, Modifiers::SHIFT),
            "food",
            Some(1),
        ),
        (Key::plain(KeyCode::Up), "foobar", Some(0)),
        (Key::plain(KeyCode::Up), "foo", None),
        (Key::ctrl(KeyCode::Char(' ')), "foobar", Some(0)),
        (Key::ctrl(KeyCode::Char(' ')), "food", Some(1)),
    ] {
        f.h.key(key);
        assert_eq!(
            (f.last_line().as_str(), f.selected()),
            (line, selected),
            "{key:?}"
        );
        assert!(f.items().is_some(), "the popup stays open while browsing");
    }
    // The cursor follows the inserted text and nothing was typed or newline'd.
    let buf = f.h.app.editor().buffer();
    assert_eq!(buf.cursor(), buf.len_chars());
    assert_eq!(f.text(), format!("{DOC}food"));
    // Browsing left one undo step (the inserted item) and no redo entry.
    assert_eq!((f.undo_depth(), f.redo_depth()), (before + 1, 0));
}

#[test]
fn the_selected_item_is_highlighted_and_the_popup_stays_in_place() {
    let mut f = Fx::foo();
    f.ctrl_space();
    let opened = f.rect().unwrap();
    f.h.press(KeyCode::Tab);
    f.h.press(KeyCode::Tab);
    assert_eq!(f.selected(), Some(1));
    let (cx, _) = f.h.tb.cursor().unwrap();
    assert!(cx > opened.x, "the inserted item moved the cursor");
    assert_eq!(
        f.rect().unwrap(),
        opened,
        "anchored where the cursor was when it opened"
    );
    insta::assert_snapshot!("popup_second_item_selected", f.h.snapshot());
}

#[test]
fn enter_closes_the_popup_keeping_the_text_and_inserts_no_newline() {
    let mut f = Fx::foo();
    f.ctrl_space();
    f.h.press(KeyCode::Tab);
    f.h.press(KeyCode::Tab);
    let lines = f.h.app.editor().buffer().line_count();
    f.h.press(KeyCode::Enter);
    assert_eq!(f.items(), None);
    assert!(!f.active());
    assert_eq!(f.last_line(), "food");
    assert_eq!(f.h.app.editor().buffer().line_count(), lines);
    // The next Enter is a plain newline again.
    f.h.press(KeyCode::Enter);
    assert_eq!(f.h.app.editor().buffer().line_count(), lines + 1);
}

#[test]
fn enter_without_a_selection_closes_too() {
    let mut f = Fx::foo();
    f.ctrl_space();
    f.h.press(KeyCode::Enter);
    assert_eq!(
        (f.items(), f.active(), f.last_line().as_str()),
        (None, false, "foo")
    );
}

#[test]
fn the_cursor_is_behind_the_inserted_suggestion_also_without_a_prefix() {
    let mut f = Fx::at_end(DOC, 40, 10);
    f.h.type_text("x = ");
    f.ctrl_space();
    f.h.press(KeyCode::Down);
    assert_eq!(f.last_line(), "x = bar_foo");
    assert_eq!(f.h.app.editor().buffer().cursor_line_col().1, 11);
    // Browsing on and accepting keeps it behind the item; typing continues there.
    f.h.press(KeyCode::Down);
    f.h.press(KeyCode::Enter);
    assert_eq!(f.last_line(), "x = Foo2");
    f.h.type_text("!");
    assert_eq!(f.last_line(), "x = Foo2!");
    // Picking with a click too.
    f.h.type_text(" ");
    f.ctrl_space();
    let rect = f.rect().unwrap();
    f.click(rect.x + 1, rect.y);
    assert_eq!(f.last_line(), "x = Foo2! bar_foo");
    assert_eq!(f.h.app.editor().buffer().cursor_line_col().1, 17);
}

#[test]
fn an_accepted_suggestion_is_a_single_undo_step_that_restores_the_prefix() {
    let mut f = Fx::foo();
    f.ctrl_space();
    let typed = f.undo_depth();
    f.h.press(KeyCode::Tab);
    f.h.press(KeyCode::Tab);
    f.h.press(KeyCode::Enter);
    assert_eq!(f.undo_depth(), typed + 1);
    f.h.ctrl('z');
    assert_eq!(f.last_line(), "foo");
    assert_eq!(f.undo_depth(), typed);
    f.h.ctrl('y');
    assert_eq!(f.last_line(), "food");
}

#[test]
fn escape_cancels_restoring_the_text_without_undo_residue_and_without_quitting() {
    let mut f = Fx::foo();
    f.ctrl_space();
    let (undo, redo) = (f.undo_depth(), f.redo_depth());
    f.h.press(KeyCode::Tab);
    f.h.press(KeyCode::Tab);
    f.h.press(KeyCode::Esc);
    assert_eq!(f.items(), None);
    assert!(!f.active());
    assert_eq!(f.last_line(), "foo");
    assert_eq!((f.undo_depth(), f.redo_depth()), (undo, redo));
    assert!(!f.quit());
    assert!(f.h.app.ui().floats().is_empty(), "no dialog either");
}

#[test]
fn escape_cancels_the_completion_before_closing_the_toolbars_before_the_unsaved_dialog() {
    let mut f = Fx::foo();
    f.h.ctrl('f'); // the find toolbar, focus in its field
    // Back in the editor (a click moves the focus on release and the cursor), flag set.
    f.click(3, 2);
    f.click(3 + 2 + 3, 3);
    f.ctrl_space();
    assert!(f.active());
    f.h.press(KeyCode::Tab);
    assert_eq!(f.last_line(), "foobar");
    // 1. The completion: the text is restored, the toolbar stays.
    f.h.press(KeyCode::Esc);
    assert_eq!(f.last_line(), "foo");
    assert!(f.h.lines().iter().any(|l| l.contains("Find:")));
    // 2. The toolbar.
    f.h.press(KeyCode::Esc);
    assert!(!f.h.lines().iter().any(|l| l.contains("Find:")));
    // 3. The unsaved changes dialog, 4. the exit.
    f.h.press(KeyCode::Esc);
    assert!(f.h.lines().iter().any(|l| l.contains("Unsaved changes")));
    assert!(!f.quit());
}

#[test]
fn escape_exits_when_nothing_else_is_open_and_the_text_is_saved() {
    let mut f = Fx::build(DOC, false, 40, 10);
    f.ctrl_space();
    assert!(f.active(), "Ctrl+Space sets the flag even without a popup");
    f.h.press(KeyCode::Esc);
    assert!(
        !f.quit(),
        "the Esc was used up by cancelling the completion"
    );
    f.h.press(KeyCode::Esc);
    assert!(f.quit());
}

// ---- updating while typing ---------------------------------------------------------------------

#[test]
fn typing_word_chars_while_active_updates_the_suggestions() {
    let mut f = Fx::foo();
    f.ctrl_space();
    f.h.type_text("o");
    assert_eq!(f.items(), None, "`fooo` matches nothing");
    assert!(f.active());
    f.h.press(KeyCode::Backspace);
    // Backspace drops the popup and keeps the flag; the next word char brings it back.
    assert_eq!(f.items(), None);
    f.h.type_text("b");
    assert_eq!(f.items().unwrap(), ["foobar"]);
}

#[test]
fn typing_after_browsing_continues_from_the_inserted_text() {
    let mut f = Fx::foo();
    f.ctrl_space();
    f.h.press(KeyCode::Tab); // `foobar`
    f.h.type_text("2");
    assert_eq!(f.last_line(), "foobar2");
    assert_eq!(f.items(), None);
    assert!(f.active());
}

#[test]
fn typing_a_non_word_char_ends_the_completion() {
    let mut f = Fx::foo();
    f.ctrl_space();
    f.h.type_text(" ");
    assert_eq!((f.items(), f.active()), (None, false));
    // Typing a word char afterwards does not reopen it.
    f.h.type_text("fo");
    assert_eq!(f.items(), None);
}

#[test]
fn the_popup_updates_after_every_typed_char_and_ends_on_punctuation() {
    let mut f = Fx::at_end("alpha alpine alto\n", 40, 10);
    f.ctrl_space();
    assert_eq!(f.items().unwrap(), ["alpha", "alpine", "alto"]);
    f.h.type_text("a");
    assert_eq!(f.items().unwrap(), ["alpha", "alpine", "alto"]);
    f.h.type_text("l");
    f.h.type_text("p");
    assert_eq!(f.items().unwrap(), ["alpha", "alpine"]);
    f.h.type_text("i");
    assert_eq!(f.items().unwrap(), ["alpine"]);
    f.h.type_text(".");
    assert_eq!((f.items(), f.active()), (None, false));
}

#[test]
fn moving_the_cursor_drops_the_popup_but_python_keeps_the_flag() {
    let mut f = Fx::foo();
    f.ctrl_space();
    f.h.press(KeyCode::Left);
    assert_eq!(f.items(), None);
    assert!(f.active());
    f.h.press(KeyCode::End);
    f.h.type_text("b"); // the flag is still set: the popup is back
    assert_eq!(f.items().unwrap(), ["foobar"]);
    // And Esc cancels the (invisible) completion instead of exiting.
    f.h.press(KeyCode::Left);
    f.h.press(KeyCode::Esc);
    assert!(!f.active());
    assert!(!f.quit());
}

#[test]
fn keys_with_a_popup_do_not_also_edit() {
    let mut f = Fx::foo();
    f.ctrl_space();
    let before = f.text();
    f.h.press(KeyCode::Up); // previous: the last item, not a cursor move
    assert_eq!(f.last_line(), "bar_foo");
    f.h.press(KeyCode::Up);
    f.h.press(KeyCode::BackTab);
    assert_eq!(f.last_line(), "food");
    f.h.press(KeyCode::Enter);
    assert_eq!(f.text(), format!("{DOC}food"));
    assert_ne!(f.text(), before);
    // Without a popup the same keys edit: Tab inserts spaces.
    f.h.press(KeyCode::Tab);
    assert_eq!(f.last_line(), "food    ");
}

#[test]
fn a_bracketed_paste_while_active_refreshes_the_suggestions() {
    let mut f = Fx::foo();
    f.ctrl_space();
    f.h.paste("b");
    assert_eq!(f.items().unwrap(), ["foobar"]);
    f.h.paste(" ");
    assert_eq!((f.items(), f.active()), (None, false));
}

#[test]
fn a_click_on_the_editor_drops_the_popup() {
    let mut f = Fx::foo();
    f.ctrl_space();
    f.click(3 + 2 + 1, 2);
    assert_eq!(f.items(), None);
    assert_eq!(f.last_line(), "foo");
}

#[test]
fn a_click_on_an_item_inserts_it_and_closes_the_popup() {
    let mut f = Fx::foo();
    f.ctrl_space();
    let rect = f.rect().unwrap();
    f.click(rect.x + 2, rect.y + 2); // `Foo2`
    assert_eq!(f.last_line(), "Foo2");
    assert_eq!(f.items(), None);
    assert!(f.active(), "Python keeps the flag after a click");
}

// ---- when nothing happens ----------------------------------------------------------------------

#[test]
fn no_suggestions_means_no_popup() {
    let mut f = Fx::at_end("zzz\n", 40, 10);
    f.h.type_text("zq");
    f.ctrl_space();
    assert_eq!(f.items(), None);
    assert!(f.active());
    insta::assert_snapshot!("no_suggestions_no_popup", f.h.snapshot());
}

#[test]
fn a_read_only_file_never_starts_a_completion() {
    let mut f = Fx::build("foobar foo", true, 40, 10);
    f.h.key(Key::ctrl(KeyCode::End));
    f.ctrl_space();
    assert_eq!(f.items(), None);
    assert!(!f.active());
    f.h.press(KeyCode::Esc);
    assert!(f.quit(), "the Esc was not used up");
}

#[test]
fn ctrl_space_in_the_find_field_does_not_touch_the_editor_completion() {
    let mut f = Fx::foo();
    f.h.ctrl('f');
    f.ctrl_space();
    assert_eq!(f.items(), None);
    assert!(!f.active());
}

#[test]
fn the_popup_is_hidden_while_the_find_field_has_the_focus() {
    let mut f = Fx::foo();
    f.ctrl_space();
    assert!(f.items().is_some());
    f.h.ctrl('f');
    assert_eq!(f.items(), None);
}

// ---- placement ---------------------------------------------------------------------------------

#[test]
fn near_the_bottom_edge_the_popup_flips_above_the_cursor() {
    let mut f = Fx::at_end("foobar food Foo2 bar_foo\nb\nc\nd\n", 30, 7);
    f.h.type_text("foo");
    f.ctrl_space();
    let (cx, cy) = f.h.tb.cursor().unwrap();
    let rect = f.rect().unwrap();
    assert_eq!(rect.y + rect.height, cy, "directly above the cursor row");
    assert_eq!(rect.x, cx);
    insta::assert_snapshot!("popup_flipped_above", f.h.snapshot());
}

#[test]
fn more_than_sixteen_items_scroll_with_a_scrollbar_and_keep_the_selection_in_view() {
    let words: String = (0..24).map(|i| format!("item{i:02} ")).collect();
    let mut f = Fx::at_end(&format!("{words}\n"), 40, 24);
    f.h.type_text("it");
    f.ctrl_space();
    assert_eq!(f.items().unwrap().len(), 24);
    assert_eq!(f.rect().unwrap().height, 16);
    // Every item can be reached, and the selected one is inside the box.
    for n in 0..24 {
        f.h.press(KeyCode::Down);
        assert_eq!(f.last_line(), format!("item{n:02}"));
    }
    insta::assert_snapshot!("popup_scrolled_to_the_end", f.h.snapshot());
    f.h.press(KeyCode::Down); // back to the original text
    assert_eq!(f.last_line(), "it");
}

#[test]
fn the_scrollbar_of_the_popup_can_be_dragged() {
    let words: String = (0..40).map(|i| format!("item{i:02} ")).collect();
    let mut f = Fx::at_end(&format!("{words}\n"), 40, 24);
    f.h.type_text("it");
    f.ctrl_space();
    let r = f.rect().unwrap();
    let rows = usize::from(r.height);
    assert!(rows < 40, "the popup scrolls");
    let bar = r.x + r.width - 1;
    let send = |f: &mut Fx, kind, y| {
        f.h.send(Event::Mouse(MouseEvent {
            kind,
            x: bar,
            y,
            mods: Modifiers::NONE,
            time: Instant::now(),
        }));
    };
    let first_row = |f: &Fx| {
        f.h.lines()[usize::from(r.y)][usize::from(r.x)..]
            .trim()
            .to_owned()
    };
    assert!(first_row(&f).starts_with("item00"));
    send(&mut f, MouseKind::Down(MouseButton::Left), r.y);
    send(&mut f, MouseKind::Drag(MouseButton::Left), r.y + 40);
    send(&mut f, MouseKind::Up(MouseButton::Left), r.y + 40);
    // The last page of the 40 items is shown; nothing is selected or inserted.
    let last_page = format!("item{:02}", 40 - rows);
    assert!(first_row(&f).starts_with(&last_page), "{:?}", first_row(&f));
    assert_eq!(f.selected(), None);
    assert_eq!(f.last_line(), "it");
    assert!(f.active(), "the popup stays open");
}

#[test]
fn the_popup_sits_at_the_cursor_of_a_wrapped_line_behind_the_margins() {
    // 30 columns: 3 for the line numbers, 2 for the git prefix, 2 for the scrollbar and the
    // minimap: a 23-column text area.
    let text = "foobar food Foo2 bar_foo and then some more words to wrap\n";
    let mut f = Fx::at_end(text, 30, 10);
    f.h.type_text("foo");
    f.ctrl_space();
    let (cx, cy) = f.h.tb.cursor().unwrap();
    let rect = f.rect().unwrap();
    assert!(cx > 5, "behind the margin and the git prefix");
    assert_eq!((rect.x, rect.y), (cx, cy + 1));
    insta::assert_snapshot!("popup_on_a_wrapped_line", f.h.snapshot());
}

#[test]
fn a_popup_at_the_right_edge_is_shifted_left_to_fit() {
    let mut f = Fx::at_end("foobar\n", 12, 10);
    f.h.type_text("foo");
    f.ctrl_space();
    let (cx, _) = f.h.tb.cursor().unwrap();
    let rect = f.rect().unwrap();
    assert_eq!(rect.width, 9);
    assert!(
        rect.x < cx && rect.x + rect.width <= 12,
        "{rect:?} for a cursor at {cx}"
    );
    insta::assert_snapshot!("popup_shifted_left_at_the_right_edge", f.h.snapshot());
}

// ---- the index follows the edits ---------------------------------------------------------------

#[test]
fn words_typed_or_deleted_after_the_first_use_are_proposed_or_dropped() {
    let mut f = Fx::at_end("alpha\n", 40, 10);
    f.h.type_text("al");
    f.ctrl_space();
    assert_eq!(f.items().unwrap(), ["alpha"]);
    f.h.press(KeyCode::Esc);
    // A new word on a line above, a deleted one below.
    f.h.key(Key::ctrl(KeyCode::Home));
    f.h.type_text("alder ");
    f.h.key(Key::ctrl(KeyCode::End));
    f.ctrl_space();
    assert_eq!(f.items().unwrap(), ["alder", "alpha"]);
    f.h.press(KeyCode::Esc);
    f.h.key(Key::ctrl(KeyCode::Home));
    for _ in 0..6 {
        f.h.press(KeyCode::Delete);
    }
    f.h.key(Key::ctrl(KeyCode::End));
    f.ctrl_space();
    assert_eq!(f.items().unwrap(), ["alpha"]);
}
