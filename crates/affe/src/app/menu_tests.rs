//! The F7 menu, its actions and the dialogs it opens (Requirements 34.1 to 34.4, 3.4, 35.4).

use std::path::PathBuf;
use std::time::Instant;

use igel::widgets::{LineInput, MemoryClipboard, ScrollView};
use igel::{
    App, Event, Key, KeyCode, Modifiers, MouseButton, MouseEvent, MouseKind, WheelDirection,
};

use super::{AffeApp, AppEvent, AppOptions};
use crate::clipboard::SharedClipboard;
use crate::dialogs::about;
use crate::dialogs::help::{HelpPage, readme_text};
use crate::file::testutil::TempDir;
use crate::menu;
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
        Fixture::sized(content, 80, 30)
    }

    fn sized(content: &str, width: u16, height: u16) -> Fixture {
        let dir = TempDir::new();
        let path = dir.join("notes.txt");
        std::fs::write(&path, content).unwrap();
        let clipboard = SharedClipboard::new(MemoryClipboard::new());
        let app = AffeApp::new(AppOptions {
            path: path.clone(),
            text: content.to_owned(),
            read_only: false,
            emoji: "🐵",
            clipboard: clipboard.clone(),
        });
        Fixture {
            h: Harness::new(app, width, height),
            path,
            clipboard,
            _dir: dir,
        }
    }

    /// A fixture whose top bar shows a stable path (for snapshots).
    fn for_snapshot(content: &str, width: u16, height: u16) -> Fixture {
        let mut f = Fixture::sized(content, width, height);
        f.h = Harness::new(
            AffeApp::new(AppOptions {
                path: PathBuf::from("notes.txt"),
                text: content.to_owned(),
                read_only: false,
                emoji: "🐵",
                clipboard: f.clipboard.clone(),
            }),
            width,
            height,
        );
        f
    }

    fn text(&self) -> String {
        self.h.app.editor().buffer().text()
    }

    fn selection(&self) -> Option<String> {
        let editor = self.h.app.editor();
        let range = editor.buffer().selection_range()?;
        Some(editor.buffer().rope().slice(range).to_string())
    }

    fn cursor(&self) -> usize {
        self.h.app.editor().buffer().cursor()
    }

    fn menu_state(&self) -> (Option<usize>, Option<usize>) {
        self.h.app.menu().state()
    }

    fn menu_open(&self) -> bool {
        self.h.app.menu().is_open(self.h.app.ui())
    }

    /// Whether the editor has the keyboard focus.
    fn editor_focused(&self) -> bool {
        self.h.app.ui().focused() == Some(self.h.app.editor_id())
    }

    fn dialog_open(&self) -> bool {
        self.h.app.ui().has_modal()
    }

    /// The scroll view of an open help dialog (it has the focus).
    fn scroll_view(&self) -> &ScrollView {
        let ui = self.h.app.ui();
        ui.get::<ScrollView>(ui.focused().expect("a focused widget"))
            .expect("the scroll view of a help dialog has the focus")
    }

    fn f7(&mut self) {
        self.h.press(KeyCode::F(7));
    }

    /// F7, then Right and Down to menu `menu` / item `item` (no Enter).
    fn select(&mut self, menu: usize, item: usize) {
        self.f7();
        for _ in 0..menu {
            self.h.press(KeyCode::Right);
        }
        for _ in 0..40 {
            if self.menu_state() == (Some(menu), Some(item)) {
                return;
            }
            self.h.press(KeyCode::Down);
        }
        panic!(
            "item {item} of menu {menu} not reached: {:?}",
            self.menu_state()
        );
    }

    /// Chooses an item with the keyboard.
    fn choose(&mut self, menu: usize, item: usize) {
        self.select(menu, item);
        self.h.press(KeyCode::Enter);
    }

    fn mouse(&mut self, kind: MouseKind, x: u16, y: u16) {
        self.h.send(Event::Mouse(MouseEvent {
            kind,
            x,
            y,
            mods: Modifiers::NONE,
            time: Instant::now(),
        }));
    }

    fn click(&mut self, x: u16, y: u16) {
        self.mouse(MouseKind::Down(MouseButton::Left), x, y);
        self.mouse(MouseKind::Up(MouseButton::Left), x, y);
    }

    fn wheel(&mut self, direction: WheelDirection, x: u16, y: u16) {
        self.mouse(
            MouseKind::Wheel {
                direction,
                count: 1,
            },
            x,
            y,
        );
    }

    /// The row index of the first screen line that contains `needle`.
    fn row_of(&self, needle: &str) -> Option<u16> {
        self.h
            .lines()
            .iter()
            .position(|l| l.contains(needle))
            .map(|r| r as u16)
    }

    /// The screen as one string.
    fn screen(&self) -> String {
        self.h.lines().join("\n")
    }
}

// ---- F7 and the bar --------------------------------------------------------------------------

const BAR: &str = " File  Edit  View  Help";

