//! The background task of the git information (the Python task `update_git_info`).
//!
//! Every tick [`GitInfo::run`]:
//!
//! 1. resolves the real path of the file and walks up to the directory with a `.git` entry
//!    ([`repo`]). Without one (not in a repository, or the path cannot be resolved) it reports no
//!    repository and no marks (once, not every tick);
//! 2. computes the [`fingerprint`] of the git state (`stat` calls and two small reads, no
//!    subprocess). If it differs from the one of the last refresh, or the last refresh is 10 s
//!    old ([`fingerprint::FULL_REFRESH_INTERVAL`]), it asks `git`: whether the file is dirty
//!    (`status --porcelain`), the branch (`rev-parse --abbrev-ref HEAD`, `HEAD` is shown as
//!    `detached*`), whether the file is untracked, and the content of the file in the index
//!    (`cat-file -p :<path>`);
//! 3. diffs the index version against the text of the editor ([`diff::marks`]) if the text changed
//!    (its buffer revision, read from [`Shared`](crate::background::Shared)) or the index version
//!    did. Typing only costs this diff, no subprocess;
//! 4. posts [`AppEvent::GitInfo`] if what the UI shows would differ from what it was sent last.
//!
//! The subprocesses run here, on the worker thread. A tick that finds nothing to do costs a few
//! `stat` calls, so an idle editor stays idle (Requirement 8.3).

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use super::cmd::{GitRunner, SystemGit, arg};
use super::fingerprint::{GitStateCache, fingerprint};
use super::{GitMarks, GitSnapshot, RepoInfo, diff, repo};
use crate::app::AppEvent;
use crate::background::{Task, TaskContext};

/// The git information of the open file; see the module docs.
pub struct GitInfo {
    /// The path of the file as given on the command line.
    path: PathBuf,
    git: Box<dyn GitRunner>,
    cache: GitStateCache,
    /// The state as of the last refresh; `None` outside a repository.
    repo: Option<RepoInfo>,
    /// The file in the git index; `None` if it is not in it.
    index_content: Option<Vec<u8>>,
    /// The marks, and the revision of the text they were computed for.
    marks: GitMarks,
    diffed: Option<u64>,
    /// What was last sent to the UI.
    posted: Option<GitSnapshot>,
    diff_runs: usize,
}

impl GitInfo {
    /// The git information of the file at `path`, asking the `git` of the `PATH`.
    pub fn new(path: PathBuf) -> GitInfo {
        GitInfo::with_runner(path, Box::new(SystemGit))
    }

    /// The same with another way to run `git` (the tests count the calls).
    pub fn with_runner(path: PathBuf, git: Box<dyn GitRunner>) -> GitInfo {
        GitInfo {
            path,
            git,
            cache: GitStateCache::new(),
            repo: None,
            index_content: None,
            marks: GitMarks::default(),
            diffed: None,
            posted: None,
            diff_runs: 0,
        }
    }

    /// How many times the text was diffed against the index version so far.
    pub fn diff_runs(&self) -> usize {
        self.diff_runs
    }

    fn git(&self, git_dir: &Path, args: &[&OsStr]) -> (i32, Vec<u8>) {
        self.git.run(git_dir, args)
    }

    /// `git status --porcelain` lists the file (`is_dirty`).
    fn is_dirty(&self, git_dir: &Path, relative: &Path) -> bool {
        let (_, output) = self.git(git_dir, &status_args(relative));
        !String::from_utf8_lossy(&output).trim().is_empty()
    }

    /// The branch (`get_branch`); `detached*` for a detached HEAD.
    fn branch(&self, git_dir: &Path) -> String {
        let (_, output) = self.git(
            git_dir,
            &[arg("rev-parse"), arg("--abbrev-ref"), arg("HEAD")],
        );
        let branch = String::from_utf8_lossy(&output).trim().to_owned();
        if branch == "HEAD" {
            "detached*".to_owned()
        } else {
            branch
        }
    }

    /// See [`file_is_untracked`].
    fn is_untracked(&self, git_dir: &Path, relative: &Path) -> bool {
        file_is_untracked(&*self.git, &self.path, git_dir, relative)
    }

