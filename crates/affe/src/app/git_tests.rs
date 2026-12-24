//! Git through the whole application: the branch and the dirty `*` in the top bar, the redraw only
//! when something shown changes, and the git-aware save, with the real background task on a real
//! repository (one tick at a time, no thread).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use igel::style::Color;
use igel::terminal::Backend;
use igel::widgets::MemoryClipboard;
use igel::{App, Event, KeyCode};

use super::{AffeApp, AppEvent, AppOptions};
use crate::background::testing::run_once;
use crate::clipboard::SharedClipboard;
use crate::file::testutil::TempDir;
use crate::git::{GitInfo, GitMarks, GitSnapshot, Mark, RepoInfo, cmd};
use crate::testutil::Harness;

fn options(path: &Path, text: &str) -> AppOptions {
    AppOptions {
        path: path.to_path_buf(),
        text: text.to_owned(),
        read_only: false,
        emoji: "🐵",
        clipboard: SharedClipboard::new(MemoryClipboard::new()),
    }
}

fn snapshot(revision: u64, marks: &[(usize, Mark)], branch: &str, dirty: bool) -> GitSnapshot {
    GitSnapshot {
        revision,
        marks: GitMarks::new(marks.to_vec()),
        repo: Some(RepoInfo {
            branch: branch.to_owned(),
            dirty,
            untracked: false,
        }),
    }
}

// ---- the top bar, without git -----------------------------------------------------------------

#[test]
fn the_top_bar_shows_the_branch_and_the_dirty_star_in_their_colours() {
    let dir = TempDir::new();
    let path = dir.join("notes.txt");
    fs::write(&path, "hello\n").unwrap();
    let mut h = Harness::new(AffeApp::new(options(&path, "hello\n")), 90, 8);
    let shown = path.display().to_string();
    assert_eq!(
        h.app.bar_texts(true).0,
        format!(" {shown}"),
        "no repo, no branch"
    );

    h.send(Event::User(AppEvent::GitInfo(snapshot(
        0,
        &[],
        "main",
        false,
    ))));
    assert_eq!(h.app.bar_texts(true).0, format!(" {shown} (main)"));
    h.send(Event::User(AppEvent::GitInfo(snapshot(
        0,
        &[],
        "main",
        true,
    ))));
    assert_eq!(h.app.bar_texts(true).0, format!(" {shown} (main)*"));

    // Colours: the branch #0ff, the star #f00, on the status bar background.
    let x_branch = (shown.chars().count() + 2) as u16; // " " path " "
    assert_eq!(
        h.tb.style_at(x_branch, 1).fg,
        Some(Color::Rgb(0, 0xff, 0xff))
    );
    let x_star = x_branch + "(main)".len() as u16;
    assert_eq!(h.tb.style_at(x_star, 1).fg, Some(Color::Rgb(0xff, 0, 0)));
    assert_eq!(h.tb.style_at(x_star, 1).bg, h.tb.style_at(x_branch, 1).bg);

    // `detached*` and an unsaved marker: `*` right after the path, the dirty one after the branch.
    h.send(Event::User(AppEvent::GitInfo(snapshot(
        0,
        &[],
        "detached*",
        true,
    ))));
    h.type_text("x");
    assert_eq!(h.app.bar_texts(true).0, format!(" {shown}* (detached*)*"));

    // Leaving the repository clears it.
    h.send(Event::User(AppEvent::GitInfo(GitSnapshot {
        revision: 0,
        marks: GitMarks::default(),
        repo: None,
    })));
    assert_eq!(h.app.bar_texts(true).0, format!(" {shown}*"));
}

#[test]
fn a_snapshot_redraws_only_when_something_shown_changes() {
    let dir = TempDir::new();
    let path = dir.join("notes.txt");
    fs::write(&path, "a\nb\n").unwrap();
    let mut h = Harness::new(AffeApp::new(options(&path, "a\nb\n")), 60, 8);
    let send = |h: &mut Harness<AffeApp>, s: GitSnapshot| {
        let redraw = h.app.handle_event(Event::User(AppEvent::GitInfo(s)));
        h.draw();
        redraw
    };
    assert!(send(
        &mut h,
        snapshot(0, &[(1, Mark::Added)], "main", false)
    ));
    assert!(!send(
        &mut h,
        snapshot(0, &[(1, Mark::Added)], "main", false)
    ));
    assert!(send(
        &mut h,
        snapshot(0, &[(1, Mark::Modified)], "main", false)
    ));
    assert!(send(
        &mut h,
        snapshot(0, &[(1, Mark::Modified)], "dev", false)
    ));
    assert!(send(&mut h, snapshot(0, &[], "dev", false)));
}

