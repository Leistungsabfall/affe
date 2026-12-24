//! Compact storage of highlighted lines: spans with interned styles, and the adjustment of the
//! spans of a line to an edit (used by the UI to keep showing the previous colours while the
//! worker computes the new ones).
//!
//! A [`Span`] covers a run of *chars* (not bytes) of one line, counted from the start of the line
//! without its terminator, so the editor can look a span up by the char index of the grapheme it
//! draws. Lines longer than [`MAX_LINE_BYTES`](super::engine::MAX_LINE_BYTES) are never
//! highlighted, so offsets are below 16 384 and fit in a `u16`: a span takes 8 bytes. The style of
//! a span is an index into a [`StyleTable`] (`u16`), shared between the worker and the UI as an
//! `Arc<[Style]>` that only ever grows.
//!
//! Spans of a line are sorted, do not overlap, and never include the `\n`. Text that no span
//! covers (a line too long to be highlighted, text the parser produced no piece for) is drawn
//! with the editor's default style.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use igel::Style;

/// One run of chars of a line with one style.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    /// Char offset of the first char of the run.
    pub start: u16,
    /// Char offset one past the last char of the run.
    pub end: u16,
    /// Index into the [`StyleTable`].
    pub style: u16,
    /// Whether the scope stack of the run contains a `comment` scope (for the TODO overlay).
    pub is_comment: bool,
}

impl Span {
    /// The chars covered, as a range.
    pub fn range(&self) -> Range<usize> {
        usize::from(self.start)..usize::from(self.end)
    }
}

/// The spans of one line. Cloning is a reference count increment.
pub type LineSpans = Arc<[Span]>;

/// The span covering char `col`, if any (binary search).
pub fn span_at(spans: &[Span], col: usize) -> Option<&Span> {
    let i = spans.partition_point(|s| usize::from(s.end) <= col);
    spans.get(i).filter(|s| usize::from(s.start) <= col)
}

/// Interns igel styles as `u16` ids.
///
/// More than `u16::MAX` distinct styles cannot happen with a theme (a theme has a few dozen
/// colours); should it ever, the overflow maps to id 0 rather than failing.
#[derive(Debug, Default)]
pub struct StyleTable {
    ids: HashMap<Style, u16>,
    styles: Vec<Style>,
    /// A copy of `styles` for sharing, rebuilt on demand when `styles` grew.
    shared: Option<Arc<[Style]>>,
}

impl StyleTable {
    /// The id of `style`, adding it to the table if new.
    pub fn intern(&mut self, style: Style) -> u16 {
        if let Some(&id) = self.ids.get(&style) {
            return id;
        }
        let Ok(id) = u16::try_from(self.styles.len()) else {
            return 0;
        };
        self.ids.insert(style, id);
        self.styles.push(style);
        self.shared = None;
        id
    }

    /// The styles by id, as a shareable snapshot (cheap when nothing was added since the last
    /// call).
    pub fn shared(&mut self) -> Arc<[Style]> {
        Arc::clone(
            self.shared
                .get_or_insert_with(|| Arc::from(self.styles.as_slice())),
        )
    }

    /// The number of styles.
    #[cfg(test)]
    fn len(&self) -> usize {
        self.styles.len()
    }
}

/// Removes the chars `col..col + count` from the spans of a line.
fn delete_chars(spans: &mut Vec<Span>, col: usize, count: usize) {
    let map = |p: u16| -> u16 {
        let p = usize::from(p);
        let new = if p <= col {
            p
        } else if p >= col + count {
            p - count
        } else {
            col
        };
        new as u16
    };
    for span in spans.iter_mut() {
        span.start = map(span.start);
        span.end = map(span.end);
    }
    spans.retain(|s| s.start < s.end);
}

/// Makes room for `count` new chars at `col`. The new chars take the style of the char before
/// them (of the char after, at the start of the line).
fn insert_chars(spans: &mut [Span], col: usize, count: usize) {
    let count = count.min(usize::from(u16::MAX));
    let shift = |p: u16| p.saturating_add(count as u16);
    // The span that covers the char before `col` (or the first char, at col 0) grows.
    let grow = spans.iter().position(|s| {
        let (start, end) = (usize::from(s.start), usize::from(s.end));
        if col == 0 {
            start == 0 && end > 0
        } else {
            start < col && col <= end
        }
    });
    for (i, span) in spans.iter_mut().enumerate() {
        if Some(i) == grow {
            span.end = shift(span.end);
        } else if usize::from(span.start) >= col {
            span.start = shift(span.start);
            span.end = shift(span.end);
        } else if usize::from(span.end) > col {
            // Straddles the insertion point without being the grown span: cannot happen for
            // sorted, non-overlapping spans, but stay well-formed.
            span.end = shift(span.end);
        }
    }
}

/// Keeps the part of the spans before char `col`.
fn clip(spans: &mut Vec<Span>, col: usize) {
    for span in spans.iter_mut() {
        if usize::from(span.end) > col {
            span.end = col as u16;
        }
    }
    spans.retain(|s| s.start < s.end);
}

/// The spans of line `start_line` after an edit that replaced `removed_chars` chars at char
/// column `col` by `inserted_chars` chars, none of them a line break (the edit stays within the
/// line): the colours of the old text stay where they were, the new chars take the colour of
/// their left neighbour. This is a guess that is right most of the time (typing inside or at the
/// end of a word); the worker's result replaces it a few milliseconds later.
pub fn adjust_for_edit(
    spans: &[Span],
    col: usize,
    removed_chars: usize,
    inserted_chars: usize,
) -> Vec<Span> {
    let mut out = spans.to_vec();
    if removed_chars > 0 {
        delete_chars(&mut out, col, removed_chars);
    }
    if inserted_chars > 0 {
        insert_chars(&mut out, col, inserted_chars);
    }
    out
}

