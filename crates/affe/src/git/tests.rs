//! The ported tests of `149165e:test/test_git_helper.py` (real repositories in temporary directories; the
//! blame tests are in [`blame`](super::blame)), tests of the fingerprint and its cache, of the background
//! task with an injected clock and a counting runner, and of the marks and the state.

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use igel::Rope;

use super::fingerprint::{self, FULL_REFRESH_INTERVAL, GitStateCache, fingerprint};
use super::*;
use crate::app::AppEvent;
use crate::background::{Shared, testing::run_once};
use crate::file::testutil::TempDir;

use Mark::{Added, Deleted, Modified};

// ---- fixtures ---------------------------------------------------------------------------------

fn git_installed() -> bool {
    cmd::which("git")
}

/// A repository in a temporary directory (`TestGit.setUp`): on branch `main`, no commits.
struct Repo {
    _dir: TempDir,
    root: PathBuf,
}

impl Repo {
    /// `None` (the test is skipped, with a message) if `git` is not installed.
    fn new() -> Option<Repo> {
        if !git_installed() {
            eprintln!("skipped: git is required");
            return None;
        }
        let dir = TempDir::new();
        let root = fs::canonicalize(dir.path()).unwrap();
        let repo = Repo { _dir: dir, root };
        repo.git(&["init", "-q"]);
        repo.git(&["symbolic-ref", "HEAD", "refs/heads/main"]);
        Some(repo)
    }

    /// `git <args>` in the repository, failing the test if it fails.
    fn git(&self, args: &[&str]) {
        self.git_in(&self.root, args);
    }

    fn git_in(&self, dir: &Path, args: &[&str]) {
        let status = Command::new("git")
            .args([
                "-c",
                "user.name=Monkey",
                "-c",
                "user.email=monkey@affe.sh",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .current_dir(dir)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?} failed");
    }

    fn create_file(&self, name: &str, text: &str) -> PathBuf {
        let path = self.root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    }

    fn commit_file(&self, name: &str, text: &str) -> PathBuf {
        let path = self.create_file(name, text);
        self.git(&["add", "--", name]);
        self.git(&["commit", "-q", "-m", "add file"]);
        path
    }
}

/// Counts the calls of the wrapped runner.
struct Counting {
    calls: Arc<AtomicUsize>,
    inner: SystemGit,
}

impl GitRunner for Counting {
    fn run(&self, cwd: &Path, args: &[&OsStr]) -> (i32, Vec<u8>) {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.inner.run(cwd, args)
    }

    fn available(&self) -> bool {
        self.inner.available()
    }
}

/// What `update_git_info.run()` plus the `Globals` of the Python tests are: the task, the state
/// the UI would hold, and the clock and the text the test controls.
struct Session {
    info: GitInfo,
    shared: Arc<Shared>,
    state: GitState,
    now: Instant,
    revision: u64,
    calls: Arc<AtomicUsize>,
    events: usize,
}

impl Session {
    /// A session of the file at `path`, whose text is `text`.
    fn open(path: &Path, text: &str) -> Session {
        Session::with_runner(path, text, |calls| {
            Box::new(Counting {
                calls,
                inner: SystemGit,
            })
        })
    }

    fn with_runner(
        path: &Path,
        text: &str,
        runner: impl FnOnce(Arc<AtomicUsize>) -> Box<dyn GitRunner>,
    ) -> Session {
        let calls = Arc::new(AtomicUsize::new(0));
        let shared = Shared::new(Rope::from_str(text));
        Session {
            info: GitInfo::with_runner(path.to_path_buf(), runner(Arc::clone(&calls))),
            shared,
            state: GitState::default(),
            now: Instant::now(),
            revision: 0,
            calls,
            events: 0,
        }
    }

    /// Runs the task once and applies what it posts, as the UI does. Returns the events.
    fn run(&mut self) -> usize {
        let events = run_once(&mut self.info, &self.shared, self.now);
        let n = events.len();
        for event in events {
            let AppEvent::GitInfo(snapshot) = event else {
                panic!("unexpected event {event:?}");
            };
            self.state.apply(snapshot, self.revision, Some(&[]));
        }
        self.events += n;
        n
    }

