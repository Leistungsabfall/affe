//! Tests of the search engine and of Replace. The first group is the port of the Python tests
//! `test_move_cursor_to_next_match`, `test_replace_match` and `test_get_find_matches` of
//! `149165e:test/test_text_helper.py` (their `init_*` helpers become [`Doc`]).

use igel::TextBuffer;
use proptest::prelude::*;

use super::replace::{ReplaceOutcome, replace_match};
use super::*;

/// A buffer, an index and a query: what the Python tests call `init_text_field` and
/// `init_find_toolbar`.
struct Doc {
    buf: TextBuffer,
    index: FindIndex,
}

impl Doc {
    fn new(text: &str, cursor: usize) -> Doc {
        let mut buf = TextBuffer::new(text);
        buf.set_cursor(cursor);
        Doc {
            buf,
            index: FindIndex::new(),
        }
    }

    fn mv(&mut self, query: &FindQuery, keep: bool, backwards: bool) -> bool {
        move_to_next_match(&mut self.index, &mut self.buf, query, keep, backwards)
    }

    fn replace(&mut self, query: &FindQuery, with: &str, all: bool) -> ReplaceOutcome {
        replace_match(&mut self.index, &mut self.buf, query, with, all)
    }

    fn text(&self) -> String {
        self.buf.text()
    }

    fn cursor(&self) -> usize {
        self.buf.cursor()
    }
}

fn q(text: &str) -> FindQuery {
    FindQuery::new(text, false)
}

fn qc(text: &str) -> FindQuery {
    FindQuery::new(text, true)
}

// ---- ported from 149165e:test/test_text_helper.py ----------------------------------------------------------

#[test]
fn move_cursor_to_next_match_ported_cases() {
    // (text, query, keep_position_if_on_cursor, backwards, expected cursor); cursor starts at 0.
    let cases = [
        ("", "", false, false, 0),
        ("", "", true, false, 0),
        ("", "", false, true, 0),
        ("", "", true, true, 0),
        ("a", "", false, false, 0),
        ("a", "", true, false, 0),
        ("a", "", false, true, 0),
        ("a", "", true, true, 0),
        ("a", "a", false, false, 0),
        ("a", "a", true, false, 0),
        ("a", "a", false, true, 0),
        ("a", "a", true, true, 0),
        ("aaa", "a", false, false, 1),
        ("aaa", "a", true, false, 0),
        ("aaa", "a", false, true, 2),
        ("aaa", "a", true, true, 2),
    ];
    for (text, query, keep, backwards, expected) in cases {
        let mut doc = Doc::new(text, 0);
        doc.mv(&q(query), keep, backwards);
        assert_eq!(doc.text(), text);
        assert_eq!(
            doc.cursor(),
            expected,
            "text {text:?} query {query:?} keep {keep} backwards {backwards}"
        );
    }
}

#[test]
fn replace_match_ported_cases() {
    // (text, cursor, find, replace, match case, replace all, expected text, expected cursor)
    let cases = [
        ("", 0, "", "", false, false, "", 0),
        ("", 0, "", "", false, true, "", 0),
        ("aaa", 1, "a", "b", false, false, "aba", 2),
        ("aaa", 1, "a", "b", false, true, "bbb", 1),
        ("aaa", 1, "A", "b", true, false, "aaa", 1),
        ("aaa", 1, "A", "b", false, false, "aba", 2),
        ("aaa", 1, "a", "b", true, true, "bbb", 1),
        ("aaa", 1, "A", "b", true, true, "aaa", 1),
        ("aaa", 1, "A", "b", false, true, "bbb", 1),
    ];
    for (text, cursor, find, with, match_case, all, expected_text, expected_cursor) in cases {
        let mut doc = Doc::new(text, cursor);
        doc.replace(&FindQuery::new(find, match_case), with, all);
        let label =
            format!("{text:?} @{cursor} find {find:?} with {with:?} case {match_case} all {all}");
        assert_eq!(doc.text(), expected_text, "{label}");
        assert_eq!(doc.cursor(), expected_cursor, "{label}");
    }
}

#[test]
fn get_find_matches_ported_cases() {
    let cases = [
        ("", "", false, 0),
        ("", "", true, 0),
        ("aaa", "A", false, 3),
        ("aaa", "A", true, 0),
        ("aAA", "A", true, 2),
    ];
    for (text, query, match_case, expected) in cases {
        let mut doc = Doc::new(text, 0);
        let count = doc
            .index
            .count(&doc.buf, &FindQuery::new(query, match_case));
        assert_eq!(count, expected, "{text:?} {query:?} case {match_case}");
    }
}

// ---- ported from 149165e:test/test_handlers.py (Enter in the toolbars) -------------------------------------

#[test]
fn enter_in_the_find_toolbar_ported_cases() {
    // `handle_enter` with the find toolbar focused: next match, excluding the current position.
    // (text, cursor, query, match case, expected cursor)
    let cases = [
        ("asdf\nasdf", 4, "", false, 4),
        ("asdf\nasdf", 0, "sd", false, 1),
        ("asdf\nasdf", 4, "sd", false, 6),
        ("asdf\nasdf", 4, "Sd", false, 6),
        ("asdf\nasdf", 4, "Sd", true, 4),
    ];
    for (text, cursor, query, match_case, expected) in cases {
        let mut doc = Doc::new(text, cursor);
        if !query.is_empty() {
            move_to_next_match(
                &mut doc.index,
                &mut doc.buf,
                &FindQuery::new(query, match_case),
                false,
                false,
            );
        }
        assert_eq!(doc.text(), text);
        assert_eq!(
            doc.cursor(),
            expected,
            "{text:?} @{cursor} {query:?} {match_case}"
        );
    }
}

