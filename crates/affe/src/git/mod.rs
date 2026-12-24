//! Git in the editor (Requirements 15, 29, 39 and 41; the Python `update_git_info` task and
//! `149165e:src/util/git_helper.py`): the diff marks of the margin, the minimap, the branch and the dirty
//! flag of the top bar, and what the save rewrite leaves alone.
//!
//! ```text
//!  UI thread                                      background worker (1 s tick)
//!  ─────────                                      ───────────────────────────
//!  editor text ──Shared::set_text (O(1))────────► GitInfo::run
//!                                                   │ repo::find_git_dir, fingerprint::fingerprint (stat only)
//!                                                   │ changed, or 10 s: git status / rev-parse / check-ignore / cat-file
//!                                                   │ text changed, or git refreshed: diff::marks (similar)
//!  GitState::apply ◄──AppEvent::GitInfo(GitSnapshot)┘ only when something differs from the last event
//! ```
//!
//! - [`cmd`]: running `git` without a shell; a missing `git` is exit code 127, never a panic.
//! - [`repo`]: finding the repository of a file, the relative path.
//! - [`fingerprint`]: the cheap on-disk fingerprint and [`GitStateCache`], so `git` only runs when
//!   something it depends on changed (or every 10 s).
//! - [`diff`]: the line diff of the index version against the text and the hunk-to-mark rules.
//! - [`task`]: [`GitInfo`], the background [`Task`](crate::background::Task).
//! - [`blame`]: `git blame --line-porcelain`: the parser, the colours and [`GitBlame`], the task
//!   that keeps the data of the blame margin (Task 22).
//!
//! # Stale marks
//!
//! The diff runs off the UI thread on the text of some buffer revision, so by the time the marks
//! arrive the user may have typed more. [`GitState`] moves the marks to the current text with the
//! edit log of the buffer ([`GitMarks::moved`], the same idea as the highlighter's stale spans):
//! marks below an edit shift by the number of lines it added or removed, marks on lines the edit
//! merged away are dropped, and if the log no longer reaches back (4096 edits) all marks are
//! dropped. A mark is therefore never shown on a line it does not belong to; at worst one is
//! missing until the next diff (at most one tick later), as in Python, where a change made less
//! than a second ago has no mark yet.

pub mod blame;
pub mod cmd;
pub mod diff;
pub mod fingerprint;
pub mod repo;
pub mod task;

pub use blame::{BlameEntry, GitBlame};
pub use cmd::{GitRunner, SystemGit};
pub use fingerprint::GitStateCache;
pub use task::GitInfo;

use igel::EditLogEntry;

use crate::editor::save::SaveRules;

/// The text of the dialogs that say a file is not in git (`GIT_ERROR_TEXT`).
pub const GIT_ERROR_TEXT: &str = "This file does not seem to be tracked by git.";

/// How a line differs from the version in the git index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    /// A new line.
    Added,
    /// A line that replaces one or more lines of the git version.
    Modified,
    /// Lines were removed here: next to this line (see [`diff`] for which one).
    Deleted,
}

/// The marks of a document by 0-based line, sorted, at most one per line
/// (`Globals.git_status_by_line`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GitMarks(Vec<(usize, Mark)>);

/// Moving more marks than this over more edits than this is not worth it: the marks are dropped
/// and the next diff replaces them.
const MOVE_BUDGET: usize = 20_000_000;

impl GitMarks {
    /// The marks `marks`; they must be sorted by line, with one mark per line.
    pub fn new(marks: Vec<(usize, Mark)>) -> GitMarks {
        debug_assert!(marks.windows(2).all(|w| w[0].0 < w[1].0));
        GitMarks(marks)
    }

    /// The mark of `line`.
    pub fn get(&self, line: usize) -> Option<Mark> {
        self.0
            .binary_search_by_key(&line, |&(l, _)| l)
            .ok()
            .map(|i| self.0[i].1)
    }

    /// The marks, sorted by line.
    pub fn as_slice(&self) -> &[(usize, Mark)] {
        &self.0
    }

    /// Whether there are no marks.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The number of marked lines.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// The marks moved along with `edits`, the edits made to the text after the marks were
    /// computed, oldest first (see the module docs).
    pub fn moved(&self, edits: &[EditLogEntry]) -> GitMarks {
        if edits.is_empty() || self.0.is_empty() {
            return self.clone();
        }
        if edits.len().saturating_mul(self.0.len()) > MOVE_BUDGET {
            return GitMarks::default();
        }
        let mut marks = self.0.clone();
        for edit in edits {
            apply_edit(&mut marks, edit);
            if marks.is_empty() {
                break;
            }
        }
        GitMarks(marks)
    }
}

