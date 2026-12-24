//! Git blame (Requirements 30 and 40; the Python task `update_git_blame` and the colour rules of
//! `GitBlameMargin`): the text shown for each line, the parser of `git blame --line-porcelain`,
//! and the background [`Task`] that keeps the data up to date.
//!
//! # The data
//!
//! One [`BlameEntry`] per line of the file as it is on disk (and in git; blame does not look at
//! unsaved text, which is why the margin asks to save). The text is
//! `<7 chars of the hash> <YYYY-MM-DD, UTC, of author-time> <author>: <summary>`, or
//! [`UNCOMMITTED_TEXT`] when the hash is all zeros (a line git has not seen in a commit).
//!
//! # The parser
//!
//! `--line-porcelain` prints, for every line, the full header of its commit (the hash line,
//! `author`, `author-mail`, `author-time`, …, `summary`, maybe `previous` and `boundary`,
//! `filename`) and then the content of the line behind a tab. [`parse_porcelain`] ports the
//! Python parser: split the output at `\n\t<content>\n` (the content line) and read the fields
//! from each header. Two small differences:
//!
//! - a field is only read from a line that *starts* with its name (Python's unanchored regex
//!   would take `summary …` out of an author called `Jim summary`);
//! - output that is not UTF-8 (a commit in a legacy encoding) is decoded lossily, where Python
//!   raised.
//!
//! A failure (a header without author, summary or a usable time) is `None`, and an output without
//! any text, too: the task retries on its next tick.
//!
//! # The task
//!
//! [`GitBlame`] asks `git blame --line-porcelain -- <relative path>` (no shell, run in the git
//! directory, stderr discarded) only when blame is active *and* its cache key changed. The key
//! is "blame active" plus the git [fingerprint](super::fingerprint) of the real path (the path
//! itself without a git directory), so a commit, a save, a checkout or toggling blame refreshes,
//! and nothing else costs more than the `stat` calls of the fingerprint; every 10 s it refreshes
//! anyway, like the other git state ([`GitStateCache`]). Python decided "untracked" before
//! "inactive" and so ran `git` twice per change of the file with blame off; here the cheap test
//! comes first: with blame off nothing is spawned.
//!
//! What it learned goes to the UI as [`AppEvent::GitBlame`], only if it differs from what was
//! sent last (the refresh every 10 s usually finds the same lines).

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use igel::str_width;
use igel::style::{Color, Style};

use super::cmd::{GitRunner, SystemGit, arg};
use super::fingerprint::{Fingerprint, GitStateCache, fingerprint};
use super::repo;
use super::task::file_is_untracked;
use crate::app::AppEvent;
use crate::background::{Task, TaskContext};

/// The text of a line that is not committed yet (`GIT_UNCOMMITTED_TEXT`).
pub const UNCOMMITTED_TEXT: &str = "not committed yet";

/// The text of the margin while the buffer is unsaved: the blame no longer matches the lines.
pub const SAVE_TO_REFRESH_TEXT: &str = "Save to refresh git blame info...";

/// What the margin shows for one line of the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlameEntry {
    text: String,
    /// The width of the text in terminal cells.
    width: usize,
}

impl BlameEntry {
    /// An entry showing `text`.
    pub fn new(text: impl Into<String>) -> BlameEntry {
        let text = text.into();
        let width = str_width(&text);
        BlameEntry { text, width }
    }

    /// The text of the entry.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The width of the text in cells (the Python margin used `len`).
    pub fn width(&self) -> usize {
        self.width
    }

    /// Whether the line is not committed yet (shown in reverse video).
    pub fn is_uncommitted(&self) -> bool {
        self.text == UNCOMMITTED_TEXT
    }
}

/// The first `n` chars of `text` (Python slicing), as a `&str`.
fn prefix_chars(text: &str, n: usize) -> &str {
    match text.char_indices().nth(n) {
        Some((end, _)) => &text[..end],
        None => text,
    }
}

// ---- parsing ----------------------------------------------------------------------------------