#[test]
fn enter_in_the_replace_toolbar_ported_cases() {
    // (text, cursor, find, replace, match case, expected text, expected cursor)
    let cases = [
        ("asdf\nasdf", 4, "", "", false, "asdf\nasdf", 4),
        ("asdf\nasdf", 0, "asdf", "fdsa", false, "fdsa\nasdf", 5),
        ("asdf\nasdf", 4, "asdf", "fdsa", false, "asdf\nfdsa", 0),
        // find == replace with Match Case on (the Python test ran with the box checked left over
        // from the previous test): the easter egg, nothing changes.
        ("asdf\nasdf", 4, "asdf", "asdf", true, "asdf\nasdf", 4),
    ];
    for (text, cursor, find, with, match_case, expected_text, expected_cursor) in cases {
        let mut doc = Doc::new(text, cursor);
        doc.replace(&FindQuery::new(find, match_case), with, false);
        assert_eq!(
            doc.text(),
            expected_text,
            "{text:?} @{cursor} {find:?} -> {with:?}"
        );
        assert_eq!(
            doc.cursor(),
            expected_cursor,
            "{text:?} @{cursor} {find:?} -> {with:?}"
        );
    }
}

// ---- searching --------------------------------------------------------------------------------

#[test]
fn matching_is_case_insensitive_unless_match_case_is_on() {
    let mut doc = Doc::new("Hello HELLO hello", 0);
    assert_eq!(doc.index.count(&doc.buf, &q("hello")), 3);
    assert_eq!(doc.index.count(&doc.buf, &qc("hello")), 1);
    assert_eq!(doc.index.count(&doc.buf, &qc("HELLO")), 1);
    let starts = doc.index.matches(&doc.buf, &q("hello")).starts().to_vec();
    assert_eq!(starts, [0, 6, 12]);
}

#[test]
fn the_query_is_literal_not_a_regex() {
    let mut doc = Doc::new("a.b a+b (x) a\\b", 0);
    assert_eq!(doc.index.count(&doc.buf, &q(".")), 1);
    assert_eq!(doc.index.count(&doc.buf, &q("a+b")), 1);
    assert_eq!(doc.index.count(&doc.buf, &q("(x)")), 1);
    assert_eq!(doc.index.count(&doc.buf, &q("\\")), 1);
    assert_eq!(doc.index.count(&doc.buf, &q("a.*b")), 0);
}

#[test]
fn matches_do_not_overlap_like_re_finditer() {
    let mut doc = Doc::new("aaaaa", 0);
    assert_eq!(doc.index.matches(&doc.buf, &q("aa")).starts(), [0, 2]);
}

#[test]
fn an_empty_query_never_matches() {
    let mut doc = Doc::new("abc", 1);
    assert_eq!(doc.index.count(&doc.buf, &q("")), 0);
    assert!(!doc.mv(&q(""), true, false));
    assert!(!doc.mv(&q(""), false, true));
    assert_eq!(doc.cursor(), 1);
    assert!(!select_match_at_cursor(
        &mut doc.index,
        &mut doc.buf,
        &q("")
    ));
}

#[test]
fn moving_clears_the_selection_even_when_nothing_is_found() {
    let mut doc = Doc::new("abc", 0);
    doc.buf.select(0, 2);
    assert!(!doc.mv(&q("zzz"), true, false));
    assert_eq!(doc.buf.selection_anchor(), None);
    assert_eq!(doc.cursor(), 2, "the cursor stays where it was");
}

#[test]
fn forward_search_wraps_around_the_document() {
    let mut doc = Doc::new("x a x b x", 8);
    assert!(doc.mv(&q("x"), false, false));
    assert_eq!(doc.cursor(), 0, "after the last match comes the first");
    assert!(doc.mv(&q("x"), false, false));
    assert_eq!(doc.cursor(), 4);
    // Include current: stays on a match under the cursor.
    assert!(doc.mv(&q("x"), true, false));
    assert_eq!(doc.cursor(), 4);
}

#[test]
fn backward_search_wraps_around_the_document() {
    let mut doc = Doc::new("x a x b x", 0);
    assert!(doc.mv(&q("x"), false, true));
    assert_eq!(doc.cursor(), 8, "before the first match comes the last");
    assert!(doc.mv(&q("x"), false, true));
    assert_eq!(doc.cursor(), 4);
    assert!(doc.mv(&q("x"), false, true));
    assert_eq!(doc.cursor(), 0);
}

#[test]
fn backward_search_skips_the_match_at_the_cursor() {
    let mut doc = Doc::new("ab ab ab", 3);
    assert!(
        doc.mv(&q("ab"), true, true),
        "even with keep_position_if_on_cursor"
    );
    assert_eq!(doc.cursor(), 0);
}

#[test]
fn forward_search_from_the_end_of_the_text_wraps() {
    let mut doc = Doc::new("ab", 2);
    assert!(doc.mv(&q("a"), false, false));
    assert_eq!(doc.cursor(), 0);
    let mut doc = Doc::new("ab", 2);
    assert!(!doc.mv(&q("zz"), true, false));
    assert_eq!(doc.cursor(), 2);
}

