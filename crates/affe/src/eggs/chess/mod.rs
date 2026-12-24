//! The chess easter egg (`149165e:src/util/super_important_modules/module2.py` of the Python editor): `affe chess.py` shows a chess board
//! instead of the editor, and the user plays White against the engine of [`super::sunfish`].
//!
//! - [`game`]: the pure state of the game and the mouse state machine (click, click and drag and
//!   drop), no terminal in sight.
//! - [`board`]: the board widget, with the geometry of the Python window and the mapping of
//!   cells to squares.
//! - [`ui`]: the top bar, the hints panel, the colours and the layout.
//! - [`ChessApp`] (here) puts them together as a igel [`App`]: it feeds the mouse to the
//!   [`Game`], runs the [`Effect`]s on the engine thread and applies the answers, which arrive as
//!   [`AppEvent::ChessMove`].
//!
//! # When it is shown
//!
//! Python tested `Globals.file_path[::-1] == 'yp.ssehc'`, which is true only for the path
//! `chess.py` exactly as typed (not `./chess.py`, not `dir/chess.py`). Requirement 3.1 says the
//! *path ends in* `chess.py`; [`is_chess_path`] follows Python, see there.
//!
//! # Idle behaviour
//!
//! Nothing runs while the user thinks: the event loop blocks, the engine thread blocks on its
//! channel. While the engine searches, the loop still handles input (a resize, a click on
//! "Close" or Esc); the engine's answer wakes it through [`AppEvent::ChessMove`]. Leaving the game
//! cancels the search, which stops within microseconds.

use std::path::Path;

use igel::{
    App, Buffer, EventResult, FocusOnClick, InputEvent, KeyCode, Modifiers, Ui, event::Event,
};

use crate::app::AppEvent;
use crate::eggs::engine_thread::EngineClient;
use crate::eggs::sunfish::{Budget, Position};

pub mod board;
pub mod game;
pub mod ui;

#[cfg(test)]
mod tests;

pub use game::{BoardInput, Cell, Effect, Game, GameResult, Highlight, Phase};
use ui::{ChessMsg, ChessTopBar, ChessWidgets, HintsPanel};

/// Whether `path` opens the chess game instead of the editor.
///
/// Python compared the reversed path with `'yp.ssehc'` (`Globals.file_path[::-1] == 'yp.ssehc'`),
/// so only the path `chess.py` exactly as typed on the command line opened the game; `./chess.py`,
/// `games/chess.py` and `my_chess.py` opened the text editor. Requirement 3.1 words it as "a
/// file whose path ends in `chess.py`", but Python never matched by suffix (unlike the paint egg,
/// which used `startswith` on the reversed path), so this follows Python.
pub fn is_chess_path(path: &Path) -> bool {
    path.as_os_str() == "chess.py"
}

/// The part of the engine thread the game talks to (so that tests can script the engine).
pub trait Engine {
    /// Starts a search; returns its id, or `None` if there is no engine any more.
    fn think(&mut self, position: Position, history: Vec<Position>, budget: Budget) -> Option<u64>;

    /// Ends the search in progress; its answer is not posted.
    fn cancel(&mut self);
}

impl Engine for EngineClient {
    fn think(&mut self, position: Position, history: Vec<Position>, budget: Budget) -> Option<u64> {
        EngineClient::think(self, position, history, budget)
    }

    fn cancel(&mut self) {
        EngineClient::cancel(self);
    }
}

/// The chess screen as an application of igel's event loop.
pub struct ChessApp {
    ui: Ui<ChessMsg>,
    widgets: ChessWidgets,
    game: Game,
    engine: Option<Box<dyn Engine>>,
}

impl Default for ChessApp {
    fn default() -> Self {
        ChessApp::new()
    }
}

impl ChessApp {
    /// A new game without an engine (see [`ChessApp::set_engine`]).
    pub fn new() -> ChessApp {
        ChessApp::with_game(Game::new())
    }