    /// The text of the editor changes.
    fn type_text(&mut self, text: &str) {
        self.revision += 1;
        self.shared.set_text(Rope::from_str(text), self.revision);
    }

    fn git_calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }

    fn marked_lines(&self) -> Vec<usize> {
        self.state.marks().as_slice().iter().map(|m| m.0).collect()
    }
}

// ---- ported from 149165e:test/test_git_helper.py -----------------------------------------------------------

#[test]
fn inline_diff_for_file_path_with_spaces() {
    let Some(repo) = Repo::new() else { return };
    let path = repo.commit_file("dir with spaces/my file.txt", "a\nb\nc\n");
    let mut s = Session::open(&path, "a\nB\nc\nd\n");
    s.run();

    assert_eq!(repo::find_git_dir(&path), Some(repo.root.clone()));
    assert_eq!(
        repo::relative_path(&path, &repo.root),
        Path::new("dir with spaces/my file.txt")
    );
    assert_eq!(s.state.branch(), Some("main"));
    assert!(!s.state.dirty());
    assert!(!s.state.untracked());
    assert_eq!(s.state.marks().as_slice(), [(1, Modified), (3, Added)]);
}

#[test]
fn dirty_indicator() {
    let Some(repo) = Repo::new() else { return };
    let path = repo.commit_file("file.txt", "a\n");
    repo.create_file("file.txt", "b\n");
    let mut s = Session::open(&path, "b\n");
    s.run();
    assert!(s.state.dirty());
}

#[test]
fn file_name_with_glob_characters_is_matched_literally() {
    let Some(repo) = Repo::new() else { return };
    let path = repo.commit_file("file[1].txt", "a\n");
    repo.create_file("file1.txt", "untracked\n");
    let mut s = Session::open(&path, "a\n");
    s.run();
    assert!(!s.state.dirty());
    assert!(!s.state.untracked());
}

#[test]
fn untracked_file() {
    let Some(repo) = Repo::new() else { return };
    repo.commit_file("tracked.txt", "a\n");
    let path = repo.create_file("untracked file.txt", "a\n");
    let mut s = Session::open(&path, "a\n");
    s.run();
    assert!(s.state.untracked());
    assert!(s.state.marks().is_empty());
    // The branch is known, the file is dirty in git's eyes (`??`).
    assert_eq!(s.state.branch(), Some("main"));
}

#[test]
fn detached_head() {
    let Some(repo) = Repo::new() else { return };
    let path = repo.commit_file("file.txt", "a\n");
    repo.git(&["checkout", "-q", "--detach"]);
    let mut s = Session::open(&path, "a\n");
    s.run();
    assert_eq!(s.state.branch(), Some("detached*"));
}

#[test]
fn typing_only_runs_the_diff() {
    let Some(repo) = Repo::new() else { return };
    let path = repo.commit_file("file.txt", "a\nb\n");
    let mut s = Session::open(&path, "a\nb\n");
    s.run();
    assert!(s.state.marks().is_empty());
    let (calls, diffs) = (s.git_calls(), s.info.diff_runs());
    assert!(calls > 0);

    s.type_text("a\nb\nc\n");
    s.run();
    assert_eq!(s.marked_lines(), [2]);

    s.run(); // nothing changed
    assert_eq!(s.marked_lines(), [2]);

    assert_eq!(s.git_calls(), calls, "no git subprocess for typing");
    assert_eq!(s.info.diff_runs(), diffs + 1, "one diff for one change");
}

#[test]
fn external_changes_are_detected() {
    let Some(repo) = Repo::new() else { return };
    let path = repo.commit_file("file.txt", "a\n");
    let mut s = Session::open(&path, "a\nb\n");
    s.run();
    assert!(!s.state.dirty());
    assert_eq!(s.marked_lines(), [1]);

    repo.create_file("file.txt", "a\nb\n"); // save
    s.run();
    assert!(s.state.dirty());

    repo.git(&["add", "file.txt"]);
    s.run();
    assert!(s.state.dirty());
    assert!(s.state.marks().is_empty());

    repo.git(&["commit", "-q", "-m", "second"]);
    s.run();
    assert!(!s.state.dirty());

    repo.git(&["checkout", "-q", "-b", "feature"]);
    s.run();
    assert_eq!(s.state.branch(), Some("feature"));

    repo.git(&["checkout", "-q", "HEAD~1"]);
    s.run();
    assert_eq!(s.state.branch(), Some("detached*"));
    assert_eq!(s.marked_lines(), [1]);
}

