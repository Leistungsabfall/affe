//! Tests of the completion engine without the UI: the ranking (the cases of
//! `test_get_autocomplete_suggestions`, a literal port of the Python function as the reference
//! for random input), the index under edits, and the completer's changes to the buffer.

use std::collections::BTreeSet;

use igel::TextBuffer;
use proptest::prelude::*;

use super::index::{Synced, WordIndex};
use super::rank::{fuzzy_match_python, is_candidate};
use super::{Completer, prefix_before_cursor};
use crate::editor::overlays::word::under_cursor;

// ---- the reference: `get_autocomplete_suggestions`, line by line -------------------------------

fn is_word(c: char) -> bool {
    crate::editor::navigation::is_word_char(c)
}

/// The Python function on the whole `text`: split on `\W+`, deduplicate, filter, then the three
/// groups, each sorted by `lower()` (ties by the word, see [`WordIndex`]).
fn reference(text: &str, prefix: &str, word_under_cursor: &str) -> Vec<String> {
    let words: BTreeSet<&str> = text.split(|c| !is_word(c)).collect();
    let mut words: Vec<String> = words
        .into_iter()
        .filter(|w| is_candidate(w) && *w != word_under_cursor && *w != prefix)
        .map(str::to_owned)
        .collect();
    let sorted = |mut v: Vec<String>| {
        v.sort_by_key(|w| (w.to_lowercase(), w.clone()));
        v
    };
    let mut take = |keep: &dyn Fn(&str) -> bool| {
        let (taken, rest): (Vec<_>, Vec<_>) = words.drain(..).partition(|w| keep(w));
        words = rest;
        sorted(taken)
    };
    let case_sensitive = take(&|w| !prefix.is_empty() && w.starts_with(prefix));
    let case_insensitive = take(&|w| w.to_lowercase().starts_with(&prefix.to_lowercase()));
    let fuzzy = take(&|w| fuzzy_match_python(prefix, w));
    [case_sensitive, case_insensitive, fuzzy].concat()
}

/// The suggestions for `prefix` in `before` + `after` with the cursor between them, from the
/// index.
fn suggest(before: &str, after: &str, prefix: &str) -> Vec<String> {
    let mut buf = TextBuffer::new(&format!("{before}{after}"));
    buf.set_cursor(before.chars().count());
    suggest_in(&buf, prefix)
}

fn suggest_in(buf: &TextBuffer, prefix: &str) -> Vec<String> {
    let (line, _) = buf.cursor_line_col();
    let before = buf.slice(buf.line_start(line)..buf.cursor());
    let after = buf.slice(buf.cursor()..buf.line_end(line));
    let word = under_cursor(&before, &after, false);
    WordIndex::build(buf).suggestions(prefix, &word)
}

// ---- ranking: the cases of `test_get_autocomplete_suggestions` ---------------------------------

