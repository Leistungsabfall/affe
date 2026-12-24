//! Tests of the highlight cache and of the editor with a highlighter attached, on a virtual
//! terminal: the first frame is plain, spans appear when a reply is merged, typing keeps the
//! colours, selections stay visible, and requests are coalesced and sent when they should be.

use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use igel::widgets::MemoryClipboard;
use igel::{Color, Key, KeyCode, Style, TextBuffer, Ui, WidgetId};

use super::*;
use crate::clipboard::SharedClipboard;
use crate::editor::EditorView;
use crate::editor::margins::{LINE_PREFIX_WIDTH, line_number_width};
use crate::editor::save::StripAll;
use crate::file::testutil::TempDir;
use crate::highlight::spans::Span;
use crate::highlight::worker::{self, HighlightClient};
use crate::testutil::Harness;
use crate::theme::affe_stylesheet;

const TIMEOUT: Duration = Duration::from_secs(60);

// ----- the cache -----------------------------------------------------------------------------

fn span(start: u16, end: u16) -> Span {
    Span {
        start,
        end,
        style: 0,
        is_comment: false,
    }
}

fn red() -> Style {
    Style::new().with_fg(Color::Rgb(255, 0, 0))
}

fn reply(
    epoch: u64,
    revision: u64,
    first_line: usize,
    lines: &[&[(u16, u16)]],
    exact: bool,
) -> HighlightReply {
    HighlightReply {
        epoch,
        revision,
        first_line,
        lines: lines
            .iter()
            .map(|l| l.iter().map(|&(s, e)| span(s, e)).collect())
            .collect(),
        exact,
        styles: Arc::from([red()].as_slice()),
    }
}

fn ranges(cache: &HighlightCache, line: usize) -> Option<Vec<(u16, u16)>> {
    cache
        .line(line)
        .map(|spans| spans.iter().map(|s| (s.start, s.end)).collect())
}

/// A buffer, a cache in step with it, and the edits not yet given to the cache.
struct Tracked {
    buffer: TextBuffer,
    cache: HighlightCache,
    seen: u64,
}

impl Tracked {
    fn new(text: &str, first_line: usize, lines: &[&[(u16, u16)]]) -> Tracked {
        let buffer = TextBuffer::new(text);
        let mut cache = HighlightCache::default();
        assert!(cache.merge(reply(1, 0, first_line, lines, true), &[]));
        Tracked {
            buffer,
            cache,
            seen: 0,
        }
    }

    fn sync(&mut self) {
        let edits = self.buffer.edits_since(self.seen).unwrap();
        self.cache.apply_edits(&edits);
        self.seen = self.buffer.revision();
    }
}

#[test]
fn typing_in_a_line_stretches_its_spans_and_leaves_other_lines_alone() {
    let mut t = Tracked::new("def f\nx = 1\n", 0, &[&[(0, 3), (3, 4), (4, 5)], &[(0, 1)]]);
    t.buffer.set_cursor(2);
    t.buffer.type_char('X');
    t.sync();
    assert_eq!(ranges(&t.cache, 0), Some(vec![(0, 4), (4, 5), (5, 6)]));
    assert_eq!(ranges(&t.cache, 1), Some(vec![(0, 1)]));
}

#[test]
fn lines_after_an_inserted_line_move_down() {
    let mut t = Tracked::new("a\nb\nc\n", 0, &[&[(0, 1)], &[(0, 2)], &[(0, 3)], &[]]);
    t.buffer.set_cursor(0);
    t.buffer.insert("new\nlines\n");
    t.sync();
    // The old first line is now line 2 etc.; the new lines have nothing yet.
    assert_eq!(ranges(&t.cache, 0), None);
    assert_eq!(ranges(&t.cache, 1), None);
    assert_eq!(ranges(&t.cache, 2), Some(vec![(0, 1)]));
    assert_eq!(ranges(&t.cache, 3), Some(vec![(0, 2)]));
    assert_eq!(ranges(&t.cache, 4), Some(vec![(0, 3)]));
}

