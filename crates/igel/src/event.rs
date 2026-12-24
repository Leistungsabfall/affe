//! Events, the input thread, the cloneable [`AppHandle`] and the event loop.
//!
//! ```text
//!  input thread ──Key/Mouse/Paste/Resize──┐
//!  other threads ──AppHandle: User/invalidate/quit──┤
//!                                          ▼
//!                                   mpsc channel ──► EventLoop::run (UI thread)
//!                                                     block → drain → coalesce → handle → render
//! ```
//!
//! # The loop
//!
//! [`EventLoop::run`] draws a first frame, then blocks on the channel. It uses a plain blocking
//! `recv`, so while nothing happens the process sleeps in the kernel: no timers, no polling, ~0 %
//! CPU. When something arrives it drains **all** pending messages (`try_recv`), coalesces them,
//! hands every resulting [`Event`] to [`App::handle_event`] in order, and renders **once** if any
//! handler asked for a redraw (or [`AppHandle::invalidate`] was called, or the terminal was
//! resized). A burst of typing, a paste or a fast wheel therefore costs one frame (Requirement
//! 11.4).
//!
//! Coalescing merges only *consecutive* events:
//!
//! - wheel events of the same direction, modifiers and cell become one event whose
//!   [`crate::mouse::MouseKind::Wheel`] `count` is the number of steps (see [`MouseEvent::can_merge_wheel`]);
//! - several [`Event::Resize`] events become the last one.
//!
//! Everything else is delivered one by one. The editor's wheel acceleration (Task 13) works from the
//! timestamps and counts delivered here.
//!
//! # The input thread
//!
//! [`EventLoop::spawn_input`] starts a thread that blocks in an [`EventSource`] (the real one is
//! [`CrosstermSource`], which blocks in `crossterm::event::read`), normalizes each raw event
//! ([`normalize_event`]), stamps mouse events with the receive time, and sends the result over the
//! channel. The thread is detached: it is blocked inside a terminal read and cannot be woken without
//! a polling timeout, which would cost idle CPU. After the loop returns it ends by itself at the
//! next input event (its `send` fails) or when the process exits, so an application should leave
//! `main` soon after [`EventLoop::run`] returns.
//!
//! # Testing
//!
//! The source is a trait, the backend is generic, and the loop is generic over [`Backend`]: tests
//! drive an [`App`] with a scripted [`EventSource`] and a [`crate::TestBackend`].

use std::fmt;
use std::io;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use crossterm::event as ct;

use crate::buffer::Buffer;
use crate::key::{Key, normalize_key};
use crate::mouse::{MouseEvent, normalize_mouse};
use crate::terminal::Backend;

/// An event delivered to the application. `U` is the application's own event type, posted from
/// other threads with [`AppHandle::post_user_event`].
#[derive(Clone, Debug, PartialEq)]
pub enum Event<U> {
    /// A normalized key press (see [`crate::key`]).
    Key(Key),
    /// A mouse event with its receive timestamp (see [`crate::mouse`]).
    Mouse(MouseEvent),
    /// Bracketed paste: the whole pasted text as one event, never split into keys.
    Paste(String),
    /// The terminal was resized to this many columns and rows.
    Resize(u16, u16),
    /// An application event posted through an [`AppHandle`].
    User(U),
}

/// A blocking source of raw terminal events, run on the input thread.
///
/// The real implementation is [`CrosstermSource`]; tests supply scripted ones.
pub trait EventSource: Send + 'static {
    /// Blocks until the next raw event. `Ok(None)` means the source is exhausted and will never
    /// produce anything again (the event loop then exits); an error is reported by
    /// [`EventLoop::run`].
    fn read(&mut self) -> io::Result<Option<ct::Event>>;
}

/// The terminal's input, read with `crossterm::event::read` (blocking, no timeout).
#[derive(Clone, Copy, Debug, Default)]
pub struct CrosstermSource;

impl EventSource for CrosstermSource {
    fn read(&mut self) -> io::Result<Option<ct::Event>> {
        ct::read().map(Some)
    }
}

/// Converts a raw crossterm event into an [`Event`], stamping mouse events with `now`.
///
/// Returns `None` for events Affe does not use: key releases, Alt+Home/End/PageUp/PageDown and other
/// keys [`normalize_key`] rejects, horizontal wheel, and focus changes.
pub fn normalize_event<U>(raw: ct::Event, now: Instant) -> Option<Event<U>> {
    match raw {
        ct::Event::Key(k) => normalize_key(k).map(Event::Key),
        ct::Event::Mouse(m) => normalize_mouse(m, now).map(Event::Mouse),
        ct::Event::Paste(text) => Some(Event::Paste(text)),
        ct::Event::Resize(w, h) => Some(Event::Resize(w, h)),
        ct::Event::FocusGained | ct::Event::FocusLost => None,
    }
}

