//! Key handling of the editor (`149165e:src/handlers/keys.py` and `149165e:src/key_bindings/bindings.py`). The commands themselves live in their own modules: movement and
//! selection in [`super::navigation`], typing in [`super::pairs`], the line-structure keys in
//! [`super::indent`], Ctrl+Up/Down in [`super::lines`], Ctrl+T in [`super::case`] and Ctrl+K and
//! Ctrl+/ in [`super::comment`], and Ctrl+C, Ctrl+X, Ctrl+V and the bracketed paste in
//! [`super::clipboard`]. This module only maps keys to them.
//!
//! A key the editor does not use is returned as [`EventResult::Ignored`] so that it bubbles to the
//! application's fallback (Esc, Ctrl+S) or to the focus manager (Tab).
//!
//! Semantics worth knowing (all Python behaviour):
//!
//! - **Up/Down** move by *logical* lines (prompt_toolkit's `cursor_up`), keeping the preferred
//!   column, even where a long line is wrapped.
//! - **Home/End** go to the start/end of the *logical* line (`get_start_of_line_position`).
//! - **PgUp/PgDn** port `scroll_forward`/`scroll_backward` of the patched prompt_toolkit: the
//!   cursor jumps to column 0 of the line reached by adding line heights (wrapped rows count)
//!   from the current line while they stay below the window height (half of it with Shift).
//! - **Enter** is smart (see [`super::indent::enter`]); Ctrl+N, Tab, Shift+Tab, Backspace, Delete,
//!   Ctrl+Up/Down, Ctrl+T, Ctrl+K and Ctrl+/ create undo steps (the Python bindings use the
//!   default `save_before=True`), typing is grouped by the buffer.
//! - **Ctrl+X** and **Ctrl+V** (and the bracketed paste) create undo steps, **Ctrl+C** never
//!   edits and works on a read-only buffer, where cut and paste are ignored.
//! - **Ctrl+/** arrives as the decoded key `Ctrl+/` (the key decoder maps `0x1f`, Ctrl+7 and
//!   Ctrl+_ to it), so there is no escape-sequence queue to inspect (Requirement 10.2).
//! - A **read-only** buffer consumes the editing keys and ignores them.
//!
//! Navigation keys never push an undo snapshot or clear the redo stack (the Python bindings use
//! `save_before=False`): they only move the cursor and the selection anchor, which the buffer
//! keeps out of the history.
//!
//! # Where the toolbars and completion plug in
//!
//! Python's Enter, Tab, Shift+Tab, Backspace and arrow handlers first check which part of the
//! screen owns the key: a focused find or replace toolbar, or an open completion popup. The
//! toolbars are separate widgets that get the keys while they are focused
//! (`crate::find::toolbar`), so none of those branches belong in the editor. The completion is
//! editor state ([`crate::completion`]): while its popup is open the context is
//! [`KeyContext::Completion`], whose keys are tried first: Enter closes the popup (no newline),
//! Tab/Down and Shift+Tab/Up select the next and previous suggestion, and Ctrl+Space the next
//! one; every other key has its text meaning, and the change it makes to the text or the cursor
//! drops the popup. Typed text (a char, Enter, Tab, Ctrl+N, a bracketed paste) that reaches the
//! buffer while the completion flag is set refreshes the suggestions, like prompt_toolkit's
//! `complete_while_typing`.

use igel::{EventResult, Key, KeyCode, Modifiers, TextBuffer};

use super::EditorView;
use super::navigation::{self, Direction};
use super::{case, comment, indent, lines, pairs};

/// Which part of the editor owns the keys that mean something else while it is active (see the
/// module docs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum KeyContext {
    /// No popup is open: every key has its text-editing meaning.
    Text,
    /// The completion popup is open: Enter, Tab, Shift+Tab, Up and Down drive it.
    Completion,
}