/// `(text before the cursor, text after the cursor, prefix, expected)`: Python's
/// `init_text_field(initial, 0)`, `type_text(typed)` and `get_autocomplete_suggestions(prefix)`.
/// The word under the cursor is that of the buffer holding `typed + initial`.
#[test]
fn the_ranking_cases_of_the_python_tests() {
    #[rustfmt::skip]
    let cases: &[(&str, &str, &str, &[&str])] = &[
        ("", "", "", &[]),
        (" ", "", " ", &[]),
        ("", " ", "", &[]),
        (" ", " ", " ", &[]),
        ("", "APP_NAME", "", &[]),
        ("", "APP_NAME foobar", "", &["foobar"]),
        ("APP_NAM", " APP_NAME", "APP_NAM", &["APP_NAME"]),
        ("APP_NAME", " APP_NAME", "APP_NAME", &[]),
        ("APP_NAMEE", " APP_NAME", "APP_NAMEE", &[]),
        ("app_nam", " APP_NAME", "app_nam", &["APP_NAME"]),
        ("app_name", " APP_NAME", "app_name", &["APP_NAME"]),
        ("app_namee", " APP_NAME", "app_namee", &[]),
        ("APPNAME", " APP_NAME", "APPNAME", &["APP_NAME"]),
        ("appnam", " APP_NAME", "appnam", &["APP_NAME"]),
        ("AN", " APP_NAME", "AN", &["APP_NAME"]),
        ("an", " APP_NAME", "an", &["APP_NAME"]),
        ("AP", " APP_NAME", "AP", &["APP_NAME"]),
        ("ap", " APP_NAME", "ap", &["APP_NAME"]),
        ("AM", " APP_NAME", "AM", &["APP_NAME"]),
        ("am", " APP_NAME", "am", &["APP_NAME"]),
        ("subss", " subsystem", "subss", &["subsystem"]),
        ("subssm", " subsystem", "subssm", &["subsystem"]),
        ("subsss", " subsystem", "subsss", &[]),
        ("baild", " clipboard", "baild", &[]),
        ("baildd", " clipboard", "baildd", &[]),
        ("b", " bar Bar", "b", &["bar", "Bar"]),
        ("B", " bar Bar", "B", &["Bar", "bar"]),
        ("b", " Bar bar", "b", &["bar", "Bar"]),
        ("B", " Bar bar", "B", &["Bar", "bar"]),
        ("a", " __main foo Bar zzz", "a", &["__main", "Bar"]),
        ("A", " AppName ApplicationName appname zzz", "A", &["ApplicationName", "AppName", "appname"]),
        ("app", " AppName applicationname rapidport zzz", "app", &["applicationname", "AppName", "rapidport"]),
        ("App", " AppName applicationname rapidport zzz", "App", &["AppName", "applicationname", "rapidport"]),
        ("api", " AppName applicationname rapidport zzz", "api", &["applicationname", "rapidport"]),
        ("rapi", " rapidport artificial_port_identifier zzz", "rapi", &["rapidport", "artificial_port_identifier"]),
        ("api", " rapidport artificial_port_identifier zzz", "api", &["artificial_port_identifier", "rapidport"]),
        ("_", " __ __2 1234", "_", &[]),
        ("2", " __ __2 1234 a2", "2", &["a2"]),
        ("d", " abc,def", "d", &["def"]),
    ];
    for &(before, after, prefix, expected) in cases {
        assert_eq!(
            suggest(before, after, prefix),
            expected,
            "typed {before:?} before {after:?}, prefix {prefix:?}"
        );
        // The literal port gives the same, so it is a fair reference for the random test below.
        let text = format!("{before}{after}");
        let mut buf = TextBuffer::new(&text);
        buf.set_cursor(before.chars().count());
        let (line_before, line_after) = (
            buf.slice(0..buf.cursor()),
            buf.slice(buf.cursor()..buf.len_chars()),
        );
        let word = under_cursor(&line_before, &line_after, false);
        assert_eq!(reference(&text, prefix, &word), expected, "reference");
    }
}

#[test]
fn an_empty_prefix_proposes_every_word_case_insensitively_sorted() {
    assert_eq!(
        suggest("", " zeta Alpha beta _x 12 a", ""),
        ["_x", "Alpha", "beta", "zeta"]
    );
}

#[test]
fn ties_of_the_case_insensitive_sort_are_ordered_by_the_word() {
    // Python left these in the arbitrary order of a `set`.
    assert_eq!(
        suggest("", "x bar Bar BAR bAr", ""),
        ["BAR", "Bar", "bAr", "bar"]
    );
}

#[test]
fn the_word_under_the_cursor_and_the_prefix_are_never_proposed() {
    // Cursor inside `foobar`: the word under it is excluded, `foo` (the prefix) too, wherever
    // else it occurs.
    assert_eq!(
        suggest("foo", "bar foo foobaz fxoxo", "foo"),
        ["foobaz", "fxoxo"]
    );
    // At the end of a word the word is not "under" the cursor, but it is the prefix.
    assert_eq!(suggest("foo", " foo foobaz", "foo"), ["foobaz"]);
}

