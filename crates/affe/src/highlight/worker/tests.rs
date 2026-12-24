//! Tests of the worker: the core driven step by step (ordering, stale revisions, priorities,
//! preemption) and the thread with a channel as the sink (the stand-in for the event loop's
//! `AppHandle`).

use std::sync::mpsc;
use std::time::{Duration, Instant};

use igel::TextBuffer;

use super::*;
use crate::highlight::assets::{syntaxes, theme};

const TIMEOUT: Duration = Duration::from_secs(60);

fn python_text(lines: usize) -> String {
    let mut text = String::new();
    for i in 0..lines / 4 {
        text.push_str(&format!(
            "def func_{i}(a, b):\n    # compute {i}\n    s = \"value {i}\" + str(a)\n    return s\n"
        ));
    }
    text
}

fn core() -> WorkerCore {
    WorkerCore::new(syntaxes(), theme())
}

fn detect(path: &str) -> Request {
    Request::Detect(DetectRequest {
        path: path.to_owned(),
        first_line: String::new(),
        scan: None,
    })
}

/// The edits of `buffer` since `seen`, as an update request for `viewport`.
fn update(buffer: &TextBuffer, seen: Option<u64>, viewport: Range<usize>) -> Request {
    Request::Update(Box::new(UpdateRequest {
        revision: buffer.revision(),
        rope: buffer.rope().clone(),
        edits: seen.and_then(|rev| buffer.edits_since(rev).ok()),
        viewport,
    }))
}

#[test]
fn detect_then_update_gives_the_spans_of_the_viewport() {
    let buffer = TextBuffer::new(&python_text(100));
    let mut core = core();
    assert_eq!(core.handle(detect("a.py")), Flow::Continue);
    assert!(core.reply().is_none(), "nothing to answer before an update");
    core.handle(update(&buffer, None, 4..20));
    let reply = core.reply().expect("an update is answered");
    assert_eq!(
        (reply.revision, reply.first_line, reply.lines.len()),
        (0, 4, 16)
    );
    assert!(reply.exact);
    assert!(reply.lines.iter().all(|l| !l.is_empty()));
    assert!(!reply.styles.is_empty());
    assert_eq!(reply.epoch, 1);
    assert!(core.reply().is_none(), "one reply per update");
}

#[test]
fn only_the_newest_of_several_queued_updates_is_answered() {
    let mut buffer = TextBuffer::new(&python_text(100));
    let mut core = core();
    core.handle(detect("a.py"));
    core.handle(update(&buffer, None, 0..10));
    let mut seen = buffer.revision();
    buffer.insert("\"\"\"\n"); // revision 1: opens a docstring
    core.handle(update(&buffer, Some(seen), 0..10));
    seen = buffer.revision();
    buffer.move_doc_end();
    buffer.insert("# end");
    core.handle(update(&buffer, Some(seen), 0..10));
    let reply = core.reply().unwrap();
    assert_eq!(
        reply.revision, 2,
        "replies for revisions 0 and 1 are never made"
    );
    assert!(core.reply().is_none());

    // The edits of the skipped updates were applied: the result is right for the final text.
    let mut fresh = core_with(&buffer, "a.py");
    let expected = fresh.reply().unwrap();
    assert_eq!(reply.lines.len(), expected.lines.len());
    for (a, b) in reply.lines.iter().zip(&expected.lines) {
        assert_eq!(a.len(), b.len());
    }
}

/// A core that has been given `buffer` from scratch.
fn core_with(buffer: &TextBuffer, path: &str) -> WorkerCore {
    let mut core = core();
    core.handle(detect(path));
    core.handle(update(buffer, None, 0..10));
    core
}

#[test]
fn the_viewport_is_answered_before_the_rest_of_the_file_is_parsed() {
    let buffer = TextBuffer::new(&python_text(5000));
    let mut core = core_with(&buffer, "a.py");
    let reply = core.reply().unwrap();
    assert!(reply.exact);
    assert!(
        core.lines_parsed() <= 10,
        "only the viewport is parsed first, not {}",
        core.lines_parsed()
    );
    assert!(core.has_background_work());

    // Slices extend the pass; no reply is made while the viewport is exact.
    while core.has_background_work() {
        assert!(core.background(Budget::lines(500)).is_none());
    }
    assert!(core.lines_parsed() >= 5000);
}

