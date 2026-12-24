//! The state of a chess game against the engine, without any terminal: the position and history,
//! the click and drag state machine of the board, and the result.
//!
//! This is the logic of `Board.mouse_handler` and `SunfishThread` of `149165e:src/util/super_important_modules/module2.py` and
//! `149165e:src/util/super_important_modules/module2_util.py`, redone as a pure state machine. It never talks to the engine; it hands the
//! requests it wants served to the caller as [`Effect`]s, and the caller gives the engine's answer
//! back with [`Game::engine_reply`].
//!
//! # Differences from the Python game
//!
//! - **Legal moves.** Python accepted any pseudo-legal move (`move in hist[-1].gen_moves()`), also
//!   one that left the own king capturable (the engine then took the king: "You lost"). A move is
//!   accepted here only if [`Position::is_legal`]. The game therefore ends when a side has no
//!   legal move: "You won" for the checkmated engine, "You lost" for the checkmated user (Python
//!   needed one more move of the user and the capture of the king for this), and a draw for a
//!   stalemate (Python had no such end and the engine played on, or crashed).
//! - **Selection.** Only the user's own pieces can be selected (Python highlighted any square it
//!   was clicked on, empty ones too, and a click on another square then failed as an invalid
//!   move). A click on a second square that is not a legal destination clears the selection, as in
//!   Python.
//! - **Last move.** The highlight of the engine's last move disappears when the user makes a move,
//!   not when the user tries one (Python cleared it also for a rejected move).
//! - **Drop without drag events.** A release on another square than the press counts as a drag and
//!   drop even if the terminal sent no motion in between (Python then ignored the release square).

use crate::eggs::engine_thread::ChessMove;
use crate::eggs::sunfish::{Budget, Move, Outcome, Position, row_col, square_at};

/// A square of the board as it is drawn: `col` 0 is the a-file, `row` 0 the top row (rank 8).
/// The user plays White, so the board is always drawn from White's side.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Cell {
    /// The file, 0 (`a`) to 7 (`h`).
    pub col: u8,
    /// The row from the top, 0 (rank 8) to 7 (rank 1).
    pub row: u8,
}

impl Cell {
    /// The cell of `col` and `row` (both 0 to 7), or `None` outside the board.
    pub fn new(col: i32, row: i32) -> Option<Cell> {
        ((0..8).contains(&col) && (0..8).contains(&row)).then_some(Cell {
            col: col as u8,
            row: row as u8,
        })
    }

    /// The cell of a square name such as `e2`.
    pub fn parse(name: &str) -> Option<Cell> {
        let [file, rank] = name.as_bytes() else {
            return None;
        };
        Cell::new(
            i32::from(*file) - i32::from(b'a'),
            8 - (i32::from(*rank) - i32::from(b'0')),
        )
    }

    /// The name of the square, `e2`.
    pub fn name(self) -> String {
        format!("{}{}", char::from(b'a' + self.col), 8 - self.row)
    }

    /// The square on the 120 square board of a position with White to move.
    pub fn square(self) -> usize {
        square_at(usize::from(self.row), usize::from(self.col))
    }

    /// The cell of a square of the 120 square board of a position with White to move.
    pub fn from_square(square: u8) -> Option<Cell> {
        let (row, col) = row_col(usize::from(square))?;
        Cell::new(col as i32, row as i32)
    }

    /// Whether the square is a dark one (Python: `(not y % 2 and x % 2) or (y % 2 and not x % 2)`).
    pub fn is_dark(self) -> bool {
        (self.col + self.row) % 2 == 1
    }
}

/// What the mouse did on the board; `None` is a position that is not on a square.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoardInput {
    /// The button went down.
    Down(Option<Cell>),
    /// The pointer moved with the button down.
    Drag(Option<Cell>),
    /// The button was released.
    Up(Option<Cell>),
}