#[test]
fn the_menu_bar_is_always_the_first_row_and_f7_moves_the_focus() {
    let mut f = Fixture::new("abc\n");
    // Visible from the start, above the top status bar, with no title highlighted.
    assert!(f.h.lines()[0].starts_with(BAR), "{:?}", f.h.lines()[0]);
    assert!(f.h.lines()[1].contains("notes.txt"), "{:?}", f.h.lines()[1]);
    assert!(f.editor_focused());
    assert!(!f.menu_open());
    assert_eq!(
        crate::testutil::describe(f.h.tb.style_at(1, 0)),
        "#cccccc on #333333"
    );
    let before = f.h.lines();

    // F7 focuses the bar: the first title is selected and its menu is shown, no item selected.
    f.f7();
    assert!(f.menu_open());
    assert_eq!(
        f.menu_state(),
        (Some(0), None),
        "the File menu, nothing selected"
    );
    assert!(f.h.lines()[0].starts_with(BAR), "{:?}", f.h.lines()[0]);
    // The menu covers the left of the top status bar (how much of the path depends on the length
    // of the temporary directory); right of its border the row is unchanged.
    let row: Vec<char> = f.h.lines()[1].chars().collect();
    let edge = row
        .iter()
        .position(|&c| c == '┐')
        .expect("the menu's top border")
        + 1;
    let after_menu: String = row[edge..].iter().collect();
    let before_menu: String = before[1].chars().skip(edge).collect();
    assert_eq!(after_menu, before_menu, "the layout did not move");
    assert_eq!(
        crate::testutil::describe(f.h.tb.style_at(1, 0)),
        "#ffffff on #666666"
    );
    assert_ne!(f.h.app.ui().focused(), Some(f.h.app.editor_id()));

    // The second F7 gives the focus back to the editor; nothing else on the screen changed.
    f.f7();
    assert!(!f.menu_open());
    assert!(f.editor_focused());
    assert_eq!(
        f.h.lines(),
        before,
        "the bar stays, the screen is as before"
    );
    assert_eq!(
        crate::testutil::describe(f.h.tb.style_at(1, 0)),
        "#cccccc on #333333"
    );
}

#[test]
fn the_menu_title_is_highlighted_while_its_menu_is_open() {
    let mut f = Fixture::for_snapshot("abc\n", 40, 12);
    f.f7();
    let selected = f.h.tb.style_at(1, 0);
    let plain = f.h.tb.style_at(20, 0);
    // Only the selected title is highlighted; the other titles are plain.
    assert_eq!(
        crate::testutil::describe(f.h.tb.style_at(8, 0)),
        "#cccccc on #333333"
    );
    assert_eq!(crate::testutil::describe(selected), "#ffffff on #666666");
    assert_eq!(crate::testutil::describe(plain), "#cccccc on #333333");
}

#[test]
fn escape_closes_the_menu_without_exiting_and_keeps_the_bar() {
    let mut f = Fixture::new("abc\n");
    f.f7();
    f.h.press(KeyCode::Esc);
    assert!(!f.menu_open());
    assert!(
        !f.h.app.should_quit(),
        "the Esc went to the menu, not to the exit chain"
    );
    assert!(f.h.lines()[0].starts_with(BAR), "the bar stays");
    assert!(f.editor_focused());
}

#[test]
fn escape_from_an_item_goes_back_to_the_title_first() {
    let mut f = Fixture::new("abc\n");
    f.select(0, 0);
    f.h.press(KeyCode::Esc);
    assert!(f.menu_open());
    assert_eq!(f.menu_state(), (Some(0), None));
    f.h.press(KeyCode::Esc);
    assert!(!f.menu_open());
}

#[test]
fn backspace_also_leaves_the_menu() {
    let mut f = Fixture::new("abc\n");
    f.f7();
    f.h.press(KeyCode::Backspace);
    assert!(!f.menu_open());
}

#[test]
fn escape_returns_to_the_editor_even_when_a_toolbar_field_had_the_focus() {
    let mut f = Fixture::new("abc\n");
    f.h.ctrl('f');
    let field = f.h.app.bars().find_field;
    assert_eq!(f.h.app.ui().focused(), Some(field));
    f.f7();
    f.h.press(KeyCode::Esc);
    assert!(f.editor_focused(), "Python: `focus(Globals.text_field)`");
    assert!(f.h.app.find_visible, "the toolbar stays open");
}

#[test]
fn up_and_down_skip_the_separators_and_stop_at_the_ends() {
    let mut f = Fixture::new("abc\n");
    f.f7();
    // File: Save, -, Restore from git, -, Exit.
    let mut seen = Vec::new();
    for _ in 0..4 {
        f.h.press(KeyCode::Down);
        seen.push(f.menu_state().1);
    }
    assert_eq!(seen, [Some(0), Some(2), Some(4), Some(4)]);
    f.h.press(KeyCode::Up);
    assert_eq!(f.menu_state().1, Some(2));
    f.h.press(KeyCode::Up);
    f.h.press(KeyCode::Up);
    assert_eq!(
        f.menu_state().1,
        None,
        "Up from the first item returns to the title"
    );
}

#[test]
fn left_and_right_move_between_the_menus() {
    let mut f = Fixture::new("abc\n");
    f.f7();
    for expected in [1, 2, 3, 3] {
        f.h.press(KeyCode::Right);
        assert_eq!(f.menu_state().0, Some(expected));
    }
    for expected in [2, 1, 0, 0] {
        f.h.press(KeyCode::Left);
        assert_eq!(f.menu_state().0, Some(expected));
    }
}

#[test]
fn enter_on_a_title_does_nothing() {
    let mut f = Fixture::new("abc\n");
    f.f7();
    f.h.press(KeyCode::Enter);
    assert!(f.menu_open());
    assert_eq!(f.menu_state(), (Some(0), None));
}

#[test]
fn menu_snapshots() {
    for (name, menu_index, item) in [
        ("file", menu::FILE, Some(2)),
        ("edit", menu::EDIT, Some(6)),
        ("view", menu::VIEW, None),
        ("help", menu::HELP, Some(3)),
    ] {
        let mut f = Fixture::for_snapshot("hello\nworld\n", 60, 24);
        match item {
            Some(item) => f.select(menu_index, item),
            None => {
                f.f7();
                for _ in 0..menu_index {
                    f.h.press(KeyCode::Right);
                }
            }
        }
        insta::assert_snapshot!(format!("menu_{name}"), f.h.snapshot());
    }
}

