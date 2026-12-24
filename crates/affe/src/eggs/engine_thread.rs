//! The thread of the chess engine (`SunfishThread` of `149165e:src/util/super_important_modules/module2_util.py`).
//!
//! Python started one thread that polled every 10 ms for a move request, played the user's move
//! and searched an answer for one second. Here the thread blocks on a channel and does only the
//! search: the application (the chess UI, [`super`] part of Task 23) makes the user's move itself,
//! sends a [`Request::Think`] with the position after it and the history of the game, and
//! receives the engine's answer as an [`AppEvent::ChessMove`](crate::app::AppEvent) posted to the
//! event loop.
//!
//! - **Budget.** [`Budget::standard`] is the one-second search of Python, [`Budget::easy`] the
//!   depth-1 search of easy mode. See [`Budget`].
//! - **Cancel.** [`EngineClient::cancel`] ends the search in progress within a few hundred nodes
//!   (microseconds); its answer is not posted. Dropping the client cancels, closes the channel
//!   and joins the thread, which is a matter of microseconds too: closing the application never
//!   waits for a search.
//! - **Persistent tables.** The thread keeps one [`Searcher`] for the whole game, as Python did, so
//!   the killer moves of earlier searches help later ones (the score table is cleared by every
//!   search).
//! - **Stale answers.** Every request has an id; the answer repeats it so that the UI can ignore
//!   the answer of a request it has given up on (a new game, say).
//!
//! The sink that receives the answers is injected: [`spawn_for_app`] posts to the event loop, tests
//! use a channel.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use igel::AppHandle;

use super::sunfish::{Budget, Move, Position, Searcher, StopReason};
use crate::app::AppEvent;

/// What the thread is asked to do.
#[derive(Debug, Clone)]
pub enum Request {
    /// Search a move for the side to move in `position`.
    Think {
        /// Repeated in the answer.
        id: u64,
        /// The position to move in, as the engine sees it: the side to move is upper case (for
        /// Black, the board after the user's move is already rotated, as [`Position::make_move`]
        /// leaves it).
        position: Position,
        /// The positions of the game so far, `position` included (for the repetition test).
        history: Vec<Position>,
        /// What the search may spend.
        budget: Budget,
    },
}

/// The engine's answer: the payload of [`AppEvent::ChessMove`](crate::app::AppEvent).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChessMove {
    /// The `id` of the request.
    pub id: u64,
    /// The move in the frame of the searched position: give it to [`Position::make_move`]. `None`
    /// if the game is over (mated, stalemated or the king is gone).
    pub mv: Option<Move>,
    /// The score of the move for the engine; `>= MATE_UPPER` announces a mate ("Checkmate!" in the
    /// Python console version) and `<= -MATE_LOWER` that the engine is lost.
    pub score: i32,
    /// The depth of the search that produced the move.
    pub depth: u32,
    /// The nodes of the whole search.
    pub nodes: u64,
    /// How long it took.
    pub elapsed: Duration,
    /// Why the search ended.
    pub stop: StopReason,
}

impl ChessMove {
    /// The move on the real board, as the user sees it: Python's
    /// `render(119 - move[0]) + render(119 - move[1])`. This is for the engine playing Black from
    /// a rotated position, which is the only case of the game (the user plays White).
    pub fn displayed(&self) -> Option<Move> {
        self.mv.map(Move::rotated)
    }
}

/// The connection to the engine thread. Dropping it stops the thread.
pub struct EngineClient {
    tx: Option<Sender<Job>>,
    /// The cancel flag of the newest request.
    current: Arc<Mutex<Arc<AtomicBool>>>,
    thread: Option<JoinHandle<()>>,
    next_id: u64,
}

/// What travels with a request to the thread: the request and its cancel flag.
type Job = (Request, Arc<AtomicBool>);

impl EngineClient {
    /// Asks the thread to search. Returns the id of the request (the answer carries it). Requests
    /// are served in order; one that was cancelled before its turn is skipped. Returns `None` if
    /// the thread is gone.
    pub fn think(
        &mut self,
        position: Position,
        history: Vec<Position>,
        budget: Budget,
    ) -> Option<u64> {
        let id = self.next_id;
        self.next_id += 1;
        let flag = Arc::new(AtomicBool::new(false));
        *self.current.lock().unwrap_or_else(|e| e.into_inner()) = Arc::clone(&flag);
        let request = Request::Think {
            id,
            position,
            history,
            budget,
        };
        self.tx.as_ref()?.send((request, flag)).ok()?;
        Some(id)
    }

    /// Ends the search in progress (and skips the ones queued): their answers are not posted.
    pub fn cancel(&self) {
        self.current
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .store(true, Ordering::Relaxed);
    }

    /// Whether the thread is still running.
    pub fn is_running(&self) -> bool {
        self.thread.as_ref().is_some_and(|t| !t.is_finished())
    }

    /// Cancels, closes the channel and waits for the thread. Idempotent.
    pub fn shutdown(&mut self) {
        self.cancel();
        self.tx = None;
        if let Some(thread) = self.thread.take() {
            // A panic inside the engine is not worth propagating from here.
            let _ = thread.join();
        }
    }
}

impl Drop for EngineClient {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// The stack of the thread: the search recurses once per ply and per quiescence capture.
const STACK_SIZE: usize = 16 * 1024 * 1024;

/// Starts the engine thread. `sink` receives the answers and returns `false` when nobody listens
/// any more, which ends the thread.
pub fn spawn(mut sink: impl FnMut(ChessMove) -> bool + Send + 'static) -> EngineClient {
    let (tx, rx) = mpsc::channel::<Job>();
    let current = Arc::new(Mutex::new(Arc::new(AtomicBool::new(false))));
    let thread = thread::Builder::new()
        .name("affe-chess".to_owned())
        .stack_size(STACK_SIZE)
        .spawn(move || run(&rx, &mut sink))
        .ok();
    EngineClient {
        tx: thread.as_ref().map(|_| tx),
        current,
        thread,
        next_id: 1,
    }
}

/// [`spawn`] with a sink that posts [`AppEvent::ChessMove`] to the event loop of `handle`.
pub fn spawn_for_app(handle: AppHandle<AppEvent>) -> EngineClient {
    spawn(move |answer| handle.post_user_event(AppEvent::ChessMove(answer)).is_ok())
}

/// The body of the thread.
fn run(rx: &Receiver<Job>, sink: &mut dyn FnMut(ChessMove) -> bool) {
    let mut searcher = Searcher::new();
    while let Ok((request, cancel)) = rx.recv() {
        let Request::Think {
            id,
            position,
            history,
            budget,
        } = request;
        if cancel.load(Ordering::Relaxed) {
            continue;
        }
        let result = searcher.think(&position, &history, &budget, Some(&cancel));
        // A cancelled search has no answer: whoever cancelled does not want one.
        if cancel.load(Ordering::Relaxed) {
            continue;
        }
        let answer = ChessMove {
            id,
            mv: result.mv,
            score: result.score,
            depth: result.depth,
            nodes: result.nodes,
            elapsed: result.elapsed,
            stop: result.stop,
        };
        if !sink(answer) {
            return;
        }
    }
}

#[cfg(test)]
mod tests;