#[test]
fn a_single_match_under_the_cursor_is_found_again_by_wrapping() {
    let mut doc = Doc::new("xx abc xx", 3);
    assert!(doc.mv(&q("abc"), false, false));
    assert_eq!(doc.cursor(), 3);
    assert!(doc.mv(&q("abc"), false, true));
    assert_eq!(doc.cursor(), 3);
}

#[test]
fn a_fresh_scan_finds_the_occurrence_overlapping_the_cursor_match() {
    // Python searches the text after the cursor afresh, so Enter on "aaa" for "aa" goes to 1
    // even though the counted (non-overlapping) matches are only [0].
    let mut doc = Doc::new("aaa", 0);
    assert_eq!(doc.index.count(&doc.buf, &q("aa")), 1);
    assert!(doc.mv(&q("aa"), false, false));
    assert_eq!(doc.cursor(), 1);
}

#[test]
fn the_search_moves_across_lines() {
    let mut doc = Doc::new("one\ntwo\nthree two", 0);
    assert!(doc.mv(&q("two"), false, false));
    assert_eq!(doc.buf.cursor_line_col(), (1, 0));
    assert!(doc.mv(&q("two"), false, false));
    assert_eq!(doc.buf.cursor_line_col(), (2, 6));
}

// ---- Unicode ----------------------------------------------------------------------------------

#[test]
fn fold_char_matches_python_re_ignorecase_for_the_special_cases() {
    // Pairs Python's re.IGNORECASE treats as equal (checked against CPython).
    for (a, b) in [
        ('i', 'İ'),
        ('ı', 'I'),
        ('ı', 'i'),
        ('ß', 'ẞ'),
        ('k', '\u{212a}'),
        ('s', 'ſ'),
        ('σ', 'ς'),
        ('Σ', 'ς'),
        ('ǆ', 'ǅ'),
        ('ǅ', 'Ǆ'),
        ('µ', 'μ'),
        ('µ', 'Μ'),
        ('ϑ', 'θ'),
        ('ω', 'Ω'),
        ('ᲀ', 'в'),
    ] {
        assert_eq!(fold_char(a), fold_char(b), "{a} ~ {b}");
    }
    // No multi-char folding.
    assert_ne!(fold_char('ß'), fold_char('s'));
    assert_eq!(fold("SS"), "ss");
    assert_eq!(fold("ß"), "ß");
}

#[test]
fn case_insensitive_search_handles_chars_whose_utf8_length_changes() {
    // `İ` (2 bytes) folds to `i` (1 byte), the Kelvin sign (3 bytes) to `k`: the folded text is
    // ASCII here while the original is not, and the positions must be the original's.
    let text = "İstanbul \u{212a} kelvin İ";
    let mut doc = Doc::new(text, 0);
    assert_eq!(doc.index.matches(&doc.buf, &q("i")).starts(), [0, 15, 18]);
    assert_eq!(doc.index.matches(&doc.buf, &q("k")).starts(), [9, 11]);
    assert!(doc.mv(&q("kelvin"), false, false));
    assert_eq!(doc.cursor(), 11);
    // With Match Case the original text is searched.
    assert_eq!(doc.index.count(&doc.buf, &qc("i")), 1);
    assert_eq!(doc.index.count(&doc.buf, &qc("İ")), 2);
}

#[test]
fn eszett_matches_capital_eszett_but_not_ss() {
    let mut doc = Doc::new("Straße STRASSE STRAẞE", 0);
    assert_eq!(doc.index.matches(&doc.buf, &q("ß")).starts(), [4, 19]);
    assert_eq!(doc.index.matches(&doc.buf, &q("ẞ")).starts(), [4, 19]);
    // Only the "SS" of STRASSE: there is no multi-char folding.
    assert_eq!(doc.index.matches(&doc.buf, &q("ss")).starts(), [11]);
    assert_eq!(doc.index.count(&doc.buf, &qc("ß")), 1);
}

#[test]
fn positions_are_char_indices_in_text_with_wide_and_combining_chars() {
    let text = "日本語 🐵 x 🐵 e\u{301}x";
    let mut doc = Doc::new(text, 0);
    assert_eq!(doc.index.matches(&doc.buf, &q("🐵")).starts(), [4, 8]);
    assert_eq!(doc.index.matches(&doc.buf, &q("x")).starts(), [6, 12]);
    assert!(doc.mv(&q("🐵"), false, false));
    assert_eq!(doc.cursor(), 4);
    assert!(doc.mv(&q("🐵"), false, false));
    assert_eq!(doc.cursor(), 8);
    assert!(doc.mv(&q("x"), false, false));
    assert_eq!(doc.cursor(), 12);
}

#[test]
fn a_match_inside_a_grapheme_cluster_snaps_the_cursor_to_the_cluster() {
    // "e" + combining acute is one grapheme: searching for the "e" is fine, searching for the
    // accent alone puts the cursor at the cluster start instead of splitting it.
    let mut doc = Doc::new("xe\u{301}y", 0);
    assert!(doc.mv(&q("\u{301}"), false, false));
    assert_eq!(doc.cursor(), 1);
    let family = "a👨\u{200d}👩\u{200d}👧b";
    let mut doc = Doc::new(family, 0);
    assert!(doc.mv(&q("👩"), false, false));
    assert_eq!(doc.cursor(), 1, "the start of the family emoji");
    assert!(doc.mv(&q("b"), false, false));
    assert_eq!(doc.cursor(), family.chars().count() - 1);
}