#[test]
fn the_git_blame_item_shows_the_selected_state_marker() {
    let mut f = Fixture::for_snapshot("hello\n", 60, 8);
    f.f7();
    f.h.press(KeyCode::Right);
    f.h.press(KeyCode::Right);
    assert!(f.screen().contains("[ ] git blame (Ctrl+B)"));
    f.h.press(KeyCode::Esc);

    f.h.app.set_git_blame_active(true);
    f.f7();
    f.h.press(KeyCode::Right);
    f.h.press(KeyCode::Right);
    assert!(f.screen().contains("[*] git blame (Ctrl+B)"));
    assert!(!f.screen().contains("[ ] git blame"));
    insta::assert_snapshot!("menu_view_git_blame_active", f.h.snapshot());
    f.h.press(KeyCode::Esc);

    f.h.app.set_git_blame_active(false);
    f.f7();
    f.h.press(KeyCode::Right);
    f.h.press(KeyCode::Right);
    assert!(f.screen().contains("[ ] git blame (Ctrl+B)"));
}

// ---- mouse ---------------------------------------------------------------------------------------

#[test]
fn clicking_a_title_switches_menus_and_clicking_an_item_activates_it() {
    let mut f = Fixture::new("hello\nworld\n");
    f.f7();
    // " File  Edit  View  Help ": Edit starts at column 6.
    f.click(8, 0);
    assert_eq!(f.menu_state().0, Some(1));
    // The dropdown is below the bar; "Select All" is item 6, drawn on row 1 + 1 + 6 = 8.
    let row = f.row_of("Select All").expect("the Edit menu is drawn");
    f.click(10, row);
    assert!(!f.menu_open());
    assert_eq!(f.selection().as_deref(), Some("hello\nworld\n"));
    assert!(f.editor_focused());
}

#[test]
fn clicking_outside_the_menu_closes_it_and_does_not_click_through() {
    let mut f = Fixture::new("hello\nworld\n");
    f.f7();
    let before = f.cursor();
    f.click(40, 20);
    assert!(!f.menu_open());
    assert!(f.h.lines()[0].starts_with(BAR), "the bar stays");
    assert_eq!(f.cursor(), before, "the click did not move the cursor");
}

#[test]
fn clicking_a_title_opens_its_menu_without_f7_and_clicking_it_again_closes_it() {
    let mut f = Fixture::new("hello\n");
    assert!(f.editor_focused());
    // " File  Edit  View  Help ": Edit starts at column 6.
    f.click(8, 0);
    assert!(f.menu_open());
    assert_eq!(f.menu_state(), (Some(1), None));
    assert_eq!(
        crate::testutil::describe(f.h.tb.style_at(8, 0)),
        "#ffffff on #666666"
    );
    assert_eq!(
        crate::testutil::describe(f.h.tb.style_at(1, 0)),
        "#cccccc on #333333"
    );
    f.click(8, 0);
    assert!(!f.menu_open());
    assert!(f.editor_focused(), "the focus is back in the editor");
    assert!(f.h.lines()[0].starts_with(BAR));
}

#[test]
fn clicking_a_separator_does_nothing() {
    let mut f = Fixture::new("hello\n");
    f.f7();
    // The first separator of the File menu is on row 3 (bar, border, Save, separator).
    f.click(10, 3);
    assert!(f.menu_open());
}

// ---- actions ---------------------------------------------------------------------------------------

#[test]
fn file_save_writes_the_file_and_returns_to_the_editor() {
    let mut f = Fixture::new("abc");
    f.h.type_text("d");
    assert!(f.h.app.editor().is_unsaved());
    f.choose(menu::FILE, 0);
    assert!(!f.menu_open());
    assert_eq!(std::fs::read_to_string(&f.path).unwrap(), "dabc\n");
    assert!(!f.h.app.editor().is_unsaved());
    assert!(f.editor_focused());
}

#[test]
fn file_restore_from_git_on_a_file_without_git_information_shows_the_untracked_error() {
    // The git task has not reported (or there is no repository): the file counts as untracked.
    // The restore flow against real repositories is tested in `blame_tests`.
    let mut f = Fixture::new("abc\n");
    f.h.type_text("x");
    f.choose(menu::FILE, 2);
    assert!(!f.menu_open());
    assert!(f.dialog_open());
    assert!(f.screen().contains("Error restoring file from git"));
    assert_eq!(f.text(), "xabc\n");
    f.h.press(KeyCode::Esc);
    assert!(!f.dialog_open());
    assert!(f.editor_focused());
}

#[test]
fn file_exit_quits_when_nothing_is_unsaved() {
    let mut f = Fixture::new("abc\n");
    f.choose(menu::FILE, 4);
    assert!(f.h.app.should_quit());
}

#[test]
fn file_exit_with_unsaved_changes_opens_the_dialog() {
    let mut f = Fixture::new("abc\n");
    f.h.type_text("x");
    f.choose(menu::FILE, 4);
    assert!(!f.h.app.should_quit());
    assert!(f.dialog_open());
    assert!(
        f.screen().contains("Unsaved changes in 'notes.txt'"),
        "{}",
        f.screen()
    );
}

