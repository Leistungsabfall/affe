//! The find highlight of the overlay pipeline (`149165e:src/processors/highlight_find_processor.py`).
//!
//! The Python processor re-runs `re.finditer` over the text of every visible line. Here the
//! matches of the whole document are cached per revision (see [`super::FindIndex`]) and a line
//! only needs the slice of them that starts inside it, found by binary search; so the cost of a
//! frame is proportional to the visible lines and their matches. Matches never span lines (the
//! query is one line), and the non-overlapping scan of a document equals the per-line scans, so
//! the two give the same matches.
//!
//! Cells are graphemes: a cell is marked when any char of it is in the match. Every cell of a
//! match gets [`Classes::FIND`]; the cells of the match that contains the cursor
//! (`match.start <= cursor column < match.end`, on the cursor's line) get
//! [`Classes::FIND_CURRENT`] instead.

use super::Matches;
use crate::editor::overlays::{Classes, LineCells, LineProcessor};

/// The find processor for one line.
pub struct FindLine<'a> {
    /// The starts of the matches in this line, as char indices of the *document*.
    pub starts: &'a [usize],
    /// The length of a match in chars.
    pub len: usize,
    /// The char index of the first char of the line in the document.
    pub line_start: usize,
    /// The cursor column (in chars) if the cursor is on this line.
    pub cursor_col: Option<usize>,
}

impl<'a> FindLine<'a> {
    /// The processor for the line that spans the document chars `line_start..line_end`.
    pub fn new(
        matches: &'a Matches,
        line_start: usize,
        line_end: usize,
        cursor: usize,
    ) -> FindLine<'a> {
        FindLine {
            starts: matches.starting_in(line_start..line_end),
            len: matches.match_len(),
            line_start,
            cursor_col: (line_start..=line_end)
                .contains(&cursor)
                .then(|| cursor - line_start),
        }
    }
}

impl LineProcessor for FindLine<'_> {
    fn apply(&self, line: &mut LineCells<'_>) {
        for &start in self.starts {
            let start = start - self.line_start;
            let range = start..start + self.len;
            let class = if self.cursor_col.is_some_and(|c| range.contains(&c)) {
                Classes::FIND_CURRENT
            } else {
                Classes::FIND
            };
            // A cell is a grapheme: a match that starts inside a cluster marks the whole cluster.
            let first = line
                .cells
                .partition_point(|c| c.char_start <= range.start)
                .saturating_sub(1);
            let last = line.cells.partition_point(|c| c.char_start < range.end);
            for cell in line
                .cells
                .get_mut(first..last.max(first))
                .unwrap_or_default()
            {
                cell.classes.insert(class);
            }
        }
    }
}
