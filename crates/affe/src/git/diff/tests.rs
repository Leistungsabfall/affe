//! Tests of the diff marks: the hunk-to-mark rules on examples, the invariants of the marks over
//! random edits, and a differential test against the system `diff --unified=0` with the Python
//! parser as the reference.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::process::Command;

use proptest::prelude::*;

use super::*;
use crate::file::testutil::TempDir;

use Mark::{Added, Deleted, Modified};

fn m(old: &str, new: &str) -> Vec<(usize, Mark)> {
    marks(old.as_bytes(), new.as_bytes())
}

// ---- the examples of the Python tests and the rules -------------------------------------------

#[test]
fn identical_texts_have_no_marks() {
    assert_eq!(m("", ""), []);
    assert_eq!(m("a\nb\n", "a\nb\n"), []);
    assert_eq!(m("a\nb", "a\nb"), []);
}

#[test]
fn the_python_test_modified_and_added() {
    // `test_inline_diff_for_file_path_with_spaces`: lines 1 and 3 (0-based).
    assert_eq!(m("a\nb\nc\n", "a\nB\nc\nd\n"), [(1, Modified), (3, Added)]);
}

#[test]
fn added_lines() {
    assert_eq!(m("a\nb\n", "a\nx\nb\n"), [(1, Added)]);
    assert_eq!(m("a\nb\n", "x\ny\na\nb\n"), [(0, Added), (1, Added)]);
    assert_eq!(m("a\nb\n", "a\nb\nx\n"), [(2, Added)]);
    // Into an empty (but tracked) file.
    assert_eq!(m("", "a\nb\n"), [(0, Added), (1, Added)]);
}

#[test]
fn modified_lines() {
    assert_eq!(m("a\nb\nc\n", "a\nB\nc\n"), [(1, Modified)]);
    // More lines than before: all of them are modifications.
    assert_eq!(
        m("a\nb\nc\n", "a\nx\ny\nz\nc\n"),
        [(1, Modified), (2, Modified), (3, Modified)]
    );
    // Fewer lines than before: the remaining one is a modification, no deletion mark.
    assert_eq!(m("a\nb\nc\nd\n", "a\nx\nd\n"), [(1, Modified)]);
}

#[test]
fn deleted_lines_are_marked_on_the_line_above() {
    // `@@ -2 +1,0 @@`: the Python marks line max(0, 1 - 1) = 0.
    assert_eq!(m("a\nb\nc\n", "a\nc\n"), [(0, Deleted)]);
    assert_eq!(m("a\nb\nc\nd\n", "a\nb\nd\n"), [(1, Deleted)]);
    // Several lines in a row are one mark.
    assert_eq!(m("a\nb\nc\nd\ne\n", "a\ne\n"), [(0, Deleted)]);
    // At the end of the file.
    assert_eq!(m("a\nb\nc\n", "a\nb\n"), [(1, Deleted)]);
}

#[test]
fn deleting_the_first_lines_marks_line_zero() {
    // `@@ -1 +0,0 @@`: `max(0, 0 - 1)` is 0, the line *below* the deletion.
    assert_eq!(m("a\nb\nc\n", "b\nc\n"), [(0, Deleted)]);
    assert_eq!(m("a\nb\n", ""), [(0, Deleted)]);
    assert_eq!(m("a\nb\nc\n", "c\n"), [(0, Deleted)]);
    // The next hunk is unaffected.
    assert_eq!(m("a\nb\nc\nd\n", "b\nX\n"), [(0, Deleted), (1, Modified)]);
}

#[test]
fn several_hunks() {
    assert_eq!(
        m("1\n2\n3\n4\n5\n6\n7\n8\n", "1\nB\n3\n5\n6\nX\n7\n8\nY\n"),
        [
            (1, Modified), // 2 -> B
            (2, Deleted),  // 4 removed, below line 3 (index 2)
            (5, Added),    // X
            (8, Added),    // Y
        ]
    );
}

#[test]
fn the_final_newline_makes_the_last_line_differ() {
    // GNU diff prints "\ No newline at end of file"; Python sees a `-`/`+` pair: modified.
    assert_eq!(m("a\nb\n", "a\nb"), [(1, Modified)]);
    assert_eq!(m("a\nb", "a\nb\n"), [(1, Modified)]);
    // Appending a line to a file without a final newline changes the old last line, too.
    assert_eq!(m("a\nb", "a\nb\nc\n"), [(1, Modified), (2, Modified)]);
    // The editor's empty last line after a final newline is not a line of the file.
    assert_eq!(m("a\n", "a\n"), []);
    assert_eq!(m("a\n", "a\n\n"), [(1, Added)]);
}

