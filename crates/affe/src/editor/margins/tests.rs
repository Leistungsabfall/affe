//! Geometry tests of the margins. The scrollbar cases are ported 1:1 from
//! `149165e:test/test_scrollbar_margin.py`; rendering through the whole editor is tested in
//! `editor/tests.rs`.

use std::ops::Range;

use super::*;

const WINDOW_HEIGHT: u16 = 40;
const ROWS_PER_LINE: usize = 5; // every input line is wrapped onto 5 screen rows

/// `render_info` + `button_rows` of the Python test: the rows covered by the button (`None` when
/// nothing is rendered).
fn button_rows(
    vertical_scroll: usize,
    content_height: usize,
    visible_lines: Range<usize>,
    rows_per_line: usize,
) -> Option<Vec<u16>> {
    // One `displayed_lines` entry per screen row, like the real WindowRenderInfo.
    let displayed_lines: Vec<usize> = visible_lines
        .flat_map(|line| std::iter::repeat_n(line, rows_per_line))
        .take(usize::from(WINDOW_HEIGHT))
        .collect();
    let info = MarginInfo {
        displayed_lines: &displayed_lines,
        line_count: content_height,
        cursor_line: 0,
        vertical_scroll,
        window_height: WINDOW_HEIGHT,
        git_marks: &[],
        blame: None,
    };
    scrollbar_thumb_for(&info).map(|t| (t.top..t.bottom).collect())
}

fn rows(range: Range<u16>) -> Option<Vec<u16>> {
    Some(range.collect())
}

#[test]
fn wrapped_lines_at_bottom_stay_inside_window() {
    // Last line is visible, so the button must touch the last row.
    assert_eq!(button_rows(192, 200, 192..200, ROWS_PER_LINE), rows(38..40));
}

#[test]
fn wrapped_lines_size_counts_each_input_line_once() {
    // 8 of 200 lines visible -> int(40 * 8 / 200) = 1 row, not 8 rows.
    assert_eq!(button_rows(0, 200, 0..8, ROWS_PER_LINE), rows(0..1));
}

#[test]
fn unwrapped_lines_at_bottom() {
    assert_eq!(button_rows(160, 200, 160..200, 1), rows(32..40));
}

#[test]
fn last_line_visible_touches_bottom() {
    // 200 lines + trailing empty line, as for a file ending with a newline.
    assert_eq!(button_rows(161, 201, 161..201, 1), rows(32..40));
}

#[test]
fn last_line_not_visible_leaves_gap() {
    // One line is still below the window, so the button must not reach the end.
    assert_eq!(button_rows(160, 201, 160..200, 1), rows(31..39));
}

#[test]
fn fully_visible_content_fills_window() {
    assert_eq!(button_rows(0, 10, 0..10, 1), rows(0..WINDOW_HEIGHT));
}

#[test]
fn scroll_past_end_does_not_leave_window() {
    // Inconsistent input (scrolled beyond the content) must still be clamped.
    let r = button_rows(250, 200, 195..200, ROWS_PER_LINE).unwrap();
    assert!(!r.is_empty());
    assert!(*r.last().unwrap() < WINDOW_HEIGHT);
}

#[test]
fn empty_content_renders_no_scrollbar() {
    assert_eq!(button_rows(0, 0, 0..0, 1), None);
    let info = MarginInfo {
        displayed_lines: &[],
        line_count: 0,
        cursor_line: 0,
        vertical_scroll: 0,
        window_height: WINDOW_HEIGHT,
        git_marks: &[],
        blame: None,
    };
    assert_eq!(scrollbar_thumb_for(&info), None);
}

#[test]
fn plain_number_function_matches_the_displayed_lines_wrapper() {
    // 40 of 200 lines at the top: int(40*0/200)=0 .. int(40*40/200)=8.
    assert_eq!(
        scrollbar_thumb(0, 200, 40, 40, false),
        Some(Thumb { top: 0, bottom: 8 })
    );
    // At least one row, even when int() gives an empty button.
    assert_eq!(
        scrollbar_thumb(0, 100_000, 10, 10, false),
        Some(Thumb { top: 0, bottom: 1 })
    );
    // No window rows: nothing to draw.
    assert_eq!(scrollbar_thumb(0, 10, 0, 1, false), None);
}

