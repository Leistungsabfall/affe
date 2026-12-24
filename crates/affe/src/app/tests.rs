//! Whole-application tests: status bars, saving, the Esc / unsaved-changes flow.

use std::path::{Path, PathBuf};
use std::time::Instant;

use igel::widgets::MemoryClipboard;
use igel::{App, Event, KeyCode, Modifiers, MouseButton, MouseEvent, MouseKind, WheelDirection};

use super::{AffeApp, AppEvent, AppOptions, window_title};
use crate::clipboard::SharedClipboard;
use crate::file::testutil::TempDir;
use crate::testutil::Harness;

fn options(path: &Path, text: &str, read_only: bool) -> AppOptions {
    AppOptions {
        path: path.to_path_buf(),
        text: text.to_owned(),
        read_only,
        emoji: "🐵",
        clipboard: SharedClipboard::new(MemoryClipboard::new()),
    }
}

/// A file with `content` in a fresh directory and an app editing it (screen 70x8).
struct Fixture {
    h: Harness<AffeApp>,
    path: PathBuf,
    _dir: TempDir,
}

impl Fixture {
    fn new(content: &str) -> Fixture {
        Fixture::build(content, false)
    }

    fn build(content: &str, read_only: bool) -> Fixture {
        let dir = TempDir::new();
        let path = dir.join("notes.txt");
        std::fs::write(&path, content).unwrap();
        let app = AffeApp::new(options(&path, content, read_only));
        Fixture {
            h: Harness::new(app, 70, 8),
            path,
            _dir: dir,
        }
    }

    fn disk(&self) -> String {
        std::fs::read_to_string(&self.path).unwrap()
    }

    fn text(&self) -> String {
        self.h.app.editor().buffer().text()
    }

    fn quit(&self) -> bool {
        self.h.app.should_quit()
    }

    fn top(&self) -> String {
        self.h.app.bar_texts(true).0
    }

    fn bottom(&self) -> (String, String) {
        self.h.app.bar_texts(false)
    }
}

#[test]
fn startup_screen_snapshot() {
    let mut f = Fixture::new("hello\nwörld 🐵\n");
    // The path is the temp path: show a stable one in the snapshot.
    let app = AffeApp::new(options(Path::new("notes.txt"), "hello\nwörld 🐵\n", false));
    // One row more than the editor needs: the menu bar is the first row.
    f.h = Harness::new(app, 60, 9);
    insta::assert_snapshot!(f.h.snapshot());
}

#[test]
fn top_bar_shows_path_unsaved_marker_and_read_only() {
    let mut f = Fixture::new("abc");
    let shown = f.path.display().to_string();
    assert_eq!(f.top(), format!(" {shown}"));
    f.h.type_text("d");
    assert_eq!(f.top(), format!(" {shown}*"));
    f.h.press(KeyCode::Backspace);
    assert_eq!(f.top(), format!(" {shown}"), "back to the saved text");

    let ro = Fixture::build("abc", true);
    assert_eq!(ro.top(), format!(" {} [READ-ONLY]", ro.path.display()));
}

#[test]
fn bottom_bar_shows_the_selection_info() {
    use igel::Key;
    let mut f = Fixture::new("ab\ncd\n");
    assert_eq!(f.bottom().1, "     1:1   🐵 ");
    f.h.key(Key::shift(KeyCode::Right));
    f.h.key(Key::shift(KeyCode::Right));
    assert_eq!(f.bottom().1, "(selected chars: 2, lines: 1)     1:3   🐵 ");
    f.h.key(Key::shift(KeyCode::Right));
    assert_eq!(f.bottom().1, "(selected chars: 3, lines: 2)     2:1   🐵 ");
    // The info is shown on screen, ahead of the position (it takes room from the hint text).
    let row = f.h.lines().pop().unwrap();
    assert!(
        row.ends_with("(selected chars: 3, lines: 2)     2:1   🐵"),
        "{row:?}"
    );
    // Select all, then collapse: the info goes away.
    f.h.ctrl('a');
    assert_eq!(f.bottom().1, "(selected chars: 6, lines: 3)     3:1   🐵 ");
    f.h.key(Key::ctrl(KeyCode::Home));
    assert_eq!(f.bottom().1, "     1:1   🐵 ");
    // An empty selection (nothing selected) shows no info.
    f.h.key(Key::shift(KeyCode::Up));
    assert_eq!(f.bottom().1, "     1:1   🐵 ");
}