    /// The content of the file in the index, `None` if `git` does not know it.
    fn index_content(&self, git_dir: &Path, relative: &Path) -> Option<Vec<u8>> {
        let mut object = OsString::from(":");
        object.push(relative);
        let (code, output) = self.git(git_dir, &[arg("cat-file"), arg("-p"), &object]);
        (code == 0).then_some(output)
    }

    /// Asks `git` about the file. Returns whether the index version changed.
    fn refresh(&mut self, git_dir: &Path, relative: &Path) -> bool {
        let dirty = self.is_dirty(git_dir, relative);
        let branch = self.branch(git_dir);
        let untracked = self.is_untracked(git_dir, relative);
        let content = self.index_content(git_dir, relative);
        self.repo = Some(RepoInfo {
            branch,
            dirty,
            untracked,
        });
        let changed = content != self.index_content;
        self.index_content = content;
        changed
    }

    /// Not in a repository: no marks, no branch.
    fn leave_repo(&mut self, ctx: &TaskContext<'_>) {
        self.cache.reset();
        self.repo = None;
        self.index_content = None;
        self.marks = GitMarks::default();
        self.diffed = None;
        self.post(ctx, ctx.shared.text().1);
    }

    /// Sends the current state if the UI would show something else than what it was sent last:
    /// different repository facts, different marks, or marks computed for another text (the UI
    /// moves marks from the revision they belong to).
    fn post(&mut self, ctx: &TaskContext<'_>, revision: u64) {
        let snapshot = GitSnapshot {
            revision,
            marks: self.marks.clone(),
            repo: self.repo.clone(),
        };
        let news = match &self.posted {
            None => true,
            Some(last) => {
                last.marks != snapshot.marks
                    || last.repo != snapshot.repo
                    || (!snapshot.marks.is_empty() && last.revision != snapshot.revision)
            }
        };
        if news {
            ctx.post(AppEvent::GitInfo(snapshot.clone()));
            self.posted = Some(snapshot);
        }
    }
}

/// `file_is_untracked` of `149165e:src/util/git_helper.py` for the file at `path` (as given on the command
/// line) with the path `relative` to the git directory `git_dir`: missing, a commit message,
/// `git` missing, ignored, or `git status` says `??`. It runs `git` (twice), so only the
/// background tasks call it.
pub(super) fn file_is_untracked(
    git: &dyn GitRunner,
    path: &Path,
    git_dir: &Path,
    relative: &Path,
) -> bool {
    if !path.exists() || path.to_string_lossy().ends_with("COMMIT_EDITMSG") {
        return true;
    }
    if !git.available() {
        return true;
    }
    let check = [arg("check-ignore"), arg("--"), relative.as_os_str()];
    if git.run(git_dir, &check).0 == 0 {
        return true;
    }
    let (_, output) = git.run(git_dir, &status_args(relative));
    String::from_utf8_lossy(&output).trim().starts_with("?? ")
}

/// `--no-optional-locks --literal-pathspecs status --porcelain -- <relative>`.
fn status_args(relative: &Path) -> [&OsStr; 6] {
    [
        arg("--no-optional-locks"),
        arg("--literal-pathspecs"),
        arg("status"),
        arg("--porcelain"),
        arg("--"),
        relative.as_os_str(),
    ]
}

impl Task for GitInfo {
    fn run(&mut self, ctx: &TaskContext<'_>) {
        let Some(file_path) = repo::real_path(&self.path) else {
            return self.leave_repo(ctx);
        };
        let Some(git_dir) = repo::find_git_dir(&file_path) else {
            return self.leave_repo(ctx);
        };
        let key = fingerprint(&file_path, &git_dir);
        let mut worked = false;
        if self.cache.is_refresh_needed(&key, ctx.now) {
            worked = true;
            let relative = repo::relative_path(&file_path, &git_dir);
            if self.refresh(&git_dir, &relative) {
                self.diffed = None;
            }
            if ctx.stopping() {
                return;
            }
            self.cache.mark_refreshed(key, ctx.now);
        }
        let (text, revision) = ctx.shared.text();
        if self.diffed != Some(revision) {
            self.marks = match &self.index_content {
                Some(content) => {
                    self.diff_runs += 1;
                    GitMarks::new(diff::marks(content, text.to_string().as_bytes()))
                }
                None => GitMarks::default(),
            };
            self.diffed = Some(revision);
            worked = true;
        }
        if worked {
            self.post(ctx, revision);
        }
    }
}
