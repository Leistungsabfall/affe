//! Display overlays: the port of the Python editor's input processors (`149165e:src/processors/*.py`,
//! prompt_toolkit's `TabsProcessor` and the patched `HighlightSelectionProcessor`).
//!
//! # The pipeline
//!
//! Overlays are computed **per visible logical line** by the pure function [`compute`]: its input
//! ([`LineInput`]) is the line's text, its highlight spans, the selection on that line, the word
//! under the cursor and the bracket positions on the line; its output ([`OverlayLine`]) is one
//! [`Cell`] per grapheme saying how to draw it: which glyph replaces it (a middle dot for a space,
//! the tab glyph, the `↲` of a selected line break) and which style [`Classes`] apply. The
//! editor view ([`super::EditorView`]) joins that with the soft-wrap layout and draws.
//!
//! The processors run in the order of `TextArea(input_processors=…)` in `149165e:src/main.py`, after
//! prompt_toolkit's default processors (of which only the selection matters here):
//!
//! 1. `selection`: `HighlightSelectionProcessor` (a *default* processor of `BufferControl`, so
//!    it runs first, not last): selected cells, and the extra `↲` cell of a selected line break;
//! 2. `word`: `HighlightWordUnderCursorProcessor`;
//! 3. `HighlightFindProcessor` (`crate::find::highlight::FindLine`, passed in as
//!    [`LineInput::find`]): the find matches layer under the whitespace glyphs and over the word
//!    highlight;
//! 4. `whitespace`: leading, trailing and multiple-interior spaces (`ShowLeading…`,
//!    `ShowTrailing…`, `ShowMultipleWhiteSpaceProcessor`), in that order;
//! 5. `tabs`: `TabsProcessor(char1='─', char2='►')`;
//! 6. `brackets`: `HighlightMatchingSpecialCharProcessor`;
//! 7. `todo`: `HighlightTodoCommentsProcessor`.
//!
//! Each processor sees the cells as the previous ones left them, exactly like the fragment lists
//! of prompt_toolkit: a space that became a middle dot is no longer a space for the processors
//! after it (so a line of only spaces is all *leading* whitespace, and the leading dots of
//! `"  a  b"` are not "multiple" ones), and a line with a selected line break ends with the `↲`
//! cell, so its trailing spaces are not trailing (the trailing-whitespace processor looks at the
//! last cell) — a quirk of the Python order that is reproduced.
//!
//! # Styles
//!
//! A cell does not carry a style but [`Classes`], a set of style classes. [`OverlayLook`]
//! resolves them against the stylesheet *without the base style* (so a class that sets no
//! background leaves the one below it alone, like prompt_toolkit's concatenated style strings)
//! and merges them in the fixed order of the processors, later over earlier. The cell style is
//! then `base ⊕ syntax colour ⊕ overlay classes`: the syntax foreground is overridden by whatever
//! the overlays set (`#777` for the dots, `#6f6` for the word, `#fd0 bg:#333 bold` for a bracket,
//! `#444 bg:#EE0` for a TODO), the selection only adds `reverse` (and bold for the `↲`), which
//! swaps the final colours.
//!
//! # Cost
//!
//! Only visible lines are processed. The word under the cursor and the bracket match are found
//! once per `(revision, cursor, selection anchor)` and cached ([`OverlayCache`]); the bracket
//! search reads at most ±5000 chars around the cursor. [`Stats`] counts the work for the tests.

pub mod brackets;
pub mod selection;
pub mod tabs;
pub mod todo;
pub mod whitespace;
pub mod word;

use std::ops::Range;

use igel::text::graphemes;
use igel::{Style, Stylesheet, TextBuffer};

use crate::highlight::spans::Span;
pub use brackets::BracketMatch;
pub use selection::LineSelection;

/// A set of style classes of a cell. The bits are in the order the processors run, which is the
/// order the styles are merged in (later wins).
#[derive(Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct Classes(u16);

