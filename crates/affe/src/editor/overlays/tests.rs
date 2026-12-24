//! Per-line tests of the overlay processors (pure functions, no widget), plus properties of the
//! whole pipeline against the soft-wrap layout.

// Ranges of chars are what the overlays find; a single one is a fine expectation.
#![allow(clippy::single_range_in_vec_init)]

use igel::text::{grapheme_width, graphemes};
use igel::{Color, Style};
use proptest::prelude::*;

use super::*;
use crate::editor::view::{LineLayout, index_at};
use crate::highlight::spans::Span;
use crate::theme::affe_stylesheet;

fn input<'a>(text: &'a str, spans: &'a [Span]) -> LineInput<'a> {
    LineInput {
        text,
        spans,
        selection: None,
        word: "",
        find: None,
        brackets: &[],
    }
}

fn run(text: &str) -> OverlayLine {
    compute(&input(text, &[]))
}

/// The indices of the cells that have `class`.
fn with_class(line: &OverlayLine, class: Classes) -> Vec<usize> {
    line.cells
        .iter()
        .enumerate()
        .filter(|(_, c)| c.classes.contains(class))
        .map(|(i, _)| i)
        .collect()
}

fn look() -> OverlayLook {
    OverlayLook::new(&affe_stylesheet(), '·')
}

/// What is drawn for `text` at `width`, one string per row, from the layout, the overlay and the
/// look: the glyphs the editor view puts in the cells.
fn drawn(text: &str, width: usize, line: &OverlayLine) -> Vec<String> {
    let layout = LineLayout::new(text.to_owned(), width);
    let look = look();
    let mut rows: Vec<String> = (0..layout.height())
        .map(|r| {
            layout
                .row(r)
                .iter()
                .map(|p| {
                    let cell = line.cell_at(p.char_start).unwrap();
                    match look.glyph(cell, p.tab_end) {
                        Some(g) => g.to_string(),
                        None => layout.piece_text(p).to_owned(),
                    }
                })
                .collect()
        })
        .collect();
    // The `↲` cell is not a piece of the layout: the view draws it after the last row's text.
    if let Some(cell) = line.selected_newline() {
        rows.last_mut().unwrap().extend(look.glyph(cell, false));
    }
    rows
}

fn drawn1(text: &str) -> String {
    drawn(text, 80, &run(text)).remove(0)
}

fn comment_span(start: u16, end: u16) -> Span {
    Span {
        start,
        end,
        style: 0,
        is_comment: true,
    }
}

fn code_span(start: u16, end: u16) -> Span {
    Span {
        is_comment: false,
        ..comment_span(start, end)
    }
}

// ---- whitespace -------------------------------------------------------------------------------

#[test]
fn leading_trailing_and_multiple_spaces_become_dots() {
    let line = run("  a  b  ");
    assert_eq!(drawn1("  a  b  "), "··a··b··");
    assert_eq!(with_class(&line, Classes::LEADING), [0, 1]);
    assert_eq!(with_class(&line, Classes::MULTIPLE), [3, 4]);
    assert_eq!(with_class(&line, Classes::TRAILING), [6, 7]);
}

#[test]
fn single_interior_spaces_stay_spaces() {
    assert_eq!(drawn1("a b c"), "a b c");
    assert!(run("a b c").cells.iter().all(|c| c.classes.is_empty()));
}

#[test]
fn one_leading_or_trailing_space_is_shown() {
    assert_eq!(drawn1(" a"), "·a");
    assert_eq!(drawn1("a "), "a·");
}

#[test]
fn a_line_of_only_spaces_is_all_leading_whitespace() {
    let line = run("   ");
    assert_eq!(drawn1("   "), "···");
    assert_eq!(with_class(&line, Classes::LEADING), [0, 1, 2]);
    assert!(with_class(&line, Classes::TRAILING).is_empty());
    assert!(with_class(&line, Classes::MULTIPLE).is_empty());
}

#[test]
fn an_empty_line_has_no_cells() {
    assert!(run("").cells.is_empty());
}

#[test]
fn runs_of_three_or_more_interior_spaces_are_all_multiple() {
    let line = run("a    b");
    assert_eq!(with_class(&line, Classes::MULTIPLE), [1, 2, 3, 4]);
    assert_eq!(drawn1("a    b"), "a····b");
}

