//! The word index: every candidate word of the document with its number of occurrences, kept in
//! suggestion order and updated per edited line from the buffer's edit log.
//!
//! # Structure
//!
//! `BTreeMap<Key, count>` where [`Key`] is `(lower-cased word, word)`. The order of the map is
//! the order of every group of suggestions (sorted case-insensitively, ties by the word itself),
//! so a query is a *filter* over a structure that is already sorted:
//!
//! - the words that start with the prefix, ignoring case (group 1 and 2), are one contiguous
//!   range of the map, found by a lookup;
//! - the fuzzy matches (group 3) need a scan of all keys, but still no sort.
//!
//! Only words that [`is_candidate`] can ever propose are stored; the comparisons with the prefix
//! and the word under the cursor are made at query time. The counts exist for the incremental
//! update: a word leaves the map when its last occurrence goes.
//!
//! # Incremental update
//!
//! The index keeps a clone of the rope it was built from (an O(1) copy that shares its chunks)
//! and its revision. [`WordIndex::sync`] asks the buffer for the edits since then and reduces
//! them to **one range of lines**: lines `lo..old_hi` of the old document became lines
//! `lo..new_hi` of the new one (every other line is unchanged). The entries are folded in order,
//! each one replacing `removed_newlines + 1` lines at `start_line` by `inserted_newlines + 1`
//! lines, and each fold merges that range into the one so far. Edits that are far apart merge
//! into a range that also covers the lines between them; that costs a little work, never
//! correctness. The words of the old lines are subtracted, those of the new lines added: typing
//! a character reads two lines, whatever the size of the document. If the log no longer reaches
//! back to the index's revision, or the range covers most of the document anyway, the index is
//! rebuilt from scratch (the latter only for documents of some hundred lines or more).
//!
//! # Cost
//!
//! A cold build tokenizes the document once and counts in a hash map before the sorted map is
//! bulk-built from it. Queries allocate the suggestions (the popup owns its items).

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};

use igel::{EditLogEntry, Rope, TextBuffer};

use super::rank::{Fuzzy, for_each_candidate};

/// The sort key of a word: case-insensitive first, then the word itself. Python's
/// `sorted(key=str.lower)` left ties in arbitrary order (they came out of a `set`); breaking them
/// by the word makes the order deterministic (`Bar` before `bar`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Key {
    lower: Box<str>,
    word: Box<str>,
}

impl Key {
    fn new(word: &str) -> Key {
        Key {
            lower: word.to_lowercase().into_boxed_str(),
            word: word.into(),
        }
    }
}

/// Below this many lines (old plus new document) the index is never rebuilt because most of the
/// document changed: it is as cheap to subtract and add.
const REBUILD_MIN_LINES: usize = 256;

/// What [`WordIndex::sync`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Synced {
    /// The buffer had not changed.
    Unchanged,
    /// The words of this many lines (old plus new) were subtracted and added.
    Lines(usize),
    /// The index was built again from the whole document.
    Rebuilt,
}

/// The lines changed since the last sync, see the module documentation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Hull {
    /// The first changed line (in both documents).
    pub lo: usize,
    /// One past the last changed line of the old document.
    pub old_hi: usize,
    /// One past the last changed line of the new document.
    pub new_hi: usize,
}

impl Hull {
    /// The range after the edit `e` was applied on top of the changes `self` describes. `e`
    /// refers to the document in which `self`'s changes are already made.
    pub(super) fn then(self, e: &EditLogEntry) -> Hull {
        let (start, end) = (e.start_line, e.start_line + e.removed_newlines + 1);
        let new_end = e.start_line + e.inserted_newlines + 1;
        let lo = self.lo.min(start);
        // The edit may reach below the current range: those lines are new to it, and unchanged
        // lines have the same number in both documents, so the old range grows by as much.
        let hi = self.new_hi.max(end);
        let old_hi = self.old_hi + (hi - self.new_hi);
        // Lines from `end` on (`hi >= end`) move by what the edit added.
        let new_hi = hi + new_end - end;
        Hull { lo, old_hi, new_hi }
    }

    /// The range of a single edit.
    pub(super) fn of(e: &EditLogEntry) -> Hull {
        Hull {
            lo: e.start_line,
            old_hi: e.start_line + e.removed_newlines + 1,
            new_hi: e.start_line + e.inserted_newlines + 1,
        }
    }
}

/// The candidate words of a document, with counts, in suggestion order.
#[derive(Debug, Clone)]
pub struct WordIndex {
    /// The document as of `revision`.
    rope: Rope,
    revision: u64,
    words: BTreeMap<Key, u32>,
}

impl WordIndex {
    /// The index of the document in `buf`, from scratch.
    pub fn build(buf: &TextBuffer) -> WordIndex {
        let rope = buf.rope().clone();
        let mut counts: HashMap<Box<str>, u32> = HashMap::new();
        for_each_line_candidate(&rope, 0..rope.len_lines(), |word| {
            match counts.get_mut(word) {
                Some(count) => *count += 1,
                None => {
                    counts.insert(word.into(), 1);
                }
            };
        });
        let words = counts
            .into_iter()
            .map(|(word, count)| (Key::new(&word), count))
            .collect();
        WordIndex {
            rope,
            revision: buf.revision(),
            words,
        }
    }

