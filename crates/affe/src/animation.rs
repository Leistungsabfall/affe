//! Timed frame animations: the About monkey (0.5 s per frame) and, in a later task, "Mind =
//! Blown" (0.2 s per frame).
//!
//! The Python editor ran a `TextUpdateThread` that slept for the interval, replaced the text of
//! the dialog and invalidated the app, until the dialog set its `running` flag to false. The Rust
//! equivalent has three small pieces:
//!
//! - [`Frames`]: the texts and the position in them (frame 0 is shown first, every
//!   [`advance`](Frames::advance) shows the next one, wrapping around). Pure, no time involved.
//! - [`Ticker`]: a thread that calls a closure every `interval` until it is stopped. It sleeps on
//!   a condition variable, so [`Ticker::stop`] ends it at once and joins it: after `stop` returns
//!   the thread is gone and nothing wakes the event loop any more.
//! - [`Animation`]: [`Frames`] plus an optional [`Ticker`] and an id. The ticker's closure posts
//!   the id to the event loop (`AppEvent::Tick(id)`); the application hands the id back to
//!   [`Animation::tick`], which advances the frames only if it is the id of this animation. A tick
//!   that was already in the queue when the animation was stopped (or one of an older animation)
//!   is therefore ignored.
//!
//! Without a ticker (tests, or an application without an event loop handle) the animation is
//! driven by calling [`Animation::tick`] by hand, which keeps tests independent of real time.

use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

/// The frames of an animation and which one is shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frames {
    frames: Vec<String>,
    index: usize,
}

impl Frames {
    /// Frames starting at the first one. An empty list is replaced by one empty frame.
    pub fn new(mut frames: Vec<String>) -> Frames {
        if frames.is_empty() {
            frames.push(String::new());
        }
        Frames { frames, index: 0 }
    }

    /// The frame being shown.
    pub fn current(&self) -> &str {
        &self.frames[self.index]
    }

    /// The position of the frame being shown.
    pub fn index(&self) -> usize {
        self.index
    }

    /// The number of frames.
    pub fn len(&self) -> usize {
        self.frames.len()
    }

    /// Always `false`: there is at least one frame.
    pub fn is_empty(&self) -> bool {
        false
    }

    /// Shows the next frame (the first one again after the last) and returns it.
    pub fn advance(&mut self) -> &str {
        self.index = (self.index + 1) % self.frames.len();
        self.current()
    }
}

/// The stop signal of a [`Ticker`]: a flag and the condition variable that wakes the sleeper.
#[derive(Default)]
struct StopSignal {
    stopped: Mutex<bool>,
    wake: Condvar,
}

/// A thread that calls a closure every `interval` until stopped (or until the closure returns
/// `false`, which it does when the event loop it posts to has gone).
pub struct Ticker {
    signal: Arc<StopSignal>,
    thread: Option<JoinHandle<()>>,
}

impl Ticker {
    /// Starts the thread. The first call happens after one `interval`.
    pub fn start(interval: Duration, mut tick: impl FnMut() -> bool + Send + 'static) -> Ticker {
        let signal = Arc::new(StopSignal::default());
        let for_thread = Arc::clone(&signal);
        let thread = thread::Builder::new()
            .name("affe-animation".to_owned())
            .spawn(move || {
                let mut stopped = for_thread.stopped.lock().unwrap_or_else(|e| e.into_inner());
                loop {
                    // `wait_timeout_while` absorbs spurious wake-ups: it returns when stopped
                    // or when the whole interval has passed.
                    let (guard, result) = for_thread
                        .wake
                        .wait_timeout_while(stopped, interval, |stopped| !*stopped)
                        .unwrap_or_else(|e| e.into_inner());
                    stopped = guard;
                    if *stopped || !result.timed_out() {
                        return;
                    }
                    // Do not hold the lock while posting: `stop` must never wait for it.
                    drop(stopped);
                    if !tick() {
                        return;
                    }
                    stopped = for_thread.stopped.lock().unwrap_or_else(|e| e.into_inner());
                }
            })
            .ok();
        Ticker { signal, thread }
    }

    /// Whether the thread is still running.
    pub fn is_running(&self) -> bool {
        self.thread.as_ref().is_some_and(|t| !t.is_finished())
    }

    /// Stops the thread and waits for it. It does not tick again afterwards.
    pub fn stop(&mut self) {
        *self
            .signal
            .stopped
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = true;
        self.signal.wake.notify_all();
        if let Some(thread) = self.thread.take() {
            // A panic in the tick closure is not worth propagating from here.
            let _ = thread.join();
        }
    }
}

impl Drop for Ticker {
    fn drop(&mut self) {
        self.stop();
    }
}

/// A frame animation with an id: [`Frames`] and the [`Ticker`] that advances them.
pub struct Animation {
    id: u64,
    frames: Frames,
    interval: Duration,
    ticker: Option<Ticker>,
    /// Set by [`Animation::stop`]: late ticks are ignored from then on.
    stopped: bool,
}

impl Animation {
    /// An animation of `frames` that changes frame every `interval` once
    /// [started](Animation::start). `id` tells its ticks from those of other animations.
    pub fn new(id: u64, frames: Vec<String>, interval: Duration) -> Animation {
        Animation {
            id,
            frames: Frames::new(frames),
            interval,
            ticker: None,
            stopped: false,
        }
    }

    /// The id the ticks carry.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// The frame being shown.
    pub fn current(&self) -> &str {
        self.frames.current()
    }

    /// The position of the frame being shown.
    pub fn index(&self) -> usize {
        self.frames.index()
    }

    /// The time between two frames.
    pub fn interval(&self) -> Duration {
        self.interval
    }

    /// Starts the timer: every interval `post(id)` is called from the timer thread. It must wake
    /// the event loop and return whether that worked (`false` ends the timer).
    pub fn start(&mut self, post: impl Fn(u64) -> bool + Send + 'static) {
        self.stop();
        self.stopped = false;
        let id = self.id;
        self.ticker = Some(Ticker::start(self.interval, move || post(id)));
    }

    /// Whether the timer thread runs.
    pub fn is_running(&self) -> bool {
        self.ticker.as_ref().is_some_and(Ticker::is_running)
    }

    /// Stops the timer (and waits for its thread). The frame stays where it is.
    pub fn stop(&mut self) {
        self.stopped = true;
        if let Some(mut ticker) = self.ticker.take() {
            ticker.stop();
        }
    }

    /// A tick with `id` arrived: shows the next frame and returns it, or `None` if the tick
    /// belongs to another animation (or an earlier run of this one that was stopped).
    pub fn tick(&mut self, id: u64) -> Option<&str> {
        (id == self.id && !self.stopped).then(|| self.frames.advance())
    }
}

#[cfg(test)]
mod tests;
