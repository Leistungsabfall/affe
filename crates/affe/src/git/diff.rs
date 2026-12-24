//! The inline diff: the lines of the file in the git index against the lines of the editor text,
//! turned into per-line marks (the second half of the Python `update_git_info.run`).
//!
//! # From hunks to marks
//!
//! Python wrote both versions to temporary files, ran `diff --unified=0` and parsed the hunk
//! headers and the `+`/`-` lines. Here the diff is computed in process and the rules are applied
//! to the hunks directly. A hunk is a maximal group of changed lines; with `old_len` lines
//! removed from the git version and `new_len` lines inserted, the first inserted line being line
//! `new_start` (0-based) of the text, the Python rules are:
//!
//! | hunk | marks |
//! |---|---|
//! | `new_len > 0`, `old_len == 0` | [`Mark::Added`] on each inserted line |
//! | `new_len > 0`, `old_len > 0`  | [`Mark::Modified`] on each inserted line |
//! | `new_len == 0` (only removals) | one [`Mark::Deleted`] on line `max(0, new_start - 1)` |
//!
//! (A `-` line with a `+` line after it in its hunk gives no mark of its own; a `+` line is a
//! modification if a `-` line precedes it in the hunk.) The deletion rule is the quirk of the
//! unified format that Python inherited: the header of a deletion is `+c,0`, with `c` the number
//! of the line *before* the removed ones, and Python marks line `c - 1` (0-based), the line above
//! the removal. If the first lines were removed, `c` is 0 and line 0 is marked, which is the line
//! *below* the removal (the prefix then draws a full block, see
//! [`crate::editor::margins::git_prefix`]). Marks of different hunks never meet on one line, but
//! if they did, the later one wins, like the dictionary of the Python code.
//!
//! # Lines and encodings
//!
//! Both versions are compared as bytes, line by line, a line including its `\n`. A last line
//! with and without a final newline therefore differ (GNU diff reports it as a `-`/`+` pair and
//! "\ No newline at end of file", which Python's parser sees as a modified line, as here). The
//! text of the editor is UTF-8 with LF line ends; the index version is compared as it is stored,
//! so a file committed with CRLF shows every line as modified, which is what Python did, too. If a
//! *removed* line is not valid UTF-8, Python could not decode the output of `diff` and showed no
//! marks at all; [`marks`] does the same.
//!
//! # The algorithm, and differences from GNU diff
//!
//! `similar` (Myers' diff, the algorithm of GNU diff) finds a minimal edit script over the lines,
//! which are first replaced by integers so that comparing them is cheap. When several minimal
//! scripts exist (a line inserted into a run of identical lines, say) they differ only in where
//! the changed lines sit. GNU diff then slides each group of changes as far *down* as possible
//! (`shift_boundaries` of `analyze.c`, which also merges groups that touch afterwards);
//! [`shift_boundaries`] is a port of it, so that the same line is marked: the *last* of a run of
//! identical lines is the one added or removed.
//!
//! What is still not the same (measured with the differential test in `diff/tests.rs` against the
//! `diff --unified=0` of the development machine, a BSD diff, on random edits of 40-line texts drawn
//! from only 12 distinct lines, which is the worst case for ties: the marks were the same in 92%
//! of the inputs, and the changed lines always as many; on texts with distinct lines they always
//! agree): GNU diff discards lines that occur in only one of the files before
//! diffing and uses heuristics for huge inputs (`--speed-large-files`); both can pick another
//! minimal (or, for huge inputs, a not minimal) script in rare cases with many repeated lines.
//! `similar` gives up after [`DEADLINE`] and returns a valid but less minimal script (more lines
//! marked) instead of a stale margin.

use std::collections::{BTreeMap, HashMap};
use std::time::{Duration, Instant};

use similar::{Algorithm, DiffOp, capture_diff_slices_deadline};

use super::Mark;

/// A diff that takes longer than this is cut short.
pub const DEADLINE: Duration = Duration::from_secs(1);

/// One hunk of the diff in the terms of the module docs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hunk {
    /// The number of lines removed from the git version.
    pub old_len: usize,
    /// The index (0-based) in the text of the first inserted line, or the line after the place
    /// where lines were removed.
    pub new_start: usize,
    /// The number of lines inserted.
    pub new_len: usize,
}

