//! The paint screen: the state machine of the tools ([`PaintState`], pure: no terminal in sight)
//! and the igel [`App`] around it ([`PaintApp`]).
//!
//! Everything here is a port of `Board.mouse_handler`, the key bindings and the toolbar handlers
//! of `149165e:src/util/super_important_modules/module3.py`, including their quirks (see the list below). The drawing itself is in
//! [`super::draw`], the screen in [`super::ui`].
//!
//! # Mouse (what Python did, event by event)
//!
//! prompt_toolkit sends an event to the handler of the cell under the pointer, with no mouse
//! capture: a drag that leaves the canvas goes to whatever is under the pointer. Only the left
//! button (`down`, `drag` = `MOUSE_DOWN_MOVE`, `up`) and the wheel were recognised, and only
//! without modifier keys ([`PaintApp::mouse`] drops the rest).
//!
//! - **Canvas cell**: wheel = undo ([`PaintState::restore`]); in Text mode any other event puts
//!   the typing cursor there. Otherwise a *down* makes the backup (and, for the shapes, starts the
//!   shape), and **every** event, not only *down*, acts: the brush paints on down, drag and up, the
//!   fill fills on all three, a shape's end follows the pointer. On *up* the brush forgets its
//!   previous point and a shape is placed.
//! - **Mode button**: any event, wheel included, selects the mode.
//! - **Colour swatch**: only *up* selects the colour.
//! - **`Close [x]`**: *down* leaves, except on the first cell (a "bugfix for mouse handler range").
//!
//! # Quirks kept
//!
//! - The brush only forgets its previous point on an *up* **on the canvas** (and only if the step
//!   did not fail, see [`brush_stroke`]); the shape of a drag that is released outside the canvas
//!   stays as a preview and is not placed; both "stale" states are used by the next stroke.
//! - The shape preview is shown in the shape modes only, and keeps showing after the mode was left
//!   and entered again.
//! - Undo is one level and there is no redo: [`PaintState::backup`] copies the canvas when a
//!   stroke, fill, shape or text edit begins, and the wheel copies it back. The backup is not
//!   changed by undoing, so undoing twice does the same as undoing once.
//! - Esc and `Close` leave without asking, even with unsaved changes.
//!
//! # Deviations from Python
//!
//! - A failing save or export (disk full, no permission) is shown in the bottom bar; Python
//!   crashed with a traceback.
//! - Ctrl+V and a paste with the typing cursor not yet set do nothing (Python crashed).
//! - Alt+key is ignored (a terminal sends Esc + key, which made Python leave).
//! - A `.paint.txt` is always saved as the same name without `.txt` ([`super::save_path`]);
//!   Python only did so for a text file that existed, and wrote a pickle into a new `x.paint.txt`.
//! - The blinking cursor is driven by one timer that runs in Text mode only ([`PaintApp`]).

use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use igel::widgets::ClipboardProvider;
use igel::{
    App, AppHandle, Buffer, Event, Key, KeyCode, Modifiers, MouseButton, MouseEvent, MouseKind,
};

use super::draw::{self, Shape, ShapeCells};
use super::format;
use super::model::{Color, PaintDocument};
use super::ui::{self, Geometry, Hit};
use crate::animation::Animation;
use crate::app::AppEvent;
use crate::clipboard::SharedClipboard;

/// The id of the timer of the blinking cursor in [`AppEvent::Tick`].
pub const BLINK_ID: u64 = 1;

/// The time between two blinks (Python: ten sleeps of 0.04 s).
pub const BLINK_INTERVAL: Duration = Duration::from_millis(400);

/// A canvas cell `(x, y)`.
pub type Point = (i32, i32);

/// The tools of the toolbar (Python `Mode`), in the order of the buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Mode {
    /// `Draw Block`: the 2-wide brush.
    Block,
    /// `Fill Area`.
    Fill,
    /// `Draw Line`.
    Line,
    /// `Draw Arrow`.
    Arrow,
    /// `Draw Rectangle`.
    Rectangle,
    /// `Text`: the keyboard writes into the canvas.
    Text,
}

