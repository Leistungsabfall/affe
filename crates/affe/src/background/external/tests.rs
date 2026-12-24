//! The worker half of `149165e:test/test_check_for_external_changes.py` (when the file is read, when an
//! event is posted) and the edge cases around it. The UI half (the dialog, Ignore, Reload) is in
//! `app::external_tests`.

use std::fs::{self, File};
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime};

use super::*;
use crate::background::Shared;
use crate::background::testing::run_once;
use crate::file::testutil::TempDir;

struct Fixture {
    _dir: TempDir,
    path: PathBuf,
    shared: Arc<Shared>,
    task: ExternalChanges,
    reads: Arc<AtomicUsize>,
    now: Instant,
}

impl Fixture {
    /// A file with `a\n` that the editor shows, saved; the check has not read it yet.
    fn new() -> Fixture {
        Fixture::with_reader(|_| {})
    }

    /// `before_read` runs at the start of the first read of the file only.
    fn with_reader(before_read: impl FnOnce(&Shared) + Send + 'static) -> Fixture {
        let dir = TempDir::new();
        let path = dir.join("file.txt");
        fs::write(&path, "a\n").unwrap();
        let shared = Shared::new(Rope::from_str("a\n"));
        let reads = Arc::new(AtomicUsize::new(0));
        let (counter, state) = (Arc::clone(&reads), Arc::clone(&shared));
        let mut before_read = Some(before_read);
        let task = ExternalChanges::with_reader(
            path.clone(),
            Box::new(move |p| {
                counter.fetch_add(1, Ordering::SeqCst);
                if let Some(hook) = before_read.take() {
                    hook(&state);
                }
                file::read_file(p)
            }),
        );
        Fixture {
            _dir: dir,
            path,
            shared,
            task,
            reads,
            now: Instant::now(),
        }
    }

    fn tick(&mut self) -> Vec<ExternalChange> {
        self.now += Duration::from_secs(1);
        run_once(&mut self.task, &self.shared, self.now)
            .into_iter()
            .map(|event| match event {
                AppEvent::ExternalChange(change) => change,
                other => panic!("unexpected event {other:?}"),
            })
            .collect()
    }

    fn reads(&self) -> usize {
        self.reads.load(Ordering::SeqCst)
    }

    /// Writes `text` and moves the modification time on by `step` seconds, so the signature
    /// changes even if the file system's timestamps are coarse and the size stays the same.
    fn write_at(&self, text: &str, step: u64) {
        self.write_bytes_at(text.as_bytes(), step);
    }

    fn write_bytes_at(&self, bytes: &[u8], step: u64) {
        fs::write(&self.path, bytes).unwrap();
        let file = File::options().write(true).open(&self.path).unwrap();
        file.set_modified(SystemTime::now() + Duration::from_secs(step))
            .unwrap();
    }
}

fn disk_text(change: &ExternalChange) -> String {
    change.disk.to_string()
}

#[test]
fn file_is_only_read_if_changed() {
    // test_file_is_only_read_if_changed
    let mut f = Fixture::new();
    assert!(f.tick().is_empty());
    assert!(f.tick().is_empty());
    assert_eq!(f.reads(), 1);

    f.write_at("b\n", 100);
    let events = f.tick();
    assert_eq!(f.reads(), 2);
    assert_eq!(events.len(), 1);
    assert_eq!(disk_text(&events[0]), "b\n");
    assert_eq!(events[0].generation, f.shared.generation());
}

#[test]
fn the_first_run_reads_and_a_known_signature_does_not() {
    let mut f = Fixture::new();
    f.tick();
    assert_eq!(f.reads(), 1);

    // As in `main`: the signature was taken before the editor read the file.
    let mut g = Fixture::new();
    let now = g.now;
    let reads = Arc::clone(&g.reads);
    g.task = ExternalChanges::starting_at(g.path.clone(), Signature::of(&g.path), now);
    g.task.read = Box::new(move |p| {
        reads.fetch_add(1, Ordering::SeqCst);
        file::read_file(p)
    });
    assert!(g.tick().is_empty());
    assert_eq!(g.reads(), 0);

    // The file changed between that stat and the next tick.
    g.write_at("changed\n", 100);
    assert_eq!(g.tick().len(), 1);
    assert_eq!(g.reads(), 1);
}