#[test]
fn gitignore_change_is_detected() {
    let Some(repo) = Repo::new() else { return };
    repo.commit_file(".gitignore", "");
    let path = repo.create_file("sub/file.txt", "a\n");
    let mut s = Session::open(&path, "a\n");
    s.run();
    assert!(s.state.untracked());

    repo.create_file("sub/.gitignore", "file.txt\n");
    let before = s.git_calls();
    s.run();
    assert!(s.git_calls() > before, "git was asked again");
    assert!(s.state.untracked());
}

#[test]
fn unwatched_changes_are_detected_after_the_full_refresh_interval() {
    let Some(repo) = Repo::new() else { return };
    let path = repo.commit_file("file.txt", "a\n");
    let mut s = Session::open(&path, "a\n");
    s.run();

    let before = s.git_calls();
    s.run();
    assert_eq!(s.git_calls(), before);

    s.now += FULL_REFRESH_INTERVAL;
    s.run();
    assert!(s.git_calls() > before);
}

#[test]
fn worktree_branch_change_is_detected() {
    let Some(repo) = Repo::new() else { return };
    repo.commit_file("file.txt", "a\n");
    let worktree = repo.root.join("worktree");
    repo.git(&[
        "worktree",
        "add",
        "-q",
        "-b",
        "wt",
        worktree.to_str().unwrap(),
    ]);
    let path = worktree.join("file.txt");
    let mut s = Session::open(&path, "a\n");
    s.run();
    assert_eq!(repo::find_git_dir(&path), Some(worktree.clone()));
    assert_eq!(s.state.branch(), Some("wt"));

    repo.git_in(&worktree, &["checkout", "-q", "-b", "wt2"]);
    s.run();
    assert_eq!(s.state.branch(), Some("wt2"));
}

// ---- not a repository, no git ----------------------------------------------------------------

/// A runner for a system without `git`.
struct NoGit;

impl GitRunner for NoGit {
    fn run(&self, _: &Path, _: &[&OsStr]) -> (i32, Vec<u8>) {
        (cmd::COMMAND_NOT_FOUND, Vec::new())
    }

    fn available(&self) -> bool {
        false
    }
}

#[test]
fn a_missing_git_executable_means_no_branch_no_marks_and_untracked() {
    let dir = TempDir::new();
    let root = fs::canonicalize(dir.path()).unwrap();
    fs::create_dir(root.join(".git")).unwrap();
    let path = root.join("f.txt");
    fs::write(&path, "a\n").unwrap();
    let mut s = Session::with_runner(&path, "b\n", |_| Box::new(NoGit));
    s.run();
    assert_eq!(s.state.branch(), None);
    assert!(!s.state.dirty());
    assert!(s.state.untracked(), "Python: shutil.which('git') is None");
    assert!(s.state.marks().is_empty());
}

#[test]
fn outside_a_repository_nothing_is_shown_and_nothing_is_posted_twice() {
    let dir = TempDir::new();
    let root = fs::canonicalize(dir.path()).unwrap();
    let path = root.join("f.txt");
    fs::write(&path, "a\n").unwrap();
    // (Skipped if the temporary directory itself is inside a repository.)
    if repo::find_git_dir(&path).is_some() {
        return;
    }
    let mut s = Session::open(&path, "a\n");
    assert_eq!(s.run(), 1, "the cleared state is sent once");
    assert_eq!(s.state.branch(), None);
    assert!(s.state.marks().is_empty());
    assert!(s.state.untracked());
    s.type_text("b\n");
    assert_eq!(s.run(), 0);
    assert_eq!(s.git_calls(), 0);
}

#[test]
fn a_file_in_a_new_repository_without_commits_is_untracked_with_a_head_branch() {
    let Some(repo) = Repo::new() else { return };
    let path = repo.create_file("new.txt", "a\n");
    let mut s = Session::open(&path, "a\n");
    s.run();
    assert!(s.state.untracked());
    assert!(s.state.marks().is_empty());
}

