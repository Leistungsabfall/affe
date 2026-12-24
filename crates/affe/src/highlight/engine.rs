//! The incremental highlighter, a pure single-threaded engine over a [`Rope`] (Requirement 42,
//! "Incremental highlighting" of the design). The thread, the channel protocol and the
//! priorities are in [`worker`](super::worker); everything here is deterministic and testable
//! without threads.
//!
//! # State
//!
//! * **Checkpoints**: `(ParseState, HighlightState)` *before* a line, roughly every
//!   [`CHECKPOINT_INTERVAL`] (32) lines, sorted by line. Line 0 always has one. syntect's two
//!   state types are `Clone + PartialEq + Eq` (checked against syntect 5.3.0), which makes both
//!   checkpoints and the early stop below possible.
//!
//!   One caveat, found by the tests: a parser state *inside* a construct that captured regex
//!   groups (a Python `"""` string, a Markdown fence, a shell heredoc) holds an oniguruma
//!   `Region`, whose `PartialEq` compares raw pointers. Such a state is never equal to another
//!   one, not even to its own clone. This only ever *prevents* an early stop (the pass goes on to
//!   the next checkpoint outside such a construct, where equality works again), never causes a
//!   wrong one, so the results stay exact; it costs re-parsing the rest of the construct (and up to
//!   32 lines) after an edit inside a long docstring or fence.
//! * **Dirty points**: a sorted list of line numbers (current numbering). Checkpoints at or
//!   before the *first* dirty point are exact (computed from the current text); checkpoints after
//!   it are *stale*: they were computed before an edit (or not at all) and moved by the line
//!   delta of the edits since, so that they can serve as comparison targets. No dirty points
//!   means everything is exact. A fresh engine has the dirty point 0: only the start of the file
//!   is known.
//! * **Line cache**: the spans of recently requested lines, each flagged *exact* or
//!   *approximate*. Spans are kept only near the viewport (bounded to [`CACHE_LIMIT`] lines),
//!   not for the whole file: the worker re-derives any line from the nearest checkpoint (at most
//!   31 lines of parsing) when asked for it.
//!
//! # Edits
//!
//! [`Engine::update`] takes the text and the [`EditLogEntry`] list since the previous update
//! (`None`, after `EditLogTruncated`, means "start over"). For each entry (`s` = first line,
//! `r`/`i` = line breaks removed/inserted, `d = i - r`):
//!
//! * checkpoints on lines `<= s` stay exact (the state *before* line `s` does not depend on it);
//!   those on `s+1..=s+r` are dropped (their lines no longer exist); those after `s+r` move by `d`
//!   and become stale;
//! * dirty points after `s+r` move by `d`, those in `s+1..=s+r` collapse to `s`; `s` is added;
//! * cached lines from `s` on are dropped.
//!
//! # Re-parsing and the early stop
//!
//! Re-parsing ([`Engine::step`], and the first part of every [`Engine::highlight_range`]) starts
//! at the last exact checkpoint, and after each line looks at the line boundary: a stale
//! checkpoint exactly there is compared with the freshly computed state. **Equal states mean that
//! everything after is unchanged** (the text after is the same and the parser is deterministic),
//! so the checkpoints up to the next dirty point become exact at once and the pass stops, or
//! jumps to the next dirty point. Different states replace the stale checkpoint and the pass
//! goes on. This happens at checkpoint boundaries only, so after a one-char edit about 16 lines
//! are re-parsed on average (at most 32 plus the edited line). A change that really propagates
//! (an opening triple quote, `/*`) re-parses until the states agree again, or to the end.
//!
//! # Jumps and approximation
//!
//! [`Engine::highlight_range`] gives *exact* spans if an exact checkpoint is at most
//! [`APPROX_CONTEXT_LINES`] (200) lines above the range (parsing from it costs no more than the
//! approximation). Otherwise (Ctrl+End on a freshly opened 100 000-line file) it *approximates*:
//! it parses from the nearest checkpoint, even a stale one, if there is one within 200 lines, else
//! from the syntax's initial state 200 lines above the range, and flags the lines approximate. The
//! background [`step`](Engine::step) keeps extending the exact region towards the end of the file;
//! when [`Engine::can_be_exact`] turns true the caller asks again and gets exact lines.
//!
//! # Long lines
//!
//! A line longer than [`MAX_LINE_BYTES`] (16 KiB, terminator included) is **not parsed at all**: it
//! has no spans and the parse state carries on as it was before the line. Parsing a single huge
//! line (minified JSON) would otherwise stall the worker for seconds. The outcome is the same
//! whatever the edit history, so incremental and from-scratch results stay equal.
//!
//! # Plain Text
//!
//! Text with the *Plain Text* syntax is not highlighted at all (no spans, no checkpoints): it
//! keeps the editor's own text colour instead of the theme's.