#[test]
fn only_plain_spaces_count() {
    // Tab, no-break space and ideographic space are not U+0020.
    assert_eq!(
        drawn1("\u{a0}\u{a0}a\u{3000}\u{3000}"),
        "\u{a0}\u{a0}a\u{3000}\u{3000}"
    );
    // Spaces after a tab are not leading: the line does not start with a space.
    let line = run("\t  x");
    assert!(with_class(&line, Classes::LEADING).is_empty());
    assert_eq!(with_class(&line, Classes::MULTIPLE), [1, 2]);
    // A space with a combining mark is one grapheme that is not a plain space.
    assert_eq!(drawn1(" \u{301}a"), " \u{301}a");
}

#[test]
fn wide_characters_next_to_whitespace() {
    let line = run("世  界");
    assert_eq!(with_class(&line, Classes::MULTIPLE), [1, 2]);
    assert_eq!(drawn1("世  界"), "世··界");
    assert_eq!(drawn1(" 世 "), "·世·");
}

#[test]
fn spaces_at_a_wrap_point_are_dots_in_both_rows() {
    let text = "abc  def";
    assert_eq!(drawn(text, 4, &run(text)), ["abc·", "·def"]);
    // A wide character that does not fit leaves a blank cell, which is not a space.
    let text = "世  世";
    assert_eq!(drawn(text, 5, &run(text)), ["世··", "世"]);
}

#[test]
fn a_selected_line_break_hides_the_trailing_spaces_from_the_trailing_processor() {
    // Python appends the `↲` before the whitespace processors run: the last fragment is not a
    // space, so a trailing run is only "multiple" and a single trailing space stays a space.
    let sel = |text: &str| {
        compute(&LineInput {
            selection: Some(LineSelection {
                cols: 0..0,
                newline: true,
            }),
            ..input(text, &[])
        })
    };
    let line = sel("a  ");
    assert!(with_class(&line, Classes::TRAILING).is_empty());
    assert_eq!(with_class(&line, Classes::MULTIPLE), [1, 2]);
    assert_eq!(drawn("a  ", 80, &line), ["a··↲"]);
    assert_eq!(drawn("a ", 80, &sel("a ")), ["a ↲"]);
    // Leading whitespace is unaffected.
    assert_eq!(with_class(&sel("  a"), Classes::LEADING), [0, 1]);
}

// ---- tabs -------------------------------------------------------------------------------------

#[test]
fn tabs_are_dash_runs_ending_in_an_arrow_up_to_the_tab_stop() {
    assert_eq!(drawn1("\tx"), "───►x");
    assert_eq!(drawn1("a\tb"), "a──►b");
    assert_eq!(drawn1("ab\tc"), "ab─►c");
    assert_eq!(drawn1("abc\td"), "abc►d");
    assert_eq!(drawn1("abcd\te"), "abcd───►e");
    assert_eq!(drawn1("\t\t"), "───►───►");
    let line = run("a\tb");
    assert_eq!(with_class(&line, Classes::TAB), [1]);
}

#[test]
fn a_tab_that_wraps_continues_its_glyph_in_the_next_row() {
    let text = "ab\tcd";
    assert_eq!(drawn(text, 3, &run(text)), ["ab─", "►cd"]);
}

#[test]
fn tab_stops_count_display_cells_after_wide_characters() {
    // 世 is 2 cells: the tab goes to column 4 with 2 cells (Python, counting chars, would give 3).
    assert_eq!(drawn1("世\tx"), "世─►x");
}

#[test]
fn a_tab_after_leading_dots_keeps_its_own_style() {
    let line = run("  \tx");
    assert_eq!(with_class(&line, Classes::LEADING), [0, 1]);
    assert_eq!(with_class(&line, Classes::TAB), [2]);
    assert_eq!(drawn1("  \tx"), "··─►x");
}

// ---- brackets ---------------------------------------------------------------------------------

fn bracket(text: &str, cursor: usize) -> Option<(usize, usize)> {
    let chars: Vec<char> = text.chars().collect();
    brackets::find(|i| chars.get(i).copied(), cursor).map(|m| (m.near, m.other))
}