#[test]
fn candidates_need_two_chars_and_a_letter_start() {
    assert_eq!(
        suggest("", " a ab 2b _ __ _1 _a1 é ée ０1", ""),
        ["_a1", "ab", "ée"]
    );
}

// ---- the index under edits ---------------------------------------------------------------------

fn counts(index: &WordIndex) -> Vec<(String, u32)> {
    index.counts().map(|(w, n)| (w.to_owned(), n)).collect()
}

#[test]
fn counts_are_per_occurrence_in_suggestion_order() {
    let buf = TextBuffer::new("foo bar foo\nBar foo _x a 1");
    let index = WordIndex::build(&buf);
    assert_eq!(
        counts(&index),
        [
            ("_x".into(), 1),
            ("Bar".into(), 1),
            ("bar".into(), 1),
            ("foo".into(), 3)
        ]
    );
}

#[test]
fn typing_updates_only_the_edited_line() {
    let mut buf = TextBuffer::new("alpha beta\ngamma\ndelta");
    let mut index = WordIndex::build(&buf);
    buf.set_cursor(16 + 5);
    buf.type_char('x');
    assert_eq!(index.sync(&buf), Synced::Lines(2)); // the old and the new text of one line
    assert_eq!(counts(&index), counts(&WordIndex::build(&buf)));
    assert_eq!(index.sync(&buf), Synced::Unchanged);
    // A new line in the middle of a word splits it: three lines (two old, ... counted as read).
    buf.set_cursor(2);
    buf.type_char('\n');
    index.sync(&buf);
    assert_eq!(counts(&index), counts(&WordIndex::build(&buf)));
}

#[test]
fn an_edit_log_that_no_longer_reaches_back_rebuilds_the_index() {
    let mut buf = TextBuffer::new("one two\nthree");
    let mut index = WordIndex::build(&buf);
    for i in 0..igel::EDIT_LOG_CAPACITY + 10 {
        buf.insert(if i % 2 == 0 { "q" } else { " " });
    }
    assert_eq!(index.sync(&buf), Synced::Rebuilt);
    assert_eq!(counts(&index), counts(&WordIndex::build(&buf)));
    assert_eq!(index.revision(), buf.revision());
}

#[test]
fn far_apart_edits_merge_into_one_range_and_replacing_most_of_the_text_rebuilds() {
    let text: String = (0..500).map(|i| format!("word{i} other{i}\n")).collect();
    let mut buf = TextBuffer::new(&text);
    let mut index = WordIndex::build(&buf);
    buf.replace_range(0..1, "W");
    let at = buf.line_start(20);
    buf.replace_range(at..at + 4, "ZZ");
    // The range covers lines 0..=20 (old and new): the lines between are read too.
    assert_eq!(index.sync(&buf), Synced::Lines(42));
    assert_eq!(counts(&index), counts(&WordIndex::build(&buf)));
    let len = buf.len_chars();
    buf.replace_range(0..len, "all new words here\nand here");
    assert_eq!(index.sync(&buf), Synced::Rebuilt);
    assert_eq!(counts(&index), counts(&WordIndex::build(&buf)));
}

fn doc_strategy() -> impl Strategy<Value = String> {
    proptest::collection::vec(
        prop_oneof![
            4 => "[a-zA-Z_]{1,6}",
            2 => "[0-9]{1,3}",
            3 => Just(" ".to_owned()),
            2 => Just("\n".to_owned()),
            1 => Just("é".to_owned()),
            1 => Just("ß_".to_owned()),
            1 => Just(".,".to_owned()),
        ],
        0..40,
    )
    .prop_map(|pieces| pieces.concat())
}

#[derive(Debug, Clone)]
enum Op {
    Insert(usize, String),
    Delete(usize, usize),
    Replace(usize, usize, String),
    Type(usize, char),
    Undo,
    Redo,
    /// Several edits in one transaction.
    Group(Vec<(usize, usize, String)>),
    /// Sync the index now.
    Sync,
}

