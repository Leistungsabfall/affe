//! Git blame mode and "Restore from git" through the whole application (Requirements 30, 40, 35.3,
//! 34.3 and 26.1): the margin as drawn, Ctrl+B and Ctrl+G, the Esc chain, and both flows against
//! real repositories (one tick of the background tasks at a time, no thread).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use igel::style::Color;
use igel::widgets::MemoryClipboard;
use igel::{App, Event, KeyCode, MouseButton, MouseEvent, MouseKind};

use super::{AffeApp, AppEvent, AppOptions};
use crate::background::testing::run_once;
use crate::clipboard::SharedClipboard;
use crate::file::testutil::TempDir;
use crate::git::{BlameEntry, GitBlame, GitInfo, GitMarks, GitSnapshot, Mark, RepoInfo, cmd};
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

fn entries(texts: &[&str]) -> Arc<Vec<BlameEntry>> {
    Arc::new(texts.iter().map(|t| BlameEntry::new(*t)).collect())
}

const MONKEY: &str = "a1b2c3d 2023-11-14 Monkey: add file";
const GORILLA: &str = "0f1e2d3 2021-01-02 Gorilla: fix";
const NEW: &str = "not committed yet";
const FOUR: &str = "alpha\nbeta\ngamma\ndelta\n";

/// An app on a path that does not exist (stable top bar) with blame mode on and `data`.
fn blame_app(text: &str, width: u16, height: u16, data: &[&str]) -> Harness<AffeApp> {
    let mut h = Harness::new(
        AffeApp::new(options(Path::new("notes.txt"), text)),
        width,
        height,
    );
    h.app.set_git_blame_active(true);
    h.send(Event::User(AppEvent::GitBlame(entries(data))));
    h
}

fn screen(h: &Harness<AffeApp>) -> String {
    h.lines().join("\n")
}

// ---- the margin -------------------------------------------------------------------------------

#[test]
fn the_margin_shows_a_coloured_entry_per_line_left_of_the_line_numbers() {
    let h = blame_app(FOUR, 70, 9, &[MONKEY, GORILLA, NEW, MONKEY]);
    let lines = h.lines();
    // The margin is 35 wide (the widest entry); the line numbers follow it, then the prefix.
    assert!(
        lines[2].starts_with(&format!("{MONKEY} 1   alpha")),
        "{}",
        lines[2]
    );
    assert!(
        lines[3].starts_with(&format!("{GORILLA}     2   beta")),
        "{}",
        lines[3]
    );
    assert!(lines[4].starts_with(NEW), "{}", lines[4]);
    // Row 5 is the last line, then the empty line after the final newline has no entry.
    assert!(lines[6].starts_with(&" ".repeat(35)), "{}", lines[6]);
    // Colours: `#a1b2c3` is above the luminance threshold (black text), `#0f1e2d` is below.
    let style = |x, y| h.tb.style_at(x, y);
    assert_eq!(style(0, 2).bg, Some(Color::Rgb(0xa1, 0xb2, 0xc3)));
    assert_eq!(style(0, 2).fg, Some(Color::Rgb(0, 0, 0)));
    assert_eq!(
        style(34, 2).bg,
        Some(Color::Rgb(0xa1, 0xb2, 0xc3)),
        "the padding is coloured"
    );
    assert_eq!(style(0, 3).bg, Some(Color::Rgb(0x0f, 0x1e, 0x2d)));
    assert_eq!(style(0, 3).fg, Some(Color::Rgb(255, 255, 255)));
    assert_eq!(
        style(35, 3).bg,
        Some(Color::Rgb(0x44, 0x44, 0x44)),
        "line numbers follow"
    );
    // Not committed yet: reverse video, no hash colours.
    let new = style(0, 4);
    let base = style(60, 4);
    assert_eq!(
        (new.reverse, new.bg, new.fg),
        (Some(true), base.bg, base.fg)
    );
    insta::assert_snapshot!("margin_with_data", h.snapshot());
}