#[test]
fn the_bracket_under_the_cursor_finds_its_partner() {
    assert_eq!(bracket("(a)", 0), Some((0, 2)));
    assert_eq!(bracket("(a)", 2), Some((2, 0)));
    assert_eq!(bracket("[a]", 0), Some((0, 2)));
    assert_eq!(bracket("{a}", 2), Some((2, 0)));
    assert_eq!(bracket("<a>", 0), Some((0, 2)));
}

#[test]
fn without_a_bracket_under_the_cursor_the_one_before_it_counts() {
    // After the closing bracket (end of the text) and between the brackets.
    assert_eq!(bracket("(a)", 3), Some((2, 0)));
    assert_eq!(bracket("(a)", 1), Some((0, 2)));
    assert_eq!(bracket("(a) x", 3), Some((2, 0)));
    assert_eq!(bracket("a", 1), None);
    assert_eq!(bracket("", 0), None);
}

#[test]
fn a_bracket_under_the_cursor_without_partner_does_not_fall_back_to_the_one_before() {
    // `(` under the cursor has no partner; the `)` before it would, but Python's `elif` stops.
    assert_eq!(bracket("(a)(", 3), None);
}

#[test]
fn nested_brackets_are_matched_by_depth() {
    assert_eq!(bracket("((a))", 0), Some((0, 4)));
    assert_eq!(bracket("((a))", 1), Some((1, 3)));
    assert_eq!(bracket("((a))", 3), Some((3, 1)));
    assert_eq!(bracket("(()", 0), None);
    assert_eq!(bracket("())", 0), Some((0, 1)));
    // Only brackets of the same kind count towards the depth.
    assert_eq!(bracket("([)]", 0), Some((0, 2)));
    assert_eq!(bracket("([)]", 1), Some((1, 3)));
}

#[test]
fn mismatched_and_unclosed_brackets_have_no_partner() {
    assert_eq!(bracket("(]", 0), None);
    assert_eq!(bracket("(a", 0), None);
    assert_eq!(bracket("a)", 1), None);
    assert_eq!(bracket("a)", 2), None);
}

#[test]
fn the_search_window_is_5000_chars_and_asymmetric_like_python() {
    let inner = |n: usize| "x".repeat(n);
    // Forwards: the closing bracket may be at distance 4999 (`range(pos + 1, pos + 5000)`).
    let near = format!("({})", inner(4998));
    assert_eq!(bracket(&near, 0), Some((0, 4999)));
    let far = format!("({})", inner(4999));
    assert_eq!(bracket(&far, 0), None);
    // Backwards: down to distance 5000 inclusive.
    let text = format!("({})", inner(4999));
    assert_eq!(bracket(&text, 5000), Some((5000, 0)));
    let text = format!("({})", inner(5000));
    assert_eq!(bracket(&text, 5001), None);
}

#[test]
fn bracket_positions_on_a_line_are_columns_with_the_near_one_marked() {
    let m = BracketMatch { near: 12, other: 3 };
    assert_eq!(m.on_line(10, 20), [(2, Classes::BRACKET_CURSOR)]);
    assert_eq!(m.on_line(0, 5), [(3, Classes::BRACKET_OTHER)]);
    assert!(m.on_line(30, 40).is_empty());
    // The end of the line (the line break) is not on the line.
    assert!(m.on_line(0, 3).is_empty());
}

#[test]
fn brackets_are_marked_on_their_cells() {
    let line = compute(&LineInput {
        brackets: &[(0, Classes::BRACKET_CURSOR), (2, Classes::BRACKET_OTHER)],
        ..input("(a)", &[])
    });
    assert_eq!(with_class(&line, Classes::BRACKET_CURSOR), [0]);
    assert_eq!(with_class(&line, Classes::BRACKET_OTHER), [2]);
}

// ---- TODO -------------------------------------------------------------------------------------

fn todos(text: &str, spans: &[Span]) -> Vec<std::ops::Range<usize>> {
    todo::find(text, spans)
}

#[test]
fn todo_in_a_comment_is_found_in_any_case() {
    let text = "# TODO x todo ToDo tOdO";
    let spans = [comment_span(0, 23)];
    assert_eq!(todos(text, &spans), [2..6, 9..13, 14..18, 19..23]);
}

