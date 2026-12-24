//! Benchmarks of the git diff marks on a 100 000-line, about 5 MB file (Task 21). The diff runs on
//! the background worker, never on the UI thread, but it should still be quick.
//!
//! * `git_diff/*`: the index version against the text of the editor ([`affe::git::diff::marks`]):
//!   a handful of edited lines, one inserted line, a block of 1 000 added lines, and every line
//!   changed (the worst case, cut short by the deadline of one second).
//! * `git_ui/*`: what the UI thread pays: publishing the text to the worker (a rope clone and a
//!   lock), moving 1 000 marks along with an edit, and a whole keystroke (key, frame, and the diff
//!   of the frame into escape sequences) with 1 000 marks on the screen's document.

use std::time::{Duration, Instant};

use criterion::{Criterion, criterion_group, criterion_main};
use igel::widgets::MemoryClipboard;
use igel::{
    App, Buffer, ColorDepth, Event, Key, KeyCode, RenderOptions, Renderer, Rope, TextBuffer,
};

use affe::app::{AffeApp, AppEvent, AppOptions};
use affe::background::Shared;
use affe::clipboard::SharedClipboard;
use affe::git::{GitMarks, GitSnapshot, Mark, diff};

const LINES: usize = 100_000;

fn text(lines: usize) -> String {
    let mut text = String::with_capacity(lines * 52);
    for i in 0..lines {
        text.push_str(&format!(
            "def func_{i}(a, b):  # return the Value of item_{i} here\n"
        ));
    }
    text
}

/// `text` with every `every`th line changed.
fn edited(text: &str, every: usize) -> String {
    text.lines()
        .enumerate()
        .map(|(i, line)| {
            if i % every == 0 {
                format!("{line} # changed\n")
            } else {
                format!("{line}\n")
            }
        })
        .collect()
}

fn diff_benches(c: &mut Criterion) {
    let old = text(LINES);
    println!("text: {} lines, {} bytes", LINES, old.len());
    let mut group = c.benchmark_group("git_diff");
    group.sample_size(20);
    group.measurement_time(Duration::from_secs(5));

    let few = edited(&old, LINES / 20);
    group.bench_function("5000_changed_lines", |b| {
        b.iter(|| diff::marks(old.as_bytes(), few.as_bytes()))
    });

    let rare = edited(&old, LINES / 10);
    group.bench_function("10000_changed_lines", |b| {
        b.iter(|| diff::marks(old.as_bytes(), rare.as_bytes()))
    });

    let mut one = old.clone();
    let middle = one.find("def func_50000(").unwrap();
    one.insert_str(middle, "inserted line\n");
    group.bench_function("one_inserted_line", |b| {
        b.iter(|| diff::marks(old.as_bytes(), one.as_bytes()))
    });

    let mut block = old.clone();
    let middle = block.find("def func_70000(").unwrap();
    block.insert_str(middle, &"added\n".repeat(1000));
    group.bench_function("block_of_1000_added_lines", |b| {
        b.iter(|| diff::marks(old.as_bytes(), block.as_bytes()))
    });

    group.bench_function("identical_text", |b| {
        b.iter(|| diff::marks(old.as_bytes(), old.as_bytes()))
    });

    // Nothing in common: Myers' worst case, cut short by the deadline.
    let all: String = (0..LINES)
        .map(|i| format!("totally different {i}\n"))
        .collect();
    group.bench_function("every_line_changed", |b| {
        b.iter(|| diff::marks(old.as_bytes(), all.as_bytes()))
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

fn ui_benches(c: &mut Criterion) {
    let text = text(LINES);
    let mut group = c.benchmark_group("git_ui");
    group.sample_size(30);
    group.measurement_time(Duration::from_secs(5));

    let rope = Rope::from_str(&text);
    let shared = Shared::new(rope.clone());
    let mut revision = 0;
    group.bench_function("publish_text", |b| {
        b.iter(|| {
            revision += 1;
            shared.set_text(rope.clone(), revision);
        })
    });

    // 1 000 marks, an edit that adds a line above all of them.
    let mut buffer = TextBuffer::new(&text);
    let before = buffer.revision();
    buffer.set_cursor(0);
    buffer.insert("a new line\n");
    let edits = buffer.edits_since(before).unwrap();
    let marks = GitMarks::new((0..1000).map(|i| (i * 100, Mark::Modified)).collect());
    group.bench_function("move_1000_marks_over_one_edit", |b| {
        b.iter(|| marks.moved(&edits))
    });

    // A whole keystroke on a document with 1 000 marks (every 100th line modified).
    let mut session = Session::new(&text);
    let snapshot = GitSnapshot {
        revision: 0,
        marks: marks.clone(),
        repo: None,
    };
    session
        .app
        .handle_event(Event::User(AppEvent::GitInfo(snapshot)));
    session.frame();
    group.bench_function("keystroke_to_render_with_1000_marks", |b| {
        b.iter_custom(|n| (0..n).map(|_| session.keystroke()).sum::<Duration>());
    });
    let mut plain = Session::new(&text);
    group.bench_function("keystroke_to_render_without_marks", |b| {
        b.iter_custom(|n| (0..n).map(|_| plain.keystroke()).sum::<Duration>());
    });
    group.finish();
}

criterion_group!(benches, diff_benches, ui_benches);
criterion_main!(benches);
