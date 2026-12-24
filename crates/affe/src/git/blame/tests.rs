//! Tests of the blame parser, the date and colour rules, and the blame task. The task tests are
//! the blame cases of `149165e:test/test_git_helper.py` (real repositories in temporary directories, an
//! injected clock; skipped with a message if `git` is not installed).

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use igel::Rope;
use proptest::prelude::*;

use super::*;
use crate::background::{Shared, testing::run_once};
use crate::file::testutil::TempDir;
use crate::git::cmd::COMMAND_NOT_FOUND;

// ---- the parser -------------------------------------------------------------------------------

const HASH_A: &str = "a1b2c3d4e5f60718293a4b5c6d7e8f9012345678";
const HASH_B: &str = "0f1e2d3c4b5a69788796a5b4c3d2e1f001122334";
const ZEROS: &str = "0000000000000000000000000000000000000000";

/// One block of `git blame --line-porcelain`: the header of a commit and the content line.
fn block(
    hash: &str,
    line: usize,
    author: &str,
    time: &str,
    summary: &str,
    content: &str,
) -> String {
    format!(
        "{hash} {line} {line} 1\nauthor {author}\nauthor-mail <a@b.c>\nauthor-time {time}\n\
         author-tz +0100\ncommitter {author}\ncommitter-mail <a@b.c>\ncommitter-time {time}\n\
         committer-tz +0100\nsummary {summary}\nfilename f.txt\n\t{content}\n"
    )
}

fn texts(entries: &[BlameEntry]) -> Vec<&str> {
    entries.iter().map(BlameEntry::text).collect()
}

#[test]
fn one_entry_per_line_in_the_documented_format() {
    let output = block(HASH_A, 1, "Monkey", "1700000000", "add file", "one")
        + &block(HASH_B, 2, "Gorilla", "0", "second", "two");
    let entries = parse_porcelain(output.as_bytes()).unwrap();
    assert_eq!(
        texts(&entries),
        [
            "a1b2c3d 2023-11-14 Monkey: add file",
            "0f1e2d3 1970-01-01 Gorilla: second"
        ]
    );
}

#[test]
fn every_line_repeats_the_header_so_lines_of_one_commit_all_get_text() {
    let mut output = String::new();
    for line in 1..=3 {
        output += &block(HASH_A, line, "Monkey", "1700000000", "add file", "x");
    }
    let entries = parse_porcelain(output.as_bytes()).unwrap();
    assert_eq!(entries.len(), 3);
    assert!(
        entries
            .iter()
            .all(|e| e.text() == "a1b2c3d 2023-11-14 Monkey: add file")
    );
}

#[test]
fn an_all_zero_hash_is_not_committed_yet_whatever_follows() {
    let output = block(
        ZEROS,
        1,
        "Not Committed Yet",
        "1700000000",
        "Version of f.txt",
        "new",
    );
    let entries = parse_porcelain(output.as_bytes()).unwrap();
    assert_eq!(texts(&entries), ["not committed yet"]);
    assert!(entries[0].is_uncommitted());
    // Even a block without fields is recognised by the hash alone.
    let bare = format!("{ZEROS} 1 1 1\n\tx\n");
    assert!(parse_porcelain(bare.as_bytes()).unwrap()[0].is_uncommitted());
}

#[test]
fn authors_with_spaces_unicode_and_colons_and_summaries_with_colons() {
    let output = block(
        HASH_A,
        1,
        "Jörg Ünal-Ö Müller",
        "1700000000",
        "fix: handle a: b",
        "x",
    ) + &block(
        HASH_B,
        2,
        "日本 太郎 🐵",
        "1700000000",
        "feat(api): ✨",
        "y",
    );
    let entries = parse_porcelain(output.as_bytes()).unwrap();
    assert_eq!(
        texts(&entries),
        [
            "a1b2c3d 2023-11-14 Jörg Ünal-Ö Müller: fix: handle a: b",
            "0f1e2d3 2023-11-14 日本 太郎 🐵: feat(api): ✨"
        ]
    );
    // The width counts cells: the second text has wide characters.
    assert!(entries[1].width() > entries[1].text().chars().count());
}