    /// An application showing `game`.
    pub fn with_game(game: Game) -> ChessApp {
        let mut ui = Ui::new();
        let widgets = ui::build(&mut ui);
        ui.set_focus_on_click(FocusOnClick::Down);
        ui.set_tab_navigation(false);
        // Esc leaves the game (the only key binding of 149165e:src/util/super_important_modules/module2.py).
        ui.set_fallback(|event, ui| {
            let InputEvent::Key(key) = event else {
                return EventResult::Ignored;
            };
            if key.code == KeyCode::Esc && key.mods == Modifiers::NONE {
                ui.emit(ChessMsg::Exit);
                return EventResult::Handled;
            }
            EventResult::Ignored
        });
        ChessApp {
            ui,
            widgets,
            game,
            engine: None,
        }
    }

    /// Sets the engine that answers the user's moves.
    pub fn set_engine(&mut self, engine: Box<dyn Engine>) {
        self.engine = Some(engine);
    }

    /// The game.
    pub fn game(&self) -> &Game {
        &self.game
    }

    /// The widgets, for tests.
    pub fn ui(&self) -> &Ui<ChessMsg> {
        &self.ui
    }

    /// The ids of the widgets, for tests.
    pub fn widgets(&self) -> ChessWidgets {
        self.widgets
    }

    /// Stops the search in progress, if any.
    pub fn cancel_engine(&mut self) {
        if let Some(engine) = &mut self.engine {
            engine.cancel();
        }
    }

    /// Does what the game asked for with the engine.
    fn run_effects(&mut self, effects: Vec<Effect>) {
        for effect in effects {
            match effect {
                Effect::Cancel => self.cancel_engine(),
                Effect::Think { history, budget } => {
                    let id = history.last().copied().and_then(|position| {
                        self.engine
                            .as_mut()
                            .and_then(|engine| engine.think(position, history, budget))
                    });
                    match id {
                        Some(id) => self.game.engine_started(id),
                        None => self.game.engine_failed(),
                    }
                }
            }
        }
    }

    /// Acts on the messages the widgets posted. Returns whether there were any.
    fn process_messages(&mut self) -> bool {
        let messages = self.ui.take_messages();
        let any = !messages.is_empty();
        for message in messages {
            match message {
                ChessMsg::Board(input) => {
                    let effects = self.game.input(input);
                    self.run_effects(effects);
                }
                ChessMsg::ToggleEasy => {
                    let effects = self.game.toggle_easy();
                    self.run_effects(effects);
                }
                ChessMsg::ToggleHints => self.game.toggle_hints(),
                ChessMsg::Exit => {
                    self.cancel_engine();
                    self.ui.quit();
                }
            }
        }
        any
    }

    /// Copies the game into the widgets.
    fn sync_views(&mut self) {
        let view = board::BoardView {
            rows: self.game.rows(),
            last_move: self.game.last_move(),
            highlight: self.game.highlight(),
            message: self.game.message(),
        };
        let widgets = self.widgets;
        if let Some(board) = self.ui.get_mut::<board::BoardWidget>(widgets.board) {
            board.set_view(view);
        }
        if let Some(top) = self.ui.get_mut::<ChessTopBar>(widgets.top) {
            top.set_easy(self.game.easy());
        }
        if let Some(hints) = self.ui.get_mut::<HintsPanel>(widgets.hints) {
            hints.set_state(self.game.easy(), self.game.show_hints());
        }
    }
}

impl Drop for ChessApp {
    fn drop(&mut self) {
        // The engine client joins its thread on drop; ending the search first keeps that short.
        self.cancel_engine();
    }
}

impl App for ChessApp {
    type User = AppEvent;

    fn handle_event(&mut self, event: Event<AppEvent>) -> bool {
        match event {
            Event::User(AppEvent::ChessMove(reply)) => self.game.engine_reply(&reply),
            // Highlighter, timers and the rest belong to the editor.
            Event::User(_) => false,
            other => {
                let redraw = self.ui.dispatch(other);
                self.process_messages() || redraw
            }
        }
    }

    fn render(&mut self, buffer: &mut Buffer) -> Option<(u16, u16)> {
        self.sync_views();
        self.ui.render(buffer)
    }

    fn should_quit(&self) -> bool {
        self.ui.quit_requested()
    }
}
