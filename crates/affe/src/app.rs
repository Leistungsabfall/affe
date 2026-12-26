//! The application: builds the widget tree, owns the global key bindings and reacts to messages.
//!
//! ```text
//! HSplit
//!   ├─ MenuBar (1 row, always visible)
//!   ├─ StatusBar (top, 1 row)       path, `*`, [READ-ONLY], (branch)*
//!   ├─ EditorView (fill)            the text
//!   ├─ ToolbarKeys (auto)           the find and replace toolbars, 3 rows each while shown
//!   └─ StatusBar (bottom, 1 row)    hints | info row:col emoji
//! ```
//!
//! The menu bar is the permanent first row of the split (Requirement 14.1; see [`crate::menu`]).
//! **F7** moves the keyboard focus between the bar and the editor (Requirement 34.1): focusing the
//! bar highlights the first title and shows its drop-down, as the Python `MenuContainer` does.
//! The drop-down is a modal float, so while a menu is open no other shortcut works and no dialog
//! can be opened; closing the menu returns the focus to the editor, and the bar stays.
//!
//! The editor handles the keys that edit or move. What it does not consume bubbles up to the
//! `Ui` fallback installed here (the Python `init_fallback_key_bindings`): **Esc** and **Ctrl+S**.
//! The fallback only posts a [`Msg`]; [`AffeApp`] acts on it after the event, where it can reach
//! every widget. Dialog buttons post messages the same way. Status bar texts are refreshed from
//! the editor state right before each frame, so they can never be stale.
//!
//! # External changes
//!
//! The background worker ([`crate::background`]) posts [`AppEvent::ExternalChange`] when the file
//! on disk differs from the saved text. [`AffeApp::external_change`] makes the text on disk the
//! saved text and, if the editor text differs from it, opens the "File content of '…' has
//! changed" dialog with *Ignore* ([`Msg::ExternalIgnore`]) and *Reload from disk*
//! ([`Msg::ExternalReload`]). After every event the app tells the worker whether the editor has
//! the focus ([`AffeApp::publish_focus`]); the worker does not look at the file while a dialog,
//! the menu or a toolbar field has it.
//!
//! # Completion
//!
//! The completion state lives in the editor ([`crate::completion`]), which also routes its keys.
//! The popup is a `ListPopup` float anchored at the editor's menu position (where the cursor was
//! when it opened, so it stays in place while one browses) that
//! [`AffeApp::sync_completion`] shows, updates and hides before every frame from that state; a
//! click on one of its items arrives as [`Msg::CompletionPick`]. Esc cancels an active
//! completion before anything else ([`AffeApp::request_exit`]).
//!
//! # Git blame and restore
//!
//! **Ctrl+B** (also View > git blame, and Esc as the third step of the exit chain) toggles blame
//! mode; **Ctrl+G** (also File > Restore from git) opens the confirmation to reset the file with
//! `git checkout --`. Both are application keys of the fallback, so they work from the editor and
//! from a toolbar field and not while a dialog or the menu is open. See [`git_actions`] for the
//! flows and [`crate::git::blame`] for the data of the blame margin.
//!
//! # Find and replace
//!
//! The toolbars ([`crate::find::toolbar`]) hold the query: the text of the find field and the
//! *Match Case* box. The application passes it to the editor with every command and, while the
//! find toolbar is shown, before every frame (for the match highlight, the search info of the
//! bottom bar and the no-match style of the find field). Ctrl+F and Ctrl+R are application keys
//! (the fallback); the keys of the toolbars belong to
//! [`ToolbarKeys`](crate::find::toolbar::ToolbarKeys).

use std::path::Path;
use std::sync::Arc;

use igel::widgets::{
    Checkbox, Label, LineInput, ListPopup, MenuBarHandle, add_menu_bar, open_message_dialog,
};
use igel::{
    App, AppHandle, Buffer, Dimension, Event, EventResult, FloatOptions, FocusOnClick, HSplit,
    InputEvent, Key, KeyCode, Modifiers, Placement, Rope, Ui, WidgetId,
};

use crate::background::{ExternalChange, Shared};
use crate::clipboard::SharedClipboard;
use crate::dialogs::about::{self, About};
use crate::dialogs::{self, HelpPage};
use crate::editor::{EditorCommand, EditorView};
use crate::eggs::engine_thread::ChessMove;
use crate::eggs::mind_blown::{self, MindBlown};
use crate::file;
use crate::find::FindQuery;
use crate::find::replace::ReplaceOutcome;
use crate::find::toolbar::{FindBars, ToolbarKeys};
use crate::git::{BlameEntry, GitSnapshot};
use crate::highlight::worker::{HighlightClient, HighlightReply};
use crate::menu;
use crate::theme::affe_stylesheet;
use crate::ui::statusbar::{GitStatus, StatusBar, bottom_fragments, selection_info, top_fragments};