// ---- the task: what is posted and when --------------------------------------------------------

#[test]
fn the_task_posts_only_what_changed() {
    let Some(repo) = Repo::new() else { return };
    let path = repo.commit_file("file.txt", "a\nb\n");
    let mut s = Session::open(&path, "a\nb\n");
    assert_eq!(s.run(), 1, "the first run reports the state");
    assert_eq!(s.run(), 0, "an idle tick posts nothing");
    s.type_text("a\nb\nc\n");
    assert_eq!(s.run(), 1, "new marks");
    assert_eq!(s.run(), 0);
    // A text change with the same marks, no marks: nothing to tell.
    s.type_text("a\nb\n");
    assert_eq!(s.run(), 1, "the marks went away");
    s.type_text("a\nb\n"); // same text, new revision
    assert_eq!(s.run(), 0);
    // With marks, a newer revision is posted: the UI moves marks from the revision they are for.
    s.type_text("a\nX\n");
    assert_eq!(s.run(), 1);
    s.type_text("a\nXY\n");
    assert_eq!(s.run(), 1, "same marks, but for a newer revision");
}

#[test]
fn an_unchanged_index_version_is_not_diffed_again_on_a_refresh() {
    let Some(repo) = Repo::new() else { return };
    let path = repo.commit_file("file.txt", "a\n");
    let mut s = Session::open(&path, "a\nb\n");
    s.run();
    let diffs = s.info.diff_runs();
    s.now += FULL_REFRESH_INTERVAL;
    s.run();
    assert_eq!(s.info.diff_runs(), diffs);
    // A new index version is diffed.
    repo.commit_file("file.txt", "a\nb\n");
    s.run();
    assert_eq!(s.info.diff_runs(), diffs + 1);
    assert!(s.state.marks().is_empty());
}

#[test]
fn the_snapshot_carries_the_revision_of_the_diffed_text() {
    let Some(repo) = Repo::new() else { return };
    let path = repo.commit_file("file.txt", "a\n");
    let shared = Shared::new(Rope::from_str("a\n"));
    let mut info = GitInfo::new(path);
    shared.set_text(Rope::from_str("a\nb\n"), 5);
    let events = run_once(&mut info, &shared, Instant::now());
    let [AppEvent::GitInfo(snapshot)] = &events[..] else {
        panic!("one event expected, got {events:?}");
    };
    assert_eq!(snapshot.revision, 5);
    assert_eq!(snapshot.marks.as_slice(), [(1, Added)]);
    assert_eq!(
        snapshot.repo.as_ref().map(|r| r.branch.as_str()),
        Some("main")
    );
}

// ---- the fingerprint and its cache ------------------------------------------------------------

/// A minimal repository layout (no `git` needed) with a file in `sub/`.
struct Fake {
    _dir: TempDir,
    root: PathBuf,
    file: PathBuf,
}

