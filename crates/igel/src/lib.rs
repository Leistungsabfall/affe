//! igel (instant graphical elements library): a small, fast terminal UI library.
//!
//! Igel will provide the cell buffer, diff renderer, layout, widgets, focus management and
//! grapheme-width handling used by the Affe editor. It depends on `crossterm` only for raw mode,
//! input event parsing and terminal output.
//!
//! Currently available:
//!
//! - [`text`]: grapheme iteration and terminal cell widths
//! - [`style`]: styles, style-string parsing, stylesheets and colour quantization
//! - [`buffer`]: the cell grid (graphemes, widths, interned styles, wide-character handling)
//! - [`render`]: the diff renderer producing minimal escape sequences in a single write
//! - [`terminal`]: the real terminal (raw mode, alternate screen, mouse, paste, title) and the
//!   [`Backend`] trait
//! - [`testing`]: [`testing::TestBackend`], a virtual terminal for tests
//! - [`key`]: the key model and normalization of crossterm key events (Ctrl+/, Ctrl+Space, …)
//! - [`mouse`]: timestamped mouse events and the double-click detector
//! - [`event`]: the input thread, [`AppHandle`], and the coalescing [`EventLoop`]
//! - [`textbuf`]: [`TextBuffer`], the rope-based editing core with undo/redo
//! - [`layout`]: [`Rect`] helpers, [`Dimension`] size hints, the space-distribution algorithm and
//!   the float placement rules
//! - [`widget`]: the [`Widget`] trait, its contexts, and the `HSplit`/`VSplit`/`Conditional`
//!   containers
//! - [`ui`]: [`Ui`], the retained widget tree with focus management, the float layer and mouse
//!   routing, which implements [`App`] so it plugs into the [`EventLoop`]
//!
//! - [`widgets`]: `Label`, `Button`, `Checkbox`, `LineInput`, `Frame`, `Dialog`, `MenuBar`,
//!   `ListPopup` and `ScrollView`, and the default (dark) stylesheet
//!
//! The editor itself is added in later tasks.

pub mod buffer;
pub mod event;
pub mod key;
pub mod layout;
pub mod mouse;
pub mod render;
pub mod style;
pub mod terminal;
pub mod testing;
pub mod text;
pub mod textbuf;
pub mod ui;
pub mod widget;
pub mod widgets;

pub use buffer::{Buffer, Cell, Rect, StyleId};
pub use event::{
    App, AppHandle, CrosstermSource, Event, EventLoop, EventSource, LoopClosed, normalize_event,
    spawn_input_thread,
};
pub use key::{Key, KeyCode, Modifiers, normalize_key};
pub use layout::{Axis, Dimension, anchor_popup, center_in, distribute, split_rect};
pub use mouse::{
    DOUBLE_CLICK_WINDOW, DoubleClickDetector, MouseButton, MouseEvent, MouseKind, WheelDirection,
    normalize_mouse,
};
pub use render::{RenderOptions, Renderer, diff, suppress_italic_for_term};
pub use terminal::{Backend, Terminal, restore_terminal};
pub use testing::TestBackend;
pub use textbuf::{
    CursorState, EDIT_LOG_CAPACITY, EditLogEntry, EditLogTruncated, Rope, Snapshot, TextBuffer,
};
pub use ui::{FocusOnClick, Ui};
pub use widget::{
    Conditional, EventCtx, EventResult, FloatFocus, FloatOptions, HSplit, InputEvent, LayoutQuery,
    Placement, RenderCtx, VSplit, Widget, WidgetId,
};

pub use style::{Color, ColorDepth, Style, StyleParseError, Stylesheet, rgb_to_ansi256};
pub use text::{GraphemeCell, Graphemes, grapheme_cells, grapheme_width, graphemes, str_width};
