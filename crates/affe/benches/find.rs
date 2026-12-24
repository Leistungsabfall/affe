//! Benchmarks of find on a 100 000-line, about 5 MB file (Task 17; the budget is 5 ms per
//! keystroke, Requirement 8.4).
//!
//! * `find_engine/*`: the search engine alone. `cold_*` is what the first frame after an edit
//!   costs while the find toolbar is shown: a new copy of the text (folded for case-insensitive
//!   search), a scan for every match and the count. `warm_new_query` is a keystroke in the find
//!   field (the copy of the text is cached, only the scan runs). `cache_hit` and `info_hit` are
//!   what every other frame costs. `move_next` is F3/Enter: a fresh `memmem` search from the
//!   cursor.
//! * `find_keystroke_to_render/*`: the whole application on a 200x60 screen, one key plus the
//!   frame it causes (and the diff into escape sequences): a character typed in the find field
//!   and one typed in the editor while the toolbar shows a query with many matches.

use std::time::{Duration, Instant};

use criterion::{Criterion, criterion_group, criterion_main};
use igel::widgets::MemoryClipboard;
use igel::{
    App, Buffer, ColorDepth, Event, Key, KeyCode, Modifiers, MouseButton, MouseEvent, MouseKind,
    RenderOptions, Renderer, TextBuffer,
};

use affe::app::{AffeApp, AppOptions};
use affe::clipboard::SharedClipboard;
use affe::find::{FindIndex, FindQuery, move_to_next_match};

const LINES: usize = 100_000;

/// `lines` lines of about 50 bytes: code-like text with a rare token (`item_N`) and common
/// words.
fn text(lines: usize) -> String {
    let mut text = String::with_capacity(lines * 52);
    for i in 0..lines {
        text.push_str(&format!(
            "def func_{i}(a, b):  # return the Value of item_{i} here\n"
        ));
    }
    text
}

fn engine_benches(c: &mut Criterion) {
    let text = text(LINES);
    println!("text: {} lines, {} bytes", LINES, text.len());
    let mut group = c.benchmark_group("find_engine");
    group.sample_size(30);
    group.measurement_time(Duration::from_secs(5));

    let queries = [
        ("rare", "item_77777"),
        ("common_word", "return"),
        ("one_letter", "e"),
    ];
    for (name, query) in queries {
        for (case, match_case) in [("insensitive", false), ("match_case", true)] {
            let query = FindQuery::new(query, match_case);
            group.bench_function(format!("cold_{name}_{case}"), |b| {
                let mut buf = TextBuffer::new(&text);
                let mut index = FindIndex::new();
                let mut typed = false;
                b.iter(|| {
                    // A new revision invalidates the copies of the text.
                    if typed {
                        buf.delete_range(0..1);
                    } else {
                        buf.insert("x");
                    }
                    typed = !typed;
                    index.count(&buf, &query)
                });
            });
        }
    }

    group.bench_function("warm_new_query", |b| {
        let buf = TextBuffer::new(&text);
        let mut index = FindIndex::new();
        let queries = [
            FindQuery::new("return", false),
            FindQuery::new("retur", false),
        ];
        index.count(&buf, &queries[0]);
        let mut i = 0;
        b.iter(|| {
            i += 1;
            index.count(&buf, &queries[i % 2])
        });
    });
    group.bench_function("cache_hit", |b| {
        let buf = TextBuffer::new(&text);
        let mut index = FindIndex::new();
        let query = FindQuery::new("return", false);
        index.count(&buf, &query);
        b.iter(|| index.matches(&buf, &query).count());
    });
    group.bench_function("info_hit", |b| {
        let mut buf = TextBuffer::new(&text);
        let mut index = FindIndex::new();
        let query = FindQuery::new("return", false);
        move_to_next_match(&mut index, &mut buf, &query, true, false);
        buf.set_cursor(buf.len_chars() / 2);
        move_to_next_match(&mut index, &mut buf, &query, true, false);
        b.iter(|| index.info(&buf, &query));
    });
    group.bench_function("move_next", |b| {
        let mut buf = TextBuffer::new(&text);
        let mut index = FindIndex::new();
        let query = FindQuery::new("return", false);
        b.iter(|| move_to_next_match(&mut index, &mut buf, &query, false, false));
    });
    group.finish();
}

struct Session {
    app: AffeApp,
    buffer: Buffer,
    renderer: Renderer,
    out: Vec<u8>,
    typed: bool,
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
            typed: false,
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

    fn click(&mut self, x: u16, y: u16) {
        for kind in [
            MouseKind::Down(MouseButton::Left),
            MouseKind::Up(MouseButton::Left),
        ] {
            self.app.handle_event(Event::Mouse(MouseEvent {
                kind,
                x,
                y,
                mods: Modifiers::NONE,
                time: Instant::now(),
            }));
            self.frame();
        }
    }

    /// One timed keystroke alternating a typed char and Backspace.
    fn keystroke(&mut self) -> Duration {
        let key = if self.typed {
            Key::plain(KeyCode::Backspace)
        } else {
            Key::char('x')
        };
        self.typed = !self.typed;
        let start = Instant::now();
        self.app.handle_event(Event::Key(key));
        self.frame();
        start.elapsed()
    }
}

fn keystroke_benches(c: &mut Criterion) {
    let text = text(LINES);
    let mut group = c.benchmark_group("find_keystroke_to_render");
    group.sample_size(30);
    group.measurement_time(Duration::from_secs(5));

    // Typing in the find field: the query "return" is there, the benchmark types and deletes an
    // "s" at its end ("returns" has no matches).
    let mut session = Session::new(&text);
    session.key(Key::ctrl(KeyCode::Char('f')));
    session.type_text("return");
    session.typed = false;
    group.bench_function("type_in_find_field", |b| {
        b.iter_custom(|n| {
            (0..n)
                .map(|_| {
                    let key = if session.typed {
                        Key::plain(KeyCode::Backspace)
                    } else {
                        Key::char('s')
                    };
                    session.typed = !session.typed;
                    let start = Instant::now();
                    session.app.handle_event(Event::Key(key));
                    session.frame();
                    start.elapsed()
                })
                .sum::<Duration>()
        });
    });

    // Typing in the editor while the toolbar shows the query "return" (100 000 matches).
    let mut session = Session::new(&text);
    session.key(Key::ctrl(KeyCode::Char('f')));
    session.type_text("return");
    session.click(3, 1); // focuses the editor
    session.click(10, 5);
    session.typed = false;
    group.bench_function("type_in_editor_with_find_open", |b| {
        b.iter_custom(|n| (0..n).map(|_| session.keystroke()).sum::<Duration>());
    });

    // F3 / Enter: the next match.
    let mut session = Session::new(&text);
    session.key(Key::ctrl(KeyCode::Char('f')));
    session.type_text("return");
    group.bench_function("find_next_enter", |b| {
        b.iter_custom(|n| {
            (0..n)
                .map(|_| {
                    let start = Instant::now();
                    session
                        .app
                        .handle_event(Event::Key(Key::plain(KeyCode::Enter)));
                    session.frame();
                    start.elapsed()
                })
                .sum::<Duration>()
        });
    });
    group.finish();
}

criterion_group!(benches, engine_benches, keystroke_benches);
criterion_main!(benches);