#[test]
fn file_exit_runs_the_whole_escape_chain() {
    // The find toolbar is the first thing the Esc chain closes.
    let mut f = Fixture::new("abc\n");
    f.h.ctrl('f');
    f.h.type_text("b");
    f.choose(menu::FILE, 4);
    assert!(!f.h.app.should_quit(), "the chain stopped at the toolbar");
    assert!(!f.h.app.find_visible);
    f.choose(menu::FILE, 4);
    assert!(f.h.app.should_quit(), "nothing left to close: exit");
}

#[test]
fn edit_undo_and_redo() {
    let mut f = Fixture::new("abc\n");
    f.h.type_text("xyz");
    assert_eq!(f.text(), "xyzabc\n");
    f.choose(menu::EDIT, 0);
    assert_eq!(f.text(), "abc\n");
    f.choose(menu::EDIT, 1);
    assert_eq!(f.text(), "xyzabc\n");
}

#[test]
fn edit_cut_copy_and_paste_use_the_shared_clipboard() {
    use igel::widgets::ClipboardProvider;
    let mut f = Fixture::new("one\ntwo\n");
    // Copy without a selection: the current line.
    f.choose(menu::EDIT, 4);
    assert_eq!(f.clipboard.text().as_deref(), Some("one\n"));
    // Cut it.
    f.choose(menu::EDIT, 3);
    assert_eq!(f.text(), "two\n");
    assert_eq!(f.clipboard.text().as_deref(), Some("one\n"));
    // Paste it back after the first line.
    f.h.press(KeyCode::Down);
    f.choose(menu::EDIT, 5);
    assert_eq!(f.text(), "two\none\n");
}

#[test]
fn edit_select_all() {
    let mut f = Fixture::new("one\ntwo\n");
    f.choose(menu::EDIT, 6);
    assert_eq!(f.selection().as_deref(), Some("one\ntwo\n"));
}

#[test]
fn edit_find_opens_the_find_toolbar_with_the_focus_in_its_field() {
    let mut f = Fixture::new("one\ntwo\n");
    f.choose(menu::EDIT, 8);
    assert!(f.h.app.find_visible && !f.h.app.replace_visible);
    assert_eq!(f.h.app.ui().focused(), Some(f.h.app.bars().find_field));
    assert!(f.screen().contains("Find:"));
}

#[test]
fn edit_replace_opens_both_toolbars_and_focuses_the_replace_field() {
    let mut f = Fixture::new("one\ntwo\n");
    f.choose(menu::EDIT, 9);
    assert!(f.h.app.find_visible && f.h.app.replace_visible);
    assert_eq!(f.h.app.ui().focused(), Some(f.h.app.bars().replace_field));
    assert!(f.screen().contains("Replace:"));
}

#[test]
fn edit_comment_uncomment_toggles_the_line_comment() {
    let mut f = Fixture::new("one\ntwo\n");
    f.choose(menu::EDIT, 11);
    assert_eq!(f.text(), "# one\ntwo\n");
    // Like Ctrl+K the command moves on to the next line: go back to the commented one.
    f.h.press(KeyCode::Up);
    f.choose(menu::EDIT, 11);
    assert_eq!(f.text(), "one\ntwo\n");
}

#[test]
fn edit_select_current_word() {
    let mut f = Fixture::new("hello world\n");
    for _ in 0..7 {
        f.h.press(KeyCode::Right);
    }
    f.choose(menu::EDIT, 12);
    assert_eq!(f.selection().as_deref(), Some("world"));
}

#[test]
fn edit_jump_to_new_line_keeps_the_indentation() {
    let mut f = Fixture::new("  one\ntwo\n");
    f.choose(menu::EDIT, 13);
    assert_eq!(f.text(), "  one\n  \ntwo\n");
    assert_eq!(f.cursor(), "  one\n  ".chars().count());
}

#[test]
fn edit_toggle_case() {
    let mut f = Fixture::new("hello world\n");
    f.choose(menu::EDIT, 14);
    assert_eq!(f.text(), "HELLO world\n");
    f.choose(menu::EDIT, 14);
    assert_eq!(f.text(), "hello world\n");
}

#[test]
fn edit_move_selection_up_and_down() {
    let mut f = Fixture::new("a\nb\nc\n");
    f.h.press(KeyCode::Down);
    f.choose(menu::EDIT, 16);
    assert_eq!(f.text(), "b\na\nc\n");
    f.choose(menu::EDIT, 17);
    assert_eq!(f.text(), "a\nb\nc\n");
    f.choose(menu::EDIT, 17);
    assert_eq!(f.text(), "a\nc\nb\n");
}

#[test]
fn a_menu_command_equals_its_shortcut() {
    // The same sequence by keys and by menu ends in the same text and cursor.
    let mut by_keys = Fixture::new("hello world\nsecond\n");
    by_keys.h.ctrl('t');
    by_keys.h.key(Key::ctrl(KeyCode::Down));
    by_keys.h.ctrl('k');
    by_keys.h.ctrl('z');
    let mut by_menu = Fixture::new("hello world\nsecond\n");
    by_menu.choose(menu::EDIT, 14);
    by_menu.choose(menu::EDIT, 17);
    by_menu.choose(menu::EDIT, 11);
    by_menu.choose(menu::EDIT, 0);
    assert_eq!(by_menu.text(), by_keys.text());
    assert_eq!(by_menu.cursor(), by_keys.cursor());
}