#[test]
fn file_is_read_after_the_full_check_interval() {
    // test_file_is_read_after_full_check_interval
    let mut f = Fixture::new();
    f.tick();
    f.now += FULL_CHECK_INTERVAL - Duration::from_secs(2);
    f.tick(); // 9 s after the read
    assert_eq!(f.reads(), 1);
    f.tick(); // 10 s
    assert_eq!(f.reads(), 2);
    f.now += FULL_CHECK_INTERVAL - Duration::from_secs(2);
    f.tick();
    assert_eq!(f.reads(), 2, "the interval counts from the last read");
}

#[test]
fn a_modification_the_signature_cannot_show_is_found_by_the_full_read() {
    let mut f = Fixture::new();
    let before = fs::metadata(&f.path).unwrap().modified().unwrap();
    f.tick();
    // Same size, same mtime (reset below): only the ctime and the content tell.
    fs::write(&f.path, "z\n").unwrap();
    File::options()
        .write(true)
        .open(&f.path)
        .unwrap()
        .set_modified(before)
        .unwrap();
    f.now += FULL_CHECK_INTERVAL;
    let events = f.tick();
    assert_eq!(events.len(), 1);
    assert_eq!(disk_text(&events[0]), "z\n");
}

#[test]
fn file_is_read_again_if_a_save_was_in_progress() {
    // test_file_is_read_again_if_save_was_in_progress
    let mut f = Fixture::with_reader(|shared| shared.set_save_in_progress(true));
    f.write_at("other\n", 100);
    assert!(f.tick().is_empty(), "the read is thrown away");
    f.shared.set_save_in_progress(false);
    // The read of the next tick finds the same file: nothing was remembered.
    let events = f.tick();
    assert_eq!(f.reads(), 2);
    assert_eq!(events.len(), 1, "read again, so it is seen now");
}

#[test]
fn nothing_happens_while_a_save_is_in_progress() {
    let mut f = Fixture::new();
    f.shared.set_save_in_progress(true);
    f.write_at("other\n", 100);
    assert!(f.tick().is_empty());
    assert_eq!(f.reads(), 0);
    f.shared.set_save_in_progress(false);
    assert_eq!(f.tick().len(), 1);
}

#[test]
fn nothing_happens_while_the_editor_is_not_focused() {
    let mut f = Fixture::new();
    f.write_at("other\n", 100);
    f.shared.set_editor_focused(false); // a dialog, the menu or a toolbar has the focus
    assert!(f.tick().is_empty());
    assert!(f.tick().is_empty());
    assert_eq!(f.reads(), 0);
    f.shared.set_editor_focused(true);
    assert_eq!(f.tick().len(), 1);
}

#[test]
fn a_change_to_the_saved_text_during_the_read_is_not_reported() {
    // A save that starts and ends while the file is being read: the text read is older than the
    // saved text, and must not be taken for an external change.
    let mut f =
        Fixture::with_reader(|shared| shared.set_saved(Rope::from_str("saved meanwhile\n")));
    f.write_at("other\n", 100);
    assert!(f.tick().is_empty());
    // Next tick: read again, and the text on disk is compared with the new saved text.
    assert_eq!(f.tick().len(), 1);
    assert_eq!(f.reads(), 2);
}

#[test]
fn the_text_on_disk_equal_to_the_saved_text_is_no_change() {
    let mut f = Fixture::new();
    f.tick();
    // Touched, same content: read (the signature changed), but nothing to report.
    f.write_at("a\n", 100);
    assert!(f.tick().is_empty());
    assert_eq!(f.reads(), 2);
}

