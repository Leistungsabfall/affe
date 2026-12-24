//! The performance targets of Requirement 8 in one place, on a generated 100 000-line file
//! (`benches/common/mod.rs`). Run with `cargo bench -p affe --bench gates`.
//!
//! * `gate_frame/*`: a full 200x60 frame (render and diff into escape sequences, from scratch) at
//!   the top and at the end of the file.
//! * `gate_keystroke/*`: one key and the frame it causes at the end of the file: plain, with the
//!   git marks of a modified file, with the find toolbar open (50 000 matches), a char typed in the
//!   find field, and with the highlighter attached (the edit is handed to the worker thread,
//!   which runs concurrently; its replies are merged outside the measurement).
//! * `gate_completion/*`: Ctrl+Space after a 3-char prefix at the end of the file, and the
//!   first use, which builds the word index.
//! * `gate_find/*`: the scan for the matches of a common word on the first frame after an edit.
//! * `gate_startup/*`: the in-process part of the startup: read the file, build the buffer and the
//!   UI, draw the first frame. (The whole process: `tests/startup.rs`.)
//!
//! After each benchmark a `GATE` line compares the 95th percentile of its samples with the target
//! (criterion itself never fails). `tests/perf_gates.rs` runs the same scenarios as a test that
//! does fail.

#[path = "common/mod.rs"]
mod common;

use std::time::{Duration, Instant};

use criterion::measurement::WallTime;
use criterion::{BenchmarkGroup, Criterion, criterion_group, criterion_main};
use igel::{Key, KeyCode, TextBuffer};

use affe::find::{FindIndex, FindQuery};

use common::{LINES, Session, Stats, TempFile, gate_text};

const KEYSTROKE: Duration = Duration::from_millis(5);
const FRAME: Duration = Duration::from_millis(5);
const COMPLETION: Duration = Duration::from_millis(5);
const FIND_COUNT: Duration = Duration::from_millis(5);
const STARTUP: Duration = Duration::from_millis(50);

/// Benchmarks `one` (which returns the time of one run) and prints the verdict.
fn gate(
    group: &mut BenchmarkGroup<'_, WallTime>,
    name: &str,
    target: Option<Duration>,
    mut one: impl FnMut() -> Duration,
) {
    let mut samples = Vec::new();
    group.bench_function(name, |b| {
        b.iter_custom(|n| {
            (0..n)
                .map(|_| {
                    let time = one();
                    samples.push(time);
                    time
                })
                .sum::<Duration>()
        })
    });
    if samples.is_empty() {
        return;
    }
    let stats = Stats::new(samples);
    match target {
        Some(target) => println!(
            "GATE {name}: {stats}; target {} ms: {}",
            target.as_millis(),
            if stats.p95() <= target {
                "met"
            } else {
                "NOT MET"
            }
        ),
        None => println!("GATE {name}: {stats}; no target"),
    }
}

fn frame_benches(c: &mut Criterion) {
    let text = gate_text(LINES);
    println!("text: {LINES} lines, {} bytes", text.len());
    let mut group = c.benchmark_group("gate_frame");
    group.sample_size(50);
    group.measurement_time(Duration::from_secs(3));
    let mut session = Session::new(&text);
    gate(&mut group, "full_frame_top", Some(FRAME), || {
        session.full_frame()
    });
    session.end_of_file();
    gate(&mut group, "full_frame_end", Some(FRAME), || {
        session.full_frame()
    });
    group.finish();
}