#[test]
fn bottom_bar_shows_hints_position_and_emoji() {
    let mut f = Fixture::new("ab\ncd\n");
    assert_eq!(
        f.bottom(),
        (
            " Esc = Exit | F7 = Menu | F12 = Readme".to_owned(),
            "     1:1   🐵 ".to_owned()
        )
    );
    f.h.press(KeyCode::Down);
    f.h.press(KeyCode::End);
    assert_eq!(f.bottom().1, "     2:3   🐵 ");
    // The right part is drawn at the right edge of the screen.
    let row = f.h.lines().pop().unwrap();
    assert!(
        row.starts_with(" Esc = Exit | F7 = Menu | F12 = Readme"),
        "{row:?}"
    );
    assert!(row.ends_with("     2:3   🐵"), "{row:?}");
}

#[test]
fn bars_use_the_statusbar_style() {
    let f = Fixture::new("x");
    // Row 0 is the menu bar (`#ccc` on `#333`), row 1 the top status bar, the last row the bottom
    // status bar.
    let menu = f.h.tb.style_at(40, 0);
    assert_eq!(menu.fg, Some(igel::Color::Rgb(0xcc, 0xcc, 0xcc)));
    assert_eq!(menu.bg, Some(igel::Color::Rgb(0x33, 0x33, 0x33)));
    let bar = f.h.tb.style_at(0, 1);
    assert_eq!(bar.bg, Some(igel::Color::Rgb(0x44, 0x44, 0x44)));
    assert_eq!(f.h.tb.style_at(69, 1), bar);
    assert_eq!(f.h.tb.style_at(69, 7), bar);
    let text = f.h.tb.style_at(10, 4);
    assert_eq!(text.bg, Some(igel::Color::Rgb(0x33, 0x33, 0x33)));
}

#[test]
fn read_only_marker_is_bold() {
    let app = AffeApp::new(options(Path::new("notes.txt"), "abc", true));
    let h = Harness::new(app, 50, 4);
    assert_eq!(h.lines()[1], " notes.txt [READ-ONLY]");
    assert_eq!(h.tb.style_at(11, 1).bold, Some(true));
    assert_eq!(h.tb.style_at(1, 1).bold, None);
    assert_eq!(h.tb.style_at(10, 1).bold, None);
}

#[test]
fn the_terminal_cursor_is_in_the_editor() {
    let mut f = Fixture::new("abc");
    // After the 3-column line-number margin and the 2-column git prefix,
    // and below the menu bar and the top status bar.
    assert_eq!(f.h.tb.cursor(), Some((5, 2)));
    f.h.press(KeyCode::End);
    assert_eq!(f.h.tb.cursor(), Some((8, 2)));
}

#[test]
fn ctrl_s_saves_and_clears_the_marker() {
    let mut f = Fixture::new("one  \ntwo");
    f.h.press(KeyCode::Down);
    f.h.press(KeyCode::End);
    f.h.type_text("!");
    assert!(f.top().ends_with('*'));
    assert_eq!(f.disk(), "one  \ntwo");
    f.h.ctrl('s');
    assert_eq!(f.disk(), "one\ntwo!\n");
    assert!(!f.top().ends_with('*'));
    assert!(!f.quit());
    assert_eq!(f.bottom().1, "     2:5   🐵 ");
}

#[test]
fn ctrl_s_in_read_only_mode_does_nothing() {
    let mut f = Fixture::build("abc  ", true);
    f.h.type_text("x");
    f.h.ctrl('s');
    assert_eq!(f.disk(), "abc  ");
    assert_eq!(f.text(), "abc  ");
}

#[test]
fn esc_with_saved_text_quits_at_once() {
    let mut f = Fixture::new("abc");
    f.h.press(KeyCode::Esc);
    assert!(f.quit());
}

#[test]
fn esc_after_saving_quits_without_a_dialog() {
    let mut f = Fixture::new("abc");
    f.h.type_text("d");
    f.h.ctrl('s');
    f.h.press(KeyCode::Esc);
    assert!(f.quit());
    assert_eq!(f.disk(), "dabc\n");
}

