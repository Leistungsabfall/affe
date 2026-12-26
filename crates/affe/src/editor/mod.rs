//! The editor widget: a [`TextBuffer`] shown with soft wrap, plus the file it belongs to.
//!
//! - [`view`]: soft-wrap layout and viewport arithmetic (no widget code, unit-tested directly).
//! - [`margins`]: the margins (git blame, line numbers, scrollbar, git minimap) and the ordered
//!   margin lists.
//! - [`commands`]: the key handling: maps keys to the commands below (and undo/redo).
//! - [`clipboard`]: Ctrl+C, Ctrl+X, Ctrl+V and the bracketed paste.
//! - [`mouse`]: clicks, drags, double clicks and the accelerated wheel.
//! - [`navigation`]: cursor and selection movement (arrows, Shift+arrows, word jumps, Home/End,
//!   select all, select word).
//! - [`pairs`]: typing with auto-pairing of brackets and quotes.
//! - [`indent`]: Enter, Ctrl+N, Tab, Shift+Tab, Backspace, Delete and (un)indenting selections.
//! - [`lines`]: moving lines with Ctrl+Up/Down.
//! - [`case`]: Ctrl+T case toggle.
//! - [`comment`]: Ctrl+K / Ctrl+/ comment toggle and the comment marker table.
//! - [`overlays`]: the display overlays (word under cursor, whitespace and tab glyphs, matching
//!   brackets, TODO comments, selection) computed per visible line.
//! - [`highlight`]: the cache of highlighted lines, its upkeep while typing, and the requests to the
//!   highlighter worker.
//! - [`search`]: the editor side of find and replace: the commands of [`crate::find`] on this buffer
//!   and the query to highlight.
//! - [`crate::completion`]: Ctrl+Space word completion; the editor owns its state and routes the keys
//!   (see [`commands`]).
//! - [`save`]: the text rewrite before saving; the app gives it the git-aware rules of
//!   [`crate::git`].
//!
//! # Unsaved changes
//!
//! Python decides "unsaved" by comparing the whole text with `saved_text`. [`EditorView`] keeps
//! the same semantics (typing a character and deleting it again, or undoing back to the saved
//! text, is *not* unsaved) without copying text: it remembers the saved [`Rope`] (an O(1) clone
//! that shares its chunks) and the buffer revision at that moment. `is_unsaved` is `false` at once
//! when the revision is the saved one, and otherwise compares the ropes (length first) once per
//! revision (the answer is cached), so the status bar can ask on every frame.
//!
//! # Rendering
//!
//! Only the visible rows are laid out and drawn. The text area is the widget area minus the
//! [`view::Margins`] of the [`MarginSet`] (git blame, line numbers and the 2-column git prefix on the
//! left, the scrollbar and the git minimap on the right): wrapping, scrolling, page movement and the
//! terminal cursor all use its reduced width. The margins and the prefix are drawn after the
//! text, from the rows it displayed.
//!
//! # Git
//!
//! The editor keeps the [`GitState`] the background task sent (branch, dirty flag, diff marks, see
//! [`crate::git`]) and, so that the task can diff the unsaved text, publishes the text to the
//! worker after every frame in which the buffer revision changed ([`EditorView::publish_text`]: a
//! rope clone, O(1)). Marks that arrive for an older revision are moved along with the edits since
//! ([`EditorView::apply_git`]). The terminal cursor is the cell of the buffer cursor. The style of a cell is the editor's base style, then the syntax colour, then the style
//! classes of the [`overlays`] (the selection's `reverse` among them) merged in the order of the
//! Python processors; see the module docs of [`overlays`].

pub mod case;
mod clipboard;
mod commands;
pub mod comment;
pub mod highlight;
pub mod indent;
pub mod lines;
pub mod margins;
mod mouse;
pub mod navigation;
pub mod overlays;
pub mod pairs;
pub mod save;
mod search;
#[cfg(test)]
mod tests;
mod text_helper;
pub mod view;

pub use commands::EditorCommand;

use std::cell::Cell;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use igel::style::Style;
use igel::widgets::scrollbar::Thumb;
use igel::{Buffer, EventCtx, EventResult, InputEvent, Rect, RenderCtx, Rope, TextBuffer, Widget};

