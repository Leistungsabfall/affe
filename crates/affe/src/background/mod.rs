//! The background worker (Requirement 38; the Python `AutoUpdateThread`): a thread that wakes
//! once per tick, runs a list of [`Task`]s and posts an [`AppEvent`] to the UI only when a task
//! found something that changed.
//!
//! ```text
//!   UI thread ──publishes──► Shared (atomics + one Mutex<Rope>) ◄──reads── worker thread
//!       ▲                                                                      │
//!       └────────────────── AppEvent via AppHandle::post_user_event ◄──────────┘
//! ```
//!
//! # The tick
//!
//! The thread is named `background`. It runs every task, then sleeps on a [`Condvar`] for the
//! tick (1 s, [`TICK`]) with `wait_timeout_while`: the sleep ends at once when
//! [`BackgroundWorker::shutdown`] sets the stop flag and notifies, so quitting never waits for a
//! tick. There is no polling loop; between ticks the thread is blocked in the kernel (idle CPU
//! ~0, Requirement 8.3), and a tick whose tasks find nothing posts nothing, so the UI thread
//! stays asleep, too. (The Python thread slept 10 x 0.1 s and polled `exit_request`.)
//!
//! # What the UI shares with the worker
//!
//! [`Shared`] is the whole interface, owned by an `Arc` that the app, the editor and the worker
//! hold. The UI never blocks on the worker, and each update costs O(1):
//!
//! | what | how | who writes |
//! |---|---|---|
//! | the saved text (the Python `Globals.saved_text`) | a [`Rope`] clone (O(1), structural sharing) in a `Mutex`, plus a *generation* counter that increases with every change | editor: save, external change, reload |
//! | the current text and its buffer revision (what the git task diffs against the index) | a [`Rope`] clone (O(1)) with the revision in a `Mutex`; the editor replaces it after a frame in which the revision changed | editor: after drawing |
//! | `save_in_progress` | `AtomicBool` | editor: set around the write of a save |
//! | `editor_focused` (the Python `is_text_field_focused`) | `AtomicBool` | app: after every event, true while the editor has the focus and no dialog or menu is open |
//! | `git_blame_active` (the Python `Globals.git_blame_active`) | `AtomicBool` | editor: Ctrl+B and Esc |
//!
//! The worker never changes UI state. Where Python's task assigned `Globals.saved_text`, the
//! Rust task posts an event and the UI assigns it ([`crate::app`]). The *generation* ties the two
//! together: an event carries the generation of the saved text it was computed against, and the UI
//! drops it if the saved text moved on meanwhile (say a save finished while the file was being
//! read), which could otherwise report affe's own write as an external change.
//!
//! # Adding a task (the extension point for git, Tasks 21 and 22)
//!
//! Implement [`Task`] (it owns its per-task state, such as a stat cache or a fingerprint), add
//! an [`AppEvent`] variant for its result, and pass the task to [`spawn`] in `main.rs`, in the
//! order the Python loop ran them (external changes, git revert result, git info, git blame).
//! A task gets a [`TaskContext`]: the shared state, the time of the tick (injected, so tests need
//! not sleep) and `post`. Tasks run one after the other on the one thread, so a slow task delays
//! the others, never the UI. A task that waits for something long (a subprocess) should look at
//! [`TaskContext::stopping`] to give up when the app quits.
//!
//! - [`external`]: the check for changes made to the file by other programs.
//! - [`crate::git::GitInfo`]: the git branch, dirty flag and diff marks (Task 21).
//! - [`crate::git::GitBlame`]: the data of the blame margin (Task 22).

pub mod external;

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use igel::Rope;

use crate::app::AppEvent;

/// The time between two runs of the tasks.
pub const TICK: Duration = Duration::from_secs(1);

/// A consistent copy of the shared state, taken at the start of a task.
#[derive(Debug, Clone)]
pub struct Snapshot {
    /// Counts the changes of the saved text; see [`Shared::generation`].
    pub generation: u64,
    /// The text last read from or written to disk, as the editor knows it.
    pub saved: Rope,
    /// Whether the editor has the focus (no dialog, menu or toolbar field has it).
    pub editor_focused: bool,
    /// Whether a save is writing the file right now.
    pub save_in_progress: bool,
}