impl Fake {
    fn new() -> Fake {
        let dir = TempDir::new();
        let root = fs::canonicalize(dir.path()).unwrap();
        fs::create_dir_all(root.join(".git/refs/heads")).unwrap();
        fs::create_dir_all(root.join("sub")).unwrap();
        fs::write(root.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        fs::write(root.join(".git/refs/heads/main"), "1111\n").unwrap();
        fs::write(root.join(".git/index"), [7u8; 40]).unwrap();
        let file = root.join("sub/f.txt");
        fs::write(&file, "x").unwrap();
        Fake {
            _dir: dir,
            root,
            file,
        }
    }

    fn fingerprint(&self) -> fingerprint::Fingerprint {
        fingerprint(&self.file, &self.root)
    }
}

#[test]
fn the_fingerprint_is_stable_without_changes() {
    let fake = Fake::new();
    assert_eq!(fake.fingerprint(), fake.fingerprint());
}

#[test]
fn the_fingerprint_reacts_to_everything_that_can_change_what_git_says() {
    let fake = Fake::new();
    let root = &fake.root;
    let mut seen = vec![fake.fingerprint()];
    let mut expect_change = |what: &str, fake: &Fake| {
        let now = fake.fingerprint();
        assert!(!seen.contains(&now), "{what} must change the fingerprint");
        seen.push(now);
    };
    fs::write(&fake.file, "longer text").unwrap();
    expect_change("the file", &fake);
    fs::write(root.join(".git/refs/heads/main"), "2222\n").unwrap();
    expect_change("the commit the branch points to", &fake);
    fs::write(root.join(".git/HEAD"), "ref: refs/heads/other\n").unwrap();
    expect_change("HEAD", &fake);
    fs::write(root.join(".git/index"), [8u8; 40]).unwrap();
    expect_change("the index checksum", &fake);
    fs::write(root.join(".git/packed-refs"), "x").unwrap();
    expect_change("packed-refs", &fake);
    fs::write(root.join(".git/config"), "x").unwrap();
    expect_change("config", &fake);
    fs::create_dir_all(root.join(".git/info")).unwrap();
    fs::write(root.join(".git/info/exclude"), "x").unwrap();
    expect_change("info/exclude", &fake);
    fs::write(root.join(".mailmap"), "x").unwrap();
    expect_change(".mailmap", &fake);
    fs::write(root.join(".gitignore"), "x").unwrap();
    expect_change("a .gitignore at the top", &fake);
    fs::write(root.join("sub/.gitignore"), "x").unwrap();
    expect_change("a .gitignore next to the file", &fake);
    fs::create_dir_all(root.join(".git/logs")).unwrap();
    fs::write(root.join(".git/logs/HEAD"), "x").unwrap();
    expect_change("logs/HEAD", &fake);
}

#[test]
fn only_the_last_twenty_bytes_of_the_index_count_but_a_rewrite_shows_in_its_stat() {
    let fake = Fake::new();
    let before = fake.fingerprint();
    // The same checksum bytes in a file of the same size, rewritten: the stat still moves.
    std::thread::sleep(Duration::from_millis(20));
    fs::write(fake.root.join(".git/index"), [7u8; 40]).unwrap();
    assert_ne!(fake.fingerprint(), before);
}

#[test]
fn a_dot_git_file_points_to_the_metadata_of_a_worktree() {
    let dir = TempDir::new();
    let root = fs::canonicalize(dir.path()).unwrap();
    // The main repository, and a worktree whose `.git` file names its own metadata directory.
    let main = root.join("main/.git");
    let meta = main.join("worktrees/wt");
    fs::create_dir_all(main.join("refs/heads")).unwrap();
    fs::create_dir_all(&meta).unwrap();
    fs::write(meta.join("HEAD"), "ref: refs/heads/wt\n").unwrap();
    fs::write(meta.join("commondir"), "../..\n").unwrap();
    fs::write(main.join("refs/heads/wt"), "abc\n").unwrap();
    let work = root.join("work");
    fs::create_dir(&work).unwrap();
    fs::write(work.join(".git"), format!("gitdir: {}\n", meta.display())).unwrap();
    fs::write(work.join("f.txt"), "x").unwrap();

    let (metadata, common) = fingerprint::metadata_dirs(&work);
    assert_eq!(metadata, meta);
    assert_eq!(common, meta.join("../.."));

    // A commit on the branch (a ref in the *common* directory) changes the fingerprint.
    let before = fingerprint(&work.join("f.txt"), &work);
    fs::write(main.join("refs/heads/wt"), "def\n").unwrap();
    assert_ne!(fingerprint(&work.join("f.txt"), &work), before);
    // So does a change of the branch (HEAD in the worktree's own directory).
    let before = fingerprint(&work.join("f.txt"), &work);
    fs::write(meta.join("HEAD"), "ref: refs/heads/wt2\n").unwrap();
    assert_ne!(fingerprint(&work.join("f.txt"), &work), before);
}

#[test]
fn a_missing_repository_state_is_part_of_the_fingerprint_not_an_error() {
    let dir = TempDir::new();
    let root = fs::canonicalize(dir.path()).unwrap();
    fs::write(root.join("f.txt"), "x").unwrap();
    // No `.git` at all, a file that does not exist: still a fingerprint.
    let a = fingerprint(&root.join("f.txt"), &root);
    let b = fingerprint(&root.join("g.txt"), &root);
    assert_ne!(a, b);
}

#[test]
fn the_cache_asks_for_a_refresh_on_a_new_fingerprint_and_every_ten_seconds() {
    let fake = Fake::new();
    let key = fake.fingerprint();
    let t0 = Instant::now();
    let mut cache = GitStateCache::new();
    assert!(
        cache.is_refresh_needed(&key, t0),
        "nothing was refreshed yet"
    );
    cache.mark_refreshed(key.clone(), t0);
    assert!(!cache.is_refresh_needed(&key, t0));
    assert!(!cache.is_refresh_needed(&key, t0 + Duration::from_millis(9_999)));
    assert!(cache.is_refresh_needed(&key, t0 + FULL_REFRESH_INTERVAL));
    // A different fingerprint, at any time.
    fs::write(&fake.file, "changed").unwrap();
    assert!(cache.is_refresh_needed(&fake.fingerprint(), t0));
    cache.reset();
    assert!(cache.is_refresh_needed(&key, t0));
}

// ---- marks moving with edits ------------------------------------------------------------------

mod moving {
    use super::*;
    use igel::TextBuffer;