fn op_strategy() -> impl Strategy<Value = Op> {
    let at = 0usize..400;
    let text = prop_oneof![
        "[a-zA-Z_ ]{0,8}",
        "[a-z]{1,4}\n[a-z]{1,4}",
        Just("\n".to_owned())
    ];
    prop_oneof![
        3 => (at.clone(), text.clone()).prop_map(|(a, t)| Op::Insert(a, t)),
        3 => (at.clone(), 0usize..30).prop_map(|(a, n)| Op::Delete(a, n)),
        2 => (at.clone(), 0usize..30, text.clone()).prop_map(|(a, n, t)| Op::Replace(a, n, t)),
        2 => (at.clone(), proptest::char::range('a', 'z')).prop_map(|(a, c)| Op::Type(a, c)),
        1 => Just(Op::Undo),
        1 => Just(Op::Redo),
        1 => proptest::collection::vec((at, 0usize..10, text), 1..4).prop_map(Op::Group),
        3 => Just(Op::Sync),
    ]
}

fn apply(buf: &mut TextBuffer, op: &Op) {
    let clamp = |buf: &TextBuffer, a: usize| a % (buf.len_chars() + 1);
    match op {
        Op::Insert(a, t) => {
            let a = clamp(buf, *a);
            buf.replace_range(a..a, t);
        }
        Op::Delete(a, n) => {
            let a = clamp(buf, *a);
            buf.delete_range(a..a + n);
        }
        Op::Replace(a, n, t) => {
            let a = clamp(buf, *a);
            buf.replace_range(a..a + n, t);
        }
        Op::Type(a, c) => {
            let a = clamp(buf, *a);
            buf.set_cursor(a);
            buf.type_char(*c);
        }
        Op::Undo => {
            buf.undo();
        }
        Op::Redo => {
            buf.redo();
        }
        Op::Group(edits) => buf.transaction(|buf| {
            for (a, n, t) in edits {
                let a = clamp(buf, *a);
                buf.replace_range(a..a + n, t);
            }
        }),
        Op::Sync => {}
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(400))]

    /// Property: after any edits (typing, deleting, replacing, multi-line changes, transactions,
    /// undo and redo), an index brought up to date incrementally holds exactly the words and
    /// counts of an index built from scratch, whenever it is synced.
    ///
    /// **Validates: Requirements 36.1**
    #[test]
    fn the_incremental_index_equals_a_fresh_one_after_random_edits(
        doc in doc_strategy(),
        ops in proptest::collection::vec(op_strategy(), 1..30),
    ) {
        let mut buf = TextBuffer::new(&doc);
        let mut index = WordIndex::build(&buf);
        for op in &ops {
            apply(&mut buf, op);
            if matches!(op, Op::Sync) {
                let outcome = index.sync(&buf);
                prop_assert_ne!(outcome, Synced::Rebuilt, "small documents are updated in place");
                prop_assert_eq!(counts(&index), counts(&WordIndex::build(&buf)), "after {:?}", op);
            }
        }
        index.sync(&buf);
        prop_assert_eq!(counts(&index), counts(&WordIndex::build(&buf)));
        prop_assert_eq!(index.revision(), buf.revision());
    }

    /// Property 32: every suggestion of the first group starts with the prefix, of the second
    /// with it ignoring case, of the third contains its chars in order ignoring case, and the
    /// list is exactly the literal port of the Python function.
    ///
    /// **Validates: Requirements 36.1, 36.2**
    #[test]
    fn the_suggestions_equal_the_python_function(
        doc in doc_strategy(),
        cursor in 0usize..400,
        prefix in "[a-zA-Z_0-9é]{0,4}",
    ) {
        let mut buf = TextBuffer::new(&doc);
        buf.set_cursor(cursor % (buf.len_chars() + 1));
        let (line, _) = buf.cursor_line_col();
        let before = buf.slice(buf.line_start(line)..buf.cursor());
        let after = buf.slice(buf.cursor()..buf.line_end(line));
        let word = under_cursor(&before, &after, false);
        let got = WordIndex::build(&buf).suggestions(&prefix, &word);
        prop_assert_eq!(&got, &reference(&buf.text(), &prefix, &word));
        // The group structure.
        let lower = prefix.to_lowercase();
        let mut tier = 0;
        for word in &got {
            let this = if !prefix.is_empty() && word.starts_with(&prefix) {
                0
            } else if word.to_lowercase().starts_with(&lower) {
                1
            } else {
                prop_assert!(fuzzy_match_python(&prefix, word), "{word:?} for {prefix:?}");
                2
            };
            prop_assert!(this >= tier, "groups out of order at {word:?}");
            tier = this;
        }
    }
}

