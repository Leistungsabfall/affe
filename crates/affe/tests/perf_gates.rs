//! Performance gates (Requirement 8, Task 25): the target scenarios of `benches/gates.rs`, run a
//! few dozen times each on a generated 100 000-line file and checked against the targets.
//!
//! * Release builds (`cargo test --release -p affe --test perf_gates`) check the documented
//!   targets: 5 ms for a keystroke with its frame, for Ctrl+Space and for counting the find
//!   matches, 50 ms for the in-process part of the startup.
//! * Debug builds (plain `cargo test`) check the same scenarios with a factor of
//!   [`DEBUG_FACTOR`] on the targets, so that they only catch complexity regressions (an O(n)
//!   scan per keystroke costs seconds in a debug build) and never flake.
//! * `AFFE_PERF_FACTOR` (a number) overrides the factor, for shared CI machines
//!   (`AFFE_PERF_FACTOR=4` in release).
//!
//! The statistic checked is the 95th percentile of the samples. Every test prints its numbers
//! (`cargo test -- --nocapture` shows them).

#[path = "../benches/common/mod.rs"]
mod common;

use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use igel::{Key, KeyCode, TextBuffer};

use affe::completion::WordIndex;
use affe::find::{FindIndex, FindQuery};

use common::{LINES, Session, Stats, TempFile, gate_text};

/// The factor on the targets in a debug build.
const DEBUG_FACTOR: f64 = 50.0;

const KEYSTROKE: Duration = Duration::from_millis(5);
const COMPLETION: Duration = Duration::from_millis(5);
const FIND_COUNT: Duration = Duration::from_millis(5);
const FRAME: Duration = Duration::from_millis(5);
const STARTUP_IN_PROCESS: Duration = Duration::from_millis(50);

/// Samples per scenario.
const SAMPLES: usize = if cfg!(debug_assertions) { 15 } else { 100 };

fn factor() -> f64 {
    if let Some(value) = std::env::var("AFFE_PERF_FACTOR")
        .ok()
        .and_then(|v| v.parse::<f64>().ok())
        .filter(|f| *f > 0.0)
    {
        return value;
    }
    if cfg!(debug_assertions) {
        DEBUG_FACTOR
    } else {
        1.0
    }
}

fn text() -> &'static str {
    static TEXT: OnceLock<String> = OnceLock::new();
    TEXT.get_or_init(|| gate_text(LINES))
}

/// The gates measure latency: they run one at a time even though the test harness is parallel.
fn serial() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn check(name: &str, stats: &Stats, target: Duration) {
    let budget = target.mul_f64(factor());
    println!(
        "{name}: {stats}; p95 budget {:.1} ms (target {:.0} ms x {})",
        budget.as_secs_f64() * 1000.0,
        target.as_secs_f64() * 1000.0,
        factor()
    );
    assert!(
        stats.p95() <= budget,
        "{name}: p95 {:?} exceeds {budget:?} ({stats})",
        stats.p95()
    );
}

fn sample(mut one: impl FnMut() -> Duration) -> Stats {
    // Two unmeasured rounds (caches, lazily built state).
    one();
    one();
    Stats::new((0..SAMPLES).map(|_| one()).collect())
}

#[test]
fn the_generated_file_is_what_the_gates_claim() {
    let text = text();
    assert_eq!(text.split('\n').count(), LINES);
    assert!(
        (4_500_000..7_000_000).contains(&text.len()),
        "{}",
        text.len()
    );
}

#[test]
fn full_frame_at_the_top_and_at_the_end_of_the_file() {
    let _serial = serial();
    let mut session = Session::new(text());
    let top = sample(|| session.full_frame());
    check("frame/top", &top, FRAME);
    session.end_of_file();
    let end = sample(|| session.full_frame());
    check("frame/end", &end, FRAME);
}

#[test]
fn keystroke_to_render_at_the_end_of_the_file() {
    let _serial = serial();
    let mut session = Session::new(text());
    session.end_of_file();
    let stats = sample(|| session.keystroke());
    check("keystroke/end", &stats, KEYSTROKE);

    let mut session = Session::new(text());
    let stats = sample(|| session.keystroke());
    check("keystroke/top", &stats, KEYSTROKE);
}

#[test]
fn keystroke_to_render_at_the_end_with_git_marks() {
    let _serial = serial();
    let mut session = Session::new(text());
    session.add_git_marks(LINES);
    session.end_of_file();
    let stats = sample(|| session.keystroke());
    check("keystroke/end+git-marks", &stats, KEYSTROKE);
}