#[test]
fn deleting_lines_drops_theirs_and_moves_the_rest_up() {
    let mut t = Tracked::new(
        "a\nb\nc\nd\n",
        0,
        &[&[(0, 1)], &[(0, 2)], &[(0, 3)], &[(0, 4)]],
    );
    // Delete "b\nc\n" (lines 1 and 2).
    t.buffer.delete_range(2..6);
    t.sync();
    assert_eq!(t.buffer.text(), "a\nd\n");
    assert_eq!(ranges(&t.cache, 0), Some(vec![(0, 1)]));
    assert_eq!(ranges(&t.cache, 1), Some(vec![(0, 4)]));
    assert_eq!(ranges(&t.cache, 2), None);
}

#[test]
fn enter_splits_the_spans_of_the_line() {
    let mut t = Tracked::new("ab cd\n", 0, &[&[(0, 2), (3, 5)], &[]]);
    t.buffer.set_cursor(3);
    t.buffer.insert("\n    "); // Enter with an auto-indent of 4
    t.sync();
    assert_eq!(ranges(&t.cache, 0), Some(vec![(0, 2)]));
    assert_eq!(ranges(&t.cache, 1), Some(vec![(4, 6)]));
}

#[test]
fn edits_above_the_window_shift_its_numbering() {
    let mut t = Tracked::new("0\n1\n2\n3\n", 2, &[&[(0, 1)], &[(0, 2)]]);
    t.buffer.set_cursor(0);
    t.buffer.insert("x\n");
    t.sync();
    assert_eq!(ranges(&t.cache, 2), None);
    assert_eq!(ranges(&t.cache, 3), Some(vec![(0, 1)]));
    assert_eq!(ranges(&t.cache, 4), Some(vec![(0, 2)]));
}

#[test]
fn replies_are_ordered_by_epoch_and_revision_only() {
    let mut cache = HighlightCache::default();
    assert!(cache.merge(reply(1, 5, 0, &[&[(0, 1)]], true), &[]));
    // The same text, another viewport, approximate: accepted (it is later and about what is on
    // screen now), and so is the exact result that follows.
    assert!(cache.merge(reply(1, 5, 90, &[&[(0, 2)]], false), &[]));
    assert!(cache.merge(reply(1, 5, 90, &[&[(0, 3)]], true), &[]));
    assert_eq!(ranges(&cache, 90), Some(vec![(0, 3)]));
    // An older revision is dropped even if exact.
    assert!(!cache.merge(reply(1, 4, 90, &[&[(0, 4)]], true), &[]));
    assert_eq!(ranges(&cache, 90), Some(vec![(0, 3)]));
    // A newer revision wins even if approximate.
    assert!(cache.merge(reply(1, 6, 90, &[&[(0, 5)]], false), &[]));
    // A new syntax wins over everything of the old one, whatever the revision.
    assert!(cache.merge(reply(2, 1, 90, &[&[(0, 6)]], false), &[]));
    assert!(!cache.merge(reply(1, 9, 90, &[&[(0, 7)]], true), &[]));
    assert_eq!(ranges(&cache, 90), Some(vec![(0, 6)]));
}

#[test]
fn a_reply_for_an_older_revision_is_brought_up_to_date_with_the_edits_since() {
    let mut buffer = TextBuffer::new("ab\ncd\n");
    buffer.set_cursor(0);
    buffer.insert("x\n"); // revision 1
    let edits = buffer.edits_since(0).unwrap();
    let mut cache = HighlightCache::default();
    // The reply is for revision 0 (lines "ab", "cd"); the buffer is at revision 1.
    assert!(cache.merge(reply(1, 0, 0, &[&[(0, 2)], &[(0, 2)]], true), &edits));
    assert_eq!(ranges(&cache, 0), None);
    assert_eq!(ranges(&cache, 1), Some(vec![(0, 2)]));
    assert_eq!(ranges(&cache, 2), Some(vec![(0, 2)]));
}