#[test]
fn edit_commands_act_on_a_focused_toolbar_field() {
    let mut f = Fixture::new("one\n");
    f.h.ctrl('f');
    f.h.type_text("query");
    f.choose(menu::EDIT, 6);
    let field = f.h.app.bars().find_field;
    assert_eq!(
        f.h.app.ui().focused(),
        Some(field),
        "the focus came back to the field"
    );
    {
        let input = f.h.app.ui().get::<LineInput<super::Msg>>(field).unwrap();
        assert_eq!(
            input.buffer().selection_range(),
            Some(0..5),
            "Select All selected the field"
        );
    }
    f.choose(menu::EDIT, 3);
    assert_eq!(
        f.h.app
            .ui()
            .get::<LineInput<super::Msg>>(field)
            .unwrap()
            .text(),
        ""
    );
    f.choose(menu::EDIT, 5);
    assert_eq!(
        f.h.app
            .ui()
            .get::<LineInput<super::Msg>>(field)
            .unwrap()
            .text(),
        "query"
    );
    assert_eq!(f.text(), "one\n", "the document was not touched");
}

#[test]
fn view_git_blame_on_a_file_without_git_information_shows_the_untracked_error() {
    let mut f = Fixture::new("abc\n");
    f.choose(menu::VIEW, 0);
    assert!(!f.menu_open() && f.dialog_open());
    assert!(f.screen().contains("Error getting git blame info"));
    assert!(!f.h.app.editor().blame_active());
    assert_eq!(f.text(), "abc\n");
    f.h.press(KeyCode::Esc);
    assert!(!f.dialog_open());
    assert!(f.editor_focused());
}

// ---- help dialogs -------------------------------------------------------------------------------

#[test]
fn help_items_open_their_dialogs() {
    for (item, title) in [
        (0, "Readme"),
        (1, "Changelog"),
        (2, "License"),
        (3, "third-party-licenses"),
    ] {
        let mut f = Fixture::new("abc\n");
        f.choose(menu::HELP, item);
        assert!(f.dialog_open(), "{title}");
        assert!(!f.menu_open());
        assert!(
            f.h.lines()[0].contains(&format!("| {title} |")),
            "{title}: {:?}",
            f.h.lines()[0]
        );
    }
}

#[test]
fn f12_opens_the_readme_with_the_help_header() {
    let mut f = Fixture::new("abc\n");
    f.h.press(KeyCode::F(12));
    assert!(f.dialog_open());
    let lines = f.h.lines();
    assert!(lines[0].contains("| Readme |"), "{:?}", lines[0]);
    let screen = f.screen();
    assert!(screen.contains("Congratulations, you made it to the help page!"));
    assert!(screen.contains("Press Esc to close this dialog."));
    let header = f.row_of("Congratulations").unwrap();
    assert!(
        lines[header as usize].starts_with("│     Congratulations"),
        "one blank cell before the text, then the header's four spaces of indentation: {:?}",
        lines[header as usize]
    );
    assert!(f.row_of("README.md").is_some());
}

#[test]
fn readme_text_is_the_python_template() {
    let text = readme_text();
    assert!(text.starts_with(
        "\n    Congratulations, you made it to the help page!\n    You can scroll through this \
         document using the page up/page down keys or the mouse wheel.\n    Press Esc to close \
         this dialog.\n\n===========\nREADME.md\n\n"
    ));
    assert!(text.ends_with('\n'));
    assert!(text.contains(include_str!("../../../../README.md")));
}

#[test]
fn f12_also_works_from_a_toolbar_and_from_the_menu_only_through_the_item() {
    let mut f = Fixture::new("abc\n");
    f.h.ctrl('f');
    f.h.press(KeyCode::F(12));
    assert!(f.dialog_open());
    f.h.press(KeyCode::Esc);
    assert_eq!(
        f.h.app.ui().focused(),
        Some(f.h.app.bars().find_field),
        "the focus returns to the field that had it"
    );

    // With the menu open, F12 is swallowed (the menu is modal).
    let mut f = Fixture::new("abc\n");
    f.f7();
    f.h.press(KeyCode::F(12));
    assert!(f.menu_open());
    assert!(!f.screen().contains("Congratulations"));
}

#[test]
fn f7_does_nothing_while_a_dialog_is_open() {
    let mut f = Fixture::new("abc\n");
    f.h.press(KeyCode::F(12));
    f.f7();
    assert!(!f.menu_open());
    assert!(!f.screen().contains(" File "));
    assert!(f.dialog_open());
}

#[test]
fn help_dialogs_fill_the_screen_with_a_single_frame_and_a_close_button() {
    let mut f = Fixture::for_snapshot("abc\n", 50, 14);
    f.h.press(KeyCode::F(12));
    let lines = f.h.lines();
    assert!(lines[0].starts_with('┌') && lines[0].ends_with('┐'));
    // No frame inside the frame: the rows below the title are text, one cell in.
    for row in &lines[1..12] {
        assert!(row.starts_with("│ ") && row.ends_with('│'), "{row:?}");
        assert!(!row.contains("││") && !row.contains('┌'), "{row:?}");
    }
    assert!(lines[12].contains("<Close>"), "{:?}", lines[12]);
    assert!(
        lines[13].starts_with("└─") && lines[13].ends_with("─┘"),
        "{:?}",
        lines[13]
    );
}

#[test]
fn readme_dialog_first_page() {
    let mut f = Fixture::for_snapshot("abc\n", 80, 24);
    f.h.press(KeyCode::F(12));
    // Only the rows of the help header: the README below them changes with the project.
    let rows: Vec<String> = f.h.lines().into_iter().take(9).collect();
    insta::assert_snapshot!("readme_first_rows", rows.join("\n"));
}