#[test]
fn the_text_around_a_grapheme_cluster_does_not_confuse_the_char_byte_mapping() {
    // Longer than one BLOCK of the char/byte table, with multi-byte chars throughout.
    let text = format!("{}{}", "äöü🐵".repeat(300), "needle");
    let mut doc = Doc::new(&text, 0);
    let expected = 1200;
    assert_eq!(
        doc.index.matches(&doc.buf, &q("needle")).starts(),
        [expected]
    );
    assert!(doc.mv(&q("NEEDLE"), false, false));
    assert_eq!(doc.cursor(), expected);
    assert!(doc.mv(&q("needle"), false, true));
    assert_eq!(doc.cursor(), expected);
    assert!(doc.mv(&qc("🐵"), false, true));
    assert_eq!(doc.cursor(), expected - 1);
}

// ---- close ------------------------------------------------------------------------------------

#[test]
fn closing_selects_the_match_with_the_cursor_at_its_start() {
    let mut doc = Doc::new("one two three two", 4);
    assert!(select_match_at_cursor(
        &mut doc.index,
        &mut doc.buf,
        &q("two")
    ));
    assert_eq!(
        doc.buf.selection_anchor(),
        Some(7),
        "anchor at the match end"
    );
    assert_eq!(doc.cursor(), 4, "cursor at the match start");
    assert_eq!(doc.buf.selected_text().as_deref(), Some("two"));
}

#[test]
fn closing_searches_from_the_cursor_without_wrapping() {
    let mut doc = Doc::new("two one", 4);
    assert!(!select_match_at_cursor(
        &mut doc.index,
        &mut doc.buf,
        &q("two")
    ));
    assert_eq!(doc.buf.selection_anchor(), None);
    assert_eq!(doc.cursor(), 4);
    // The match later in the text is found even if the cursor is in the middle of the line.
    let mut doc = Doc::new("a two two", 3);
    assert!(select_match_at_cursor(
        &mut doc.index,
        &mut doc.buf,
        &q("two")
    ));
    assert_eq!(doc.cursor(), 6, "the first match at or after the cursor");
    assert_eq!(doc.buf.selection_anchor(), Some(9));
}

// ---- status info ------------------------------------------------------------------------------

#[test]
fn info_texts() {
    let mut doc = Doc::new("a b a b a", 0);
    let info = |doc: &mut Doc, query: &FindQuery| doc.index.info(&doc.buf, query);
    assert_eq!(info(&mut doc, &q("")), "");
    assert_eq!(info(&mut doc, &q("zz")), "(no matches)");
    // On a match: the 1-based number of it.
    doc.buf.set_cursor(0);
    assert_eq!(info(&mut doc, &q("a")), "(match 1 of 3)");
    doc.buf.set_cursor(4);
    assert_eq!(info(&mut doc, &q("a")), "(match 2 of 3)");
    doc.buf.set_cursor(8);
    assert_eq!(info(&mut doc, &q("a")), "(match 3 of 3)");
    // Not on a match: just the count.
    doc.buf.set_cursor(1);
    assert_eq!(info(&mut doc, &q("a")), "(3 matches)");
    doc.buf.set_cursor(9);
    assert_eq!(info(&mut doc, &q("a")), "(3 matches)");
    doc.buf.set_cursor(0);
    assert_eq!(info(&mut doc, &q("b a b")), "(1 match)");
    doc.buf.set_cursor(2);
    assert_eq!(info(&mut doc, &q("b a b")), "(match 1 of 1)");
}

#[test]
fn info_compares_case_like_the_search() {
    let mut doc = Doc::new("Ab ab AB", 3);
    assert_eq!(doc.index.info(&doc.buf, &q("AB")), "(match 2 of 3)");
    assert_eq!(doc.index.info(&doc.buf, &qc("AB")), "(1 match)");
    doc.buf.set_cursor(6);
    assert_eq!(doc.index.info(&doc.buf, &qc("AB")), "(match 1 of 1)");
}

#[test]
fn info_with_overlapping_occurrences_follows_python() {
    // "aaa" / "aa": one counted match; at cursor 1 the text *is* "aa", so Python says
    // (match 1 of 1): the matches that end before the cursor are none.
    let mut doc = Doc::new("aaa", 1);
    assert_eq!(doc.index.info(&doc.buf, &q("aa")), "(match 1 of 1)");
}

// ---- the cache --------------------------------------------------------------------------------

#[test]
fn matches_are_cached_per_revision_query_and_match_case() {
    let mut doc = Doc::new("one two one", 0);
    let a = doc.index.matches(&doc.buf, &q("one"));
    let b = doc.index.matches(&doc.buf, &q("one"));
    assert!(Rc::ptr_eq(&a, &b));
    assert_eq!(
        doc.index.stats,
        Stats {
            haystack_builds: 1,
            scans: 1
        }
    );

    // A new query scans again but reuses the folded copy of the text.
    doc.index.matches(&doc.buf, &q("two"));
    assert_eq!(
        doc.index.stats,
        Stats {
            haystack_builds: 1,
            scans: 2
        }
    );
    // Match Case needs the original text.
    doc.index.matches(&doc.buf, &qc("two"));
    assert_eq!(
        doc.index.stats,
        Stats {
            haystack_builds: 2,
            scans: 3
        }
    );
    // Moving the cursor and reading the info do not scan again.
    doc.buf.set_cursor(4);
    doc.index.info(&doc.buf, &qc("two"));
    assert_eq!(doc.index.stats.scans, 3);

    // An edit invalidates everything.
    doc.buf.insert("x");
    let c = doc.index.matches(&doc.buf, &qc("two"));
    assert_eq!(
        doc.index.stats,
        Stats {
            haystack_builds: 3,
            scans: 4
        }
    );
    assert_eq!(c.starts(), [5]);
}

