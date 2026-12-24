//! Input generators and the scripted application session shared by the consolidated benchmark
//! (`benches/gates.rs`) and the asserting gate tests (`tests/perf_gates.rs`, `tests/startup.rs`,
//! which include this file with `#[path]`). Not production code: nothing here is in the `affe`
//! library.
//!
//! The generated file is Python-like text of 100 000 lines and 5 to 7 MB: function headers with
//! a pool of 50 000 distinct identifiers (word completion), common words (`return`, `value`) on
//! many lines (find), and strings and comments (the highlighter). It has no trailing newline, so
//! the last line is line 99 999, 31 lines after a highlighter checkpoint (the worst case for an
//! edit at the end of the file).

#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use igel::widgets::MemoryClipboard;
use igel::{
    App, Buffer, ColorDepth, Event, Key, KeyCode, Modifiers, MouseButton, MouseEvent, MouseKind,
    RenderOptions, Renderer,
};

use affe::app::{AffeApp, AppEvent, AppOptions};
use affe::clipboard::SharedClipboard;
use affe::git::{GitMarks, GitSnapshot, Mark};
use affe::highlight;

/// The size of the document of every gate.
pub const LINES: usize = 100_000;
/// The terminal size of the frame gates.
pub const COLS: u16 = 200;
pub const ROWS: u16 = 60;

/// `lines` lines of Python-like code (no trailing newline), about 55 bytes per line (a `return` in a quarter of the lines, twice per such line).
pub fn gate_text(lines: usize) -> String {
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
        if i > 0 {
            text.push('\n');
        }
        let (a, b, c) = (
            name(i.wrapping_mul(7919)),
            name(i.wrapping_mul(104_729) + 13),
            name(i),
        );
        match i % 4 {
            0 => text.push_str(&format!("def {a}(self, {b}):  # use {} here", name(i / 3))),
            1 => text.push_str(&format!("    {b} = \"value {i}\" + str({c})")),
            2 => text.push_str(&format!("    return {a}  # return the Value of item_{i}")),
            _ => text.push_str(&format!("    # compute {c} from {b}")),
        }
    }
    text
}

/// A file in a private temporary directory, removed on drop.
pub struct TempFile {
    dir: PathBuf,
    pub path: PathBuf,
}