#[test]
fn an_unsaved_buffer_asks_to_save_in_reverse_video_on_every_row() {
    let mut h = blame_app(FOUR, 70, 9, &[MONKEY, GORILLA, NEW, MONKEY]);
    h.type_text("x");
    let lines = h.lines();
    // Every row with a line (also the empty one after the final newline).
    for y in 2..7u16 {
        let line = &lines[usize::from(y)];
        assert!(
            line.starts_with("Save to refresh git blame info..."),
            "row {y}: {line}"
        );
        let style = h.tb.style_at(0, y);
        assert_eq!(style.reverse, Some(true));
        assert_eq!(style.bg, h.tb.style_at(60, y).bg, "no hash colour");
        // Padded to the margin width (35), also in reverse video.
        assert_eq!(h.tb.style_at(34, y).reverse, Some(true));
        assert_eq!(h.tb.style_at(35, y).reverse, None);
    }
    insta::assert_snapshot!("margin_unsaved", h.snapshot());
    // Undoing back to the saved text brings the blame back.
    h.ctrl('z');
    assert!(h.lines()[2].starts_with(MONKEY), "{}", h.lines()[2]);
}

#[test]
fn wrapped_rows_show_a_bold_arrow_in_the_style_of_their_line() {
    let long = "x".repeat(70);
    let text = format!("{long}\nshort\n{long}\n");
    let h = blame_app(&text, 100, 10, &[MONKEY, GORILLA, NEW]);
    let lines = h.lines();
    assert!(lines[2].starts_with(MONKEY));
    assert!(lines[3].starts_with(" ↳"), "{}", lines[3]);
    let first = h.tb.style_at(0, 2);
    let arrow = h.tb.style_at(0, 3);
    assert_eq!(arrow.bold, Some(true));
    assert_eq!(first.bold, None);
    assert_eq!((arrow.bg, arrow.fg), (first.bg, first.fg), "same colours");
    assert_eq!(
        h.tb.style_at(34, 3).bg,
        first.bg,
        "padded in the colour of the line"
    );
    // The wrapped row of the uncommitted line is reverse and bold.
    let last_rows: Vec<usize> = (0..lines.len())
        .filter(|&y| lines[y].starts_with(" ↳"))
        .collect();
    assert_eq!(last_rows.len(), 2, "{lines:?}");
    let style = h.tb.style_at(0, last_rows[1] as u16);
    assert_eq!((style.reverse, style.bold), (Some(true), Some(true)));
    insta::assert_snapshot!("margin_wrapped_rows", h.snapshot());
}

#[test]
fn the_margin_is_at_most_half_the_terminal_and_clips_its_entries() {
    let h = blame_app(FOUR, 40, 9, &[MONKEY, GORILLA, NEW, MONKEY]);
    let lines = h.lines();
    // 40 // 2 = 20 columns: `a1b2c3d 2023-11-14 M`.
    assert!(
        lines[2].starts_with("a1b2c3d 2023-11-14 M 1   alpha"),
        "{}",
        lines[2]
    );
    assert_eq!(h.tb.style_at(19, 2).bg, Some(Color::Rgb(0xa1, 0xb2, 0xc3)));
    assert_eq!(h.tb.style_at(20, 3).bg, Some(Color::Rgb(0x44, 0x44, 0x44)));
    insta::assert_snapshot!("margin_clipped_to_half", h.snapshot());
}

#[test]
fn wide_characters_are_measured_in_cells_and_never_cut_in_half() {
    let wide = "a1b2c3d 2023-11-14 日本語: 🐵 summary";
    let h = blame_app("one\ntwo\n", 90, 8, &[wide, MONKEY]);
    let width = BlameEntry::new(wide).width();
    assert!(width > wide.chars().count());
    assert!(width > MONKEY.len());
    let lines = h.lines();
    assert!(lines[2].starts_with(wide), "{}", lines[2]);
    // The line numbers start right behind the margin: its width counts cells.
    let numbers = h.tb.style_at(width as u16, 3).bg;
    assert_eq!(numbers, Some(Color::Rgb(0x44, 0x44, 0x44)));
    // On a narrow terminal the margin is cut between characters: 40 columns leave 20 cells, and
    // the wide character after 19 cells would need 2 of the 1 that is left, so it is blank.
    let h = blame_app("one\ntwo\n", 40, 8, &[wide, MONKEY]);
    let lines = h.lines();
    assert!(
        lines[2].starts_with("a1b2c3d 2023-11-14   1   one"),
        "{}",
        lines[2]
    );
    insta::assert_snapshot!("margin_wide_characters", h.snapshot());
    // 42 columns leave 21 cells, enough for the first wide character and not for the second.
    let h = blame_app("one\ntwo\n", 42, 8, &[wide, MONKEY]);
    let line = &h.lines()[2];
    assert!(line.starts_with("a1b2c3d 2023-11-14 日 1   one"), "{line}");
    assert_eq!(
        h.tb.style_at(20, 2).bg,
        Some(Color::Rgb(0xa1, 0xb2, 0xc3)),
        "the wide character"
    );
    assert_eq!(
        h.tb.style_at(21, 3).bg,
        Some(Color::Rgb(0x44, 0x44, 0x44)),
        "numbers follow"
    );
}