#[test]
fn a_boundary_commit_and_a_previous_line_are_just_more_header_lines() {
    let output = format!(
        "{HASH_A} 1 1 1\nauthor Monkey\nauthor-mail <m@a>\nauthor-time 86400\nauthor-tz +0000\n\
         committer Monkey\ncommitter-mail <m@a>\ncommitter-time 86400\ncommitter-tz +0000\n\
         summary root\nboundary\nfilename f.txt\n\tone\n\
         {HASH_B} 2 2 1\nauthor Monkey\nauthor-mail <m@a>\nauthor-time 172800\nauthor-tz +0000\n\
         committer Monkey\ncommitter-mail <m@a>\ncommitter-time 172800\ncommitter-tz +0000\n\
         summary second\nprevious {HASH_A} f.txt\nfilename f.txt\n\ttwo\n"
    );
    let entries = parse_porcelain(output.as_bytes()).unwrap();
    assert_eq!(
        texts(&entries),
        [
            "a1b2c3d 1970-01-02 Monkey: root",
            "0f1e2d3 1970-01-03 Monkey: second"
        ]
    );
}

#[test]
fn content_that_looks_like_a_header_or_has_crlf_is_content() {
    let output = block(HASH_A, 1, "Monkey", "1700000000", "add", "author Evil\r")
        + &block(
            HASH_B,
            2,
            "Gorilla",
            "1700000000",
            "second",
            "summary hacked",
        )
        + &block(HASH_B, 3, "Gorilla", "1700000000", "second", "")
        + &block(HASH_A, 4, "Monkey", "1700000000", "add", "\t\tindented \t");
    let entries = parse_porcelain(output.as_bytes()).unwrap();
    assert_eq!(
        texts(&entries),
        [
            "a1b2c3d 2023-11-14 Monkey: add",
            "0f1e2d3 2023-11-14 Gorilla: second",
            "0f1e2d3 2023-11-14 Gorilla: second",
            "a1b2c3d 2023-11-14 Monkey: add",
        ]
    );
}

#[test]
fn an_author_called_like_a_field_does_not_confuse_the_fields() {
    // The Python regexes are not anchored and would read the summary out of the author line.
    let output = block(
        HASH_A,
        1,
        "Jim summary Smith",
        "1700000000",
        "the real one",
        "x",
    );
    let entries = parse_porcelain(output.as_bytes()).unwrap();
    assert_eq!(
        texts(&entries),
        ["a1b2c3d 2023-11-14 Jim summary Smith: the real one"]
    );
}

#[test]
fn an_empty_author_or_summary_is_empty_text() {
    let output = block(HASH_A, 1, "", "1700000000", "", "x");
    let entries = parse_porcelain(output.as_bytes()).unwrap();
    assert_eq!(texts(&entries), ["a1b2c3d 2023-11-14 : "]);
}

#[test]
fn the_last_line_may_lack_its_newline_or_be_empty() {
    let full = block(HASH_A, 1, "Monkey", "1700000000", "add", "last");
    let no_newline = full.trim_end_matches('\n');
    assert_eq!(parse_porcelain(no_newline.as_bytes()).unwrap().len(), 1);
    // An empty last content line: `\t\n` is stripped with the surrounding white space.
    let empty_last = block(HASH_A, 1, "Monkey", "1700000000", "add", "");
    assert_eq!(parse_porcelain(empty_last.as_bytes()).unwrap().len(), 1);
    let two = block(HASH_A, 1, "Monkey", "1700000000", "add", "a")
        + &block(HASH_A, 2, "Monkey", "1700000000", "add", "");
    assert_eq!(parse_porcelain(two.as_bytes()).unwrap().len(), 2);
}

#[test]
fn output_that_cannot_be_used_is_a_failure() {
    assert_eq!(parse_porcelain(b""), None);
    assert_eq!(parse_porcelain(b"  \n\n"), None);
    assert_eq!(parse_porcelain(b"fatal: no such path 'x' in HEAD\n"), None);
    let no_summary = format!("{HASH_A} 1 1 1\nauthor M\nauthor-time 5\nfilename f\n\tx\n");
    assert_eq!(parse_porcelain(no_summary.as_bytes()), None);
    let no_author = format!("{HASH_A} 1 1 1\nauthor-time 5\nsummary s\nfilename f\n\tx\n");
    assert_eq!(parse_porcelain(no_author.as_bytes()), None);
    let bad_time = block(HASH_A, 1, "M", "yesterday", "s", "x");
    assert_eq!(parse_porcelain(bad_time.as_bytes()), None);
    let huge_time = block(HASH_A, 1, "M", "99999999999999999999999", "s", "x");
    assert_eq!(parse_porcelain(huge_time.as_bytes()), None);
    // One bad block spoils the whole output, as in Python.
    let mixed = block(HASH_A, 1, "M", "5", "s", "x") + &block(HASH_B, 2, "M", "x", "s", "y");
    assert_eq!(parse_porcelain(mixed.as_bytes()), None);
}