#[test]
fn arithmetic_is_python_float_arithmetic() {
    // Python: int(49 * (1 / 49.0)) == 0, because 1/49.0 * 49 is 0.9999999999999999.
    assert_eq!(49.0 * (1.0 / 49.0), 0.999_999_999_999_999_9);
    let t = scrollbar_thumb(1, 49, 49, 10, false).unwrap();
    assert_eq!(t.top, 0);
}

#[test]
fn line_number_width_follows_the_digit_count() {
    for (lines, width) in [
        (1, 3),
        (9, 3),
        (10, 4),
        (99, 4),
        (100, 5),
        (999, 5),
        (1000, 6),
        (99_999, 7),
        (100_000, 8),
    ] {
        assert_eq!(line_number_width(lines), width, "{lines} lines");
        assert_eq!(LineNumberMargin.width(lines, 0), width);
    }
    // A document always has a line; 0 is treated as 1 rather than panicking.
    assert_eq!(line_number_width(0), 3);
}

#[test]
fn margin_set_widths() {
    let m = MarginSet::standard().margins(1234, 0);
    assert_eq!(
        m,
        Margins {
            left: 6,
            // The scrollbar and the git minimap.
            right: 2,
            // The git diff prefix.
            prefix: 2
        }
    );
}

// ---- git prefix and minimap --------------------------------------------------------------------

#[test]
fn the_prefix_glyphs_follow_the_python_rules() {
    use crate::git::Mark::{Added, Deleted, Modified};
    use git_prefix::cell;
    // (mark, line, wrap_count) -> glyph and class; `None` is two blanks.
    assert_eq!(cell(None, 3, 0), None);
    assert_eq!(cell(None, 0, 2), None);
    assert_eq!(cell(Some(Added), 3, 0), Some(('█', "class:git-added")));
    assert_eq!(cell(Some(Added), 3, 4), Some(('█', "class:git-added")));
    assert_eq!(
        cell(Some(Modified), 3, 0),
        Some(('█', "class:git-modified"))
    );
    assert_eq!(cell(Some(Deleted), 3, 0), Some(('▂', "class:git-deleted")));
    // Deleted: the full block on continuation rows and on line 0.
    assert_eq!(cell(Some(Deleted), 3, 1), Some(('█', "class:git-deleted")));
    assert_eq!(cell(Some(Deleted), 0, 0), Some(('█', "class:git-deleted")));
}

#[test]
fn the_minimap_rows_of_a_document_that_fits() {
    use crate::git::Mark::{Added, Deleted};
    use minimap::active_rows;
    let marks = [(0, Added), (3, Deleted), (9, Added)];
    // 10 lines in a 10-row window: row i for line i.
    assert_eq!(
        active_rows(&marks, 10, 10),
        [
            true, false, false, true, false, false, false, false, false, true
        ]
    );
    // A shorter document in a taller window: the same rows; the rest stays dark.
    assert_eq!(
        active_rows(&[(1, Added)], 3, 6),
        [false, true, false, false, false, false]
    );
    // A mark below the window (a stale one) is ignored.
    assert_eq!(active_rows(&[(8, Added)], 6, 6), [false; 6]);
    assert_eq!(active_rows(&[], 3, 0), Vec::<bool>::new());
}

#[test]
fn the_minimap_rows_of_a_document_that_does_not_fit() {
    use crate::git::Mark::Added;
    use minimap::active_rows;
    let rows = |marks: &[usize], lines, height| {
        let marks: Vec<_> = marks.iter().map(|&l| (l, Added)).collect();
        active_rows(&marks, lines, height)
            .iter()
            .enumerate()
            .filter_map(|(i, &lit)| lit.then_some(i))
            .collect::<Vec<_>>()
    };
    // int(i / 200 * 40): lines 0..=4 -> row 0, 5 -> 1, 100 -> 20, 199 -> 39.
    assert_eq!(rows(&[0, 4, 5, 100, 199], 200, 40), [0, 1, 20, 39]);
    // A line at or past the end of the document falls out of the window.
    assert_eq!(rows(&[200, 250], 200, 40), Vec::<usize>::new());
    // Python's float arithmetic: int(7 / 22 * 21) is 6 (6.68).
    assert_eq!(rows(&[7], 22, 21), [6]);
    // The boundary between "fits" and "does not": equal heights fit (row = line).
    assert_eq!(rows(&[9], 10, 10), [9]);
    assert_eq!(rows(&[9], 11, 10), [8]);
}