/// An editing command the menu runs without a key press (the same commands as their shortcuts).
///
/// Each variant is the command of one key of [`EditorView`]: the key table and
/// [`EditorView::run_command`] both go through one function, so a menu item and its shortcut
/// cannot drift apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorCommand {
    /// Ctrl+Z.
    Undo,
    /// Ctrl+Y.
    Redo,
    /// Ctrl+X.
    Cut,
    /// Ctrl+C.
    Copy,
    /// Ctrl+V.
    Paste,
    /// Ctrl+A.
    SelectAll,
    /// Ctrl+K and Ctrl+/.
    ToggleComment,
    /// Ctrl+W.
    SelectWord,
    /// Ctrl+N.
    JumpToNewLine,
    /// Ctrl+T.
    ToggleCase,
    /// Ctrl+Up.
    MoveLinesUp,
    /// Ctrl+Down.
    MoveLinesDown,
}

/// Whether `key` types text, which in Python goes through `insert_text` and so refreshes the
/// completion: a char, Enter, Tab and Ctrl+N (Ctrl+V pastes from the clipboard instead, which does
/// not).
fn inserts_text(key: Key) -> bool {
    key.text().is_some()
        || matches!(
            (key.code, key.mods),
            (KeyCode::Enter | KeyCode::Tab, Modifiers::NONE)
                | (KeyCode::Char('n'), Modifiers::CTRL)
        )
}

impl EditorView {
    fn key_context(&self) -> KeyContext {
        if self.completion.has_popup() {
            KeyContext::Completion
        } else {
            KeyContext::Text
        }
    }

    pub(super) fn handle_key(&mut self, key: Key) -> EventResult {
        self.completion.validate(&self.buffer);
        let revision = self.buffer.revision();
        let result = if key == Key::ctrl(KeyCode::Char(' ')) {
            self.autocomplete();
            EventResult::Handled
        } else if let Some(result) = self.handle_completion_key(key) {
            result
        } else {
            let result = self.handle_text_key(key);
            if self.buffer.revision() != revision && inserts_text(key) {
                self.completion.after_insert(&self.buffer);
            }
            result
        };
        self.completion.maintain(&self.buffer);
        result
    }

    /// Ctrl+Space (`handle_autocomplete`): the next suggestion if the popup is open, else start
    /// the completion.
    fn autocomplete(&mut self) {
        if self.completion.has_popup() {
            self.completion.select_next(&mut self.buffer);
        } else {
            self.completion.request(&self.buffer);
        }
    }

    /// The keys of [`KeyContext::Completion`]; `None` for every other key and in every other
    /// context.
    fn handle_completion_key(&mut self, key: Key) -> Option<EventResult> {
        if self.key_context() != KeyContext::Completion {
            return None;
        }
        match (key.code, key.mods) {
            (KeyCode::Enter, Modifiers::NONE) => self.completion.close(),
            (KeyCode::Tab | KeyCode::Down, Modifiers::NONE) => {
                self.completion.select_next(&mut self.buffer)
            }
            (KeyCode::BackTab, m) if m == Modifiers::NONE || m == Modifiers::SHIFT => {
                self.completion.select_prev(&mut self.buffer)
            }
            (KeyCode::Up, Modifiers::NONE) => self.completion.select_prev(&mut self.buffer),
            _ => return None,
        }
        Some(EventResult::Handled)
    }

    /// Runs an editing command unless the buffer is read-only.
    fn edit(&mut self, command: impl FnOnce(&mut TextBuffer)) {
        if !self.buffer.is_read_only() {
            command(&mut self.buffer);
        }
    }

    fn toggle_comment(&mut self) {
        let (prefix, suffix) = comment::comment_markers(&self.path.to_string_lossy());
        self.edit(|buf| comment::toggle_comment(buf, prefix, suffix));
    }