impl Mode {
    /// All modes, in the order of the buttons.
    pub const ALL: [Mode; 6] = [
        Mode::Block,
        Mode::Fill,
        Mode::Line,
        Mode::Arrow,
        Mode::Rectangle,
        Mode::Text,
    ];

    /// The text of the button (the value of the Python enum member).
    pub fn label(self) -> &'static str {
        match self {
            Mode::Block => "Draw Block",
            Mode::Fill => "Fill Area",
            Mode::Line => "Draw Line",
            Mode::Arrow => "Draw Arrow",
            Mode::Rectangle => "Draw Rectangle",
            Mode::Text => "Text",
        }
    }

    /// The shape this mode draws, for the three shape modes.
    pub fn shape(self) -> Option<Shape> {
        match self {
            Mode::Line => Some(Shape::Line),
            Mode::Arrow => Some(Shape::Arrow),
            Mode::Rectangle => Some(Shape::Rectangle),
            _ => None,
        }
    }
}

/// What the pointer did over a canvas cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pointer {
    /// The left button went down (`MOUSE_DOWN`).
    Down,
    /// The pointer moved with the left button held (`MOUSE_DOWN_MOVE`).
    Drag,
    /// The left button was released (`MOUSE_UP`).
    Up,
    /// The wheel turned (`SCROLL_UP` / `SCROLL_DOWN`).
    Wheel,
}

/// The canvas, the tool state and the file it belongs to: `Board` of `149165e:src/util/super_important_modules/module3.py`.
#[derive(Clone, Debug)]
pub struct PaintState {
    doc: PaintDocument,
    backup: PaintDocument,
    mode: Mode,
    color: Color,
    old_xy: Option<(i32, i32)>,
    cursor: Option<(i32, i32)>,
    shape_start: Option<(i32, i32)>,
    shape_end: Option<(i32, i32)>,
    /// Where Ctrl+S writes (the file opened, without a `.txt`).
    save_path: PathBuf,
    quit: bool,
    modified: bool,
    message: Option<String>,
    /// The colours of the cursor cell: `None` before the first blink (plain), then `Some(true)`
    /// for `#aaa on #555` and `Some(false)` for the inverse.
    cursor_phase: Option<bool>,
    /// What the next blink shows.
    next_phase: bool,
}

impl PaintState {
    /// The state for `doc`, which was read from (or will be saved to) `path` (the path as given on
    /// the command line). The mode is `Draw Block` and the colour black.
    pub fn new(doc: PaintDocument, path: &Path) -> PaintState {
        PaintState {
            backup: doc.clone(),
            doc,
            mode: Mode::Block,
            color: Color::Black,
            old_xy: None,
            cursor: None,
            shape_start: None,
            shape_end: None,
            save_path: super::save_path(path),
            quit: false,
            modified: false,
            message: None,
            cursor_phase: None,
            next_phase: true,
        }
    }

    /// The canvas.
    pub fn document(&self) -> &PaintDocument {
        &self.doc
    }

    /// The canvas as it was before the last stroke, fill, shape or text edit.
    pub fn backup_document(&self) -> &PaintDocument {
        &self.backup
    }

    /// The tool.
    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// The colour of the brush, the shapes and the text.
    pub fn color(&self) -> Color {
        self.color
    }

    /// The typing cursor of the Text mode, if a cell was clicked.
    pub fn cursor(&self) -> Option<(i32, i32)> {
        self.cursor
    }

    /// The previous point of the brush stroke in progress.
    pub fn old_xy(&self) -> Option<(i32, i32)> {
        self.old_xy
    }

    /// Where the shape being dragged started and where it ends now.
    pub fn shape_points(&self) -> (Option<Point>, Option<Point>) {
        (self.shape_start, self.shape_end)
    }

    /// The file Ctrl+S writes (shown in the top bar).
    pub fn save_target(&self) -> &Path {
        &self.save_path
    }

    /// Whether the app has been asked to leave.
    pub fn quit_requested(&self) -> bool {
        self.quit
    }