impl Classes {
    /// No class.
    pub const NONE: Classes = Classes(0);
    /// `class:selected` (reverse video).
    pub const SELECTED: Classes = Classes(1 << 0);
    /// The extra bold of a selected line break cell (`selected_fragment + ' bold '`).
    pub const SELECTED_NEWLINE: Classes = Classes(1 << 1);
    /// `class:word-under-cursor`.
    pub const WORD: Classes = Classes(1 << 2);
    /// `class:search`: a find match (set by the [`LineInput::find`] processor).
    pub const FIND: Classes = Classes(1 << 3);
    /// `class:search.current`: the current find match.
    pub const FIND_CURRENT: Classes = Classes(1 << 4);
    /// `class:leading-whitespace`.
    pub const LEADING: Classes = Classes(1 << 5);
    /// `class:trailing-whitespace`.
    pub const TRAILING: Classes = Classes(1 << 6);
    /// `class:multiple-whitespace`.
    pub const MULTIPLE: Classes = Classes(1 << 7);
    /// `class:tab`.
    pub const TAB: Classes = Classes(1 << 8);
    /// `class:matching-bracket.cursor`: the bracket at or next to the cursor.
    pub const BRACKET_CURSOR: Classes = Classes(1 << 9);
    /// `class:matching-bracket.other`: its counterpart.
    pub const BRACKET_OTHER: Classes = Classes(1 << 10);
    /// `class:todo-comment`.
    pub const TODO: Classes = Classes(1 << 11);

    /// Every class with the style string it resolves from, in merge order.
    const STYLES: [(Classes, &'static str, &'static str); 12] = [
        (Classes::SELECTED, "selected", "class:selected"),
        (Classes::SELECTED_NEWLINE, "selected-newline", "bold"),
        (
            Classes::WORD,
            "word-under-cursor",
            "class:word-under-cursor",
        ),
        (Classes::FIND, "search", "class:search"),
        (
            Classes::FIND_CURRENT,
            "search.current",
            "class:search.current",
        ),
        (
            Classes::LEADING,
            "leading-whitespace",
            "class:leading-whitespace",
        ),
        (
            Classes::TRAILING,
            "trailing-whitespace",
            "class:trailing-whitespace",
        ),
        (
            Classes::MULTIPLE,
            "multiple-whitespace",
            "class:multiple-whitespace",
        ),
        (Classes::TAB, "tab", "class:tab"),
        (
            Classes::BRACKET_CURSOR,
            "matching-bracket.cursor",
            "class:matching-bracket.cursor",
        ),
        (
            Classes::BRACKET_OTHER,
            "matching-bracket.other",
            "class:matching-bracket.other",
        ),
        (Classes::TODO, "todo-comment", "class:todo-comment"),
    ];

    /// Whether every class of `other` is in the set.
    pub fn contains(self, other: Classes) -> bool {
        self.0 & other.0 == other.0
    }

    /// Whether no class is set.
    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Adds the classes of `other`.
    pub fn insert(&mut self, other: Classes) {
        self.0 |= other.0;
    }

    /// The set with the classes of both.
    #[must_use]
    pub const fn with(self, other: Classes) -> Classes {
        Classes(self.0 | other.0)
    }
}

impl std::fmt::Debug for Classes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let names: Vec<&str> = Self::STYLES
            .iter()
            .filter(|(class, ..)| self.contains(*class))
            .map(|(_, name, _)| *name)
            .collect();
        write!(f, "[{}]", names.join(" "))
    }
}

/// What a cell shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CellKind {
    /// The grapheme itself.
    Text,
    /// A plain space (U+0020) that no processor has replaced yet.
    Space,
    /// A space replaced by the whitespace glyph (a middle dot, or a period).
    Dot,
    /// A tab: its cells show `─` and the last one `►`.
    Tab,
    /// The `↲` cell after the text of a selected line break.
    SelectedNewline,
}

/// One grapheme of the line as the overlays see it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    /// Index (in chars, from the start of the line) of the grapheme's first char.
    pub char_start: usize,
    /// What it shows.
    pub kind: CellKind,
    /// Its style classes.
    pub classes: Classes,
}

/// A processor of the pipeline that is not part of this module: the find highlight
/// ([`crate::find::highlight::FindLine`]). It is run between the word and whitespace processors, and may add
/// [`Classes::FIND`] / [`Classes::FIND_CURRENT`] to the cells of the matches (use
/// [`LineCells::cells_in`] to get the cells of a char range).
pub trait LineProcessor {
    /// Transforms the cells of one line.
    fn apply(&self, line: &mut LineCells<'_>);
}

/// The line while the processors work on it.
pub struct LineCells<'a> {
    /// The text of the line.
    pub text: &'a str,
    /// The highlight spans of the line (empty when the line is not highlighted).
    pub spans: &'a [Span],
    /// The cells, in order; `char_start` increases.
    pub cells: Vec<Cell>,
    /// The number of chars of the text.
    pub char_len: usize,
}

