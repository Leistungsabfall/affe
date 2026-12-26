//! The widget set: [`Label`], [`Button`], [`Checkbox`], [`LineInput`], [`Frame`], [`Dialog`],
//! [`MenuBar`], [`ListPopup`] and [`ScrollView`], plus the [`default_stylesheet`] that colours them.
//!
//! The widgets follow the behaviour of the Python editor's (vendored prompt_toolkit) widgets, in
//! the conventions of [`crate::widget`]:
//!
//! - **Styling.** Nothing is hard-coded: every widget draws with style class names resolved
//!   through the [`Stylesheet`] of the `Ui` (`button`, `button.focused`,
//!   `dialog.body`, `menu-bar.selected-item`, `scrollbar.button`, …). A container such as
//!   [`Dialog`] makes its descendants resolve inside its class (`dialog.body`), so a rule keyed
//!   `"dialog.body text-area"` colours the input field of a dialog (see
//!   [`Widget::style_context`](crate::Widget::style_context)).
//! - **Messages.** A widget tells the application what happened by
//!   [`emit`](crate::EventCtx::emit)ting a message `M` (`M: Clone`), configured when the widget is
//!   built. Nothing here knows about the application.
//! - **Keys.** A widget consumes only the keys it uses and returns
//!   [`EventResult::Ignored`](crate::EventResult::Ignored) for the rest, so Tab, Enter, Esc and
//!   application shortcuts reach the parents, the focus manager and the global fallback.
//! - **Mouse.** Buttons activate on release (the press is handled, so the release comes back to
//!   the widget even if the pointer moved away; releasing outside cancels).
//!
//! # Where the widgets are used
//!
//! | Widget | Python counterpart |
//! |---|---|
//! | [`Label`], [`Button`], [`Checkbox`], [`Frame`] | `prompt_toolkit.widgets` |
//! | [`Dialog`], [`open_message_dialog`] | `ClosableDialog` and `show_*_dialog` |
//! | [`MenuBar`] | `MenuContainer` |
//! | [`ListPopup`] | `CompletionsMenu(max_height=16, scroll_offset=1)` |
//! | [`ScrollView`] | the read-only `TextArea` of `show_scrollable_dialog` |
//! | [`LineInput`] | the single-line `TextArea` of the find and replace toolbars |

mod button;
mod checkbox;
mod clipboard;
mod dialog;
mod frame;
mod label;
mod line_input;
mod list_popup;
mod menu;
mod scroll_view;
pub mod scrollbar;
#[cfg(test)]
mod testutil;

pub use button::Button;
pub use checkbox::Checkbox;
pub use clipboard::{ClipboardProvider, MemoryClipboard};
pub use dialog::{Dialog, open_message_dialog};
pub use frame::Frame;
pub use label::Label;
pub use line_input::LineInput;
pub use list_popup::{
    LIST_POPUP_MAX_HEIGHT, LIST_POPUP_MIN_WIDTH, LIST_POPUP_SCROLL_OFFSET, ListPopup,
};
pub use menu::{Menu, MenuBar, MenuBarHandle, MenuDropdown, MenuItem, add_menu_bar};
pub use scroll_view::{ScrollView, Span};

use crate::buffer::{Buffer, Rect};
use crate::style::{Style, Stylesheet};
use crate::text::{grapheme_cells, str_width};

/// The dark colour scheme of the Python editor (`149165e:src/styles/dark.py`) for every widget class used
/// here, plus the prompt_toolkit defaults for the completion menu. Applications extend it with
/// [`Stylesheet::add_rule`] or use it as a starting point.
pub fn default_stylesheet() -> Stylesheet {
    Stylesheet::from_rules([
        ("", "#ccc bg:#333"),
        ("shadow", "bg:#444"),
        ("scrollbar.background", "bg:#444"),
        ("scrollbar.button", "bg:#888"),
        ("selected", "reverse"),
        ("menu-bar", "#ccc bg:#333"),
        ("menu-bar.selected-item", "#fff bg:#666"),
        ("menu menu-bar.selected-item", "#fff bg:#333"),
        ("menu", "#fff bg:#666"),
        ("menu.disabled", "#aaa"),
        ("dialog.body", "#fff bg:#777"),
        ("dialog.body text-area", "bg:#333"),
        ("dialog frame.label", "#fff bold"),
        ("button.focused", "#fff bg:#333"),
        ("checkbox.focused", "#fff bg:#333"),
        ("find-and-replace-toolbar", "#ccc bg:#444"),
        ("find-and-replace-textfield", "#000 bg:#aaa"),
        ("find-and-replace-textfield-no-match", "#000 bg:#faa"),
        ("completion-menu", "#000 bg:#bbb"),
        ("completion-menu.completion", ""),
        ("completion-menu.completion.current", "#fff bg:#888"),
    ])
    .expect("the default stylesheet is valid")
}

/// The longest prefix of `text` that fits in `width` cells, and its width. A wide grapheme that
/// would straddle the limit is left out.
pub(crate) fn fit(text: &str, width: usize) -> (&str, usize) {
    let mut used = 0;
    let mut end = 0;
    for g in grapheme_cells(text) {
        if used + g.width > width {
            break;
        }
        used += g.width;
        end += g.text.len();
    }
    (&text[..end], used)
}

/// Writes `text` at `(x, y)` without leaving `area` (clipped at its right edge and ignored
/// outside its rows). Returns the column after the last cell written.
pub(crate) fn put(buf: &mut Buffer, area: Rect, x: u16, y: u16, text: &str, style: Style) -> u16 {
    if y < area.y || u32::from(y) >= area.bottom() || x < area.x || u32::from(x) >= area.right() {
        return x;
    }
    let room = (area.right() - u32::from(x)) as usize;
    let (clipped, used) = fit(text, room);
    buf.set_string(x, y, clipped, style);
    x + used as u16
}

/// The width of `text` in cells as a `u16` (saturating).
pub(crate) fn width_u16(text: &str) -> u16 {
    u16::try_from(str_width(text)).unwrap_or(u16::MAX)
}

/// `n` as a `u16` (saturating), for sizes derived from lengths.
pub(crate) fn to_u16(n: usize) -> u16 {
    u16::try_from(n).unwrap_or(u16::MAX)
}

/// The cells right of and below `rect`, the L-shaped shadow of a float, clipped to `screen`.
pub(crate) fn shadow_rects(rect: Rect, screen: Rect) -> Vec<Rect> {
    let right = rect.right().min(u32::from(u16::MAX)) as u16;
    let bottom = rect.bottom().min(u32::from(u16::MAX)) as u16;
    // Right column: from the second row down to (and including) the row of the bottom shadow.
    let side = Rect::new(right, rect.y.saturating_add(1), 1, rect.height);
    // Bottom row: from the second column to (and including) the shadow column.
    let below = Rect::new(rect.x.saturating_add(1), bottom, rect.width, 1);
    [side, below]
        .into_iter()
        .map(|r| r.intersection(screen))
        .filter(|r| !r.is_empty())
        .collect()
}

/// Draws the shadow of a float by restyling the cells under it (the text below stays visible).
pub(crate) fn draw_shadow(buf: &mut Buffer, rects: &[Rect], style: Style) {
    for &r in rects {
        buf.patch_style(r, style);
    }
}