#[test]
fn the_cache_follows_undo_and_redo() {
    let mut doc = Doc::new("a b", 0);
    assert_eq!(doc.index.count(&doc.buf, &q("b")), 1);
    doc.buf.replace_range(0..3, "b b b");
    assert_eq!(doc.index.count(&doc.buf, &q("b")), 3);
    doc.buf.undo();
    assert_eq!(doc.index.count(&doc.buf, &q("b")), 1);
    doc.buf.redo();
    assert_eq!(doc.index.count(&doc.buf, &q("b")), 3);
}

#[test]
fn invalidate_drops_the_copies_of_the_document() {
    let mut doc = Doc::new("a b", 0);
    doc.index.count(&doc.buf, &q("b"));
    doc.index.invalidate();
    doc.index.count(&doc.buf, &q("b"));
    assert_eq!(doc.index.stats.haystack_builds, 2);
}

#[test]
fn starting_in_and_ending_by_use_binary_search_on_the_match_list() {
    let mut doc = Doc::new("ab ab ab ab", 0);
    let m = doc.index.matches(&doc.buf, &q("ab"));
    assert_eq!(m.starting_in(3..9), [3, 6]);
    assert_eq!(m.starting_in(4..6), [] as [usize; 0]);
    assert_eq!(m.starting_in(0..100), [0, 3, 6, 9]);
    assert_eq!(m.ending_by(0), 0);
    assert_eq!(m.ending_by(2), 1);
    assert_eq!(m.ending_by(4), 1);
    assert_eq!(m.ending_by(6), 2);
}

// ---- replace ----------------------------------------------------------------------------------

#[test]
fn replace_moves_to_the_next_match_including_the_current_position_first() {
    let mut doc = Doc::new("x a x a x", 1);
    // The cursor is before the first "a": Replace replaces that one.
    assert_eq!(
        doc.replace(&q("a"), "b", false),
        ReplaceOutcome::Replaced(1)
    );
    assert_eq!(doc.text(), "x b x a x");
    assert_eq!(doc.cursor(), 6, "now on the next match");
    assert_eq!(
        doc.replace(&q("a"), "b", false),
        ReplaceOutcome::Replaced(1)
    );
    assert_eq!(doc.text(), "x b x b x");
    assert_eq!(doc.replace(&q("a"), "b", false), ReplaceOutcome::NoMatch);
}

#[test]
fn replace_wraps_around_to_the_first_match() {
    let mut doc = Doc::new("a x a", 5);
    assert_eq!(
        doc.replace(&q("a"), "z", false),
        ReplaceOutcome::Replaced(1)
    );
    assert_eq!(doc.text(), "z x a");
    assert_eq!(doc.cursor(), 4);
}

#[test]
fn a_replacement_containing_the_query_is_not_replaced_again() {
    let mut doc = Doc::new("aXa", 0);
    assert_eq!(
        doc.replace(&q("a"), "aa", false),
        ReplaceOutcome::Replaced(1)
    );
    assert_eq!(doc.text(), "aaXa");
    assert_eq!(doc.cursor(), 3, "after the replacement, on the next match");
}

#[test]
fn replace_clears_the_selection() {
    let mut doc = Doc::new("a a", 0);
    doc.buf.select(0, 3);
    doc.replace(&q("a"), "b", false);
    assert_eq!(doc.buf.selection_anchor(), None);
}

#[test]
fn replace_is_one_undo_step_and_restores_the_cursor() {
    let mut doc = Doc::new("a a", 2);
    doc.replace(&q("a"), "bcd", false);
    assert_eq!(doc.text(), "a bcd");
    doc.buf.undo();
    assert_eq!(doc.text(), "a a", "one Ctrl+Z undoes the replacement");
    assert_eq!(doc.cursor(), 2);
    doc.buf.redo();
    assert_eq!(doc.text(), "a bcd");
}

#[test]
fn replace_all_replaces_every_match_case_insensitively() {
    let mut doc = Doc::new("Foo foo FOO fOo", 0);
    assert_eq!(
        doc.replace(&q("foo"), "bar", true),
        ReplaceOutcome::Replaced(4)
    );
    assert_eq!(doc.text(), "bar bar bar bar");
    let mut doc = Doc::new("Foo foo FOO", 0);
    assert_eq!(
        doc.replace(&qc("foo"), "bar", true),
        ReplaceOutcome::Replaced(1)
    );
    assert_eq!(doc.text(), "Foo bar FOO");
}

#[test]
fn replace_all_keeps_the_numeric_cursor_position_clamped_to_the_new_text() {
    // Python assigned the buffer text: the cursor index stays (here moved to the first match
    // at or after it) and is clamped to the new length.
    let mut doc = Doc::new("xx aaaa yy", 6);
    doc.replace(&q("aaaa"), "b", true);
    assert_eq!(doc.text(), "xx b yy");
    assert_eq!(
        doc.cursor(),
        3,
        "the match was found by wrapping to position 3"
    );
    let mut doc = Doc::new("a long line with abc", 20);
    doc.replace(&q("a long line with abc"), "x", true);
    assert_eq!(doc.text(), "x");
    assert_eq!(doc.cursor(), 0);
}

