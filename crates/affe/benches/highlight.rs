//! Benchmarks of the incremental highlighter and of the keystroke-to-render path on a
//! 100 000-line Python file (Requirement 8.2 and 8.4, Task 15). The input is generated here, not
//! committed.
//!
//! * `highlight_engine/*`: what the worker does for one keystroke. `edit_at_start` and
//!   `edit_at_end` type (and delete) a char at line 10 / at the end of the file, and measure
//!   `Engine::update` plus the exact spans of the visible viewport (the time until the worker
//!   can answer); the `+pass` variants also run the background pass until the checkpoints agree
//!   again (everything the keystroke costs the worker). `catch_up_100k_lines` is a full pass
//!   over the file from scratch.
//! * `keystroke_to_render/*`: what the UI thread does for one keystroke at line 10 or at the
//!   end of the file with highlighting active: handling the key, drawing the 200x60 screen with
//!   the cached spans, diffing it into escape sequences, and sending the update to the worker.
//!   The worker thread runs concurrently; its replies are merged between iterations, outside the
//!   measurement.

use std::sync::mpsc;
use std::time::{Duration, Instant};

use criterion::{Criterion, criterion_group, criterion_main};
use igel::widgets::MemoryClipboard;
use igel::{
    App, Buffer, ColorDepth, Event, Key, KeyCode, RenderOptions, Renderer, Rope, TextBuffer,
};

use affe::app::{AffeApp, AppEvent, AppOptions};
use affe::clipboard::SharedClipboard;
use affe::highlight;
use affe::highlight::assets::{syntaxes, theme as highlight_theme};
use affe::highlight::engine::{Budget, Engine};
use affe::highlight::mapping::select_syntax_for_text;

const LINES: usize = 100_000;

/// A Python file of `lines` lines: functions with comments and strings, and now and then a
/// class with a docstring (four lines each), followed by 31 more lines. The last line is then 31
/// lines after a checkpoint (checkpoints are on multiples of 32), the worst case for an edit at
/// the end of the file; with a round line count it would sit right on one and cost one line.
fn python_text(lines: usize) -> String {
    let mut text = String::with_capacity(lines * 32);
    for i in 0..lines / 4 {
        if i % 50 == 49 {
            text.push_str(&format!(
                "class Thing{i}(object):\n    \"\"\"Docstring of {i}.\"\"\"\n    def run(self, a, b):\n        return a + b  # sum {i}\n"
            ));
        } else {
            text.push_str(&format!(
                "def func_{i}(a, b):\n    # compute {i}\n    s = \"value {i}\" + str(a)\n    return s\n"
            ));
        }
    }
    for i in 0..31 {
        text.push_str(&format!("tail_{i} = {i}\n"));
    }
    text
}

struct Typist {
    buffer: TextBuffer,
    engine: Engine,
    seen: u64,
    viewport: std::ops::Range<usize>,
    typed: bool,
}

impl Typist {
    /// An engine that has caught up with the whole file, and a buffer with the cursor at `line`
    /// (`None`: the end of the file).
    fn new(text: &str, line: Option<usize>) -> Typist {
        let mut buffer = TextBuffer::new(text);
        let syntax = select_syntax_for_text(syntaxes(), "big.py", "");
        let mut engine = Engine::new(syntaxes(), highlight_theme(), syntax, buffer.rope().clone());
        engine.step(Budget::unlimited());
        assert!(!engine.has_pending());
        let count = buffer.line_count();
        let viewport = match line {
            Some(line) => {
                let at = buffer.line_col_to_char(line, 6);
                buffer.set_cursor(at);
                line.saturating_sub(10)..line + 50
            }
            None => {
                buffer.move_doc_end();
                count - 60..count
            }
        };
        let seen = buffer.revision();
        Typist {
            buffer,
            engine,
            seen,
            viewport,
            typed: false,
        }
    }

    /// Types a char, or deletes it again, and gives the engine the edit.
    fn keystroke(&mut self) {
        if self.typed {
            self.buffer.delete_backward(1);
        } else {
            self.buffer.type_char('x');
        }
        self.typed = !self.typed;
        let edits = self.buffer.edits_since(self.seen).ok();
        self.engine
            .update(self.buffer.rope().clone(), edits.as_deref());
        self.seen = self.buffer.revision();
    }
}

