//! The external-change flow through the whole application: the background task finds a change
//! on disk, the UI takes the saved text, the dialog opens, Ignore and Reload do their work.
//! Includes the UI half of `149165e:test/test_check_for_external_changes.py`; the worker half is in
//! `background::external::tests`.
//!
//! The task is run by hand, one tick at a time, with a clock the tests move forward: no thread,
//! no sleeping.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime};

use igel::widgets::MemoryClipboard;
use igel::{Event, Key, KeyCode, Rope};

use super::{AffeApp, AppEvent, AppOptions};
use crate::background::external::{ExternalChange, ExternalChanges, FULL_CHECK_INTERVAL};
use crate::background::testing::run_once;
use crate::clipboard::SharedClipboard;
use crate::editor::EditorView;
use crate::file::{self, testutil::TempDir};
use crate::highlight::worker::{HighlightClient, HighlightReply, Request};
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

struct Fx {
    h: Harness<AffeApp>,
    path: PathBuf,
    _dir: TempDir,
    task: ExternalChanges,
    now: Instant,
    reads: Arc<AtomicUsize>,
}

impl Fx {
    /// A file with `content`, open in the editor (70x10 screen), not read by the task yet.
    fn new(content: &str) -> Fx {
        Fx::build(content, false)
    }

    fn build(content: &str, read_only: bool) -> Fx {
        let dir = TempDir::new();
        let path = dir.join("notes.txt");
        fs::write(&path, content).unwrap();
        let app = AffeApp::new(options(&path, content, read_only));
        let reads = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&reads);
        let task = ExternalChanges::with_reader(
            path.clone(),
            Box::new(move |p| {
                counter.fetch_add(1, Ordering::SeqCst);
                file::read_file(p)
            }),
        );
        Fx {
            h: Harness::new(app, 70, 10),
            path,
            _dir: dir,
            task,
            now: Instant::now(),
            reads,
        }
    }

    /// One tick of the worker; the events it posts go to the app. Returns how many.
    fn tick(&mut self) -> usize {
        self.now += Duration::from_secs(1);
        let events = run_once(&mut self.task, &self.h.app.background_state(), self.now);
        let n = events.len();
        for event in events {
            self.h.send(Event::User(event));
        }
        n
    }

    /// Another program writes `text`; the modification time moves on by `step` seconds so the
    /// stat signature differs on any file system.
    fn write(&self, text: &str, step: u64) {
        fs::write(&self.path, text).unwrap();
        File::options()
            .write(true)
            .open(&self.path)
            .unwrap()
            .set_modified(SystemTime::now() + Duration::from_secs(step))
            .unwrap();
    }

    fn editor_mut(&mut self) -> &mut EditorView {
        let id = self.h.app.editor_id();
        self.h.app.ui_mut().get_mut::<EditorView>(id).unwrap()
    }

    fn text(&self) -> String {
        self.h.app.editor().buffer().text()
    }

    fn saved(&self) -> String {
        self.h.app.editor().saved_text().to_string()
    }

    fn unsaved(&self) -> bool {
        self.h.app.editor().is_unsaved()
    }

    fn dialog(&self) -> bool {
        self.h.app.ui().has_modal()
    }

    fn reads(&self) -> usize {
        self.reads.load(Ordering::SeqCst)
    }

    fn cursor(&self) -> (usize, usize) {
        self.h.app.editor().cursor_row_col()
    }

    fn screen(&self) -> String {
        self.h.lines().join("\n")
    }

    fn worker_sees_focus(&self) -> bool {
        self.h.app.background_state().editor_focused()
    }
}

// ---- 149165e:test/test_check_for_external_changes.py ---------------------------------------------------------

#[test]
fn file_is_only_read_if_changed() {
    let mut f = Fx::new("a\n");
    f.tick();
    f.tick();
    assert_eq!(f.reads(), 1);
    assert!(!f.dialog());

    // The editor text is changed to what the file will contain.
    f.editor_mut().buffer_mut().replace_range(0..2, "b\n");
    f.write("b\n", 100);
    f.tick();
    assert_eq!(f.reads(), 2);
    assert_eq!(f.saved(), "b\n");
    assert!(!f.dialog(), "the text equals the new file content");
    assert!(!f.unsaved());
}