#[test]
fn output_that_is_not_utf8_is_decoded_lossily() {
    let mut output = block(HASH_A, 1, "M", "1700000000", "s", "x").into_bytes();
    let at = output.windows(8).position(|w| w == b"author M").unwrap() + 7;
    output[at] = 0xe9; // latin1 é
    let entries = parse_porcelain(&output).unwrap();
    assert_eq!(texts(&entries), ["a1b2c3d 2023-11-14 \u{fffd}: s"]);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// Parsing the output generated for any commits gives back the text of each line.
    #[test]
    fn generated_blame_output_round_trips(
        lines in prop::collection::vec(
            (
                "[0-9a-f]{40}",
                "[^\\n\\r]{0,12}",
                0i64..4_000_000_000,
                "[^\\n\\r]{0,20}",
                "[^\\n]{0,15}",
            ),
            1..8,
        )
    ) {
        let mut output = String::new();
        let mut expected = Vec::new();
        for (i, (hash, author, time, summary, content)) in lines.iter().enumerate() {
            output += &block(hash, i + 1, author, &time.to_string(), summary, content);
            expected.push(if hash.starts_with("0000000") {
                UNCOMMITTED_TEXT.to_owned()
            } else {
                format!("{} {} {}: {}", &hash[..7], format_date(*time).unwrap(), author, summary)
            });
        }
        let entries = parse_porcelain(output.as_bytes());
        prop_assert!(entries.is_some());
        let entries = entries.unwrap();
        // Surrounding white space of the whole output is stripped (Python's `strip()`), which
        // can only touch the last summary or content here, so compare after trimming that.
        prop_assert_eq!(entries.len(), expected.len());
        let last = entries.len() - 1;
        for (got, want) in entries.iter().zip(&expected).take(last) {
            prop_assert_eq!(got.text(), want.as_str());
        }
        prop_assert_eq!(entries[last].text().trim_end(), expected[last].trim_end());
    }

    /// Whatever bytes `git` printed, the parser answers and never panics.
    #[test]
    fn arbitrary_bytes_never_panic(bytes in prop::collection::vec(any::<u8>(), 0..400)) {
        let _ = parse_porcelain(&bytes);
    }

    /// Text made of header-like pieces never panics either.
    #[test]
    fn arbitrary_header_like_text_never_panics(
        text in "(author |summary |author-time |\\n|\\t|[0-9a-f]{7,40}| |x|0000000){0,40}"
    ) {
        let _ = parse_porcelain(text.as_bytes());
    }
}

// ---- dates and colours ------------------------------------------------------------------------

#[test]
fn dates_are_utc_days() {
    assert_eq!(format_date(0).as_deref(), Some("1970-01-01"));
    assert_eq!(format_date(86_399).as_deref(), Some("1970-01-01"));
    assert_eq!(format_date(86_400).as_deref(), Some("1970-01-02"));
    assert_eq!(format_date(-1).as_deref(), Some("1969-12-31"));
    assert_eq!(format_date(951_782_400).as_deref(), Some("2000-02-29"));
    assert_eq!(format_date(1_709_164_800).as_deref(), Some("2024-02-29"));
    assert_eq!(format_date(1_709_251_200).as_deref(), Some("2024-03-01"));
    assert_eq!(format_date(4_102_444_800).as_deref(), Some("2100-01-01"));
    // 2100 is not a leap year.
    assert_eq!(format_date(4_107_456_000).as_deref(), Some("2100-02-28"));
    assert_eq!(format_date(4_107_542_400).as_deref(), Some("2100-03-01"));
    assert_eq!(format_date(-62_135_596_800).as_deref(), Some("0001-01-01"));
    assert_eq!(format_date(253_402_300_799).as_deref(), Some("9999-12-31"));
}

#[test]
fn dates_outside_the_years_one_to_9999_are_rejected_like_python() {
    assert_eq!(format_date(253_402_300_800), None);
    assert_eq!(format_date(-62_135_596_801), None);
    assert_eq!(format_date(i64::MIN), None);
    assert_eq!(format_date(i64::MAX), None);
}