    /// Whether the canvas changed since it was read or saved.
    pub fn is_modified(&self) -> bool {
        self.modified
    }

    /// The error of the last save or export, shown in the bottom bar.
    pub fn message(&self) -> Option<&str> {
        self.message.as_deref()
    }

    /// Forgets the message.
    pub fn clear_message(&mut self) {
        self.message = None;
    }

    /// The colours of the typing cursor right now (`None`: not blinked yet, plain).
    pub fn cursor_phase(&self) -> Option<bool> {
        self.cursor_phase
    }

    /// The cells of the shape being dragged, in the shape modes (what the canvas shows on top of
    /// the cells; also what mouse-up places). Empty in the other modes.
    pub fn preview(&self) -> ShapeCells {
        match (self.mode.shape(), self.shape_start, self.shape_end) {
            (Some(shape), Some(start), Some(end)) => {
                draw::shape_cells(&self.doc, shape, start, end, self.color)
            }
            _ => ShapeCells::new(),
        }
    }

    /// Copies the canvas to the backup (`Board.backup`).
    pub fn backup(&mut self) {
        self.backup.clone_from(&self.doc);
    }

    /// Copies the backup to the canvas: the undo of the wheel (`Board.restore`).
    pub fn restore(&mut self) {
        self.doc.clone_from(&self.backup);
        self.modified = true;
    }