#[test]
fn dialog_is_shown_if_unsaved_text_differs() {
    let mut f = Fx::new("a\n");
    f.editor_mut().buffer_mut().replace_range(0..2, "unsaved\n");
    assert_eq!(f.tick(), 0);
    assert!(!f.dialog());

    f.write("changed\n", 100);
    assert_eq!(f.tick(), 1);
    assert!(f.dialog());
    assert_eq!(f.saved(), "changed\n");
    assert_eq!(f.text(), "unsaved\n");
}

#[test]
fn file_is_read_after_the_full_check_interval() {
    let mut f = Fx::new("a\n");
    f.tick();
    f.now += FULL_CHECK_INTERVAL;
    f.tick();
    assert_eq!(f.reads(), 2);
}

#[test]
fn file_is_read_again_if_a_save_was_in_progress() {
    let mut f = Fx::new("a\n");
    f.write("b\n", 100);
    let shared = f.h.app.background_state();
    f.task = ExternalChanges::with_reader(f.path.clone(), {
        let mut first = true;
        Box::new(move |p| {
            if std::mem::take(&mut first) {
                shared.set_save_in_progress(true);
            }
            file::read_file(p)
        })
    });
    assert_eq!(f.tick(), 0);
    f.h.app.background_state().set_save_in_progress(false);
    assert_eq!(f.tick(), 1, "read again after the save");
    assert!(f.dialog());
}

// ---- when the dialog opens -----------------------------------------------------------------------

#[test]
fn no_unsaved_changes_and_the_file_changes_shows_the_dialog() {
    // The editor text equals the *old* saved text, the disk differs: after `saved_text = disk`
    // the editor text differs from it, so Python shows the dialog. The unsaved marker shows.
    let mut f = Fx::new("a\n");
    f.tick();
    assert!(!f.unsaved());
    f.write("changed elsewhere\n", 100);
    assert_eq!(f.tick(), 1);
    assert!(f.dialog());
    assert!(f.unsaved());
    assert_eq!(
        f.h.app.bar_texts(true).0.trim(),
        format!("{}*", f.path.display())
    );
    assert!(
        f.screen()
            .contains("File content of 'notes.txt' has changed")
    );
    assert!(
        f.screen()
            .contains("The file on disk has been externally modified.")
    );
}

#[test]
fn only_the_unsaved_marker_changes_when_the_editor_already_has_the_disk_text() {
    let mut f = Fx::new("a\n");
    f.tick();
    f.h.type_text("b"); // the text is "ba\n"
    assert!(f.unsaved());
    f.write("ba\n", 100);
    assert_eq!(f.tick(), 1);
    assert!(!f.dialog());
    assert!(!f.unsaved());
    assert!(!f.h.app.bar_texts(true).0.ends_with('*'));
}

#[test]
fn a_deleted_file_reads_as_empty_text_and_opens_the_dialog() {
    let mut f = Fx::new("a\n");
    f.tick();
    fs::remove_file(&f.path).unwrap();
    assert_eq!(f.tick(), 1);
    assert!(f.dialog());
    assert_eq!(f.saved(), "");
}

#[test]
fn affes_own_save_is_not_an_external_change() {
    let mut f = Fx::new("a  \n");
    f.tick();
    f.h.type_text("b");
    f.h.ctrl('s');
    assert!(!f.unsaved());
    assert_eq!(fs::read_to_string(&f.path).unwrap(), "ba\n");
    assert_eq!(f.tick(), 0);
    assert!(!f.dialog());
    assert_eq!(
        f.reads(),
        2,
        "the file was read, the text is the saved text"
    );
    f.now += FULL_CHECK_INTERVAL;
    assert_eq!(f.tick(), 0);
}

#[test]
fn a_failed_save_does_not_leave_the_worker_waiting_or_change_the_saved_text() {
    let mut f = Fx::new("a\n");
    f.tick();
    let shared = f.h.app.background_state();
    let generation = shared.generation();
    // The write fails: the path is a directory now.
    fs::remove_file(&f.path).unwrap();
    fs::create_dir(&f.path).unwrap();
    f.h.type_text("x");
    f.h.ctrl('s');
    assert!(!shared.save_in_progress());
    assert_eq!(shared.generation(), generation);
    assert!(f.unsaved());
}