/// Adds the marks of `hunk` to `marks`.
pub fn mark_hunk(hunk: Hunk, marks: &mut BTreeMap<usize, Mark>) {
    if hunk.new_len == 0 {
        if hunk.old_len > 0 {
            marks.insert(hunk.new_start.saturating_sub(1), Mark::Deleted);
        }
        return;
    }
    let mark = if hunk.old_len > 0 {
        Mark::Modified
    } else {
        Mark::Added
    };
    for line in hunk.new_start..hunk.new_start + hunk.new_len {
        marks.insert(line, mark);
    }
}

/// The lines of `text`, each with its `\n`; a last line without one is a line of its own.
pub fn split_lines(text: &[u8]) -> Vec<&[u8]> {
    let mut lines = Vec::new();
    let mut start = 0;
    for newline in memchr::memchr_iter(b'\n', text) {
        lines.push(&text[start..=newline]);
        start = newline + 1;
    }
    if start < text.len() {
        lines.push(&text[start..]);
    }
    lines
}

/// Which lines of each version a diff changed: `old[i]` is true for a line removed from the git
/// version, `new[j]` for a line inserted into the text. The lines that are not changed pair up in
/// order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Changes {
    /// Per line of the git version.
    pub old: Vec<bool>,
    /// Per line of the text.
    pub new: Vec<bool>,
}

/// The changes between the sequences of line ids `old` and `new` (equal ids are equal lines).
pub fn changes(old: &[u32], new: &[u32], deadline: Option<Instant>) -> Changes {
    let mut result = Changes {
        old: vec![false; old.len()],
        new: vec![false; new.len()],
    };
    for op in capture_diff_slices_deadline(Algorithm::Myers, old, new, deadline) {
        match op {
            DiffOp::Equal { .. } => {}
            DiffOp::Delete {
                old_index, old_len, ..
            } => result.old[old_index..old_index + old_len].fill(true),
            DiffOp::Insert {
                new_index, new_len, ..
            } => result.new[new_index..new_index + new_len].fill(true),
            DiffOp::Replace {
                old_index,
                old_len,
                new_index,
                new_len,
            } => {
                result.old[old_index..old_index + old_len].fill(true);
                result.new[new_index..new_index + new_len].fill(true);
            }
        }
    }
    shift_boundaries(&mut result, old, new);
    result
}

/// Whether flag `i` is set; `false` before the first and after the last flag (the sentinels of
/// `analyze.c`).
fn at(flags: &[bool], i: isize) -> bool {
    usize::try_from(i).is_ok_and(|i| flags.get(i).copied().unwrap_or(false))
}

/// Moves every group of changes as far down as it goes, and merges groups that touch, as GNU
/// diff does (`shift_boundaries`): `old` and `new` are the ids of the lines of the two versions.
///
/// Sliding a group of inserted (or removed) lines down by one line is possible while the line
/// after the group equals the first line of the group; the result is another minimal diff. The
/// other file's groups are used to stop at a place where both versions have changes (so a
/// removal and an insertion that can be lined up become one hunk, a modification).
pub fn shift_boundaries(changes: &mut Changes, old: &[u32], new: &[u32]) {
    shift_one(&mut changes.old, &changes.new, old);
    shift_one(&mut changes.new, &changes.old, new);
}