use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, Instant};

use igel::{EditLogEntry, Rope, Style};
use syntect::highlighting::{HighlightState, Highlighter, RangedHighlightIterator, Theme};
use syntect::parsing::{ParseState, ScopeStack, SyntaxReference, SyntaxSet};

use super::mapping::PLAIN_TEXT;
use super::spans::{LineSpans, Span, StyleTable};
use super::theme::{is_comment, to_igel_style};

/// Distance in lines between checkpoints.
pub const CHECKPOINT_INTERVAL: usize = 32;
/// Lines longer than this many bytes are not highlighted.
pub const MAX_LINE_BYTES: usize = 16 * 1024;
/// How far above a range an approximation starts, and the largest distance from a checkpoint for
/// which an exact parse is preferred.
pub const APPROX_CONTEXT_LINES: usize = 200;
/// Above this many cached lines the cache is trimmed around the last requested range.
const CACHE_LIMIT: usize = 4096;
/// Lines kept above and below the last requested range when the cache is trimmed.
const CACHE_KEEP_MARGIN: usize = 1024;

/// The parser and highlighter state before a line.
#[derive(Clone, PartialEq, Eq)]
struct States {
    parse: ParseState,
    highlight: HighlightState,
}

/// The states before `line`.
struct Checkpoint {
    line: usize,
    /// Boxed so that moving checkpoints around in the vector is cheap.
    states: Box<States>,
}

struct CachedLine {
    spans: LineSpans,
    exact: bool,
}

/// How much work a [`Engine::step`] may do.
#[derive(Debug, Clone, Copy)]
pub struct Budget {
    lines: usize,
    deadline: Option<Instant>,
}

impl Budget {
    /// At most `n` lines.
    pub fn lines(n: usize) -> Budget {
        Budget {
            lines: n,
            deadline: None,
        }
    }

    /// As long as `slice` lasts (at least one line).
    pub fn time(slice: Duration) -> Budget {
        Budget {
            lines: usize::MAX,
            deadline: Some(Instant::now() + slice),
        }
    }

    /// No limit.
    pub fn unlimited() -> Budget {
        Budget::lines(usize::MAX)
    }

    /// Takes the right to parse one more line, if there is any left.
    fn take(&mut self) -> bool {
        if self.lines == 0 || self.deadline.is_some_and(|d| Instant::now() >= d) {
            return false;
        }
        self.lines = self.lines.saturating_sub(1);
        true
    }
}

/// Parses single lines and turns the result into spans.
struct LineHighlighter {
    set: &'static SyntaxSet,
    highlighter: Highlighter<'static>,
    styles: StyleTable,
    /// The text of the line being parsed (reused).
    buf: String,
    empty: LineSpans,
}

