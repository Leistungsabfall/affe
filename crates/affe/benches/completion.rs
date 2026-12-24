//! Benchmarks of word completion on a 100 000-line file with about 50 000 distinct words (Task 18;
//! the budget is 5 ms for the suggestions, Requirement 8.4).
//!
//! * `completion_index/*`: `cold_build` is the first Ctrl+Space (all words counted and sorted),
//!   `one_char_edit` and `new_line_edit` the upkeep after a typed char / an Enter in the middle of
//!   the document (the lines the edit log names are read, nothing else).
//! * `completion_suggestions/*`: the ranking and the allocation of the suggestions for prefixes of
//!   0 to 7 chars, the work of one Ctrl+Space or typed char while the completion is active.
//!   The empty prefix proposes all 50 000 words.
//! * `completion_keystroke_to_render/*`: the whole application on a 200x60 screen, one key plus the
//!   frame it causes (popup items copied into the `ListPopup`, layout, diff into escape
//!   sequences): Ctrl+Space with a 3-char prefix and with an empty one, a char typed while the
//!   completion is active, and Tab through the suggestions.

use std::time::{Duration, Instant};

use criterion::{Criterion, criterion_group, criterion_main};
use igel::widgets::MemoryClipboard;
use igel::{App, Buffer, ColorDepth, Event, Key, KeyCode, RenderOptions, Renderer, TextBuffer};

use affe::app::{AffeApp, AppOptions};
use affe::clipboard::SharedClipboard;
use affe::completion::WordIndex;

const LINES: usize = 100_000;

/// `lines` lines of Python-like code with about `lines / 2` distinct identifiers (the generator of
/// the unit test in `completion/tests.rs`).
fn source(lines: usize) -> String {
    const VOCAB: [&str; 64] = [
        "parse", "token", "buffer", "stream", "handler", "config", "index", "value", "string",
        "result", "error", "client", "server", "request", "response", "session", "cache", "queue",
        "worker", "thread", "render", "layout", "widget", "style", "color", "theme", "event",
        "mouse", "key", "focus", "scroll", "select", "cursor", "insert", "delete", "update",
        "commit", "branch", "merge", "stash", "remote", "local", "path", "file", "line", "word",
        "match", "query", "filter", "sort", "group", "merge2", "split", "join", "slice", "range",
        "count", "total", "limit", "offset", "start", "stop", "reset", "flush",
    ];
    let pool = (lines / 2).max(1);
    let name = |k: usize| {
        let k = k % pool;
        format!(
            "{}_{}_{}",
            VOCAB[k % 64],
            VOCAB[(k / 64) % 64],
            VOCAB[(k / 4096) % 64]
        )
    };
    let mut text = String::with_capacity(lines * 64);
    for i in 0..lines {
        text.push_str(&format!(
            "    def {}(self, {}, {}):  # use {} here\n",
            name(i.wrapping_mul(7919)),
            name(i.wrapping_mul(104_729) + 13),
            name(i),
            name(i / 3)
        ));
    }
    text
}

fn index_benches(c: &mut Criterion) {
    let text = source(LINES);
    println!("text: {} lines, {} bytes", LINES, text.len());
    let mut group = c.benchmark_group("completion_index");
    group.sample_size(10);
    group.measurement_time(Duration::from_secs(5));

    let buf = TextBuffer::new(&text);
    group.bench_function("cold_build", |b| b.iter(|| WordIndex::build(&buf)));
    println!("distinct words: {}", WordIndex::build(&buf).len());

    group.sample_size(50);
    for (name, middle) in [("one_char_edit", "x"), ("new_line_edit", "\n")] {
        group.bench_function(name, |b| {
            let mut buf = TextBuffer::new(&text);
            let mut index = WordIndex::build(&buf);
            buf.set_cursor(buf.line_start(50_000) + 10);
            let mut inserted = false;
            b.iter(|| {
                // Insert, then take it out again, so that the document stays the same.
                if inserted {
                    buf.delete_backward(1);
                } else {
                    buf.insert(middle);
                }
                inserted = !inserted;
                index.sync(&buf)
            });
        });
    }
    group.finish();
}