impl TempFile {
    pub fn new(name: &str, text: &str) -> TempFile {
        let dir = std::env::temp_dir().join(format!("affe-perf-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a temporary directory");
        let path = dir.join(name);
        std::fs::write(&path, text).expect("the temporary file is written");
        TempFile { dir, path }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

pub fn options(text: &str) -> AppOptions {
    AppOptions {
        path: "big.py".into(),
        text: text.to_owned(),
        read_only: false,
        emoji: "x",
        clipboard: SharedClipboard::new(MemoryClipboard::new()),
    }
}

pub fn render_options() -> RenderOptions {
    RenderOptions::new(ColorDepth::TrueColor, false)
}

/// Timing statistics of a series of measurements.
pub struct Stats {
    sorted: Vec<Duration>,
}

impl Stats {
    pub fn new(mut samples: Vec<Duration>) -> Stats {
        assert!(!samples.is_empty());
        samples.sort();
        Stats { sorted: samples }
    }

    pub fn min(&self) -> Duration {
        self.sorted[0]
    }

    pub fn median(&self) -> Duration {
        self.sorted[self.sorted.len() / 2]
    }

    /// The 95th percentile.
    pub fn p95(&self) -> Duration {
        self.sorted[(self.sorted.len() * 95 / 100).min(self.sorted.len() - 1)]
    }

    pub fn max(&self) -> Duration {
        self.sorted[self.sorted.len() - 1]
    }
}

impl std::fmt::Display for Stats {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        write!(
            f,
            "min {:.3} ms, median {:.3} ms, p95 {:.3} ms, max {:.3} ms (n = {})",
            ms(self.min()),
            ms(self.median()),
            ms(self.p95()),
            ms(self.max()),
            self.sorted.len()
        )
    }
}

/// The whole application on a 200x60 screen, driven like the event loop does it: events, then a
/// frame (render into the cell buffer, diff into escape sequences, which are dropped).
pub struct Session {
    pub app: AffeApp,
    buffer: Buffer,
    renderer: Renderer,
    out: Vec<u8>,
    replies: Option<mpsc::Receiver<highlight::worker::HighlightReply>>,
    typed: bool,
}

impl Session {
    /// A session without a highlighter (the frames are plain).
    pub fn new(text: &str) -> Session {
        Session::from_text(text.to_owned())
    }

    /// Like [`Session::new`], moving the text in as `main` does.
    pub fn from_text(text: String) -> Session {
        let mut session = Session {
            app: AffeApp::new(AppOptions {
                text,
                ..options("")
            }),
            buffer: Buffer::new(COLS, ROWS),
            renderer: Renderer::new(render_options()),
            out: Vec::new(),
            replies: None,
            typed: false,
        };
        session.frame();
        session
    }

    /// A session with the highlighter thread attached. Its replies are collected on a channel and
    /// handed to the app by [`Session::deliver_highlights`], as the event loop would do.
    pub fn with_highlighter(text: &str) -> Session {
        let mut session = Session::new(text);
        let (tx, replies) = mpsc::channel();
        session
            .app
            .attach_highlighter(highlight::worker::spawn(move |reply| {
                tx.send(reply).is_ok()
            }));
        session.replies = Some(replies);
        session.frame();
        session
    }

    /// Hands the highlighter's replies that have arrived to the app. Returns whether the last
    /// one was exact for the viewport.
    pub fn deliver_highlights(&mut self) -> Option<bool> {
        let mut exact = None;
        while let Ok(reply) = self.replies.as_ref()?.try_recv() {
            exact = Some(reply.exact);
            self.app
                .handle_event(Event::User(AppEvent::Highlight(reply)));
        }
        exact
    }

    /// Waits until the worker has the viewport's spans exactly (at the end of the file this means
    /// that its pass has covered the whole file). Returns `false` on a timeout.
    pub fn wait_for_exact_highlight(&mut self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            let Some(replies) = self.replies.as_ref() else {
                return false;
            };
            let Ok(reply) = replies.recv_timeout(Duration::from_millis(50)) else {
                continue;
            };
            let exact = reply.exact;
            self.app
                .handle_event(Event::User(AppEvent::Highlight(reply)));
            self.frame();
            if exact {
                return true;
            }
        }
        false
    }

    pub fn frame(&mut self) {
        self.buffer.clear();
        let cursor = self.app.render(&mut self.buffer);
        self.renderer.render(&self.buffer, cursor, &mut self.out);
        self.out.clear();
    }

    /// A frame drawn from scratch: a new renderer, so that the diff writes the whole screen.
    pub fn full_frame(&mut self) -> Duration {
        self.renderer = Renderer::new(render_options());
        let start = Instant::now();
        self.frame();
        start.elapsed()
    }

    pub fn key(&mut self, key: Key) {
        self.app.handle_event(Event::Key(key));
        self.frame();
    }

    pub fn type_text(&mut self, text: &str) {
        for c in text.chars() {
            self.key(Key::char(c));
        }
    }

    pub fn click(&mut self, x: u16, y: u16) {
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

    pub fn end_of_file(&mut self) {
        self.key(Key::ctrl(KeyCode::End));
    }

    /// Opens the find toolbar with `query` typed, then focuses the editor again (a click into the
    /// text area).
    pub fn open_find_and_return_to_editor(&mut self, query: &str) {
        self.key(Key::ctrl(KeyCode::Char('f')));
        self.type_text(query);
        self.click(3, 1);
        self.click(10, 5);
    }

    /// One key and the frame it causes, timed. The highlighter's replies that have arrived are
    /// merged afterwards (not timed), like the loop delivers them between keys.
    pub fn timed(&mut self, key: Key) -> Duration {
        let start = Instant::now();
        self.app.handle_event(Event::Key(key));
        self.frame();
        let elapsed = start.elapsed();
        self.deliver_highlights();
        elapsed
    }

    /// One timed keystroke alternating a typed char and Backspace (the document stays the same).
    pub fn keystroke(&mut self) -> Duration {
        let key = if self.typed {
            Key::plain(KeyCode::Backspace)
        } else {
            Key::char('x')
        };
        self.typed = !self.typed;
        self.timed(key)
    }

    /// Puts git diff marks on every 100th line, as the background worker's snapshot does.
    pub fn add_git_marks(&mut self, lines: usize) {
        let marks = GitMarks::new(
            (0..lines / 100)
                .map(|i| (i * 100, Mark::Modified))
                .collect(),
        );
        self.app
            .handle_event(Event::User(AppEvent::GitInfo(GitSnapshot {
                revision: 0,
                marks,
                repo: None,
            })));
        self.frame();
    }
}