#[test]
fn an_event_from_before_a_save_is_dropped() {
    let mut f = Fx::new("a\n");
    f.tick();
    f.write("other\n", 100);
    f.now += Duration::from_secs(1);
    let events = run_once(&mut f.task, &f.h.app.background_state(), f.now);
    assert_eq!(events.len(), 1);
    // The user saves before the event is handled.
    f.h.type_text("x");
    f.h.ctrl('s');
    for event in events {
        f.h.send(Event::User(event));
    }
    assert!(!f.dialog());
    assert!(!f.unsaved());
    assert_eq!(f.saved(), "xa\n");
}

// ---- what takes the focus away -------------------------------------------------------------------

#[test]
fn the_worker_is_told_when_the_editor_loses_the_focus() {
    let mut f = Fx::new("a\n");
    assert!(f.worker_sees_focus());
    f.h.press(KeyCode::F(7)); // the menu
    assert!(!f.worker_sees_focus());
    f.write("b\n", 100);
    assert_eq!(f.tick(), 0);
    assert_eq!(f.reads(), 0);
    f.h.press(KeyCode::Esc); // closes the menu
    assert!(f.worker_sees_focus());
    assert_eq!(f.tick(), 1);
}

#[test]
fn the_find_toolbar_has_the_focus_too() {
    let mut f = Fx::new("a\n");
    f.h.ctrl('f');
    assert!(!f.worker_sees_focus());
    f.write("b\n", 100);
    assert_eq!(f.tick(), 0);
    f.h.press(KeyCode::Esc);
    assert!(f.worker_sees_focus());
    assert_eq!(f.tick(), 1);
}

#[test]
fn no_second_dialog_while_one_is_open() {
    let mut f = Fx::new("a\n");
    f.tick();
    f.write("one\n", 100);
    assert_eq!(f.tick(), 1);
    assert!(f.dialog());
    assert!(!f.worker_sees_focus());

    // The file changes again while the dialog is open: the worker does not even look.
    f.write("two\n", 200);
    assert_eq!(f.tick(), 0);
    f.now += FULL_CHECK_INTERVAL;
    assert_eq!(f.tick(), 0);

    // An event that is already on its way finds the dialog open and is dropped.
    let event = AppEvent::ExternalChange(ExternalChange {
        generation: f.h.app.background_state().generation(),
        disk: Rope::from_str("three\n"),
    });
    f.h.send(Event::User(event));
    assert_eq!(f.saved(), "one\n");
}

#[test]
fn nothing_is_reported_again_every_tick() {
    let mut f = Fx::new("a\n");
    f.tick();
    f.write("changed\n", 100);
    assert_eq!(f.tick(), 1);
    f.h.press(KeyCode::Enter); // Ignore
    assert!(!f.dialog());
    for _ in 0..3 {
        assert_eq!(f.tick(), 0);
    }
    f.now += FULL_CHECK_INTERVAL;
    assert_eq!(f.tick(), 0, "the saved text is the disk text now");
}

// ---- Ignore, Reload, Esc -------------------------------------------------------------------------

#[test]
fn ignore_keeps_the_text_and_takes_the_file_as_saved() {
    let mut f = Fx::new("a\nb\n");
    f.tick();
    f.h.type_text("x");
    f.write("disk one\n", 100);
    f.tick();
    assert!(f.dialog());
    // The file changes again while the dialog is open: Ignore reads it again.
    f.write("disk two\n", 200);
    f.h.press(KeyCode::Enter);
    assert!(!f.dialog());
    assert_eq!(f.text(), "xa\nb\n");
    assert_eq!(f.saved(), "disk two\n");
    assert!(f.unsaved());
    assert_eq!(
        f.tick(),
        0,
        "the change made during the dialog is not reported"
    );
    assert!(!f.dialog());
    // The editor has the focus again.
    f.h.type_text("y");
    assert_eq!(f.text(), "xya\nb\n");
    assert!(f.worker_sees_focus());
}

