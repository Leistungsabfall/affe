//! The git blame margin (`GitBlameMargin` of `149165e:src/margins/git_blame.py`): the leftmost column of the
//! text window, left of the line numbers, showing who changed each line last.
//!
//! - **Width** ([`BlameState::width`]): 0 while blame mode is off, or while there is no data (the
//!   Python `max()` of an empty list raised and gave 0). Otherwise
//!   `min(terminal columns // 2, widest entry)`; the width of an entry is its width in terminal
//!   cells, where Python counted code points. An entry wider than the margin is cut off at the
//!   margin (a wide character that does not fit leaves a blank).
//! - **Rows** ([`GitBlameMargin`]): one per displayed row, the text padded to the width, in the
//!   style of the row:
//!
//!   | row | text | style |
//!   |---|---|---|
//!   | the buffer is unsaved (every row) | `Save to refresh git blame info...` | reverse video |
//!   | continues the line of the row above | ` ↳` | the style of the row above, and bold |
//!   | a line that is not committed yet | `not committed yet` | reverse video |
//!   | a line with an entry | the entry | background `#<6 hex digits of the hash>`, foreground black or white by luminance |
//!   | a line without an entry (added after the file was read) | blank | none |
//!
//!   Like the line-number margin this compares with the *displayed* row above only, as the
//!   Python code does, so a row that continues a line scrolled partly out of view starts like a
//!   new line.
//!
//! The data is that of the file on disk; a buffer that differs from it is "unsaved" (the same
//! test as the unsaved marker of the top bar), and the margin then asks to save instead of
//! showing blame that no longer matches the lines.

use std::sync::Arc;

use igel::style::Style;
use igel::{Buffer, Rect, RenderCtx, grapheme_cells};

use super::{Margin, MarginInfo};
use crate::git::BlameEntry;
use crate::git::blame::{SAVE_TO_REFRESH_TEXT, hash_style};

/// The continuation marker of a wrapped row.
const CONTINUATION: &str = " ↳";

/// Blame mode and its data, kept by the editor.
#[derive(Debug, Clone, Default)]
pub struct BlameState {
    active: bool,
    entries: Arc<Vec<BlameEntry>>,
    /// The width of the widest entry.
    widest: usize,
}

impl BlameState {
    /// Turns blame mode on or off (`Globals.git_blame_active`). The data stays until the worker
    /// sends new data, as in Python.
    pub fn set_active(&mut self, active: bool) {
        self.active = active;
    }

    /// Whether blame mode is on.
    pub fn active(&self) -> bool {
        self.active
    }

    /// Takes over the data of the worker. Returns whether it differs from what there was.
    pub fn set_entries(&mut self, entries: Arc<Vec<BlameEntry>>) -> bool {
        if *entries == *self.entries {
            return false;
        }
        self.widest = entries.iter().map(BlameEntry::width).max().unwrap_or(0);
        self.entries = entries;
        true
    }

    /// The data (for tests).
    pub fn entries(&self) -> &[BlameEntry] {
        &self.entries
    }

    /// The width of the margin on a terminal `columns` wide (see the module docs).
    pub fn width(&self, columns: u16) -> u16 {
        if !self.active {
            return 0;
        }
        (self.widest.min(usize::from(columns / 2))) as u16
    }
}

/// What the margin draws; present while blame mode is on.
#[derive(Debug, Clone, Copy)]
pub struct BlameInfo<'a> {
    /// The entry of each line of the file.
    pub entries: &'a [BlameEntry],
    /// Whether the buffer differs from the file on disk.
    pub unsaved: bool,
}

/// The margin; see the module docs. Its width comes from [`BlameState::width`].
pub struct GitBlameMargin;

impl Margin for GitBlameMargin {
    fn width(&self, _line_count: usize, blame_width: u16) -> u16 {
        blame_width
    }

    fn render(&self, info: &MarginInfo<'_>, area: Rect, buf: &mut Buffer, ctx: &RenderCtx<'_>) {
        let Some(blame) = info.blame else {
            return;
        };
        if area.is_empty() {
            return;
        }
        let base = ctx.style("");
        let reverse = Style::new().with_reverse(true);
        let mut last = None;
        let mut style = Style::new();
        for (row, &line) in info
            .displayed_lines
            .iter()
            .enumerate()
            .take(usize::from(area.height))
        {
            let text = if blame.unsaved {
                style = reverse;
                SAVE_TO_REFRESH_TEXT
            } else if last == Some(line) {
                style = style.with_bold(true);
                CONTINUATION
            } else {
                let text = blame.entries.get(line).map_or("", BlameEntry::text);
                style = if text == crate::git::blame::UNCOMMITTED_TEXT {
                    reverse
                } else if text.is_empty() {
                    Style::new()
                } else {
                    hash_style(text)
                };
                text
            };
            last = Some(line);
            let y = area.y + row as u16;
            let style = base.merge(style);
            buf.fill(Rect::new(area.x, y, area.width, 1), style);
            buf.set_string(area.x, y, &clip(text, usize::from(area.width)), style);
        }
    }
}

/// The longest start of `text` that fits `width` cells.
fn clip(text: &str, width: usize) -> String {
    let mut used = 0;
    let mut end = 0;
    for cell in grapheme_cells(text) {
        if used + cell.width > width {
            break;
        }
        used += cell.width;
        end = cell.offset + cell.text.len();
    }
    text[..end].to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(texts: &[&str], active: bool) -> BlameState {
        let mut state = BlameState::default();
        state.set_entries(Arc::new(
            texts.iter().map(|t| BlameEntry::new(*t)).collect(),
        ));
        state.set_active(active);
        state
    }

    #[test]
    fn the_width_is_the_widest_entry_up_to_half_the_terminal() {
        let state = state(&["abc", "abcdefgh", "ab"], true);
        assert_eq!(state.width(80), 8);
        assert_eq!(state.width(16), 8);
        assert_eq!(state.width(15), 7, "15 // 2");
        assert_eq!(state.width(2), 1);
        assert_eq!(state.width(1), 0);
    }

    #[test]
    fn the_width_is_zero_while_inactive_or_without_data() {
        assert_eq!(state(&["abc"], false).width(80), 0);
        assert_eq!(state(&[], true).width(80), 0);
    }

    #[test]
    fn the_width_counts_cells_not_chars() {
        // Two wide characters: 4 cells, 2 chars.
        assert_eq!(state(&["日本"], true).width(80), 4);
        // A combining mark has no width of its own.
        assert_eq!(state(&["e\u{301}x"], true).width(80), 2);
    }

    #[test]
    fn setting_the_same_data_changes_nothing() {
        let mut state = state(&["abc"], true);
        let same = Arc::new(vec![BlameEntry::new("abc")]);
        assert!(!state.set_entries(same));
        assert!(state.set_entries(Arc::new(Vec::new())));
        assert_eq!(state.width(80), 0);
    }

    #[test]
    fn clipping_keeps_whole_cells() {
        assert_eq!(clip("abcdef", 3), "abc");
        assert_eq!(clip("日本語", 5), "日本");
        assert_eq!(clip("日本語", 1), "");
        assert_eq!(clip("ab", 9), "ab");
    }
}