/// One file of `shift_boundaries`: `changed` are its flags, `other` the flags of the other file.
fn shift_one(changed: &mut [bool], other: &[bool], equivs: &[u32]) {
    let set = |changed: &mut [bool], i: isize, value: bool| changed[i as usize] = value;
    let end = equivs.len() as isize;
    let eq = |a: isize, b: isize| equivs[a as usize] == equivs[b as usize];
    let (mut i, mut j) = (0isize, 0isize);
    loop {
        // Scan forwards to the beginning of another run of changes, keeping track of the
        // corresponding point in the other file.
        while i < end && !at(changed, i) {
            loop {
                let was_changed = at(other, j);
                j += 1;
                if !was_changed {
                    break;
                }
            }
            i += 1;
        }
        if i == end {
            break;
        }
        let mut start = i;
        // The end of this run of changes.
        loop {
            i += 1;
            if !at(changed, i) {
                break;
            }
        }
        while at(other, j) {
            j += 1;
        }
        let mut corresponding;
        loop {
            // Record the length of this run, to see later whether it has grown.
            let run_length = i - start;
            // Move the changed region back as long as the previous unchanged line equals its last
            // line. This merges with previous changed regions.
            while start > 0 && eq(start - 1, i - 1) {
                start -= 1;
                set(changed, start, true);
                i -= 1;
                set(changed, i, false);
                while at(changed, start - 1) {
                    start -= 1;
                }
                loop {
                    j -= 1;
                    if !at(other, j) {
                        break;
                    }
                }
            }
            // The end of the run at the last point where it corresponds to a run of changes in
            // the other file (`end`: there is none).
            corresponding = if at(other, j - 1) { i } else { end };
            // Move it forward as long as its first line equals the next unchanged line. This
            // merges with following regions. Done second, so that without merges the run is as
            // far forward as possible.
            while i != end && eq(start, i) {
                set(changed, start, false);
                start += 1;
                set(changed, i, true);
                i += 1;
                while at(changed, i) {
                    i += 1;
                }
                loop {
                    j += 1;
                    if !at(other, j) {
                        break;
                    }
                    corresponding = i;
                }
            }
            if run_length == i - start {
                break;
            }
        }
        // Move a fully merged run back to a corresponding run in the other file if possible.
        while corresponding < i {
            start -= 1;
            set(changed, start, true);
            i -= 1;
            set(changed, i, false);
            loop {
                j -= 1;
                if !at(other, j) {
                    break;
                }
            }
        }
    }
}

/// The hunks of `changes`, in order.
pub fn hunks(changes: &Changes) -> Vec<Hunk> {
    let (old, new) = (&changes.old, &changes.new);
    let mut hunks = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < old.len() || j < new.len() {
        let old_len = old[i.min(old.len())..].iter().take_while(|&&c| c).count();
        let new_len = new[j.min(new.len())..].iter().take_while(|&&c| c).count();
        if old_len + new_len > 0 {
            hunks.push(Hunk {
                old_len,
                new_start: j,
                new_len,
            });
        }
        // Past the changes, one unchanged line of each version pairs up (or both ended).
        i += old_len + 1;
        j += new_len + 1;
    }
    hunks
}

/// The id of `line`: equal lines have equal ids.
fn intern<'a>(ids: &mut HashMap<&'a [u8], u32>, line: &'a [u8]) -> u32 {
    let next = ids.len() as u32;
    *ids.entry(line).or_insert(next)
}

/// The marks of the diff between `old` (the git version) and `new` (the editor text), sorted by
/// line. See the module docs for the rules.
pub fn marks(old: &[u8], new: &[u8]) -> Vec<(usize, Mark)> {
    marks_with_deadline(old, new, Some(Instant::now() + DEADLINE))
}

/// [`marks`] with an explicit deadline for the line diff.
pub fn marks_with_deadline(
    old: &[u8],
    new: &[u8],
    deadline: Option<Instant>,
) -> Vec<(usize, Mark)> {
    let old_lines = split_lines(old);
    let new_lines = split_lines(new);
    // Lines as integers: the diff compares them over and over.
    let mut ids: HashMap<&[u8], u32> = HashMap::with_capacity(old_lines.len() + new_lines.len());
    let old_ids: Vec<u32> = old_lines.iter().map(|&l| intern(&mut ids, l)).collect();
    let new_ids: Vec<u32> = new_lines.iter().map(|&l| intern(&mut ids, l)).collect();
    let changes = changes(&old_ids, &new_ids, deadline);
    // Python could not decode the output of `diff` if a removed line was not UTF-8.
    let undecodable = old_lines
        .iter()
        .zip(&changes.old)
        .any(|(line, &removed)| removed && std::str::from_utf8(line).is_err());
    if undecodable {
        return Vec::new();
    }
    let mut map = BTreeMap::new();
    for hunk in hunks(&changes) {
        mark_hunk(hunk, &mut map);
    }
    map.into_iter().collect()
}

#[cfg(test)]
mod tests;