#[test]
fn a_jump_gets_an_approximate_reply_and_then_the_exact_one() {
    let text = python_text(8000);
    let buffer = TextBuffer::new(&text);
    let mut core = core();
    core.handle(detect("a.py"));
    core.handle(update(&buffer, None, 7900..7940));
    let approximate = core.reply().unwrap();
    assert!(!approximate.exact);
    assert_eq!(approximate.first_line, 7900);
    assert!(core.lines_parsed() <= 200 + 40, "{}", core.lines_parsed());

    let mut exact = None;
    while exact.is_none() {
        assert!(core.has_background_work(), "the exact reply never came");
        exact = core.background(Budget::lines(1000));
    }
    let exact = exact.unwrap();
    assert!(exact.exact);
    assert_eq!((exact.revision, exact.first_line), (0, 7900));
    assert_eq!(exact.lines.len(), 40);
    // No more replies afterwards.
    while core.has_background_work() {
        assert!(core.background(Budget::lines(1000)).is_none());
    }
}

#[test]
fn a_newer_update_preempts_the_background_pass() {
    let mut buffer = TextBuffer::new(&python_text(20_000));
    let mut core = core_with(&buffer, "a.py");
    core.reply().unwrap();
    // The pass is under way...
    core.background(Budget::lines(300));
    let parsed = core.lines_parsed();
    assert!(core.has_background_work());

    // ...when the user types at the end of the file and scrolls there.
    let seen = buffer.revision();
    buffer.move_doc_end();
    buffer.insert("x");
    core.handle(update(&buffer, Some(seen), 19_960..20_001));
    // The answer comes first, without waiting for the pass to go on.
    assert!(core.has_background_work(), "the reply is owed");
    let reply = core.reply().unwrap();
    assert_eq!(reply.revision, 1);
    assert_eq!(reply.first_line, 19_960);
    assert!(!reply.exact, "the pass has only reached line {parsed}");
    assert!(core.lines_parsed() - parsed <= 250);
}

#[test]
fn a_syntax_change_is_a_new_epoch_and_is_answered_again() {
    let buffer = TextBuffer::new("x = 1\nint y;\n");
    let mut core = core_with(&buffer, "a.py");
    let first = core.reply().unwrap();
    // The same syntax again: nothing happens.
    core.handle(detect("b.py"));
    assert!(core.reply().is_none());
    // A different one: new epoch, new answer.
    core.handle(detect("a.c"));
    let second = core.reply().expect("the syntax changed");
    assert_eq!(second.epoch, first.epoch + 1);
    assert_eq!(second.revision, first.revision);
}

#[test]
fn shutdown_stops_the_core() {
    assert_eq!(core().handle(Request::Shutdown), Flow::Stop);
}

// ----- the thread -------------------------------------------------------------------------

fn wait_until_finished(handle: &JoinHandle<()>) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !handle.is_finished() {
        assert!(Instant::now() < deadline, "the worker thread did not stop");
        thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn the_thread_answers_updates_and_stops_when_the_client_is_dropped() {
    let (tx, rx) = mpsc::channel();
    let (client, handle) = spawn_joinable(move |reply| tx.send(reply).is_ok());
    let mut buffer = TextBuffer::new(&python_text(200));
    client.send(detect("a.py"));
    client.send(update(&buffer, None, 0..30));
    let reply = rx.recv_timeout(TIMEOUT).expect("the first reply");
    assert_eq!(
        (reply.revision, reply.first_line, reply.lines.len()),
        (0, 0, 30)
    );
    assert!(reply.exact);

    let seen = buffer.revision();
    buffer.insert("x");
    client.send(update(&buffer, Some(seen), 0..30));
    // Replies for revisions older than 1 may only come before the one for revision 1.
    loop {
        let reply = rx.recv_timeout(TIMEOUT).expect("the reply for the edit");
        if reply.revision == 1 {
            break;
        }
    }
    drop(client);
    wait_until_finished(&handle);
}

#[test]
fn the_thread_extends_the_exact_region_on_its_own_and_reports_it() {
    let (tx, rx) = mpsc::channel();
    let (client, handle) = spawn_joinable(move |reply| tx.send(reply).is_ok());
    let buffer = TextBuffer::new(&python_text(6000));
    client.send(detect("a.py"));
    client.send(update(&buffer, None, 5900..5940));
    let first = rx.recv_timeout(TIMEOUT).unwrap();
    assert!(
        !first.exact,
        "a jump into unparsed text is approximate first"
    );
    let exact = loop {
        let reply = rx
            .recv_timeout(TIMEOUT)
            .expect("the exact reply must follow");
        if reply.exact {
            break reply;
        }
    };
    assert_eq!((exact.revision, exact.first_line), (0, 5900));
    // Then it is quiet: the pass finishes and the thread sleeps.
    assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
    client.send(Request::Shutdown);
    wait_until_finished(&handle);
}

#[test]
fn the_thread_stops_when_nobody_listens_to_the_replies() {
    let (client, handle) = spawn_joinable(|_| false);
    let buffer = TextBuffer::new("x = 1\n");
    client.send(detect("a.py"));
    client.send(update(&buffer, None, 0..5));
    wait_until_finished(&handle);
    assert!(!client.send(Request::Shutdown) || handle.is_finished());
}
