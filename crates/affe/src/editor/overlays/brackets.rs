//! Matching brackets: `HighlightMatchingSpecialCharProcessor` and
//! `Document.find_matching_bracket_position`.
//!
//! The bracket under the cursor is looked at first; only if the char there is *not* a bracket
//! (`[](){}<>`) the char before the cursor is (the Python editor's fix of the upstream
//! behaviour). A bracket that is found but has no counterpart within [`MAX_DISTANCE`] chars is
//! not highlighted, and neither is the one before the cursor then. The search is plain nesting
//! depth counting of the one kind of bracket, ignoring strings and comments, like Python.
//!
//! Python gives the class `cursor` to every highlighted cell whose *column* equals the cursor
//! column, a bug that makes the near bracket `other` when it is the one before the cursor; both
//! classes have the same style, so here the near bracket is always `cursor`.

use super::{Classes, LineCells};

/// The bracket characters.
pub const BRACKETS: &str = "[](){}<>";
/// How far from the cursor a counterpart is searched (`max_cursor_distance`).
pub const MAX_DISTANCE: usize = 5000;

const PAIRS: [(char, char); 4] = [('(', ')'), ('[', ']'), ('{', '}'), ('<', '>')];

/// A bracket and its counterpart, as char indices in the document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BracketMatch {
    /// The bracket under or before the cursor.
    pub near: usize,
    /// Its counterpart.
    pub other: usize,
}

/// The counterpart of the bracket `ch` at `pos`: forwards (exclusive end `pos + MAX_DISTANCE`)
/// for an opening bracket, backwards (down to `pos - MAX_DISTANCE`) for a closing one.
fn counterpart(at: &impl Fn(usize) -> Option<char>, pos: usize, ch: char) -> Option<usize> {
    for (open, close) in PAIRS {
        if ch == open {
            let mut depth = 1;
            for i in pos + 1..pos + MAX_DISTANCE {
                let c = at(i)?;
                if c == open {
                    depth += 1;
                } else if c == close {
                    depth -= 1;
                }
                if depth == 0 {
                    return Some(i);
                }
            }
            return None;
        } else if ch == close {
            let mut depth = 1;
            for i in (pos.saturating_sub(MAX_DISTANCE)..pos).rev() {
                let c = at(i)?;
                if c == close {
                    depth += 1;
                } else if c == open {
                    depth -= 1;
                }
                if depth == 0 {
                    return Some(i);
                }
            }
            return None;
        }
    }
    None
}

/// Finds the matching pair for a cursor at char `cursor`; `at(i)` gives the char at index `i`
/// (`None` past the end of the document).
pub fn find(at: impl Fn(usize) -> Option<char>, cursor: usize) -> Option<BracketMatch> {
    let under = at(cursor).filter(|c| BRACKETS.contains(*c));
    let (near, ch) = match under {
        Some(c) => (cursor, c),
        None => {
            let before = cursor.checked_sub(1)?;
            (before, at(before).filter(|c| BRACKETS.contains(*c))?)
        }
    };
    counterpart(&at, near, ch).map(|other| BracketMatch { near, other })
}

/// Marks the brackets given as `(col, class)`.
pub fn apply(line: &mut LineCells<'_>, brackets: &[(usize, Classes)]) {
    for &(col, class) in brackets {
        for cell in line.cells_in(col..col + 1) {
            cell.classes.insert(class);
        }
    }
}

impl BracketMatch {
    /// The `(col, class)` entries of the brackets on the line `line_start..line_end`, for
    /// [`LineInput::brackets`](super::LineInput::brackets).
    pub fn on_line(&self, line_start: usize, line_end: usize) -> Vec<(usize, Classes)> {
        [
            (self.near, Classes::BRACKET_CURSOR),
            (self.other, Classes::BRACKET_OTHER),
        ]
        .into_iter()
        .filter(|(pos, _)| (line_start..line_end).contains(pos))
        .map(|(pos, class)| (pos - line_start, class))
        .collect()
    }
}