#[test]
fn keystroke_to_render_at_the_end_with_find_open() {
    let _serial = serial();
    let mut session = Session::new(text());
    // The toolbar shows "return" (50 000 matches); the editor has the focus.
    session.open_find_and_return_to_editor("return");
    session.end_of_file();
    let stats = sample(|| session.keystroke());
    check("keystroke/end+find-open", &stats, KEYSTROKE);
}

/// A keystroke in the find field: the whole query is scanned again.
#[test]
fn keystroke_in_the_find_field() {
    let _serial = serial();
    let mut session = Session::new(text());
    session.end_of_file();
    session.key(Key::ctrl(KeyCode::Char('f')));
    session.type_text("return");
    let mut typed = false;
    let stats = sample(|| {
        let key = if typed {
            Key::plain(KeyCode::Backspace)
        } else {
            Key::char('s')
        };
        typed = !typed;
        session.timed(key)
    });
    check("keystroke/find-field", &stats, KEYSTROKE);
}

/// With the highlighter attached (a worker thread, spans in the viewport, edits handed to the
/// worker). The worker needs the whole file to be highlighted before the end of the file has
/// exact spans, which takes far too long in a debug build: only release builds run this.
#[test]
fn keystroke_to_render_at_the_end_with_the_highlighter() {
    if cfg!(debug_assertions) {
        println!("skipped in a debug build (highlighting 100 000 lines unoptimised takes minutes)");
        return;
    }
    let _serial = serial();
    let mut session = Session::with_highlighter(text());
    session.end_of_file();
    assert!(
        session.wait_for_exact_highlight(Duration::from_secs(120)),
        "the worker did not produce exact spans for the end of the file"
    );
    let stats = sample(|| session.keystroke());
    check("keystroke/end+highlighter", &stats, KEYSTROKE);
}

#[test]
fn completion_at_the_end_of_the_file() {
    let _serial = serial();
    let mut session = Session::new(text());
    session.end_of_file();
    session.type_text("par");
    let space = Key::ctrl(KeyCode::Char(' '));
    // The first use builds the word index (not part of the latency of a Ctrl+Space).
    let started = Instant::now();
    session.key(space);
    println!(
        "completion/first use (builds the index): {:?}",
        started.elapsed()
    );
    session.key(Key::plain(KeyCode::Esc));
    let stats = sample(|| {
        let time = session.timed(space);
        session.key(Key::plain(KeyCode::Esc));
        time
    });
    check("completion/ctrl-space, 3-char prefix", &stats, COMPLETION);

    // The ranking alone.
    let buf = TextBuffer::new(text());
    let index = WordIndex::build(&buf);
    let stats = sample(|| {
        let start = Instant::now();
        std::hint::black_box(index.suggestions("par", ""));
        start.elapsed()
    });
    check("completion/suggestions, 3-char prefix", &stats, COMPLETION);
}

/// The scan for the matches of a common word on the first frame after an edit (the copies of the
/// text are stale then).
#[test]
fn find_match_count_after_an_edit() {
    let _serial = serial();
    for (name, match_case) in [("case-insensitive", false), ("match-case", true)] {
        let mut buf = TextBuffer::new(text());
        let mut index = FindIndex::new();
        let query = FindQuery::new("return", match_case);
        let mut typed = false;
        let stats = sample(|| {
            if typed {
                buf.delete_range(0..1);
            } else {
                buf.insert("x");
            }
            typed = !typed;
            let start = Instant::now();
            let count = index.count(&buf, &query);
            let elapsed = start.elapsed();
            // `return {a}  # return the Value ...`: twice on every fourth line.
            assert_eq!(count, LINES / 2);
            elapsed
        });
        check(&format!("find/cold count, {name}"), &stats, FIND_COUNT);
    }
}

/// The in-process part of the startup: read the file, build the buffer and the UI, draw the
/// first frame. (The process start and the terminal handshake are in `tests/startup.rs`.)
#[test]
fn startup_in_process() {
    let _serial = serial();
    let file = TempFile::new("startup.py", text());
    let stats = sample(|| {
        let start = Instant::now();
        let loaded = affe::file::read_file(&file.path).expect("the file is read");
        let mut session = Session::from_text(loaded);
        std::hint::black_box(&mut session);
        let elapsed = start.elapsed();
        drop(session);
        elapsed
    });
    check(
        "startup/in-process to first frame",
        &stats,
        STARTUP_IN_PROCESS,
    );
}