/// How a game ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GameResult {
    /// The user mated the engine.
    Won,
    /// The engine mated the user.
    Lost,
    /// The side to move had no legal move and was not in check.
    Draw,
    /// The engine thread is gone: no answer will come.
    EngineFailed,
}

impl GameResult {
    /// The message below the board: Python's `You won` and `You lost`.
    pub fn message(self) -> &'static str {
        match self {
            GameResult::Won => "You won",
            GameResult::Lost => "You lost",
            GameResult::Draw => "Draw (stalemate)",
            GameResult::EngineFailed => "The engine stopped working",
        }
    }
}

/// What a [`Game`] asks its owner to do with the engine.
#[derive(Debug, Clone)]
pub enum Effect {
    /// Search a move: give the engine the request and report the id it returns with
    /// [`Game::engine_started`] (or [`Game::engine_failed`] if there is no engine).
    Think {
        /// The positions of the game so far; the last one is the position to move in (Black to
        /// move, the board rotated).
        history: Vec<Position>,
        /// The budget: depth 1 in easy mode, one second otherwise.
        budget: Budget,
    },
    /// Give up the search in progress: its answer is no longer wanted.
    Cancel,
}

/// Who has to act.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// The user moves.
    Playing,
    /// The engine searches; the id of its request once known. Input is ignored.
    Thinking(Option<u64>),
    /// The game is over. Input is ignored.
    Over(GameResult),
}

/// How a highlighted square is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Highlight {
    /// A piece is selected by clicking (`piece-style-click`).
    Click(Cell),
    /// The square under the pointer of a drag (`piece-style-drag`).
    Drag(Cell),
}

/// A pressed button that has not been released.
#[derive(Debug, Clone, Copy)]
struct Press {
    /// Where it went down.
    cell: Option<Cell>,
    /// The selected square at the time.
    prior: Option<Cell>,
}

/// A drag of a piece in progress.
#[derive(Debug, Clone, Copy)]
struct Drag {
    from: Cell,
    over: Option<Cell>,
}

/// The game state. See the [module documentation](self).
#[derive(Debug, Clone)]
pub struct Game {
    /// The positions of the game; the last one is current, from the view of the side to move
    /// (White on odd lengths).
    hist: Vec<Position>,
    /// The engine's last move, in drawn cells (Python's `opponent_move`).
    last_move: Option<(Cell, Cell)>,
    phase: Phase,
    easy: bool,
    show_hints: bool,
    selected: Option<Cell>,
    press: Option<Press>,
    drag: Option<Drag>,
}

impl Default for Game {
    fn default() -> Game {
        Game::new()
    }
}

impl Game {
    /// A new game: the initial position, the user (White) to move.
    pub fn new() -> Game {
        Game::with_position(Position::initial())
    }

    /// A game that starts from `position`, White (the upper case side) to move. For tests and
    /// puzzles.
    pub fn with_position(position: Position) -> Game {
        Game {
            hist: vec![position],
            last_move: None,
            phase: Phase::Playing,
            easy: false,
            show_hints: false,
            selected: None,
            press: None,
            drag: None,
        }
    }

    // ---- what the view draws ----------------------------------------------------------------

    /// The phase of the game.
    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// The result, if the game is over.
    pub fn result(&self) -> Option<GameResult> {
        match self.phase {
            Phase::Over(result) => Some(result),
            _ => None,
        }
    }

    /// Whether the engine is searching (Python's `move_in_progress`).
    pub fn is_thinking(&self) -> bool {
        matches!(self.phase, Phase::Thinking(_))
    }