#[test]
fn scrollable_dialog_snapshot_with_fixed_text() {
    let mut f = Fixture::for_snapshot("abc\n", 40, 12);
    let text = (1..=30)
        .map(|i| format!("line {i}"))
        .collect::<Vec<_>>()
        .join("\n");
    crate::dialogs::scroll::open(f.h.app.ui_mut(), "Sample", &text, None);
    f.h.draw();
    insta::assert_snapshot!("scroll_dialog_top", f.h.snapshot());
    f.h.press(KeyCode::PageDown);
    insta::assert_snapshot!("scroll_dialog_after_page_down", f.h.snapshot());
}

#[test]
fn help_dialog_scrolls_with_the_keys_and_the_wheel() {
    let mut f = Fixture::sized("abc\n", 80, 24);
    f.h.press(KeyCode::F(12));
    assert_eq!(f.scroll_view().scroll(), 0);
    // The text view is 24 - 2 frame rows - 1 button row = 21 rows: a page is 20 rows.
    f.h.press(KeyCode::PageDown);
    assert_eq!(f.scroll_view().scroll(), 20);
    f.h.press(KeyCode::PageUp);
    assert_eq!(f.scroll_view().scroll(), 0);
    f.h.press(KeyCode::Down);
    f.h.press(KeyCode::Down);
    assert_eq!(f.scroll_view().scroll(), 2);
    f.h.press(KeyCode::Up);
    assert_eq!(f.scroll_view().scroll(), 1);
    f.h.press(KeyCode::End);
    let last = f.scroll_view().scroll();
    assert!(last > 20, "the Readme is longer than a page");
    f.h.press(KeyCode::Home);
    assert_eq!(f.scroll_view().scroll(), 0);
    f.wheel(WheelDirection::Down, 10, 8);
    assert_eq!(f.scroll_view().scroll(), 3);
    f.wheel(WheelDirection::Up, 10, 8);
    assert_eq!(f.scroll_view().scroll(), 0);
    assert!(f.dialog_open(), "scrolling never closes the dialog");
}

#[test]
fn the_scrollbar_of_the_third_party_licenses_dialog_can_be_dragged() {
    let mut f = Fixture::sized("abc\n", 80, 24);
    f.choose(menu::HELP, 3);
    assert!(f.h.lines()[0].contains("| third-party-licenses |"));
    assert_eq!(f.scroll_view().scroll(), 0);
    let ui = f.h.app.ui();
    let view = ui.rect(ui.focused().unwrap());
    let bar = view.x + view.width - 1;
    // Grab the button at the top of the bar and drag it down by half the bar.
    f.mouse(MouseKind::Down(MouseButton::Left), bar, view.y);
    assert_eq!(
        f.scroll_view().scroll(),
        0,
        "grabbing the button does not scroll"
    );
    f.mouse(
        MouseKind::Drag(MouseButton::Left),
        bar,
        view.y + view.height / 2,
    );
    let middle = f.scroll_view().scroll();
    assert!(middle > 0, "dragging the button scrolls");
    // Past the bottom of the screen: the end of the text, as with End.
    f.mouse(MouseKind::Drag(MouseButton::Left), bar, 200);
    f.mouse(MouseKind::Up(MouseButton::Left), bar, 200);
    let end = f.scroll_view().scroll();
    assert!(end > middle);
    f.h.press(KeyCode::Home);
    f.h.press(KeyCode::End);
    assert_eq!(f.scroll_view().scroll(), end);
    // A press on the track jumps there.
    f.mouse(MouseKind::Down(MouseButton::Left), bar, view.y);
    f.mouse(MouseKind::Up(MouseButton::Left), bar, view.y);
    assert_eq!(f.scroll_view().scroll(), 0);
    assert!(f.dialog_open(), "dragging never closes the dialog");
}

#[test]
fn enter_space_escape_and_backspace_close_a_help_dialog() {
    for key in [
        KeyCode::Enter,
        KeyCode::Char(' '),
        KeyCode::Esc,
        KeyCode::Backspace,
    ] {
        let mut f = Fixture::new("abc\n");
        f.h.press(KeyCode::F(12));
        assert!(f.dialog_open());
        f.h.press(key);
        assert!(!f.dialog_open(), "{key:?}");
        assert!(
            f.editor_focused(),
            "{key:?}: the focus returns to the editor"
        );
        assert!(!f.h.app.should_quit(), "{key:?}");
        assert!(
            f.h.app.ui().floats().is_empty(),
            "{key:?}: the dialog is gone"
        );
    }
}

#[test]
fn the_close_button_closes_a_help_dialog_by_click_and_by_keyboard() {
    let mut f = Fixture::new("abc\n");
    f.h.press(KeyCode::F(12));
    let row = f.row_of("<Close>").unwrap();
    let col = f.h.lines()[row as usize].find("<Close>").unwrap();
    // `find` counts bytes; the border characters are multi-byte.
    let col = f.h.lines()[row as usize][..col].chars().count() as u16;
    f.click(col + 2, row);
    assert!(!f.dialog_open());
    assert!(f.editor_focused());

    f.h.press(KeyCode::F(12));
    f.h.press(KeyCode::Tab);
    assert_ne!(
        f.h.app
            .ui()
            .focused()
            .map(|id| f.h.app.ui().get::<ScrollView>(id).is_some()),
        Some(true)
    );
    f.h.press(KeyCode::Enter);
    assert!(!f.dialog_open());
    // Backspace on the focused button closes as well (the key binding is on the frame).
    f.h.press(KeyCode::F(12));
    f.h.press(KeyCode::Tab);
    f.h.press(KeyCode::Backspace);
    assert!(!f.dialog_open());
}

