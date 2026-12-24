//! The check for external changes of the open file (Requirement 38, 35.2; the Python task
//! `check_for_external_changes`).
//!
//! Every tick [`ExternalChanges::run`]:
//!
//! 1. does nothing while a save is in progress, or while the editor does not have the focus (a
//!    dialog, the menu or a toolbar field has it, the Python `is_text_field_focused`). The
//!    external-change dialog itself takes the focus, so no second dialog opens while one is shown;
//! 2. stats the file ([`Signature`]: mtime, ctime, size, inode) **before** reading it, so a
//!    modification during the read shows up as a changed signature next time;
//! 3. reads the file only if the signature changed since the last read, or [`FULL_CHECK_INTERVAL`]
//!    (10 s) passed since then (coarse timestamps can hide a modification), or it was never read;
//! 4. skips the tick if the read fails (a decode error cannot happen, Latin-1 accepts every byte;
//!    an I/O error is skipped as well, where Python's thread would have died of the exception) or
//!    if a save started or finished meanwhile (the text on disk may be half-written, or older than
//!    the saved text);
//! 5. compares the text on disk with the saved text. Equal: nothing happened (this is also what
//!    affe's own save looks like). Different: posts [`AppEvent::ExternalChange`].
//!
//! The UI does the rest ([`crate::app`]): the saved text becomes the text on disk (so the unsaved
//! marker is computed against the new disk state), and if the editor text also differs from the
//! disk, the "File content of '…' has changed" dialog opens.
//!
//! A missing file reads as the empty text, like the Python `read_file`: a file deleted behind
//! affe's back is reported as a change to the empty text.
//!
//! The text on disk is normalized like the file at start-up (LF line endings), so it can be
//! compared with the saved text.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use igel::Rope;

use super::{Task, TaskContext};
use crate::app::AppEvent;
use crate::file;

/// A modification can leave the signature unchanged (coarse timestamps). Re-read the file after
/// this interval in any case.
pub const FULL_CHECK_INTERVAL: Duration = Duration::from_secs(10);

/// The result of a stat: what [`ExternalChanges`] compares to see whether the file changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Signature {
    mtime: (i64, i64),
    ctime: (i64, i64),
    size: u64,
    inode: u64,
}

impl Signature {
    /// The signature of `path`, or `None` if it cannot be stat'ed (missing, no permission).
    pub fn of(path: &Path) -> Option<Signature> {
        fs::metadata(path)
            .ok()
            .map(|m| Signature::from_metadata(&m))
    }

    #[cfg(unix)]
    fn from_metadata(m: &fs::Metadata) -> Signature {
        use std::os::unix::fs::MetadataExt;
        Signature {
            mtime: (m.mtime(), m.mtime_nsec()),
            ctime: (m.ctime(), m.ctime_nsec()),
            size: m.size(),
            inode: m.ino(),
        }
    }

    #[cfg(not(unix))]
    fn from_metadata(m: &fs::Metadata) -> Signature {
        let since_epoch = |t: io::Result<std::time::SystemTime>| {
            t.ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or((0, 0), |d| {
                    (d.as_secs() as i64, i64::from(d.subsec_nanos()))
                })
        };
        Signature {
            mtime: since_epoch(m.modified()),
            ctime: since_epoch(m.created()),
            size: m.len(),
            inode: 0,
        }
    }
}

/// What the worker tells the UI: the file on disk differs from the saved text.
#[derive(Debug, Clone)]
pub struct ExternalChange {
    /// The generation of the saved text this was computed against (see
    /// [`Shared::generation`](super::Shared::generation)); the UI drops the event if it is no
    /// longer the current one.
    pub generation: u64,
    /// The text on disk, LF-normalized.
    pub disk: Rope,
}

/// Reads the file; replaceable so tests can observe and interfere with the reads.
type Reader = Box<dyn FnMut(&Path) -> io::Result<String> + Send>;

/// The task of this module; see the module docs. It owns the stat cache.
pub struct ExternalChanges {
    path: PathBuf,
    /// The signature seen by the last successful read.
    signature: Option<Signature>,
    last_read: Option<Instant>,
    read: Reader,
}

impl ExternalChanges {
    /// A check of `path` that has not read it yet (its first run reads the file).
    pub fn new(path: PathBuf) -> ExternalChanges {
        ExternalChanges::with_reader(path, Box::new(file::read_file))
    }

    /// A check that knows the file as it was when `signature` was taken (before the editor read
    /// it) at `now`: the first run reads the file only if the signature changed since.
    pub fn starting_at(path: PathBuf, signature: Option<Signature>, now: Instant) -> Self {
        let mut check = ExternalChanges::new(path);
        check.signature = signature;
        check.last_read = Some(now);
        check
    }

    /// [`new`](Self::new) with another way to read the file.
    pub fn with_reader(path: PathBuf, read: Reader) -> ExternalChanges {
        ExternalChanges {
            path,
            signature: None,
            last_read: None,
            read,
        }
    }

    /// `is_read_needed`.
    fn read_needed(&self, signature: Option<Signature>, now: Instant) -> bool {
        match self.last_read {
            None => true,
            Some(last) => {
                signature != self.signature
                    || now.saturating_duration_since(last) >= FULL_CHECK_INTERVAL
            }
        }
    }
}

impl Task for ExternalChanges {
    fn run(&mut self, ctx: &TaskContext<'_>) {
        let snapshot = ctx.shared.snapshot();
        if snapshot.save_in_progress || !snapshot.editor_focused {
            return;
        }
        // Stat before reading: a modification while reading is seen as a change next time.
        let signature = Signature::of(&self.path);
        if !self.read_needed(signature, ctx.now) {
            return; // the file on disk is unchanged
        }
        let Ok(text) = (self.read)(&self.path) else {
            return;
        };
        // The saved text may have been set while reading (a save started or even finished): the
        // text read is of unknown age then. Nothing is remembered, so the next tick reads again.
        if ctx.shared.save_in_progress() || ctx.shared.generation() != snapshot.generation {
            return;
        }
        self.signature = signature;
        self.last_read = Some(ctx.now);

        let disk = Rope::from_str(&text);
        if disk == snapshot.saved {
            return;
        }
        ctx.post(AppEvent::ExternalChange(ExternalChange {
            generation: snapshot.generation,
            disk,
        }));
    }
}

#[cfg(test)]
mod tests;