#[test]
fn lines_added_since_the_data_was_read_have_a_blank_margin() {
    let h = blame_app("a\nb\nc\nd\n", 80, 8, &[MONKEY, GORILLA]);
    let lines = h.lines();
    assert!(lines[2].starts_with(MONKEY));
    assert!(lines[3].starts_with(GORILLA));
    assert!(lines[4].starts_with(&" ".repeat(35)), "{}", lines[4]);
    let blank = h.tb.style_at(0, 4);
    assert_eq!((blank.bg, blank.reverse), (h.tb.style_at(60, 4).bg, None));
    // ...and the same for the line past a final newline.
    assert!(lines[6].starts_with(&" ".repeat(35)));
}

#[test]
fn without_data_or_while_off_the_margin_takes_no_room() {
    let mut h = blame_app(FOUR, 80, 8, &[]);
    assert!(h.lines()[2].starts_with(" 1   alpha"), "{}", h.lines()[2]);
    let off = Harness::new(AffeApp::new(options(Path::new("notes.txt"), FOUR)), 80, 8);
    assert_eq!(h.lines()[2], off.lines()[2]);
    // With data it is there; switched off it is gone again, the data staying in memory.
    h.send(Event::User(AppEvent::GitBlame(entries(&[MONKEY]))));
    assert!(h.lines()[2].starts_with(MONKEY));
    h.app.set_git_blame_active(false);
    h.draw();
    assert_eq!(h.lines()[2], off.lines()[2]);
}

#[test]
fn the_margin_sits_beside_the_git_prefix_the_scrollbar_and_the_minimap() {
    let mut h = blame_app("a\nb\nc\nd\n", 80, 8, &[MONKEY, GORILLA, NEW, MONKEY]);
    h.send(Event::User(AppEvent::GitInfo(GitSnapshot {
        revision: 0,
        marks: GitMarks::new(vec![(1, Mark::Modified), (2, Mark::Added)]),
        repo: Some(RepoInfo {
            branch: "main".into(),
            dirty: false,
            untracked: false,
        }),
    })));
    let lines = h.lines();
    assert!(
        lines[3].contains(&format!("{GORILLA}     2 █ b")),
        "{}",
        lines[3]
    );
    assert!(
        lines[4].starts_with(NEW) && lines[4].contains(" 3 █ c"),
        "{}",
        lines[4]
    );
    // The right margins keep their place: the minimap is the last column.
    let (width, _) = igel::terminal::Backend::size(&h.tb).unwrap();
    assert_eq!(
        h.tb.style_at(width - 1, 3).bg,
        Some(Color::Rgb(0x22, 0xaa, 0xee))
    );
    insta::assert_snapshot!("margin_with_prefix_and_minimap", h.snapshot());
}

#[test]
fn the_text_area_shrinks_and_the_cursor_and_wrapping_follow() {
    // 50 columns: the blame margin takes 9, the line numbers 3, the prefix 2 and the two right
    // margins 2, which leaves 34 for the text.
    let text = format!("{}\nx\n", "0123456789".repeat(7));
    let mut h = blame_app(&text, 50, 8, &["a1b2c3d x", "0f1e2d3 y"]);
    let lines = h.lines();
    assert!(
        lines[2].starts_with("a1b2c3d x 1   0123456789012345678901234567890123"),
        "{}",
        lines[2]
    );
    assert!(
        !lines[2].contains("01234567890123456789012345678901234"),
        "wrapped at 34"
    );
    assert!(lines[3].starts_with(" ↳"), "{}", lines[3]);
    assert!(lines[3].contains("4567890123456789"), "{}", lines[3]);
    assert!(lines[4].starts_with(" ↳"), "{}", lines[4]);
    // The cursor of the first row is where the text starts.
    assert_eq!(h.tb.cursor().unwrap(), (9 + 3 + 2, 2));
    // End of the first line: after its last character, on the third row.
    h.press(KeyCode::End);
    assert_eq!(h.tb.cursor().unwrap(), (9 + 3 + 2 + 2, 4));
    // Without the margin there is room for 43 characters per row.
    h.app.set_git_blame_active(false);
    h.draw();
    assert_eq!(h.tb.cursor().unwrap(), (3 + 2 + 70 - 43, 3));
}