// ---- the completer on a buffer -----------------------------------------------------------------

/// A buffer with the cursor at the end of `text`.
fn buffer_at_end(text: &str) -> TextBuffer {
    let mut buf = TextBuffer::new(text);
    buf.move_doc_end();
    buf
}

/// `foo` typed after the words `foobar`, `Foo2`, `food` and `bar_foo`.
fn completer_with_foo() -> (Completer, TextBuffer) {
    let mut buf = buffer_at_end("foobar Foo2 food bar_foo\n");
    for c in "foo".chars() {
        buf.type_char(c);
    }
    let mut completer = Completer::new();
    completer.request(&buf);
    (completer, buf)
}

fn items(completer: &Completer) -> Vec<String> {
    completer.popup().expect("a popup").items.to_vec()
}

#[test]
fn the_popup_lists_the_suggestions_and_selects_nothing() {
    let (completer, buf) = completer_with_foo();
    assert!(completer.is_active() && completer.has_popup());
    assert_eq!(items(&completer), ["foobar", "food", "Foo2", "bar_foo"]);
    assert_eq!(completer.popup().unwrap().selected, None);
    assert_eq!(buf.text(), "foobar Foo2 food bar_foo\nfoo");
}

#[test]
fn browsing_inserts_each_item_replacing_the_prefix_and_cycles_through_the_original() {
    let (mut c, mut buf) = completer_with_foo();
    let depth = buf.undo_depth();
    let tail = |buf: &TextBuffer| buf.slice(25..buf.len_chars());
    let mut seen = Vec::new();
    for _ in 0..4 {
        c.select_next(&mut buf);
        seen.push(tail(&buf));
        assert_eq!(buf.cursor(), buf.len_chars(), "the cursor follows the text");
    }
    assert_eq!(seen, ["foobar", "food", "Foo2", "bar_foo"]);
    c.select_next(&mut buf); // after the last: the original text
    assert_eq!(
        (tail(&buf), c.popup().unwrap().selected),
        ("foo".into(), None)
    );
    c.select_prev(&mut buf); // before the first: wraps to the last
    assert_eq!(tail(&buf), "bar_foo");
    c.select_prev(&mut buf);
    assert_eq!(tail(&buf), "Foo2");
    // Browsing leaves one undo step at most and no redo entry.
    assert_eq!((buf.undo_depth(), buf.redo_depth()), (depth + 1, 0));
}

#[test]
fn text_after_the_cursor_is_kept() {
    let mut buf = TextBuffer::new("foobar fo()\n");
    buf.set_cursor(9);
    let mut c = Completer::new();
    c.request(&buf);
    c.select_next(&mut buf);
    assert_eq!(buf.text(), "foobar foobar()\n");
    assert_eq!(buf.cursor(), 13);
    c.select_next(&mut buf);
    assert_eq!((buf.text().as_str(), buf.cursor()), ("foobar fo()\n", 9));
}