impl<'a> LineCells<'a> {
    /// The cells of the graphemes of `text`.
    pub fn new(text: &'a str, spans: &'a [Span]) -> LineCells<'a> {
        let mut cells = Vec::new();
        let mut char_start = 0;
        for g in graphemes(text) {
            let kind = match g {
                " " => CellKind::Space,
                "\t" => CellKind::Tab,
                _ => CellKind::Text,
            };
            cells.push(Cell {
                char_start,
                kind,
                classes: Classes::NONE,
            });
            char_start += g.chars().count();
        }
        LineCells {
            text,
            spans,
            cells,
            char_len: char_start,
        }
    }

    /// The cells whose first char is in `chars` (a char range of the line).
    pub fn cells_in(&mut self, chars: Range<usize>) -> &mut [Cell] {
        let start = self.cells.partition_point(|c| c.char_start < chars.start);
        let end = self.cells.partition_point(|c| c.char_start < chars.end);
        &mut self.cells[start..end.max(start)]
    }
}

/// Everything [`compute`] needs to know about one line.
pub struct LineInput<'a> {
    /// The text of the line without its terminator.
    pub text: &'a str,
    /// The highlight spans of the line (empty if unknown).
    pub spans: &'a [Span],
    /// The selection on this line, if the selection touches it (see [`selection::at_line`]).
    pub selection: Option<LineSelection>,
    /// The word under the cursor (empty for none), see [`word::under_cursor`].
    pub word: &'a str,
    /// The find processor (`crate::find::highlight::FindLine`), `None` while the find toolbar is
    /// hidden.
    pub find: Option<&'a dyn LineProcessor>,
    /// The brackets to highlight on this line: `(col in chars, class)`.
    pub brackets: &'a [(usize, Classes)],
}

/// The cells of one line after all overlays.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverlayLine {
    /// One cell per grapheme, plus the `↲` cell when the line break is selected.
    pub cells: Vec<Cell>,
}

impl OverlayLine {
    /// The cell of the grapheme that starts at char `char_start` of the line.
    pub fn cell_at(&self, char_start: usize) -> Option<&Cell> {
        let i = self.cells.partition_point(|c| c.char_start < char_start);
        self.cells.get(i).filter(|c| c.char_start == char_start)
    }

    /// The `↲` cell, if the line has one.
    pub fn selected_newline(&self) -> Option<&Cell> {
        self.cells
            .last()
            .filter(|c| c.kind == CellKind::SelectedNewline)
    }
}

/// Runs the processors over one line (see the module docs for the order).
pub fn compute(input: &LineInput<'_>) -> OverlayLine {
    let mut line = LineCells::new(input.text, input.spans);
    if let Some(selection) = &input.selection {
        selection::apply(&mut line, selection);
    }
    word::apply(&mut line, input.word);
    if let Some(find) = input.find {
        find.apply(&mut line);
    }
    whitespace::apply_leading(&mut line);
    whitespace::apply_trailing(&mut line);
    whitespace::apply_multiple(&mut line);
    tabs::apply(&mut line);
    brackets::apply(&mut line, input.brackets);
    todo::apply(&mut line);
    OverlayLine { cells: line.cells }
}

/// The glyph a space is drawn with: a middle dot, or a period for terminals that cannot show it.
pub fn space_glyph(utf8: bool) -> char {
    if utf8 { '\u{b7}' } else { '.' }
}

/// Whether the terminal can show the middle dot, from the environment variables (the locale
/// decides the encoding Python's output uses): the first non-empty of `LC_ALL`, `LC_CTYPE` and
/// `LANG` must name UTF-8 (`en_US.UTF-8`, `C.utf8`, …).
pub fn locale_is_utf8(var: impl Fn(&str) -> Option<String>) -> bool {
    ["LC_ALL", "LC_CTYPE", "LANG"]
        .iter()
        .find_map(|name| var(name).filter(|v| !v.is_empty()))
        .is_some_and(|v| {
            let v = v.to_ascii_lowercase();
            v.contains("utf-8") || v.contains("utf8")
        })
}

/// The drawing parameters of the overlays: the resolved styles and the glyph of a space.
#[derive(Debug, Clone)]
pub struct OverlayLook {
    styles: [Style; 12],
    /// The glyph shown for [`CellKind::Dot`].
    pub space_glyph: char,
}