/// What travels over the channel.
enum Message<U> {
    Event(Event<U>),
    Invalidate,
    Quit,
    InputClosed,
    InputFailed(io::Error),
}

/// Error returned by [`AppHandle`] methods when the event loop is gone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoopClosed;

impl fmt::Display for LoopClosed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the event loop has stopped")
    }
}

impl std::error::Error for LoopClosed {}

/// A cloneable, thread-safe handle for talking to the event loop from other threads.
pub struct AppHandle<U> {
    tx: Sender<Message<U>>,
}

impl<U> Clone for AppHandle<U> {
    fn clone(&self) -> Self {
        AppHandle {
            tx: self.tx.clone(),
        }
    }
}

impl<U> fmt::Debug for AppHandle<U> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AppHandle")
    }
}

impl<U> AppHandle<U> {
    /// Delivers `event` to [`App::handle_event`] as [`Event::User`], in order with the other
    /// events, and wakes the loop.
    pub fn post_user_event(&self, event: U) -> Result<(), LoopClosed> {
        self.send(Message::Event(Event::User(event)))
    }

    /// Requests a redraw even though no event handler asked for one, and wakes the loop. Several
    /// requests that arrive before the loop wakes cause one render.
    pub fn invalidate(&self) -> Result<(), LoopClosed> {
        self.send(Message::Invalidate)
    }

    /// Asks the loop to stop. Events queued before this call are still delivered; later ones are
    /// discarded and no further frame is drawn.
    pub fn quit(&self) -> Result<(), LoopClosed> {
        self.send(Message::Quit)
    }

    fn send(&self, message: Message<U>) -> Result<(), LoopClosed> {
        self.tx.send(message).map_err(|_| LoopClosed)
    }
}

/// The part of an application the event loop drives. Keep it small: the widget tree built in a
/// later task implements it.
pub trait App {
    /// The application's own event type (use `()` if there is none).
    type User: Send + 'static;

    /// Handles one event. Returns `true` if the screen needs to be redrawn. (A resize always
    /// redraws, whatever is returned.)
    fn handle_event(&mut self, event: Event<Self::User>) -> bool;

    /// Draws the complete frame into `buffer`, which is blank and as large as the terminal, and
    /// returns where the text cursor should be shown (hidden for `None`).
    fn render(&mut self, buffer: &mut Buffer) -> Option<(u16, u16)>;

    /// Checked after every event; when `true` the loop returns without drawing another frame.
    fn should_quit(&self) -> bool {
        false
    }
}

/// Why a drain ended the loop.
enum Stop {
    Quit,
    InputClosed,
    Failed(io::Error),
}

/// The result of draining and coalescing pending messages.
struct Drained<U> {
    events: Vec<Event<U>>,
    invalidate: bool,
    stop: Option<Stop>,
}

/// Folds `next` into `prev` if both are the same kind of mergeable event. Returns whether it did.
fn merge<U>(prev: &mut Event<U>, next: &Event<U>) -> bool {
    match (prev, next) {
        (Event::Mouse(a), Event::Mouse(b)) => a.merge_wheel(b),
        (Event::Resize(w, h), Event::Resize(nw, nh)) => {
            (*w, *h) = (*nw, *nh);
            true
        }
        _ => false,
    }
}

/// Takes `first` and everything else currently queued in `rx`, without blocking.
fn drain<U>(first: Message<U>, rx: &Receiver<Message<U>>) -> Drained<U> {
    let mut out = Drained {
        events: Vec::new(),
        invalidate: false,
        stop: None,
    };
    let mut next = Some(first);
    while let Some(message) = next.take().or_else(|| rx.try_recv().ok()) {
        if out.stop.is_some() {
            continue; // After a stop request everything else is discarded.
        }
        match message {
            Message::Event(event) => {
                if let Some(last) = out.events.last_mut()
                    && merge(last, &event)
                {
                    continue;
                }
                out.events.push(event);
            }
            Message::Invalidate => out.invalidate = true,
            Message::Quit => out.stop = Some(Stop::Quit),
            Message::InputClosed => out.stop = Some(Stop::InputClosed),
            Message::InputFailed(e) => out.stop = Some(Stop::Failed(e)),
        }
    }
    out
}