    /// A click on a mode button (any pointer event, the wheel too).
    pub fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
    }

    /// A click on a colour swatch (the app only passes the release).
    pub fn set_color(&mut self, color: Color) {
        self.color = color;
    }

    /// Leaves the app.
    pub fn request_quit(&mut self) {
        self.quit = true;
    }

    /// `Board.mouse_handler`: the pointer did `kind` over the canvas cell `(x, y)`.
    pub fn canvas_pointer(&mut self, kind: Pointer, x: i32, y: i32) {
        if kind == Pointer::Wheel {
            self.restore();
            return;
        }
        if self.mode == Mode::Text {
            self.cursor = Some((x, y));
            return;
        }
        let shape = self.mode.shape();
        if kind == Pointer::Down {
            self.backup();
            if shape.is_some() {
                self.shape_start = Some((x, y));
            }
        }
        match self.mode {
            Mode::Block => {
                // Python returns here on an IndexError: the previous point stays and the
                // release does not reset it.
                if !draw::brush_stroke(&mut self.doc, self.old_xy, (x, y), self.color) {
                    self.modified = true;
                    return;
                }
                self.old_xy = Some((x, y));
                self.modified = true;
            }
            Mode::Fill => {
                draw::flood_fill(&mut self.doc, x, y, self.color);
                self.modified = true;
            }
            _ => self.shape_end = Some((x, y)),
        }
        if kind == Pointer::Up {
            self.old_xy = None;
            if let Some(shape) = shape {
                if let (Some(start), Some(end)) = (self.shape_start, self.shape_end) {
                    let cells = draw::shape_cells(&self.doc, shape, start, end, self.color);
                    draw::apply_shape(&mut self.doc, &cells, self.color);
                    self.modified |= !cells.is_empty();
                }
                self.shape_start = None;
                self.shape_end = None;
            }
        }
    }

    /// Text mode with a typing cursor: the cursor, else `None` (the keys do nothing).
    fn text_cursor(&self) -> Option<(i32, i32)> {
        if self.mode == Mode::Text {
            self.cursor
        } else {
            None
        }
    }

    /// Types `ch` at the typing cursor (the `Keys.Any` binding).
    pub fn type_char(&mut self, ch: char) {
        let Some(cursor) = self.text_cursor() else {
            return;
        };
        if !draw::is_typable(ch) {
            return;
        }
        self.backup();
        if let Some(next) = draw::type_char(&mut self.doc, cursor, ch, self.color) {
            self.cursor = Some(next);
            self.modified = true;
        }
    }

    /// Backspace: clears the cell left of the cursor and moves there (not at the first column).
    pub fn backspace(&mut self) {
        let Some(cursor) = self.text_cursor() else {
            return;
        };
        if cursor.0 <= 0 {
            return;
        }
        self.backup();
        if let Some(next) = draw::backspace(&mut self.doc, cursor) {
            self.cursor = Some(next);
            self.modified = true;
        }
    }

    /// Delete: clears the cell under the cursor.
    pub fn delete(&mut self) {
        let Some(cursor) = self.text_cursor() else {
            return;
        };
        self.backup();
        draw::delete_at(&mut self.doc, cursor);
        self.modified = true;
    }

    /// Pastes `text` at the typing cursor (Text mode only).
    pub fn paste(&mut self, text: &str) {
        let Some(cursor) = self.text_cursor() else {
            return;
        };
        self.backup();
        self.cursor = Some(draw::paste_text(&mut self.doc, cursor, text, self.color));
        self.modified = true;
    }

    fn move_cursor(&mut self, direction: KeyCode) {
        let Some(cursor) = self.text_cursor() else {
            return;
        };
        self.cursor = Some(match direction {
            KeyCode::Left => draw::cursor_left(cursor),
            KeyCode::Right => draw::cursor_right(&self.doc, cursor),
            KeyCode::Up => draw::cursor_up(cursor),
            _ => draw::cursor_down(&self.doc, cursor),
        });
    }

    /// Ctrl+S: writes the canvas to [`PaintState::save_target`].
    pub fn save(&mut self) -> io::Result<()> {
        format::save_paint(&self.save_path, &self.doc)?;
        self.modified = false;
        Ok(())
    }

    /// Ctrl+A: saves, then writes the text export next to the file.
    pub fn save_and_export(&mut self) -> io::Result<()> {
        self.save()?;
        format::save_text(&super::export_path(&self.save_path), &self.doc)
    }

    /// One key press (every binding of `149165e:src/util/super_important_modules/module3.py` except Ctrl+V, which needs the clipboard and
    /// is handled by [`PaintApp`]; a paste event is [`PaintState::paste`]).
    pub fn key(&mut self, key: Key) {
        let Key { code, mods } = key;
        if mods.contains(Modifiers::ALT) {
            return;
        }
        if mods.contains(Modifiers::CTRL) {
            if mods != Modifiers::CTRL {
                return;
            }
            let result = match code {
                KeyCode::Char('s') => self.save(),
                KeyCode::Char('a') => self.save_and_export(),
                _ => return,
            };
            if let Err(error) = result {
                self.message = Some(format!(
                    "Could not save {}: {error}",
                    self.save_path.display()
                ));
            }
            return;
        }
        match code {
            KeyCode::Esc if mods.is_empty() => self.quit = true,
            KeyCode::Backspace => self.backspace(),
            KeyCode::Delete => self.delete(),
            KeyCode::Left | KeyCode::Right | KeyCode::Up | KeyCode::Down if mods.is_empty() => {
                self.move_cursor(code);
            }
            KeyCode::Char(ch) => self.type_char(ch),
            // Enter, Tab and everything else: bound to nothing.
            _ => {}
        }
    }

    /// The blink timer fired: in Text mode, shows the other colours of the typing cursor.
    pub fn blink(&mut self) -> bool {
        if self.mode != Mode::Text {
            return false;
        }
        self.cursor_phase = Some(self.next_phase);
        self.next_phase = !self.next_phase;
        true
    }
}

/// The paint screen as an application of igel's event loop.
pub struct PaintApp {
    state: PaintState,
    size: (u16, u16),
    clipboard: Option<SharedClipboard>,
    handle: Option<AppHandle<AppEvent>>,
    blink: Animation,
}

impl PaintApp {
    /// An app showing `doc`, read from `path` (as given on the command line).
    pub fn new(doc: PaintDocument, path: &Path) -> PaintApp {
        PaintApp {
            state: PaintState::new(doc, path),
            size: (80, 24),
            clipboard: None,
            handle: None,
            blink: Animation::new(BLINK_ID, vec![String::new()], BLINK_INTERVAL),
        }
    }