#[test]
fn replace_all_is_one_undo_step() {
    let mut doc = Doc::new("a a a\na a", 3);
    doc.replace(&q("a"), "bb", true);
    assert_eq!(doc.text(), "bb bb bb\nbb bb");
    assert_eq!(doc.buf.undo_depth(), 1);
    doc.buf.undo();
    assert_eq!(doc.text(), "a a a\na a");
    assert_eq!(doc.cursor(), 4, "the cursor of the match it moved to");
    assert!(!doc.buf.can_undo());
    doc.buf.redo();
    assert_eq!(doc.text(), "bb bb bb\nbb bb");
}

#[test]
fn replace_all_inserts_replacement_literally_requirement_10_4() {
    let mut doc = Doc::new("x a y a", 0);
    let replacement = "a\\1\\n";
    assert_eq!(
        doc.replace(&q("a"), replacement, true),
        ReplaceOutcome::Replaced(2)
    );
    assert_eq!(doc.text(), "x a\\1\\n y a\\1\\n");
    for replacement in [
        "\\", "\\\\", "\\g<0>", "\\d+", "$1", "%s", "\\u00e9", "\\x41",
    ] {
        let mut doc = Doc::new("a-a", 0);
        doc.replace(&q("a"), replacement, true);
        assert_eq!(doc.text(), format!("{replacement}-{replacement}"));
    }
    // Replace (one) is literal as well.
    let mut doc = Doc::new("a", 0);
    doc.replace(&q("a"), "\\1", false);
    assert_eq!(doc.text(), "\\1");
}

#[test]
fn replace_all_in_non_ascii_text() {
    let mut doc = Doc::new("äÖü İ ß ẞ 🐵 ö", 0);
    doc.replace(&q("ö"), "oe", true);
    assert_eq!(doc.text(), "äoeü İ ß ẞ 🐵 oe");
    doc.replace(&q("ß"), "ss", true);
    assert_eq!(doc.text(), "äoeü İ ss ss 🐵 oe");
    doc.replace(&q("i"), "I", true);
    assert_eq!(doc.text(), "äoeü I ss ss 🐵 oe");
    doc.replace(&q("🐵"), "🙈🙉", true);
    assert_eq!(doc.text(), "äoeü I ss ss 🙈🙉 oe");
}

#[test]
fn replace_all_with_an_empty_replacement_deletes_the_matches() {
    let mut doc = Doc::new("a-b-c", 0);
    doc.replace(&q("-"), "", true);
    assert_eq!(doc.text(), "abc");
}

#[test]
fn replace_all_works_across_lines_and_only_between_first_and_last_match() {
    let mut doc = Doc::new("keep\nx\nmid\nx\nkeep", 0);
    doc.replace(&q("x"), "yy", true);
    assert_eq!(doc.text(), "keep\nyy\nmid\nyy\nkeep");
    let edits = doc.buf.edits_since(0).unwrap();
    assert_eq!(edits.len(), 1, "one change for the highlighter");
    assert_eq!(edits[0].start, 5, "from the first match");
    assert_eq!(edits[0].removed_chars, 7, "to the end of the last one");
}

#[test]
fn replace_in_a_read_only_buffer_is_blocked() {
    for all in [false, true] {
        let mut buf = TextBuffer::with_read_only("a a a", true);
        buf.set_cursor(2);
        let mut index = FindIndex::new();
        let outcome = replace_match(&mut index, &mut buf, &q("a"), "b", all);
        assert_eq!(outcome, ReplaceOutcome::ReadOnly);
        assert_eq!(buf.text(), "a a a");
        assert_eq!(buf.cursor(), 2);
        assert_eq!(buf.revision(), 0);
    }
}

#[test]
fn the_easter_egg_needs_equal_texts_matches_and_match_case() {
    let doc_text = "Mind mind";
    for all in [false, true] {
        // All three conditions: the animation, and nothing changes.
        let mut doc = Doc::new(doc_text, 0);
        assert_eq!(
            doc.replace(&qc("Mind"), "Mind", all),
            ReplaceOutcome::MindBlown
        );
        assert_eq!(doc.text(), doc_text);
        assert_eq!(doc.cursor(), 0);
        assert_eq!(doc.buf.revision(), 0);

        // Match Case off: an ordinary (no-op) replacement.
        let mut doc = Doc::new(doc_text, 0);
        assert!(matches!(
            doc.replace(&q("Mind"), "Mind", all),
            ReplaceOutcome::Replaced(_)
        ));
        // The texts differ (even by case).
        let mut doc = Doc::new(doc_text, 0);
        assert!(matches!(
            doc.replace(&qc("Mind"), "mind", all),
            ReplaceOutcome::Replaced(_)
        ));
        // No matches.
        let mut doc = Doc::new(doc_text, 0);
        assert_eq!(doc.replace(&qc("zzz"), "zzz", all), ReplaceOutcome::NoMatch);
        // Empty texts have no matches either.
        let mut doc = Doc::new(doc_text, 0);
        assert_eq!(doc.replace(&qc(""), "", all), ReplaceOutcome::NoMatch);
    }
}

#[test]
fn the_easter_egg_also_fires_in_a_read_only_buffer() {
    // Python checks it before touching the buffer.
    let mut buf = TextBuffer::with_read_only("aa", true);
    let mut index = FindIndex::new();
    assert_eq!(
        replace_match(&mut index, &mut buf, &qc("a"), "a", false),
        ReplaceOutcome::MindBlown
    );
}

// ---- properties -------------------------------------------------------------------------------

