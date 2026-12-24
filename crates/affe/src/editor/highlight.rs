//! The editor's side of the highlighter: what it shows while the worker computes, how replies
//! are merged, and when requests are sent.
//!
//! # What is shown (the stale-span rule)
//!
//! Text is always drawn at once, with whatever spans the [`HighlightCache`] has for each line (the
//! editor's default style where it has none). The cache is a window of recent results, one
//! [`LineSpans`] per line, and it is kept in step with the buffer *by the UI thread itself*, in
//! O(window) per edit, without waiting for the worker:
//!
//! * an edit inside one line moves the spans of that line with the text: they stretch over typed
//!   chars (which take the colour of the char before them), shrink over deleted ones and shift
//!   after them ([`spans::adjust_for_edit`]);
//! * an edit that adds or removes line breaks keeps the spans of the lines before it, keeps the
//!   part of the edited line before the edit, moves the spans of the lines after it by the line
//!   delta (and the tail of a split line to its new line, assuming a plain Enter), and leaves
//!   the new lines uncoloured;
//! * everything else (the colours of lines after the edit, which may be wrong if the edit changed
//!   the parser state, say by opening a string) stays as it was until the worker's reply replaces
//!   the window.
//!
//! So typing never makes text flash back to the default colour; at worst a line is shown with
//! slightly out-of-date colours for a few milliseconds.
//!
//! # Replies
//!
//! A reply replaces the whole window. It is accepted if it is not older than the last accepted
//! one, ordered by `(epoch, revision)`: a newer syntax beats everything and a newer text beats an
//! older one. Replies to the same text are *not* ranked: they come from one worker over one
//! ordered channel, so a later one is the better one (an exact result follows the approximation
//! it improves, and a reply for another viewport is never "worse" than the previous one just
//! because it is approximate). If the buffer has changed since the revision of the reply, the
//! edits since are applied to the reply's lines like to the cache; if the edit log no longer
//! reaches back that far, the reply is dropped.
//!
//! # Requests
//!
//! After each frame the view sends the worker the text and the visible lines (plus
//! [`OVERSCAN`] lines on each side so that scrolling by a few lines needs no new result), but
//! only if the revision or the viewport changed: at most one update per frame, and none for the
//! redraw a reply causes. Sending is O(1) plus the edits since the last update: a rope clone and
//! a channel send. The syntax is detected on load, on save, when the path changes and when an
//! edit touches the first line and changes it ([`Redetector`]).

use std::collections::BTreeMap;
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

use igel::{EditLogEntry, Style, TextBuffer};

use crate::highlight::detect::{DetectRequest, Redetector, Trigger};
use crate::highlight::spans::{self, LineSpans};
use crate::highlight::worker::{HighlightClient, HighlightReply, Request, UpdateRequest};

/// Lines requested above and below the visible ones.
pub const OVERSCAN: usize = 20;

/// A window of highlighted lines in the numbering of the current buffer revision.
#[derive(Debug, Default)]
pub struct HighlightCache {
    lines: BTreeMap<usize, LineSpans>,
    styles: Arc<[Style]>,
    /// `(epoch, revision)` of the last accepted reply.
    key: (u64, u64),
    /// Replies for revisions below this are refused (see [`HighlightCache::reset`]).
    floor: u64,
}

impl HighlightCache {
    /// The spans of `line`, if known.
    pub fn line(&self, line: usize) -> Option<&LineSpans> {
        self.lines.get(&line)
    }

    /// The style with id `id`.
    pub fn style(&self, id: u16) -> Option<Style> {
        self.styles.get(usize::from(id)).copied()
    }

    /// Forgets all lines.
    pub fn clear(&mut self) {
        self.lines.clear();
    }

    /// Forgets all lines and refuses replies for revisions before `revision` from now on: the
    /// text was replaced, and edits since an older revision cannot be applied to its spans.
    pub fn reset(&mut self, revision: u64) {
        self.lines.clear();
        self.floor = revision;
    }