impl LineHighlighter {
    /// Parses line `idx` of `rope` (which must exist), advancing `states` past it, and returns
    /// its spans if `want` (an empty vector otherwise: the states advance either way).
    fn line(&mut self, rope: &Rope, idx: usize, states: &mut States, want: bool) -> LineSpans {
        let slice = rope.line(idx);
        if slice.len_bytes() > MAX_LINE_BYTES {
            return Arc::clone(&self.empty);
        }
        self.buf.clear();
        for chunk in slice.chunks() {
            self.buf.push_str(chunk);
        }
        let Ok(ops) = states.parse.parse_line(&self.buf, self.set) else {
            return Arc::clone(&self.empty);
        };
        if !want {
            RangedHighlightIterator::new(&mut states.highlight, &ops, &self.buf, &self.highlighter)
                .for_each(drop);
            return Arc::clone(&self.empty);
        }

        // The comment flag of a piece is that of the scope stack after the operations up to its
        // start; the stack is tracked here (the iterator keeps its own).
        let text_end = self.buf.strip_suffix('\n').map_or(self.buf.len(), str::len);
        let mut stack: ScopeStack = states.highlight.path.clone();
        let mut comment = is_comment(&stack);
        let mut next_op = 0;
        let mut chars = 0usize;
        let mut spans: Vec<Span> = Vec::new();
        for (style, _, range) in
            RangedHighlightIterator::new(&mut states.highlight, &ops, &self.buf, &self.highlighter)
        {
            let mut changed = false;
            while next_op < ops.len() && ops[next_op].0 <= range.start {
                // An error here means a malformed op; the iterator stops at it, too.
                let _ = stack.apply(&ops[next_op].1);
                next_op += 1;
                changed = true;
            }
            if changed {
                comment = is_comment(&stack);
            }
            let end = range.end.min(text_end);
            if range.start >= end {
                continue;
            }
            let text = &self.buf[range.start..end];
            let len = if text.is_ascii() {
                text.len()
            } else {
                text.chars().count()
            };
            let style = self.styles.intern(to_igel_style(style));
            let (start_char, end_char) = (chars, chars + len);
            chars = end_char;
            match spans.last_mut() {
                Some(last)
                    if usize::from(last.end) == start_char
                        && last.style == style
                        && last.is_comment == comment =>
                {
                    last.end = end_char as u16;
                }
                _ => spans.push(Span {
                    start: start_char as u16,
                    end: end_char as u16,
                    style,
                    is_comment: comment,
                }),
            }
        }
        if spans.is_empty() {
            Arc::clone(&self.empty)
        } else {
            Arc::from(spans)
        }
    }
}

/// Spans for a range of lines.
#[derive(Debug, Clone)]
pub struct RangeResult {
    /// The first line of the range (clamped to the document).
    pub first_line: usize,
    /// The spans of each line of the range.
    pub lines: Vec<LineSpans>,
    /// `false` if any line is an approximation.
    pub exact: bool,
}

/// Why a parsing run ended.
enum RunEnd {
    /// At the end of the document.
    Eof,
    /// The budget ran out.
    Budget,
    /// A freshly computed state equals the stale checkpoint there (only reported when the run
    /// has no line limit).
    Converged,
    /// The line limit was reached.
    Limit,
}

/// The incremental highlighter. See the [module documentation](self).
pub struct Engine {
    lh: LineHighlighter,
    syntax: &'static SyntaxReference,
    plain: bool,
    rope: Rope,
    checkpoints: Vec<Checkpoint>,
    dirty: Vec<usize>,
    cache: BTreeMap<usize, CachedLine>,
    lines_parsed: u64,
}

impl Engine {
    /// An engine for `rope` with `syntax` and `theme`. Nothing is parsed yet.
    pub fn new(
        set: &'static SyntaxSet,
        theme: &'static Theme,
        syntax: &'static SyntaxReference,
        rope: Rope,
    ) -> Engine {
        let mut engine = Engine {
            lh: LineHighlighter {
                set,
                highlighter: Highlighter::new(theme),
                styles: StyleTable::default(),
                buf: String::new(),
                empty: Arc::from(Vec::new()),
            },
            syntax,
            plain: syntax.name == PLAIN_TEXT,
            rope,
            checkpoints: Vec::new(),
            dirty: Vec::new(),
            cache: BTreeMap::new(),
            lines_parsed: 0,
        };
        engine.reset();
        engine
    }