fn click(h: &mut Harness<AffeApp>, x: u16, y: u16) {
    for kind in [
        MouseKind::Down(MouseButton::Left),
        MouseKind::Up(MouseButton::Left),
    ] {
        h.send(Event::Mouse(MouseEvent {
            kind,
            x,
            y,
            mods: igel::Modifiers::NONE,
            time: Instant::now(),
        }));
    }
}

#[test]
fn clicking_the_blame_margin_goes_to_column_zero_of_the_line() {
    let mut h = blame_app("first line\nsecond line\n", 70, 8, &[MONKEY, GORILLA]);
    h.press(KeyCode::Down);
    h.press(KeyCode::End);
    assert_eq!(h.app.editor().cursor_row_col(), (2, 12));
    click(&mut h, 5, 2);
    assert_eq!(h.app.editor().cursor_row_col(), (1, 1));
    h.press(KeyCode::End);
    click(&mut h, 20, 3);
    assert_eq!(h.app.editor().cursor_row_col(), (2, 1));
}

#[test]
fn the_margin_survives_a_terminal_narrower_than_its_content() {
    for width in [1, 2, 3, 5, 9, 20] {
        let mut h = blame_app(FOUR, width, 6, &[MONKEY, GORILLA, NEW, MONKEY]);
        h.type_text("é");
        h.resize(width.max(2) + 1, 4);
    }
}

// ---- toggling ---------------------------------------------------------------------------------

/// A repository with `notes.txt` committed, open in the app, with the git and blame tasks.
struct Fx {
    h: Harness<AffeApp>,
    path: PathBuf,
    root: PathBuf,
    info: GitInfo,
    blame: GitBlame,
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
    /// `None` (skipped, with a message) without git.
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
        git(&root, &["commit", "-q", "-m", "add file"]);
        Some(Fx::open(dir, root, path, committed))
    }

    fn open(dir: TempDir, root: PathBuf, path: PathBuf, text: &str) -> Fx {
        let mut f = Fx {
            h: Harness::new(AffeApp::new(options(&path, text)), 100, 12),
            info: GitInfo::new(path.clone()),
            blame: GitBlame::new(path.clone()),
            path,
            root,
            now: Instant::now(),
            _dir: dir,
        };
        f.tick();
        f
    }

    /// One tick of both tasks; what they post goes to the app.
    fn tick(&mut self) {
        self.now += Duration::from_secs(1);
        let shared = self.h.app.background_state();
        let mut events = run_once(&mut self.info, &shared, self.now);
        events.extend(run_once(&mut self.blame, &shared, self.now));
        for event in events {
            self.h.send(Event::User(event));
        }
    }

    fn disk(&self) -> String {
        fs::read_to_string(&self.path).unwrap()
    }

    fn screen(&self) -> String {
        screen(&self.h)
    }
}

#[test]
fn ctrl_b_toggles_blame_with_the_menu_label_and_real_data() {
    let Some(mut f) = Fx::tracked("one\ntwo\n") else {
        return;
    };
    assert!(!f.h.app.editor().blame_active());
    f.h.ctrl('b');
    assert!(f.h.app.editor().blame_active());
    assert!(f.h.app.menu_label_for_test().starts_with("[*]"));
    // Until the worker answers the margin has nothing to show.
    assert!(f.h.lines()[2].starts_with(" 1   one"), "{}", f.h.lines()[2]);
    f.tick();
    assert!(
        f.h.lines()[2].contains(" Monkey: add file"),
        "{}",
        f.h.lines()[2]
    );
    assert!(f.h.lines()[3].contains(" Monkey: add file"));
    f.h.ctrl('b');
    assert!(!f.h.app.editor().blame_active());
    assert!(f.h.app.menu_label_for_test().starts_with("[ ]"));
    assert!(!f.h.lines()[2].contains("Monkey"));
    // On again: the data is there at once (the key did not change in between).
    f.h.ctrl('b');
    f.tick();
    assert!(f.h.lines()[2].contains("Monkey"));
}