#[test]
fn todo_outside_comments_is_ignored() {
    // Code, a string, or no spans at all.
    assert!(todos("todo = 1", &[code_span(0, 8)]).is_empty());
    assert!(todos("s = \"TODO\"", &[code_span(0, 10)]).is_empty());
    assert!(todos("# TODO", &[]).is_empty());
}

#[test]
fn all_four_chars_must_be_in_comment_spans() {
    // The comment starts inside the word: `to` is code, `do` is comment.
    let spans = [code_span(0, 2), comment_span(2, 4)];
    assert!(todos("todo", &spans).is_empty());
    // Two adjacent comment spans (comment marker + body) still count as one comment.
    let spans = [comment_span(0, 3), comment_span(3, 8)];
    assert_eq!(todos("# a todo", &spans), [4..8]);
}

#[test]
fn todo_is_found_inside_words_and_adjacent_matches_do_not_overlap() {
    let spans = [comment_span(0, 12)];
    assert_eq!(todos("# mastodon", &spans), [5..9]);
    assert_eq!(todos("# todotodo", &spans), [2..6, 6..10]);
}

#[test]
fn todo_columns_count_chars_not_cells() {
    // 世 is one char, two cells.
    let line = compute(&input("世 # todo", &[comment_span(2, 8)]));
    assert_eq!(with_class(&line, Classes::TODO), [4, 5, 6, 7]);
}

// ---- word under the cursor --------------------------------------------------------------------

#[test]
fn the_word_under_the_cursor_is_the_word_chars_around_it() {
    assert_eq!(word::under_cursor("fo", "o bar", false), "foo");
    assert_eq!(word::under_cursor("", "foo", false), "foo");
    assert_eq!(word::under_cursor("a_1 hé", "llo x", false), "héllo");
    assert_eq!(word::under_cursor("世", "界 x", false), "世界");
}

#[test]
fn without_a_selection_the_cursor_must_be_on_a_word_char() {
    // At the end of a word, or between a word and a space: nothing.
    assert_eq!(word::under_cursor("foo", "", false), "");
    assert_eq!(word::under_cursor("foo", " bar", false), "");
    assert_eq!(word::under_cursor("foo ", " bar", false), "");
    assert_eq!(word::under_cursor("", "", false), "");
}

#[test]
fn with_a_selection_the_word_touching_the_cursor_from_the_left_counts() {
    assert_eq!(word::under_cursor("foo", "", true), "foo");
    assert_eq!(word::under_cursor("foo", " bar", true), "foo");
    assert_eq!(word::under_cursor("foo ", " bar", true), "");
    assert_eq!(word::under_cursor("fo", "o", true), "foo");
}

fn word_cells(text: &str, word: &str) -> Vec<usize> {
    with_class(
        &compute(&LineInput {
            word,
            ..input(text, &[])
        }),
        Classes::WORD,
    )
}

#[test]
fn every_occurrence_of_the_word_is_marked_but_not_longer_words() {
    assert_eq!(
        word_cells("foo foobar foo_x (foo)", "foo"),
        [0, 1, 2, 18, 19, 20]
    );
    assert_eq!(word_cells("foo", "foo"), [0, 1, 2]);
    assert_eq!(word_cells("a foo", "foo"), [2, 3, 4]);
    assert_eq!(word_cells("foo foo", "foo"), [0, 1, 2, 4, 5, 6]);
}

#[test]
fn an_empty_word_marks_nothing_and_matching_is_case_sensitive() {
    assert!(word_cells("foo", "").is_empty());
    assert!(word_cells("Foo foo", "FOO").is_empty());
    assert_eq!(word_cells("Foo foo", "foo"), [4, 5, 6]);
}

#[test]
fn wide_words_are_marked_by_chars() {
    assert_eq!(word_cells("世界 世界x 世界", "世界"), [0, 1, 7, 8]);
}

// ---- selection --------------------------------------------------------------------------------

/// "first\n\nthird line\nfourth": line starts and ends.
const LINES: [(usize, usize); 4] = [(0, 5), (6, 6), (7, 17), (18, 24)];