    /// Runs `command` as its shortcut would, for the menu: the completion state is kept in step
    /// with the text like after a key, and Ctrl+N refreshes the suggestions of an active
    /// completion (it types text).
    pub fn run_command(&mut self, command: EditorCommand) {
        self.completion.validate(&self.buffer);
        let revision = self.buffer.revision();
        self.execute(command);
        if command == EditorCommand::JumpToNewLine && self.buffer.revision() != revision {
            self.completion.after_insert(&self.buffer);
        }
        self.completion.maintain(&self.buffer);
    }

    /// The command behind a key or a menu item.
    fn execute(&mut self, command: EditorCommand) {
        match command {
            EditorCommand::Undo => {
                self.buffer.undo();
            }
            EditorCommand::Redo => {
                self.buffer.redo();
            }
            EditorCommand::Cut => self.cut(),
            EditorCommand::Copy => self.copy(),
            EditorCommand::Paste => self.paste(),
            EditorCommand::SelectAll => navigation::select_all(&mut self.buffer),
            EditorCommand::ToggleComment => self.toggle_comment(),
            EditorCommand::SelectWord => navigation::select_word_under_cursor(&mut self.buffer),
            EditorCommand::JumpToNewLine => self.edit(indent::jump_to_new_line),
            EditorCommand::ToggleCase => self.edit(case::toggle_case),
            EditorCommand::MoveLinesUp => self.edit(|buf| lines::move_lines(buf, true)),
            EditorCommand::MoveLinesDown => self.edit(|buf| lines::move_lines(buf, false)),
        }
    }

