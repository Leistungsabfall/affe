//! The highlighter worker: a thread that owns the [`Engine`], the syntax set and the theme, and
//! talks to the UI over channels (design: "Threads and data flow").
//!
//! # Protocol
//!
//! The UI sends [`Request`]s over a `std::sync::mpsc` channel through a [`HighlightClient`]; the
//! worker answers with [`HighlightReply`]s handed to a sink function (in the application, a
//! closure that posts them to the event loop with `AppHandle::post_user_event`, which also wakes
//! the loop and redraws). Neither side ever waits for the other: the UI's `send` does not block,
//! and the worker only blocks on its own inbox when it has nothing to do.
//!
//! * [`Request::Detect`]: select the syntax (see [`detect`](super::detect)). Sent on load, on save
//!   and when the file name or the first line changed.
//! * [`Request::Update`]: the current text (a rope clone, O(1)), the edits since the previous
//!   update (`None` when the UI could not tell them), and the lines to highlight first.
//! * [`Request::Shutdown`], or dropping the client: the thread ends.
//!
//! # Priorities
//!
//! 1. Everything queued in the inbox is handled before anything is computed, and the *newest*
//!    state wins: if several updates are queued, only one reply is made, for the last revision
//!    (the edits of all of them are still applied in order). Replies for older revisions are
//!    never computed, so they cannot arrive late.
//! 2. The reply covers the requested viewport, exact if possible, else approximate (see the
//!    [engine](super::engine) docs).
//! 3. Only when the inbox is empty does the worker extend the exact region towards the end of the
//!    file, in slices of [`SLICE`] (2 ms), looking at the inbox between slices: a keystroke waits
//!    for at most one slice. When the exact region reaches an approximated viewport the worker
//!    sends the exact spans on its own.
//! 4. When there is nothing left to extend the thread sleeps in `recv` (no idle CPU).
//!
//! The UI discards or adapts replies that are older than what it has (see
//! [`HighlightCache`](crate::editor::highlight::HighlightCache)).
//!
//! # Loading
//!
//! The syntax set and the theme are loaded by the first thing the thread does, in parallel with
//! the UI's first, unhighlighted frame.

use std::ops::Range;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use igel::{EditLogEntry, Rope, Style};
use syntect::highlighting::Theme;
use syntect::parsing::SyntaxSet;

use super::assets;
use super::detect::{self, DetectRequest};
use super::engine::{Budget, Engine};
use super::spans::LineSpans;

/// How long the background pass runs before it looks at the inbox again.
pub const SLICE: Duration = Duration::from_millis(2);

/// The text and viewport to highlight.
#[derive(Debug, Clone)]
pub struct UpdateRequest {
    /// The buffer revision of `rope`.
    pub revision: u64,
    /// The text (a cheap clone of the buffer's rope).
    pub rope: Rope,
    /// The changes since the text of the previous update, oldest first; `None` if unknown (the
    /// first update, or the edit log was truncated): everything is then parsed again lazily.
    pub edits: Option<Vec<EditLogEntry>>,
    /// The lines to highlight first (clamped to the document by the engine).
    pub viewport: Range<usize>,
}

/// What the UI asks the worker.
#[derive(Debug)]
pub enum Request {
    /// Select the syntax of the file.
    Detect(DetectRequest),
    /// Highlight the viewport of the new text.
    Update(Box<UpdateRequest>),
    /// Stop the thread.
    Shutdown,
}

/// The spans of a range of lines.
#[derive(Debug, Clone)]
pub struct HighlightReply {
    /// Counts syntax changes (a new syntax makes everything older obsolete).
    pub epoch: u64,
    /// The buffer revision the lines belong to.
    pub revision: u64,
    /// The first line of `lines`.
    pub first_line: usize,
    /// The spans of each line.
    pub lines: Vec<LineSpans>,
    /// `false` if some lines are approximations.
    pub exact: bool,
    /// The styles the spans refer to, by id.
    pub styles: Arc<[Style]>,
}

/// The sending end of the worker's inbox.
#[derive(Debug)]
pub struct HighlightClient {
    tx: Sender<Request>,
}

impl HighlightClient {
    /// Queues a request. Never blocks. Returns `false` if the worker is gone.
    pub fn send(&self, request: Request) -> bool {
        self.tx.send(request).is_ok()
    }
}

#[cfg(test)]
impl HighlightClient {
    /// A client that sends to `tx`, so that a test can look at the requests.
    pub fn from_sender(tx: Sender<Request>) -> HighlightClient {
        HighlightClient { tx }
    }
}

impl Drop for HighlightClient {
    fn drop(&mut self) {
        // Dropping the sender ends the thread, too; the message makes it prompt even if the
        // worker is in the middle of a slice.
        let _ = self.tx.send(Request::Shutdown);
    }
}

/// Starts the worker thread. `sink` receives the replies and returns `false` when nobody listens
/// any more, which ends the thread. The thread is detached: the process need not wait for it.
pub fn spawn(sink: impl FnMut(HighlightReply) -> bool + Send + 'static) -> HighlightClient {
    spawn_joinable(sink).0
}

/// [`spawn`], also returning the thread handle (for tests).
pub fn spawn_joinable(
    sink: impl FnMut(HighlightReply) -> bool + Send + 'static,
) -> (HighlightClient, JoinHandle<()>) {
    let (tx, rx) = mpsc::channel();
    let handle = thread::Builder::new()
        .name("highlighter".to_owned())
        .spawn(move || run(&rx, sink))
        .expect("the highlighter thread can be started");
    (HighlightClient { tx }, handle)
}