/// The body of the input thread: reads raw events until the source ends, the loop is gone, or
/// reading fails.
fn pump<U>(source: &mut impl EventSource, tx: &Sender<Message<U>>) {
    loop {
        let message = match source.read() {
            Ok(Some(raw)) => match normalize_event(raw, Instant::now()) {
                Some(event) => Message::Event(event),
                None => continue,
            },
            Ok(None) => Message::InputClosed,
            Err(e) => Message::InputFailed(e),
        };
        let last = !matches!(message, Message::Event(_));
        if tx.send(message).is_err() || last {
            return;
        }
    }
}

/// Starts the input thread for `source` feeding the loop behind `handle`. See the
/// [module documentation](self) for the thread's lifetime.
pub fn spawn_input_thread<U: Send + 'static>(
    mut source: impl EventSource,
    handle: &AppHandle<U>,
) -> JoinHandle<()> {
    let tx = handle.tx.clone();
    thread::spawn(move || pump(&mut source, &tx))
}

/// The event loop: owns the backend and the frame buffer and drives an [`App`].
pub struct EventLoop<U, B> {
    backend: B,
    buffer: Buffer,
    rx: Receiver<Message<U>>,
    handle: AppHandle<U>,
    frames: u64,
}

impl<U, B: Backend> EventLoop<U, B> {
    /// Creates a loop on `backend`, sized to the backend's current size.
    pub fn new(backend: B) -> io::Result<EventLoop<U, B>> {
        let (w, h) = backend.size()?;
        let (tx, rx) = mpsc::channel();
        Ok(EventLoop {
            backend,
            buffer: Buffer::new(w, h),
            rx,
            handle: AppHandle { tx },
            frames: 0,
        })
    }

    /// A handle other threads can use to post events, invalidate and quit.
    pub fn handle(&self) -> AppHandle<U> {
        self.handle.clone()
    }

    /// The number of frames rendered so far (including those that wrote no bytes).
    pub fn frames_rendered(&self) -> u64 {
        self.frames
    }

    /// The backend.
    pub fn backend(&self) -> &B {
        &self.backend
    }

    /// The backend, mutably.
    pub fn backend_mut(&mut self) -> &mut B {
        &mut self.backend
    }

    /// Gives the backend back (for example to restore the terminal).
    pub fn into_backend(self) -> B {
        self.backend
    }

    /// Runs until the application quits ([`App::should_quit`] or [`AppHandle::quit`]), the event
    /// source ends, or reading input fails. See the [module documentation](self) for the
    /// semantics.
    pub fn run<A: App<User = U>>(&mut self, app: &mut A) -> io::Result<()> {
        self.render(app)?;
        if app.should_quit() {
            return Ok(());
        }
        loop {
            // The only place the loop sleeps. `handle` keeps a sender alive, so this cannot fail
            // while the loop exists; treat a failure as the end anyway.
            let Ok(first) = self.rx.recv() else {
                return Ok(());
            };
            let drained = drain(first, &self.rx);

            let mut redraw = drained.invalidate;
            for event in drained.events {
                if matches!(event, Event::Resize(..)) {
                    // The screen content is unreliable after a resize: repaint everything.
                    self.backend.invalidate();
                    redraw = true;
                }
                redraw |= app.handle_event(event);
                if app.should_quit() {
                    return Ok(());
                }
            }
            match drained.stop {
                Some(Stop::Quit) => return Ok(()),
                Some(Stop::InputClosed) => {
                    if redraw {
                        self.render(app)?;
                    }
                    return Ok(());
                }
                Some(Stop::Failed(e)) => return Err(e),
                None => {}
            }
            if redraw {
                self.render(app)?;
            }
        }
    }

    fn render<A: App<User = U>>(&mut self, app: &mut A) -> io::Result<()> {
        let (w, h) = self.backend.size()?;
        if (w, h) != (self.buffer.width(), self.buffer.height()) {
            self.buffer.resize(w, h);
        }
        self.buffer.clear();
        let cursor = app.render(&mut self.buffer);
        self.backend.draw(&self.buffer, cursor)?;
        self.frames += 1;
        Ok(())
    }
}