#[test]
fn esc_with_unsaved_changes_opens_the_dialog() {
    let mut f = Fixture::new("abc");
    f.h.type_text("d");
    f.h.press(KeyCode::Esc);
    assert!(!f.quit());
    assert!(f.h.app.ui().has_modal());
    let screen = f.h.lines().join("\n");
    assert!(
        screen.contains("Unsaved changes in 'notes.txt'"),
        "{screen}"
    );
    assert!(screen.contains("Unsaved changes will get lost if you exit without saving."));
    for button in ["Go back", "Save & Exit", "Exit without saving"] {
        assert!(screen.contains(button), "missing {button}");
    }
}

#[test]
fn unsaved_changes_dialog_snapshot() {
    let app = AffeApp::new(options(Path::new("notes.txt"), "abc\n", false));
    let mut h = Harness::new(app, 70, 11);
    h.type_text("d");
    h.press(KeyCode::Esc);
    insta::assert_snapshot!(h.snapshot());
}

#[test]
fn go_back_closes_the_dialog_and_returns_to_editing() {
    let mut f = Fixture::new("abc");
    f.h.type_text("d");
    f.h.press(KeyCode::Esc);
    f.h.press(KeyCode::Enter); // "Go back" has the focus
    assert!(!f.h.app.ui().has_modal());
    assert!(!f.quit());
    f.h.type_text("e");
    assert_eq!(f.text(), "deabc");
    assert_eq!(f.disk(), "abc");
}

#[test]
fn esc_inside_the_dialog_also_goes_back() {
    let mut f = Fixture::new("abc");
    f.h.type_text("d");
    f.h.press(KeyCode::Esc);
    f.h.press(KeyCode::Esc);
    assert!(!f.h.app.ui().has_modal());
    assert!(!f.quit());
    // And the editor has the focus again (typing works).
    f.h.type_text("z");
    assert_eq!(f.text(), "dzabc");
}

#[test]
fn save_and_exit_writes_the_file_then_quits() {
    let mut f = Fixture::new("abc  ");
    f.h.type_text("d");
    f.h.press(KeyCode::Esc);
    f.h.press(KeyCode::Right); // Go back -> Save & Exit
    f.h.press(KeyCode::Enter);
    assert_eq!(f.disk(), "dabc\n");
    assert!(f.quit());
}

#[test]
fn exit_without_saving_leaves_the_file_alone_and_quits() {
    let mut f = Fixture::new("abc");
    f.h.type_text("d");
    f.h.press(KeyCode::Esc);
    f.h.press_n(KeyCode::Right, 2);
    f.h.press(KeyCode::Enter);
    assert!(f.quit());
    assert_eq!(f.disk(), "abc");
}

#[test]
fn save_and_exit_with_a_write_error_shows_an_error_and_stays() {
    let dir = TempDir::new();
    let path = dir.join("gone/dir/file.txt"); // the parent directory does not exist
    let app = AffeApp::new(options(&path, "", false));
    let mut h = Harness::new(app, 60, 10);
    h.type_text("x");
    h.press(KeyCode::Esc);
    h.press(KeyCode::Right);
    h.press(KeyCode::Enter); // Save & Exit
    assert!(!h.app.should_quit());
    let screen = h.lines().join("\n");
    assert!(screen.contains("Error saving file"), "{screen}");
    assert!(screen.contains("Could not write"), "{screen}");
    // Dismiss the error: the text is still unsaved and Esc asks again.
    h.press(KeyCode::Enter);
    assert!(!h.app.ui().has_modal());
    h.press(KeyCode::Esc);
    assert!(h.app.ui().has_modal());
}

#[test]
fn ctrl_s_write_error_opens_an_error_dialog() {
    let dir = TempDir::new();
    let path = dir.join("gone/file.txt");
    let app = AffeApp::new(options(&path, "", false));
    let mut h = Harness::new(app, 60, 10);
    h.type_text("x");
    h.ctrl('s');
    assert!(h.app.ui().has_modal());
    assert!(h.lines().join("\n").contains("Error saving file"));
    assert!(h.top().ends_with('*'));
}