    /// The clipboard Ctrl+V reads.
    pub fn set_clipboard(&mut self, clipboard: SharedClipboard) {
        self.clipboard = Some(clipboard);
    }

    /// The handle of the event loop, through which the blink timer posts its ticks.
    pub fn set_handle(&mut self, handle: AppHandle<AppEvent>) {
        self.handle = Some(handle);
    }

    /// The state.
    pub fn state(&self) -> &PaintState {
        &self.state
    }

    /// The state, mutably (for tests).
    pub fn state_mut(&mut self) -> &mut PaintState {
        &mut self.state
    }

    /// Whether the blink timer thread runs.
    pub fn blink_running(&self) -> bool {
        self.blink.is_running()
    }

    /// Stops the blink timer (and joins its thread).
    pub fn stop_timers(&mut self) {
        self.blink.stop();
    }

    /// Runs the timer exactly while the mode is Text.
    fn sync_blink(&mut self) {
        let wanted = self.state.mode() == Mode::Text;
        if wanted && !self.blink.is_running() {
            if let Some(handle) = self.handle.clone() {
                self.blink
                    .start(move |id| handle.post_user_event(AppEvent::Tick(id)).is_ok());
            }
        } else if !wanted && self.blink.is_running() {
            self.blink.stop();
        }
    }

    /// A mouse event. Returns whether the screen needs to be drawn again.
    pub fn mouse(&mut self, event: MouseEvent) -> bool {
        // Python only knew the plain left button and the plain wheel.
        if !event.mods.is_empty() {
            return false;
        }
        let pointer = match event.kind {
            MouseKind::Down(MouseButton::Left) => Pointer::Down,
            MouseKind::Drag(MouseButton::Left) => Pointer::Drag,
            MouseKind::Up(MouseButton::Left) => Pointer::Up,
            MouseKind::Wheel { .. } => Pointer::Wheel,
            _ => return false,
        };
        if pointer == Pointer::Down {
            self.state.clear_message();
        }
        let geometry = Geometry::new(self.size.0, self.size.1);
        let document = self.state.document();
        match geometry.hit(document.width, document.height, event.x, event.y) {
            Hit::Canvas(x, y) => self.state.canvas_pointer(pointer, x, y),
            Hit::Mode(mode) => self.state.set_mode(mode),
            Hit::Color(color) => {
                if pointer == Pointer::Up {
                    self.state.set_color(color);
                }
            }
            Hit::Close { first_cell } => {
                if pointer == Pointer::Down && !first_cell {
                    self.state.request_quit();
                }
            }
            Hit::None => return false,
        }
        self.sync_blink();
        true
    }

    fn key(&mut self, key: Key) {
        self.state.clear_message();
        if key == Key::ctrl(KeyCode::Char('v')) {
            if let Some(text) = self.clipboard.as_mut().and_then(|c| c.text()) {
                self.state.paste(&text);
            }
        } else {
            self.state.key(key);
        }
    }
}

impl Drop for PaintApp {
    fn drop(&mut self) {
        self.blink.stop();
    }
}

impl App for PaintApp {
    type User = AppEvent;

    fn handle_event(&mut self, event: Event<AppEvent>) -> bool {
        match event {
            Event::Key(key) => {
                self.key(key);
                true
            }
            Event::Paste(text) => {
                self.state.clear_message();
                self.state.paste(&text);
                true
            }
            Event::Mouse(mouse) => self.mouse(mouse),
            Event::Resize(width, height) => {
                self.size = (width, height);
                true
            }
            Event::User(AppEvent::Tick(id)) => self.blink.tick(id).is_some() && self.state.blink(),
            Event::User(_) => false,
        }
    }

    fn render(&mut self, buffer: &mut Buffer) -> Option<(u16, u16)> {
        self.size = (buffer.width(), buffer.height());
        ui::render(&self.state, buffer);
        None
    }

    fn should_quit(&self) -> bool {
        self.state.quit_requested()
    }
}