    /// The text below the board: the result, or empty.
    pub fn message(&self) -> &'static str {
        self.result().map_or("", GameResult::message)
    }

    /// Easy mode: the engine searches only to depth 1 and the hints can be shown.
    pub fn easy(&self) -> bool {
        self.easy
    }

    /// Whether the hints are shown (they also need easy mode).
    pub fn show_hints(&self) -> bool {
        self.show_hints
    }

    /// The current position, as the side to move sees it.
    pub fn position(&self) -> &Position {
        self.hist.last().expect("the history is never empty")
    }

    /// The positions of the game so far.
    pub fn history(&self) -> &[Position] {
        &self.hist
    }

    /// The position with White at the bottom whoever is to move (Python's `print_rotated`).
    pub fn white_view(&self) -> Position {
        if self.hist.len() % 2 == 1 {
            *self.position()
        } else {
            self.position().rotate()
        }
    }

    /// The pieces to draw, row 0 on top: upper case for White, lower case for Black, `.` empty.
    pub fn rows(&self) -> [[u8; 8]; 8] {
        self.white_view().rows()
    }

    /// The engine's last move as the cells it moved from and to.
    pub fn last_move(&self) -> Option<(Cell, Cell)> {
        self.last_move
    }

    /// The square to draw in the click or drag colour.
    pub fn highlight(&self) -> Option<Highlight> {
        if let Some(drag) = self.drag {
            return drag.over.map(Highlight::Drag);
        }
        self.selected.map(Highlight::Click)
    }

    // ---- the mouse --------------------------------------------------------------------------

    /// Whether the user has a piece on `cell` (only meaningful while the user is to move).
    fn own_piece_at(&self, cell: Cell) -> bool {
        self.white_view().board[cell.square()].is_ascii_uppercase()
    }

    fn clear_input(&mut self) {
        self.selected = None;
        self.press = None;
        self.drag = None;
    }

    /// Feeds one mouse event of the board. Ignored while the engine thinks (the selection is
    /// dropped, as Python's `reset_current_piece_pos`) and after the end of the game.
    pub fn input(&mut self, input: BoardInput) -> Vec<Effect> {
        match self.phase {
            Phase::Playing => {}
            Phase::Thinking(_) => {
                self.clear_input();
                return Vec::new();
            }
            Phase::Over(_) => return Vec::new(),
        }
        match input {
            BoardInput::Down(cell) => {
                let prior = self.selected;
                self.press = Some(Press { cell, prior });
                self.drag = None;
                match cell {
                    // The first click selects a piece of the user.
                    Some(c) if prior.is_none() && self.own_piece_at(c) => self.selected = Some(c),
                    // A click beside the board deselects.
                    None => self.selected = None,
                    Some(_) => {}
                }
            }
            BoardInput::Drag(cell) => {
                let Some(press) = self.press else {
                    return Vec::new();
                };
                if let Some(drag) = &mut self.drag {
                    drag.over = cell;
                } else if let Some(from) = press.cell
                    && cell != press.cell
                    && self.own_piece_at(from)
                {
                    self.drag = Some(Drag { from, over: cell });
                }
            }
            BoardInput::Up(cell) => {
                let Some(press) = self.press.take() else {
                    return Vec::new();
                };
                let mut drag = self.drag.take();
                // A release elsewhere without motion events is a drop as well.
                if drag.is_none()
                    && let Some(from) = press.cell
                    && cell.is_some()
                    && cell != press.cell
                    && self.own_piece_at(from)
                {
                    drag = Some(Drag { from, over: cell });
                }
                if let Some(drag) = drag {
                    self.selected = None;
                    return match cell {
                        Some(to) => self.user_move(drag.from, to),
                        None => Vec::new(),
                    };
                }
                match (press.prior, press.cell) {
                    // The selected piece was clicked again: deselect.
                    (Some(prior), Some(c)) if prior == c => self.selected = None,
                    // Click, click: move.
                    (Some(prior), Some(c)) => {
                        self.selected = None;
                        return self.user_move(prior, c);
                    }
                    (Some(_), None) => self.selected = None,
                    // The first click: the selection (made on press) stays.
                    (None, _) => {}
                }
            }
        }
        Vec::new()
    }

    /// The user plays `from` to `to` if it is a legal move. Returns the request for the engine.
    fn user_move(&mut self, from: Cell, to: Cell) -> Vec<Effect> {
        let mv = Move {
            from: from.square() as u8,
            to: to.square() as u8,
        };
        let position = *self.position();
        if !position.is_legal(mv) {
            return Vec::new();
        }
        self.last_move = None;
        self.hist.push(position.make_move(mv));
        self.after_move(true)
    }

    /// Decides what comes after a move: the end of the game or the other side's turn.
    /// `by_user` tells who moved.
    fn after_move(&mut self, by_user: bool) -> Vec<Effect> {
        let position = *self.position();
        match (position.outcome(), by_user) {
            (Outcome::Ongoing, false) => {
                self.phase = Phase::Playing;
                Vec::new()
            }
            (Outcome::Ongoing, true) => {
                self.phase = Phase::Thinking(None);
                vec![Effect::Think {
                    history: self.hist.clone(),
                    budget: self.budget(),
                }]
            }
            (Outcome::Checkmate | Outcome::KingCaptured, true) => self.finish(GameResult::Won),
            (Outcome::Checkmate | Outcome::KingCaptured, false) => self.finish(GameResult::Lost),
            (Outcome::Stalemate, _) => self.finish(GameResult::Draw),
        }
    }

    fn finish(&mut self, result: GameResult) -> Vec<Effect> {
        self.phase = Phase::Over(result);
        self.clear_input();
        Vec::new()
    }

    fn budget(&self) -> Budget {
        if self.easy {
            Budget::easy()
        } else {
            Budget::standard()
        }
    }

    // ---- the engine -------------------------------------------------------------------------

    /// The engine accepted the request of the last [`Effect::Think`] under `id`.
    pub fn engine_started(&mut self, id: u64) {
        if let Phase::Thinking(slot) = &mut self.phase {
            *slot = Some(id);
        }
    }

    /// There was no engine to take the request: the game ends.
    pub fn engine_failed(&mut self) {
        if self.is_thinking() {
            self.finish(GameResult::EngineFailed);
        }
    }

    /// Applies the engine's answer. An answer to a request that is not the current one (stale) is
    /// ignored. Returns whether the answer was applied.
    pub fn engine_reply(&mut self, reply: &ChessMove) -> bool {
        if self.phase != Phase::Thinking(Some(reply.id)) {
            return false;
        }
        let position = *self.position();
        let Some(mv) = reply.mv else {
            // No move: the engine is mated or stalemated (the position says which).
            let result = match position.outcome() {
                Outcome::Checkmate | Outcome::KingCaptured => GameResult::Won,
                _ => GameResult::Draw,
            };
            self.finish(result);
            return true;
        };
        if !position.is_pseudo_legal(mv) {
            self.finish(GameResult::EngineFailed);
            return true;
        }
        // The engine searched from a rotated board: `displayed` is the move on the real one.
        self.last_move = reply
            .displayed()
            .and_then(|shown| Some((Cell::from_square(shown.from)?, Cell::from_square(shown.to)?)));
        self.hist.push(position.make_move(mv));
        self.after_move(false);
        true
    }

    // ---- the toolbar ------------------------------------------------------------------------

    /// Toggles easy mode. A search in progress is restarted with the new budget (Python read the
    /// flag between the depths of the search).
    pub fn toggle_easy(&mut self) -> Vec<Effect> {
        self.easy = !self.easy;
        if self.is_thinking() {
            self.phase = Phase::Thinking(None);
            return vec![
                Effect::Cancel,
                Effect::Think {
                    history: self.hist.clone(),
                    budget: self.budget(),
                },
            ];
        }
        Vec::new()
    }

    /// Toggles "Show Hints" (the checkbox of the hints panel, which only exists in easy mode).
    pub fn toggle_hints(&mut self) {
        self.show_hints = !self.show_hints;
    }
}
