//! Find and replace: the search engine and the commands behind the two toolbars
//! (`149165e:src/util/text_helper.py`: `move_cursor_to_next_match`, `replace_match`, `get_find_matches`;
//! `149165e:src/toolbars/bottom.py`: the search info of the bottom bar).
//!
//! - this module: the [`FindIndex`] (haystacks and match lists cached per buffer revision), the
//!   search commands ([`move_to_next_match`], [`select_match_at_cursor`]) and the status text
//!   ([`FindIndex::info`]);
//! - [`replace`]: Replace and Replace All;
//! - [`highlight`]: the per-line find processor of the overlay pipeline;
//! - [`toolbar`]: the Find and Replace toolbar widgets and their key handling.
//!
//! # What matches
//!
//! A query is a **literal** string (never a regex): [`FindQuery::text`] is a substring of the
//! document, found case-insensitively unless [`FindQuery::match_case`] is on. The query of the
//! toolbar is one line, so a match never spans a line break.
//!
//! *Case-insensitive* means "equal after [`fold_char`]", applied char by char. Python's
//! `re.IGNORECASE` compares characters by their Unicode *simple* case mappings (`ß` and `ẞ`, `σ`
//! and `ς`, `ſ` and `s`, `İ` and `i` match; `ß` and `SS` do not, no multi-char folding). The fold
//! here is lower(upper(lower(c))) restricted to single-char results, plus `İ` → `i`, which gives
//! the same classes for every case pair we compared against Python. Because every char folds to
//! exactly one char, **positions in the folded text are the char indices of the original text**.
//! Nothing panics on `ß`, `İ`, the Kelvin sign or other chars whose UTF-8 length changes when
//! folded: the folded copy is a different byte string, so it carries its own char/byte mapping.
//!
//! All positions in this module are char indices of the [`TextBuffer`]. Python counts graphemes
//! (its patched `Document`); the two agree except inside a multi-char cluster, where
//! [`TextBuffer::set_cursor`] snaps the cursor to the start of the cluster.
//!
//! # Cursor movement
//!
//! [`move_to_next_match`] is `move_cursor_to_next_match`: it clears the selection, then searches
//! from the cursor with a **fresh scan** (the leftmost occurrence at or after the cursor, or the
//! rightmost one that ends at or before it), like Python's `Document.find` and `find_backwards`,
//! wraps around once, and leaves the cursor untouched if the query occurs nowhere. An empty query
//! never matches (Python's patched `Document.find` returns `None` for it). Forward without
//! "include current" starts one grapheme after the cursor; backwards never includes the match that
//! starts at the cursor.
//!
//! # Counting and the cache
//!
//! The *number* of matches (status bar, no-match style, highlighting) is the length of a list of
//! match starts: the non-overlapping occurrences found left to right, as `re.finditer` does. It is
//! computed with `memchr::memmem` over a contiguous copy of the document and cached per
//! `(revision, query, match case)`; the copy itself (the original text for *Match Case*, the
//! folded text otherwise) is cached per revision, so typing in the query field scans but does not
//! copy. A frame therefore costs a cache lookup, a binary search per visible line and, for
//! `(match k of n)`, one binary search. [`Stats`] counts the builds and scans for the tests. The
//! cache keys on the buffer *revision*: whoever replaces the whole buffer by another one must call
//! [`FindIndex::invalidate`].

pub mod highlight;
pub mod replace;
pub mod toolbar;

#[cfg(test)]
mod tests;

use std::ops::Range;
use std::rc::Rc;

use igel::{Rope, TextBuffer};
use memchr::memmem;

/// What the user searches for: the text of the find field and the state of *Match Case*.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FindQuery {
    /// The literal text to find (empty means "nothing to find").
    pub text: String,
    /// Whether upper and lower case are different.
    pub match_case: bool,
}

impl FindQuery {
    /// A query for `text`.
    pub fn new(text: &str, match_case: bool) -> FindQuery {
        FindQuery {
            text: text.to_owned(),
            match_case,
        }
    }

    /// The number of chars of the text.
    pub fn char_len(&self) -> usize {
        self.text.chars().count()
    }