#[test]
fn a_reply_replaces_the_whole_window() {
    let mut cache = HighlightCache::default();
    cache.merge(reply(1, 0, 0, &[&[(0, 1)], &[(0, 1)]], true), &[]);
    cache.merge(reply(1, 1, 5, &[&[(0, 2)]], true), &[]);
    assert_eq!(ranges(&cache, 0), None);
    assert_eq!(ranges(&cache, 5), Some(vec![(0, 2)]));
    assert_eq!(cache.style(0), Some(red()));
    assert_eq!(cache.style(1), None);
    cache.clear();
    assert!(cache.is_empty());
}

// ----- the editor ------------------------------------------------------------------------------

struct Fixture {
    h: Harness<Ui<()>>,
    id: WidgetId,
    left: u16,
}

impl Fixture {
    fn new(path: &str, text: &str, width: u16, height: u16) -> Fixture {
        let editor = EditorView::new(
            path,
            text,
            false,
            SharedClipboard::new(MemoryClipboard::new()),
        );
        // The line numbers and the 2-column git prefix.
        let left = line_number_width(editor.buffer().line_count()) + LINE_PREFIX_WIDTH;
        let mut ui = Ui::new();
        ui.set_stylesheet(affe_stylesheet());
        let id = ui.add(editor);
        ui.set_root(id);
        ui.focus(id);
        Fixture {
            h: Harness::new(ui, width + left + 2, height),
            id,
            left,
        }
    }

    fn editor_mut(&mut self) -> &mut EditorView {
        self.h.app.get_mut::<EditorView>(self.id).unwrap()
    }

    /// Moves the cursor to the end of the text, where it is on no word: with the cursor on a
    /// word, the word-under-cursor overlay would recolour it and hide the syntax colours these
    /// tests look at.
    fn park_cursor(&mut self) {
        self.editor_mut().buffer_mut().move_doc_end();
        self.h.draw();
    }

    /// Attaches a real worker; its replies arrive on the returned channel (the stand-in for the
    /// event loop).
    fn with_worker(&mut self) -> Receiver<HighlightReply> {
        let (tx, rx) = mpsc::channel();
        let client = worker::spawn(move |reply| tx.send(reply).is_ok());
        self.editor_mut().attach_highlighter(client);
        self.h.draw();
        rx
    }

    /// Attaches a client that only records the requests.
    fn with_recorder(&mut self) -> Receiver<Request> {
        let (tx, rx) = mpsc::channel();
        self.editor_mut()
            .attach_highlighter(HighlightClient::from_sender(tx));
        self.h.draw();
        rx
    }

    /// Merges the next reply of the worker and redraws.
    fn merge_next(&mut self, rx: &Receiver<HighlightReply>) -> HighlightReply {
        let reply = rx.recv_timeout(TIMEOUT).expect("a reply of the worker");
        assert!(self.editor_mut().apply_highlight(reply.clone()));
        self.h.draw();
        reply
    }

    fn style(&self, col: u16, row: u16) -> Style {
        self.h.tb.style_at(self.left + col, row)
    }

    /// The editor's default text style (a cell far right of the text).
    fn base(&self) -> Style {
        let (w, _) = igel::terminal::Backend::size(&self.h.tb).unwrap();
        self.h.tb.style_at(w - 3, 0)
    }
}

const PYTHON: &str = "def f(x):\n    return x  # TODO\ns = \"text\"\n";

#[test]
fn the_first_frame_is_plain_and_spans_appear_after_the_reply() {
    let mut f = Fixture::new("test.py", PYTHON, 30, 6);
    f.park_cursor();
    let rx = f.with_worker();
    // Drawn at once, before the worker has said anything: default style everywhere.
    assert_eq!(
        f.h.lines()[0].trim_end(),
        format!(
            "{:>w$}   def f(x):",
            1,
            w = usize::from(f.left - LINE_PREFIX_WIDTH - 1)
        )
    );
    let base = f.base();
    assert_eq!(base.fg, Some(Color::Rgb(0xcc, 0xcc, 0xcc)));
    for col in 0..9 {
        assert_eq!(f.style(col, 0), base, "column {col} before the reply");
    }

    let reply = f.merge_next(&rx);
    assert!(reply.exact);
    // `def` is a keyword, `f` a function name, and so on: different foreground colours; the
    // background stays Affe's.
    let (kw, name) = (f.style(0, 0), f.style(4, 0));
    assert_ne!(kw.fg, base.fg);
    assert_ne!(name.fg, kw.fg);
    assert_eq!(kw.bg, base.bg);
    assert!(matches!(kw.fg, Some(Color::Rgb(..))));
    // The comment on line 1 has the comment colour; the code before it does not.
    assert_ne!(f.style(16, 1).fg, f.style(4, 1).fg);
    assert_ne!(f.style(16, 1).fg, base.fg);
    // The text itself did not change.
    assert!(f.h.lines()[0].ends_with("def f(x):"));
}