use crate::background::Shared;
use crate::clipboard::SharedClipboard;
use crate::completion::{Completer, Popup};
use crate::file;
use crate::git::{BlameEntry, GitSaveRules, GitSnapshot, GitState};
use margins::{BlameInfo, BlameState, MarginInfo, MarginSet};
use save::SaveRules;
use view::{CursorLine, LineLayout, ScreenRow, Scroll, scroll_to_cursor};

/// The editor: buffer, file path, saved state and viewport.
pub struct EditorView {
    buffer: TextBuffer,
    path: PathBuf,
    /// The text as last read from / written to disk, and the buffer revision it corresponds to.
    saved: Rope,
    saved_revision: u64,
    /// `(revision, unsaved)` of the last comparison.
    unsaved_cache: Cell<Option<(u64, bool)>>,
    scroll: Scroll,
    margins: MarginSet,
    /// The text area of the last render (for page movement); empty before the first render.
    text_area: Rect,
    /// The cursor cell relative to the widget area, from the last render.
    cursor_cell: Option<(u16, u16)>,
    /// Where the completion popup is anchored (see [`Completer::menu_anchor`]), like
    /// `cursor_cell`; `None` without a popup or when that cell is off-screen.
    menu_cell: Option<(u16, u16)>,
    /// The rows drawn in the text area by the last render, top to bottom (for the mouse).
    screen_rows: Vec<ScreenRow>,
    /// The scrollbar column and its button in the last render (for dragging it); `None` if no
    /// scrollbar was drawn.
    scrollbar: Option<(Rect, Thumb)>,
    mouse: mouse::MouseState,
    /// Where Ctrl+C, Ctrl+X and Ctrl+V go (shared with the toolbars' text inputs).
    clipboard: SharedClipboard,
    /// The syntax highlighting (inactive until [`EditorView::attach_highlighter`]).
    highlight: highlight::HighlightView,
    /// The cached document-wide overlay results (word under the cursor, matching brackets).
    overlay_cache: overlays::OverlayCache,
    /// The glyph of a replaced space (see [`overlays::space_glyph`]).
    space_glyph: char,
    /// The cached search results of the find toolbar and the query to highlight (see
    /// [`search`]).
    find: search::FindState,
    /// The word completion (Ctrl+Space), see [`crate::completion`].
    completion: Completer,
    /// What the background worker is told about the saved text (see [`crate::background`]);
    /// `None` without a worker (tests, `--print`).
    shared: Option<Arc<Shared>>,
    /// The revision of the text last published to the worker.
    published_revision: Option<u64>,
    /// What the git task found out (branch, dirty flag, diff marks).
    git: GitState,
    /// Git blame mode and the data of its margin.
    blame: BlameState,
}

impl EditorView {
    /// An editor showing `text` (already normalized to LF) for the file at `path`, using
    /// `clipboard` for cut, copy and paste.
    pub fn new(
        path: impl Into<PathBuf>,
        text: &str,
        read_only: bool,
        clipboard: SharedClipboard,
    ) -> EditorView {
        let buffer = TextBuffer::with_read_only(text, read_only);
        EditorView {
            saved: buffer.rope().clone(),
            saved_revision: buffer.revision(),
            buffer,
            path: path.into(),
            unsaved_cache: Cell::new(None),
            scroll: Scroll::default(),
            margins: MarginSet::standard(),
            text_area: Rect::default(),
            cursor_cell: None,
            menu_cell: None,
            screen_rows: Vec::new(),
            scrollbar: None,
            mouse: mouse::MouseState::default(),
            clipboard,
            highlight: highlight::HighlightView::default(),
            overlay_cache: overlays::OverlayCache::default(),
            space_glyph: overlays::space_glyph(true),
            find: search::FindState::default(),
            completion: Completer::new(),
            shared: None,
            published_revision: None,
            git: GitState::default(),
            blame: BlameState::default(),
        }
    }