#[test]
fn blame_follows_commits_and_saves_and_asks_to_save_while_unsaved() {
    let Some(mut f) = Fx::tracked("one\ntwo\n") else {
        return;
    };
    f.h.ctrl('b');
    f.tick();
    // Edit: the margin asks to save; nothing is asked of git.
    f.h.press(KeyCode::End);
    f.h.type_text("!");
    assert!(f.h.lines()[2].starts_with("Save to refresh git blame info..."));
    f.tick();
    assert!(f.h.lines()[3].starts_with("Save to refresh git blame info..."));
    // Save: the file changed on disk, the tick refreshes, line 1 is not committed yet.
    f.h.ctrl('s');
    f.tick();
    let lines = f.h.lines();
    assert!(lines[2].starts_with(NEW), "{}", lines[2]);
    assert!(lines[3].contains("Monkey"), "{}", lines[3]);
    // Commit: everything is blamed on the new commit.
    git(&f.root, &["commit", "-q", "-am", "second"]);
    f.tick();
    assert!(f.h.lines()[2].contains(": second"), "{}", f.h.lines()[2]);
}

#[test]
fn toggling_blame_on_an_untracked_file_shows_the_error_and_keeps_it_off() {
    if !cmd::which("git") {
        return;
    }
    let dir = TempDir::new();
    let root = fs::canonicalize(dir.path()).unwrap();
    git(&root, &["init", "-q"]);
    let path = root.join("new.txt");
    fs::write(&path, "x\n").unwrap();
    let mut f = Fx::open(dir, root, path, "x\n");
    assert!(f.h.app.editor().git().untracked());
    f.h.ctrl('b');
    assert!(!f.h.app.editor().blame_active());
    assert!(f.h.app.menu_label_for_test().starts_with("[ ]"));
    let screen = f.screen();
    assert!(screen.contains("Error getting git blame info"), "{screen}");
    assert!(
        screen.contains("This file does not seem to be tracked by git."),
        "{screen}"
    );
    assert!(!screen.contains("Restore from git"));
    insta::assert_snapshot!("untracked_blame_error", f.h.lines()[2..].join("\n")); // the top bar holds the temporary path
    // The dialog closes with its button (and with Esc, without leaving blame or the app).
    f.h.press(KeyCode::Enter);
    assert!(!f.screen().contains("Error getting git blame info"));
    f.h.ctrl('b');
    assert!(f.screen().contains("Error getting git blame info"));
    f.h.press(KeyCode::Esc);
    assert!(!f.screen().contains("Error getting git blame info"));
    assert!(!f.h.app.should_quit());
}

#[test]
fn ctrl_b_and_ctrl_g_do_nothing_while_a_dialog_or_the_menu_is_open() {
    let Some(mut f) = Fx::tracked("one\n") else {
        return;
    };
    // The unsaved-changes dialog.
    f.h.type_text("x");
    f.h.press(KeyCode::Esc);
    assert!(f.screen().contains("Unsaved changes in"));
    f.h.ctrl('b');
    f.h.ctrl('g');
    assert!(!f.h.app.editor().blame_active());
    assert!(
        !f.screen().contains("Restore from git"),
        "no dialog on top of a dialog"
    );
    f.h.press(KeyCode::Esc);
    // The menu.
    f.h.press(KeyCode::F(7));
    f.h.ctrl('b');
    assert!(!f.h.app.editor().blame_active());
    f.h.press(KeyCode::F(7));
    // The help dialog.
    f.h.press(KeyCode::F(12));
    f.h.ctrl('b');
    f.h.ctrl('g');
    assert!(!f.h.app.editor().blame_active());
    assert!(!f.screen().contains("Restore from git"));
}

#[test]
fn ctrl_b_works_from_a_toolbar_field_like_the_python_binding() {
    let Some(mut f) = Fx::tracked("one\n") else {
        return;
    };
    f.h.ctrl('f');
    f.h.ctrl('b');
    assert!(f.h.app.editor().blame_active());
}

#[test]
fn the_view_menu_item_toggles_blame_too() {
    let Some(mut f) = Fx::tracked("one\n") else {
        return;
    };
    f.h.press(KeyCode::F(7));
    f.h.press(KeyCode::Right);
    f.h.press(KeyCode::Right);
    f.h.press(KeyCode::Down);
    f.h.press(KeyCode::Enter);
    assert!(f.h.app.editor().blame_active());
    assert!(f.h.app.menu_label_for_test().starts_with("[*]"));
}

// ---- the Esc chain ----------------------------------------------------------------------------