/// The reference implementation: char by char, folding each char, left to right, non-overlapping.
fn naive_matches(text: &str, query: &FindQuery) -> Vec<usize> {
    let chars: Vec<char> = text.chars().collect();
    let needle: Vec<char> = query.text.chars().collect();
    let same = |a: char, b: char| {
        if query.match_case {
            a == b
        } else {
            fold_char(a) == fold_char(b)
        }
    };
    let mut out = Vec::new();
    if needle.is_empty() {
        return out;
    }
    let mut i = 0;
    while i + needle.len() <= chars.len() {
        if (0..needle.len()).all(|k| same(chars[i + k], needle[k])) {
            out.push(i);
            i += needle.len();
        } else {
            i += 1;
        }
    }
    out
}

fn naive_occurrences(text: &str, query: &FindQuery) -> Vec<usize> {
    let chars: Vec<char> = text.chars().collect();
    let needle: Vec<char> = query.text.chars().collect();
    let same = |a: char, b: char| {
        if query.match_case {
            a == b
        } else {
            fold_char(a) == fold_char(b)
        }
    };
    (0..chars.len() + 1)
        .filter(|&i| {
            !needle.is_empty()
                && i + needle.len() <= chars.len()
                && (0..needle.len()).all(|k| same(chars[i + k], needle[k]))
        })
        .collect()
}

/// Texts over a small alphabet that has ASCII, both cases, multi-byte chars, folding oddities,
/// combining marks, an emoji and line breaks.
fn text_strategy() -> impl Strategy<Value = String> {
    proptest::collection::vec(
        prop::sample::select(vec![
            'a', 'A', 'b', 'B', 'x', ' ', '\n', 'ß', 'ẞ', 'İ', 'i', 'I', 'ı', 'K', 'k', '\u{212a}',
            'ä', 'Ä', '\u{301}', '🐵', 'ς', 'σ',
        ]),
        0..60,
    )
    .prop_map(|chars| chars.into_iter().collect())
}

fn query_strategy() -> impl Strategy<Value = FindQuery> {
    (
        proptest::collection::vec(
            prop::sample::select(vec![
                'a', 'A', 'b', 'x', 'ß', 'ẞ', 'i', 'İ', 'k', 'ä', '🐵', 'σ',
            ]),
            1..4,
        ),
        any::<bool>(),
    )
        .prop_map(|(chars, match_case)| FindQuery {
            text: chars.into_iter().collect(),
            match_case,
        })
}

#[derive(Debug, Clone)]
enum Edit {
    Insert(usize, String),
    Delete(usize, usize),
    Undo,
}

fn edit_strategy() -> impl Strategy<Value = Edit> {
    prop_oneof![
        (0usize..80, text_strategy()).prop_map(|(at, text)| Edit::Insert(at, text)),
        (0usize..80, 0usize..6).prop_map(|(at, len)| Edit::Delete(at, len)),
        Just(Edit::Undo),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(200))]

    /// The cached match list equals a naive scan for any text, query and case flag, and stays
    /// equal across random edits (the cache is invalidated by the revision).
    #[test]
    fn cached_matches_equal_a_naive_scan_across_edits(
        text in text_strategy(),
        queries in proptest::collection::vec(query_strategy(), 1..4),
        edits in proptest::collection::vec(edit_strategy(), 0..8),
    ) {
        let mut buf = TextBuffer::new(&text);
        let mut index = FindIndex::new();
        let check = |buf: &TextBuffer, index: &mut FindIndex| -> Result<(), TestCaseError> {
            let text = buf.text();
            for query in &queries {
                let matches = index.matches(buf, query);
                prop_assert_eq!(matches.starts(), &naive_matches(&text, query)[..], "text {:?} query {:?}", text, query);
                // Asking again hits the cache.
                let scans = index.stats.scans;
                index.matches(buf, query);
                prop_assert_eq!(index.stats.scans, scans);
            }
            Ok(())
        };
        check(&buf, &mut index)?;
        for edit in edits {
            match edit {
                Edit::Insert(at, s) => { let at = at.min(buf.len_chars()); buf.replace_range(at..at, &s); }
                Edit::Delete(at, len) => { let at = at.min(buf.len_chars()); buf.replace_range(at..at + len, ""); }
                Edit::Undo => { buf.undo(); }
            }
            check(&buf, &mut index)?;
        }
    }

    /// The fresh-scan searches find the leftmost occurrence at or after a position and the
    /// rightmost one that ends at or before it.
    #[test]
    fn directed_searches_equal_a_naive_scan(
        text in text_strategy(),
        query in query_strategy(),
        pos in 0usize..70,
    ) {
        let buf = TextBuffer::new(&text);
        let mut index = FindIndex::new();
        let all = naive_occurrences(&text, &query);
        let pos = pos.min(buf.len_chars());
        let len = query.char_len();
        prop_assert_eq!(index.find_from(&buf, &query, pos), all.iter().copied().find(|&s| s >= pos));
        prop_assert_eq!(
            index.rfind_before(&buf, &query, pos),
            all.iter().copied().rev().find(|&s| s + len <= pos)
        );
    }

    /// Replace All is a literal, non-overlapping replacement of the naive matches, and one undo
    /// step brings the text back.
    #[test]
    fn replace_all_equals_a_naive_literal_replacement(
        text in text_strategy(),
        query in query_strategy(),
        with in "[a-z\\\\$1%{}\n]{0,4}",
    ) {
        prop_assume!(!(query.text == with && query.match_case));
        let mut buf = TextBuffer::new(&text);
        let mut index = FindIndex::new();
        let starts = naive_matches(&text, &query);
        let len = query.char_len();
        let chars: Vec<char> = text.chars().collect();
        let mut expected = String::new();
        let mut i = 0;
        for &s in &starts {
            expected.extend(&chars[i..s]);
            expected.push_str(&with);
            i = s + len;
        }
        expected.extend(&chars[i..]);

        let outcome = replace_match(&mut index, &mut buf, &query, &with, true);
        if starts.is_empty() {
            prop_assert_eq!(outcome, ReplaceOutcome::NoMatch);
        } else {
            prop_assert_eq!(outcome, ReplaceOutcome::Replaced(starts.len()));
        }
        prop_assert_eq!(buf.text(), expected);
        prop_assert!(buf.cursor() <= buf.len_chars());
        buf.undo();
        prop_assert_eq!(buf.text(), text);
    }
}