    /// Connects the editor to the background worker's shared state: from now on every change of
    /// the saved text is published to it, and a save marks `save_in_progress` while it writes.
    pub fn attach_background(&mut self, shared: Arc<Shared>) {
        shared.set_saved(self.saved.clone());
        self.shared = Some(shared);
        self.publish_text();
    }

    /// Hands the current text to the background worker if the buffer revision changed since the
    /// last time (O(1): a rope clone and a lock). The git task diffs it against the index.
    fn publish_text(&mut self) {
        let revision = self.buffer.revision();
        if self.published_revision == Some(revision) {
            return;
        }
        if let Some(shared) = &self.shared {
            shared.set_text(self.buffer.rope().clone(), revision);
            self.published_revision = Some(revision);
        }
    }

    /// What the git task found out so far. The marks are moved to the current text at every
    /// frame, so between a keystroke and the next frame they can be one edit behind; use
    /// [`save_rules`](Self::save_rules) to decide about lines.
    pub fn git(&self) -> &GitState {
        &self.git
    }

    /// The rules for the save rewrite, from the marks moved to the current text.
    pub fn save_rules(&mut self) -> GitSaveRules {
        self.sync_git();
        self.git.save_rules()
    }

    /// Takes over what the git task found out. Its marks belong to the text of
    /// `snapshot.revision`; they are moved along with the edits since (and dropped if the edit
    /// log does not reach back that far). Returns whether anything shown changed.
    pub fn apply_git(&mut self, snapshot: GitSnapshot) -> bool {
        let edits = self.buffer.edits_since(snapshot.revision).ok();
        self.git
            .apply(snapshot, self.buffer.revision(), edits.as_deref())
    }

    /// Whether git blame mode is on (`Globals.git_blame_active`).
    pub fn blame_active(&self) -> bool {
        self.blame.active()
    }

    /// Turns git blame mode on or off, and tells the worker, which only runs `git blame` while
    /// the mode is on. The data of the margin stays until the worker sends new data.
    pub fn set_blame_active(&mut self, active: bool) {
        self.blame.set_active(active);
        if let Some(shared) = &self.shared {
            shared.set_git_blame_active(active);
        }
    }

    /// Takes over the blame data of the worker. Returns whether the screen changes (the data
    /// differs, and the margin is shown).
    pub fn apply_blame(&mut self, entries: Arc<Vec<BlameEntry>>) -> bool {
        self.blame.set_entries(entries) && self.blame.active()
    }

    /// The blame data (for tests).
    #[cfg(test)]
    pub fn blame(&self) -> &BlameState {
        &self.blame
    }

    /// Moves the git marks along with the edits made since they were last moved (O(1) when there
    /// were none). Run before the marks are drawn or used to decide which lines to strip.
    fn sync_git(&mut self) {
        let revision = self.buffer.revision();
        if self.git.revision() != revision {
            let edits = self.buffer.edits_since(self.git.revision()).ok();
            self.git.catch_up(revision, edits.as_deref());
        }
    }

    /// Whether a completion is active (`FuzzyWordCompleter.completion_active`): the first thing
    /// Esc cancels. See [`crate::completion`] for how this differs from the popup being open.
    pub fn completion_active(&self) -> bool {
        self.completion.is_active()
    }

    /// Esc (the first step of `handle_exit`): ends the completion and puts the original text
    /// back if a suggestion is inserted.
    pub fn cancel_completion(&mut self) {
        self.completion.cancel(&mut self.buffer);
    }