/// Application messages posted by key bindings and dialog buttons.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Msg {
    /// Ctrl+S.
    Save,
    /// Esc: back out of the current state, or exit (see [`AffeApp::request_exit`]).
    RequestExit,
    /// "Save & Exit" of the unsaved-changes dialog.
    SaveAndExit,
    /// "Exit without saving" of the unsaved-changes dialog.
    ExitNow,
    /// Ctrl+F: show the find toolbar and focus its field.
    OpenFind,
    /// Ctrl+R: show both toolbars and focus the replace field.
    OpenReplace,
    /// The find field was edited or *Match Case* was toggled.
    FindChanged,
    /// Enter in the find field: the next match, excluding the current one.
    FindEnter,
    /// The "Up (F2)" button or F2.
    FindPrev,
    /// The "Down (F3)" button or F3.
    FindNext,
    /// The "Close (Esc)" button, or Esc in a toolbar: select the match and hide the toolbars.
    CloseFind,
    /// The "Replace (F4)" button, F4, or Enter in the replace field.
    Replace,
    /// The "Replace All (F5)" button or F5.
    ReplaceAll,
    /// A click on item `n` of the completion popup.
    CompletionPick(usize),
    /// F7 with the editor focused: moves the focus to the menu bar (first title selected).
    ToggleMenu,
    /// A menu closed (whatever the reason): the focus returns to the editor.
    MenuClosed,
    /// An Edit menu item: the editor command of the shortcut with the same effect.
    Command(EditorCommand),
    /// F12 or a Help menu item: opens a help dialog.
    ShowHelp(HelpPage),
    /// Help > About: opens the monkey.
    ShowAbout,
    /// File > Restore from git (Ctrl+G): the confirmation dialog, see [`git_actions`].
    GitRevert,
    /// "Perform git checkout" of the restore dialog.
    GitRevertConfirm,
    /// View > git blame (Ctrl+B): toggles blame mode, see [`git_actions`].
    GitBlameToggle,
    /// "Ignore" of the external-change dialog: keep the text, take the file on disk as saved.
    ExternalIgnore,
    /// "Reload from disk" of the external-change dialog.
    ExternalReload,
}

/// Events posted to the event loop from other threads (igel's `App::User`).
#[derive(Debug, Clone)]
pub enum AppEvent {
    /// Spans from the highlighter worker.
    Highlight(HighlightReply),
    /// The timer of the animation with this id fired (see [`crate::animation`]).
    Tick(u64),
    /// The background worker found the file on disk different from the saved text (see
    /// [`crate::background::external`]).
    ExternalChange(ExternalChange),
    /// The background worker has new git information: the branch, the dirty flag and the diff
    /// marks (see [`crate::git`]).
    GitInfo(GitSnapshot),
    /// The background worker has the git blame of the file: one entry per line (see
    /// [`crate::git::blame`]); empty after blame was switched off.
    GitBlame(Arc<Vec<BlameEntry>>),
    /// `git checkout --` of "Restore from git" finished: whether it succeeded.
    GitRevertResult(bool),
    /// The chess engine thread found its move (see [`crate::eggs::engine_thread`]). The chess UI
    /// (Task 23, part B) consumes it; until then it is ignored.
    ChessMove(ChessMove),
}

/// What [`AffeApp::new`] needs to know.
pub struct AppOptions {
    /// The file path as given on the command line (shown in the top bar).
    pub path: std::path::PathBuf,
    /// The initial text (LF-normalized).
    pub text: String,
    /// Whether the file was opened read-only.
    pub read_only: bool,
    /// The status emoji (see [`crate::ui::statusbar::EMOJIS`]); injected for deterministic tests.
    pub emoji: &'static str,
    /// The clipboard of the editor and of the toolbar inputs: the system
    /// clipboard in the application, a memory clipboard in tests.
    pub clipboard: SharedClipboard,
}

