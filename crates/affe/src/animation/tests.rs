use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::*;

fn frames(n: usize) -> Vec<String> {
    (0..n).map(|i| format!("frame {i}")).collect()
}

#[test]
fn frames_start_at_the_first_and_wrap_around() {
    let mut f = Frames::new(frames(3));
    assert_eq!((f.current(), f.index(), f.len()), ("frame 0", 0, 3));
    assert_eq!(f.advance(), "frame 1");
    assert_eq!(f.advance(), "frame 2");
    assert_eq!(
        f.advance(),
        "frame 0",
        "after the last frame comes the first"
    );
}

#[test]
fn no_frames_means_one_empty_frame() {
    let mut f = Frames::new(Vec::new());
    assert_eq!(f.current(), "");
    assert_eq!(f.advance(), "");
}

#[test]
fn only_ticks_of_the_own_id_advance_a_hand_driven_animation() {
    let mut a = Animation::new(7, frames(3), Duration::from_millis(500));
    assert_eq!(a.tick(8), None, "a tick of another animation");
    assert_eq!(a.index(), 0);
    assert_eq!(a.tick(7), Some("frame 1"));
    assert_eq!(a.tick(7), Some("frame 2"));
    assert!(!a.is_running(), "nothing runs unless started");
}

#[test]
fn a_stopped_animation_ignores_late_ticks() {
    let mut a = Animation::new(1, frames(2), Duration::from_millis(500));
    a.stop();
    assert_eq!(a.tick(1), None);
    assert_eq!(a.index(), 0);
}

fn wait_for(rx: &mpsc::Receiver<u64>, n: usize) {
    for _ in 0..n {
        rx.recv_timeout(Duration::from_secs(5))
            .expect("the timer ticks");
    }
}

#[test]
fn the_timer_posts_the_id_every_interval_until_stopped() {
    let (tx, rx) = mpsc::channel();
    let mut a = Animation::new(42, frames(2), Duration::from_millis(5));
    a.start(move |id| tx.send(id).is_ok());
    assert!(a.is_running());
    wait_for(&rx, 3);
    a.stop();
    assert!(!a.is_running());
    // Whatever was sent before the stop is the id of this animation; nothing follows.
    let late: Vec<u64> = rx.try_iter().collect();
    assert!(late.iter().all(|&id| id == 42));
    std::thread::sleep(Duration::from_millis(40));
    assert!(rx.try_recv().is_err(), "no tick after stop returned");
}

#[test]
fn stop_returns_at_once_and_releases_the_closure() {
    let marker = Arc::new(AtomicUsize::new(0));
    let held = Arc::clone(&marker);
    let mut ticker = Ticker::start(Duration::from_secs(3600), move || {
        held.fetch_add(1, Ordering::SeqCst);
        true
    });
    assert_eq!(Arc::strong_count(&marker), 2);
    let started = Instant::now();
    ticker.stop();
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "stop does not wait for the interval"
    );
    // The thread was joined, so the closure (and what it captured) is gone: no thread leaks.
    assert_eq!(Arc::strong_count(&marker), 1);
    assert_eq!(marker.load(Ordering::SeqCst), 0, "it never ticked");
    assert!(!ticker.is_running());
}

#[test]
fn the_timer_ends_when_the_receiver_is_gone() {
    let (tx, rx) = mpsc::channel::<u64>();
    let mut a = Animation::new(1, frames(2), Duration::from_millis(2));
    a.start(move |id| tx.send(id).is_ok());
    drop(rx);
    let deadline = Instant::now() + Duration::from_secs(5);
    while a.is_running() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(!a.is_running(), "a closed event loop ends the thread");
}

#[test]
fn dropping_a_running_animation_stops_its_thread() {
    let marker = Arc::new(AtomicUsize::new(0));
    let held = Arc::clone(&marker);
    let mut a = Animation::new(1, frames(2), Duration::from_secs(3600));
    a.start(move |_| {
        held.fetch_add(1, Ordering::SeqCst);
        true
    });
    assert_eq!(Arc::strong_count(&marker), 2);
    drop(a);
    assert_eq!(Arc::strong_count(&marker), 1);
}

#[test]
fn starting_again_replaces_the_timer() {
    let (tx, rx) = mpsc::channel();
    let mut a = Animation::new(3, frames(2), Duration::from_millis(5));
    let tx2 = tx.clone();
    a.start(move |_| tx.send(1).is_ok());
    a.start(move |_| tx2.send(2).is_ok());
    // The first timer is joined by the second `start`: only the second one ticks from here on.
    while rx.try_recv().is_ok() {}
    let _ = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    for v in rx.try_iter() {
        assert_eq!(v, 2);
    }
    a.stop();
}