#[test]
fn a_help_dialog_does_not_change_the_document_or_the_cursor() {
    let mut f = Fixture::new("abc\n");
    f.h.type_text("x");
    let (text, cursor) = (f.text(), f.cursor());
    f.h.press(KeyCode::F(12));
    for key in [
        KeyCode::Down,
        KeyCode::PageDown,
        KeyCode::Char('q'),
        KeyCode::Enter,
    ] {
        f.h.press(key);
    }
    assert_eq!((f.text(), f.cursor()), (text, cursor));
}

/// The distinct foreground colours of the text rows inside the dialog.
fn text_colours(f: &Fixture) -> Vec<String> {
    let (w, h) = (80u16, 24u16);
    let mut colours = Vec::new();
    for y in 2..h - 3 {
        for x in 2..w - 2 {
            let cell = f.h.tb.cell(x, y).map_or(" ", |c| c.grapheme());
            if cell.trim().is_empty() {
                continue;
            }
            let fg =
                f.h.tb
                    .style_at(x, y)
                    .fg
                    .map(|c| format!("{c:?}"))
                    .unwrap_or_default();
            if !colours.contains(&fg) {
                colours.push(fg);
            }
        }
    }
    colours
}

#[test]
fn readme_and_changelog_are_highlighted_as_markdown_and_the_licenses_are_plain() {
    let page = |page: HelpPage| {
        let mut f = Fixture::sized("abc\n", 80, 24);
        let item = match page {
            HelpPage::Readme => 0,
            HelpPage::Changelog => 1,
            HelpPage::License => 2,
            HelpPage::ThirdPartyLicenses => 3,
        };
        f.choose(menu::HELP, item);
        f
    };
    assert!(
        text_colours(&page(HelpPage::Readme)).len() > 1,
        "Readme: Markdown colours"
    );
    assert!(
        text_colours(&page(HelpPage::Changelog)).len() > 1,
        "Changelog: Markdown colours"
    );
    assert_eq!(
        text_colours(&page(HelpPage::License)).len(),
        1,
        "License is plain"
    );
    assert_eq!(
        text_colours(&page(HelpPage::ThirdPartyLicenses)).len(),
        1,
        "third-party-licenses is plain"
    );
}

#[test]
fn help_texts_are_the_files_of_the_repository() {
    assert_eq!(
        HelpPage::Changelog.text(),
        include_str!("../../../../CHANGELOG.md")
    );
    assert_eq!(
        HelpPage::License.text(),
        include_str!("../../../../LICENSE")
    );
    assert!(
        HelpPage::License.text().contains("MIT License") || !HelpPage::License.text().is_empty()
    );
    assert!(HelpPage::Readme.is_markdown() && HelpPage::Changelog.is_markdown());
    assert!(!HelpPage::License.is_markdown() && !HelpPage::ThirdPartyLicenses.is_markdown());
}

#[test]
fn the_third_party_licenses_dialog_shows_the_repository_file_as_it_is() {
    assert_eq!(
        HelpPage::ThirdPartyLicenses.text(),
        include_str!("../../../../third-party-licenses.txt")
    );
}

// ---- About -----------------------------------------------------------------------------------------

fn about_fixture() -> Fixture {
    let mut f = Fixture::for_snapshot("abc\n", 100, 44);
    f.choose(menu::HELP, 4);
    f
}

#[test]
fn about_opens_80_columns_wide_with_title_version_and_credit() {
    let f = about_fixture();
    assert!(f.dialog_open());
    let lines = f.h.lines();
    let top = f.row_of("| About |").expect("the title");
    let border = &lines[top as usize];
    let left = border.chars().position(|c| c == '┌').unwrap();
    let right = border.chars().position(|c| c == '┐').unwrap();
    assert_eq!(
        right - left + 1,
        80,
        "the dialog is 80 columns wide: {border:?}"
    );
    let version = about::version_info();
    assert!(f.screen().contains(&version));
    let credit_row = f.row_of("Made with ♥ by Leistungsabfall.").unwrap();
    let credit = &lines[credit_row as usize];
    let end = credit.trim_end().trim_end_matches('│').trim_end();
    assert_eq!(
        end.chars().count() - left - 2,
        76,
        "the credit ends in column 76 of the text (right aligned): {credit:?}"
    );
    assert!(f.row_of("<Close>").is_some());
    assert!(f.screen().contains("The more features an application"));
}

#[test]
fn about_snapshot() {
    let f = about_fixture();
    // The version depends on the git state of the build (`build.rs`): show it as `dev`, keeping
    // the frame aligned.
    let actual = about::version_info();
    let fixed = "This is affe - a full-fledged editor (version dev).";
    let rows: Vec<String> =
        f.h.lines()
            .into_iter()
            .map(|row| {
                let Some(at) = row.find(&actual) else {
                    return row;
                };
                let rest = &row[at + actual.len()..];
                let spaces = rest.len() - rest.trim_start_matches(' ').len();
                let pad = (spaces + actual.chars().count()).saturating_sub(fixed.chars().count());
                format!(
                    "{}{fixed}{}{}",
                    &row[..at],
                    " ".repeat(pad),
                    rest.trim_start_matches(' ')
                )
            })
            .collect();
    insta::assert_snapshot!("about_frame_0", rows.join("\n"));
}