/// The whole editor application, driven by igel's event loop.
pub struct AffeApp {
    ui: Ui<Msg>,
    editor: WidgetId,
    top: WidgetId,
    bottom: WidgetId,
    emoji: &'static str,
    file_name: String,
    /// The widgets of the find and replace toolbars.
    bars: FindBars,
    /// Whether the find toolbar is shown (`show_find_window`) and the replace toolbar
    /// (`show_replace_window`).
    find_visible: bool,
    replace_visible: bool,
    /// The open "Mind = Blown" dialog and its animation.
    mind_blown: Option<MindBlown>,
    /// The completion popup (a float at the cursor while the editor's completion has one) and
    /// the `(list id, selection)` it shows.
    popup: WidgetId,
    popup_shown: Option<(u64, Option<usize>)>,
    /// The main menu (the bar widget is the permanent first row of the layout).
    menu: MenuBarHandle<Msg>,
    /// Lets timer threads wake the event loop; `None` without a loop (tests drive ticks by hand).
    handle: Option<AppHandle<AppEvent>>,
    /// The open About dialog and its animation.
    about: Option<About>,
    /// The id of the next animation (ticks of an older one are ignored).
    next_animation_id: u64,
    /// What the background worker may read: the saved text, whether a save is writing, whether
    /// the editor has the focus (see [`crate::background`]).
    shared: Arc<Shared>,
    /// A `git checkout` of "Restore from git" is running on its thread.
    revert_running: bool,
    /// A checkout failed and its error dialog waits for the open dialog to close.
    revert_failed: bool,
}

/// The terminal window title for a file: `affe: <basename>`.
pub fn window_title(path: &Path) -> String {
    format!("affe: {}", display_name(path))
}

/// The base name of `path` for titles and dialogs (the whole path if it has none).
fn display_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

impl AffeApp {
    /// Builds the UI for `options` with the editor focused.
    pub fn new(options: AppOptions) -> AffeApp {
        let file_name = display_name(&options.path);
        let mut ui = Ui::new();
        ui.set_stylesheet(affe_stylesheet());

        let top = ui.add(StatusBar::new());
        let mut editor_view = EditorView::new(
            options.path,
            &options.text,
            options.read_only,
            options.clipboard,
        );
        let shared = Shared::new(Rope::new());
        editor_view.attach_background(Arc::clone(&shared));
        // The toolbar fields share the editor's clipboard.
        let bars = FindBars::build(&mut ui, &editor_view.clipboard());
        let editor = ui.add(editor_view);
        let bottom = ui.add(StatusBar::new());
        let popup = ui.add(ListPopup::<Msg>::new(Vec::new()).on_pick(Msg::CompletionPick));
        let menu = add_menu_bar(&mut ui, menu::main_menu());
        // F7 closes an open menu (the drop-down is modal, so the fallback below never sees it),
        // and every close returns the focus to the editor.
        menu.set_toggle_key(Some(Key::plain(KeyCode::F(7))));
        menu.set_close_message(Some(Msg::MenuClosed));
        let root = ui.add(
            HSplit::new()
                .child(menu.bar, Dimension::fixed(1))
                .child(top, Dimension::fixed(1))
                .child(editor, Dimension::fill())
                .auto(bars.root)
                .child(bottom, Dimension::fixed(1)),
        );
        ui.set_root(root);
        ui.focus(editor);
        // Clicking a widget focuses it when the button is *released* (Python's `focus_on_click`);
        // the editor relies on this (see `editor::mouse`).
        ui.set_focus_on_click(FocusOnClick::Up);

        // Global key bindings: what the focused widgets did not consume.
        ui.set_fallback(|event, ui| {
            let InputEvent::Key(key) = event else {
                return EventResult::Ignored;
            };
            match (key.code, key.mods) {
                (KeyCode::Esc, Modifiers::NONE) => ui.emit(Msg::RequestExit),
                (KeyCode::Char('s'), Modifiers::CTRL) => ui.emit(Msg::Save),
                (KeyCode::Char('f'), Modifiers::CTRL) => ui.emit(Msg::OpenFind),
                (KeyCode::Char('r'), Modifiers::CTRL) => ui.emit(Msg::OpenReplace),
                (KeyCode::Char('b'), Modifiers::CTRL) => ui.emit(Msg::GitBlameToggle),
                (KeyCode::Char('g'), Modifiers::CTRL) => ui.emit(Msg::GitRevert),
                (KeyCode::F(7), Modifiers::NONE) => ui.emit(Msg::ToggleMenu),
                (KeyCode::F(12), Modifiers::NONE) => ui.emit(Msg::ShowHelp(HelpPage::Readme)),
                _ => return EventResult::Ignored,
            }
            EventResult::Handled
        });

        let mut app = AffeApp {
            ui,
            editor,
            top,
            bottom,
            emoji: options.emoji,
            file_name,
            bars,
            find_visible: false,
            replace_visible: false,
            mind_blown: None,
            popup,
            popup_shown: None,
            menu,
            handle: None,
            about: None,
            next_animation_id: 1,
            shared,
            revert_running: false,
            revert_failed: false,
        };
        app.sync_status();
        app.publish_focus();
        app
    }