#[test]
fn a_selection_stays_visible_over_highlighted_text() {
    let mut f = Fixture::new("test.py", PYTHON, 30, 6);
    f.park_cursor();
    let rx = f.with_worker();
    f.merge_next(&rx);
    let keyword = f.style(0, 0);
    // "def f": the cursor ends on `(`, so the word under it is `f` (a selection counts the word
    // that touches the cursor from the left), which is not the keyword.
    f.editor_mut().buffer_mut().select(0, 5);
    f.h.draw();
    let selected = f.style(0, 0);
    assert_eq!(
        selected.reverse,
        Some(true),
        "the selection is reverse video"
    );
    assert_eq!(selected.fg, keyword.fg, "on top of the syntax colour");
    // Not selected: still highlighted, not reversed.
    assert_ne!(f.style(5, 0).reverse, Some(true));
}

#[test]
fn todo_is_highlighted_in_comments_only() {
    let text = "todo = 1\ns = \"TODO\"  # ToDo: fix\n";
    let mut f = Fixture::new("test.py", text, 30, 4);
    f.park_cursor();
    let rx = f.with_worker();
    f.merge_next(&rx);
    let is_todo = |s: Style| {
        s.fg == Some(Color::Rgb(0x44, 0x44, 0x44)) && s.bg == Some(Color::Rgb(0xee, 0xee, 0x00))
    };
    let todo_columns = |f: &Fixture, row: u16| -> Vec<u16> {
        (0..30).filter(|&c| is_todo(f.style(c, row))).collect()
    };
    // The name `todo` and the string "TODO" are code; the `ToDo` of the comment is not.
    assert!(todo_columns(&f, 0).is_empty());
    assert_eq!(todo_columns(&f, 1), [14, 15, 16, 17]);
    insta::assert_snapshot!(f.h.snapshot());
}

#[test]
fn typing_keeps_the_colours_until_the_reply_arrives() {
    let mut f = Fixture::new("test.py", PYTHON, 30, 6);
    f.park_cursor();
    let rx = f.with_worker();
    f.merge_next(&rx);
    let keyword = f.style(0, 0);
    let paren = f.style(5, 0);

    // Type at the end of `def`, and again in the middle of it; the worker's answers wait in
    // the channel and are not merged: only the cache's own upkeep is visible.
    f.editor_mut().buffer_mut().set_cursor(3);
    f.h.key(Key::char('a'));
    f.h.key(Key::char('b'));
    assert!(f.h.lines()[0].ends_with("defab f(x):"));
    for col in 0..5 {
        assert_eq!(f.style(col, 0), keyword, "column {col}");
    }
    // The rest of the line moved with the text, colours included.
    assert_eq!(f.style(7, 0), paren);

    // A new line above shifts the colours of the lines below it.
    let comment = f.style(16, 1);
    f.editor_mut().buffer_mut().move_doc_start();
    f.h.press(KeyCode::Enter);
    assert_eq!(f.style(16, 2), comment);
}

#[test]
fn later_replies_replace_the_guess() {
    let mut f = Fixture::new("test.py", PYTHON, 30, 6);
    let rx = f.with_worker();
    f.merge_next(&rx);
    f.editor_mut().buffer_mut().set_cursor(0);
    f.h.type_text("x = \"\"\"");
    // Everything after the opening quotes is a string for the real highlighter; the guess
    // still has the old colours.
    let guess = f.style(16, 1);
    loop {
        let reply = rx.recv_timeout(TIMEOUT).unwrap();
        if reply.revision == 7 && reply.exact {
            f.editor_mut().apply_highlight(reply);
            break;
        }
    }
    f.h.draw();
    assert_ne!(f.style(16, 1), guess);
}