    /// The marks `marks` of the text `text` after `edit` applied to a buffer.
    fn after(
        text: &str,
        marks: &[(usize, Mark)],
        edit: impl FnOnce(&mut TextBuffer),
    ) -> Vec<(usize, Mark)> {
        let mut buffer = TextBuffer::new(text);
        let revision = buffer.revision();
        edit(&mut buffer);
        let edits = buffer.edits_since(revision).unwrap();
        GitMarks::new(marks.to_vec())
            .moved(&edits)
            .as_slice()
            .to_vec()
    }

    #[test]
    fn typing_inside_a_line_keeps_the_marks() {
        let marks = [(1, Modified)];
        assert_eq!(
            after("a\nb\nc\n", &marks, |b| {
                b.set_cursor(3);
                b.insert("xyz");
            }),
            marks
        );
    }

    #[test]
    fn a_line_inserted_above_moves_the_marks_down() {
        let marks = [(0, Deleted), (2, Added)];
        let moved = after("a\nb\nc\n", &marks, |b| {
            b.set_cursor(0);
            b.insert("new\n");
        });
        assert_eq!(moved, [(1, Deleted), (3, Added)]);
    }

    #[test]
    fn pressing_enter_in_the_middle_of_a_marked_line_keeps_the_mark_on_its_first_part() {
        let moved = after("abcd\nb\n", &[(0, Added), (1, Modified)], |b| {
            b.set_cursor(2);
            b.insert("\n");
        });
        assert_eq!(moved, [(0, Added), (2, Modified)]);
    }

    #[test]
    fn pressing_enter_at_the_start_of_a_marked_line_moves_the_mark_with_its_text() {
        let moved = after("a\nb\n", &[(1, Modified)], |b| {
            b.set_cursor(2);
            b.insert("\n");
        });
        assert_eq!(moved, [(2, Modified)]);
    }

    #[test]
    fn deleting_lines_drops_their_marks_and_moves_the_ones_below_up() {
        let marks = [(0, Added), (1, Modified), (2, Added), (4, Deleted)];
        // Remove lines 1 and 2 ("b\nc\n").
        let moved = after("a\nb\nc\nd\ne\nf\n", &marks, |b| {
            b.replace_range(2..6, "");
        });
        assert_eq!(moved, [(0, Added), (2, Deleted)]);
    }

    #[test]
    fn joining_two_lines_keeps_the_first_mark_only() {
        let moved = after(
            "ab\ncd\nef\n",
            &[(0, Added), (1, Modified), (2, Added)],
            |b| {
                b.replace_range(2..3, ""); // the line break after "ab"
            },
        );
        assert_eq!(moved, [(0, Added), (1, Added)]);
    }

    #[test]
    fn replacing_everything_drops_every_mark() {
        let moved = after("a\nb\nc\n", &[(0, Added), (2, Added)], |b| {
            let len = b.len_chars();
            b.replace_range(0..len, "x\ny\n");
        });
        assert_eq!(moved, []);
    }

    #[test]
    fn several_edits_compose() {
        let moved = after("a\nb\nc\nd\n", &[(3, Modified)], |b| {
            b.set_cursor(0);
            b.insert("1\n");
            b.insert("2\n");
            b.set_cursor(b.len_chars());
        });
        assert_eq!(moved, [(5, Modified)]);
    }