    /// The open completion popup, if the text and cursor are as it left them.
    pub fn completion_popup(&mut self) -> Option<Popup<'_>> {
        self.completion.validate(&self.buffer);
        self.completion.popup()
    }

    /// A click on item `index` of the popup: inserts it and closes the popup.
    pub fn pick_completion(&mut self, index: usize) {
        self.completion.pick(&mut self.buffer, index);
        self.completion.maintain(&self.buffer);
    }

    /// Chooses the glyph that replaces visible spaces: `true` for the middle dot `·` (the
    /// default), `false` for a period. The application sets it from the locale of the process
    /// (see [`overlays::locale_is_utf8`]); tests keep the default so they do not depend on the
    /// environment they run in.
    pub fn set_unicode_glyphs(&mut self, utf8: bool) {
        self.space_glyph = overlays::space_glyph(utf8);
    }

    /// The work the overlays did so far (for tests of the per-viewport bound).
    #[cfg(test)]
    pub fn overlay_stats(&self) -> overlays::Stats {
        self.overlay_cache.stats
    }

    /// Starts syntax highlighting with the worker behind `client`: from the next frame on the
    /// editor sends it the text and the viewport and shows what it sends back (see
    /// [`highlight`]). Without it the text is shown in the default style.
    pub fn attach_highlighter(&mut self, client: crate::highlight::worker::HighlightClient) {
        self.highlight.attach(client, &self.buffer);
    }

    /// Merges the spans a worker sent. Returns whether the screen needs to be redrawn.
    pub fn apply_highlight(&mut self, reply: crate::highlight::worker::HighlightReply) -> bool {
        self.highlight.merge(reply, &self.buffer)
    }

    /// The text buffer.
    #[cfg(test)]
    pub fn buffer(&self) -> &TextBuffer {
        &self.buffer
    }

    /// The text buffer, mutably. Edits made through it are tracked by the unsaved indicator.
    #[cfg(test)]
    pub fn buffer_mut(&mut self) -> &mut TextBuffer {
        &mut self.buffer
    }

    /// The saved text (for tests).
    #[cfg(test)]
    pub fn saved_text(&self) -> &Rope {
        &self.saved
    }

    /// The path of the open file, as given on the command line.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Whether the file is open read-only.
    pub fn is_read_only(&self) -> bool {
        self.buffer.is_read_only()
    }

    /// Whether the text differs from what is on disk (see the module docs).
    pub fn is_unsaved(&self) -> bool {
        let revision = self.buffer.revision();
        if revision == self.saved_revision {
            return false;
        }
        if let Some((cached, unsaved)) = self.unsaved_cache.get()
            && cached == revision
        {
            return unsaved;
        }
        let unsaved = self.buffer.rope() != &self.saved;
        self.unsaved_cache.set(Some((revision, unsaved)));
        unsaved
    }

    /// The cursor as 1-based `(row, col)` for the status bar. The column counts chars, like
    /// prompt_toolkit's `cursor_position_col` (code points: a combining mark or a ZWJ emoji
    /// sequence counts for each of its chars).
    pub fn cursor_row_col(&self) -> (usize, usize) {
        let (row, col) = self.buffer.cursor_line_col();
        (row + 1, col + 1)
    }

    /// `(selected chars, selected lines)` of the non-empty selection, for the status bar: the
    /// number of graphemes in the selected text and its number of line breaks plus one.
    pub fn selection_counts(&self) -> Option<(usize, usize)> {
        let range = self.buffer.selection_range()?;
        let slice = self.buffer.rope().slice(range);
        let mut breaks = 0;
        let mut plain = true;
        for chunk in slice.chunks() {
            breaks += chunk.bytes().filter(|&b| b == b'\n').count();
            plain &= chunk.is_ascii() && !chunk.contains('\r');
        }
        let chars = if plain {
            slice.len_chars()
        } else {
            igel::graphemes(&slice.to_string()).count()
        };
        Some((chars, breaks + 1))
    }

    /// Records the current text as the one on disk (after a save, or after re-reading the file).
    pub fn mark_saved(&mut self) {
        self.saved = self.buffer.rope().clone();
        self.saved_revision = self.buffer.revision();
        self.unsaved_cache.set(None);
        self.highlight.on_saved();
        self.publish_saved();
    }

    /// Tells the background worker what the saved text is now (O(1)).
    fn publish_saved(&self) {
        if let Some(shared) = &self.shared {
            shared.set_saved(self.saved.clone());
        }
    }

    /// Takes `text`, the content of the file on disk, as the saved text without touching the
    /// buffer (the Python worker's `Globals.saved_text = text_on_disk`): the unsaved marker is
    /// computed against it from now on.
    pub fn set_saved_text(&mut self, text: Rope) {
        // The saved revision is only known if the buffer already equals the text.
        self.saved_revision = if self.buffer.rope() == &text {
            self.buffer.revision()
        } else {
            u64::MAX
        };
        self.saved = text;
        self.unsaved_cache.set(None);
        self.publish_saved();
    }

    /// Replaces the text by `text`, the content of the file on disk, and marks it saved
    /// ("Reload from disk"). The cursor keeps its row and column (clamped to the new text, the
    /// Python `translate_row_col_to_index`), the selection is dropped, and this works for a
    /// read-only buffer, too.
    ///
    /// The replacement is one undo step, so Ctrl+Z brings back the text that was replaced
    /// (Python cannot: assigning the text of a prompt_toolkit buffer leaves a confusing undo
    /// stack). Everything that was derived from the old text is reset: the find index, the word
    /// index and popup of the completion, the overlay cache and the highlighter (which gets the
    /// new text in full and ignores replies for older revisions).
    pub fn reload(&mut self, text: &str) {
        let (row, col) = self.buffer.cursor_line_col();
        let read_only = self.buffer.is_read_only();
        self.buffer.set_read_only(false);
        self.buffer.clear_selection();
        if self.buffer.text() != text {
            self.buffer.transaction(|buf| {
                let len = buf.len_chars();
                buf.replace_range(0..len, text);
                let target = buf.line_col_to_char(row, col);
                buf.set_cursor(target);
            });
        } else {
            let target = self.buffer.line_col_to_char(row, col);
            self.buffer.set_cursor(target);
        }
        self.buffer.set_read_only(read_only);

        self.invalidate_find_cache();
        self.completion.reset();
        self.overlay_cache = overlays::OverlayCache::default();
        self.highlight.reset(&self.buffer);
        self.mark_saved();
    }

    /// Saves the file: Ctrl+S (`handle_save`).
    ///
    /// A no-op for a read-only file. Otherwise the text is rewritten as `rules` demand (trailing
    /// whitespace stripped, final newline ensured; the cursor keeps its `(row, col)`), written in
    /// place as UTF-8 with LF line endings, and recorded as saved. If writing fails the text stays
    /// unsaved and the error is returned (the rewrite stays, as in Python, and is one undo step).
    pub fn save(&mut self, rules: &dyn SaveRules) -> io::Result<()> {
        if self.is_read_only() {
            return Ok(());
        }
        save::prepare_for_save(&mut self.buffer, rules);
        // The worker must not read the file while it is half-written, and must not take the
        // write for an external change (see `crate::background`).
        if let Some(shared) = &self.shared {
            shared.set_save_in_progress(true);
        }
        let written = file::write_file(&self.path, self.buffer.rope());
        if written.is_ok() {
            self.mark_saved();
        }
        if let Some(shared) = &self.shared {
            shared.set_save_in_progress(false);
        }
        written
    }

    /// The height in rows of logical line `line` at the width of the last render.
    pub(crate) fn line_height(&self, line: usize) -> usize {
        self.layout_line(line, usize::from(self.text_area.width))
            .height()
    }

    fn layout_line(&self, line: usize, width: usize) -> LineLayout {
        LineLayout::new(self.buffer.line(line).unwrap_or_default(), width)
    }

    /// Scrolls so that the cursor is inside a viewport of `height` rows at `width` columns.
    fn keep_cursor_visible(&mut self, width: usize, height: usize) {
        let (line, col) = self.buffer.cursor_line_col();
        let layout = self.layout_line(line, width);
        let cursor = CursorLine {
            line,
            index: col,
            layout: &layout,
        };
        self.scroll = scroll_to_cursor(
            self.scroll,
            &cursor,
            height,
            self.buffer.line_count(),
            |i| self.layout_line(i, width).height(),
        );
    }

    /// Draws the visible rows into `text_area` and records the cursor cell (relative to
    /// `text_area`). Returns the logical line of each drawn row (for the margins).
    ///
    /// Each visible line goes through [`overlays::compute`]; the cell style is the base style, the
    /// syntax colour and the overlay classes layered in that order.
    fn draw_text(
        &mut self,
        text_area: Rect,
        buf: &mut Buffer,
        base: Style,
        look: &overlays::OverlayLook,
    ) -> Vec<usize> {
        let width = usize::from(text_area.width);
        let height = usize::from(text_area.height);
        self.keep_cursor_visible(width, height);
        self.highlight.sync(&self.buffer);

        let (cursor_line, cursor_col) = self.buffer.cursor_line_col();
        let selection = self.buffer.selection_range();
        let word = self.overlay_cache.word(&self.buffer).to_owned();
        let find_matches = self.find.highlighted_matches(&self.buffer);
        let cursor = self.buffer.cursor();
        let bracket = self.overlay_cache.brackets(&self.buffer);
        let mut line = self.scroll.line;
        let mut first_row = self.scroll.row;
        let mut y = 0;
        let mut displayed_lines = Vec::new();
        self.screen_rows.clear();
        self.cursor_cell = None;
        self.menu_cell = None;
        let menu = self
            .completion
            .menu_anchor(&self.buffer)
            .map(|at| self.buffer.char_to_line_col(at));
        while y < height && line < self.buffer.line_count() {
            let layout = self.layout_line(line, width);
            let line_start = self.buffer.line_start(line);
            let line_end = self.buffer.line_end(line);
            let spans = self.highlight.spans(line);
            let brackets = bracket.map_or_else(Vec::new, |b| b.on_line(line_start, line_end));
            let find_line = find_matches.as_ref().map(|matches| {
                crate::find::highlight::FindLine::new(matches, line_start, line_end, cursor)
            });
            let overlay = overlays::compute(&overlays::LineInput {
                text: layout.text(),
                spans: spans.map_or(&[][..], |spans| &spans[..]),
                selection: selection
                    .as_ref()
                    .and_then(|s| overlays::selection::at_line(s, line_start, line_end)),
                word: &word,
                find: find_line
                    .as_ref()
                    .map(|line| line as &dyn overlays::LineProcessor),
                brackets: &brackets,
            });
            self.overlay_cache.stats.lines_computed += 1;
            let mut span_index = 0;
            let mut rows = layout.height();
            // The cell after the text: where the cursor goes at the end of the line, and the
            // `↲` of a selected line break. Like the cursor it may need a virtual row.
            let end_cell = layout.cursor_pos(layout.char_len());
            let newline = overlay.selected_newline();
            if newline.is_some() {
                rows = rows.max(end_cell.0 + 1);
            }
            let cursor_row = (line == cursor_line).then(|| layout.cursor_pos(cursor_col));
            let menu_row = menu
                .filter(|(menu_line, _)| *menu_line == line)
                .map(|(_, col)| layout.cursor_pos(col));
            if let Some((row, _)) = cursor_row {
                rows = rows.max(row + 1); // the virtual row of a cursor after a full last row
            }
            for row in first_row..rows {
                if y >= height {
                    break;
                }
                let mut x = 0;
                for piece in layout.row(row) {
                    let cell = overlay.cell_at(piece.char_start);
                    let syntax = spans.and_then(|spans| {
                        while span_index < spans.len()
                            && usize::from(spans[span_index].end) <= piece.char_start
                        {
                            span_index += 1;
                        }
                        let span = spans.get(span_index)?;
                        (usize::from(span.start) <= piece.char_start)
                            .then(|| self.highlight.style(span.style))
                            .flatten()
                    });
                    let style = base
                        .merge(syntax.unwrap_or_default())
                        .merge(look.style(cell.map_or(overlays::Classes::NONE, |c| c.classes)));
                    let mut glyph = [0; 4];
                    let text = match cell.and_then(|c| look.glyph(c, piece.tab_end)) {
                        Some(g) => &*g.encode_utf8(&mut glyph),
                        None if piece.tab => " ",
                        None => layout.piece_text(piece),
                    };
                    if x + piece.width <= width {
                        buf.set_string(text_area.x + x as u16, text_area.y + y as u16, text, style);
                    }
                    x += piece.width;
                }
                if let Some(cell) = newline
                    && row == end_cell.0
                    && x < width
                {
                    let mut glyph = [0; 4];
                    let text = look
                        .glyph(cell, false)
                        .unwrap_or(' ')
                        .encode_utf8(&mut glyph);
                    buf.set_string(
                        text_area.x + x as u16,
                        text_area.y + y as u16,
                        text,
                        base.merge(look.style(cell.classes)),
                    );
                }
                if let Some((crow, ccol)) = cursor_row
                    && crow == row
                {
                    self.cursor_cell = Some((ccol.min(width.saturating_sub(1)) as u16, y as u16));
                }
                if let Some((mrow, mcol)) = menu_row
                    && mrow == row
                {
                    self.menu_cell = Some((mcol.min(width.saturating_sub(1)) as u16, y as u16));
                }
                displayed_lines.push(line);
                self.screen_rows.push(ScreenRow { line, row });
                y += 1;
            }
            line += 1;
            first_row = 0;
        }
        self.highlight
            .after_draw(&self.buffer, &self.path, self.scroll.line..line);
        displayed_lines
    }
}