#[test]
fn a_jump_shows_the_approximation_even_after_an_exact_result_for_the_old_viewport() {
    // Enough lines that the end of the file is a jump away from a worker that has barely started.
    let text: String = (0..30_000)
        .map(|i| format!("def f{i}(a): return a\n"))
        .collect();
    let mut f = Fixture::new("test.py", &text, 30, 6);
    let rx = f.with_worker();
    f.merge_next(&rx);
    assert_ne!(
        f.style(0, 0).fg,
        f.base().fg,
        "the top of the file is highlighted"
    );
    f.h.key(Key::ctrl(KeyCode::End));
    // The reply for the new viewport is merged (it is approximate: the worker has not parsed 30 000
    // lines yet, not even in a release build), and the text gets colours at once.
    let reply = f.merge_next(&rx);
    assert!(!reply.exact);
    assert!(reply.first_line > 29_000);
    assert_ne!(f.style(0, 1).fg, f.base().fg);
}

#[test]
fn text_typed_on_a_new_last_line_is_coloured_by_the_reply() {
    let mut f = Fixture::new("test.py", "x = 1\n", 30, 6);
    let rx = f.with_worker();
    f.merge_next(&rx);
    f.editor_mut().buffer_mut().move_doc_end();
    f.h.type_text("while");
    // No spans for the new line yet: default style.
    assert_eq!(f.style(0, 1), f.base());
    loop {
        let reply = rx.recv_timeout(TIMEOUT).unwrap();
        let last = reply.revision == 5;
        f.editor_mut().apply_highlight(reply);
        if last {
            break;
        }
    }
    f.h.draw();
    assert_ne!(f.style(0, 1).fg, f.base().fg, "`while` is a keyword");
}

// ----- requests ----------------------------------------------------------------------------

fn drain(rx: &Receiver<Request>) -> Vec<Request> {
    rx.try_iter().collect()
}

fn updates(requests: &[Request]) -> Vec<&UpdateRequest> {
    requests
        .iter()
        .filter_map(|r| match r {
            Request::Update(u) => Some(&**u),
            _ => None,
        })
        .collect()
}

fn detects(requests: &[Request]) -> Vec<&DetectRequest> {
    requests
        .iter()
        .filter_map(|r| match r {
            Request::Detect(d) => Some(d),
            _ => None,
        })
        .collect()
}

#[test]
fn the_first_frame_sends_the_syntax_query_and_the_viewport_once() {
    let mut f = Fixture::new("test.py", PYTHON, 30, 6);
    let rx = f.with_recorder();
    let sent = drain(&rx);
    let detects = detects(&sent);
    assert_eq!(detects.len(), 1);
    assert_eq!(detects[0].path, "test.py");
    assert_eq!(detects[0].first_line, "def f(x):");
    assert!(detects[0].scan.is_some(), "load: the text may be scanned");
    let updates = updates(&sent);
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0].revision, 0);
    assert!(updates[0].edits.is_none());
    // The 4 lines of the text plus the overscan are asked for.
    assert_eq!(updates[0].viewport, 0..4 + OVERSCAN);
    // Redrawing without a change sends nothing.
    f.h.draw();
    f.h.draw();
    assert!(drain(&rx).is_empty());
}

#[test]
fn typing_sends_one_update_per_frame_with_the_edits() {
    let mut f = Fixture::new("test.py", PYTHON, 30, 6);
    let rx = f.with_recorder();
    drain(&rx);
    f.editor_mut().buffer_mut().set_cursor(20);
    f.h.draw();
    assert!(
        drain(&rx).is_empty(),
        "moving the cursor changes nothing the worker needs"
    );
    // Two edits within one frame (a paste of two events, say) give one update.
    f.editor_mut().buffer_mut().type_char('a');
    f.editor_mut().buffer_mut().type_char('b');
    f.h.draw();
    let sent = drain(&rx);
    let updates = updates(&sent);
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0].revision, 2);
    assert_eq!(updates[0].edits.as_ref().map(Vec::len), Some(2));
    // Line 1 was edited, not the first line: the syntax is not looked at again.
    assert!(detects(&sent).is_empty());
}