#[test]
fn reload_replaces_the_text_and_keeps_the_cursor() {
    let mut f = Fx::new("one\ntwo\nthree\n");
    f.tick();
    f.h.press(KeyCode::Down);
    f.h.press(KeyCode::Down);
    f.h.press(KeyCode::End);
    f.h.type_text("!");
    assert_eq!(f.cursor(), (3, 7));
    f.write("alpha\nbeta\ngamma delta\nepsilon\n", 100);
    f.tick();
    assert!(f.dialog());
    f.h.press(KeyCode::Right); // Ignore -> Reload from disk
    f.h.press(KeyCode::Enter);
    assert!(!f.dialog());
    assert_eq!(f.text(), "alpha\nbeta\ngamma delta\nepsilon\n");
    assert_eq!(f.saved(), f.text());
    assert!(!f.unsaved());
    assert_eq!(f.cursor(), (3, 7), "same row and column");
    assert_eq!(f.tick(), 0);
    // Typing goes on at the cursor.
    f.h.type_text("X");
    assert_eq!(f.text(), "alpha\nbeta\ngamma Xdelta\nepsilon\n");
}

#[test]
fn reload_clamps_the_cursor_to_the_new_text() {
    let mut f = Fx::new("one\ntwo\nthree\n");
    f.tick();
    f.h.press(KeyCode::Down);
    f.h.press(KeyCode::Down);
    f.h.press(KeyCode::End);
    f.h.type_text("!"); // row 3, col 7
    f.write("a\nb\n", 100);
    f.tick();
    f.h.press(KeyCode::Right);
    f.h.press(KeyCode::Enter);
    assert_eq!(f.text(), "a\nb\n");
    assert_eq!(f.cursor(), (3, 1), "the last line, which is empty");
}

#[test]
fn reload_is_one_undo_step_that_brings_back_the_replaced_text() {
    let mut f = Fx::new("one\n");
    f.tick();
    f.h.type_text("mine ");
    f.write("theirs\n", 100);
    f.tick();
    f.h.press(KeyCode::Right);
    f.h.press(KeyCode::Enter);
    assert_eq!(f.text(), "theirs\n");
    f.h.ctrl('z');
    assert_eq!(f.text(), "mine one\n");
    assert!(f.unsaved(), "against the disk text");
    f.h.ctrl('y');
    assert_eq!(f.text(), "theirs\n");
    assert!(!f.unsaved());
}

#[test]
fn reload_works_for_a_read_only_file_and_keeps_it_read_only() {
    let mut f = Fx::build("one\n", true);
    f.tick();
    f.write("two\n", 100);
    f.tick();
    assert!(f.dialog());
    f.h.press(KeyCode::Right);
    f.h.press(KeyCode::Enter);
    assert_eq!(f.text(), "two\n");
    assert!(f.h.app.editor().is_read_only());
    f.h.type_text("x");
    assert_eq!(f.text(), "two\n", "still read-only");
    assert!(!f.unsaved());
}

#[test]
fn esc_closes_the_dialog_like_ignore_without_reading_the_file_again() {
    let mut f = Fx::new("a\n");
    f.tick();
    f.write("disk\n", 100);
    f.tick();
    f.h.press(KeyCode::Esc);
    assert!(!f.dialog());
    assert_eq!(f.saved(), "disk\n");
    assert_eq!(f.text(), "a\n");
    assert_eq!(f.tick(), 0);
}

#[test]
fn a_file_that_cannot_be_read_by_reload_leaves_everything_alone() {
    let mut f = Fx::new("a\n");
    f.tick();
    f.write("disk\n", 100);
    f.tick();
    // The file turns into a directory while the dialog is open: reading it fails.
    fs::remove_file(&f.path).unwrap();
    fs::create_dir(&f.path).unwrap();
    f.h.press(KeyCode::Right);
    f.h.press(KeyCode::Enter);
    assert!(!f.dialog());
    assert_eq!(f.text(), "a\n");
    assert_eq!(f.saved(), "disk\n");
}

// ---- reload resets what was derived from the old text ---------------------------------------------

/// An app whose editor sends its highlighter requests to the returned receiver.
fn with_highlighter(content: &str) -> (Fx, mpsc::Receiver<Request>) {
    let mut f = Fx::new(content);
    let (tx, rx) = mpsc::channel();
    f.h.app.attach_highlighter(HighlightClient::from_sender(tx));
    f.h.draw();
    (f, rx)
}