impl<M: 'static> Widget<M> for EditorView {
    fn render(&mut self, area: Rect, buf: &mut Buffer, ctx: &mut RenderCtx<'_>) {
        let base = ctx.style("");
        let look = overlays::OverlayLook::new(ctx.stylesheet(), self.space_glyph);
        buf.fill(area, base);
        self.sync_git();
        let line_count = self.buffer.line_count();
        let columns = ctx.screen().width;
        let blame_width = self.blame.width(columns);
        let margins = self.margins.margins(line_count, blame_width);
        let text_area = margins.text_area(area);
        self.text_area = text_area;
        self.cursor_cell = None;
        self.menu_cell = None;
        self.screen_rows.clear();
        let displayed_lines = if text_area.is_empty() {
            Vec::new()
        } else {
            self.draw_text(text_area, buf, base, &look)
        };
        let blame_info = self.blame.active().then(|| BlameInfo {
            entries: self.blame.entries(),
            unsaved: self.is_unsaved(),
        });
        let info = MarginInfo {
            displayed_lines: &displayed_lines,
            line_count,
            cursor_line: self.buffer.cursor_line_col().0,
            vertical_scroll: self.scroll.line,
            window_height: area.height,
            git_marks: self.git.marks().as_slice(),
            blame: blame_info,
        };
        // The scrollbar is the first right margin (see `MarginSet::render`).
        let end = area.x + area.width;
        let bar_x = end
            .saturating_sub(margins.right)
            .max(area.x + margins.left.min(area.width));
        let scrollbar = margins::scrollbar_thumb_for(&info)
            .filter(|_| bar_x < end && area.height > 0)
            .map(|thumb| (Rect::new(bar_x, area.y, 1, area.height), thumb));
        self.margins
            .render(area, margins, blame_width, &info, buf, ctx);
        self.scrollbar = scrollbar;
        let prefix_x = area.x + margins.left.min(area.width);
        let prefix_width = margins.prefix.min(area.width - (prefix_x - area.x));
        margins::git_prefix::draw(
            buf,
            Rect::new(prefix_x, area.y, prefix_width, area.height),
            &self.screen_rows,
            self.git.marks(),
            base,
            ctx,
        );
        self.publish_text();
        // `cursor_cell` is relative to the text area; make it relative to `area`.
        if let Some((x, y)) = self.cursor_cell {
            self.cursor_cell = Some((x + text_area.x - area.x, y + text_area.y - area.y));
        }
        if let Some((x, y)) = self.menu_cell {
            self.menu_cell = Some((x + text_area.x - area.x, y + text_area.y - area.y));
        }
    }

    fn handle_event(&mut self, event: &InputEvent, ctx: &mut EventCtx<'_, M>) -> EventResult {
        match event {
            InputEvent::Key(key) => self.handle_key(*key),
            InputEvent::Paste(text) => self.handle_paste(text),
            InputEvent::Mouse(mouse) => self.handle_mouse(mouse, ctx.is_focused()),
        }
    }

    fn is_focusable(&self) -> bool {
        true
    }

    fn cursor_position(&self, area: Rect) -> Option<(u16, u16)> {
        let (x, y) = self.cursor_cell?;
        Some((area.x + x, area.y + y))
    }

    fn menu_position(&self, area: Rect) -> Option<(u16, u16)> {
        let (x, y) = self.menu_cell.or(self.cursor_cell)?;
        Some((area.x + x, area.y + y))
    }
}