fn keystroke_benches(c: &mut Criterion) {
    let text = gate_text(LINES);
    let mut group = c.benchmark_group("gate_keystroke");
    group.sample_size(50);
    group.measurement_time(Duration::from_secs(3));

    let mut session = Session::new(&text);
    session.end_of_file();
    gate(&mut group, "end_of_file", Some(KEYSTROKE), || {
        session.keystroke()
    });

    let mut session = Session::new(&text);
    session.add_git_marks(LINES);
    session.end_of_file();
    gate(&mut group, "end_of_file_git_marks", Some(KEYSTROKE), || {
        session.keystroke()
    });

    let mut session = Session::new(&text);
    session.open_find_and_return_to_editor("return");
    session.end_of_file();
    gate(&mut group, "end_of_file_find_open", Some(KEYSTROKE), || {
        session.keystroke()
    });

    let mut session = Session::new(&text);
    session.end_of_file();
    session.key(Key::ctrl(KeyCode::Char('f')));
    session.type_text("return");
    let mut typed = false;
    gate(&mut group, "find_field", Some(KEYSTROKE), || {
        let key = if typed {
            Key::plain(KeyCode::Backspace)
        } else {
            Key::char('s')
        };
        typed = !typed;
        session.timed(key)
    });

    let mut session = Session::with_highlighter(&text);
    session.end_of_file();
    assert!(
        session.wait_for_exact_highlight(Duration::from_secs(120)),
        "the worker produces exact spans for the end of the file"
    );
    gate(
        &mut group,
        "end_of_file_highlighter",
        Some(KEYSTROKE),
        || session.keystroke(),
    );
    group.finish();
}

fn completion_benches(c: &mut Criterion) {
    let text = gate_text(LINES);
    let mut group = c.benchmark_group("gate_completion");
    group.sample_size(50);
    group.measurement_time(Duration::from_secs(3));
    let space = Key::ctrl(KeyCode::Char(' '));

    let mut session = Session::new(&text);
    session.end_of_file();
    session.type_text("par");
    session.key(space);
    session.key(Key::plain(KeyCode::Esc));
    gate(
        &mut group,
        "ctrl_space_3_char_prefix",
        Some(COMPLETION),
        || {
            let time = session.timed(space);
            session.key(Key::plain(KeyCode::Esc));
            time
        },
    );

    // The first Ctrl+Space of a session builds the index of all words (no target in the spec).
    let buf = TextBuffer::new(&text);
    gate(&mut group, "first_use_builds_index", None, || {
        let start = Instant::now();
        std::hint::black_box(affe::completion::WordIndex::build(&buf));
        start.elapsed()
    });
    group.finish();
}

fn find_benches(c: &mut Criterion) {
    let text = gate_text(LINES);
    let mut group = c.benchmark_group("gate_find");
    group.sample_size(50);
    group.measurement_time(Duration::from_secs(3));
    for (name, match_case) in [
        ("cold_count_insensitive", false),
        ("cold_count_match_case", true),
    ] {
        let mut buf = TextBuffer::new(&text);
        let mut index = FindIndex::new();
        let query = FindQuery::new("return", match_case);
        let mut typed = false;
        gate(&mut group, name, Some(FIND_COUNT), || {
            // A new revision makes the copies of the text stale.
            if typed {
                buf.delete_range(0..1);
            } else {
                buf.insert("x");
            }
            typed = !typed;
            let start = Instant::now();
            std::hint::black_box(index.count(&buf, &query));
            start.elapsed()
        });
    }
    group.finish();
}

fn startup_benches(c: &mut Criterion) {
    let text = gate_text(LINES);
    let file = TempFile::new("startup.py", &text);
    let mut group = c.benchmark_group("gate_startup");
    group.sample_size(30);
    group.measurement_time(Duration::from_secs(3));
    gate(
        &mut group,
        "in_process_to_first_frame",
        Some(STARTUP),
        || {
            let start = Instant::now();
            let loaded = affe::file::read_file(&file.path).expect("the file is read");
            let session = Session::from_text(loaded);
            let elapsed = start.elapsed();
            drop(session);
            elapsed
        },
    );
    group.finish();
}

criterion_group!(
    benches,
    frame_benches,
    keystroke_benches,
    completion_benches,
    find_benches,
    startup_benches
);
criterion_main!(benches);
