//! The git state fingerprint and its cache (`get_git_state_fingerprint` and `GitStateCache` of
//! `149165e:src/util/git_helper.py`).
//!
//! `git` is slow, so the background task only runs it when something it depends on may have
//! changed. [`fingerprint`] looks at the disk, without a subprocess:
//!
//! - the file and the directory of git: the content of `HEAD` and of the ref it points to, the last
//!   20 bytes of the index (its checksum over the whole content), and
//! - the stat signature (mtime, ctime, size, inode) of the file itself, the index, `logs/HEAD`,
//!   `packed-refs`, `config`, `info/exclude`, `.mailmap` and every `.gitignore` from the directory
//!   of the file up to the git directory.
//!
//! In a worktree or a submodule `.git` is a *file* (`gitdir: <path>`); the metadata is then in the
//! directory it names, and shared things (refs, config, `packed-refs`) are in the directory its
//! `commondir` file names.
//!
//! [`GitStateCache`] remembers the fingerprint of the last refresh. Unwatched state (say a global
//! excludes file) can change without the fingerprint noticing, so the cache also asks for a
//! refresh every [`FULL_REFRESH_INTERVAL`].

use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Even if no watched state changed, refresh after this interval.
pub const FULL_REFRESH_INTERVAL: Duration = Duration::from_secs(10);

/// `(mtime, ctime, size, inode)` of a file, `None` if it cannot be stat'ed.
pub type StatSignature = Option<(i128, i128, u64, u64)>;

/// What the git related state of a file looked like on disk. Two equal values mean "git would say
/// the same".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fingerprint {
    file_path: PathBuf,
    git_dir: PathBuf,
    head: Option<String>,
    head_ref: Option<String>,
    index_checksum: Option<Vec<u8>>,
    stats: Vec<StatSignature>,
}

fn stat_signature(path: &Path) -> StatSignature {
    let meta = fs::metadata(path).ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let nanos = |sec: i64, nsec: i64| i128::from(sec) * 1_000_000_000 + i128::from(nsec);
        Some((
            nanos(meta.mtime(), meta.mtime_nsec()),
            nanos(meta.ctime(), meta.ctime_nsec()),
            meta.len(),
            meta.ino(),
        ))
    }
    #[cfg(not(unix))]
    {
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos() as i128);
        Some((mtime, 0, meta.len(), 0))
    }
}

/// The content of a text file with surrounding white space removed; `None` if it cannot be read
/// or is not UTF-8 (`_read_text`).
fn read_text(path: &Path) -> Option<String> {
    let bytes = fs::read(path).ok()?;
    Some(String::from_utf8(bytes).ok()?.trim().to_owned())
}

/// The last 20 bytes of the file (`_read_index_checksum`); `None` if it is shorter or unreadable.
fn read_index_checksum(path: &Path) -> Option<Vec<u8>> {
    let mut file = fs::File::open(path).ok()?;
    file.seek(SeekFrom::End(-20)).ok()?;
    let mut checksum = Vec::with_capacity(20);
    file.read_to_end(&mut checksum).ok()?;
    Some(checksum)
}

/// `(metadata dir, common dir)` of the repository at `git_dir` (`_get_git_metadata_dirs`).
pub fn metadata_dirs(git_dir: &Path) -> (PathBuf, PathBuf) {
    let dot_git = git_dir.join(".git");
    let mut metadata_dir = dot_git.clone();
    if !dot_git.is_dir() {
        let content = read_text(&dot_git).unwrap_or_default();
        if let Some(target) = content.strip_prefix("gitdir:") {
            // `os.path.join`: an absolute target replaces the base, which `join` does as well.
            metadata_dir = git_dir.join(target.trim());
        }
    }
    let mut common_dir = metadata_dir.clone();
    if let Some(content) = read_text(&metadata_dir.join("commondir"))
        && !content.is_empty()
    {
        common_dir = metadata_dir.join(content);
    }
    (metadata_dir, common_dir)
}

/// The fingerprint of the git state of `file_path` (its real path) in the repository `git_dir`.
pub fn fingerprint(file_path: &Path, git_dir: &Path) -> Fingerprint {
    let (metadata_dir, common_dir) = metadata_dirs(git_dir);
    let head = read_text(&metadata_dir.join("HEAD"));
    let head_ref = head
        .as_deref()
        .and_then(|head| head.strip_prefix("ref:"))
        .and_then(|target| read_text(&common_dir.join(target.trim())));
    let index = metadata_dir.join("index");
    let index_checksum = read_index_checksum(&index);
    let mut paths = vec![
        file_path.to_path_buf(),
        index,
        metadata_dir.join("logs").join("HEAD"),
        common_dir.join("packed-refs"),
        common_dir.join("config"),
        common_dir.join("info").join("exclude"),
        git_dir.join(".mailmap"),
    ];
    // The `.gitignore` of every directory from the file's up to the git directory.
    let mut directory = file_path.parent();
    while let Some(dir) = directory {
        paths.push(dir.join(".gitignore"));
        if dir == git_dir {
            break;
        }
        directory = dir.parent();
    }
    Fingerprint {
        file_path: file_path.to_path_buf(),
        git_dir: git_dir.to_path_buf(),
        head,
        head_ref,
        index_checksum,
        stats: paths.iter().map(|path| stat_signature(path)).collect(),
    }
}

/// Remembers the fingerprint of the last refresh, so that expensive `git` calls are skipped while
/// nothing relevant changed. The time is passed in (the worker's tick time), so tests need not
/// sleep.
///
/// The key is the [`Fingerprint`] for the git info task; the blame task uses its own key type
/// (the fingerprint together with whether blame is active).
#[derive(Debug)]
pub struct GitStateCache<K = Fingerprint> {
    key: Option<K>,
    last_refresh: Option<Instant>,
}

impl<K> Default for GitStateCache<K> {
    fn default() -> Self {
        GitStateCache {
            key: None,
            last_refresh: None,
        }
    }
}

impl<K: PartialEq> GitStateCache<K> {
    /// An empty cache: the first refresh is always needed.
    pub fn new() -> GitStateCache<K> {
        GitStateCache::default()
    }

    /// Whether the git state must be queried again: the fingerprint is not the one of the last
    /// refresh, there was none, or [`FULL_REFRESH_INTERVAL`] passed since it.
    pub fn is_refresh_needed(&self, key: &K, now: Instant) -> bool {
        self.key.as_ref() != Some(key)
            || self
                .last_refresh
                .is_none_or(|last| now.saturating_duration_since(last) >= FULL_REFRESH_INTERVAL)
    }

    /// Records that the state was queried at `now` with the fingerprint `key`.
    pub fn mark_refreshed(&mut self, key: K, now: Instant) {
        self.key = Some(key);
        self.last_refresh = Some(now);
    }

    /// Forgets the last refresh.
    pub fn reset(&mut self) {
        *self = GitStateCache::default();
    }
}