/// The state the UI publishes for the worker; see the module docs.
#[derive(Debug)]
pub struct Shared {
    saved: Mutex<Rope>,
    text: Mutex<(Rope, u64)>,
    generation: AtomicU64,
    save_in_progress: AtomicBool,
    editor_focused: AtomicBool,
    git_blame_active: AtomicBool,
}

impl Shared {
    /// State for an editor showing `saved` (focused, not saving).
    pub fn new(saved: Rope) -> Arc<Shared> {
        Arc::new(Shared {
            text: Mutex::new((saved.clone(), 0)),
            saved: Mutex::new(saved),
            generation: AtomicU64::new(0),
            save_in_progress: AtomicBool::new(false),
            editor_focused: AtomicBool::new(true),
            git_blame_active: AtomicBool::new(false),
        })
    }

    fn lock_saved(&self) -> MutexGuard<'_, Rope> {
        self.saved.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn lock_text(&self) -> MutexGuard<'_, (Rope, u64)> {
        self.text.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Publishes the text of the editor (O(1)) as of buffer revision `revision`. The git task
    /// diffs it against the git index when the revision changed.
    pub fn set_text(&self, text: Rope, revision: u64) {
        *self.lock_text() = (text, revision);
    }

    /// The text of the editor last published and its buffer revision (a cheap clone). Before the
    /// editor publishes anything it is the saved text at revision 0.
    pub fn text(&self) -> (Rope, u64) {
        self.lock_text().clone()
    }

    /// Publishes a new saved text (O(1)) and starts a new generation.
    pub fn set_saved(&self, saved: Rope) {
        let mut guard = self.lock_saved();
        *guard = saved;
        self.generation.fetch_add(1, Ordering::SeqCst);
    }

    /// The number of times the saved text was set. An event computed against another generation
    /// than the current one is stale.
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    /// Marks the start and the end of a save.
    pub fn set_save_in_progress(&self, saving: bool) {
        self.save_in_progress.store(saving, Ordering::SeqCst);
    }

    /// Whether a save is in progress.
    pub fn save_in_progress(&self) -> bool {
        self.save_in_progress.load(Ordering::SeqCst)
    }

    /// Publishes whether the editor has the focus. Cheap enough to call after every event.
    pub fn set_editor_focused(&self, focused: bool) {
        self.editor_focused.store(focused, Ordering::SeqCst);
    }

    /// Whether the editor has the focus.
    pub fn editor_focused(&self) -> bool {
        self.editor_focused.load(Ordering::SeqCst)
    }

    /// Publishes whether git blame mode is on (Ctrl+B); the blame task only asks `git` while it
    /// is.
    pub fn set_git_blame_active(&self, active: bool) {
        self.git_blame_active.store(active, Ordering::SeqCst);
    }

    /// Whether git blame mode is on.
    pub fn git_blame_active(&self) -> bool {
        self.git_blame_active.load(Ordering::SeqCst)
    }

    /// Copies everything at once. The saved text and its generation are read under the lock, so
    /// they belong together.
    pub fn snapshot(&self) -> Snapshot {
        let guard = self.lock_saved();
        Snapshot {
            generation: self.generation.load(Ordering::SeqCst),
            saved: guard.clone(),
            editor_focused: self.editor_focused(),
            save_in_progress: self.save_in_progress(),
        }
    }
}

/// What a task may use during a tick.
pub struct TaskContext<'a> {
    /// The state published by the UI.
    pub shared: &'a Shared,
    /// The time of this tick. Tasks measure intervals with it (and not with `Instant::now`), so
    /// tests can move the clock.
    pub now: Instant,
    sink: &'a dyn Fn(AppEvent) -> bool,
    stop: &'a Signal,
    closed: &'a AtomicBool,
}

impl TaskContext<'_> {
    /// Posts `event` to the UI. Returns `false` if the event loop is gone (the worker then ends).
    pub fn post(&self, event: AppEvent) -> bool {
        let delivered = (self.sink)(event);
        if !delivered {
            self.closed.store(true, Ordering::SeqCst);
        }
        delivered
    }

    /// Whether the app is quitting: a long task should return soon.
    pub fn stopping(&self) -> bool {
        self.stop.is_set() || self.closed.load(Ordering::SeqCst)
    }
}