#[test]
fn reload_sends_the_new_text_to_the_highlighter_in_full_and_refuses_old_replies() {
    let (mut f, rx) = with_highlighter("one\ntwo\n");
    f.tick();
    // The first frame: detection and the first update.
    let first: Vec<Request> = rx.try_iter().collect();
    assert!(first.iter().any(|r| matches!(r, Request::Update(_))));

    f.write("# a\n# b\n# c\n", 100);
    f.tick();
    f.h.press(KeyCode::Right);
    f.h.press(KeyCode::Enter);
    assert_eq!(f.text(), "# a\n# b\n# c\n");
    let after: Vec<Request> = rx.try_iter().collect();
    let update = after
        .iter()
        .find_map(|r| match r {
            Request::Update(u) => Some(u),
            _ => None,
        })
        .expect("an update after the reload");
    assert_eq!(update.rope.to_string(), "# a\n# b\n# c\n");
    assert!(
        update.edits.is_none(),
        "the worker starts from the whole text"
    );
    assert!(
        after.iter().any(|r| matches!(r, Request::Detect(_))),
        "the syntax is detected again"
    );

    // A reply computed for the old text arrives late: it is refused.
    let stale = HighlightReply {
        epoch: 1,
        revision: 0,
        first_line: 0,
        lines: vec![Vec::new().into(), Vec::new().into()],
        exact: true,
        styles: Arc::from(Vec::new()),
    };
    assert!(!f.editor_mut().apply_highlight(stale));
}

#[test]
fn reload_resets_find_and_completion() {
    let mut f = Fx::new("apple apple\n");
    f.tick();
    // Find: two matches in the old text.
    f.h.ctrl('f');
    f.h.type_text("apple");
    assert!(
        f.editor_mut()
            .find_count(&crate::find::FindQuery::new("apple", false))
            == 2
    );
    f.h.press(KeyCode::Esc); // hide the toolbar
    // Completion: build the word index.
    f.h.key(Key::ctrl(KeyCode::End));
    f.h.type_text("app");
    f.h.key(Key::ctrl(KeyCode::Char(' ')));
    assert!(f.h.app.editor().completion_active());

    f.write("banana banana banana\n", 100);
    f.tick();
    f.h.press(KeyCode::Right);
    f.h.press(KeyCode::Enter);
    assert_eq!(f.text(), "banana banana banana\n");

    let editor = f.editor_mut();
    assert_eq!(
        editor.find_count(&crate::find::FindQuery::new("apple", false)),
        0
    );
    assert_eq!(
        editor.find_count(&crate::find::FindQuery::new("banana", false)),
        3
    );
    assert!(!editor.completion_active());
    assert!(editor.completion_popup().is_none());

    // The word index is built again from the new text: only its words are suggested.
    f.h.key(Key::ctrl(KeyCode::End));
    f.h.type_text(" ban");
    f.h.key(Key::ctrl(KeyCode::Char(' ')));
    let (items, _, _) = f.h.app.completion_popup().expect("a popup");
    assert_eq!(items, ["banana"]);
}

#[test]
fn reload_leaves_the_editor_usable_after_editing_the_old_text() {
    // The word index of the old text must not leak into the new one, and saving afterwards
    // writes the new text.
    let mut f = Fx::new("alpha beta\n");
    f.tick();
    f.h.type_text("zzz ");
    f.write("gamma\n", 100);
    f.tick();
    f.h.press(KeyCode::Right);
    f.h.press(KeyCode::Enter);
    f.h.type_text("!");
    f.h.ctrl('s');
    assert_eq!(fs::read_to_string(&f.path).unwrap(), "gamm!a\n");
    assert_eq!(f.tick(), 0);
}

// ---- the dialog ---------------------------------------------------------------------------------------

#[test]
fn external_change_dialog_snapshot() {
    let app = AffeApp::new(options(Path::new("notes.txt"), "abc\n", false));
    let mut h = Harness::new(app, 70, 11);
    let generation = h.app.background_state().generation();
    h.send(Event::User(AppEvent::ExternalChange(ExternalChange {
        generation,
        disk: Rope::from_str("changed on disk\n"),
    })));
    insta::assert_snapshot!(h.snapshot());
}