fn selection_at(sel: std::ops::Range<usize>) -> Vec<Option<(std::ops::Range<usize>, bool)>> {
    LINES
        .iter()
        .map(|&(s, e)| selection::at_line(&sel, s, e).map(|l| (l.cols, l.newline)))
        .collect()
}

#[test]
fn a_selection_covers_the_touched_lines_and_marks_the_breaks_between_them() {
    assert_eq!(
        selection_at(3..9),
        [
            Some((3..5, true)),
            Some((0..0, true)),
            Some((0..2, false)),
            None
        ]
    );
}

#[test]
fn a_selection_that_only_touches_a_line_edge_touches_the_line() {
    // Ends at the start of line 1: line 1 is touched (no chars), line 0's break is selected.
    assert_eq!(
        selection_at(0..6),
        [Some((0..5, true)), Some((0..0, false)), None, None]
    );
    // Starts at the end of line 0: only its break is selected.
    assert_eq!(selection_at(5..8)[0], Some((5..5, true)));
    // Ends at the end of a line: its break is not selected.
    assert_eq!(selection_at(0..5), [Some((0..5, false)), None, None, None]);
}

#[test]
fn the_newline_cell_follows_the_text_and_an_empty_line_shows_only_it() {
    let sel = |cols, newline| {
        compute(&LineInput {
            selection: Some(LineSelection { cols, newline }),
            ..input("ab", &[])
        })
    };
    let line = sel(0..2, true);
    assert_eq!(drawn("ab", 80, &line), ["ab↲"]);
    assert_eq!(with_class(&line, Classes::SELECTED), [0, 1, 2]);
    assert_eq!(with_class(&line, Classes::SELECTED_NEWLINE), [2]);
    assert_eq!(line.selected_newline().unwrap().char_start, 2);
    // Nothing selected in the line: just the newline cell.
    let line = sel(2..2, true);
    assert_eq!(with_class(&line, Classes::SELECTED), [2]);
    // An empty line.
    let empty = compute(&LineInput {
        selection: Some(LineSelection {
            cols: 0..0,
            newline: true,
        }),
        ..input("", &[])
    });
    assert_eq!(empty.cells.len(), 1);
    assert_eq!(empty.cells[0].kind, CellKind::SelectedNewline);
    // The last selected line has no newline cell.
    assert!(sel(0..1, false).selected_newline().is_none());
}

// ---- the pipeline and its seam ----------------------------------------------------------------

/// A find processor stand-in: marks cell 0 and records what the cells were when it ran.
struct Probe(std::cell::RefCell<Vec<(CellKind, Classes)>>);

impl LineProcessor for Probe {
    fn apply(&self, line: &mut LineCells<'_>) {
        *self.0.borrow_mut() = line.cells.iter().map(|c| (c.kind, c.classes)).collect();
        for cell in line.cells_in(0..1) {
            cell.classes.insert(Classes::FIND);
        }
    }
}

#[test]
fn the_find_processor_runs_after_the_word_and_before_the_whitespace_overlays() {
    let probe = Probe(std::cell::RefCell::new(Vec::new()));
    let line = compute(&LineInput {
        word: "a",
        selection: Some(LineSelection {
            cols: 0..2,
            newline: false,
        }),
        find: Some(&probe),
        ..input(" a", &[])
    });
    let seen = probe.0.borrow();
    // The space was still a space, and had the selection class; the word was marked already.
    assert_eq!(seen[0], (CellKind::Space, Classes::SELECTED));
    assert_eq!(
        seen[1],
        (CellKind::Text, Classes::SELECTED.with(Classes::WORD))
    );
    // Afterwards the leading whitespace processor replaced the space and the probe's class stayed.
    assert_eq!(line.cells[0].kind, CellKind::Dot);
    assert!(line.cells[0].classes.contains(Classes::FIND));
    assert!(line.cells[0].classes.contains(Classes::LEADING));
}

#[test]
fn processors_layer_on_one_cell() {
    // A selected todo in a comment under a bracket-less cursor: class union.
    let line = compute(&LineInput {
        word: "todo",
        selection: Some(LineSelection {
            cols: 0..4,
            newline: false,
        }),
        ..input("todo", &[comment_span(0, 4)])
    });
    let want = Classes::SELECTED.with(Classes::WORD).with(Classes::TODO);
    assert!(line.cells.iter().all(|c| c.classes == want));
}