    fn handle_text_key(&mut self, key: Key) -> EventResult {
        if let Some(c) = key.text() {
            self.edit(|buf| pairs::type_char(buf, c));
            return EventResult::Handled;
        }
        let ctrl_shift = Modifiers::CTRL | Modifiers::SHIFT;
        match (key.code, key.mods) {
            (KeyCode::Enter, Modifiers::NONE) => self.edit(indent::enter),
            (KeyCode::Char('n'), Modifiers::CTRL) => self.execute(EditorCommand::JumpToNewLine),
            (KeyCode::Tab, Modifiers::NONE) => self.edit(indent::tab),
            (KeyCode::BackTab, m) if m == Modifiers::NONE || m == Modifiers::SHIFT => {
                self.edit(indent::backtab)
            }
            (KeyCode::Backspace, Modifiers::NONE) => self.edit(indent::backspace),
            (KeyCode::Delete, Modifiers::NONE) => self.edit(indent::delete),
            (KeyCode::Up, Modifiers::CTRL) => self.execute(EditorCommand::MoveLinesUp),
            (KeyCode::Down, Modifiers::CTRL) => self.execute(EditorCommand::MoveLinesDown),
            (KeyCode::Char('t'), Modifiers::CTRL) => self.execute(EditorCommand::ToggleCase),
            (KeyCode::Char('k' | '/'), Modifiers::CTRL) => {
                self.execute(EditorCommand::ToggleComment)
            }
            (KeyCode::Left, Modifiers::NONE) => {
                navigation::arrow(&mut self.buffer, Direction::Left)
            }
            (KeyCode::Right, Modifiers::NONE) => {
                navigation::arrow(&mut self.buffer, Direction::Right)
            }
            (KeyCode::Up, Modifiers::NONE) => navigation::arrow(&mut self.buffer, Direction::Up),
            (KeyCode::Down, Modifiers::NONE) => {
                navigation::arrow(&mut self.buffer, Direction::Down)
            }
            (KeyCode::Left, Modifiers::SHIFT) => {
                navigation::shift_arrow(&mut self.buffer, Direction::Left)
            }
            (KeyCode::Right, Modifiers::SHIFT) => {
                navigation::shift_arrow(&mut self.buffer, Direction::Right)
            }
            (KeyCode::Up, Modifiers::SHIFT) => {
                navigation::shift_arrow(&mut self.buffer, Direction::Up)
            }
            (KeyCode::Down, Modifiers::SHIFT) => {
                navigation::shift_arrow(&mut self.buffer, Direction::Down)
            }
            (KeyCode::Left, Modifiers::CTRL) => navigation::word_jump(&mut self.buffer, false),
            (KeyCode::Right, Modifiers::CTRL) => navigation::word_jump(&mut self.buffer, true),
            (KeyCode::Left, m) if m == ctrl_shift => {
                navigation::shift_word_jump(&mut self.buffer, false)
            }
            (KeyCode::Right, m) if m == ctrl_shift => {
                navigation::shift_word_jump(&mut self.buffer, true)
            }
            (KeyCode::Home, Modifiers::NONE) => navigation::home(&mut self.buffer),
            (KeyCode::End, Modifiers::NONE) => navigation::end(&mut self.buffer),
            (KeyCode::Home, Modifiers::SHIFT) => navigation::select_to_line_start(&mut self.buffer),
            (KeyCode::End, Modifiers::SHIFT) => navigation::select_to_line_end(&mut self.buffer),
            (KeyCode::Home | KeyCode::PageUp, Modifiers::CTRL) => {
                navigation::document_start(&mut self.buffer)
            }
            (KeyCode::End | KeyCode::PageDown, Modifiers::CTRL) => {
                navigation::document_end(&mut self.buffer)
            }
            (KeyCode::PageUp, Modifiers::NONE) => self.page(false, false),
            (KeyCode::PageDown, Modifiers::NONE) => self.page(true, false),
            (KeyCode::PageUp, Modifiers::SHIFT) => self.page(false, true),
            (KeyCode::PageDown, Modifiers::SHIFT) => self.page(true, true),
            (KeyCode::Char('a'), Modifiers::CTRL) => self.execute(EditorCommand::SelectAll),
            (KeyCode::Char('w'), Modifiers::CTRL) => self.execute(EditorCommand::SelectWord),
            (KeyCode::Char('c'), Modifiers::CTRL) => self.execute(EditorCommand::Copy),
            (KeyCode::Char('x'), Modifiers::CTRL) => self.execute(EditorCommand::Cut),
            (KeyCode::Char('v'), Modifiers::CTRL) => self.execute(EditorCommand::Paste),
            (KeyCode::Char('z'), Modifiers::CTRL) => self.execute(EditorCommand::Undo),
            (KeyCode::Char('y'), Modifiers::CTRL) => self.execute(EditorCommand::Redo),
            _ => return EventResult::Ignored,
        }
        EventResult::Handled
    }

    /// Bracketed paste (see [`super::clipboard`]). Like `insert_text` in Python it refreshes the
    /// completion suggestions.
    pub(super) fn handle_paste(&mut self, text: &str) -> EventResult {
        self.completion.validate(&self.buffer);
        let revision = self.buffer.revision();
        self.paste_text(text);
        if self.buffer.revision() != revision {
            self.completion.after_insert(&self.buffer);
        }
        self.completion.maintain(&self.buffer);
        EventResult::Handled
    }

    /// PgUp/PgDn, and Shift+PgUp/PgDn with `half` (see the module docs). Exits the selection;
    /// moves nothing before the first render, like Python without `render_info`.
    fn page(&mut self, forward: bool, half: bool) {
        self.buffer.clear_selection();
        let mut window_height = usize::from(self.text_area.height);
        if window_height == 0 {
            return;
        }
        if half {
            window_height /= 2;
        }
        let line_count = self.buffer.line_count();
        let mut y = self.buffer.cursor_line_col().0;
        let mut height = 0;
        while if forward { y < line_count } else { y > 0 } {
            let line_height = self.line_height(y);
            if height + line_height >= window_height {
                break;
            }
            height += line_height;
            if forward {
                y += 1;
            } else {
                y -= 1;
            }
        }
        let target = self.buffer.line_start(y.min(line_count - 1));
        self.buffer.set_cursor(target);
    }
}