#[test]
fn crlf_in_the_index_makes_every_line_modified() {
    assert_eq!(m("a\r\nb\r\n", "a\nb\n"), [(0, Modified), (1, Modified)]);
}

#[test]
fn a_removed_line_that_is_not_utf8_gives_no_marks_like_python() {
    // Python could not decode the output of `diff`.
    let old = b"a\n\xff\xfe\nc\n";
    assert_eq!(marks(old, b"a\nB\nc\n"), []);
    // Invalid bytes in lines that are kept are fine.
    assert_eq!(marks(old, b"a\n\xff\xfe\nX\n"), [(2, Modified)]);
}

// ---- runs of identical lines: GNU diff puts the change last -----------------------------------

#[test]
fn a_line_inserted_into_a_run_of_identical_lines_is_the_last_one() {
    assert_eq!(m("a\nx\nx\nb\n", "a\nx\nx\nx\nb\n"), [(3, Added)]);
    assert_eq!(m("x\nx\n", "x\nx\nx\n"), [(2, Added)]);
    assert_eq!(m("x\n", "x\nx\nx\n"), [(1, Added), (2, Added)]);
}

#[test]
fn a_line_removed_from_a_run_of_identical_lines_is_the_last_one() {
    // The deletion mark is on the line above the removal, so after sliding down it is the last
    // line of the run that remains.
    assert_eq!(m("a\nx\nx\nx\nb\n", "a\nx\nx\nb\n"), [(2, Deleted)]);
}

#[test]
fn a_block_inserted_after_a_similar_block_slides_down() {
    // The classic: a new block `{ c }` after `{ a }` is inserted after the repeated `}`/`{`.
    let old = "{\n  a\n}\n{\n  b\n}\n";
    let new = "{\n  a\n}\n{\n  c\n}\n{\n  b\n}\n";
    assert_eq!(
        m(old, new),
        [(4, Added), (5, Added), (6, Added)],
        "same as `diff -U0`: @@ -4,0 +5,3 @@"
    );
}

// ---- the line diff and its boundary shifting --------------------------------------------------

fn ids(lines: &[u8]) -> Vec<u32> {
    lines.iter().map(|&b| u32::from(b)).collect()
}

/// The changes of two strings of one-letter lines.
fn ch(old: &str, new: &str) -> Changes {
    changes(&ids(old.as_bytes()), &ids(new.as_bytes()), None)
}

#[test]
fn changes_flag_the_lines_that_differ() {
    let c = ch("abc", "axc");
    assert_eq!(c.old, [false, true, false]);
    assert_eq!(c.new, [false, true, false]);
    assert_eq!(
        hunks(&c),
        [Hunk {
            old_len: 1,
            new_start: 1,
            new_len: 1
        }]
    );
}

#[test]
fn hunks_are_maximal_groups() {
    let c = ch("abcdef", "aXYdeZf");
    assert_eq!(
        hunks(&c),
        [
            Hunk {
                old_len: 2,
                new_start: 1,
                new_len: 2
            },
            Hunk {
                old_len: 0,
                new_start: 5,
                new_len: 1
            },
        ]
    );
}

#[test]
fn a_removal_next_to_an_insertion_slides_into_one_hunk() {
    // GNU diff merges what touches after sliding: old `a b b`, new `a b c b`... the two `b`
    // are the same line, so the insertion of `c` between them is one hunk wherever it slides.
    let c = ch("abb", "abcb");
    assert_eq!(hunks(&c).len(), 1);
}

/// The cost of a diff and the validity of the unchanged lines.
fn check_valid(old: &[u32], new: &[u32], c: &Changes) {
    assert_eq!(c.old.len(), old.len());
    assert_eq!(c.new.len(), new.len());
    let kept_old: Vec<u32> = old
        .iter()
        .zip(&c.old)
        .filter(|(_, ch)| !**ch)
        .map(|(id, _)| *id)
        .collect();
    let kept_new: Vec<u32> = new
        .iter()
        .zip(&c.new)
        .filter(|(_, ch)| !**ch)
        .map(|(id, _)| *id)
        .collect();
    assert_eq!(kept_old, kept_new, "the unchanged lines pair up");
}