    /// `true` if no line is known.
    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// Replaces the window by the lines of `reply`, moved from the reply's revision to the
    /// current one by `edits_since_reply` (the edits after `reply.revision`). Returns whether the
    /// reply was accepted.
    pub fn merge(&mut self, reply: HighlightReply, edits_since_reply: &[EditLogEntry]) -> bool {
        let key = (reply.epoch, reply.revision);
        if key < self.key || reply.revision < self.floor {
            return false;
        }
        self.key = key;
        self.styles = reply.styles;
        self.lines = reply
            .lines
            .into_iter()
            .enumerate()
            .map(|(i, spans)| (reply.first_line + i, spans))
            .collect();
        self.apply_edits(edits_since_reply);
        true
    }

    /// Keeps the window in step with the buffer (see the module docs).
    pub fn apply_edits(&mut self, edits: &[EditLogEntry]) {
        for edit in edits {
            self.apply_edit(edit);
        }
    }

    fn apply_edit(&mut self, edit: &EditLogEntry) {
        let line = edit.start_line;
        if edit.removed_newlines == 0 && edit.inserted_newlines == 0 {
            if let Some(spans) = self.lines.get_mut(&line) {
                *spans = spans::adjust_for_edit(
                    spans,
                    edit.start_col,
                    edit.removed_chars,
                    edit.inserted_chars,
                )
                .into();
            }
            return;
        }

        let removed = edit.removed_newlines;
        let inserted = edit.inserted_newlines;
        let col = edit.start_col;
        let old = self.lines.remove(&line);
        let old_last = self.lines.get(&(line + removed)).cloned();
        // Lines after the removed ones move by the line delta; the removed ones are gone.
        let after = self.lines.split_off(&(line + removed + 1));
        self.lines.retain(|&k, _| k < line);
        let delta = inserted as i64 - removed as i64;
        for (k, spans) in after {
            self.lines.insert((k as i64 + delta) as usize, spans);
        }

        // What remains of the edited line before the edit.
        if let Some(old) = &old {
            let before = spans::prefix(old, col);
            if !before.is_empty() {
                self.lines.insert(line, before.into());
            }
        }
        // Where the text after the edit ends up is a guess from what the log says (it does not
        // have the inserted text): at the start of a line, whole lines were pasted or deleted,
        // so the old text keeps its columns; elsewhere, one line break is a plain Enter, and the
        // chars after the break are the new line's indentation. Anything else stays uncoloured
        // until the worker answers.
        if removed == 0 {
            let indent = if col == 0 {
                Some(0)
            } else if inserted == 1 && edit.inserted_chars > 0 {
                Some(edit.inserted_chars - 1)
            } else {
                None
            };
            if let (Some(old), Some(indent)) = (&old, indent) {
                let tail = spans::tail(old, col + edit.removed_chars, indent);
                if !tail.is_empty() {
                    self.lines.insert(line + inserted, tail.into());
                }
            }
        } else if inserted == 0 && col == 0 && edit.inserted_chars == 0 {
            // Whole lines deleted: the line after them takes their place.
            if let Some(last) = old_last {
                self.lines.insert(line, last);
            }
        }
    }
}

/// The highlighting of one editor: the connection to the worker, the cache, and the bookkeeping
/// of what was sent. Without a client (tests, `--print`) it does nothing and the editor shows
/// plain text.
#[derive(Default)]
pub struct HighlightView {
    client: Option<HighlightClient>,
    cache: HighlightCache,
    redetector: Redetector,
    /// The buffer revision the cache is in step with.
    synced_revision: u64,
    /// The revision and viewport of the last update sent.
    sent: Option<(u64, Range<usize>)>,
    /// Detection requested by load or save, not sent yet.
    pending: Option<Trigger>,
    /// An edit since the last frame touched the first line.
    first_line_edited: bool,
}