    /// The state shared with the background worker (give it to
    /// [`crate::background::spawn`]).
    pub fn background_state(&self) -> Arc<Shared> {
        Arc::clone(&self.shared)
    }

    /// Tells the worker whether the editor has the focus: the Python `is_text_field_focused`,
    /// which is false while a dialog, the menu or a toolbar field has it. Called after every
    /// event; two atomic operations.
    fn publish_focus(&self) {
        let focused = self.ui.focused() == Some(self.editor) && !self.ui.has_modal();
        self.shared.set_editor_focused(focused);
    }

    /// Starts syntax highlighting: `client` is the connection to the highlighter worker, whose
    /// replies must be delivered to this app as [`AppEvent::Highlight`].
    pub fn attach_highlighter(&mut self, client: HighlightClient) {
        if let Some(editor) = self.ui.get_mut::<EditorView>(self.editor) {
            editor.attach_highlighter(client);
        }
    }

    /// Gives the app the handle of the event loop it runs in, so that timers (the About monkey,
    /// "Mind = Blown") can wake it. Without a handle animations stand still: tests drive them with
    /// [`AppEvent::Tick`].
    pub fn set_handle(&mut self, handle: AppHandle<AppEvent>) {
        self.handle = Some(handle);
    }

    /// Chooses the glyph of visible spaces, see [`EditorView::set_unicode_glyphs`].
    pub fn set_unicode_glyphs(&mut self, utf8: bool) {
        if let Some(editor) = self.ui.get_mut::<EditorView>(self.editor) {
            editor.set_unicode_glyphs(utf8);
        }
    }

    /// The editor widget.
    pub fn editor(&self) -> &EditorView {
        self.ui
            .get::<EditorView>(self.editor)
            .expect("the editor widget lives as long as the app")
    }

    /// The `Ui` (for tests).
    #[cfg(test)]
    pub fn ui(&self) -> &Ui<Msg> {
        &self.ui
    }

    /// The `Ui`, mutably (for tests).
    #[cfg(test)]
    pub fn ui_mut(&mut self) -> &mut Ui<Msg> {
        &mut self.ui
    }

    /// The id of the editor widget (for tests).
    #[cfg(test)]
    pub fn editor_id(&self) -> WidgetId {
        self.editor
    }

    /// The menu bar (for tests).
    #[cfg(test)]
    pub fn menu(&self) -> &MenuBarHandle<Msg> {
        &self.menu
    }

    /// The open About dialog (for tests).
    #[cfg(test)]
    pub fn about(&self) -> Option<&About> {
        self.about.as_ref()
    }

    /// The open "Mind = Blown" dialog (for tests).
    #[cfg(test)]
    pub fn mind_blown(&self) -> Option<&MindBlown> {
        self.mind_blown.as_ref()
    }

    /// The widgets of the toolbars (for tests).
    #[cfg(test)]
    pub fn bars(&self) -> FindBars {
        self.bars
    }

    /// The items and selection of the completion popup while it is shown, and where (for tests).
    #[cfg(test)]
    pub fn completion_popup(&self) -> Option<(Vec<String>, Option<usize>, igel::Rect)> {
        if !self.ui.is_float_open(self.popup) {
            return None;
        }
        let list = self.ui.get::<ListPopup<Msg>>(self.popup)?;
        let rect = self.ui.float_rect(self.popup)?;
        Some((list.items().to_vec(), list.selected(), rect))
    }

    /// The `(left, right)` text of the top (or bottom) bar (for tests).
    #[cfg(test)]
    pub fn bar_texts(&self, top: bool) -> (String, String) {
        let id = if top { self.top } else { self.bottom };
        let bar = self.ui.get::<StatusBar>(id).expect("status bar");
        (bar.left_text(), bar.right_text())
    }

    /// Refreshes everything that is derived from the editor state before a frame: the status
    /// bars, the query the editor highlights and the no-match style of the find field.
    fn sync_status(&mut self) {
        let query = self.find_visible.then(|| self.find_query());
        let Some(editor) = self.ui.get_mut::<EditorView>(self.editor) else {
            return;
        };
        editor.set_find_highlight(query.clone());
        let path = editor.path().display().to_string();
        let git = editor.git().branch().map(|branch| GitStatus {
            branch,
            dirty: editor.git().dirty(),
        });
        let top = top_fragments(&path, editor.is_unsaved(), editor.is_read_only(), git);
        let (row, col) = editor.cursor_row_col();
        // The search info replaces the selection info while the find toolbar is shown.
        let info = match &query {
            Some(query) => editor.find_info(query),
            None => editor
                .selection_counts()
                .map(|(chars, lines)| selection_info(chars, lines))
                .unwrap_or_default(),
        };
        let no_match = query
            .as_ref()
            .is_some_and(|q| !q.text.is_empty() && editor.find_count(q) == 0);
        let (left, right) = bottom_fragments(&info, row, col, self.emoji);
        if let Some(bar) = self.ui.get_mut::<StatusBar>(self.top) {
            bar.set(top, Vec::new());
        }
        if let Some(bar) = self.ui.get_mut::<StatusBar>(self.bottom) {
            bar.set(left, right);
        }
        if let Some(field) = self.ui.get_mut::<LineInput<Msg>>(self.bars.find_field) {
            field.set_invalid(no_match);
        }
    }