// ---- styles -----------------------------------------------------------------------------------

fn rgb(r: u8, g: u8, b: u8) -> Option<Color> {
    Some(Color::Rgb(r, g, b))
}

#[test]
fn overlay_styles_are_the_python_theme_values_without_the_base() {
    let look = look();
    let word = look.style(Classes::WORD);
    assert_eq!(word, Style::new().with_fg(Color::Rgb(0x66, 0xff, 0x66)));
    for class in [
        Classes::LEADING,
        Classes::TRAILING,
        Classes::MULTIPLE,
        Classes::TAB,
    ] {
        assert_eq!(
            look.style(class),
            Style::new().with_fg(Color::Rgb(0x77, 0x77, 0x77))
        );
    }
    let bracket = Style::new()
        .with_fg(Color::Rgb(0xff, 0xdd, 0x00))
        .with_bg(Color::Rgb(0x33, 0x33, 0x33))
        .with_bold(true);
    assert_eq!(look.style(Classes::BRACKET_CURSOR), bracket);
    assert_eq!(look.style(Classes::BRACKET_OTHER), bracket);
    let todo = look.style(Classes::TODO);
    assert_eq!(
        (todo.fg, todo.bg),
        (rgb(0x44, 0x44, 0x44), rgb(0xee, 0xee, 0x00))
    );
    // The selection only reverses; the newline cell is bold on top of it.
    assert_eq!(
        look.style(Classes::SELECTED),
        Style::new().with_reverse(true)
    );
    let newline = look.style(Classes::SELECTED.with(Classes::SELECTED_NEWLINE));
    assert_eq!(
        (newline.reverse, newline.bold, newline.fg),
        (Some(true), Some(true), None)
    );
    assert_eq!(look.style(Classes::NONE), Style::new());
}

#[test]
fn later_processors_win_when_styles_merge() {
    let look = look();
    // Word (#6f6) then todo (#444 on #EE0): the todo's colours win, nothing of the word is left.
    let both = look.style(Classes::WORD.with(Classes::TODO));
    assert_eq!(both, look.style(Classes::TODO));
    // Whitespace (#777) over the word colour.
    let dot = look.style(Classes::WORD.with(Classes::LEADING));
    assert_eq!(dot.fg, rgb(0x77, 0x77, 0x77));
    // A bracket's bg:#333 overrides the find match's background, and todo's overrides the bracket's.
    let find = look.style(Classes::FIND);
    assert_eq!(find.bg, rgb(0xff, 0xff, 0x22));
    assert_eq!(
        look.style(Classes::FIND.with(Classes::BRACKET_CURSOR)).bg,
        rgb(0x33, 0x33, 0x33)
    );
    let all = look.style(
        Classes::FIND
            .with(Classes::BRACKET_CURSOR)
            .with(Classes::TODO),
    );
    assert_eq!((all.bg, all.bold), (rgb(0xee, 0xee, 0x00), Some(true)));
}

#[test]
fn the_classes_debug_output_lists_names() {
    assert_eq!(
        format!("{:?}", Classes::WORD.with(Classes::TAB)),
        "[word-under-cursor tab]"
    );
}

// ---- the glyph of a space ---------------------------------------------------------------------

fn env<'a>(vars: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
    move |name| {
        vars.iter()
            .find(|(k, _)| *k == name)
            .map(|(_, v)| (*v).to_owned())
    }
}

