//! The worker thread: ticks, idleness, shutdown.

use std::fs;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use super::*;
use crate::file::testutil::TempDir;

/// Counts its runs.
struct Counter(Arc<AtomicUsize>);

impl Task for Counter {
    fn run(&mut self, _ctx: &TaskContext<'_>) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

fn shared() -> Arc<Shared> {
    Shared::new(Rope::from_str("a\n"))
}

#[test]
fn tasks_run_at_once_and_then_every_tick() {
    let runs = Arc::new(AtomicUsize::new(0));
    let worker = spawn(
        shared(),
        vec![Box::new(Counter(Arc::clone(&runs)))],
        Duration::from_millis(20),
        |_| true,
    );
    std::thread::sleep(Duration::from_millis(200));
    worker.shutdown_and_join();
    let n = runs.load(Ordering::SeqCst);
    assert!(
        (3..=11).contains(&n),
        "ran {n} times in 200 ms at 20 ms ticks"
    );
    // Stopped: no run after the join.
    std::thread::sleep(Duration::from_millis(60));
    assert_eq!(runs.load(Ordering::SeqCst), n);
}

#[test]
fn shutdown_does_not_wait_for_the_tick() {
    // A tick of a minute: the thread sleeps on the condition variable and wakes at once.
    let runs = Arc::new(AtomicUsize::new(0));
    let worker = spawn(
        shared(),
        vec![Box::new(Counter(Arc::clone(&runs)))],
        Duration::from_secs(60),
        |_| true,
    );
    while runs.load(Ordering::SeqCst) == 0 {
        std::thread::yield_now();
    }
    std::thread::sleep(Duration::from_millis(20)); // now it sleeps
    let start = Instant::now();
    worker.shutdown_and_join();
    let took = start.elapsed();
    assert!(took < Duration::from_millis(100), "shutdown took {took:?}");
}

#[test]
fn shutdown_returns_at_once_and_the_thread_ends_by_itself() {
    let runs = Arc::new(AtomicUsize::new(0));
    let worker = spawn(
        shared(),
        vec![Box::new(Counter(Arc::clone(&runs)))],
        Duration::from_secs(60),
        |_| true,
    );
    let start = Instant::now();
    worker.shutdown();
    assert!(start.elapsed() < Duration::from_millis(100));
    std::thread::sleep(Duration::from_millis(50));
    assert!(runs.load(Ordering::SeqCst) <= 1);
}

#[test]
fn dropping_the_worker_stops_it() {
    let runs = Arc::new(AtomicUsize::new(0));
    let worker = spawn(
        shared(),
        vec![Box::new(Counter(Arc::clone(&runs)))],
        Duration::from_millis(10),
        |_| true,
    );
    drop(worker);
    std::thread::sleep(Duration::from_millis(50));
    let n = runs.load(Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(80));
    assert_eq!(runs.load(Ordering::SeqCst), n);
}

/// A task that posts one event per run through `post`.
struct Poster;

impl Task for Poster {
    fn run(&mut self, ctx: &TaskContext<'_>) {
        ctx.post(AppEvent::Tick(0));
    }
}

#[test]
fn the_thread_ends_when_the_event_loop_is_gone() {
    let (tx, rx) = mpsc::channel();
    let worker = spawn(
        shared(),
        vec![Box::new(Poster)],
        Duration::from_millis(5),
        move |event| tx.send(event).is_ok(),
    );
    assert!(rx.recv_timeout(Duration::from_secs(1)).is_ok());
    drop(rx); // the loop's channel is gone: the next post fails and ends the thread
    // The thread holds the second reference to the stop signal until it ends.
    let start = Instant::now();
    while Arc::strong_count(&worker.signal) > 1 && start.elapsed() < Duration::from_secs(1) {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        Arc::strong_count(&worker.signal),
        1,
        "the thread is still running"
    );
    worker.shutdown_and_join();
}

#[test]
fn idle_ticks_post_nothing() {
    // The real check on an unchanged file with a fast tick: no event over many ticks.
    let dir = TempDir::new();
    let path = dir.join("f.txt");
    fs::write(&path, "text\n").unwrap();
    let events = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&events);
    let shared = Shared::new(Rope::from_str("text\n"));
    let worker = spawn(
        shared,
        vec![Box::new(ExternalChanges::new(path))],
        Duration::from_millis(10),
        move |_| {
            counter.fetch_add(1, Ordering::SeqCst);
            true
        },
    );
    std::thread::sleep(Duration::from_millis(300));
    worker.shutdown_and_join();
    assert_eq!(events.load(Ordering::SeqCst), 0);
}

#[test]
fn a_change_is_posted_once() {
    let dir = TempDir::new();
    let path = dir.join("f.txt");
    fs::write(&path, "text\n").unwrap();
    let (tx, rx) = mpsc::channel();
    let shared = Shared::new(Rope::from_str("text\n"));
    let worker = spawn(
        Arc::clone(&shared),
        vec![Box::new(ExternalChanges::starting_at(
            path.clone(),
            Signature::of(&path),
            Instant::now(),
        ))],
        Duration::from_millis(10),
        move |event| tx.send(event).is_ok(),
    );
    std::thread::sleep(Duration::from_millis(50));
    assert!(rx.try_recv().is_err());
    fs::write(&path, "text, and more\n").unwrap();
    let AppEvent::ExternalChange(change) = rx.recv_timeout(Duration::from_secs(2)).unwrap() else {
        panic!("not an external change");
    };
    assert_eq!(change.disk.to_string(), "text, and more\n");
    // The UI takes it over as the saved text; nothing more is posted.
    shared.set_saved(change.disk);
    std::thread::sleep(Duration::from_millis(100));
    assert!(rx.try_recv().is_err());
    worker.shutdown_and_join();
}

#[test]
fn the_snapshot_belongs_together() {
    let shared = shared();
    let first = shared.snapshot();
    assert_eq!(first.saved.to_string(), "a\n");
    assert!(first.editor_focused && !first.save_in_progress);

    shared.set_saved(Rope::from_str("b\n"));
    shared.set_editor_focused(false);
    shared.set_save_in_progress(true);
    let second = shared.snapshot();
    assert_eq!(second.generation, first.generation + 1);
    assert_eq!(second.saved.to_string(), "b\n");
    assert!(!second.editor_focused && second.save_in_progress);
}

#[test]
fn the_published_text_and_its_revision_belong_together() {
    let shared = shared();
    // Before the editor publishes anything: the saved text at revision 0.
    let (text, revision) = shared.text();
    assert_eq!((text.to_string(), revision), ("a\n".to_owned(), 0));
    shared.set_text(Rope::from_str("typed\n"), 7);
    let (text, revision) = shared.text();
    assert_eq!((text.to_string(), revision), ("typed\n".to_owned(), 7));
    // The saved text and its generation are separate.
    assert_eq!(shared.snapshot().saved.to_string(), "a\n");
    assert_eq!(shared.generation(), 0);
}