/// A job of the worker, run once per tick.
pub trait Task: Send {
    /// Does the work of one tick. It must be cheap when nothing changed, and post an event only
    /// for a change.
    fn run(&mut self, ctx: &TaskContext<'_>);
}

/// The stop flag with the condition variable the tick sleeps on.
#[derive(Debug, Default)]
struct Signal {
    stop: Mutex<bool>,
    wake: Condvar,
}

impl Signal {
    fn lock(&self) -> MutexGuard<'_, bool> {
        self.stop.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn is_set(&self) -> bool {
        *self.lock()
    }

    fn set(&self) {
        *self.lock() = true;
        self.wake.notify_all();
    }

    /// Sleeps for `tick` or until the flag is set. Returns whether it is set.
    fn sleep(&self, tick: Duration) -> bool {
        let guard = self.lock();
        let (guard, _) = self
            .wake
            .wait_timeout_while(guard, tick, |stop| !*stop)
            .unwrap_or_else(PoisonError::into_inner);
        *guard
    }
}

/// The running worker thread.
#[derive(Debug)]
pub struct BackgroundWorker {
    signal: Arc<Signal>,
    thread: Option<JoinHandle<()>>,
}

impl BackgroundWorker {
    /// Asks the thread to stop and returns at once. The thread wakes up (it does not wait for
    /// the tick to end) and exits after the task it may be running; it is detached, so the
    /// process need not wait for it.
    pub fn shutdown(mut self) {
        self.signal.set();
        self.thread = None;
    }

    /// [`shutdown`](Self::shutdown), then waits for the thread to end (for tests).
    pub fn shutdown_and_join(mut self) {
        self.signal.set();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for BackgroundWorker {
    fn drop(&mut self) {
        self.signal.set();
    }
}

/// Starts the worker thread. It runs `tasks` in order, at once and then after every `tick`.
/// `sink` delivers an event to the UI (in the application `AppHandle::post_user_event`) and
/// returns `false` once nobody listens any more, which ends the thread.
pub fn spawn(
    shared: Arc<Shared>,
    mut tasks: Vec<Box<dyn Task>>,
    tick: Duration,
    sink: impl Fn(AppEvent) -> bool + Send + 'static,
) -> BackgroundWorker {
    let signal = Arc::new(Signal::default());
    let thread_signal = Arc::clone(&signal);
    let thread = thread::Builder::new()
        .name("background".to_owned())
        .spawn(move || {
            let closed = AtomicBool::new(false);
            loop {
                for task in &mut tasks {
                    if thread_signal.is_set() || closed.load(Ordering::SeqCst) {
                        return;
                    }
                    let ctx = TaskContext {
                        shared: &shared,
                        now: Instant::now(),
                        sink: &sink,
                        stop: &thread_signal,
                        closed: &closed,
                    };
                    task.run(&ctx);
                }
                if closed.load(Ordering::SeqCst) || thread_signal.sleep(tick) {
                    return;
                }
            }
        })
        .expect("the background thread can be started");
    BackgroundWorker {
        signal,
        thread: Some(thread),
    }
}

pub use external::{ExternalChange, ExternalChanges, Signature};

#[cfg(test)]
pub(crate) mod testing {
    //! Runs a task for one tick without a thread, collecting what it posts.

    use std::cell::RefCell;

    use super::*;

    /// Runs `task` at time `now` and returns the events it posted.
    pub fn run_once(task: &mut dyn Task, shared: &Shared, now: Instant) -> Vec<AppEvent> {
        let events = RefCell::new(Vec::new());
        let sink = |event| {
            events.borrow_mut().push(event);
            true
        };
        let signal = Signal::default();
        let closed = AtomicBool::new(false);
        let ctx = TaskContext {
            shared,
            now,
            sink: &sink,
            stop: &signal,
            closed: &closed,
        };
        task.run(&ctx);
        events.into_inner()
    }
}

#[cfg(test)]
mod tests;