    /// Shows, updates or hides the completion popup from the editor's state, right before each
    /// frame. The popup is a non-modal float anchored at the menu position of the focused editor; it
    /// is hidden while something else has the focus (a toolbar field, a dialog). Its items are
    /// only replaced when the editor made a new list, and the selection only moves when it
    /// changed, so that scrolling the popup with the wheel is not undone by every frame.
    fn sync_completion(&mut self) {
        let focused = self.ui.focused() == Some(self.editor);
        let shown = self.popup_shown;
        let wanted = if focused {
            self.editor_mut().completion_popup().map(|popup| {
                let new_list = shown.is_none_or(|(id, _)| id != popup.id);
                (
                    popup.id,
                    popup.selected,
                    new_list.then(|| popup.items.to_vec()),
                )
            })
        } else {
            None
        };
        match wanted {
            Some((id, selected, items)) => {
                if let Some(list) = self.ui.get_mut::<ListPopup<Msg>>(self.popup) {
                    if let Some(items) = items {
                        list.set_items(items);
                    }
                    if shown != Some((id, selected)) {
                        list.select(selected);
                    }
                }
                if !self.ui.is_float_open(self.popup) {
                    self.ui
                        .open_float(self.popup, FloatOptions::popup(Placement::Cursor));
                }
                self.popup_shown = Some((id, selected));
            }
            None => {
                if self.ui.is_float_open(self.popup) {
                    self.ui.close_float(self.popup);
                }
                self.popup_shown = None;
            }
        }
    }

    /// Acts on the messages the last event posted (a message may post further ones).
    /// Returns whether there was anything to act on (the screen must be redrawn then).
    fn process_messages(&mut self) -> bool {
        let mut any = false;
        for _ in 0..16 {
            let messages = self.ui.take_messages();
            if messages.is_empty() {
                break;
            }
            any = true;
            // A menu that closes without having chosen an item (Esc, F7, a click elsewhere)
            // returns to the editor, like Python's `focus(Globals.text_field)`.
            let mut chosen = false;
            for message in messages {
                if message != Msg::MenuClosed {
                    chosen = true;
                }
                match message {
                    Msg::Save => {
                        self.save();
                    }
                    Msg::RequestExit => self.request_exit(),
                    Msg::SaveAndExit => {
                        if self.save() {
                            self.ui.quit();
                        }
                    }
                    Msg::ExitNow => self.ui.quit(),
                    Msg::OpenFind => self.open_find(),
                    Msg::OpenReplace => self.open_replace(),
                    Msg::FindChanged => self.find_changed(),
                    Msg::FindEnter => {
                        let query = self.find_query();
                        if !query.text.is_empty() {
                            self.editor_mut().find_move(&query, false, false);
                        }
                    }
                    Msg::FindPrev => {
                        let query = self.find_query();
                        self.editor_mut().find_move(&query, false, true);
                    }
                    Msg::FindNext => {
                        let query = self.find_query();
                        self.editor_mut().find_move(&query, false, false);
                    }
                    Msg::CloseFind => self.close_find(),
                    Msg::Replace => self.replace(false),
                    Msg::ReplaceAll => self.replace(true),
                    Msg::CompletionPick(index) => self.editor_mut().pick_completion(index),
                    Msg::ToggleMenu => self.open_menu(),
                    Msg::MenuClosed => self.menu_closed(chosen),
                    Msg::Command(command) => self.run_command(command),
                    Msg::ShowHelp(page) => {
                        dialogs::help::open(&mut self.ui, page);
                    }
                    Msg::ShowAbout => self.show_about(),
                    Msg::GitRevert => self.show_restore_dialog(),
                    Msg::GitRevertConfirm => self.perform_git_revert(),
                    Msg::GitBlameToggle => self.toggle_git_blame(),
                    Msg::ExternalIgnore => self.external_ignore(),
                    Msg::ExternalReload => self.external_reload(),
                }
            }
        }
        any
    }