#[test]
fn the_middle_dot_needs_a_utf8_locale() {
    assert!(locale_is_utf8(env(&[("LANG", "en_US.UTF-8")])));
    assert!(locale_is_utf8(env(&[("LC_ALL", "C.utf8")])));
    assert!(locale_is_utf8(env(&[("LC_CTYPE", "de_DE.UTF-8")])));
    assert!(!locale_is_utf8(env(&[])));
    assert!(!locale_is_utf8(env(&[("LANG", "C")])));
    assert!(!locale_is_utf8(env(&[("LANG", "en_US.ISO-8859-1")])));
    // The first non-empty of LC_ALL, LC_CTYPE, LANG decides, like the C library.
    assert!(!locale_is_utf8(env(&[
        ("LC_ALL", "C"),
        ("LANG", "en_US.UTF-8")
    ])));
    assert!(locale_is_utf8(env(&[
        ("LC_ALL", ""),
        ("LANG", "en_US.UTF-8")
    ])));
    assert!(!locale_is_utf8(env(&[
        ("LC_CTYPE", "POSIX"),
        ("LANG", "en_US.UTF-8")
    ])));
    assert_eq!(space_glyph(true), '\u{b7}');
    assert_eq!(space_glyph(false), '.');
}

#[test]
fn the_period_fallback_replaces_the_dots() {
    let line = run(" a  b ");
    let layout = LineLayout::new(" a  b ".to_owned(), 80);
    let look = OverlayLook::new(&affe_stylesheet(), space_glyph(false));
    let text: String = layout
        .row(0)
        .iter()
        .map(|p| {
            look.glyph(line.cell_at(p.char_start).unwrap(), p.tab_end)
                .map_or_else(|| layout.piece_text(p).to_owned(), |g| g.to_string())
        })
        .collect();
    assert_eq!(text, ".a..b.");
}

// ---- the cache --------------------------------------------------------------------------------

#[test]
fn the_word_and_the_bracket_are_computed_once_per_state() {
    let mut buf = igel::TextBuffer::new("foo (bar) foo");
    let mut cache = OverlayCache::default();
    buf.set_cursor(1);
    assert_eq!(cache.word(&buf), "foo");
    assert_eq!(cache.word(&buf), "foo");
    assert_eq!(cache.stats.word_computations, 1);
    buf.set_cursor(5);
    assert_eq!(cache.word(&buf), "bar");
    assert_eq!(cache.stats.word_computations, 2);
    // A selection changes the key even at the same cursor.
    buf.select(4, 5);
    cache.word(&buf);
    assert_eq!(cache.stats.word_computations, 3);

    buf.clear_selection();
    buf.set_cursor(4);
    let m = cache.brackets(&buf);
    assert_eq!(m, Some(BracketMatch { near: 4, other: 8 }));
    cache.brackets(&buf);
    assert_eq!(cache.stats.bracket_computations, 1);
    // A text change at the same cursor recomputes.
    buf.insert("x");
    cache.brackets(&buf);
    assert_eq!(cache.stats.bracket_computations, 2);
}

#[test]
fn the_bracket_search_reads_a_bounded_window() {
    let text = format!("(a{})", "x".repeat(200_000));
    let mut buf = igel::TextBuffer::new(&text);
    let mut cache = OverlayCache::default();
    buf.set_cursor(100_000);
    assert_eq!(cache.brackets(&buf), None);
    assert!(cache.stats.bracket_chars_read <= 2 * brackets::MAX_DISTANCE as u64 + 1);
    buf.set_cursor(0);
    assert_eq!(cache.brackets(&buf), None);
    assert!(cache.stats.bracket_chars_read <= 4 * brackets::MAX_DISTANCE as u64 + 2);
}

// ---- properties -------------------------------------------------------------------------------

/// Texts made of the characters the overlays treat specially, and a few that make layouts
/// interesting (wide characters, combining marks).
fn line_text() -> impl Strategy<Value = String> {
    proptest::collection::vec(
        prop::sample::select(vec![
            " ", " ", " ", "\t", "a", "b", "_", "(", ")", "[", "]", "世", "e\u{301}", "#", "todo",
            "TODO",
        ]),
        0..24,
    )
    .prop_map(|parts| parts.concat())
}