proptest! {
    /// Walking the days one at a time gives dates that follow each other.
    #[test]
    fn the_next_day_is_the_next_date(day in -700_000i64..2_900_000) {
        let date = |d: i64| {
            let text = format_date(d * 86_400 + 12_345)?;
            let parts: Vec<i64> = text.split('-').map(|p| p.parse().unwrap()).collect();
            Some((parts[0], parts[1], parts[2]))
        };
        let (Some((y, m, d)), Some(next)) = (date(day), date(day + 1)) else {
            return Ok(());
        };
        let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
        let length = match m {
            2 if leap => 29,
            2 => 28,
            4 | 6 | 9 | 11 => 30,
            _ => 31,
        };
        let successor = if d < length {
            (y, m, d + 1)
        } else if m < 12 {
            (y, m + 1, 1)
        } else {
            (y + 1, 1, 1)
        };
        prop_assert_eq!(next, successor);
    }
}

#[test]
fn the_foreground_is_black_above_a_luminance_of_125_else_white() {
    // The values are those of the Python expression `r * 0.299 + g * 0.587 + b * 0.114 > 125`.
    let black = (0, 0, 0);
    let white = (255, 255, 255);
    assert_eq!(
        contrast_color(125, 125, 125),
        white,
        "exactly 125 is not above"
    );
    assert_eq!(contrast_color(126, 126, 126), black);
    assert_eq!(contrast_color(0, 0, 0), white);
    assert_eq!(contrast_color(255, 255, 255), black);
    assert_eq!(contrast_color(255, 0, 0), white);
    assert_eq!(contrast_color(0, 255, 0), black);
    assert_eq!(contrast_color(0, 0, 255), white);
    assert_eq!(contrast_color(128, 128, 0), white);
    assert_eq!(contrast_color(100, 200, 50), black);
}

#[test]
fn the_background_is_the_first_six_digits_of_the_hash() {
    assert_eq!(
        hash_colors("deadbee 2023-11-14 Monkey: x"),
        Some(((0xde, 0xad, 0xbe), (0, 0, 0)))
    );
    assert_eq!(
        hash_colors("0a0b0c0 2023-11-14 Monkey: x"),
        Some(((0x0a, 0x0b, 0x0c), (255, 255, 255)))
    );
    assert_eq!(hash_colors(""), None);
    assert_eq!(hash_colors("xyz"), None);
    assert_eq!(hash_colors("gggggg"), None);
    assert_eq!(
        hash_colors("日本語日本語"),
        None,
        "not a char boundary matter"
    );
    assert_eq!(hash_style("").bg, None);
}

// ---- the task, on real repositories ------------------------------------------------------------

fn git_installed() -> bool {
    crate::git::cmd::which("git")
}

struct Repo {
    _dir: TempDir,
    root: PathBuf,
}

impl Repo {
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