    /// The text as it is compared against the haystack (folded unless *Match Case* is on).
    fn needle(&self) -> String {
        if self.match_case {
            self.text.clone()
        } else {
            fold(&self.text)
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Case folding
// ---------------------------------------------------------------------------------------------

/// The single char `iter` yields, or `None` if it yields none or several.
fn single(mut iter: impl Iterator<Item = char>) -> Option<char> {
    let first = iter.next()?;
    iter.next().is_none().then_some(first)
}

/// The case-insensitive identity of `c`: chars that Python's `re.IGNORECASE` treats as equal fold
/// to the same char (see the module docs). ASCII takes a fast path.
pub fn fold_char(c: char) -> char {
    if c.is_ascii() {
        return c.to_ascii_lowercase();
    }
    // `İ` lowercases to two chars (`i` and a combining dot) but its simple lowercase is `i`.
    if c == '\u{130}' {
        return 'i';
    }
    let lower = single(c.to_lowercase()).unwrap_or(c);
    let upper = single(lower.to_uppercase()).unwrap_or(lower);
    single(upper.to_lowercase()).unwrap_or(upper)
}

/// [`fold_char`] applied to every char of `s`.
pub fn fold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    fold_into(&mut out, s);
    out
}

/// Appends the fold of `s` to `out`.
fn fold_into(out: &mut String, s: &str) {
    if s.is_ascii() {
        let at = out.len();
        out.push_str(s);
        out[at..].make_ascii_lowercase();
    } else {
        out.extend(s.chars().map(fold_char));
    }
}

fn fold_rope(rope: &Rope) -> String {
    let mut out = String::with_capacity(rope.len_bytes());
    for chunk in rope.chunks() {
        fold_into(&mut out, chunk);
    }
    out
}

fn rope_string(rope: &Rope) -> String {
    let mut out = String::with_capacity(rope.len_bytes());
    for chunk in rope.chunks() {
        out.push_str(chunk);
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Haystacks
// ---------------------------------------------------------------------------------------------

/// Chars between two entries of the char-to-byte table of a non-ASCII text.
const BLOCK: usize = 256;

/// A contiguous string with the char/byte mapping `memmem` needs. For ASCII text the two indices
/// are equal; otherwise a table holds the byte offset of every [`BLOCK`]th char.
struct Text {
    s: String,
    ascii: bool,
    marks: Vec<usize>,
    chars: usize,
}

impl Text {
    fn new(s: String) -> Text {
        let ascii = s.is_ascii();
        let mut marks = Vec::new();
        let chars = if ascii {
            s.len()
        } else {
            let mut n = 0;
            for (byte, _) in s.char_indices() {
                if n % BLOCK == 0 {
                    marks.push(byte);
                }
                n += 1;
            }
            n
        };
        Text {
            s,
            ascii,
            marks,
            chars,
        }
    }

    /// The byte offset of char `ch` (the end of the text if `ch` is past it).
    fn byte_of(&self, ch: usize) -> usize {
        if self.ascii {
            return ch.min(self.s.len());
        }
        if ch >= self.chars {
            return self.s.len();
        }
        let mark = self.marks[ch / BLOCK];
        self.s[mark..]
            .char_indices()
            .nth(ch % BLOCK)
            .map_or(self.s.len(), |(i, _)| mark + i)
    }

    /// The char index of the char that starts at byte `byte` (a char boundary).
    fn char_of(&self, byte: usize) -> usize {
        if self.ascii {
            return byte;
        }
        let block = self.marks.partition_point(|&m| m <= byte).saturating_sub(1);
        block * BLOCK + self.s[self.marks[block]..byte].chars().count()
    }

    /// Appends the starts (char indices) of the non-overlapping occurrences of `needle`, left to
    /// right, to `out`.
    fn scan_into(&self, needle: &str, out: &mut Vec<usize>) {
        let finder = memmem::Finder::new(needle.as_bytes());
        let bytes = self.s.as_bytes();
        if self.ascii {
            out.extend(finder.find_iter(bytes));
            return;
        }
        let (mut prev_byte, mut prev_char) = (0, 0);
        out.extend(finder.find_iter(bytes).map(|byte| {
            let skipped = bytes[prev_byte..byte]
                .iter()
                .filter(|&&b| b & 0xC0 != 0x80)
                .count();
            prev_char += skipped;
            prev_byte = byte;
            prev_char
        }));
    }
}

/// The document as strings, for one revision. Each is built the first time it is needed.
struct Haystack {
    revision: u64,
    exact: Option<Text>,
    folded: Option<Text>,
}

/// The occurrences of a query: the sorted starts of the non-overlapping matches (char indices)
/// and their common length in chars.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Matches {
    starts: Vec<usize>,
    len: usize,
}

impl Matches {
    /// The number of matches.
    pub fn count(&self) -> usize {
        self.starts.len()
    }

    /// Whether there is no match.
    pub fn is_empty(&self) -> bool {
        self.starts.is_empty()
    }

    /// The start of every match, ascending.
    pub fn starts(&self) -> &[usize] {
        &self.starts
    }

    /// The length of a match in chars.
    pub fn match_len(&self) -> usize {
        self.len
    }

    /// The starts of the matches that start inside `range` (binary search).
    pub fn starting_in(&self, range: Range<usize>) -> &[usize] {
        let lo = self.starts.partition_point(|&s| s < range.start);
        let hi = self.starts.partition_point(|&s| s < range.end);
        &self.starts[lo..hi.max(lo)]
    }

    /// How many matches end at or before `pos` (binary search): Python's
    /// `text[:pos].count(query)`.
    pub fn ending_by(&self, pos: usize) -> usize {
        self.starts.partition_point(|&s| s + self.len <= pos)
    }
}

/// What the cache of matches is keyed on.
#[derive(Debug, Clone, PartialEq, Eq)]
struct MatchKey {
    revision: u64,
    text: String,
    match_case: bool,
}

/// The work the index did, to show in tests that the cache works.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Stats {
    /// Contiguous copies of the document built.
    pub haystack_builds: u64,
    /// Full scans of a haystack for all matches.
    pub scans: u64,
}

/// The search state of one document: cached haystacks and match lists (see the module docs).
#[derive(Default)]
pub struct FindIndex {
    hay: Option<Haystack>,
    matches: Option<(MatchKey, Rc<Matches>)>,
    /// The work done so far.
    pub stats: Stats,
}

impl FindIndex {
    /// An empty index.
    pub fn new() -> FindIndex {
        FindIndex::default()
    }

    /// Forgets everything cached (call it when the buffer is replaced, and to free the copies of
    /// the document once nobody searches any more).
    pub fn invalidate(&mut self) {
        self.hay = None;
        self.matches = None;
    }

    /// The haystack for `match_case` at the buffer's revision.
    fn text(&mut self, buf: &TextBuffer, match_case: bool) -> &Text {
        let revision = buf.revision();
        if self.hay.as_ref().is_none_or(|h| h.revision != revision) {
            self.hay = Some(Haystack {
                revision,
                exact: None,
                folded: None,
            });
        }
        let hay = self.hay.as_mut().expect("set above");
        let slot = if match_case {
            &mut hay.exact
        } else {
            &mut hay.folded
        };
        slot.get_or_insert_with(|| {
            self.stats.haystack_builds += 1;
            let rope = buf.rope();
            Text::new(if match_case {
                rope_string(rope)
            } else {
                fold_rope(rope)
            })
        })
    }

    /// All matches of `query` (see the module docs), cached per `(revision, query, match case)`.
    /// Empty for an empty query.
    pub fn matches(&mut self, buf: &TextBuffer, query: &FindQuery) -> Rc<Matches> {
        if query.text.is_empty() {
            return Rc::new(Matches::default());
        }
        let key = MatchKey {
            revision: buf.revision(),
            text: query.text.clone(),
            match_case: query.match_case,
        };
        if let Some((cached, matches)) = &self.matches
            && *cached == key
        {
            return Rc::clone(matches);
        }
        let needle = query.needle();
        // Reuse the allocation of the previous list: a list of hundreds of thousands of matches
        // is megabytes, and fresh memory costs more (page faults) than the scan itself.
        let mut starts = match self.matches.take() {
            Some((_, old)) => Rc::try_unwrap(old).map(|m| m.starts).unwrap_or_default(),
            None => Vec::new(),
        };
        starts.clear();
        self.text(buf, query.match_case)
            .scan_into(&needle, &mut starts);
        self.stats.scans += 1;
        let matches = Rc::new(Matches {
            starts,
            len: query.char_len(),
        });
        self.matches = Some((key, Rc::clone(&matches)));
        matches
    }

    /// The number of matches of `query` (`get_find_matches`).
    pub fn count(&mut self, buf: &TextBuffer, query: &FindQuery) -> usize {
        self.matches(buf, query).count()
    }

    /// The start of the leftmost occurrence of `query` that starts at or after char `from`
    /// (a fresh scan, so it may overlap the match before it).
    pub fn find_from(&mut self, buf: &TextBuffer, query: &FindQuery, from: usize) -> Option<usize> {
        if query.text.is_empty() {
            return None;
        }
        let needle = query.needle();
        let text = self.text(buf, query.match_case);
        let byte = text.byte_of(from);
        memmem::find(&text.s.as_bytes()[byte..], needle.as_bytes())
            .map(|found| text.char_of(byte + found))
    }

    /// The start of the rightmost occurrence of `query` that ends at or before char `end`.
    pub fn rfind_before(
        &mut self,
        buf: &TextBuffer,
        query: &FindQuery,
        end: usize,
    ) -> Option<usize> {
        if query.text.is_empty() {
            return None;
        }
        let needle = query.needle();
        let text = self.text(buf, query.match_case);
        let byte = text.byte_of(end);
        memmem::rfind(&text.s.as_bytes()[..byte], needle.as_bytes())
            .map(|found| text.char_of(found))
    }

    /// The contiguous original text of the document at the buffer's revision.
    fn original(&mut self, buf: &TextBuffer) -> &Text {
        self.text(buf, true)
    }

    /// Whether the text at the cursor is the query (`cursor_is_on_match` of the bottom bar): the
    /// cursor is at the start of an occurrence, not necessarily one of the counted matches.
    pub fn cursor_on_match(&self, buf: &TextBuffer, query: &FindQuery) -> bool {
        if query.text.is_empty() {
            return false;
        }
        let cursor = buf.cursor();
        let at = buf.slice(cursor..cursor + query.char_len());
        if query.match_case {
            at == query.text
        } else {
            fold(&at) == fold(&query.text)
        }
    }

    /// The search info of the bottom bar (`get_info_about_current_search`): empty for an empty
    /// query, `(no matches)`, `(1 match)` or `(n matches)` while the cursor is not on a match,
    /// `(match k of n)` while it is. `k` is the number of matches that end before the cursor plus
    /// one (found by binary search in the cached list).
    pub fn info(&mut self, buf: &TextBuffer, query: &FindQuery) -> String {
        if query.text.is_empty() {
            return String::new();
        }
        let matches = self.matches(buf, query);
        let n = matches.count();
        if n == 0 {
            return "(no matches)".to_owned();
        }
        if !self.cursor_on_match(buf, query) {
            return if n == 1 {
                "(1 match)".to_owned()
            } else {
                format!("({n} matches)")
            };
        }
        format!("(match {} of {n})", matches.ending_by(buf.cursor()) + 1)
    }
}

// ---------------------------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------------------------

/// The start of the match `move_cursor_to_next_match` goes to, without moving anything: forward
/// from the cursor (one grapheme later unless `include_current`) or backwards from it, wrapping
/// around the document once.
fn locate(
    index: &mut FindIndex,
    buf: &TextBuffer,
    query: &FindQuery,
    include_current: bool,
    backwards: bool,
) -> Option<usize> {
    let cursor = buf.cursor();
    let len = buf.len_chars();
    if backwards {
        index
            .rfind_before(buf, query, cursor)
            .or_else(|| index.rfind_before(buf, query, len))
    } else {
        let from = if include_current {
            Some(cursor)
        } else if cursor < len {
            Some(buf.next_boundary(cursor))
        } else {
            None
        };
        from.and_then(|from| index.find_from(buf, query, from))
            .or_else(|| index.find_from(buf, query, 0))
    }
}

/// `move_cursor_to_next_match`: clears the selection and moves the cursor to the next match
/// (see the module docs). Returns the start of the match it moved to, or `None` if the query
/// occurs nowhere (the cursor stays where it was, the selection is gone).
pub fn move_to_match(
    index: &mut FindIndex,
    buf: &mut TextBuffer,
    query: &FindQuery,
    keep_position_if_on_cursor: bool,
    backwards: bool,
) -> Option<usize> {
    buf.clear_selection();
    let start = locate(index, buf, query, keep_position_if_on_cursor, backwards)?;
    buf.set_cursor(start);
    Some(start)
}

/// [`move_to_match`] as the Python function: whether a match was found.
pub fn move_to_next_match(
    index: &mut FindIndex,
    buf: &mut TextBuffer,
    query: &FindQuery,
    keep_position_if_on_cursor: bool,
    backwards: bool,
) -> bool {
    move_to_match(index, buf, query, keep_position_if_on_cursor, backwards).is_some()
}

/// `close_find_and_replace_toolbar` without the UI part: searches forward from the cursor,
/// including the char at the cursor and **without wrapping**; if found, selects the match with
/// the anchor at its end and the cursor at its start. Returns whether it selected something.
pub fn select_match_at_cursor(
    index: &mut FindIndex,
    buf: &mut TextBuffer,
    query: &FindQuery,
) -> bool {
    let Some(start) = index.find_from(buf, query, buf.cursor()) else {
        return false;
    };
    buf.select(start + query.char_len(), start);
    true
}