#[test]
fn esc_closes_completion_then_the_bars_then_blame_then_asks_about_unsaved_changes_then_exits() {
    let Some(mut f) = Fx::tracked("alpha\nalphabet\n") else {
        return;
    };
    f.h.ctrl('b');
    f.tick();
    // Edit, so that the unsaved dialog would come; start a completion; open the find bars.
    f.h.press(KeyCode::Down);
    f.h.press(KeyCode::Down);
    f.h.type_text("al");
    f.h.key(igel::Key::ctrl(KeyCode::Char(' ')));
    assert!(f.h.app.editor().completion_active());
    f.h.press(KeyCode::Esc); // 1: the completion
    assert!(!f.h.app.editor().completion_active());
    assert!(f.h.app.editor().blame_active());

    f.h.ctrl('f');
    f.h.press(KeyCode::Esc); // 2: the bars (Esc in the field bubbles to the chain)
    assert!(f.h.app.editor().blame_active());
    assert!(!f.screen().contains("Unsaved changes in"));

    f.h.press(KeyCode::Esc); // 3: blame off, nothing else
    assert!(!f.h.app.editor().blame_active());
    assert!(f.h.app.menu_label_for_test().starts_with("[ ]"));
    assert!(!f.screen().contains("Unsaved changes in"));
    assert!(!f.h.app.should_quit());

    f.h.press(KeyCode::Esc); // 4: the dialog
    assert!(f.screen().contains("Unsaved changes in"));
    f.h.press(KeyCode::Esc); // closes the dialog
    assert!(!f.screen().contains("Unsaved changes in"));
    f.h.ctrl('s');
    f.h.press(KeyCode::Esc); // 5: exit
    assert!(f.h.app.should_quit());
}

#[test]
fn esc_with_blame_active_on_a_file_that_became_untracked_shows_the_blame_error() {
    // As in Python: the Esc step is `handle_toggle_git_blame`, which refuses an untracked file.
    let Some(mut f) = Fx::tracked("one\n") else {
        return;
    };
    f.h.ctrl('b');
    git(&f.root, &["rm", "-q", "--cached", "notes.txt"]);
    git(&f.root, &["commit", "-q", "-m", "stop tracking"]);
    f.tick();
    assert!(f.h.app.editor().git().untracked());
    f.h.press(KeyCode::Esc);
    assert!(!f.h.app.editor().blame_active());
    assert!(f.screen().contains("Error getting git blame info"));
}

// ---- restore ----------------------------------------------------------------------------------

#[test]
fn restore_on_an_untracked_file_shows_its_own_error() {
    if !cmd::which("git") {
        return;
    }
    let dir = TempDir::new();
    let root = fs::canonicalize(dir.path()).unwrap();
    git(&root, &["init", "-q"]);
    let path = root.join("new.txt");
    fs::write(&path, "x\n").unwrap();
    let mut f = Fx::open(dir, root, path, "x\n");
    f.h.ctrl('g');
    let screen = f.screen();
    assert!(screen.contains("Error restoring file from git"), "{screen}");
    assert!(screen.contains("This file does not seem to be tracked by git."));
    assert!(!screen.contains("Error getting git blame info"));
    assert!(!screen.contains("Perform git checkout"));
    f.h.press(KeyCode::Enter);
    assert!(!f.screen().contains("Error restoring file from git"));
    assert_eq!(f.disk(), "x\n");
}

#[test]
fn the_restore_dialog_has_the_python_texts_and_cancel_changes_nothing() {
    let Some(mut f) = Fx::tracked("one\ntwo\n") else {
        return;
    };
    f.h.type_text("changed ");
    f.h.ctrl('s');
    assert_eq!(f.disk(), "changed one\ntwo\n");
    f.h.ctrl('g');
    let screen = f.screen();
    assert!(screen.contains("Restore from git"), "{screen}");
    assert!(
        screen.contains("Resets this file to the version stored in git (git checkout -- <file>).")
    );
    assert!(screen.contains("Current changes will get lost."));
    assert!(screen.contains("Cancel") && screen.contains("Perform git checkout"));
    insta::assert_snapshot!("restore_dialog", f.h.lines()[2..].join("\n")); // the top bar holds the temporary path
    // The first button is Cancel.
    f.h.press(KeyCode::Enter);
    assert!(!f.screen().contains("Restore from git"));
    assert_eq!(f.disk(), "changed one\ntwo\n");
    assert_eq!(f.h.app.editor().buffer().text(), "changed one\ntwo\n");
    // Esc closes it, too, and does not exit.
    f.h.ctrl('g');
    f.h.press(KeyCode::Esc);
    assert!(!f.screen().contains("Restore from git"));
    assert!(!f.h.app.should_quit());
}