fn lcs(old: &[u32], new: &[u32]) -> usize {
    let mut table = vec![vec![0usize; new.len() + 1]; old.len() + 1];
    for i in 0..old.len() {
        for j in 0..new.len() {
            table[i + 1][j + 1] = if old[i] == new[j] {
                table[i][j] + 1
            } else {
                table[i][j + 1].max(table[i + 1][j])
            };
        }
    }
    table[old.len()][new.len()]
}

fn lines_strategy(alphabet: u32, max: usize) -> impl Strategy<Value = Vec<u32>> {
    proptest::collection::vec(0..alphabet, 0..=max)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(400))]

    /// The shifted changes are still a minimal diff: the unchanged lines pair up, and there are
    /// as many as the longest common subsequence has.
    #[test]
    fn shifting_keeps_a_minimal_valid_diff(
        old in lines_strategy(4, 24),
        new in lines_strategy(4, 24),
    ) {
        let c = changes(&old, &new, None);
        check_valid(&old, &new, &c);
        let kept = c.old.iter().filter(|c| !**c).count();
        prop_assert_eq!(kept, lcs(&old, &new));
    }

    /// Marks lie on lines of the text, and each kind of mark is where the rules put it.
    #[test]
    fn marks_obey_their_invariants(
        old in lines_strategy(5, 20),
        new in lines_strategy(5, 20),
    ) {
        let to_text = |lines: &[u32]| lines.iter().map(|l| format!("l{l}\n")).collect::<String>();
        let marks = marks(to_text(&old).as_bytes(), to_text(&new).as_bytes());
        // Sorted, one per line, on existing lines (line 0 exists even in an empty text).
        prop_assert!(marks.windows(2).all(|w| w[0].0 < w[1].0));
        prop_assert!(marks.iter().all(|&(line, _)| line < new.len().max(1)));
        // The lines without an added/modified mark are a subsequence of the old lines, in
        // order: they were not touched.
        let touched: Vec<usize> = marks.iter().filter(|m| m.1 != Deleted).map(|m| m.0).collect();
        let untouched: Vec<u32> = new
            .iter()
            .enumerate()
            .filter(|(i, _)| !touched.contains(i))
            .map(|(_, l)| *l)
            .collect();
        let mut rest = old.iter();
        prop_assert!(untouched.iter().all(|l| rest.any(|o| o == l)), "untouched lines are old lines");
        // The old lines that are not among them were removed or replaced: a deletion mark can
        // only exist if some old line is gone without a replacement in a hunk of its own.
        if marks.iter().any(|m| m.1 == Deleted) {
            prop_assert!(old.len() > untouched.len());
        }
        // Without any difference: no marks; only insertions: only `Added`.
        if old == new {
            prop_assert!(marks.is_empty());
        }
        if old.len() <= new.len() && lcs(&old, &new) == old.len() {
            prop_assert!(marks.iter().all(|m| m.1 == Added), "pure insertions give only added marks");
        }
        // Pure removals: only deletion marks.
        if lcs(&old, &new) == new.len() {
            prop_assert!(marks.iter().all(|m| m.1 == Deleted), "pure removals give only deleted marks");
        }
    }

    /// Hunks and flags agree: the lines of the added and modified marks are the inserted ones.
    #[test]
    fn marked_lines_are_the_inserted_lines(
        old in lines_strategy(5, 20),
        new in lines_strategy(5, 20),
    ) {
        let c = changes(&old, &new, None);
        let mut map = BTreeMap::new();
        for hunk in hunks(&c) {
            mark_hunk(hunk, &mut map);
        }
        let inserted: Vec<usize> = c.new.iter().enumerate().filter(|(_, c)| **c).map(|(i, _)| i).collect();
        let marked: Vec<usize> = map.iter().filter(|(_, m)| **m != Deleted).map(|(l, _)| *l).collect();
        prop_assert_eq!(inserted, marked);
    }
}