proptest! {
    /// Overlays only restyle and replace single-cell glyphs: every piece of the plain layout has
    /// a cell, and what is drawn in its place is as wide as the piece, so wrapping, the cursor
    /// column and the mouse mapping of the layout stay valid.
    #[test]
    fn overlays_never_change_the_width_of_a_cell(
        text in line_text(),
        width in 1usize..12,
        newline in any::<bool>(),
        word in prop::sample::select(vec!["", "a", "b", "todo"]),
    ) {
        let chars = text.chars().count();
        let line = compute(&LineInput {
            selection: newline.then_some(LineSelection { cols: 0..chars / 2, newline: true }),
            word,
            brackets: &[(0, Classes::BRACKET_CURSOR)],
            ..input(&text, &[comment_span(0, chars as u16)])
        });
        let layout = LineLayout::new(text.clone(), width);
        let look = look();
        for r in 0..layout.height() {
            for piece in layout.row(r) {
                let cell = line.cell_at(piece.char_start);
                prop_assert!(cell.is_some(), "no cell for piece at char {}", piece.char_start);
                if let Some(g) = cell.and_then(|c| look.glyph(c, piece.tab_end)) {
                    prop_assert_eq!(grapheme_width(&g.to_string()), piece.width);
                }
            }
        }
        // One cell per grapheme, in order, plus the newline cell.
        let n = graphemes(&text).count() + usize::from(newline);
        prop_assert_eq!(line.cells.len(), n);
        prop_assert!(line.cells.windows(2).all(|w| w[0].char_start < w[1].char_start));
    }

    /// The whitespace classes sit exactly on the cells that were turned into dots, never
    /// together; only tab cells have the tab class.
    #[test]
    fn whitespace_classes_match_the_replaced_cells(text in line_text(), newline in any::<bool>()) {
        let line = compute(&LineInput {
            selection: newline.then_some(LineSelection { cols: 0..0, newline: true }),
            ..input(&text, &[])
        });
        for cell in &line.cells {
            let kinds = [Classes::LEADING, Classes::TRAILING, Classes::MULTIPLE]
                .iter()
                .filter(|c| cell.classes.contains(**c))
                .count();
            prop_assert!(kinds <= 1);
            prop_assert_eq!(cell.kind == CellKind::Dot, kinds == 1);
            prop_assert_eq!(cell.kind == CellKind::Tab, cell.classes.contains(Classes::TAB));
        }
        // A remaining plain space is a single interior one: both neighbours are not spaces.
        for (i, cell) in line.cells.iter().enumerate() {
            if cell.kind == CellKind::Space {
                prop_assert!(i > 0 && i + 1 < line.cells.len());
                prop_assert!(line.cells[i - 1].kind != CellKind::Space);
                prop_assert!(line.cells[i + 1].kind != CellKind::Space);
            }
        }
    }

    /// Mapping a cell of the drawn row back to a char gives the char of the cell drawn there
    /// (the hit test of the mouse works on the same layout the overlays are drawn on).
    #[test]
    fn drawn_cells_map_back_to_their_chars(text in line_text(), width in 1usize..12) {
        let layout = LineLayout::new(text.clone(), width);
        for r in 0..layout.height() {
            let mut x = 0;
            for piece in layout.row(r) {
                for dx in 0..piece.width {
                    prop_assert_eq!(index_at(&layout, r, x + dx), piece.char_start);
                }
                x += piece.width;
            }
        }
    }

    /// A bracket match is symmetric: the partner of the partner is the bracket.
    #[test]
    fn bracket_matching_is_symmetric(text in line_text(), cursor in 0usize..30) {
        let chars: Vec<char> = text.chars().collect();
        let cursor = cursor.min(chars.len());
        if let Some(m) = brackets::find(|i| chars.get(i).copied(), cursor) {
            let back = brackets::find(|i| chars.get(i).copied(), m.other);
            prop_assert_eq!(back.map(|b| (b.near, b.other)), Some((m.other, m.near)));
        }
    }

    /// With the whole line in a comment, the TODOs are the case-insensitive occurrences, left to
    /// right without overlap.
    #[test]
    fn todo_finds_every_occurrence_in_a_comment(text in line_text()) {
        let chars = text.chars().count();
        let found = todo::find(&text, &[comment_span(0, chars as u16)]);
        let lower: Vec<char> = text.to_ascii_lowercase().chars().collect();
        let mut want = Vec::new();
        let mut i = 0;
        while i + 4 <= lower.len() {
            if lower[i..i + 4] == ['t', 'o', 'd', 'o'] {
                want.push(i..i + 4);
                i += 4;
            } else {
                i += 1;
            }
        }
        prop_assert_eq!(found, want);
    }
}