    #[test]
    fn a_truncated_log_drops_the_marks() {
        let mut state = GitState::default();
        let snapshot = GitSnapshot {
            revision: 0,
            marks: GitMarks::new(vec![(1, Added)]),
            repo: None,
        };
        assert!(state.apply(snapshot.clone(), 3, Some(&[])));
        assert_eq!(state.marks().as_slice(), [(1, Added)]);
        assert!(state.catch_up(4, None), "no edit log: the marks go");
        assert!(state.marks().is_empty());
        // `apply` with a truncated log: marks dropped, the facts kept.
        let snapshot = GitSnapshot {
            repo: Some(RepoInfo {
                branch: "main".into(),
                dirty: true,
                untracked: false,
            }),
            ..snapshot
        };
        assert!(state.apply(snapshot, 9, None));
        assert!(state.marks().is_empty());
        assert_eq!(state.branch(), Some("main"));
    }
}

// ---- the state --------------------------------------------------------------------------------

#[test]
fn the_default_state_shows_nothing_and_strips_every_line() {
    let state = GitState::default();
    assert_eq!(state.branch(), None);
    assert!(!state.dirty());
    assert!(state.untracked(), "Python: git_untracked defaults to True");
    let rules = state.save_rules();
    assert!(!rules.already_in_git(0));
    assert!(!rules.already_in_git(100));
}

#[test]
fn an_empty_branch_is_not_shown() {
    let mut state = GitState::default();
    let repo = RepoInfo {
        branch: String::new(),
        dirty: true,
        untracked: false,
    };
    state.apply(
        GitSnapshot {
            revision: 0,
            marks: GitMarks::default(),
            repo: Some(repo),
        },
        0,
        Some(&[]),
    );
    assert_eq!(state.branch(), None, "`if Globals.git_branch:`");
}

#[test]
fn apply_reports_a_change_only_when_something_shown_differs() {
    let mut state = GitState::default();
    let snapshot = |revision, marks: &[(usize, Mark)]| GitSnapshot {
        revision,
        marks: GitMarks::new(marks.to_vec()),
        repo: Some(RepoInfo {
            branch: "main".into(),
            dirty: false,
            untracked: false,
        }),
    };
    assert!(state.apply(snapshot(0, &[(1, Added)]), 0, Some(&[])));
    assert!(!state.apply(snapshot(1, &[(1, Added)]), 1, Some(&[])));
    assert!(state.apply(snapshot(2, &[(2, Added)]), 2, Some(&[])));
}

// ---- the save rules ---------------------------------------------------------------------------

#[test]
fn a_tracked_file_keeps_unmarked_lines_and_strips_marked_ones() {
    let mut state = GitState::default();
    state.apply(
        GitSnapshot {
            revision: 0,
            marks: GitMarks::new(vec![(1, Modified), (3, Deleted)]),
            repo: Some(RepoInfo {
                branch: "main".into(),
                dirty: true,
                untracked: false,
            }),
        },
        0,
        Some(&[]),
    );
    let rules = state.save_rules();
    let kept: Vec<bool> = (0..5).map(|line| rules.already_in_git(line)).collect();
    assert_eq!(kept, [true, false, true, false, true]);
}

#[test]
fn an_untracked_file_strips_every_line_even_without_marks() {
    let mut state = GitState::default();
    state.apply(
        GitSnapshot {
            revision: 0,
            marks: GitMarks::default(),
            repo: Some(RepoInfo {
                branch: "main".into(),
                dirty: false,
                untracked: true,
            }),
        },
        0,
        Some(&[]),
    );
    assert!(!state.save_rules().already_in_git(0));
}

#[test]
fn marks_lookup_is_by_line() {
    let marks = GitMarks::new(vec![(0, Deleted), (4, Added), (9, Modified)]);
    assert_eq!(marks.get(4), Some(Added));
    assert_eq!(marks.get(5), None);
    assert_eq!(marks.len(), 3);
    assert!(!marks.is_empty());
}

// ---- `test_handle_save`: the git-aware rewrite -------------------------------------------------

mod save {
    use super::*;
    use crate::editor::save::prepare_for_save;
    use igel::TextBuffer;