/// The marks derived another way from the same changes: through the gaps between the unchanged
/// lines (the unchanged lines of both versions pair up, so gap `g` is the text between the
/// `g - 1`th and the `g`th pair), where [`hunks`] walks both versions in step.
fn marks_by_gaps(c: &Changes) -> Vec<(usize, Mark)> {
    let unchanged =
        |flags: &[bool]| -> Vec<usize> { (0..flags.len()).filter(|&i| !flags[i]).collect() };
    let (kept_old, kept_new) = (unchanged(&c.old), unchanged(&c.new));
    assert_eq!(kept_old.len(), kept_new.len());
    let mut marks = BTreeMap::new();
    for gap in 0..=kept_old.len() {
        let range = |kept: &[usize], len: usize| {
            let start = if gap == 0 { 0 } else { kept[gap - 1] + 1 };
            let end = kept.get(gap).copied().unwrap_or(len);
            start..end
        };
        let removed = range(&kept_old, c.old.len());
        let inserted = range(&kept_new, c.new.len());
        for line in inserted.clone() {
            // "A `+` line is a modification when a `-` precedes it in the hunk".
            let mark = if removed.is_empty() { Added } else { Modified };
            marks.insert(line, mark);
        }
        if inserted.is_empty() && !removed.is_empty() {
            marks.insert(inserted.start.saturating_sub(1), Deleted);
        }
    }
    marks.into_iter().collect()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(500))]

    /// Property 38: the marks of the hunk-to-mark rules equal the marks of an independent
    /// classification of the same line diff.
    ///
    /// **Validates: Requirements 29.1, 39.4**
    #[test]
    fn hunk_marks_equal_an_independent_classification(
        old in lines_strategy(5, 24),
        new in lines_strategy(5, 24),
    ) {
        let to_text = |lines: &[u32]| lines.iter().map(|l| format!("l{l}\n")).collect::<String>();
        let c = changes(&old, &new, None);
        prop_assert_eq!(
            marks(to_text(&old).as_bytes(), to_text(&new).as_bytes()),
            marks_by_gaps(&c)
        );
    }
}

// ---- a differential test against the system `diff --unified=0` --------------------------------

/// `Some(marks)` of `diff --unified=0 old new` with the parser of the Python code, `None` if
/// there is no `diff` that works.
fn reference_marks(dir: &TempDir, old: &str, new: &str) -> Option<(Vec<(usize, Mark)>, usize)> {
    let (old_path, new_path) = (dir.join("old.txt"), dir.join("new.txt"));
    fs::write(&old_path, old).ok()?;
    fs::write(&new_path, new).ok()?;
    let output = Command::new("diff")
        .arg("--unified=0")
        .arg(&old_path)
        .arg(&new_path)
        .output()
        .ok()?;
    match output.status.code() {
        Some(0) => return Some((Vec::new(), 0)),
        Some(1) => {}
        _ => return None,
    }
    Some(python_marks(&String::from_utf8(output.stdout).ok()?))
}

/// The hunk parser of `update_git_info.run`, line by line, and the number of changed lines.
fn python_marks(output: &str) -> (Vec<(usize, Mark)>, usize) {
    let diff: Vec<&str> = output.trim().split('\n').collect();
    let mut by_line: BTreeMap<usize, Mark> = BTreeMap::new();
    let mut changed = 0;
    for (diff_index, line) in diff.iter().enumerate() {
        if !line.starts_with("@@") {
            continue;
        }
        let start: usize = line
            .rsplit('+')
            .next()
            .unwrap()
            .split(" @@")
            .next()
            .unwrap()
            .split(',')
            .next()
            .unwrap()
            .parse()
            .unwrap();
        let chunk_index = start.saturating_sub(1);
        let rest = &diff[diff_index + 1..];
        let end = rest
            .iter()
            .enumerate()
            .find(|(i, l)| *i > 0 && l.starts_with("@@"))
            .map_or(rest.len(), |(i, _)| i);
        let chunk = &rest[..end];
        let mut counter = 0;
        for (line_index, chunk_line) in chunk.iter().enumerate() {
            let plus_after = chunk[line_index + 1..].iter().any(|l| l.starts_with('+'));
            let minus_before = chunk[..line_index].iter().any(|l| l.starts_with('-'));
            if chunk_line.starts_with('-') {
                changed += 1;
                if !plus_after {
                    by_line.insert(chunk_index + counter, Deleted);
                }
            } else if chunk_line.starts_with('+') {
                changed += 1;
                by_line.insert(
                    chunk_index + counter,
                    if minus_before { Modified } else { Added },
                );
                counter += 1;
            }
        }
    }
    (by_line.into_iter().collect(), changed)
}

fn diff_available() -> bool {
    Command::new("diff").arg("--version").output().is_ok()
}

#[test]
fn the_reference_runs_the_system_diff() {
    let dir = TempDir::new();
    // Skipped (with a message) on a system without a working `diff`.
    match reference_marks(&dir, "a\nb\nc\n", "a\nB\nc\nd\n") {
        Some((marks, changed)) => {
            assert_eq!(marks, [(1, Modified), (3, Added)]);
            assert_eq!(changed, 3);
        }
        None => eprintln!("skipped: no working `diff` on this system"),
    }
}

