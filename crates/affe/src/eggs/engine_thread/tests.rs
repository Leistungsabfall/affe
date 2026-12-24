use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::*;
use crate::eggs::sunfish::{MATE_LOWER, MATE_UPPER};

fn channel_sink() -> (
    impl FnMut(ChessMove) -> bool + Send + 'static,
    mpsc::Receiver<ChessMove>,
) {
    let (tx, rx) = mpsc::channel();
    (move |answer| tx.send(answer).is_ok(), rx)
}

const WAIT: Duration = Duration::from_secs(20);

fn start() -> Position {
    Position::initial()
}

#[test]
fn a_request_is_answered_with_its_id_and_a_legal_move() {
    let (sink, rx) = channel_sink();
    let mut client = spawn(sink);
    let pos = start().make_move(Move::parse("e2e4").unwrap());
    let id = client
        .think(pos, vec![start(), pos], Budget::depth(3))
        .unwrap();
    let answer = rx.recv_timeout(WAIT).expect("an answer");
    assert_eq!(answer.id, id);
    let mv = answer.mv.expect("a move");
    assert!(pos.is_legal(mv), "{mv}");
    assert_eq!(answer.depth, 3);
    assert_eq!(answer.stop, StopReason::Depth);
    assert!(answer.nodes > 0);
    // The move is shown rotated back: Black's reply starts on Black's side of the board.
    let shown = answer.displayed().unwrap();
    assert_eq!(shown, mv.rotated());
    assert!(shown.render().as_bytes()[1] >= b'5', "{shown}");
}

#[test]
fn requests_are_served_in_order_with_increasing_ids() {
    let (sink, rx) = channel_sink();
    let mut client = spawn(sink);
    let pos = start();
    let a = client.think(pos, vec![pos], Budget::easy()).unwrap();
    let b = client.think(pos, vec![pos], Budget::easy()).unwrap();
    assert!(b > a);
    assert_eq!(rx.recv_timeout(WAIT).unwrap().id, a);
    assert_eq!(rx.recv_timeout(WAIT).unwrap().id, b);
}

#[test]
fn the_answer_matches_a_direct_search_with_the_same_budget() {
    let (sink, rx) = channel_sink();
    let mut client = spawn(sink);
    let pos = start().make_move(Move::parse("d2d4").unwrap());
    client.think(pos, vec![start(), pos], Budget::depth(3));
    let answer = rx.recv_timeout(WAIT).unwrap();
    let direct = Searcher::new().think(&pos, &[start(), pos], &Budget::depth(3), None);
    assert_eq!((answer.mv, answer.score), (direct.mv, direct.score));
}

#[test]
fn the_thread_finds_a_mate_and_reports_it() {
    let (sink, rx) = channel_sink();
    let mut client = spawn(sink);
    let pos = Position::from_fen("6k1/5ppp/8/8/8/8/5PPP/R5K1 w - - 0 1").unwrap();
    client.think(pos, vec![pos], Budget::depth(3));
    let answer = rx.recv_timeout(WAIT).unwrap();
    assert_eq!(answer.mv.unwrap().render(), "a1a8");
    assert!(answer.score >= MATE_LOWER && answer.score <= MATE_UPPER);
}

#[test]
fn cancel_ends_the_search_and_no_answer_is_posted() {
    let (sink, rx) = channel_sink();
    let mut client = spawn(sink);
    let pos =
        Position::from_fen("r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1")
            .unwrap();
    // A search that would run for minutes.
    client.think(pos, vec![pos], Budget::depth(999));
    std::thread::sleep(Duration::from_millis(100));
    let start = Instant::now();
    client.cancel();
    // The worker is free again: the next request is answered promptly.
    let next = client.think(pos, vec![pos], Budget::easy()).unwrap();
    let answer = rx.recv_timeout(WAIT).expect("the next answer");
    assert_eq!(answer.id, next, "the cancelled search posted nothing");
    assert!(start.elapsed() < Duration::from_secs(5));
}

#[test]
fn a_request_cancelled_before_its_turn_is_skipped() {
    let (sink, rx) = channel_sink();
    let mut client = spawn(sink);
    let pos = start();
    client.think(pos, vec![pos], Budget::depth(2));
    client.cancel();
    // `think` makes a fresh flag, so the cancel above applied to the first request only.
    let second = client.think(pos, vec![pos], Budget::depth(2)).unwrap();
    let answer = rx.recv_timeout(WAIT).unwrap();
    assert!(answer.id == second || rx.recv_timeout(WAIT).unwrap().id == second);
}

#[test]
fn dropping_the_client_stops_a_running_search_and_joins_the_thread_promptly() {
    let (sink, _rx) = channel_sink();
    let mut client = spawn(sink);
    let pos =
        Position::from_fen("r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1")
            .unwrap();
    client.think(pos, vec![pos], Budget::depth(999));
    std::thread::sleep(Duration::from_millis(50));
    assert!(client.is_running());
    let start = Instant::now();
    drop(client);
    assert!(
        start.elapsed() < Duration::from_secs(1),
        "closing waits for no search: {:?}",
        start.elapsed()
    );
}

#[test]
fn an_idle_thread_stops_when_the_client_is_dropped() {
    let (sink, rx) = channel_sink();
    let client = spawn(sink);
    drop(client);
    // The sink (and its sender) went away with the thread.
    assert!(matches!(
        rx.recv_timeout(WAIT),
        Err(mpsc::RecvTimeoutError::Disconnected)
    ));
}

#[test]
fn a_sink_that_refuses_ends_the_thread() {
    let mut client = spawn(|_| false);
    let pos = start();
    client.think(pos, vec![pos], Budget::easy());
    let deadline = Instant::now() + WAIT;
    while client.is_running() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!client.is_running());
    // Asking a dead thread does not panic.
    assert_eq!(client.think(pos, vec![pos], Budget::easy()), None);
}

#[test]
fn the_thread_keeps_its_tables_between_requests_like_python() {
    // Two searches of the same position with the same depth give the same answer even though
    // the second one starts with the first one's killer moves.
    let (sink, rx) = channel_sink();
    let mut client = spawn(sink);
    let pos = start().make_move(Move::parse("e2e4").unwrap());
    client.think(pos, vec![start(), pos], Budget::depth(3));
    client.think(pos, vec![start(), pos], Budget::depth(3));
    let (a, b) = (
        rx.recv_timeout(WAIT).unwrap(),
        rx.recv_timeout(WAIT).unwrap(),
    );
    assert_eq!(a.mv, b.mv);
}