#[test]
fn the_about_frames_follow_the_python_sequence_on_injected_ticks() {
    let mut f = about_fixture();
    let id = f.h.app.about().unwrap().animation.id();
    // Python's list: text1 text1 text2 text1 ...; the eyes show which text is on screen.
    let eyes = |f: &Fixture| {
        if f.screen().contains("\\ 0 | 0 /") {
            "open"
        } else if f.screen().contains("\\ - | - /") {
            "closed"
        } else if f.screen().contains("\\ 0 | - /") {
            "wink"
        } else {
            "?"
        }
    };
    assert_eq!(eyes(&f), "open");
    let eating = |f: &Fixture| f.screen().contains("\\.-.  /   /");
    let mut seen = vec![eyes(&f)];
    let mut eating_at = Vec::new();
    for tick in 1..=20 {
        f.h.send(Event::User(AppEvent::Tick(id)));
        seen.push(eyes(&f));
        if eating(&f) {
            eating_at.push(tick);
        }
    }
    assert_eq!(
        eating_at,
        [14, 15],
        "monkey3 (the open mouth) is shown twice"
    );
    let expected = [
        "open", "open", "closed", "open", "open", "open", "open", "closed", "open", "closed",
        "open", "open", "open", "open", "open", "open", "open", "open", "wink", "open", "open",
    ];
    assert_eq!(seen, expected);
    // The mouth of text3 is open at indices 14 and 15 ("eating"): the frame differs from text1.
    let frames = about::frames();
    assert_eq!(frames.len(), 21);
    assert_eq!(frames[14], frames[15]);
    assert_ne!(frames[14], frames[0]);
    // After the last frame (20) it starts again.
    f.h.send(Event::User(AppEvent::Tick(id)));
    assert_eq!(f.h.app.about().unwrap().animation.index(), 0);
}

#[test]
fn ticks_of_other_animations_are_ignored_and_a_tick_redraws_only_when_it_applies() {
    let mut f = about_fixture();
    let id = f.h.app.about().unwrap().animation.id();
    assert!(!f.h.app.handle_event(Event::User(AppEvent::Tick(id + 100))));
    assert_eq!(f.h.app.about().unwrap().animation.index(), 0);
    assert!(f.h.app.handle_event(Event::User(AppEvent::Tick(id))));
    assert_eq!(f.h.app.about().unwrap().animation.index(), 1);
}

#[test]
fn closing_about_stops_the_animation_and_late_ticks_do_nothing() {
    let mut f = about_fixture();
    let id = f.h.app.about().unwrap().animation.id();
    f.h.press(KeyCode::Esc);
    assert!(!f.dialog_open());
    assert!(
        f.h.app.about().is_none(),
        "the animation is dropped with the dialog"
    );
    assert!(
        !f.h.app.handle_event(Event::User(AppEvent::Tick(id))),
        "a late tick does not redraw"
    );
    assert!(f.editor_focused());
}

#[test]
fn about_closes_with_the_button_too() {
    let mut f = about_fixture();
    f.h.press(KeyCode::Enter);
    assert!(!f.dialog_open());
    assert!(f.h.app.about().is_none());
}

#[test]
fn about_runs_a_timer_only_while_open_and_with_an_event_loop() {
    use igel::{EventLoop, TestBackend};
    // Without a handle nothing runs: the animation is driven by hand.
    let f = about_fixture();
    assert!(!f.h.app.about().unwrap().animation.is_running());

    // With the handle of an event loop the timer thread runs, and it is gone after closing.
    let event_loop = EventLoop::<AppEvent, _>::new(TestBackend::new(100, 44)).unwrap();
    let mut f = Fixture::sized("abc\n", 100, 44);
    f.h.app.set_handle(event_loop.handle());
    f.choose(menu::HELP, 4);
    assert!(f.h.app.about().unwrap().animation.is_running());
    assert_eq!(
        f.h.app.about().unwrap().animation.interval(),
        std::time::Duration::from_millis(500)
    );
    f.h.press(KeyCode::Esc);
    assert!(
        f.h.app.about().is_none(),
        "dropping the animation joins its thread"
    );

    // And again: the second dialog has a fresh animation with a new id.
    f.choose(menu::HELP, 4);
    assert!(f.h.app.about().unwrap().animation.is_running());
    f.h.press(KeyCode::Esc);
}

#[test]
fn the_about_monkey_frames_are_the_python_strings() {
    for monkey in [
        about::MONKEY1,
        about::MONKEY2,
        about::MONKEY3,
        about::MONKEY4,
    ] {
        assert!(monkey.starts_with("\n                     __,__\n"));
        assert!(monkey.ends_with("'.,___.'\n    "));
        assert_eq!(monkey.lines().map(|l| l.chars().count()).max(), Some(76));
        assert_eq!(monkey.matches('\n').count(), 27);
    }
    // They differ in the eyes (2, 4) and the mouth (3) only.
    let rows = |m: &str| m.lines().map(str::to_owned).collect::<Vec<_>>();
    let diff = |a: &str, b: &str| {
        rows(a)
            .iter()
            .zip(rows(b))
            .filter(|(x, y)| **x != *y)
            .count()
    };
    assert_eq!(diff(about::MONKEY1, about::MONKEY2), 1);
    assert_eq!(diff(about::MONKEY1, about::MONKEY4), 1);
    assert!(diff(about::MONKEY1, about::MONKEY3) > 5);
    let text = about::frame_text(about::MONKEY1);
    // The credit line is right-aligned to column 76.
    let credit = "Made with ♥ by Leistungsabfall.";
    assert!(text.ends_with(&format!(
        "\n\n{}{credit}",
        " ".repeat(76 - credit.chars().count())
    )));
}