/// The spans left in a line that is cut at char `col` (the part before it).
pub fn prefix(spans: &[Span], col: usize) -> Vec<Span> {
    let mut out = spans.to_vec();
    clip(&mut out, col);
    out
}

/// The spans of the part of a line from char `col` on, moved so that it starts at char `indent`
/// (the new line made by pressing Enter at `col`, with `indent` chars of indentation inserted
/// before the old tail).
pub fn tail(spans: &[Span], col: usize, indent: usize) -> Vec<Span> {
    let mut out = Vec::new();
    for span in spans {
        let (start, end) = (usize::from(span.start), usize::from(span.end));
        if end <= col {
            continue;
        }
        let start = start.max(col) - col + indent;
        let end = end - col + indent;
        if end > usize::from(u16::MAX) {
            break;
        }
        out.push(Span {
            start: start as u16,
            end: end as u16,
            ..*span
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use igel::Color;

    fn span(start: u16, end: u16, style: u16) -> Span {
        Span {
            start,
            end,
            style,
            is_comment: false,
        }
    }

    fn ranges(spans: &[Span]) -> Vec<(u16, u16, u16)> {
        spans.iter().map(|s| (s.start, s.end, s.style)).collect()
    }

    #[test]
    fn style_table_interns_and_shares() {
        let mut table = StyleTable::default();
        let red = Style::new().with_fg(Color::Rgb(255, 0, 0));
        let bold_red = red.with_bold(true);
        assert_eq!(table.intern(red), 0);
        assert_eq!(table.intern(bold_red), 1);
        assert_eq!(table.intern(red), 0);
        assert_eq!(table.len(), 2);
        let first = table.shared();
        assert_eq!(&*first, &[red, bold_red]);
        assert!(
            Arc::ptr_eq(&first, &table.shared()),
            "no copy when unchanged"
        );
        table.intern(Style::new());
        assert_eq!(table.shared().len(), 3);
    }

    #[test]
    fn span_lookup_by_char() {
        let spans = [span(0, 3, 0), span(4, 6, 1)];
        assert_eq!(span_at(&spans, 0).map(|s| s.style), Some(0));
        assert_eq!(span_at(&spans, 2).map(|s| s.style), Some(0));
        assert_eq!(span_at(&spans, 3), None, "gap");
        assert_eq!(span_at(&spans, 5).map(|s| s.style), Some(1));
        assert_eq!(span_at(&spans, 6), None);
        assert_eq!(span_at(&[], 0), None);
    }

    #[test]
    fn typing_inside_a_word_stretches_its_span() {
        let spans = [span(0, 3, 0), span(3, 4, 1), span(4, 8, 2)];
        // Insert 1 char at col 1 (inside the first span).
        assert_eq!(
            ranges(&adjust_for_edit(&spans, 1, 0, 1)),
            [(0, 4, 0), (4, 5, 1), (5, 9, 2)]
        );
    }

    #[test]
    fn typing_at_the_end_of_a_span_extends_the_left_one() {
        let spans = [span(0, 3, 0), span(3, 4, 1)];
        assert_eq!(
            ranges(&adjust_for_edit(&spans, 3, 0, 2)),
            [(0, 5, 0), (5, 6, 1)]
        );
        // At the end of the line.
        assert_eq!(
            ranges(&adjust_for_edit(&spans, 4, 0, 1)),
            [(0, 3, 0), (3, 5, 1)]
        );
    }

    #[test]
    fn typing_at_the_start_of_the_line_extends_the_first_span() {
        let spans = [span(0, 3, 0), span(3, 4, 1)];
        assert_eq!(
            ranges(&adjust_for_edit(&spans, 0, 0, 1)),
            [(0, 4, 0), (4, 5, 1)]
        );
        // An empty line has nothing to extend.
        assert!(adjust_for_edit(&[], 0, 0, 1).is_empty());
    }

    #[test]
    fn deleting_chars_shrinks_and_drops_spans() {
        let spans = [span(0, 3, 0), span(3, 4, 1), span(4, 8, 2)];
        assert_eq!(
            ranges(&adjust_for_edit(&spans, 2, 2, 0)),
            [(0, 2, 0), (2, 6, 2)]
        );
        assert_eq!(ranges(&adjust_for_edit(&spans, 0, 8, 0)), []);
    }

    #[test]
    fn replacing_chars_is_delete_then_insert() {
        let spans = [span(0, 3, 0), span(3, 4, 1), span(4, 8, 2)];
        // Replace the 1-char middle span by 2 chars: the new chars join the left neighbour.
        assert_eq!(
            ranges(&adjust_for_edit(&spans, 3, 1, 2)),
            [(0, 5, 0), (5, 9, 2)]
        );
    }

    #[test]
    fn prefix_and_tail_split_a_line() {
        let spans = [span(0, 3, 0), span(3, 5, 1), span(6, 8, 2)];
        assert_eq!(ranges(&prefix(&spans, 4)), [(0, 3, 0), (3, 4, 1)]);
        assert_eq!(ranges(&prefix(&spans, 0)), []);
        // Enter at col 4 with 2 chars of indentation.
        assert_eq!(ranges(&tail(&spans, 4, 2)), [(2, 3, 1), (4, 6, 2)]);
        assert_eq!(ranges(&tail(&spans, 8, 0)), []);
    }
}