    /// Ctrl+S. Returns whether the file is safely on disk (a read-only file counts: there is
    /// nothing to lose). On a write error an error dialog is shown.
    fn save(&mut self) -> bool {
        let Some(editor) = self.ui.get_mut::<EditorView>(self.editor) else {
            return false;
        };
        // The marks known now decide which lines keep their trailing whitespace (as in Python,
        // a change made less than a tick ago has no mark yet).
        let rules = editor.save_rules();
        match editor.save(&rules) {
            Ok(()) => true,
            Err(error) => {
                let message = format!("Could not write '{}':\n{error}", editor.path().display());
                open_message_dialog::<Msg>(&mut self.ui, "Error saving file", &message, &[]);
                false
            }
        }
    }

    /// Esc (`handle_exit`, Requirement 26.1). The priority chain is, in order: close the
    /// completion; hide the find/replace toolbars; turn off git blame; show the
    /// unsaved-changes dialog; exit. The first step that applies is the only one taken.
    fn request_exit(&mut self) {
        // 1. Cancel the completion if it is active (the flag, which can outlive the popup, see
        //    `crate::completion`): the original text comes back and the Esc is used up.
        if self.editor().completion_active() {
            self.editor_mut().cancel_completion();
            return;
        }
        if self.find_visible {
            // 2. Hide both toolbars (`show_find_window = show_replace_window = False`). Unlike
            //    the Close button this does not select the match.
            self.set_bars(false, false);
            return;
        }
        // 3. Turn git blame off (`handle_toggle_git_blame`) and stop there.
        if self.editor().blame_active() {
            self.toggle_git_blame();
            return;
        }
        if self.editor().is_unsaved() {
            self.show_unsaved_changes_dialog();
        } else {
            self.ui.quit();
        }
    }

    // ---- find and replace --------------------------------------------------------------------

    fn editor_mut(&mut self) -> &mut EditorView {
        self.ui
            .get_mut::<EditorView>(self.editor)
            .expect("the editor widget lives as long as the app")
    }

    /// The query: the text of the find field and the state of *Match Case*.
    fn find_query(&self) -> FindQuery {
        let text = self
            .ui
            .get::<LineInput<Msg>>(self.bars.find_field)
            .map(LineInput::text)
            .unwrap_or_default();
        let match_case = self
            .ui
            .get::<Checkbox<Msg>>(self.bars.match_case)
            .is_some_and(Checkbox::checked);
        FindQuery { text, match_case }
    }

    fn replace_text(&self) -> String {
        self.ui
            .get::<LineInput<Msg>>(self.bars.replace_field)
            .map(LineInput::text)
            .unwrap_or_default()
    }

    /// Shows or hides the toolbars (they take rows only while shown).
    fn set_bars(&mut self, find: bool, replace: bool) {
        self.find_visible = find;
        self.replace_visible = replace;
        self.ui.set_visible(self.bars.find_bar, find);
        self.ui.set_visible(self.bars.replace_bar, replace);
        if let Some(keys) = self.ui.get_mut::<ToolbarKeys>(self.bars.root) {
            keys.set_replace_visible(replace);
        }
    }

    /// Focuses `field` and selects its text, so that typing replaces the previous query.
    fn focus_and_select_all(&mut self, field: WidgetId) {
        self.ui.focus(field);
        if let Some(input) = self.ui.get_mut::<LineInput<Msg>>(field) {
            input.select_all();
        }
    }

    /// Ctrl+F (`handle_find`): the find toolbar alone, the cursor on the next match (the one at
    /// the cursor counts), the query selected.
    fn open_find(&mut self) {
        self.set_bars(true, false);
        let query = self.find_query();
        let editor = self.editor_mut();
        editor.exit_selection();
        editor.find_move(&query, true, false);
        self.focus_and_select_all(self.bars.find_field);
    }

    /// Ctrl+R (`handle_replace`): like Ctrl+F, then the replace toolbar with its field selected
    /// (the find field stays selected too).
    fn open_replace(&mut self) {
        self.open_find();
        self.set_bars(true, true);
        self.focus_and_select_all(self.bars.replace_field);
    }

    /// The find field was edited or *Match Case* toggled (`handle_on_find_toolbar_input_changed`):
    /// unless the query matches nothing, go to the next match (the one at the cursor counts).
    /// The no-match style follows from the query before each frame.
    fn find_changed(&mut self) {
        let query = self.find_query();
        let editor = self.editor_mut();
        if query.text.is_empty() || editor.find_count(&query) > 0 {
            editor.find_move(&query, true, false);
        }
    }