/// Moves `marks` along with one edit. The edit replaced the text from column `start_col` of line
/// `start_line`, which spanned `removed_newlines` line ends, with text containing
/// `inserted_newlines` line ends.
fn apply_edit(marks: &mut Vec<(usize, Mark)>, edit: &EditLogEntry) {
    let first = edit.start_line;
    let (removed, inserted) = (edit.removed_newlines, edit.inserted_newlines);
    if removed == 0 && inserted == 0 {
        return; // within one line: the mark stays on the line
    }
    // Everything above the edit stays.
    let from = marks.partition_point(|&(line, _)| line < first);
    if removed == 0 {
        // Line ends were inserted: the text after the insertion point moves down. At the start of
        // a line that is the whole line, the mark moves with its text; elsewhere the first line
        // keeps its beginning and the mark.
        let moved_from = if edit.start_col == 0 {
            from
        } else {
            from + usize::from(marks.get(from).is_some_and(|&(line, _)| line == first))
        };
        for mark in &mut marks[moved_from..] {
            mark.0 += inserted;
        }
        return;
    }
    // The lines `first..=first + removed` became one, then `inserted` more: a mark of the first
    // line survives if its beginning does, the marks of the lines merged into it are dropped.
    let keep_first = edit.start_col > 0;
    let merged_end = marks.partition_point(|&(line, _)| line <= first + removed);
    let mut kept: Vec<(usize, Mark)> = marks[..from].to_vec();
    if keep_first
        && let Some(&mark) = marks[from..merged_end].first()
        && mark.0 == first
    {
        kept.push(mark);
    }
    kept.extend(
        marks[merged_end..]
            .iter()
            .map(|&(line, mark)| (line + inserted - removed, mark)),
    );
    *marks = kept;
}

/// What the git task knows about the repository of the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoInfo {
    /// The branch (`detached*` for a detached HEAD). Empty if `git` could not say, in which case
    /// the top bar shows no branch.
    pub branch: String,
    /// Whether `git status` lists the file (`Globals.git_dirty_indicator`).
    pub dirty: bool,
    /// Whether the file is not tracked, is ignored, or `git` is missing (`Globals.git_untracked`):
    /// the save rewrite then strips every line.
    pub untracked: bool,
}

/// The result of one run of the git task: sent to the UI as [`crate::app::AppEvent::GitInfo`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitSnapshot {
    /// The buffer revision whose text the marks were computed for.
    pub revision: u64,
    /// The marks (empty if the file is untracked or there is no repository).
    pub marks: GitMarks,
    /// `None` if the file is not in a repository (or its path cannot be resolved).
    pub repo: Option<RepoInfo>,
}

/// What the editor knows about git: the last snapshot, with the marks moved to the current text.
#[derive(Debug, Clone, Default)]
pub struct GitState {
    /// The buffer revision the marks belong to.
    revision: u64,
    marks: GitMarks,
    repo: Option<RepoInfo>,
}

impl GitState {
    /// The marks, valid for the text of [`revision`](Self::revision).
    pub fn marks(&self) -> &GitMarks {
        &self.marks
    }

    /// The buffer revision the marks are valid for.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The branch to show in the top bar: `None` outside a repository, or when `git` gave none.
    pub fn branch(&self) -> Option<&str> {
        self.repo
            .as_ref()
            .map(|repo| repo.branch.as_str())
            .filter(|branch| !branch.is_empty())
    }

    /// Whether the dirty `*` follows the branch.
    pub fn dirty(&self) -> bool {
        self.repo.as_ref().is_some_and(|repo| repo.dirty)
    }

    /// Whether the file is untracked (the default, `Globals.git_untracked = True`).
    pub fn untracked(&self) -> bool {
        self.repo.as_ref().is_none_or(|repo| repo.untracked)
    }

    /// Takes over `snapshot`, whose marks are for the text of `snapshot.revision`; `edits` are
    /// the changes made since (`None`: the edit log no longer reaches back, all marks are dropped).
    /// `current_revision` is the buffer's revision now. Returns whether anything shown changed.
    pub fn apply(
        &mut self,
        snapshot: GitSnapshot,
        current_revision: u64,
        edits: Option<&[EditLogEntry]>,
    ) -> bool {
        let marks = match edits {
            Some(edits) => snapshot.marks.moved(edits),
            None => GitMarks::default(),
        };
        let changed = marks != self.marks || snapshot.repo != self.repo;
        self.marks = marks;
        self.repo = snapshot.repo;
        self.revision = current_revision;
        changed
    }

    /// Moves the marks along with `edits`, the changes since [`revision`](Self::revision) (`None`:
    /// the log is truncated). Returns whether the marks changed.
    pub fn catch_up(&mut self, current_revision: u64, edits: Option<&[EditLogEntry]>) -> bool {
        let marks = match edits {
            Some(edits) => self.marks.moved(edits),
            None => GitMarks::default(),
        };
        let changed = marks != self.marks;
        self.marks = marks;
        self.revision = current_revision;
        changed
    }

    /// The rules for the save rewrite: a copy, because saving changes the text.
    pub fn save_rules(&self) -> GitSaveRules {
        GitSaveRules {
            untracked: self.untracked(),
            marks: self.marks.clone(),
        }
    }
}

/// The git-aware rules of the save rewrite (`already_in_git` of `handle_save`): a line is left as
/// it is if the file is tracked and the line has no mark. For an untracked file, or without git
/// information, it is [`StripAll`](crate::editor::save::StripAll).
#[derive(Debug, Clone)]
pub struct GitSaveRules {
    untracked: bool,
    marks: GitMarks,
}

impl SaveRules for GitSaveRules {
    fn already_in_git(&self, line: usize) -> bool {
        !self.untracked && self.marks.get(line).is_none()
    }
}

#[cfg(test)]
mod tests;