#[test]
fn scrolling_sends_the_new_viewport_once_per_frame() {
    let text: String = (0..200).map(|i| format!("x{i} = {i}\n")).collect();
    let mut f = Fixture::new("test.py", &text, 30, 10);
    let rx = f.with_recorder();
    drain(&rx);
    for _ in 0..4 {
        f.h.press(KeyCode::PageDown);
    }
    // Four frames, each drawn after a key: an update for every frame that scrolled, none for
    // the others, never two for one frame.
    let sent = drain(&rx);
    let updates = updates(&sent);
    assert!((1..=4).contains(&updates.len()), "{}", updates.len());
    assert!(updates.windows(2).all(|w| w[0].viewport != w[1].viewport));
    let last = updates.last().unwrap();
    assert!(last.viewport.start > 0);
    assert!(last.viewport.end >= last.viewport.start + 10);
    assert_eq!(last.edits.as_ref().map(Vec::len), Some(0));
    assert!(detects(&sent).is_empty());
}

#[test]
fn the_syntax_is_detected_again_when_the_first_line_changes() {
    let mut f = Fixture::new("script", "x = 1\ny = 2\n", 30, 6);
    let rx = f.with_recorder();
    drain(&rx);
    // Typing on the second line: no detection.
    f.editor_mut().buffer_mut().set_cursor(8);
    f.h.type_text("z");
    assert!(detects(&drain(&rx)).is_empty());
    // Typing a shebang on the first line: detection with the new first line, without a text
    // scan (that only happens on load and save).
    f.editor_mut().buffer_mut().move_doc_start();
    f.h.type_text("#!/bin/bash");
    let sent = drain(&rx);
    let detects = detects(&sent);
    assert!(!detects.is_empty());
    let last = detects.last().unwrap();
    assert!(last.first_line.starts_with("#!/bin/bash"));
    assert!(last.scan.is_none());
}

#[test]
fn saving_detects_the_syntax_again_with_a_text_scan() {
    let dir = TempDir::new();
    let path = dir.join("layer.conf");
    let mut f = Fixture::new(path.to_str().unwrap(), "A = 1\n", 30, 6);
    let rx = f.with_recorder();
    drain(&rx);
    f.editor_mut().buffer_mut().set_cursor(5);
    f.h.type_text("2");
    drain(&rx);
    f.editor_mut().save(&StripAll).unwrap();
    f.h.draw();
    let sent = drain(&rx);
    let detects = detects(&sent);
    assert_eq!(detects.len(), 1);
    assert!(detects[0].scan.is_some());
    // The unchanged text and viewport need no update after the save.
    assert!(updates(&sent).is_empty());
}

#[test]
fn without_a_highlighter_nothing_is_sent_and_nothing_is_coloured() {
    let mut f = Fixture::new("test.py", PYTHON, 30, 6);
    f.park_cursor();
    f.h.type_text("x");
    let base = f.base();
    assert_eq!(f.style(0, 0), base);
    // A reply that nobody asked for is ignored.
    assert!(
        !f.editor_mut()
            .apply_highlight(reply(1, 0, 0, &[&[(0, 1)]], true))
    );
}

#[test]
fn a_truncated_edit_log_makes_the_next_update_a_full_resync() {
    let mut f = Fixture::new("test.py", "x = 1\n", 30, 6);
    let rx = f.with_recorder();
    drain(&rx);
    f.editor_mut().buffer_mut().set_cursor(5);
    for _ in 0..igel::EDIT_LOG_CAPACITY + 10 {
        f.editor_mut().buffer_mut().type_char('a');
    }
    f.h.draw();
    let sent = drain(&rx);
    let updates = updates(&sent);
    assert_eq!(updates.len(), 1);
    assert!(
        updates[0].edits.is_none(),
        "the log no longer reaches back to the last update"
    );
}