// ---- a real repository ------------------------------------------------------------------------

struct Fx {
    h: Harness<AffeApp>,
    path: PathBuf,
    task: GitInfo,
    now: Instant,
    _dir: TempDir,
}

fn git(dir: &Path, args: &[&str]) {
    let status = Command::new("git")
        .args(["-c", "user.name=Monkey", "-c", "user.email=monkey@affe.sh"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(dir)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

impl Fx {
    /// A repository with `notes.txt` committed as `committed`, open in the app showing it. `None`
    /// (skipped) without git.
    fn tracked(committed: &str) -> Option<Fx> {
        if !cmd::which("git") {
            eprintln!("skipped: git is required");
            return None;
        }
        let dir = TempDir::new();
        let root = fs::canonicalize(dir.path()).unwrap();
        git(&root, &["init", "-q"]);
        git(&root, &["symbolic-ref", "HEAD", "refs/heads/main"]);
        let path = root.join("notes.txt");
        fs::write(&path, committed).unwrap();
        git(&root, &["add", "notes.txt"]);
        git(&root, &["commit", "-q", "-m", "add"]);
        Some(Fx::open(dir, path, committed))
    }

    fn open(dir: TempDir, path: PathBuf, text: &str) -> Fx {
        Fx {
            h: Harness::new(AffeApp::new(options(&path, text)), 70, 10),
            task: GitInfo::new(path.clone()),
            path,
            now: Instant::now(),
            _dir: dir,
        }
    }

    /// One tick of the git task; what it posts goes to the app. Returns the number of events.
    fn tick(&mut self) -> usize {
        self.now += Duration::from_secs(1);
        let events = run_once(&mut self.task, &self.h.app.background_state(), self.now);
        let n = events.len();
        for event in events {
            self.h.send(Event::User(event));
        }
        n
    }

    fn disk(&self) -> String {
        fs::read_to_string(&self.path).unwrap()
    }
}

#[test]
fn editing_a_tracked_file_shows_marks_branch_and_minimap_after_a_tick() {
    let Some(mut f) = Fx::tracked("one\ntwo\nthree\nfour\n") else {
        return;
    };
    f.tick();
    assert!(
        f.h.app.bar_texts(true).0.ends_with("(main)"),
        "{}",
        f.h.app.bar_texts(true).0
    );
    assert!(f.h.app.editor().git().marks().is_empty());

    // Modify line 2, add a line at the end: the text is published by the frame, the tick diffs.
    f.h.press(KeyCode::Down);
    f.h.press(KeyCode::End);
    f.h.type_text("!");
    f.h.press_n(KeyCode::Down, 3); // the empty last line
    f.h.type_text("five");
    assert!(
        f.h.app.editor().git().marks().is_empty(),
        "no mark before the tick"
    );
    assert_eq!(f.tick(), 1);
    let marks = f.h.app.editor().git().marks().as_slice().to_vec();
    assert_eq!(marks, [(1, Mark::Modified), (4, Mark::Added)]);
    let lines = f.h.lines();
    // Row 0: the menu bar, row 1: the top bar; the text starts in row 2.
    assert!(lines[3].contains("█ two!"), "{}", lines[3]);
    assert!(lines[6].contains("█ five"), "{}", lines[6]);
    assert!(lines[2].contains("  one"));
    // The minimap lights the rows of the marked lines: the text window starts in screen row 2.
    let (width, _) = f.h.tb.size().unwrap();
    let lit = |y: u16| f.h.tb.style_at(width - 1, y).bg == Some(Color::Rgb(0x22, 0xaa, 0xee));
    assert!(lit(2 + 1) && lit(2 + 4));
    assert!(!lit(2) && !lit(2 + 2) && !lit(2 + 3));
    // The file is dirty (in `git status`) only once saved.
    f.h.ctrl('s');
    f.now += Duration::from_secs(1);
    f.tick();
    assert!(
        f.h.app.bar_texts(true).0.ends_with("(main)*"),
        "{}",
        f.h.app.bar_texts(true).0
    );
    // After the save the marks still describe the same difference to the index.
    let marks = f.h.app.editor().git().marks().as_slice().to_vec();
    assert_eq!(marks, [(1, Mark::Modified), (4, Mark::Added)]);
}

#[test]
fn marks_stay_on_their_lines_while_the_next_diff_is_pending() {
    let Some(mut f) = Fx::tracked("a\nb\nc\n") else {
        return;
    };
    f.tick();
    f.h.press(KeyCode::Down);
    f.h.press(KeyCode::End);
    f.h.type_text("X");
    f.tick();
    assert_eq!(
        f.h.app.editor().git().marks().as_slice(),
        [(1, Mark::Modified)]
    );
    // A line is added above; the diff for it is a tick away. The mark moves with its line.
    f.h.press(KeyCode::Up);
    f.h.press(KeyCode::Home);
    f.h.press(KeyCode::Enter);
    assert_eq!(
        f.h.app.editor().git().marks().as_slice(),
        [(2, Mark::Modified)]
    );
    let lines = f.h.lines();
    assert!(lines[4].contains("█ bX"), "{}", lines[4]);
    f.tick();
    assert_eq!(
        f.h.app.editor().git().marks().as_slice(),
        [(0, Mark::Added), (2, Mark::Modified)]
    );
}

#[test]
fn save_leaves_the_lines_unchanged_in_git_alone_and_strips_the_changed_ones() {
    // Port of the tracked case of `test_handle_save`: line 1 is in git with trailing blanks.
    let committed = "keep  \nold  \ntail  ";
    let Some(mut f) = Fx::tracked(committed) else {
        return;
    };
    f.tick();
    f.h.press(KeyCode::Down);
    f.h.press(KeyCode::End);
    f.h.type_text("x  ");
    f.tick();
    assert_eq!(
        f.h.app.editor().git().marks().as_slice(),
        [(1, Mark::Modified)]
    );
    f.h.ctrl('s');
    // Line 0 and the last line are as in git (no stripping, and no final newline added since
    // the last line is unchanged); line 1 changed and is stripped.
    assert_eq!(f.disk(), "keep  \nold  x\ntail  ");
    assert_eq!(f.h.app.editor().buffer().text(), "keep  \nold  x\ntail  ");
}

#[test]
fn save_ensures_the_final_newline_when_the_last_line_changed() {
    let Some(mut f) = Fx::tracked("a  \nb  ") else {
        return;
    };
    f.tick();
    f.h.press(KeyCode::Down);
    f.h.press(KeyCode::End);
    f.h.type_text("c  ");
    f.tick();
    f.h.ctrl('s');
    assert_eq!(f.disk(), "a  \nb  c\n");
}

#[test]
fn save_strips_every_line_of_an_untracked_file() {
    if !cmd::which("git") {
        return;
    }
    let dir = TempDir::new();
    let root = fs::canonicalize(dir.path()).unwrap();
    git(&root, &["init", "-q"]);
    let path = root.join("new.txt");
    let text = "abc\n\n     \n     def\n     \nasdf";
    fs::write(&path, text).unwrap();
    let mut f = Fx::open(dir, path, text);
    f.tick();
    assert!(f.h.app.editor().git().untracked());
    f.h.ctrl('s');
    assert_eq!(f.disk(), "abc\n\n\n     def\n\nasdf\n");
}

#[test]
fn a_file_outside_a_repository_shows_no_marks_and_strips_on_save() {
    let dir = TempDir::new();
    let root = fs::canonicalize(dir.path()).unwrap();
    let path = root.join("plain.txt");
    fs::write(&path, "x  \n").unwrap();
    if crate::git::repo::find_git_dir(&path).is_some() {
        return; // the temporary directory is inside a repository
    }
    let mut f = Fx::open(dir, path, "x  \n");
    f.tick();
    f.h.type_text("y");
    f.tick();
    assert!(f.h.app.editor().git().marks().is_empty());
    assert!(!f.h.app.bar_texts(true).0.contains('('));
    f.h.ctrl('s');
    assert_eq!(f.disk(), "yx\n");
}
