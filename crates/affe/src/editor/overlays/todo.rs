//! TODO highlighting: `HighlightTodoCommentsProcessor`.
//!
//! Every case-insensitive `todo` whose four chars are all inside comment spans (the `is_comment`
//! flag of the highlight cache, i.e. the scope stack has a `comment` scope) is highlighted, wherever
//! it is in the word: `mastodon` in a comment qualifies, `todo` in a string or in code does not.
//! A line without highlight spans has no comments, so nothing is highlighted.

use super::{Classes, LineCells};
use crate::highlight::spans::{Span, span_at};

const TOKEN: [char; 4] = ['t', 'o', 'd', 'o'];

fn in_comment(spans: &[Span], col: usize) -> bool {
    span_at(spans, col).is_some_and(|s| s.is_comment)
}

/// The char ranges of the TODOs of a line (non-overlapping, like `re.finditer`).
pub fn find(text: &str, spans: &[Span]) -> Vec<std::ops::Range<usize>> {
    if !spans.iter().any(|s| s.is_comment) {
        return Vec::new();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut found = Vec::new();
    let mut i = 0;
    while i + TOKEN.len() <= chars.len() {
        let is_token = chars[i..i + TOKEN.len()]
            .iter()
            .zip(TOKEN)
            .all(|(c, t)| c.to_ascii_lowercase() == t);
        if is_token {
            if (i..i + TOKEN.len()).all(|col| in_comment(spans, col)) {
                found.push(i..i + TOKEN.len());
            }
            // `re.finditer` continues after the match, whether or not the comment test passed
            // (the Python loop tests each match once).
            i += TOKEN.len();
        } else {
            i += 1;
        }
    }
    found
}

/// Marks the TODOs of the line.
pub fn apply(line: &mut LineCells<'_>) {
    for range in find(line.text, line.spans) {
        for cell in line.cells_in(range) {
            cell.classes.insert(Classes::TODO);
        }
    }
}