/// The blame entries of the output of `git blame --line-porcelain`; `None` if it has no text or
/// cannot be parsed (see the module docs).
pub fn parse_porcelain(output: &[u8]) -> Option<Vec<BlameEntry>> {
    let output = String::from_utf8_lossy(output);
    let output = output.trim();
    if output.is_empty() {
        return None;
    }
    let mut entries = Vec::new();
    let mut rest = output;
    // `re.split(r'\n\t[^\n]*\n', output)`: a content line is `\n\t<content>\n`.
    loop {
        let split = rest.find("\n\t").and_then(|start| {
            let content = start + 2;
            rest[content..]
                .find('\n')
                .map(|newline| (start, content + newline + 1))
        });
        match split {
            Some((start, next)) => {
                entries.push(parse_header(&rest[..start])?);
                rest = &rest[next..];
            }
            None => {
                entries.push(parse_header(rest)?);
                return Some(entries);
            }
        }
    }
}

/// The entry of one header (the text of one chunk of the split above).
fn parse_header(chunk: &str) -> Option<BlameEntry> {
    let hash = prefix_chars(chunk, 7);
    if hash == "0000000" {
        return Some(BlameEntry::new(UNCOMMITTED_TEXT));
    }
    let author = field(chunk, "author ")?;
    let summary = field(chunk, "summary ")?;
    let date = format_date(field(chunk, "author-time ")?.trim().parse().ok()?)?;
    Some(BlameEntry::new(format!(
        "{hash} {date} {author}: {summary}"
    )))
}

/// The value of the first header line that starts with `name` (`author `, with the space). The
/// first line is the hash line and never counts. A line needs its end: the value of a last line
/// without one is not a header.
fn field<'a>(chunk: &'a str, name: &str) -> Option<&'a str> {
    let lines: Vec<&str> = chunk.split('\n').collect();
    // Skip the hash line in front and the piece behind the last newline.
    let headers = lines.get(1..lines.len().checked_sub(1)?)?;
    headers.iter().find_map(|line| line.strip_prefix(name))
}

/// `YYYY-MM-DD` of the UTC day of the Unix time `seconds` (`datetime.fromtimestamp(t,
/// timezone.utc).strftime('%Y-%m-%d')`); `None` outside the years 1 to 9999, which Python rejects.
pub fn format_date(seconds: i64) -> Option<String> {
    let (year, month, day) = civil_from_days(seconds.div_euclid(86_400));
    (1..=9999)
        .contains(&year)
        .then(|| format!("{year:04}-{month:02}-{day:02}"))
}

/// The proleptic Gregorian date of `days` since 1970-01-01 (H. Hinnant's `civil_from_days`).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * shifted_month + 2) / 5 + 1) as u32;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    } as u32;
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

// ---- colours ----------------------------------------------------------------------------------

/// A colour as `(red, green, blue)`.
pub type Rgb = (u8, u8, u8);

/// The colours of the margin for an entry text: the background is `#` and the first 6 hex digits
/// of the hash, the foreground black on a light background and white on a dark one. `None` if the
/// text does not start with 6 hex digits.
pub fn hash_colors(text: &str) -> Option<(Rgb, Rgb)> {
    let hex = text.get(..6)?;
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let channel = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
    let (r, g, b) = (channel(0)?, channel(2)?, channel(4)?);
    Some(((r, g, b), contrast_color(r, g, b)))
}

/// Black or white, whichever is readable on `(r, g, b)`: black if
/// `0.299 r + 0.587 g + 0.114 b > 125`.
pub fn contrast_color(r: u8, g: u8, b: u8) -> Rgb {
    let luminance = f64::from(r) * 0.299 + f64::from(g) * 0.587 + f64::from(b) * 0.114;
    if luminance > 125.0 {
        (0, 0, 0)
    } else {
        (255, 255, 255)
    }
}

/// The style of the margin cells of a line with `text`: the hash colours, or none for a line
/// without blame text (a line the blame data does not reach).
pub fn hash_style(text: &str) -> Style {
    match hash_colors(text) {
        Some(((r, g, b), (fr, fg, fb))) => Style::new()
            .with_bg(Color::Rgb(r, g, b))
            .with_fg(Color::Rgb(fr, fg, fb)),
        None => Style::new(),
    }
}