fn suggestion_benches(c: &mut Criterion) {
    let text = source(LINES);
    let buf = TextBuffer::new(&text);
    let index = WordIndex::build(&buf);
    let mut group = c.benchmark_group("completion_suggestions");
    group.sample_size(50);
    group.measurement_time(Duration::from_secs(5));
    for prefix in ["", "p", "par", "parse_t", "zzzz"] {
        let count = index.suggestions(prefix, "").len();
        println!("prefix {prefix:?}: {count} suggestions");
        group.bench_function(format!("prefix_{}_chars", prefix.len()), |b| {
            b.iter(|| index.suggestions(prefix, ""))
        });
    }
    group.finish();
}

struct Session {
    app: AffeApp,
    buffer: Buffer,
    renderer: Renderer,
    out: Vec<u8>,
}

impl Session {
    fn new(text: &str) -> Session {
        let app = AffeApp::new(AppOptions {
            path: "big.py".into(),
            text: text.to_owned(),
            read_only: false,
            emoji: "x",
            clipboard: SharedClipboard::new(MemoryClipboard::new()),
        });
        let mut session = Session {
            app,
            buffer: Buffer::new(200, 60),
            renderer: Renderer::new(RenderOptions::new(ColorDepth::TrueColor, false)),
            out: Vec::new(),
        };
        session.frame();
        session
    }

    fn frame(&mut self) {
        self.buffer.clear();
        let cursor = self.app.render(&mut self.buffer);
        self.renderer.render(&self.buffer, cursor, &mut self.out);
        self.out.clear();
    }

    fn key(&mut self, key: Key) {
        self.app.handle_event(Event::Key(key));
        self.frame();
    }

    fn type_text(&mut self, text: &str) {
        for c in text.chars() {
            self.key(Key::char(c));
        }
    }

    /// One timed key and the frame it causes.
    fn timed(&mut self, key: Key) -> Duration {
        let start = Instant::now();
        self.app.handle_event(Event::Key(key));
        self.frame();
        start.elapsed()
    }
}

fn keystroke_benches(c: &mut Criterion) {
    let text = source(LINES);
    let mut group = c.benchmark_group("completion_keystroke_to_render");
    group.sample_size(30);
    group.measurement_time(Duration::from_secs(5));
    let space = Key::ctrl(KeyCode::Char(' '));

    // Ctrl+Space after "par" on a new last line (the index exists, the first use built it).
    let mut session = Session::new(&text);
    session.key(Key::ctrl(KeyCode::End));
    session.type_text("par");
    session.key(space);
    session.key(Key::plain(KeyCode::Esc));
    group.bench_function("ctrl_space_3_char_prefix", |b| {
        b.iter_custom(|n| {
            (0..n)
                .map(|_| {
                    let time = session.timed(space);
                    session.key(Key::plain(KeyCode::Esc));
                    time
                })
                .sum::<Duration>()
        });
    });

    // Ctrl+Space with an empty prefix: all 50 000 words in the popup.
    let mut session = Session::new(&text);
    session.key(Key::ctrl(KeyCode::End));
    session.key(space);
    session.key(Key::plain(KeyCode::Esc));
    group.bench_function("ctrl_space_empty_prefix", |b| {
        b.iter_custom(|n| {
            (0..n)
                .map(|_| {
                    let time = session.timed(space);
                    session.key(Key::plain(KeyCode::Esc));
                    time
                })
                .sum::<Duration>()
        });
    });

    // A char typed while the completion is active, then deleted again (not timed).
    let mut session = Session::new(&text);
    session.key(Key::ctrl(KeyCode::End));
    session.type_text("p");
    session.key(space);
    group.bench_function("type_char_while_active_1_char_prefix", |b| {
        b.iter_custom(|n| {
            (0..n)
                .map(|_| {
                    let time = session.timed(Key::char('a'));
                    session.key(Key::plain(KeyCode::Backspace));
                    time
                })
                .sum::<Duration>()
        });
    });

    // Tab through the suggestions of "par".
    let mut session = Session::new(&text);
    session.key(Key::ctrl(KeyCode::End));
    session.type_text("par");
    session.key(space);
    group.bench_function("tab_next_suggestion", |b| {
        b.iter_custom(|n| {
            (0..n)
                .map(|_| session.timed(Key::plain(KeyCode::Tab)))
                .sum::<Duration>()
        });
    });
    group.finish();
}

criterion_group!(
    benches,
    index_benches,
    suggestion_benches,
    keystroke_benches
);
criterion_main!(benches);