// ---- highlighting -----------------------------------------------------------------------------

mod highlight_tests {
    use super::*;
    use crate::editor::overlays::{self, Classes, LineInput};
    use crate::find::highlight::FindLine;

    /// The find classes of the cells of `line` (the text of a line of the document starting at
    /// char `line_start`), with the cursor at document char `cursor`.
    fn classes(doc: &mut Doc, query: &FindQuery, line: usize, cursor: usize) -> Vec<Classes> {
        let matches = doc.index.matches(&doc.buf, query);
        let start = doc.buf.line_start(line);
        let end = doc.buf.line_end(line);
        let text = doc
            .buf
            .line(line)
            .unwrap()
            .trim_end_matches('\n')
            .to_owned();
        let find = FindLine::new(&matches, start, end, cursor);
        let overlay = overlays::compute(&LineInput {
            text: &text,
            spans: &[],
            selection: None,
            word: "",
            find: Some(&find),
            brackets: &[],
        });
        overlay
            .cells
            .iter()
            .map(|c| {
                let mut only = Classes::NONE;
                for class in [Classes::FIND, Classes::FIND_CURRENT] {
                    if c.classes.contains(class) {
                        only.insert(class);
                    }
                }
                only
            })
            .collect()
    }

    fn marks(classes: &[Classes]) -> String {
        classes
            .iter()
            .map(|c| {
                if c.contains(Classes::FIND_CURRENT) {
                    'C'
                } else if c.contains(Classes::FIND) {
                    'm'
                } else {
                    '.'
                }
            })
            .collect()
    }

    #[test]
    fn matches_get_the_search_class_and_the_one_under_the_cursor_the_current_class() {
        let mut doc = Doc::new("ab ab ab", 4);
        let c = classes(&mut doc, &q("ab"), 0, 4);
        assert_eq!(marks(&c), "mm.CC.mm");
        // The cursor at the start and at the end of a match count as on it only at the start.
        let c = classes(&mut doc, &q("ab"), 0, 3);
        assert_eq!(marks(&c), "mm.CC.mm");
        let c = classes(&mut doc, &q("ab"), 0, 2);
        assert_eq!(
            marks(&c),
            "mm.mm.mm",
            "the cursor after a match is not on it"
        );
        let c = classes(&mut doc, &q("ab"), 0, 8);
        assert_eq!(marks(&c), "mm.mm.mm");
    }

    #[test]
    fn only_the_cursors_line_has_a_current_match() {
        let mut doc = Doc::new("ab\nab\nab", 0);
        for (line, expected) in [(0, "CC"), (1, "mm"), (2, "mm")] {
            let c = classes(&mut doc, &q("ab"), line, 0);
            assert_eq!(marks(&c), expected, "line {line}");
        }
        let c = classes(&mut doc, &q("ab"), 1, 4);
        assert_eq!(marks(&c), "CC", "line positions are relative to the line");
    }

    #[test]
    fn matches_are_marked_per_grapheme_in_text_with_wide_and_combining_chars() {
        // "é" (e + acute), the monkey, then the match.
        let mut doc = Doc::new("e\u{301}🐵ab", 0);
        let c = classes(&mut doc, &q("AB"), 0, 0);
        assert_eq!(marks(&c), "..mm", "cells are graphemes: é, 🐵, a, b");
        // A match that starts inside a cluster marks the cluster.
        let c = classes(&mut doc, &q("\u{301}"), 0, 99);
        assert_eq!(marks(&c), "m...");
    }

    #[test]
    fn a_line_without_matches_and_an_empty_match_list_mark_nothing() {
        let mut doc = Doc::new("abc\nxyz", 0);
        let c = classes(&mut doc, &q("x"), 0, 0);
        assert_eq!(marks(&c), "...");
        let c = classes(&mut doc, &q(""), 1, 0);
        assert_eq!(marks(&c), "...");
    }

    #[test]
    fn the_find_class_is_added_to_the_word_class_not_instead_of_it() {
        let mut doc = Doc::new("word", 0);
        let matches = doc.index.matches(&doc.buf, &q("or"));
        let find = FindLine::new(&matches, 0, 4, 99);
        let overlay = overlays::compute(&LineInput {
            text: "word",
            spans: &[],
            selection: None,
            word: "word",
            find: Some(&find),
            brackets: &[],
        });
        let kinds: Vec<(bool, bool)> = overlay
            .cells
            .iter()
            .map(|c| {
                (
                    c.classes.contains(Classes::WORD),
                    c.classes.contains(Classes::FIND),
                )
            })
            .collect();
        assert_eq!(
            kinds,
            [(true, false), (true, true), (true, true), (true, false)]
        );
    }
}