impl OverlayLook {
    /// Resolves the overlay classes against `sheet`.
    pub fn new(sheet: &Stylesheet, space_glyph: char) -> OverlayLook {
        let mut styles = [Style::new(); 12];
        for (slot, (_, _, style)) in styles.iter_mut().zip(Classes::STYLES) {
            *slot = sheet.resolve_overlay(style);
        }
        OverlayLook {
            styles,
            space_glyph,
        }
    }

    /// The merged style of the classes (without the base and syntax styles below them).
    pub fn style(&self, classes: Classes) -> Style {
        let mut style = Style::new();
        for (resolved, (class, ..)) in self.styles.iter().zip(Classes::STYLES) {
            if classes.contains(class) {
                style = style.merge(*resolved);
            }
        }
        style
    }

    /// The text to draw for `cell`, or `None` to draw the grapheme itself. `tab_end` says whether
    /// the piece is the last cell of a tab (see [`super::view::Piece::tab_end`]).
    pub fn glyph(&self, cell: &Cell, tab_end: bool) -> Option<char> {
        match cell.kind {
            CellKind::Text | CellKind::Space => None,
            CellKind::Dot => Some(self.space_glyph),
            CellKind::Tab => Some(tabs::glyph(tab_end)),
            CellKind::SelectedNewline => Some(selection::NEWLINE_GLYPH),
        }
    }
}

/// Counters of the work done, to show in tests that it is bounded by the viewport.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Stats {
    /// How often the word under the cursor was computed.
    pub word_computations: u64,
    /// How often the bracket match was computed.
    pub bracket_computations: u64,
    /// Chars read from the buffer by bracket searches.
    pub bracket_chars_read: u64,
    /// Lines run through [`compute`] by the editor view.
    pub lines_computed: u64,
}

/// The document-wide overlay results that depend on `(revision, cursor, selection)` only, cached
/// so a frame does not recompute them for every line (or at all, if nothing changed).
#[derive(Debug, Default)]
pub struct OverlayCache {
    word: Option<(WordKey, String)>,
    brackets: Option<(BracketKey, Option<BracketMatch>)>,
    /// The work done so far.
    pub stats: Stats,
}

/// `(revision, cursor, selection anchor)`.
type WordKey = (u64, usize, Option<usize>);
/// `(revision, cursor)`.
type BracketKey = (u64, usize);

impl OverlayCache {
    /// The word under the cursor of `buf` (empty for none).
    pub fn word(&mut self, buf: &TextBuffer) -> &str {
        let key = (buf.revision(), buf.cursor(), buf.selection_anchor());
        if self.word.as_ref().is_none_or(|(k, _)| *k != key) {
            self.stats.word_computations += 1;
            let (line, _) = buf.cursor_line_col();
            let before = buf.slice(buf.line_start(line)..buf.cursor());
            let after = buf.slice(buf.cursor()..buf.line_end(line));
            let word = word::under_cursor(&before, &after, buf.selection_range().is_some());
            self.word = Some((key, word));
        }
        self.word.as_ref().map_or("", |(_, w)| w.as_str())
    }

    /// The matching brackets for the cursor of `buf`, if the cursor is on or after a bracket
    /// whose counterpart is within [`brackets::MAX_DISTANCE`] chars.
    pub fn brackets(&mut self, buf: &TextBuffer) -> Option<BracketMatch> {
        let key = (buf.revision(), buf.cursor());
        if self.brackets.as_ref().is_none_or(|(k, _)| *k != key) {
            self.stats.bracket_computations += 1;
            // The window the search may touch: one char before the cursor (the "before" case
            // searches from there) and up to MAX_DISTANCE after it.
            let cursor = buf.cursor();
            let lo = cursor.saturating_sub(brackets::MAX_DISTANCE + 1);
            let hi = buf.len_chars().min(cursor + brackets::MAX_DISTANCE);
            let window: Vec<char> = buf.slice(lo..hi).chars().collect();
            self.stats.bracket_chars_read += window.len() as u64;
            let found = brackets::find(|i| window.get(i.checked_sub(lo)?).copied(), cursor);
            self.brackets = Some((key, found));
        }
        self.brackets.as_ref().and_then(|(_, m)| *m)
    }
}

#[cfg(test)]
mod tests;