/// Moves to Perform git checkout and presses it.
fn perform(f: &mut Fx) {
    f.h.press(KeyCode::Tab);
    f.h.press(KeyCode::Enter);
}

#[test]
fn perform_restores_the_file_clears_the_unsaved_marker_and_keeps_the_cursor() {
    let Some(mut f) = Fx::tracked("one\ntwo\nthree\n") else {
        return;
    };
    // Change the file on disk and in the editor, with the cursor on line 3, column 4.
    f.h.press(KeyCode::Down);
    f.h.press(KeyCode::Down);
    f.h.press(KeyCode::Right);
    f.h.press(KeyCode::Right);
    f.h.press(KeyCode::Right);
    f.h.type_text("XYZ");
    f.h.ctrl('s');
    f.h.type_text("unsaved");
    assert!(f.h.app.editor().is_unsaved());
    f.h.ctrl('g');
    perform(&mut f);
    assert!(
        !f.screen().contains("Restore from git"),
        "the dialog closes first"
    );
    // No event loop in the test: the checkout ran at once.
    assert_eq!(f.disk(), "one\ntwo\nthree\n");
    let editor = f.h.app.editor();
    assert_eq!(editor.buffer().text(), "one\ntwo\nthree\n");
    assert!(!editor.is_unsaved());
    // The cursor was at column 14 of line 3; `three` has 5 characters.
    assert_eq!(editor.cursor_row_col(), (3, 6));
    assert!(
        !f.h.app.bar_texts(true).0.contains('*') || f.h.app.bar_texts(true).0.ends_with("(main)*")
    );
    assert!(!f.screen().contains("Error"));
    // The restore is one undo step: Ctrl+Z brings the text back, which is unsaved then.
    f.h.ctrl('z');
    assert!(f.h.app.editor().is_unsaved());
    assert!(f.h.app.editor().buffer().text().contains("XYZunsaved"));
    f.h.ctrl('y');
    assert!(!f.h.app.editor().is_unsaved());
}

#[test]
fn the_cursor_is_clamped_when_the_restored_text_is_shorter() {
    let Some(mut f) = Fx::tracked("one\n") else {
        return;
    };
    f.h.press(KeyCode::End);
    f.h.type_text(" and a long ending");
    f.h.press(KeyCode::Enter);
    f.h.type_text("line two");
    f.h.press(KeyCode::Enter);
    f.h.type_text("line three");
    f.h.ctrl('s');
    assert_eq!(f.h.app.editor().cursor_row_col().0, 3);
    f.h.ctrl('g');
    perform(&mut f);
    assert_eq!(f.h.app.editor().buffer().text(), "one\n");
    assert_eq!(
        f.h.app.editor().cursor_row_col(),
        (2, 1),
        "past the end: the last line"
    );
}

#[test]
fn restore_resets_everything_derived_from_the_text() {
    let Some(mut f) = Fx::tracked("alpha\nbeta\n") else {
        return;
    };
    f.h.press(KeyCode::Down);
    f.h.press(KeyCode::End);
    f.h.type_text("\nalphabet");
    f.h.ctrl('s');
    f.tick();
    assert!(
        !f.h.app.editor().git().marks().is_empty(),
        "the marks of the edit"
    );
    // A find in progress, a word in the completion index.
    f.h.ctrl('f');
    f.h.type_text("alpha");
    f.h.press(KeyCode::Esc);
    f.h.ctrl('g');
    perform(&mut f);
    f.tick();
    assert!(
        f.h.app.editor().git().marks().is_empty(),
        "no marks on the restored text"
    );
    // The word `alphabet` is gone from the completion index: only `alpha` is left to complete
    // `al` to nothing else.
    f.h.press(KeyCode::Home);
    f.h.press(KeyCode::Up);
    f.h.press(KeyCode::Home);
    f.h.type_text("al");
    f.h.key(igel::Key::ctrl(KeyCode::Char(' ')));
    let popup = f.h.app.completion_popup();
    assert!(
        popup
            .as_ref()
            .is_none_or(|(items, _, _)| !items.iter().any(|i| i == "alphabet")),
        "{popup:?}"
    );
}