#[test]
fn ctrl_q_is_not_bound() {
    let mut f = Fixture::new("abc");
    f.h.ctrl('q');
    assert!(!f.quit());
    assert_eq!(f.text(), "abc");
}

#[test]
fn keys_do_not_reach_the_editor_while_the_dialog_is_open() {
    let mut f = Fixture::new("abc");
    f.h.type_text("d");
    f.h.press(KeyCode::Esc);
    f.h.type_text("zzz");
    f.h.ctrl('s');
    assert_eq!(f.text(), "dabc");
    assert_eq!(f.disk(), "abc");
}

/// Sends a left click (press and release) at the screen cell `(x, y)`.
fn click(h: &mut Harness<AffeApp>, x: u16, y: u16) {
    let time = Instant::now();
    for kind in [
        MouseKind::Down(MouseButton::Left),
        MouseKind::Drag(MouseButton::Left),
        MouseKind::Up(MouseButton::Left),
    ] {
        h.send(Event::Mouse(MouseEvent {
            kind,
            x,
            y,
            mods: Modifiers::NONE,
            time,
        }));
    }
}

#[test]
fn clicking_the_editor_moves_the_cursor_and_the_status_bar_follows() {
    let mut f = Fixture::new("first\nsecond line\n");
    // Row 0 is the menu bar and row 1 the top bar; the line numbers are 3 wide, the git prefix 2.
    click(&mut f.h, 3 + 2 + 4, 3);
    assert_eq!(f.bottom().1, "     2:5   🐵 ");
    assert!(f.bottom().0.contains("Esc = Exit"), "no selection info");
}

#[test]
fn clicks_on_the_status_bars_do_nothing() {
    let mut f = Fixture::new("first\nsecond line\n");
    click(&mut f.h, 3 + 4, 3);
    let before = f.bottom();
    for (x, y) in [(5, 1), (0, 1), (69, 1), (5, 7), (60, 7), (0, 7)] {
        click(&mut f.h, x, y);
        f.h.send(Event::Mouse(MouseEvent {
            kind: MouseKind::Wheel {
                direction: WheelDirection::Down,
                count: 1,
            },
            x,
            y,
            mods: Modifiers::NONE,
            time: Instant::now(),
        }));
    }
    assert_eq!(f.bottom(), before);
    assert!(f.h.app.editor().buffer().selection_anchor().is_none());
    assert_eq!(f.text(), "first\nsecond line\n");
    assert!(!f.quit());
}

#[test]
fn mouse_events_do_not_reach_the_editor_while_the_dialog_is_open() {
    // A taller screen, so that there is editor area below the dialog to click on.
    let app = AffeApp::new(options(
        Path::new("notes.txt"),
        "first\nsecond line\n",
        false,
    ));
    let mut h = Harness::new(app, 70, 20);
    h.type_text("x");
    h.press(KeyCode::Esc);
    assert!(h.app.ui().has_modal());
    let before = h.app.bar_texts(false);
    // Everywhere but on the dialog (rows 6..=12, columns 4..=64; a click on its buttons would
    // close it): the editor above, below and beside it, and both bars.
    let mut cells: Vec<(u16, u16)> = (1..19)
        .filter(|y| !(6..=12).contains(y))
        .flat_map(|y| (0..70).step_by(3).map(move |x| (x, y)))
        .collect();
    cells.extend((6..=12).flat_map(|y| [(0, y), (2, y), (68, y)]));
    // Row 0 is the menu bar: its titles do not open a menu behind the dialog either.
    cells.extend((0..70).step_by(5).map(|x| (x, 0)));
    for (x, y) in cells {
        click(&mut h, x, y);
    }
    h.send(Event::Mouse(MouseEvent {
        kind: MouseKind::Wheel {
            direction: WheelDirection::Down,
            count: 3,
        },
        x: 10,
        y: 15,
        mods: Modifiers::NONE,
        time: Instant::now(),
    }));
    assert!(h.app.ui().has_modal());
    assert_eq!(h.app.bar_texts(false), before, "the cursor did not move");
    assert!(h.app.editor().buffer().selection_anchor().is_none());
    assert_eq!(h.app.editor().buffer().text(), "xfirst\nsecond line\n");
    assert!(!h.app.should_quit());
}