    const TEXT: &str = "abc\n\n     \n     def\n     \nasdf";
    /// Column 7 of `     def`, row 3: `3+2+5+1+5+2` in the Python test.
    const CURSOR: usize = 3 + 2 + 5 + 1 + 5 + 2;

    fn rules(untracked: bool, marks: &[usize]) -> GitSaveRules {
        let mut state = GitState::default();
        state.apply(
            GitSnapshot {
                revision: 0,
                marks: GitMarks::new(marks.iter().map(|&l| (l, Modified)).collect()),
                repo: Some(RepoInfo {
                    branch: "main".into(),
                    dirty: true,
                    untracked,
                }),
            },
            0,
            Some(&[]),
        );
        state.save_rules()
    }

    /// The text and the cursor position (row, col) after the rewrite.
    fn saved(text: &str, cursor: usize, rules: &GitSaveRules) -> (String, (usize, usize)) {
        let mut buffer = TextBuffer::new(text);
        buffer.set_cursor(cursor);
        prepare_for_save(&mut buffer, rules);
        (buffer.text(), buffer.cursor_line_col())
    }

    #[test]
    fn a_tracked_file_without_marks_is_left_as_it_is() {
        let (text, cursor) = saved(TEXT, CURSOR, &rules(false, &[]));
        assert_eq!(text, TEXT, "no stripping, no final newline");
        assert_eq!(cursor, (3, 7));
        assert_eq!(saved("", 0, &rules(false, &[])).0, "");
    }

    #[test]
    fn an_untracked_file_strips_every_line() {
        let (text, cursor) = saved(TEXT, CURSOR, &rules(true, &[]));
        assert_eq!(text, "abc\n\n\n     def\n\nasdf\n");
        // The rows above lost characters: the cursor keeps its row and column
        // (`3+3+5+2` in the Python test).
        assert_eq!(cursor, (3, 7));
        assert_eq!(saved("", 0, &rules(true, &[])).0, "");
    }

    #[test]
    fn a_tracked_file_strips_the_lines_with_a_mark_only() {
        let (text, _) = saved(TEXT, CURSOR, &rules(false, &[2, 5]));
        assert_eq!(text, "abc\n\n\n     def\n     \nasdf\n");
    }

    #[test]
    fn the_final_newline_is_skipped_if_the_last_line_is_unchanged_in_git() {
        let text = "abc  \n\tdef\t \t";
        assert_eq!(saved(text, 0, &rules(true, &[])).0, "abc\n\tdef\n");
        assert_eq!(saved(text, 0, &rules(false, &[])).0, text);
        assert_eq!(saved(text, 0, &rules(false, &[1])).0, "abc  \n\tdef\n");
        assert_eq!(saved(text, 0, &rules(false, &[0])).0, "abc\n\tdef\t \t");
    }
}

// ---- on the real worker thread ----------------------------------------------------------------

#[test]
fn the_worker_thread_reports_the_state_and_then_only_changes() {
    use std::sync::mpsc;
    let Some(repo) = Repo::new() else { return };
    let path = repo.commit_file("file.txt", "a\nb\n");
    let shared = Shared::new(Rope::from_str("a\nb\n"));
    let (tx, rx) = mpsc::channel();
    let worker = crate::background::spawn(
        Arc::clone(&shared),
        vec![Box::new(GitInfo::new(path))],
        Duration::from_millis(20),
        move |event| tx.send(event).is_ok(),
    );
    let wait = |rx: &mpsc::Receiver<AppEvent>| rx.recv_timeout(Duration::from_secs(20)).unwrap();
    let AppEvent::GitInfo(first) = wait(&rx) else {
        panic!("a git event")
    };
    assert_eq!(first.repo.as_ref().unwrap().branch, "main");
    assert!(first.marks.is_empty());
    // Idle ticks post nothing.
    assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
    // The editor publishes new text: the next tick posts the marks.
    shared.set_text(Rope::from_str("a\nX\nb\n"), 3);
    let AppEvent::GitInfo(second) = wait(&rx) else {
        panic!("a git event")
    };
    assert_eq!(
        (second.revision, second.marks.as_slice()),
        (3, &[(1, Added)][..])
    );
    worker.shutdown_and_join();
}