#[test]
fn affes_own_write_is_not_an_external_change() {
    let mut f = Fixture::new();
    f.tick();
    // What `EditorView::save` does: flag, write, publish the saved text, unflag.
    f.shared.set_save_in_progress(true);
    f.write_at("new text\n", 100);
    f.shared.set_saved(Rope::from_str("new text\n"));
    f.shared.set_save_in_progress(false);
    assert!(f.tick().is_empty());
    assert_eq!(f.reads(), 2, "the signature changed, so the file was read");
    assert!(f.tick().is_empty());
}

#[test]
fn a_reported_change_is_not_reported_again_once_the_saved_text_is_set() {
    let mut f = Fixture::new();
    f.tick();
    f.write_at("b\n", 100);
    let events = f.tick();
    assert_eq!(events.len(), 1);
    // The UI took the text on disk as the saved text.
    f.shared.set_saved(events[0].disk.clone());
    f.now += FULL_CHECK_INTERVAL;
    assert!(f.tick().is_empty());
    assert!(f.tick().is_empty());
}

#[test]
fn a_missing_file_reads_as_the_empty_text() {
    // Python's read_file returns '' for a missing file.
    let mut f = Fixture::new();
    f.tick();
    fs::remove_file(&f.path).unwrap();
    let events = f.tick();
    assert_eq!(events.len(), 1);
    assert_eq!(disk_text(&events[0]), "");

    // A new file (never written) that is empty in the editor: nothing to report.
    let mut g = Fixture::new();
    fs::remove_file(&g.path).unwrap();
    g.shared.set_saved(Rope::new());
    assert!(g.tick().is_empty());
    assert!(g.tick().is_empty());
    assert_eq!(g.reads(), 1);
}

#[test]
fn a_file_that_cannot_be_read_is_skipped_without_remembering_anything() {
    // A directory cannot be read as a file. The tick is skipped, then tried again.
    let mut f = Fixture::new();
    fs::remove_file(&f.path).unwrap();
    fs::create_dir(&f.path).unwrap();
    assert!(f.tick().is_empty());
    assert!(f.tick().is_empty());
    assert_eq!(f.reads(), 2);

    // The same for a reader that fails.
    let mut g = Fixture::new();
    g.task.read = Box::new(|_| Err(io::Error::from(io::ErrorKind::PermissionDenied)));
    assert!(g.tick().is_empty());
}

#[test]
fn text_is_decoded_like_the_editor_does() {
    // Latin-1 fallback, CRLF and CR become LF: a file the editor opened as `a\nb\n` and a
    // Windows-style version of it are the same text.
    let mut f = Fixture::new();
    f.shared.set_saved(Rope::from_str("a\nb\n"));
    fs::write(&f.path, "a\r\nb\r").unwrap();
    assert!(f.tick().is_empty());

    f.write_bytes_at(b"caf\xe9\n", 100); // Latin-1, not valid UTF-8
    let events = f.tick();
    assert_eq!(events.len(), 1);
    assert_eq!(disk_text(&events[0]), "caf\u{e9}\n");
}

#[test]
fn idle_ticks_read_nothing_and_post_nothing() {
    let mut f = Fixture::new();
    f.tick();
    for _ in 0..8 {
        assert!(f.tick().is_empty());
    }
    assert_eq!(f.reads(), 1);
}

#[test]
fn the_signature_changes_with_the_mtime_the_size_and_the_inode() {
    let dir = TempDir::new();
    let path = dir.join("f");
    fs::write(&path, "one").unwrap();
    let first = Signature::of(&path).unwrap();
    assert_eq!(Signature::of(&path), Some(first));

    let file = File::options().write(true).open(&path).unwrap();
    file.set_modified(SystemTime::now() + Duration::from_secs(50))
        .unwrap();
    let touched = Signature::of(&path).unwrap();
    assert_ne!(touched, first);

    fs::write(&path, "longer").unwrap();
    assert_ne!(Signature::of(&path).unwrap(), touched);

    // Another file moved over it: another inode (and ctime), same name.
    let other = dir.join("g");
    fs::write(&other, "longer").unwrap();
    let before = Signature::of(&path).unwrap();
    fs::rename(&other, &path).unwrap();
    assert_ne!(Signature::of(&path).unwrap(), before);

    assert_eq!(Signature::of(&dir.join("missing")), None);
}