    /// The Close button and Esc in a toolbar (`close_find_and_replace_toolbar`): select the match
    /// at or after the cursor, focus the editor, hide the toolbars.
    fn close_find(&mut self) {
        let query = self.find_query();
        self.editor_mut().find_select_at_cursor(&query);
        self.ui.focus(self.editor);
        self.set_bars(false, false);
    }

    /// Replace and Replace All.
    fn replace(&mut self, all: bool) {
        let query = self.find_query();
        let with = self.replace_text();
        if self.editor_mut().replace(&query, &with, all) == ReplaceOutcome::MindBlown {
            self.show_mind_blown();
        }
    }

    /// The "Mind = Blown" easter egg (Requirement 7.3): the find text equals the replace text,
    /// matches exist and *Match Case* is on. Opens the modal dialog and, when there is an event
    /// loop, starts its 0.2 s timer. A dialog that is already open is left alone (it is modal,
    /// so this cannot happen from the keyboard).
    fn show_mind_blown(&mut self) {
        if self.mind_blown.is_some() {
            return;
        }
        let id = self.next_animation_id;
        self.next_animation_id += 1;
        let mut egg = mind_blown::open(&mut self.ui, id);
        if let Some(handle) = self.handle.clone() {
            egg.animation
                .start(move |id| handle.post_user_event(AppEvent::Tick(id)).is_ok());
        }
        self.mind_blown = Some(egg);
    }

    // ---- menu and dialogs --------------------------------------------------------------------

    /// F7 (`handle_menu`) with the editor (or anything but the menu) focused: focuses the bar,
    /// which selects the first title and shows its drop-down with no item selected, as the
    /// Python `MenuContainer` does. The next F7 goes through the menu's toggle key and
    /// [`Msg::MenuClosed`].
    fn open_menu(&mut self) {
        self.menu.open(&mut self.ui, 0);
    }

    /// A menu closed. `chosen` tells whether an item was activated in the same batch of
    /// messages (the item's own message comes first). Without a choice the focus goes to the
    /// editor, unless a dialog opened in between. The bar itself stays on screen.
    fn menu_closed(&mut self, chosen: bool) {
        if !chosen && !self.ui.has_modal() {
            self.ui.focus(self.editor);
        }
    }

    /// An Edit menu item. The command runs on what had the focus before the menu opened: the
    /// editor, or (for the commands the toolbars' fields have too) a focused field of the
    /// find or replace toolbar, as in Python where the handlers act on the current buffer.
    fn run_command(&mut self, command: EditorCommand) {
        let Some(focused) = self.ui.focused() else {
            return;
        };
        if focused == self.editor {
            self.editor_mut().run_command(command);
            return;
        }
        let key = match command {
            EditorCommand::Undo => 'z',
            EditorCommand::Redo => 'y',
            EditorCommand::Cut => 'x',
            EditorCommand::Copy => 'c',
            EditorCommand::Paste => 'v',
            EditorCommand::SelectAll => 'a',
            _ => return,
        };
        if self.ui.get::<LineInput<Msg>>(focused).is_some() {
            self.ui
                .dispatch(Event::<AppEvent>::Key(Key::ctrl(KeyCode::Char(key))));
        }
    }

    /// Help > About: opens the dialog and, when there is an event loop, starts the 0.5 s timer.
    fn show_about(&mut self) {
        let id = self.next_animation_id;
        self.next_animation_id += 1;
        let mut about = about::open(&mut self.ui, id);
        if let Some(handle) = self.handle.clone() {
            about
                .animation
                .start(move |id| handle.post_user_event(AppEvent::Tick(id)).is_ok());
        }
        self.about = Some(about);
    }

    /// A tick of an animation (About or "Mind = Blown"): shows the next frame of the one with
    /// that id. Returns whether the screen changed.
    fn animation_tick(&mut self, id: u64) -> bool {
        let shown = if let Some(about) = self.about.as_mut() {
            about
                .animation
                .tick(id)
                .map(|frame| (about.label, frame.to_owned()))
        } else {
            None
        };
        let shown = shown.or_else(|| {
            let egg = self.mind_blown.as_mut()?;
            let frame = egg.animation.tick(id)?.to_owned();
            Some((egg.label, frame))
        });
        let Some((label, frame)) = shown else {
            return false;
        };
        if let Some(label) = self.ui.get_mut::<Label>(label) {
            label.set_text(&frame);
        }
        true
    }

    /// Stops the animations whose dialog is gone (closed by a button, Esc or a click): no timer
    /// thread and no wake-ups outlive a dialog.
    fn sync_animations(&mut self) {
        if let Some(about) = &mut self.about
            && !self.ui.is_float_open(about.dialog)
        {
            about.animation.stop();
            self.about = None;
        }
        if let Some(egg) = &mut self.mind_blown
            && !self.ui.is_float_open(egg.dialog)
        {
            egg.animation.stop();
            self.mind_blown = None;
        }
    }