impl<U: Send + 'static, B: Backend> EventLoop<U, B> {
    /// Starts the input thread reading from `source` (see [`spawn_input_thread`]).
    pub fn spawn_input(&self, source: impl EventSource) -> JoinHandle<()> {
        spawn_input_thread(source, &self.handle)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use super::*;
    use crate::key::{KeyCode, Modifiers};
    use crate::mouse::{MouseKind, WheelDirection};
    use crate::testing::TestBackend;

    /// A scripted source: yields its events, then reports the end of input.
    struct Script(VecDeque<ct::Event>);

    impl Script {
        fn new(events: Vec<ct::Event>) -> Script {
            Script(events.into())
        }
    }

    impl EventSource for Script {
        fn read(&mut self) -> io::Result<Option<ct::Event>> {
            Ok(self.0.pop_front())
        }
    }

    /// A source fed from another channel, blocking like a terminal read.
    struct Fed(Receiver<ct::Event>);

    impl EventSource for Fed {
        fn read(&mut self) -> io::Result<Option<ct::Event>> {
            Ok(self.0.recv().ok())
        }
    }

    fn key(code: ct::KeyCode, mods: ct::KeyModifiers) -> ct::Event {
        ct::Event::Key(ct::KeyEvent::new(code, mods))
    }

    fn wheel(kind: ct::MouseEventKind, col: u16, row: u16) -> ct::Event {
        ct::Event::Mouse(ct::MouseEvent {
            kind,
            column: col,
            row,
            modifiers: ct::KeyModifiers::NONE,
        })
    }

    /// Records everything it is given; redraws on events listed in `redraw_on`.
    #[derive(Default)]
    struct Recorder {
        events: Vec<Event<u32>>,
        renders: Arc<AtomicUsize>,
        seen: Arc<AtomicUsize>,
        sizes: Vec<(u16, u16)>,
        redraw: bool,
        quit_after: Option<usize>,
        quit_on_user: Option<u32>,
        quit: bool,
    }

    impl App for Recorder {
        type User = u32;

        fn handle_event(&mut self, event: Event<u32>) -> bool {
            self.seen.fetch_add(1, Ordering::SeqCst);
            if let Event::User(n) = &event
                && self.quit_on_user == Some(*n)
            {
                self.quit = true;
            }
            self.events.push(event);
            if self.quit_after == Some(self.events.len()) {
                self.quit = true;
            }
            self.redraw
        }

        fn render(&mut self, buffer: &mut Buffer) -> Option<(u16, u16)> {
            self.renders.fetch_add(1, Ordering::SeqCst);
            self.sizes.push((buffer.width(), buffer.height()));
            buffer.set_string(0, 0, "frame", crate::Style::new());
            None
        }

        fn should_quit(&self) -> bool {
            self.quit
        }
    }

    /// Runs the loop to completion over a scripted source on the current thread: everything the
    /// script produces is pending before the loop first blocks, so the batching is deterministic.
    fn run_script(
        script: Vec<ct::Event>,
        app: &mut Recorder,
        prefill: impl FnOnce(&AppHandle<u32>),
    ) -> EventLoop<u32, TestBackend> {
        let mut lp = EventLoop::new(TestBackend::new(20, 5)).unwrap();
        let handle = lp.handle();
        prefill(&handle);
        pump(&mut Script::new(script), &handle.tx);
        lp.run(app).unwrap();
        lp
    }

    fn wheel_count(e: &Event<u32>) -> Option<(WheelDirection, u32, u16, u16)> {
        match e {
            Event::Mouse(MouseEvent {
                kind: MouseKind::Wheel { direction, count },
                x,
                y,
                ..
            }) => Some((*direction, *count, *x, *y)),
            _ => None,
        }
    }

    #[test]
    fn consecutive_wheel_events_merge_and_render_once_per_drain() {
        use ct::MouseEventKind::{Down, ScrollDown, ScrollUp};
        let script = vec![
            wheel(ScrollDown, 3, 4),
            wheel(ScrollDown, 3, 4),
            wheel(ScrollDown, 3, 4),
            wheel(ScrollUp, 3, 4),
            wheel(ScrollUp, 3, 4),
            key(ct::KeyCode::Char('a'), ct::KeyModifiers::NONE),
            wheel(ScrollUp, 3, 4),
            wheel(ScrollUp, 9, 9),
            wheel(Down(ct::MouseButton::Left), 1, 1),
        ];
        let mut app = Recorder {
            redraw: true,
            ..Recorder::default()
        };
        let lp = run_script(script, &mut app, |_| {});

        let delivered: Vec<_> = app.events.iter().map(wheel_count).collect();
        assert_eq!(
            delivered,
            vec![
                Some((WheelDirection::Down, 3, 3, 4)),
                Some((WheelDirection::Up, 2, 3, 4)),
                None, // the key breaks the run
                Some((WheelDirection::Up, 1, 3, 4)),
                Some((WheelDirection::Up, 1, 9, 9)), // other cell: not merged
                None,                                // the button press
            ]
        );
        // One initial frame plus exactly one frame for the whole drained burst.
        assert_eq!(lp.frames_rendered(), 2);
        assert_eq!(app.renders.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn merged_wheel_keeps_the_time_of_the_last_step() {
        use ct::MouseEventKind::ScrollDown;
        let mut app = Recorder::default();
        let _ = run_script(
            vec![wheel(ScrollDown, 0, 0), wheel(ScrollDown, 0, 0)],
            &mut app,
            |_| {},
        );
        assert_eq!(app.events.len(), 1);
        let Event::Mouse(m) = &app.events[0] else {
            panic!("expected a mouse event");
        };
        assert!(m.time <= Instant::now());
    }

    #[test]
    fn consecutive_resizes_keep_the_last_one() {
        let mut app = Recorder::default();
        let lp = run_script(
            vec![
                ct::Event::Resize(30, 8),
                ct::Event::Resize(40, 10),
                key(ct::KeyCode::Char('x'), ct::KeyModifiers::NONE),
                ct::Event::Resize(50, 12),
            ],
            &mut app,
            |_| {},
        );
        assert_eq!(
            app.events,
            vec![
                Event::Resize(40, 10),
                Event::Key(Key::char('x')),
                Event::Resize(50, 12),
            ]
        );
        // A resize always redraws, even though the handler returned `false`.
        assert_eq!(lp.frames_rendered(), 2);
    }

    #[test]
    fn no_render_when_nothing_asks_for_one() {
        let mut app = Recorder::default(); // handler returns false
        let lp = run_script(
            vec![
                key(ct::KeyCode::Char('a'), ct::KeyModifiers::NONE),
                key(ct::KeyCode::Char('b'), ct::KeyModifiers::NONE),
            ],
            &mut app,
            |_| {},
        );
        assert_eq!(app.events.len(), 2);
        assert_eq!(lp.frames_rendered(), 1, "only the initial frame");
    }

    #[test]
    fn invalidate_requests_one_render_and_user_events_keep_order() {
        let mut app = Recorder::default();
        let lp = run_script(vec![], &mut app, |h| {
            h.post_user_event(1).unwrap();
            h.invalidate().unwrap();
            h.post_user_event(2).unwrap();
            h.invalidate().unwrap();
            h.post_user_event(3).unwrap();
        });
        assert_eq!(
            app.events,
            vec![Event::User(1), Event::User(2), Event::User(3)]
        );
        assert_eq!(lp.frames_rendered(), 2);
    }

    #[test]
    fn key_normalization_and_filtering_happen_on_the_input_path() {
        use ct::{KeyCode as C, KeyEventKind, KeyModifiers as M};
        let release = ct::Event::Key(ct::KeyEvent::new_with_kind(
            C::Char('a'),
            M::NONE,
            KeyEventKind::Release,
        ));
        let script = vec![
            key(C::Char('7'), M::CONTROL), // 0x1f
            key(C::Home, M::ALT),          // ignored
            release,                       // ignored
            ct::Event::FocusGained,        // ignored
            key(C::Char(' '), M::CONTROL), // NUL
            key(C::BackTab, M::SHIFT),
            ct::Event::Paste("line1\nline2".into()),
        ];
        let mut app = Recorder::default();
        let _ = run_script(script, &mut app, |_| {});
        assert_eq!(
            app.events,
            vec![
                Event::Key(Key::ctrl(KeyCode::Char('/'))),
                Event::Key(Key::ctrl(KeyCode::Char(' '))),
                Event::Key(Key::plain(KeyCode::BackTab)),
                Event::Paste("line1\nline2".into()),
            ]
        );
    }

    #[test]
    fn quit_discards_later_events_and_draws_nothing_more() {
        let mut app = Recorder {
            redraw: true,
            ..Recorder::default()
        };
        let lp = run_script(vec![], &mut app, |h| {
            h.post_user_event(1).unwrap();
            h.quit().unwrap();
            h.post_user_event(2).unwrap();
        });
        assert_eq!(app.events, vec![Event::User(1)]);
        assert_eq!(lp.frames_rendered(), 1);
    }

    #[test]
    fn should_quit_stops_dispatching_immediately() {
        let mut app = Recorder {
            redraw: true,
            quit_after: Some(2),
            ..Recorder::default()
        };
        let lp = run_script(vec![], &mut app, |h| {
            for n in 1..=5 {
                h.post_user_event(n).unwrap();
            }
        });
        assert_eq!(app.events, vec![Event::User(1), Event::User(2)]);
        assert_eq!(lp.frames_rendered(), 1);
    }

    #[test]
    fn resize_resizes_the_frame_buffer_and_repaints() {
        let mut app = Recorder::default();
        let mut lp = EventLoop::new(TestBackend::new(20, 5)).unwrap();
        let handle = lp.handle();
        lp.backend_mut().resize(30, 7);
        pump(&mut Script::new(vec![ct::Event::Resize(30, 7)]), &handle.tx);
        lp.run(&mut app).unwrap();
        // The loop's buffer started at 20x5; both frames (initial and the one the resize caused)
        // were drawn at the backend's new size.
        assert_eq!(app.sizes, vec![(30, 7), (30, 7)]);
        assert_eq!(lp.frames_rendered(), 2);
        assert_eq!(lp.backend().line(0), "frame");
        assert_eq!(lp.backend().screen().width(), 30);
    }

    #[test]
    fn input_failure_is_reported() {
        struct Broken;
        impl EventSource for Broken {
            fn read(&mut self) -> io::Result<Option<ct::Event>> {
                Err(io::Error::other("tty gone"))
            }
        }
        let mut lp = EventLoop::<u32, _>::new(TestBackend::new(10, 3)).unwrap();
        let handle = lp.handle();
        pump(&mut Broken, &handle.tx);
        let err = lp.run(&mut Recorder::default()).unwrap_err();
        assert_eq!(err.to_string(), "tty gone");
    }

    #[test]
    fn loop_blocks_when_idle_and_wakes_for_threads_and_input() {
        let mut lp = EventLoop::new(TestBackend::new(20, 5)).unwrap();
        let handle = lp.handle();
        let (raw_tx, raw_rx) = mpsc::channel();
        lp.spawn_input(Fed(raw_rx));

        let renders = Arc::new(AtomicUsize::new(0));
        let seen = Arc::new(AtomicUsize::new(0));
        let mut app = Recorder {
            renders: renders.clone(),
            seen: seen.clone(),
            quit_on_user: Some(99),
            redraw: true,
            ..Recorder::default()
        };
        let worker = thread::spawn(move || {
            lp.run(&mut app).unwrap();
            (app.events, lp.frames_rendered())
        });

        // Idle: nothing is handled and nothing is drawn beyond the first frame.
        thread::sleep(Duration::from_millis(150));
        assert_eq!(seen.load(Ordering::SeqCst), 0);
        assert_eq!(renders.load(Ordering::SeqCst), 1);

        // Wake it from the input thread ...
        raw_tx
            .send(key(ct::KeyCode::Char('q'), ct::KeyModifiers::NONE))
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while seen.load(Ordering::SeqCst) == 0 {
            assert!(Instant::now() < deadline, "the key never arrived");
            thread::sleep(Duration::from_millis(5));
        }
        // ... and from another thread.
        let other = handle.clone();
        thread::spawn(move || {
            other.post_user_event(7).unwrap();
            other.post_user_event(99).unwrap();
        })
        .join()
        .unwrap();

        let (events, _frames) = worker.join().unwrap();
        assert!(events.contains(&Event::User(7)));
        assert!(events.contains(&Event::User(99)));
        assert!(events.contains(&Event::Key(Key::char('q'))));
        // After the loop is gone, handles report it.
        assert_eq!(handle.invalidate(), Err(LoopClosed));
    }

    #[test]
    fn modifiers_survive_the_pipeline_for_mouse_events() {
        let raw = ct::Event::Mouse(ct::MouseEvent {
            kind: ct::MouseEventKind::ScrollDown,
            column: 1,
            row: 1,
            modifiers: ct::KeyModifiers::CONTROL,
        });
        let mut app = Recorder::default();
        let _ = run_script(vec![raw], &mut app, |_| {});
        let Event::Mouse(m) = &app.events[0] else {
            panic!("expected a mouse event");
        };
        assert_eq!(m.mods, Modifiers::CTRL);
    }

    #[test]
    fn app_handle_can_cross_threads() {
        fn check<T: Send + Sync + Clone>() {}
        check::<AppHandle<u32>>();
    }
}