    /// The syntax in use.
    pub fn syntax(&self) -> &'static SyntaxReference {
        self.syntax
    }

    /// Switches to `syntax` if it is a different one (identity, not name), forgetting everything
    /// parsed. Returns whether it changed.
    pub fn set_syntax(&mut self, syntax: &'static SyntaxReference) -> bool {
        if std::ptr::eq(self.syntax, syntax) {
            return false;
        }
        self.syntax = syntax;
        self.plain = syntax.name == PLAIN_TEXT;
        self.reset();
        true
    }

    /// Starts over for the current text and syntax: only the start of the file is known.
    fn reset(&mut self) {
        let initial = self.initial_states();
        self.checkpoints.clear();
        self.checkpoints.push(Checkpoint {
            line: 0,
            states: Box::new(initial),
        });
        self.dirty.clear();
        if !self.plain {
            self.dirty.push(0);
        }
        self.cache.clear();
    }

    fn initial_states(&self) -> States {
        States {
            parse: ParseState::new(self.syntax),
            highlight: HighlightState::new(&self.lh.highlighter, ScopeStack::new()),
        }
    }

    /// Moves to the new text `rope`. `edits` are the changes since the text of the previous call,
    /// oldest first; `None` means they are not known and everything is re-parsed lazily.
    pub fn update(&mut self, rope: Rope, edits: Option<&[EditLogEntry]>) {
        self.rope = rope;
        match edits {
            None => self.reset(),
            Some(edits) => {
                for edit in edits {
                    self.apply_edit(edit);
                }
            }
        }
    }

    /// Updates checkpoints, dirty points and the cache for one edit (see the module docs).
    fn apply_edit(&mut self, edit: &EditLogEntry) {
        if self.plain {
            return;
        }
        let s = edit.start_line;
        let r = edit.removed_newlines;
        let delta = edit.inserted_newlines as i64 - r as i64;
        let shift = |line: usize| (line as i64 + delta) as usize;

        let first_dropped = self.checkpoints.partition_point(|c| c.line <= s);
        let first_moved = self.checkpoints.partition_point(|c| c.line <= s + r);
        self.checkpoints.drain(first_dropped..first_moved);
        if delta != 0 {
            for checkpoint in &mut self.checkpoints[first_dropped..] {
                checkpoint.line = shift(checkpoint.line);
            }
        }

        for point in &mut self.dirty {
            if *point > s + r {
                *point = shift(*point);
            } else if *point > s {
                *point = s;
            }
        }
        self.dirty.dedup();
        if let Err(at) = self.dirty.binary_search(&s) {
            self.dirty.insert(at, s);
        }

        // Dropping the cached tail is cheap for the usual one-char edit: `split_off` only moves
        // the entries from `s` on.
        drop(self.cache.split_off(&s));
    }

    /// `true` if some part of the document is not known exactly yet.
    pub fn has_pending(&self) -> bool {
        !self.dirty.is_empty()
    }

    /// The first line from which the checkpoints are stale (`usize::MAX`: none).
    fn frontier(&self) -> usize {
        self.dirty.first().copied().unwrap_or(usize::MAX)
    }

    /// The exact checkpoint to parse from for a range starting at line `first`, if it is within
    /// [`APPROX_CONTEXT_LINES`].
    fn exact_start(&self, first: usize) -> Option<usize> {
        let limit = first.min(self.frontier());
        let index = self.checkpoints.partition_point(|c| c.line <= limit) - 1;
        (first - self.checkpoints[index].line <= APPROX_CONTEXT_LINES).then_some(index)
    }

    /// Whether [`highlight_range`](Self::highlight_range) can give exact spans for a range that
    /// starts at line `first` right now.
    pub fn can_be_exact(&self, first: usize) -> bool {
        self.plain || self.exact_start(first).is_some()
    }

    /// The styles by id, for the spans handed out so far.
    pub fn styles(&mut self) -> Arc<[Style]> {
        self.lh.styles.shared()
    }

    /// The number of lines parsed so far (for tests and benchmarks).
    pub fn lines_parsed(&self) -> u64 {
        self.lines_parsed
    }

    /// The number of lines of the text.
    pub fn line_count(&self) -> usize {
        self.rope.len_lines()
    }

    /// The spans of lines `first..last` (clamped to the document): exact if possible, else
    /// approximate (see the module docs). Lines already in the cache are not parsed again.
    pub fn highlight_range(&mut self, first: usize, last: usize) -> RangeResult {
        let count = self.rope.len_lines();
        let last = last.min(count);
        let first = first.min(last);
        if first == last {
            return RangeResult {
                first_line: first,
                lines: Vec::new(),
                exact: true,
            };
        }
        if self.plain {
            return RangeResult {
                first_line: first,
                lines: vec![Arc::clone(&self.lh.empty); last - first],
                exact: true,
            };
        }

        // The first line without an acceptable cached result.
        let mut missing = first;
        while missing < last {
            let acceptable = self
                .cache
                .get(&missing)
                .is_some_and(|c| c.exact || self.exact_start(missing).is_none());
            if !acceptable {
                break;
            }
            missing += 1;
        }
        if missing < last {
            match self.exact_start(missing) {
                Some(start) => {
                    self.run(start, Some(last), missing..last, &mut Budget::unlimited());
                }
                None => self.approximate(missing, last),
            }
        }
        self.trim_cache(first, last);

        let mut exact = true;
        let lines = (first..last)
            .map(|line| match self.cache.get(&line) {
                Some(cached) => {
                    exact &= cached.exact;
                    Arc::clone(&cached.spans)
                }
                None => {
                    exact = false;
                    Arc::clone(&self.lh.empty)
                }
            })
            .collect();
        RangeResult {
            first_line: first,
            lines,
            exact,
        }
    }

    /// Fills the cache for `first..last` with approximate spans.
    fn approximate(&mut self, first: usize, last: usize) {
        let nearest = self.checkpoints.partition_point(|c| c.line <= first) - 1;
        let (mut line, mut states) =
            if first - self.checkpoints[nearest].line <= APPROX_CONTEXT_LINES {
                // A stale checkpoint: the state it holds is probably still right.
                let cp = &self.checkpoints[nearest];
                (cp.line, (*cp.states).clone())
            } else {
                (
                    first.saturating_sub(APPROX_CONTEXT_LINES),
                    self.initial_states(),
                )
            };
        while line < last {
            let want = line >= first;
            let spans = self.lh.line(&self.rope, line, &mut states, want);
            self.lines_parsed += 1;
            if want {
                self.cache.insert(
                    line,
                    CachedLine {
                        spans,
                        exact: false,
                    },
                );
            }
            line += 1;
        }
    }

    fn trim_cache(&mut self, first: usize, last: usize) {
        if self.cache.len() <= CACHE_LIMIT {
            return;
        }
        let keep = first.saturating_sub(CACHE_KEEP_MARGIN)..last + CACHE_KEEP_MARGIN;
        self.cache.retain(|line, _| keep.contains(line));
    }

    /// Extends the exact region: parses from the last exact checkpoint until the states agree with
    /// the stale ones again (early stop), the end of the document, or the budget. Returns whether
    /// work remains.
    pub fn step(&mut self, mut budget: Budget) -> bool {
        loop {
            if self.plain || self.dirty.is_empty() {
                return false;
            }
            let start = self
                .checkpoints
                .partition_point(|c| c.line <= self.frontier())
                - 1;
            match self.run(start, None, 0..0, &mut budget) {
                RunEnd::Converged => {}
                RunEnd::Budget => return true,
                RunEnd::Eof | RunEnd::Limit => return false,
            }
        }
    }

    /// Parses from the checkpoint with index `start`, maintaining the checkpoints. Lines in
    /// `collect` are cached as exact spans; with `until`, stops before that line.
    fn run(
        &mut self,
        start: usize,
        until: Option<usize>,
        collect: Range<usize>,
        budget: &mut Budget,
    ) -> RunEnd {
        let count = self.rope.len_lines();
        let mut states = (*self.checkpoints[start].states).clone();
        let mut line = self.checkpoints[start].line;
        let mut last_checkpoint = line;
        loop {
            if line >= count {
                self.dirty.clear();
                self.checkpoints.retain(|c| c.line < count);
                return RunEnd::Eof;
            }
            if until.is_some_and(|limit| line >= limit) {
                return RunEnd::Limit;
            }
            if !budget.take() {
                self.force_checkpoint(line, &states);
                return RunEnd::Budget;
            }
            let want = collect.contains(&line);
            let spans = self.lh.line(&self.rope, line, &mut states, want);
            self.lines_parsed += 1;
            if want {
                self.cache.insert(line, CachedLine { spans, exact: true });
            }
            line += 1;
            if self.boundary(line, &states, &mut last_checkpoint) && until.is_none() {
                return RunEnd::Converged;
            }
        }
    }

    /// Bookkeeping at the boundary before line `n`, where `states` (exact) is the state: keeps
    /// checkpoints spaced, replaces stale ones, and detects convergence (returns `true`).
    fn boundary(&mut self, n: usize, states: &States, last_checkpoint: &mut usize) -> bool {
        if n >= self.rope.len_lines() {
            return false;
        }
        let frontier = self.frontier();
        let found = self.checkpoints.binary_search_by_key(&n, |c| c.line);
        if n <= frontier {
            // Inside the exact region: existing checkpoints are right; keep the spacing.
            match found {
                Ok(_) => *last_checkpoint = n,
                Err(at) if n - *last_checkpoint >= CHECKPOINT_INTERVAL => {
                    self.insert_checkpoint(at, n, states);
                    *last_checkpoint = n;
                }
                Err(_) => {}
            }
            return false;
        }
        match found {
            Ok(at) => {
                if *self.checkpoints[at].states == *states {
                    // The early stop: from here on nothing changed, up to the next dirty point.
                    self.dirty.retain(|&d| d >= n);
                    *last_checkpoint = n;
                    return true;
                }
                *self.checkpoints[at].states = states.clone();
                self.advance_frontier(n);
                *last_checkpoint = n;
            }
            Err(at) if n - *last_checkpoint >= CHECKPOINT_INTERVAL => {
                self.insert_checkpoint(at, n, states);
                self.advance_frontier(n);
                *last_checkpoint = n;
            }
            Err(_) => {}
        }
        false
    }

    fn insert_checkpoint(&mut self, at: usize, line: usize, states: &States) {
        self.checkpoints.insert(
            at,
            Checkpoint {
                line,
                states: Box::new(states.clone()),
            },
        );
    }

    /// Records that the checkpoints up to `line` are exact.
    fn advance_frontier(&mut self, line: usize) {
        self.dirty.retain(|&d| d > line);
        self.dirty.insert(0, line);
    }

    /// Makes sure the exact `states` before `line` are stored, to resume from there.
    fn force_checkpoint(&mut self, line: usize, states: &States) {
        if line >= self.rope.len_lines() {
            return;
        }
        let beyond = line > self.frontier();
        match self.checkpoints.binary_search_by_key(&line, |c| c.line) {
            Ok(at) => {
                if beyond {
                    *self.checkpoints[at].states = states.clone();
                }
            }
            Err(at) => self.insert_checkpoint(at, line, states),
        }
        if beyond {
            self.advance_frontier(line);
        }
    }
}

#[cfg(test)]
mod tests;