#[test]
fn the_python_parser_on_a_known_diff_output() {
    let output = "--- a\t2020\n+++ b\t2020\n@@ -2 +2 @@\n-b\n+B\n@@ -4,0 +5,2 @@\n+x\n+y\n@@ -7 +8,0 @@\n-g\n\\ No newline at end of file\n";
    assert_eq!(
        python_marks(output).0,
        [(1, Modified), (4, Added), (5, Added), (7, Deleted)]
    );
}

/// Random texts of `distinct` lines: lines of the old text are kept in order, dropped or replaced,
/// and fresh lines are inserted, so the longest common subsequence is unique and every correct
/// diff gives the same hunks.
fn edited_text() -> impl Strategy<Value = (String, String)> {
    (
        2usize..30,
        proptest::collection::vec(0u8..8, 2..30),
        proptest::collection::vec(0u8..8, 0..6),
    )
        .prop_map(|(n, actions, extras)| {
            let old: Vec<String> = (0..n).map(|i| format!("old line {i}")).collect();
            let mut new = Vec::new();
            let mut fresh = 0;
            for (i, line) in old.iter().enumerate() {
                match actions.get(i % actions.len()).copied().unwrap_or(0) {
                    0 => {} // dropped
                    1 => {
                        new.push(format!("fresh {fresh}"));
                        fresh += 1;
                    } // replaced
                    2 => {
                        new.push(line.clone());
                        new.push(format!("fresh {fresh}"));
                        fresh += 1;
                    } // followed by a new line
                    _ => new.push(line.clone()),
                }
            }
            for _ in extras {
                new.push(format!("fresh {fresh}"));
                fresh += 1;
            }
            let text = |lines: &[String]| lines.iter().map(|l| format!("{l}\n")).collect();
            (text(&old), text(&new))
        })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(120))]

    /// When the lines are distinct the diff is unique: the marks equal those of the system `diff`
    /// under the Python parser.
    #[test]
    fn marks_equal_the_marks_of_system_diff_for_distinct_lines((old, new) in edited_text()) {
        prop_assume!(diff_available());
        let dir = TempDir::new();
        let Some((expected, _)) = reference_marks(&dir, &old, &new) else {
            return Ok(());
        };
        prop_assert_eq!(m(&old, &new), expected);
    }

    /// With repeated lines there are several minimal diffs and `diff` programs differ in which
    /// one they print (this machine's may not be GNU diff). All of them change as many lines.
    #[test]
    fn the_number_of_changed_lines_equals_that_of_system_diff(
        old in lines_strategy(4, 16),
        new in lines_strategy(4, 16),
    ) {
        prop_assume!(diff_available());
        let to_text = |lines: &[u32]| lines.iter().map(|l| format!("l{l}\n")).collect::<String>();
        let (old, new) = (to_text(&old), to_text(&new));
        let dir = TempDir::new();
        let Some((_, expected)) = reference_marks(&dir, &old, &new) else {
            return Ok(());
        };
        // Same ids for equal lines in both texts.
        let mut map: HashMap<&str, u32> = HashMap::new();
        let mut id = |l| {
            let next = map.len() as u32;
            *map.entry(l).or_insert(next)
        };
        let (o, n): (Vec<u32>, Vec<u32>) = (
            old.lines().map(&mut id).collect(),
            new.lines().map(&mut id).collect(),
        );
        let c = changes(&o, &n, None);
        let cost = c.old.iter().chain(&c.new).filter(|c| **c).count();
        prop_assert_eq!(cost, expected);
    }
}

#[test]
fn ties_in_runs_of_identical_lines_are_resolved_like_system_diff() {
    // GNU diff and BSD diff both put the change last in a run of identical lines.
    let dir = TempDir::new();
    for (old, new) in [
        ("a\nx\nx\nb\n", "a\nx\nx\nx\nb\n"),
        ("a\nx\nx\nx\nb\n", "a\nx\nx\nb\n"),
        ("x\nx\n", "x\nx\nx\n"),
        ("a\n\nb\nc\n", "a\n\nb\n\nc\n"),
        (
            "{\n  a\n}\n{\n  b\n}\n",
            "{\n  a\n}\n{\n  c\n}\n{\n  b\n}\n",
        ),
    ] {
        let Some((expected, _)) = reference_marks(&dir, old, new) else {
            eprintln!("skipped: no working `diff` on this system");
            return;
        };
        assert_eq!(m(old, new), expected, "{old:?} -> {new:?}");
    }
}