fn engine_benches(c: &mut Criterion) {
    let text = python_text(LINES);
    let mut group = c.benchmark_group("highlight_engine");
    group.sample_size(50);
    group.measurement_time(Duration::from_secs(5));

    for (name, line) in [("edit_at_start", Some(10)), ("edit_at_end", None)] {
        let mut typist = Typist::new(&text, line);
        group.bench_function(format!("{name}/viewport"), |b| {
            b.iter(|| {
                typist.keystroke();
                typist
                    .engine
                    .highlight_range(typist.viewport.start, typist.viewport.end)
            });
        });
        let mut typist = Typist::new(&text, line);
        group.bench_function(format!("{name}/viewport+pass"), |b| {
            b.iter(|| {
                typist.keystroke();
                let result = typist
                    .engine
                    .highlight_range(typist.viewport.start, typist.viewport.end);
                typist.engine.step(Budget::unlimited());
                result
            });
        });
    }

    group.sample_size(10);
    group.measurement_time(Duration::from_secs(20));
    group.bench_function("catch_up_100k_lines", |b| {
        let rope = Rope::from_str(&text);
        let syntax = select_syntax_for_text(syntaxes(), "big.py", "");
        b.iter(|| {
            let mut engine = Engine::new(syntaxes(), highlight_theme(), syntax, rope.clone());
            engine.step(Budget::unlimited());
            engine.lines_parsed()
        });
    });
    group.finish();
}

/// The application on a 200x60 screen with the worker attached and everything highlighted.
struct Session {
    app: AffeApp,
    buffer: Buffer,
    renderer: Renderer,
    out: Vec<u8>,
    replies: mpsc::Receiver<highlight::worker::HighlightReply>,
    typed: bool,
}

impl Session {
    fn new(text: &str, at_end: bool) -> Session {
        let mut app = AffeApp::new(AppOptions {
            path: "big.py".into(),
            text: text.to_owned(),
            read_only: false,
            emoji: "x",
            clipboard: SharedClipboard::new(MemoryClipboard::new()),
        });
        let (tx, replies) = mpsc::channel();
        app.attach_highlighter(highlight::worker::spawn(move |reply| {
            tx.send(reply).is_ok()
        }));
        let mut session = Session {
            app,
            buffer: Buffer::new(200, 60),
            renderer: Renderer::new(RenderOptions::new(ColorDepth::TrueColor, false)),
            out: Vec::new(),
            replies,
            typed: false,
        };
        session.frame();
        if at_end {
            session.key(Key::ctrl(KeyCode::End));
        } else {
            for _ in 0..10 {
                session.key(Key::plain(KeyCode::Down));
            }
        }
        session.frame();
        // Wait until the worker has the visible lines exactly (for the end of the file this means
        // that its pass has covered the whole file).
        let deadline = Instant::now() + Duration::from_secs(120);
        let mut exact = false;
        while !exact {
            let reply = session
                .replies
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .expect("the worker produces exact spans for the viewport");
            exact = reply.exact;
            session
                .app
                .handle_event(Event::User(AppEvent::Highlight(reply)));
            session.frame();
        }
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

    /// One timed keystroke: handle the key and produce the frame's bytes.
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
        let elapsed = start.elapsed();
        // The worker's answers, as the event loop would deliver them (not timed).
        while let Ok(reply) = self.replies.try_recv() {
            self.app
                .handle_event(Event::User(AppEvent::Highlight(reply)));
        }
        elapsed
    }
}

fn keystroke_benches(c: &mut Criterion) {
    let text = python_text(LINES);
    let mut group = c.benchmark_group("keystroke_to_render");
    group.sample_size(50);
    group.measurement_time(Duration::from_secs(5));
    for (name, at_end) in [("edit_at_start", false), ("edit_at_end", true)] {
        let mut session = Session::new(&text, at_end);
        group.bench_function(name, |b| {
            b.iter_custom(|iterations| {
                (0..iterations)
                    .map(|_| session.keystroke())
                    .sum::<Duration>()
            });
        });
    }
    group.finish();
}

criterion_group!(benches, engine_benches, keystroke_benches);
criterion_main!(benches);