impl HighlightView {
    /// Connects to the worker. The next frame detects the syntax and sends the text.
    pub fn attach(&mut self, client: HighlightClient, buffer: &TextBuffer) {
        self.client = Some(client);
        self.cache = HighlightCache::default();
        self.synced_revision = buffer.revision();
        self.sent = None;
        self.pending = Some(Trigger::Load);
    }

    /// The whole text was replaced (reloaded from disk): forget the spans, send the worker the
    /// text again in full with the next frame, and detect the syntax again.
    pub fn reset(&mut self, buffer: &TextBuffer) {
        self.cache.reset(buffer.revision());
        self.synced_revision = buffer.revision();
        self.sent = None;
        self.first_line_edited = false;
        self.on_saved();
    }

    /// The file was saved or re-read: detect the syntax again.
    pub fn on_saved(&mut self) {
        if self.client.is_some() {
            self.pending = Some(Trigger::Save);
        }
    }

    /// The spans of `line` for drawing.
    pub fn spans(&self, line: usize) -> Option<&LineSpans> {
        self.cache.line(line)
    }

    /// The style with id `id`.
    pub fn style(&self, id: u16) -> Option<Style> {
        self.cache.style(id)
    }

    /// Brings the cache in step with `buffer`; call before drawing.
    pub fn sync(&mut self, buffer: &TextBuffer) {
        if self.client.is_none() || self.synced_revision == buffer.revision() {
            return;
        }
        match buffer.edits_since(self.synced_revision) {
            Ok(edits) => {
                self.first_line_edited |= edits.iter().any(|e| e.start_line == 0);
                self.cache.apply_edits(&edits);
            }
            Err(_) => {
                self.cache.clear();
                self.first_line_edited = true;
            }
        }
        self.synced_revision = buffer.revision();
    }

    /// Sends what the worker needs for the frame just drawn, whose visible logical lines were
    /// `visible`. `path` is the path of the file.
    pub fn after_draw(&mut self, buffer: &TextBuffer, path: &Path, visible: Range<usize>) {
        let Some(client) = &self.client else { return };

        let trigger = self.pending.take().or_else(|| {
            (self.first_line_edited || self.redetector.path_changed(path))
                .then_some(Trigger::Change)
        });
        self.first_line_edited = false;
        if let Some(trigger) = trigger {
            let first_line = buffer.line(0).unwrap_or_default();
            if self.redetector.needs_detection(path, &first_line, trigger) {
                client.send(Request::Detect(DetectRequest {
                    path: path.to_string_lossy().into_owned(),
                    first_line,
                    // The INI check of the Yocto rule scans the text: load and save only.
                    scan: matches!(trigger, Trigger::Load | Trigger::Save)
                        .then(|| buffer.rope().clone()),
                }));
            }
        }

        let viewport = visible.start.saturating_sub(OVERSCAN)..visible.end + OVERSCAN;
        let revision = buffer.revision();
        let previous = self.sent.as_ref();
        if previous.is_some_and(|(rev, view)| *rev == revision && *view == viewport) {
            return;
        }
        let edits = previous.and_then(|(rev, _)| buffer.edits_since(*rev).ok());
        client.send(Request::Update(Box::new(UpdateRequest {
            revision,
            rope: buffer.rope().clone(),
            edits,
            viewport: viewport.clone(),
        })));
        self.sent = Some((revision, viewport));
    }

    /// Merges a reply of the worker. Returns whether the screen needs to be redrawn.
    pub fn merge(&mut self, reply: HighlightReply, buffer: &TextBuffer) -> bool {
        if self.client.is_none() {
            return false;
        }
        // Edits not seen by `sync` yet must not slip past it (the first-line check).
        self.sync(buffer);
        let Ok(edits) = buffer.edits_since(reply.revision) else {
            return false;
        };
        if !self.cache.merge(reply, &edits) {
            return false;
        }
        self.synced_revision = buffer.revision();
        true
    }
}

#[cfg(test)]
mod tests;
