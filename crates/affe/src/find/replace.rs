//! Replace and Replace All (`replace_match` of `149165e:src/util/text_helper.py`).
//!
//! # Replace (F4, Enter in the replace field)
//!
//! 1. The easter egg: if the find text equals the replace text, matches exist and *Match Case* is
//!    on, nothing is replaced and [`ReplaceOutcome::MindBlown`] tells the application to show
//!    the "Mind = Blown" animation (Task 23).
//! 2. A read-only buffer is never edited ([`ReplaceOutcome::ReadOnly`]; the cursor does not move).
//! 3. The cursor moves to the next match *including* the current position, wrapping around; if
//!    there is none ([`ReplaceOutcome::NoMatch`]) that is all.
//! 4. The match is replaced and the cursor moves to the next match, again including its own
//!    position, which is now the end of the replacement (so a replacement that contains the query
//!    is not replaced again). The selection is cleared.
//!
//! The replacement is **one undo step** (Python cut and inserted in two, which took two Ctrl+Z).
//!
//! # Replace All (F5)
//!
//! Steps 1 to 3 are the same, then **every** non-overlapping match in the whole document is
//! replaced: one edit that covers the text from the first match to the end of the last one, so
//! one undo step and a single change for the highlighter. The replacement is inserted
//! **literally**: Python passed it to `re.sub`, which interpreted `\1`, `\n`, `\\` and fails on
//! a lone `\` followed by a letter (Requirement 10.4).
//!
//! The cursor keeps its *numeric* position (that of the match it was moved to in step 3), clamped
//! to the new length: Python assigned the whole `buffer.text`, which does exactly that. Undo
//! restores the cursor of step 3 with no selection.

use igel::TextBuffer;

use super::{FindIndex, FindQuery, move_to_match};

/// What [`replace_match`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplaceOutcome {
    /// The find text equals the replace text, matches exist and *Match Case* is on: show the
    /// "Mind = Blown" animation; nothing was changed or moved.
    MindBlown,
    /// The buffer is read-only: nothing was changed or moved.
    ReadOnly,
    /// The query occurs nowhere (or is empty); the cursor did not move.
    NoMatch,
    /// This many matches were replaced (1 unless Replace All).
    Replaced(usize),
}

/// `replace_match(replace_all)`: see the module docs.
pub fn replace_match(
    index: &mut FindIndex,
    buf: &mut TextBuffer,
    query: &FindQuery,
    replace_text: &str,
    replace_all: bool,
) -> ReplaceOutcome {
    if query.text == replace_text && query.match_case && index.count(buf, query) > 0 {
        return ReplaceOutcome::MindBlown;
    }
    if buf.is_read_only() {
        return ReplaceOutcome::ReadOnly;
    }
    let Some(start) = move_to_match(index, buf, query, true, false) else {
        return ReplaceOutcome::NoMatch;
    };
    if replace_all {
        ReplaceOutcome::Replaced(replace_all_matches(index, buf, query, replace_text))
    } else {
        replace_current(index, buf, query, replace_text, start);
        ReplaceOutcome::Replaced(1)
    }
}

fn replace_current(
    index: &mut FindIndex,
    buf: &mut TextBuffer,
    query: &FindQuery,
    replace_text: &str,
    start: usize,
) {
    let end = start + query.char_len();
    buf.transaction(|b| {
        b.replace_range(start..end, replace_text);
        b.set_cursor(start + replace_text.chars().count());
    });
    move_to_match(index, buf, query, true, false);
}

/// Replaces every match of `query` with `replace_text`; returns how many there were.
fn replace_all_matches(
    index: &mut FindIndex,
    buf: &mut TextBuffer,
    query: &FindQuery,
    replace_text: &str,
) -> usize {
    let matches = index.matches(buf, query);
    let (Some(&first), Some(&last)) = (matches.starts().first(), matches.starts().last()) else {
        return 0;
    };
    let len = matches.match_len();
    let text = index.original(buf);

    // The new text of `first..last + len`: the original between the matches, the replacement in
    // place of each match. Char and byte positions advance together so that a non-ASCII text is
    // walked once.
    let mut out = String::with_capacity(text.s.len() / 2 + matches.count() * replace_text.len());
    let mut chars = first;
    let mut bytes = text.byte_of(first);
    for &start in matches.starts() {
        let match_start = advance(&text.s, bytes, start - chars, text.ascii);
        out.push_str(&text.s[bytes..match_start]);
        out.push_str(replace_text);
        bytes = advance(&text.s, match_start, len, text.ascii);
        chars = start + len;
    }

    let cursor = buf.cursor();
    buf.transaction(|b| {
        b.replace_range(first..last + len, &out);
        b.set_cursor(cursor.min(b.len_chars()));
    });
    matches.count()
}

/// The byte offset `chars` chars after byte offset `from` of `s`.
fn advance(s: &str, from: usize, chars: usize, ascii: bool) -> usize {
    if ascii {
        return from + chars;
    }
    s[from..]
        .char_indices()
        .nth(chars)
        .map_or(s.len(), |(i, _)| from + i)
}