    fn git(&self, args: &[&str]) {
        let status = Command::new("git")
            .args(["-c", "user.name=Monkey", "-c", "user.email=monkey@affe.sh"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(&self.root)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?} failed");
    }

    fn create_file(&self, name: &str, text: &str) -> PathBuf {
        let path = self.root.join(name);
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

/// Counts the `blame` calls and can fail the first ones.
struct Spy {
    blames: Arc<AtomicUsize>,
    fail_blames: Arc<AtomicUsize>,
}

impl GitRunner for Spy {
    fn run(&self, cwd: &Path, args: &[&OsStr]) -> (i32, Vec<u8>) {
        if args.first() == Some(&OsStr::new("blame")) {
            self.blames.fetch_add(1, Ordering::SeqCst);
            if self.fail_blames.load(Ordering::SeqCst) > 0 {
                self.fail_blames.fetch_sub(1, Ordering::SeqCst);
                return (1, Vec::new());
            }
        }
        SystemGit.run(cwd, args)
    }

    fn available(&self) -> bool {
        SystemGit.available()
    }
}

/// The blame task with the state the UI would hold (the last data it was sent).
struct Session {
    task: GitBlame,
    shared: Arc<Shared>,
    now: Instant,
    data: Vec<BlameEntry>,
    events: usize,
    blames: Arc<AtomicUsize>,
    fail_blames: Arc<AtomicUsize>,
}

impl Session {
    fn open(path: &Path) -> Session {
        let blames = Arc::new(AtomicUsize::new(0));
        let fail_blames = Arc::new(AtomicUsize::new(0));
        let spy = Spy {
            blames: Arc::clone(&blames),
            fail_blames: Arc::clone(&fail_blames),
        };
        Session {
            task: GitBlame::with_runner(path.to_path_buf(), Box::new(spy)),
            shared: Shared::new(Rope::new()),
            now: Instant::now(),
            data: Vec::new(),
            events: 0,
            blames,
            fail_blames,
        }
    }

    /// One tick, one second after the last.
    fn tick(&mut self) {
        self.now += Duration::from_secs(1);
        for event in run_once(&mut self.task, &self.shared, self.now) {
            if let AppEvent::GitBlame(entries) = event {
                self.events += 1;
                self.data = (*entries).clone();
            }
        }
    }

    fn texts(&self) -> Vec<&str> {
        texts(&self.data)
    }

    fn blames(&self) -> usize {
        self.blames.load(Ordering::SeqCst)
    }
}

#[test]
fn blame_for_a_file_path_with_spaces() {
    // Port of `test_git_blame_for_file_path_with_spaces`.
    let Some(repo) = Repo::new() else { return };
    let path = repo.commit_file("my file.txt", "a\nb\n");
    let mut s = Session::open(&path);
    s.shared.set_git_blame_active(true);
    s.tick();
    assert_eq!(s.data.len(), 2);
    for text in s.texts() {
        assert!(text.contains(" Monkey: add file"), "{text}");
    }
}

#[test]
fn blame_is_refreshed_on_commit_and_toggle() {
    // Port of `test_git_blame_is_refreshed_on_commit_and_toggle`.
    let Some(repo) = Repo::new() else { return };
    let path = repo.commit_file("file.txt", "a\n");
    let mut s = Session::open(&path);
    s.tick();
    assert!(s.data.is_empty(), "inactive: nothing");
    assert_eq!(s.blames(), 0, "inactive: git is not asked");

    s.shared.set_git_blame_active(true);
    s.tick();
    assert!(s.texts()[0].contains("add file"));

    // Saved changes: not committed yet.
    repo.create_file("file.txt", "b\n");
    s.tick();
    assert_eq!(s.texts(), [UNCOMMITTED_TEXT]);

    repo.git(&["commit", "-q", "-am", "change file"]);
    s.tick();
    assert!(s.texts()[0].contains("change file"));

    // Nothing changed, and unsaved text does not matter: no more `git blame` calls.
    let blames = s.blames();
    s.tick();
    s.shared.set_text(Rope::from_str("unsaved\n"), 7);
    s.tick();
    assert_eq!(s.blames(), blames);

    s.shared.set_git_blame_active(false);
    s.tick();
    assert!(s.data.is_empty());
    assert_eq!(s.blames(), blames, "switching off does not run git");
}

#[test]
fn blame_is_retried_after_a_failure() {
    // Port of `test_git_blame_is_retried_after_failure`.
    let Some(repo) = Repo::new() else { return };
    let path = repo.commit_file("file.txt", "a\n");
    let mut s = Session::open(&path);
    s.shared.set_git_blame_active(true);
    s.fail_blames.store(1, Ordering::SeqCst);
    s.tick();
    assert!(s.data.is_empty());
    assert_eq!(s.events, 0);
    s.tick();
    assert_eq!(s.data.len(), 1);
    assert_eq!(s.blames(), 2);
}

#[test]
fn an_empty_file_has_no_blame_and_is_asked_again_every_tick() {
    let Some(repo) = Repo::new() else { return };
    let path = repo.commit_file("empty.txt", "");
    let mut s = Session::open(&path);
    s.shared.set_git_blame_active(true);
    s.tick();
    s.tick();
    assert!(s.data.is_empty());
    assert_eq!(s.blames(), 2, "no output counts as a failure: retried");
}

/// A `git` that cannot be started.
struct Missing;

impl GitRunner for Missing {
    fn run(&self, _: &Path, _: &[&OsStr]) -> (i32, Vec<u8>) {
        (COMMAND_NOT_FOUND, Vec::new())
    }

    fn available(&self) -> bool {
        true
    }
}

/// No `git` on the `PATH`: everything counts as untracked.
struct NoGit;

impl GitRunner for NoGit {
    fn run(&self, _: &Path, _: &[&OsStr]) -> (i32, Vec<u8>) {
        (COMMAND_NOT_FOUND, Vec::new())
    }

    fn available(&self) -> bool {
        false
    }
}

#[test]
fn a_missing_git_executable_is_retried_without_a_panic_and_without_data() {
    let Some(repo) = Repo::new() else { return };
    let path = repo.commit_file("file.txt", "a\n");
    for runner in [Box::new(Missing) as Box<dyn GitRunner>, Box::new(NoGit)] {
        let mut task = GitBlame::with_runner(path.clone(), runner);
        let shared = Shared::new(Rope::new());
        shared.set_git_blame_active(true);
        let events = run_once(&mut task, &shared, Instant::now());
        assert!(events.is_empty());
    }
    // And a real run of a program that does not exist is the 127 of `run_command`.
    assert_eq!(
        crate::git::cmd::run_command("affe-no-such-git", &[], None),
        (COMMAND_NOT_FOUND, Vec::new())
    );
}

#[test]
fn an_untracked_file_is_marked_refreshed_without_blame() {
    let Some(repo) = Repo::new() else { return };
    repo.commit_file("tracked.txt", "a\n");
    let path = repo.create_file("new.txt", "x\n");
    let mut s = Session::open(&path);
    s.shared.set_git_blame_active(true);
    s.tick();
    s.tick();
    assert!(s.data.is_empty());
    assert_eq!(s.blames(), 0);
}

#[test]
fn a_file_outside_a_repository_is_left_alone() {
    let dir = TempDir::new();
    let root = fs::canonicalize(dir.path()).unwrap();
    let path = root.join("plain.txt");
    fs::write(&path, "x\n").unwrap();
    if crate::git::repo::find_git_dir(&path).is_some() {
        return; // the temporary directory is inside a repository
    }
    let mut s = Session::open(&path);
    s.shared.set_git_blame_active(true);
    s.tick();
    assert!(s.data.is_empty());
    assert_eq!(s.blames(), 0);
}

#[test]
fn the_same_data_is_not_posted_twice_and_a_full_refresh_asks_again() {
    let Some(repo) = Repo::new() else { return };
    let path = repo.commit_file("file.txt", "a\nb\n");
    let mut s = Session::open(&path);
    s.shared.set_git_blame_active(true);
    s.tick();
    assert_eq!((s.events, s.blames()), (1, 1));
    s.tick();
    assert_eq!((s.events, s.blames()), (1, 1));
    // After 10 s git is asked again (unwatched state may have changed); same answer, no event.
    s.now += crate::git::fingerprint::FULL_REFRESH_INTERVAL;
    s.tick();
    assert_eq!((s.events, s.blames()), (1, 2));
}

#[test]
fn saving_the_file_refreshes_the_blame() {
    let Some(repo) = Repo::new() else { return };
    let path = repo.commit_file("file.txt", "a\nb\n");
    let mut s = Session::open(&path);
    s.shared.set_git_blame_active(true);
    s.tick();
    // A line is added on disk (the fingerprint contains the stat of the file).
    repo.create_file("file.txt", "a\nnew line\nb\n");
    s.tick();
    assert_eq!(s.texts().len(), 3);
    assert_eq!(s.texts()[1], UNCOMMITTED_TEXT);
}

#[test]
fn a_file_in_a_subdirectory_is_asked_by_its_relative_path() {
    let Some(repo) = Repo::new() else { return };
    fs::create_dir_all(repo.root.join("sub dir")).unwrap();
    let path = repo.commit_file("sub dir/f.txt", "a\n");
    let mut s = Session::open(&path);
    s.shared.set_git_blame_active(true);
    s.tick();
    assert_eq!(s.data.len(), 1);
}

#[test]
fn the_worker_thread_runs_the_blame_task() {
    let Some(repo) = Repo::new() else { return };
    let path = repo.commit_file("file.txt", "a\n");
    let shared = Shared::new(Rope::new());
    shared.set_git_blame_active(true);
    let (tx, rx) = std::sync::mpsc::channel();
    let worker = crate::background::spawn(
        Arc::clone(&shared),
        vec![Box::new(GitBlame::new(path))],
        Duration::from_millis(20),
        move |event| tx.send(event).is_ok(),
    );
    let event = rx.recv_timeout(Duration::from_secs(20)).unwrap();
    worker.shutdown_and_join();
    let AppEvent::GitBlame(entries) = event else {
        panic!("a blame event, got {event:?}");
    };
    assert_eq!(entries.len(), 1);
}