/// The body of the thread.
fn run(rx: &Receiver<Request>, mut sink: impl FnMut(HighlightReply) -> bool) {
    let mut core = WorkerCore::new(assets::syntaxes(), assets::theme());
    loop {
        let request = if core.has_background_work() {
            match rx.try_recv() {
                Ok(request) => Some(request),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => return,
            }
        } else {
            match rx.recv() {
                Ok(request) => Some(request),
                Err(_) => return,
            }
        };
        let reply = match request {
            Some(request) => {
                if core.handle(request) == Flow::Stop {
                    return;
                }
                // Everything that is queued is handled before anything is computed.
                while let Ok(next) = rx.try_recv() {
                    if core.handle(next) == Flow::Stop {
                        return;
                    }
                }
                core.reply()
            }
            None => core.background(Budget::time(SLICE)),
        };
        if let Some(reply) = reply
            && !sink(reply)
        {
            return;
        }
    }
}

/// Whether the worker goes on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flow {
    Continue,
    Stop,
}

/// The worker's logic without the thread: requests go in through [`handle`](Self::handle),
/// replies come out of [`reply`](Self::reply) and [`background`](Self::background). The tests
/// drive it step by step.
pub struct WorkerCore {
    set: &'static SyntaxSet,
    theme: &'static Theme,
    engine: Option<Engine>,
    /// The result of the last INI scan (see [`detect::select`]).
    last_ini: bool,
    epoch: u64,
    revision: u64,
    viewport: Range<usize>,
    /// Whether an update arrived (before that there is nothing to answer).
    seen_update: bool,
    /// A reply for the current state has not been made yet.
    owes_reply: bool,
    /// Whether the last reply was exact.
    viewport_exact: bool,
    /// The last attempt to improve an approximate reply did not get exact lines; do not try
    /// again before the next update.
    stuck: bool,
}

impl WorkerCore {
    /// A worker core using `set` and `theme`.
    pub fn new(set: &'static SyntaxSet, theme: &'static Theme) -> WorkerCore {
        WorkerCore {
            set,
            theme,
            engine: None,
            last_ini: false,
            epoch: 0,
            revision: 0,
            viewport: 0..0,
            seen_update: false,
            owes_reply: false,
            viewport_exact: true,
            stuck: false,
        }
    }

    fn engine(&mut self) -> &mut Engine {
        self.engine.get_or_insert_with(|| {
            Engine::new(
                self.set,
                self.theme,
                self.set.find_syntax_plain_text(),
                Rope::new(),
            )
        })
    }

    /// Applies a request.
    pub fn handle(&mut self, request: Request) -> Flow {
        match request {
            Request::Shutdown => return Flow::Stop,
            Request::Detect(request) => {
                let syntax = detect::select(self.set, &request, &mut self.last_ini);
                let changed = match &mut self.engine {
                    None => {
                        self.engine = Some(Engine::new(self.set, self.theme, syntax, Rope::new()));
                        true
                    }
                    Some(engine) => engine.set_syntax(syntax),
                };
                if changed {
                    self.epoch += 1;
                    self.owes_reply = self.seen_update;
                    self.stuck = false;
                }
            }
            Request::Update(update) => {
                let UpdateRequest {
                    revision,
                    rope,
                    edits,
                    viewport,
                } = *update;
                self.engine().update(rope, edits.as_deref());
                self.revision = revision;
                self.viewport = viewport;
                self.seen_update = true;
                self.owes_reply = true;
                self.stuck = false;
            }
        }
        Flow::Continue
    }

    /// The reply for the newest state, if one is owed.
    pub fn reply(&mut self) -> Option<HighlightReply> {
        if !self.owes_reply {
            return None;
        }
        self.owes_reply = false;
        let (epoch, revision, viewport) = (self.epoch, self.revision, self.viewport.clone());
        let engine = self.engine.as_mut()?;
        let result = engine.highlight_range(viewport.start, viewport.end);
        self.viewport_exact = result.exact;
        Some(HighlightReply {
            epoch,
            revision,
            first_line: result.first_line,
            lines: result.lines,
            exact: result.exact,
            styles: engine.styles(),
        })
    }

    /// `true` while the engine has more to extend (and nobody has to be answered first).
    pub fn has_background_work(&self) -> bool {
        self.owes_reply || self.engine.as_ref().is_some_and(Engine::has_pending)
    }

    /// Runs one slice of the background pass. Returns a reply if the viewport, which was
    /// approximate, can now be given exactly.
    pub fn background(&mut self, budget: Budget) -> Option<HighlightReply> {
        if self.owes_reply {
            return self.reply();
        }
        let first = self.viewport.start;
        let engine = self.engine.as_mut()?;
        engine.step(budget);
        if !self.viewport_exact && !self.stuck && engine.can_be_exact(first) {
            self.owes_reply = true;
            let reply = self.reply();
            // Lines of a tall viewport beyond the exact region stay approximate for a while;
            // do not recompute the whole viewport after every slice because of them.
            self.stuck = !self.viewport_exact;
            return reply;
        }
        None
    }

    /// The number of lines the engine has parsed (for tests).
    #[cfg(test)]
    pub fn lines_parsed(&self) -> u64 {
        self.engine.as_ref().map_or(0, Engine::lines_parsed)
    }
}

#[cfg(test)]
mod tests;