#[test]
fn cancel_restores_the_text_and_leaves_no_undo_residue() {
    let (mut c, mut buf) = completer_with_foo();
    let before = (buf.text(), buf.cursor(), buf.undo_depth(), buf.redo_depth());
    c.select_next(&mut buf);
    c.select_next(&mut buf);
    c.cancel(&mut buf);
    assert_eq!(
        (buf.text(), buf.cursor(), buf.undo_depth(), buf.redo_depth()),
        before
    );
    assert!(!c.is_active() && !c.has_popup());
}

#[test]
fn an_accepted_suggestion_is_one_undo_step() {
    let (mut c, mut buf) = completer_with_foo();
    let depth = buf.undo_depth();
    c.select_next(&mut buf);
    c.select_next(&mut buf);
    c.close();
    assert_eq!(buf.slice(25..buf.len_chars()), "food");
    assert_eq!(buf.undo_depth(), depth + 1);
    buf.undo();
    assert_eq!(buf.slice(25..buf.len_chars()), "foo");
    assert_eq!(buf.cursor(), buf.len_chars());
    buf.redo();
    assert_eq!(buf.slice(25..buf.len_chars()), "food");
}

#[test]
fn a_changed_cursor_or_text_drops_the_popup_but_not_the_flag() {
    let (mut c, mut buf) = completer_with_foo();
    buf.move_left();
    c.validate(&buf);
    assert!(!c.has_popup());
    assert!(
        c.is_active(),
        "Python keeps the flag; the next Esc is used up by it"
    );
    // Back at the end, typing a word char with the flag set opens the popup again.
    buf.move_doc_end();
    buf.type_char('b');
    c.after_insert(&buf);
    assert_eq!(items(&c), ["foobar"]);
}

#[test]
fn typing_a_non_word_char_ends_the_completion_and_a_word_char_refreshes_it() {
    let (mut c, mut buf) = completer_with_foo();
    buf.type_char('b');
    c.after_insert(&buf);
    assert_eq!(items(&c), ["foobar"]);
    assert!(c.is_active());
    buf.type_char(' ');
    c.after_insert(&buf);
    assert!(!c.is_active() && !c.has_popup());
    // Without the flag typing never opens a popup.
    buf.type_char('f');
    c.after_insert(&buf);
    assert!(!c.has_popup());
}

#[test]
fn ctrl_space_after_a_non_word_char_uses_an_empty_prefix() {
    let mut buf = buffer_at_end("alpha beta\n(");
    let mut c = Completer::new();
    c.request(&buf);
    assert_eq!(items(&c), ["alpha", "beta"]);
    c.select_next(&mut buf);
    assert_eq!(buf.text(), "alpha beta\n(alpha");
}

#[test]
fn without_suggestions_there_is_no_popup_but_the_flag_is_set() {
    let buf = buffer_at_end("zzz");
    let mut c = Completer::new();
    c.request(&buf);
    assert!(c.is_active() && !c.has_popup());
}

#[test]
fn a_read_only_buffer_never_starts_a_completion() {
    let mut buf = TextBuffer::with_read_only("foobar foo", true);
    buf.move_doc_end();
    let mut c = Completer::new();
    c.request(&buf);
    assert!(!c.is_active() && !c.has_popup() && c.index().is_none());
}

#[test]
fn the_prefix_is_the_run_of_word_chars_before_the_cursor() {
    let mut buf = TextBuffer::new("x.foo_1é");
    buf.move_doc_end();
    assert_eq!(prefix_before_cursor(&buf), "foo_1é");
    buf.set_cursor(2);
    assert_eq!(prefix_before_cursor(&buf), "");
    buf.set_cursor(0);
    assert_eq!(prefix_before_cursor(&buf), "");
}

#[test]
fn a_selection_is_dropped_by_browsing() {
    let mut buf = buffer_at_end("foobar foo");
    buf.select(0, 3);
    buf.set_cursor(10);
    let mut c = Completer::new();
    c.request(&buf);
    c.select_next(&mut buf);
    assert_eq!(buf.selection_anchor(), None);
    c.select_next(&mut buf);
    assert_eq!(
        (buf.text().as_str(), buf.selection_anchor()),
        ("foobar foo", None)
    );
}