    /// The number of distinct words.
    pub fn len(&self) -> usize {
        self.words.len()
    }

    /// Whether the index holds no word.
    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    /// The buffer revision the index reflects.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Every word with its number of occurrences, in suggestion order.
    pub fn counts(&self) -> impl Iterator<Item = (&str, u32)> {
        self.words.iter().map(|(key, &n)| (&*key.word, n))
    }

    /// Brings the index up to date with `buf`, reading only the lines the edit log says changed.
    pub fn sync(&mut self, buf: &TextBuffer) -> Synced {
        if self.revision == buf.revision() {
            return Synced::Unchanged;
        }
        // A revision ahead of the buffer's means the buffer was replaced by a newer one, which
        // counts again from zero: nothing in its log is comparable.
        let entries = if self.revision > buf.revision() {
            None
        } else {
            buf.edits_since(self.revision).ok()
        };
        let Some(entries) = entries else {
            *self = WordIndex::build(buf);
            return Synced::Rebuilt;
        };
        let Some(hull) = entries.first().map(|first| {
            entries[1..]
                .iter()
                .fold(Hull::of(first), |hull, e| hull.then(e))
        }) else {
            return Synced::Unchanged;
        };
        let (old_lines, new_lines) = (self.rope.len_lines(), buf.rope().len_lines());
        let consistent = hull.lo <= hull.old_hi
            && hull.lo <= hull.new_hi
            && hull.old_hi <= old_lines
            && hull.new_hi <= new_lines;
        let total = old_lines + new_lines;
        if !consistent
            || (total >= REBUILD_MIN_LINES
                && (hull.old_hi - hull.lo) + (hull.new_hi - hull.lo) > total / 2)
        {
            *self = WordIndex::build(buf);
            return Synced::Rebuilt;
        }
        let touched = (hull.old_hi - hull.lo) + (hull.new_hi - hull.lo);
        let old = std::mem::replace(&mut self.rope, buf.rope().clone());
        for_each_line_candidate(&old, hull.lo..hull.old_hi, |word| self.remove(word));
        let new = self.rope.clone();
        for_each_line_candidate(&new, hull.lo..hull.new_hi, |word| self.add(word));
        self.revision = buf.revision();
        Synced::Lines(touched)
    }

    fn add(&mut self, word: &str) {
        *self.words.entry(Key::new(word)).or_insert(0) += 1;
    }

    fn remove(&mut self, word: &str) {
        let key = Key::new(word);
        match self.words.get_mut(&key) {
            Some(count) if *count > 1 => *count -= 1,
            Some(_) => {
                self.words.remove(&key);
            }
            None => debug_assert!(false, "the index has no word {word:?} to remove"),
        }
    }

    /// The suggestions for `prefix`, in the order of the popup (`get_autocomplete_suggestions`):
    ///
    /// 1. the words that start with `prefix` (case-sensitive), 2. the words that start with it
    ///    ignoring case (all of them for an empty prefix), 3. the words that contain its chars in
    ///    order, ignoring case; each group sorted case-insensitively. Not proposed: the word under
    ///    the cursor and `prefix` itself.
    pub fn suggestions(&self, prefix: &str, word_under_cursor: &str) -> Vec<String> {
        let keep = |key: &Key| &*key.word != word_under_cursor && &*key.word != prefix;
        let lower_prefix = prefix.to_lowercase();
        let from = Key {
            lower: lower_prefix.clone().into_boxed_str(),
            word: Box::default(),
        };
        let mut exact_case = Vec::new();
        let mut any_case = Vec::new();
        for key in self.words.range(from..).map(|(key, _)| key) {
            if !key.lower.starts_with(&lower_prefix) {
                break;
            }
            if !keep(key) {
                continue;
            }
            if !prefix.is_empty() && key.word.starts_with(prefix) {
                exact_case.push(key.word.to_string());
            } else {
                any_case.push(key.word.to_string());
            }
        }
        let mut out = exact_case;
        out.append(&mut any_case);
        if !prefix.is_empty() {
            let fuzzy = Fuzzy::new(prefix);
            out.extend(
                self.words
                    .keys()
                    .filter(|key| !key.lower.starts_with(&lower_prefix))
                    .filter(|key| keep(key) && fuzzy.matches(&key.word, &key.lower))
                    .map(|key| key.word.to_string()),
            );
        }
        out
    }
}

/// Calls `f` with every candidate word of the lines `lines` of `rope`.
fn for_each_line_candidate(rope: &Rope, lines: std::ops::Range<usize>, mut f: impl FnMut(&str)) {
    let count = lines.end.saturating_sub(lines.start);
    for line in rope.lines_at(lines.start.min(rope.len_lines())).take(count) {
        for_each_candidate(&Cow::<str>::from(line), &mut f);
    }
}