// ---- the task ---------------------------------------------------------------------------------

/// Why the data was last refreshed: blame on or off, and the state of the file in git (the
/// fingerprint of its real path), or its path where there is no git directory.
#[derive(Debug, Clone, PartialEq, Eq)]
enum BlameKey {
    Git(bool, Fingerprint),
    Path(bool, PathBuf),
}

/// The background task of the blame data; see the module docs.
pub struct GitBlame {
    /// The path of the file as given on the command line.
    path: PathBuf,
    git: Box<dyn GitRunner>,
    cache: GitStateCache<BlameKey>,
    /// What the UI was sent last (it starts empty).
    posted: Arc<Vec<BlameEntry>>,
    /// How often `git blame` ran (for tests).
    runs: usize,
}

impl GitBlame {
    /// The blame of the file at `path`, asking the `git` of the `PATH`.
    pub fn new(path: PathBuf) -> GitBlame {
        GitBlame::with_runner(path, Box::new(SystemGit))
    }

    /// The same with another way to run `git` (the tests count and fail the calls).
    pub fn with_runner(path: PathBuf, git: Box<dyn GitRunner>) -> GitBlame {
        GitBlame {
            path,
            git,
            cache: GitStateCache::new(),
            posted: Arc::new(Vec::new()),
            runs: 0,
        }
    }

    /// How many times `git blame` was run so far.
    pub fn runs(&self) -> usize {
        self.runs
    }

    fn key(&self, active: bool, location: Option<&(PathBuf, PathBuf)>) -> BlameKey {
        match location {
            Some((file_path, git_dir)) => BlameKey::Git(active, fingerprint(file_path, git_dir)),
            None => BlameKey::Path(active, self.path.clone()),
        }
    }

    /// Sends `entries` to the UI unless it has them already.
    fn post(&mut self, ctx: &TaskContext<'_>, entries: Vec<BlameEntry>) {
        if *self.posted != entries {
            let entries = Arc::new(entries);
            if ctx.post(AppEvent::GitBlame(Arc::clone(&entries))) {
                self.posted = entries;
            }
        }
    }
}

/// The command line of `git blame --line-porcelain -- <relative>`.
fn blame_args(relative: &Path) -> [&OsStr; 4] {
    [
        arg("blame"),
        arg("--line-porcelain"),
        arg("--"),
        relative.as_os_str(),
    ]
}

impl Task for GitBlame {
    fn run(&mut self, ctx: &TaskContext<'_>) {
        let active = ctx.shared.git_blame_active();
        // `(real path, git dir)`; without them the key is the path.
        let location = repo::real_path(&self.path).and_then(|file_path| {
            let git_dir = repo::find_git_dir(&file_path)?;
            Some((file_path, git_dir))
        });
        let key = self.key(active, location.as_ref());
        if !self.cache.is_refresh_needed(&key, ctx.now) {
            return;
        }
        if !active {
            self.post(ctx, Vec::new());
            self.cache.mark_refreshed(key, ctx.now);
            return;
        }
        let Some((file_path, git_dir)) = location else {
            // Not in a repository: nothing to blame (the toggle refuses, too).
            self.cache.mark_refreshed(key, ctx.now);
            return;
        };
        let relative = repo::relative_path(&file_path, &git_dir);
        if file_is_untracked(&*self.git, &self.path, &git_dir, &relative) {
            self.cache.mark_refreshed(key, ctx.now);
            return;
        }
        self.runs += 1;
        let (_, output) = self.git.run(&git_dir, &blame_args(&relative));
        if ctx.stopping() {
            return;
        }
        // No output (an empty file, a failed `git`) or output that does not parse: try again at
        // the next tick, the key is not recorded.
        let Some(entries) = parse_porcelain(&output) else {
            return;
        };
        self.post(ctx, entries);
        self.cache.mark_refreshed(key, ctx.now);
    }
}

#[cfg(test)]
mod tests;