// ---- performance (Requirement 8.4 / Task 18: suggestions on 100,000 lines in under 5 ms) -------

/// `lines` lines of Python-like code with about `lines / 2` distinct identifiers (the same
/// generator as `benches/completion.rs`).
fn source(lines: usize) -> String {
    const VOCAB: [&str; 64] = [
        "parse", "token", "buffer", "stream", "handler", "config", "index", "value", "string",
        "result", "error", "client", "server", "request", "response", "session", "cache", "queue",
        "worker", "thread", "render", "layout", "widget", "style", "color", "theme", "event",
        "mouse", "key", "focus", "scroll", "select", "cursor", "insert", "delete", "update",
        "commit", "branch", "merge", "stash", "remote", "local", "path", "file", "line", "word",
        "match", "query", "filter", "sort", "group", "merge2", "split", "join", "slice", "range",
        "count", "total", "limit", "offset", "start", "stop", "reset", "flush",
    ];
    let pool = (lines / 2).max(1);
    let name = |k: usize| {
        let k = k % pool;
        format!(
            "{}_{}_{}",
            VOCAB[k % 64],
            VOCAB[(k / 64) % 64],
            VOCAB[(k / 4096) % 64]
        )
    };
    let mut text = String::with_capacity(lines * 64);
    for i in 0..lines {
        text.push_str(&format!(
            "    def {}(self, {}, {}):  # use {} here\n",
            name(i.wrapping_mul(7919)),
            name(i.wrapping_mul(104_729) + 13),
            name(i),
            name(i / 3)
        ));
    }
    text
}

/// How long `f` takes in milliseconds (the best of three runs).
fn millis(mut f: impl FnMut()) -> f64 {
    (0..3)
        .map(|_| {
            let start = std::time::Instant::now();
            f();
            start.elapsed().as_secs_f64() * 1000.0
        })
        .fold(f64::MAX, f64::min)
}

/// Suggestions, and the update after a one-line edit, on 100,000 lines with some 50,000 distinct
/// words. The bound is 5 ms (the task's budget) when optimized, and a lenient 100 ms unoptimized,
/// where this code runs about 20 times slower; `benches/completion.rs` reports the numbers.
#[test]
fn suggestions_on_a_hundred_thousand_lines_are_fast() {
    let limit = if cfg!(debug_assertions) { 100.0 } else { 5.0 };
    let mut buf = TextBuffer::new(&source(100_000));
    let mut index = WordIndex::build(&buf);
    assert!(index.len() > 40_000, "{} distinct words", index.len());
    for prefix in ["", "p", "par", "parse_t"] {
        let mut count = 0;
        let ms = millis(|| count = index.suggestions(prefix, "").len());
        assert!(count > 0, "{prefix:?}");
        assert!(
            ms < limit,
            "prefix {prefix:?}: {count} suggestions in {ms:.2} ms"
        );
    }
    // One typed character in the middle of the document.
    buf.set_cursor(buf.line_start(50_000) + 8);
    let ms = millis(|| {
        buf.type_char('x');
        index.sync(&buf);
    });
    assert!(ms < limit, "incremental update took {ms:.2} ms");
    assert_eq!(counts(&index).len(), counts(&WordIndex::build(&buf)).len());
}

#[test]
fn a_replaced_buffer_with_a_lower_revision_rebuilds_the_index() {
    let mut old = TextBuffer::new("alpha beta");
    old.insert("x");
    old.insert("y");
    let mut index = WordIndex::build(&old);
    let new = TextBuffer::new("gamma delta");
    assert!(new.revision() < index.revision());
    assert_eq!(index.sync(&new), Synced::Rebuilt);
    assert_eq!(counts(&index), counts(&WordIndex::build(&new)));
}