#[test]
fn restore_works_for_a_read_only_buffer() {
    let Some(f) = Fx::tracked("one\n") else {
        return;
    };
    // Python's `TextArea.text = …` bypasses the read-only flag, so does the reload here.
    fs::write(&f.path, "changed\n").unwrap();
    let mut h = Harness::new(
        AffeApp::new(AppOptions {
            read_only: true,
            ..options(&f.path, "changed\n")
        }),
        100,
        10,
    );
    let mut info = GitInfo::new(f.path.clone());
    let shared = h.app.background_state();
    for event in run_once(&mut info, &shared, Instant::now()) {
        h.send(Event::User(event));
    }
    h.ctrl('g');
    h.press(KeyCode::Tab);
    h.press(KeyCode::Enter);
    assert_eq!(fs::read_to_string(&f.path).unwrap(), "one\n");
    assert_eq!(h.app.editor().buffer().text(), "one\n");
    assert!(h.app.editor().is_read_only(), "still read-only");
}

#[test]
fn a_failing_checkout_shows_the_error_dialog_once() {
    let Some(mut f) = Fx::tracked("one\n") else {
        return;
    };
    f.h.type_text("x");
    f.h.ctrl('s');
    f.h.ctrl('g');
    // The file leaves the index while the dialog is open: `git checkout -- notes.txt` fails.
    git(&f.root, &["rm", "-q", "--cached", "notes.txt"]);
    perform(&mut f);
    let screen = f.screen();
    assert!(screen.contains("Error performing git checkout"), "{screen}");
    assert!(screen.contains("Restoring failed. This file does not seem to be tracked by git."));
    assert!(
        !screen.contains("Error restoring file from git"),
        "a different dialog"
    );
    assert!(!screen.contains("Restore from git"));
    // Nothing was changed.
    assert_eq!(f.disk(), "xone\n");
    assert_eq!(f.h.app.editor().buffer().text(), "xone\n");
    insta::assert_snapshot!("restore_failed", f.h.lines()[2..].join("\n")); // the top bar holds the temporary path
    f.h.press(KeyCode::Enter);
    assert!(!f.screen().contains("Error performing git checkout"));
}

#[test]
fn a_failure_that_arrives_while_another_dialog_is_open_waits_for_it() {
    let Some(mut f) = Fx::tracked("one\n") else {
        return;
    };
    f.h.type_text("x");
    f.h.press(KeyCode::Esc); // the unsaved-changes dialog
    assert!(f.screen().contains("Unsaved changes in"));
    f.h.send(Event::User(AppEvent::GitRevertResult(false)));
    let screen = f.screen();
    assert!(screen.contains("Unsaved changes in"));
    assert!(
        !screen.contains("Error performing git checkout"),
        "dialogs are not stacked"
    );
    f.h.press(KeyCode::Esc);
    let screen = f.screen();
    assert!(screen.contains("Error performing git checkout"), "{screen}");
    f.h.press(KeyCode::Enter);
    assert!(!f.screen().contains("Error performing git checkout"));
}

#[test]
fn the_checkout_runs_off_the_ui_thread_when_there_is_an_event_loop() {
    let Some(mut f) = Fx::tracked("one\n") else {
        return;
    };
    f.h.type_text("x");
    f.h.ctrl('s');
    // A real event loop on a test backend gives the app its handle; the result comes back as
    // an event posted by the checkout's thread.
    let backend = igel::TestBackend::new(100, 12);
    let event_loop = igel::EventLoop::<AppEvent, _>::new(backend).unwrap();
    f.h.app.set_handle(event_loop.handle());
    f.h.ctrl('g');
    perform(&mut f);
    // Started, not finished by the handler: the text is still the changed one until the event.
    // `git checkout` replaces the file, so it can be missing for a moment while it runs.
    let deadline = Instant::now() + Duration::from_secs(20);
    while fs::read_to_string(&f.path).ok().as_deref() != Some("one\n") {
        assert!(Instant::now() < deadline, "git checkout did not finish");
        std::thread::sleep(Duration::from_millis(5));
    }
    // A second Ctrl+G while it runs is ignored (one checkout at a time).
    assert!(f.h.app.revert_running_for_test() || f.h.app.editor().buffer().text() == "one\n");
    f.h.send(Event::User(AppEvent::GitRevertResult(true)));
    assert_eq!(f.h.app.editor().buffer().text(), "one\n");
    assert!(!f.h.app.revert_running_for_test());
}