    /// The worker reports that the file on disk differs from the saved text
    /// (`check_for_external_changes`). Returns whether the screen changed.
    ///
    /// The text on disk becomes the saved text at once, so the unsaved marker is computed
    /// against the new disk state; if the editor text also differs from it, the dialog opens.
    /// The event is dropped if it is stale (the saved text changed since the worker looked, say
    /// by a save) or if a dialog or menu is open (nothing is stacked; the worker looks again
    /// within 10 s).
    fn external_change(&mut self, change: ExternalChange) -> bool {
        if change.generation != self.shared.generation() || self.ui.has_modal() {
            return false;
        }
        let editor = self.editor_mut();
        editor.set_saved_text(change.disk);
        if editor.is_unsaved() {
            open_message_dialog(
                &mut self.ui,
                &format!("File content of '{}' has changed", self.file_name),
                "The file on disk has been externally modified.",
                &[
                    ("Ignore", Some(Msg::ExternalIgnore)),
                    ("Reload from disk", Some(Msg::ExternalReload)),
                ],
            );
        }
        true
    }

    /// Reads the file again for Ignore and Reload (the file may have changed while the dialog
    /// was open). `None` if it cannot be read: nothing changes then (Python would have used the
    /// empty text).
    fn reread_file(&self) -> Option<String> {
        file::read_file(self.editor().path()).ok()
    }

    /// "Ignore": the text stays, the saved text is the file as it is now.
    fn external_ignore(&mut self) {
        if let Some(text) = self.reread_file() {
            self.editor_mut().set_saved_text(Rope::from_str(&text));
        }
    }

    /// "Reload from disk": the text becomes the file as it is now, the cursor stays.
    fn external_reload(&mut self) {
        if let Some(text) = self.reread_file() {
            self.editor_mut().reload(&text);
        }
    }

    fn show_unsaved_changes_dialog(&mut self) {
        open_message_dialog(
            &mut self.ui,
            &format!("Unsaved changes in '{}'", self.file_name),
            "Unsaved changes will get lost if you exit without saving.",
            &[
                ("Go back", None),
                ("Save & Exit", Some(Msg::SaveAndExit)),
                ("Exit without saving", Some(Msg::ExitNow)),
            ],
        );
    }
}

impl App for AffeApp {
    type User = AppEvent;

    fn handle_event(&mut self, event: Event<AppEvent>) -> bool {
        if let Event::User(AppEvent::Highlight(reply)) = event {
            // Spans arrived: redraw if they changed anything on screen.
            return self
                .ui
                .get_mut::<EditorView>(self.editor)
                .is_some_and(|editor| editor.apply_highlight(reply));
        }
        if let Event::User(AppEvent::Tick(id)) = event {
            return self.animation_tick(id);
        }
        if let Event::User(AppEvent::ChessMove(_)) = event {
            // Answered by the chess UI of part B; no chess game is open yet.
            return false;
        }
        if let Event::User(AppEvent::GitInfo(snapshot)) = event {
            // Redraw only if the status bar, the prefix or the minimap would look different.
            return self.editor_mut().apply_git(snapshot);
        }
        if let Event::User(AppEvent::GitBlame(entries)) = event {
            return self.editor_mut().apply_blame(entries);
        }
        if let Event::User(AppEvent::GitRevertResult(ok)) = event {
            let redraw = self.git_revert_result(ok);
            self.publish_focus();
            return redraw;
        }
        let redraw = if let Event::User(AppEvent::ExternalChange(change)) = event {
            self.external_change(change)
        } else {
            self.ui.dispatch(event)
        };
        let messages = self.process_messages();
        self.show_pending_dialogs();
        self.sync_animations();
        self.publish_focus();
        messages || redraw
    }

    fn render(&mut self, buffer: &mut Buffer) -> Option<(u16, u16)> {
        self.sync_completion();
        self.sync_status();
        self.ui.render(buffer)
    }

    fn should_quit(&self) -> bool {
        self.ui.quit_requested()
    }
}

mod git_actions;

#[cfg(test)]
mod blame_tests;
#[cfg(test)]
mod completion_tests;
#[cfg(test)]
mod external_tests;
#[cfg(test)]
mod find_tests;
#[cfg(test)]
mod git_tests;
#[cfg(test)]
mod menu_tests;
#[cfg(test)]
mod mind_blown_tests;
#[cfg(test)]
mod tests;