#[test]
fn resizing_redraws_both_bars() {
    let mut f = Fixture::new("abc");
    f.h.resize(30, 5);
    let lines = f.h.lines();
    assert_eq!(lines.len(), 5);
    assert!(lines[0].starts_with(" File  Edit  View  Help"), "{lines:?}");
    assert!(lines[1].starts_with(" "));
    assert!(lines[4].starts_with(" Esc = Exit"));
    assert_eq!(f.h.tb.style_at(29, 4).bg, f.h.tb.style_at(0, 4).bg);
}

#[test]
fn narrow_screens_keep_the_cursor_position_visible() {
    let mut f = Fixture::new("abc");
    f.h.resize(24, 4);
    let bottom = f.h.lines().pop().unwrap();
    assert!(bottom.ends_with("1:1   🐵"), "{bottom:?}");
}

#[test]
fn window_title_is_affe_and_the_basename() {
    assert_eq!(
        window_title(Path::new("/tmp/dir/notes.txt")),
        "affe: notes.txt"
    );
    assert_eq!(window_title(Path::new("notes.txt")), "affe: notes.txt");
}

#[test]
fn clipboard_keys_work_through_the_whole_app() {
    let clip = MemoryClipboard::new();
    let mut opts = options(Path::new("notes.txt"), "one\ntwo\n", false);
    opts.clipboard = SharedClipboard::new(clip.clone());
    let mut h = Harness::new(AffeApp::new(opts), 60, 8);

    h.ctrl('c'); // the whole first line, left selected
    assert_eq!(clip.contents(), "one\n");
    assert_eq!(
        h.app.bar_texts(false).1,
        "(selected chars: 4, lines: 2)     2:1   🐵 "
    );
    h.ctrl('x'); // cut it
    assert_eq!(h.app.editor().buffer().text(), "two\n");
    h.press(KeyCode::Down);
    h.ctrl('v');
    assert_eq!(h.app.editor().buffer().text(), "two\none\n");
    h.paste("x\r\ny");
    assert_eq!(h.app.editor().buffer().text(), "two\none\nx\ny");
    assert_eq!(
        clip.contents(),
        "one\n",
        "a bracketed paste does not touch the clipboard"
    );
    // The clipboard handle given to the app is the one of the editor.
    let mut shared = h.app.editor().clipboard();
    assert_eq!(
        igel::widgets::ClipboardProvider::text(&mut shared).as_deref(),
        Some("one\n")
    );
}

// Helper on the harness used above.
impl Harness<AffeApp> {
    fn top(&self) -> String {
        self.app.bar_texts(true).0
    }
}

#[test]
fn highlight_replies_arrive_as_user_events_and_redraw_the_editor() {
    use std::sync::mpsc;
    use std::time::Duration;

    let dir = TempDir::new();
    let path = dir.join("code.py");
    let text = "def f(x):\n    return x\n";
    let app = AffeApp::new(options(&path, text, false));
    let mut h = Harness::new(app, 40, 6);
    let (tx, rx) = mpsc::channel();
    // What `main` does with the event loop's `AppHandle`: a sink that posts the reply.
    h.app
        .attach_highlighter(crate::highlight::worker::spawn(move |reply| {
            tx.send(AppEvent::Highlight(reply)).is_ok()
        }));
    h.draw();
    // The text is on screen at once, uncoloured; `return` is in row 3 (row 0 is the menu bar, row 1 the top bar), after
    // the line number margin, the git prefix and the indentation. (Not `def`: the cursor is on it, and the word
    // under the cursor has its own colour.)
    let (x, y) = (9, 3);
    let plain = h.tb.style_at(x, y);
    assert!(h.lines()[2].contains("def f(x):"));

    let event = rx.recv_timeout(Duration::from_secs(60)).expect("a reply");
    // `handle_event` says that the screen must be redrawn.
    assert!(h.app.handle_event(Event::User(event)));
    h.draw();
    assert_ne!(
        h.tb.style_at(x, y).fg,
        plain.fg,
        "`return` has a syntax colour now"
    );
    assert_eq!(h.tb.style_at(x, y).bg, plain.bg);
    // Nothing more to say: the document is small and was highlighted in one go.
    let again = rx.recv_timeout(Duration::from_millis(200));
    assert!(again.is_err(), "the worker is quiet");
}
