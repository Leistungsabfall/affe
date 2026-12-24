//! Tests of the chess screen: the pure game, the geometry, the drawing, and the application driven
//! with mouse and keyboard events, with a scripted engine and with the real one.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use igel::{App, Event, KeyCode, Modifiers, MouseButton, MouseEvent, MouseKind};
use proptest::prelude::*;

use super::board::{self, cell_at, cell_origin, piece_glyph};
use super::game::{BoardInput, Cell, Effect, Game, GameResult, Highlight, Phase};
use super::ui::{self, ChessMsg};
use super::{ChessApp, Engine, is_chess_path};
use crate::app::AppEvent;
use crate::eggs::engine_thread::{self, ChessMove};
use crate::eggs::sunfish::{Budget, Move, Position, StopReason};
use crate::testutil::Harness;

// ---- helpers ------------------------------------------------------------------------------------

fn cell(name: &str) -> Cell {
    Cell::parse(name).unwrap_or_else(|| panic!("{name} is not a square"))
}

fn fen_game(fen: &str) -> Game {
    Game::with_position(Position::from_fen(fen).unwrap())
}

/// Press and release on `name`.
fn click(game: &mut Game, name: &str) -> Vec<Effect> {
    let c = Some(cell(name));
    let mut effects = game.input(BoardInput::Down(c));
    effects.extend(game.input(BoardInput::Up(c)));
    effects
}

/// Press on `from`, move to `to` (one drag event), release.
fn drag(game: &mut Game, from: &str, to: &str) -> Vec<Effect> {
    let mut effects = game.input(BoardInput::Down(Some(cell(from))));
    effects.extend(game.input(BoardInput::Drag(Some(cell(to)))));
    effects.extend(game.input(BoardInput::Up(Some(cell(to)))));
    effects
}

fn thinks(effects: &[Effect]) -> usize {
    effects
        .iter()
        .filter(|e| matches!(e, Effect::Think { .. }))
        .count()
}

/// The engine's answer for the request `id` that plays `display_move` (`e7e5`) on the real board.
/// The engine sees a rotated position, so its move is the rotated one.
fn reply(id: u64, display_move: &str) -> ChessMove {
    ChessMove {
        id,
        mv: Some(Move::parse(display_move).unwrap().rotated()),
        score: 0,
        depth: 1,
        nodes: 1,
        elapsed: Duration::ZERO,
        stop: StopReason::Depth,
    }
}

/// Makes the user's move `e2e4` in `game` by two clicks and gives the engine's id 1.
fn play_and_start(game: &mut Game, from: &str, to: &str) {
    click(game, from);
    let effects = click(game, to);
    assert_eq!(thinks(&effects), 1, "{from}{to} was not accepted");
    game.engine_started(1);
}

fn piece_at(game: &Game, name: &str) -> char {
    let c = cell(name);
    char::from(game.rows()[usize::from(c.row)][usize::from(c.col)])
}

// ---- cells and geometry -------------------------------------------------------------------------

#[test]
fn cell_names_round_trip_and_match_the_board_orientation() {
    for row in 0..8 {
        for col in 0..8 {
            let c = Cell::new(col, row).unwrap();
            assert_eq!(Cell::parse(&c.name()), Some(c));
            assert_eq!(Cell::from_square(c.square() as u8), Some(c));
        }
    }
    assert_eq!(cell("a8"), Cell { col: 0, row: 0 });
    assert_eq!(cell("h1"), Cell { col: 7, row: 7 });
    assert_eq!(cell("e2"), Cell { col: 4, row: 6 });
    assert!(Cell::parse("i1").is_none() && Cell::parse("a9").is_none());
    // a1 is a dark square, a8 a light one.
    assert!(cell("a1").is_dark() && !cell("a8").is_dark() && !cell("h1").is_dark());
}

#[test]
fn every_cell_of_a_square_maps_to_the_square() {
    for row in 0..8 {
        for col in 0..8 {
            let c = Cell::new(col, row).unwrap();
            let (ox, oy) = cell_origin(c);
            for dx in 0..7 {
                for dy in 0..3 {
                    assert_eq!(cell_at(i32::from(ox + dx), i32::from(oy + dy)), Some(c));
                }
            }
        }
    }
}

#[test]
fn the_offsets_are_four_columns_and_one_row() {
    assert_eq!(cell_origin(cell("a8")), (4, 1));
    assert_eq!(cell_origin(cell("h1")), (4 + 49, 1 + 21));
    assert_eq!(cell_at(4, 1), Some(cell("a8")));
    assert_eq!(cell_at(3, 1), None);
    assert_eq!(cell_at(4, 0), None);
    assert_eq!(cell_at(59, 22), Some(cell("h1")));
    assert_eq!(cell_at(60, 22), None);
    assert_eq!(cell_at(59, 25), None);
    assert_eq!(cell_at(-1, -1), None);
}

proptest! {
    /// The mapping is the Python formula `(x - 4) // 7`, `(y - 1) // 3` wherever it lies on the board.
    #[test]
    fn cell_at_is_the_python_formula(x in -5i32..80, y in -5i32..40) {
        let expected = Cell::new((x - 4).div_euclid(7), (y - 1).div_euclid(3));
        prop_assert_eq!(cell_at(x, y), expected);
    }
}

#[test]
fn the_glyphs_are_one_cell_wide() {
    for piece in *b"rnbqkpRNBQKP" {
        let glyph = piece_glyph(piece).unwrap();
        assert_eq!(igel::str_width(&glyph.to_string()), 1, "{glyph}");
    }
    assert_eq!(piece_glyph(b'.'), None);
}

#[test]
fn only_the_path_chess_py_opens_the_game() {
    // Python: `Globals.file_path[::-1] == 'yp.ssehc'`, an exact match of the path as typed.
    assert!(is_chess_path(Path::new("chess.py")));
    for path in [
        "./chess.py",
        "games/chess.py",
        "/tmp/a b/chess.py",
        "my_chess.py",
        "chess.pyc",
        "Chess.py",
        "chess.py.bak",
        "notes.txt",
    ] {
        assert!(!is_chess_path(Path::new(path)), "{path}");
    }
}

#[test]
fn the_stylesheet_has_the_python_colours() {
    let sheet = ui::chess_stylesheet();
    let rgb = |text: &str| igel::Color::parse(text).unwrap();
    let bg = |class: &str| sheet.style_for_class(class).bg;
    assert_eq!(sheet.style_for_class("white").fg, Some(rgb("#fff")));
    assert_eq!(sheet.style_for_class("black").fg, Some(rgb("#000")));
    assert_eq!(bg("piece-style-light"), Some(rgb("#aaa")));
    assert_eq!(bg("piece-style-dark"), Some(rgb("#888")));
    assert_eq!(bg("piece-style-click"), Some(rgb("#4c4")));
    assert_eq!(bg("piece-style-drag"), Some(rgb("#8c8")));
    assert_eq!(bg("piece-style-opponent-light"), Some(rgb("#4bf")));
    assert_eq!(bg("piece-style-opponent-dark"), Some(rgb("#49f")));
    assert_eq!(bg("background"), Some(rgb("#333")));
    let item = sheet.resolve("class:statusbar class:statusbar-item");
    assert_eq!((item.bg, item.bold), (Some(rgb("#666")), Some(true)));
}

// ---- the game: moving ---------------------------------------------------------------------------

#[test]
fn the_game_starts_with_white_to_move() {
    let game = Game::new();
    assert_eq!(game.phase(), Phase::Playing);
    assert_eq!(game.history().len(), 1);
    assert_eq!(piece_at(&game, "e1"), 'K');
    assert_eq!(piece_at(&game, "e8"), 'k');
    assert_eq!(piece_at(&game, "e4"), '.');
    assert_eq!(game.message(), "");
}

#[test]
fn click_then_click_moves_a_piece_and_asks_the_engine() {
    let mut game = Game::new();
    assert!(click(&mut game, "e2").is_empty());
    assert_eq!(game.highlight(), Some(Highlight::Click(cell("e2"))));
    let effects = click(&mut game, "e4");
    assert_eq!(thinks(&effects), 1);
    let Effect::Think { history, budget } = &effects[0] else {
        panic!("expected a search request");
    };
    assert_eq!(*budget, Budget::standard());
    assert_eq!(history.len(), 2);
    assert_eq!(history.last(), Some(game.position()));
    assert_eq!(game.phase(), Phase::Thinking(None));
    assert_eq!(game.highlight(), None);
    // Black to move, but the board is still drawn from White's side.
    assert_eq!(piece_at(&game, "e4"), 'P');
    assert_eq!(piece_at(&game, "e2"), '.');
}

#[test]
fn drag_and_drop_moves_a_piece() {
    let mut game = Game::new();
    game.input(BoardInput::Down(Some(cell("g1"))));
    assert_eq!(game.highlight(), Some(Highlight::Click(cell("g1"))));
    game.input(BoardInput::Drag(Some(cell("g2"))));
    // The square under the pointer is the highlighted one while dragging.
    assert_eq!(game.highlight(), Some(Highlight::Drag(cell("g2"))));
    game.input(BoardInput::Drag(Some(cell("f3"))));
    assert_eq!(game.highlight(), Some(Highlight::Drag(cell("f3"))));
    let effects = game.input(BoardInput::Up(Some(cell("f3"))));
    assert_eq!(thinks(&effects), 1);
    assert_eq!(piece_at(&game, "f3"), 'N');
    assert_eq!(piece_at(&game, "g1"), '.');
    assert_eq!(game.highlight(), None);
}

#[test]
fn a_release_on_another_square_without_motion_events_is_a_drop() {
    let mut game = Game::new();
    game.input(BoardInput::Down(Some(cell("d2"))));
    let effects = game.input(BoardInput::Up(Some(cell("d4"))));
    assert_eq!(thinks(&effects), 1);
    assert_eq!(piece_at(&game, "d4"), 'P');
}

#[test]
fn dropping_outside_the_board_cancels_the_move() {
    let mut game = Game::new();
    game.input(BoardInput::Down(Some(cell("e2"))));
    game.input(BoardInput::Drag(Some(cell("e3"))));
    game.input(BoardInput::Drag(None));
    assert_eq!(game.highlight(), None);
    assert!(game.input(BoardInput::Up(None)).is_empty());
    assert_eq!(piece_at(&game, "e2"), 'P');
    assert_eq!(game.history().len(), 1);
}

#[test]
fn an_illegal_move_is_rejected_and_clears_the_selection() {
    let mut game = Game::new();
    click(&mut game, "e2");
    assert!(click(&mut game, "e5").is_empty());
    assert_eq!(game.history().len(), 1);
    assert_eq!(game.highlight(), None);
    assert_eq!(game.phase(), Phase::Playing);
    // The same by drag and drop.
    assert!(drag(&mut game, "a1", "a5").is_empty());
    assert_eq!(game.history().len(), 1);
    assert_eq!(piece_at(&game, "a1"), 'R');
}

#[test]
fn the_king_cannot_move_into_check() {
    // The rook on d8 guards the d-file.
    let mut game = fen_game("3rk3/8/8/8/8/8/8/4K3 w - -");
    click(&mut game, "e1");
    assert!(click(&mut game, "d1").is_empty(), "Kd1 walks into the rook");
    assert_eq!(piece_at(&game, "e1"), 'K');
    click(&mut game, "e1");
    assert!(click(&mut game, "d2").is_empty(), "Kd2 as well");
    click(&mut game, "e1");
    assert_eq!(thinks(&click(&mut game, "f1")), 1, "Kf1 is fine");
}

#[test]
fn a_piece_pinned_to_the_king_cannot_move() {
    // The bishop on e2 is pinned by the rook on e8.
    let mut game = fen_game("4r1k1/8/8/8/8/8/4B3/4K3 w - -");
    click(&mut game, "e2");
    assert!(click(&mut game, "d3").is_empty());
    assert_eq!(piece_at(&game, "e2"), 'B');
    // The king may move out of the pin.
    click(&mut game, "e1");
    assert_eq!(thinks(&click(&mut game, "d1")), 1);
}

#[test]
fn a_move_that_leaves_the_king_in_check_is_rejected() {
    // White is in check from the rook on e8 and must answer it.
    let mut game = fen_game("4r1k1/8/8/8/8/8/P7/4K3 w - -");
    click(&mut game, "a2");
    assert!(
        click(&mut game, "a3").is_empty(),
        "the check is not answered"
    );
    click(&mut game, "e1");
    assert_eq!(thinks(&click(&mut game, "d1")), 1);
}

#[test]
fn only_own_pieces_can_be_selected() {
    let mut game = Game::new();
    click(&mut game, "e4");
    assert_eq!(game.highlight(), None, "an empty square");
    click(&mut game, "e7");
    assert_eq!(game.highlight(), None, "a piece of the engine");
    assert_eq!(game.history().len(), 1);
    // Dragging from an empty square or an enemy piece does nothing either.
    assert!(drag(&mut game, "e7", "e5").is_empty());
    assert!(drag(&mut game, "e4", "e5").is_empty());
    assert_eq!(game.history().len(), 1);
}

#[test]
fn clicking_the_selected_piece_again_deselects_it() {
    let mut game = Game::new();
    click(&mut game, "e2");
    assert!(game.highlight().is_some());
    click(&mut game, "e2");
    assert_eq!(game.highlight(), None);
    // The next click selects again.
    click(&mut game, "e2");
    assert_eq!(game.highlight(), Some(Highlight::Click(cell("e2"))));
}

#[test]
fn clicking_another_own_piece_clears_the_selection_without_a_move() {
    // As in Python, the second click is taken as the destination of a move, which is illegal.
    let mut game = Game::new();
    click(&mut game, "e2");
    assert!(click(&mut game, "d2").is_empty());
    assert_eq!(game.highlight(), None);
    assert_eq!(game.history().len(), 1);
}

#[test]
fn a_click_beside_the_board_deselects() {
    let mut game = Game::new();
    click(&mut game, "e2");
    game.input(BoardInput::Down(None));
    assert_eq!(game.highlight(), None);
    game.input(BoardInput::Up(None));
    assert_eq!(game.highlight(), None);
}

#[test]
fn input_is_ignored_while_the_engine_thinks() {
    let mut game = Game::new();
    play_and_start(&mut game, "e2", "e4");
    assert!(game.is_thinking());
    click(&mut game, "d2");
    assert!(click(&mut game, "d4").is_empty());
    assert_eq!(game.history().len(), 2);
    assert_eq!(game.highlight(), None);
    assert!(game.is_thinking());
}

// ---- the game: the engine -----------------------------------------------------------------------

#[test]
fn the_engines_answer_is_applied_and_its_move_remembered() {
    let mut game = Game::new();
    play_and_start(&mut game, "e2", "e4");
    assert!(game.engine_reply(&reply(1, "e7e5")));
    assert_eq!(game.phase(), Phase::Playing);
    assert_eq!(game.history().len(), 3);
    assert_eq!(game.last_move(), Some((cell("e7"), cell("e5"))));
    assert_eq!(piece_at(&game, "e5"), 'p');
    assert_eq!(piece_at(&game, "e7"), '.');
    assert_eq!(piece_at(&game, "e4"), 'P');
    // The user moves again, and the highlight of the engine's move is gone with it.
    play_and_start(&mut game, "g1", "f3");
    assert_eq!(game.last_move(), None);
}

#[test]
fn a_rejected_move_keeps_the_last_move_highlight() {
    let mut game = Game::new();
    play_and_start(&mut game, "e2", "e4");
    game.engine_reply(&reply(1, "e7e5"));
    click(&mut game, "a1");
    click(&mut game, "a5");
    assert_eq!(game.last_move(), Some((cell("e7"), cell("e5"))));
}

#[test]
fn a_stale_answer_is_ignored() {
    let mut game = Game::new();
    play_and_start(&mut game, "e2", "e4");
    assert!(!game.engine_reply(&reply(7, "e7e5")), "another id");
    assert!(game.is_thinking());
    assert_eq!(game.history().len(), 2);
    // An answer when nothing is awaited.
    let mut idle = Game::new();
    assert!(!idle.engine_reply(&reply(1, "e7e5")));
    assert_eq!(idle.history().len(), 1);
}

#[test]
fn an_answer_is_applied_once() {
    let mut game = Game::new();
    play_and_start(&mut game, "e2", "e4");
    assert!(game.engine_reply(&reply(1, "e7e5")));
    assert!(!game.engine_reply(&reply(1, "e7e5")));
    assert_eq!(game.history().len(), 3);
}

#[test]
fn the_game_after_the_start_works_without_an_id_for_nothing() {
    // The id of the request arrives right after the effect; before that nothing can match.
    let mut game = Game::new();
    click(&mut game, "e2");
    click(&mut game, "e4");
    assert_eq!(game.phase(), Phase::Thinking(None));
    assert!(!game.engine_reply(&reply(1, "e7e5")));
}

#[test]
fn the_user_wins_by_mating_the_engine() {
    let mut game = fen_game("6k1/5ppp/8/8/8/8/8/R5K1 w - -");
    click(&mut game, "a1");
    let effects = click(&mut game, "a8");
    assert!(effects.is_empty(), "no search against a mated engine");
    assert_eq!(game.result(), Some(GameResult::Won));
    assert_eq!(game.message(), "You won");
    // The game is over: the board does not react.
    click(&mut game, "g1");
    assert_eq!(game.highlight(), None);
    assert!(click(&mut game, "g2").is_empty());
}

#[test]
fn the_user_loses_when_the_engine_mates() {
    // After b3 Black plays Ra1, mate.
    let mut game = fen_game("r5k1/8/8/8/8/8/1P3PPP/6K1 w - -");
    play_and_start(&mut game, "b2", "b3");
    assert!(game.engine_reply(&reply(1, "a8a1")));
    assert_eq!(game.result(), Some(GameResult::Lost));
    assert_eq!(game.message(), "You lost");
    assert_eq!(game.last_move(), Some((cell("a8"), cell("a1"))));
    assert!(click(&mut game, "g1").is_empty());
}

#[test]
fn a_stalemate_is_a_draw() {
    let mut game = fen_game("7k/8/5K2/8/8/8/8/6Q1 w - -");
    click(&mut game, "g1");
    let effects = click(&mut game, "g6");
    assert!(effects.is_empty());
    assert_eq!(game.result(), Some(GameResult::Draw));
    assert_eq!(game.message(), "Draw (stalemate)");
}

#[test]
fn the_engine_stalemating_the_user_is_a_draw_too() {
    // Ka1 and Qb3 leave the king without a square, the pawn h2 is blocked, and it is no check.
    let mut game = fen_game("7k/8/4q3/8/8/7p/7P/1K6 w - -");
    play_and_start(&mut game, "b1", "a1");
    assert!(game.engine_reply(&reply(1, "e6b3")));
    assert_eq!(game.result(), Some(GameResult::Draw));
    assert_eq!(game.message(), "Draw (stalemate)");
}

#[test]
fn an_engine_without_a_move_ends_the_game() {
    let mut game = Game::new();
    play_and_start(&mut game, "e2", "e4");
    let mut none = reply(1, "e7e5");
    none.mv = None;
    assert!(game.engine_reply(&none));
    assert!(game.result().is_some());
}

#[test]
fn a_missing_engine_ends_the_game_with_a_message() {
    let mut game = Game::new();
    click(&mut game, "e2");
    click(&mut game, "e4");
    game.engine_failed();
    assert_eq!(game.result(), Some(GameResult::EngineFailed));
    assert_eq!(game.message(), "The engine stopped working");
}

// ---- the game: easy mode ------------------------------------------------------------------------

#[test]
fn easy_mode_searches_to_depth_one() {
    let mut game = Game::new();
    assert!(game.toggle_easy().is_empty());
    assert!(game.easy());
    click(&mut game, "e2");
    let effects = click(&mut game, "e4");
    let Effect::Think { budget, .. } = &effects[0] else {
        panic!("expected a search request");
    };
    assert_eq!(budget.max_depth, 1);
    assert_eq!(*budget, Budget::easy());
}

#[test]
fn toggling_easy_mode_while_thinking_restarts_the_search() {
    let mut game = Game::new();
    play_and_start(&mut game, "e2", "e4");
    let effects = game.toggle_easy();
    assert!(matches!(effects[0], Effect::Cancel));
    let Effect::Think {
        budget, history, ..
    } = &effects[1]
    else {
        panic!("expected a new search request");
    };
    assert_eq!(*budget, Budget::easy());
    assert_eq!(history.len(), 2);
    game.engine_started(2);
    // The answer of the old search (id 1) is stale, the new one counts.
    assert!(!game.engine_reply(&reply(1, "e7e5")));
    assert!(game.engine_reply(&reply(2, "c7c5")));
    assert_eq!(piece_at(&game, "c5"), 'p');
}

#[test]
fn hints_toggle_independently_of_easy_mode() {
    let mut game = Game::new();
    assert!(!game.show_hints());
    game.toggle_hints();
    assert!(game.show_hints());
    game.toggle_easy();
    game.toggle_easy();
    assert!(game.show_hints());
}

proptest! {
    /// Whatever the mouse does, the game keeps its invariants: it stays on odd length history
    /// while the user moves, a click selection sits on a piece of the user, and a request for the
    /// engine comes only with a move.
    #[test]
    fn random_mouse_input_keeps_the_invariants(
        inputs in proptest::collection::vec(
            (0u8..3, proptest::option::weighted(0.9, (0i32..8, 0i32..8))),
            0..60,
        ),
    ) {
        let mut game = Game::new();
        for (kind, at) in inputs {
            let c = at.and_then(|(col, row)| Cell::new(col, row));
            let input = match kind {
                0 => BoardInput::Down(c),
                1 => BoardInput::Drag(c),
                _ => BoardInput::Up(c),
            };
            let before = game.history().len();
            let effects = game.input(input);
            if thinks(&effects) > 0 {
                prop_assert_eq!(game.history().len(), before + 1);
                // The engine answers with the first legal move it has.
                let mv = game.position().legal_moves()[0];
                game.engine_started(1);
                let answer = ChessMove {
                    id: 1,
                    mv: Some(mv),
                    score: 0,
                    depth: 1,
                    nodes: 1,
                    elapsed: Duration::ZERO,
                    stop: StopReason::Depth,
                };
                prop_assert!(game.engine_reply(&answer));
            }
            if game.phase() == Phase::Playing {
                prop_assert_eq!(game.history().len() % 2, 1);
            }
            if let Some(Highlight::Click(c)) = game.highlight() {
                let piece = game.rows()[usize::from(c.row)][usize::from(c.col)];
                prop_assert!(piece.is_ascii_uppercase());
            }
        }
    }
}

// ---- the application ----------------------------------------------------------------------------

#[derive(Default)]
struct Log {
    /// The requests: `(position, history length, budget)`.
    thinks: Vec<(Position, usize, Budget)>,
    cancels: usize,
}

/// An engine that only records what it is asked.
#[derive(Clone, Default)]
struct FakeEngine(Rc<RefCell<Log>>);

impl Engine for FakeEngine {
    fn think(&mut self, position: Position, history: Vec<Position>, budget: Budget) -> Option<u64> {
        let mut log = self.0.borrow_mut();
        log.thinks.push((position, history.len(), budget));
        Some(log.thinks.len() as u64)
    }

    fn cancel(&mut self) {
        self.0.borrow_mut().cancels += 1;
    }
}

const WIDTH: u16 = 90;
const HEIGHT: u16 = 31;

struct Fixture {
    h: Harness<ChessApp>,
    log: Rc<RefCell<Log>>,
}

/// The screen cell at the middle of a square.
fn center(name: &str) -> (u16, u16) {
    let (x, y) = cell_origin(cell(name));
    // The board starts below the top bar.
    (x + 3, y + 1 + 1)
}

fn mouse(kind: MouseKind, (x, y): (u16, u16)) -> Event<AppEvent> {
    Event::Mouse(MouseEvent {
        kind,
        x,
        y,
        mods: Modifiers::NONE,
        time: Instant::now(),
    })
}

impl Fixture {
    fn new() -> Fixture {
        Fixture::with_game(Game::new())
    }

    fn with_game(game: Game) -> Fixture {
        let fake = FakeEngine::default();
        let log = Rc::clone(&fake.0);
        let mut app = ChessApp::with_game(game);
        app.set_engine(Box::new(fake));
        Fixture {
            h: Harness::new(app, WIDTH, HEIGHT),
            log,
        }
    }

    fn down(&mut self, at: (u16, u16)) {
        self.h.send(mouse(MouseKind::Down(MouseButton::Left), at));
    }

    fn drag_to(&mut self, at: (u16, u16)) {
        self.h.send(mouse(MouseKind::Drag(MouseButton::Left), at));
    }

    fn up(&mut self, at: (u16, u16)) {
        self.h.send(mouse(MouseKind::Up(MouseButton::Left), at));
    }

    /// A click on a square.
    fn click(&mut self, name: &str) {
        self.down(center(name));
        self.up(center(name));
    }

    /// A drag and drop from one square to another with a motion event in between.
    fn drag(&mut self, from: &str, to: &str) {
        self.down(center(from));
        self.drag_to(center(to));
        self.up(center(to));
    }

    fn game(&self) -> &Game {
        self.h.app.game()
    }

    /// The engine answers the newest request with `display_move`.
    fn answer(&mut self, display_move: &str) {
        let id = self.log.borrow().thinks.len() as u64;
        self.h
            .send(Event::User(AppEvent::ChessMove(reply(id, display_move))));
    }

    fn screen(&self) -> String {
        self.h.lines().join("\n")
    }
}

#[test]
fn the_start_screen_has_the_board_the_bars_and_no_hints() {
    let f = Fixture::new();
    let lines = f.h.lines();
    assert!(lines[0].starts_with(" chess.py"), "{:?}", lines[0]);
    assert!(
        lines[0].trim_end().ends_with("[ ] Easy mode    Close [x]"),
        "{:?}",
        lines[0]
    );
    assert!(lines[HEIGHT as usize - 1].starts_with(" Esc = Exit | Mouse click/drag = Move piece"));
    // The row of the pieces of rank 8: the label, then 7 columns for each square.
    let black: String = "♜♞♝♛♚♝♞♜"
        .chars()
        .map(|piece| format!("   {piece}   "))
        .collect();
    assert_eq!(lines[3].trim_end(), format!(" 8  {black}").trim_end());
    assert!(lines[3 + 6 * 3].starts_with(" 2     ♟"), "{:?}", lines[21]);
    assert!(lines[27].starts_with("       A      B      C      D      E      F      G      H"));
    assert_eq!(lines[29].trim(), "");
    assert!(lines.iter().all(|l| !l.contains("Show Hints")));
}

#[test]
fn the_start_screen_snapshot() {
    let f = Fixture::new();
    insta::assert_snapshot!("start", f.h.snapshot());
}

#[test]
fn a_selected_piece_is_shown_in_the_click_colour() {
    let mut f = Fixture::new();
    f.click("e2");
    insta::assert_snapshot!("selected_e2", f.h.snapshot());
}

#[test]
fn a_dragged_piece_highlights_the_square_under_the_pointer() {
    let mut f = Fixture::new();
    f.down(center("e2"));
    f.drag_to(center("e3"));
    let sheet = ui::chess_stylesheet();
    let style = f.h.tb.style_at(center("e3").0, center("e3").1);
    assert_eq!(style.bg, sheet.style_for_class("piece-style-drag").bg);
    let origin = f.h.tb.style_at(center("e2").0, center("e2").1);
    assert_eq!(origin.bg, sheet.style_for_class("piece-style-light").bg);
}

#[test]
fn the_engines_last_move_is_highlighted() {
    let mut f = Fixture::new();
    f.click("e2");
    f.click("e4");
    f.answer("e7e5");
    assert_eq!(f.game().phase(), Phase::Playing);
    insta::assert_snapshot!("opponent_move", f.h.snapshot());
}

#[test]
fn easy_mode_with_the_hints_shown() {
    let mut f = Fixture::new();
    // The "Easy mode" item, in the middle.
    f.down((70, 0));
    f.up((70, 0));
    assert!(f.game().easy());
    assert!(f.screen().contains("[x] Easy mode"));
    assert!(f.screen().contains("[ ] Show Hints"));
    assert!(!f.screen().contains("E2 -> E3"));
    // "Show Hints" is on the second row of the panel, which starts below the top bar.
    f.down((70, 2));
    f.up((70, 2));
    assert!(f.game().show_hints());
    let screen = f.screen();
    for hint in ui::HINTS {
        assert!(screen.contains(hint), "{hint}");
    }
    insta::assert_snapshot!("easy_mode_hints", f.h.snapshot());
}

#[test]
fn the_hints_panel_is_only_clickable_in_easy_mode() {
    let mut f = Fixture::new();
    f.down((70, 2));
    f.up((70, 2));
    assert!(!f.game().show_hints());
    f.down((70, 0));
    f.up((70, 0));
    // Outside the item: below it and right of it.
    f.down((70, 3));
    f.up((70, 3));
    f.down((64 + 16, 2));
    f.up((64 + 16, 2));
    assert!(!f.game().show_hints());
    f.down((64, 2));
    f.up((64, 2));
    assert!(f.game().show_hints());
    f.down((64 + 15, 2));
    assert!(!f.game().show_hints());
}

#[test]
fn the_game_over_message_is_shown_below_the_board() {
    let mut f = Fixture::with_game(fen_game("6k1/5ppp/8/8/8/8/8/R5K1 w - -"));
    f.click("a1");
    f.click("a8");
    assert_eq!(f.game().result(), Some(GameResult::Won));
    assert!(
        f.h.lines()[29].starts_with("  You won"),
        "{:?}",
        f.h.lines()
    );
    insta::assert_snapshot!("game_over_won", f.h.snapshot());
}

#[test]
fn clicks_play_a_move_and_the_engine_is_asked_with_the_whole_game() {
    let mut f = Fixture::new();
    f.click("e2");
    f.click("e4");
    {
        let log = f.log.borrow();
        assert_eq!(log.thinks.len(), 1);
        let (position, history, budget) = &log.thinks[0];
        assert_eq!(*history, 2);
        assert_eq!(*budget, Budget::standard());
        assert_eq!(
            position.rotate().board[Cell::parse("e4").unwrap().square()],
            b'P'
        );
    }
    // While the engine thinks the board is deaf.
    f.click("d2");
    f.click("d4");
    assert_eq!(f.log.borrow().thinks.len(), 1);
    assert_eq!(f.game().history().len(), 2);
    f.answer("e7e5");
    f.click("d2");
    f.click("d4");
    assert_eq!(f.log.borrow().thinks.len(), 2);
    assert_eq!(f.log.borrow().thinks[1].1, 4);
}

#[test]
fn a_drag_with_the_mouse_moves_a_piece() {
    let mut f = Fixture::new();
    f.drag("g1", "f3");
    assert_eq!(f.log.borrow().thinks.len(), 1);
    assert_eq!(piece_at(f.game(), "f3"), 'N');
}

#[test]
fn an_illegal_move_by_mouse_is_rejected() {
    let mut f = Fixture::new();
    f.click("e2");
    f.click("e5");
    f.drag("a1", "a3");
    assert!(f.log.borrow().thinks.is_empty());
    assert_eq!(f.game().history().len(), 1);
}

#[test]
fn a_press_beside_the_board_does_not_move_anything() {
    let mut f = Fixture::new();
    f.click("e2");
    // In the left margin of the board, and far right in the hints panel.
    f.down((1, 5));
    f.up((1, 5));
    assert_eq!(f.game().highlight(), None);
    f.click("e2");
    f.down((80, 10));
    f.up((80, 10));
    assert_eq!(f.game().highlight(), Some(Highlight::Click(cell("e2"))));
}

#[test]
fn the_wheel_and_the_other_buttons_do_nothing() {
    let mut f = Fixture::new();
    f.h.send(mouse(MouseKind::Down(MouseButton::Right), center("e2")));
    assert_eq!(f.game().highlight(), None);
    f.h.send(mouse(
        MouseKind::Wheel {
            direction: igel::WheelDirection::Down,
            count: 1,
        },
        center("e2"),
    ));
    assert_eq!(f.game().highlight(), None);
}

#[test]
fn toggling_easy_mode_while_thinking_cancels_and_restarts() {
    let mut f = Fixture::new();
    f.click("e2");
    f.click("e4");
    f.down((70, 0));
    f.up((70, 0));
    {
        let log = f.log.borrow();
        assert_eq!(log.cancels, 1);
        assert_eq!(log.thinks.len(), 2);
        assert_eq!(log.thinks[1].2, Budget::easy());
    }
    // The answer to the first request is stale.
    f.h.send(Event::User(AppEvent::ChessMove(reply(1, "e7e5"))));
    assert!(f.game().is_thinking());
    f.answer("e7e5");
    assert_eq!(f.game().phase(), Phase::Playing);
}

#[test]
fn a_short_game_to_a_loss() {
    // Fool's mate: 1. f3 e5 2. g4 Qh4#.
    let mut f = Fixture::new();
    f.click("f2");
    f.click("f3");
    f.answer("e7e5");
    f.drag("g2", "g4");
    assert_eq!(f.log.borrow().thinks.len(), 2);
    f.answer("d8h4");
    assert_eq!(f.game().result(), Some(GameResult::Lost));
    assert!(f.screen().contains("  You lost"));
    // The board stays as it was left, with the mating move highlighted, and takes no more moves.
    f.click("e1");
    f.click("f2");
    assert_eq!(f.log.borrow().thinks.len(), 2);
    insta::assert_snapshot!("game_over_lost", f.h.snapshot());
}

#[test]
fn a_missing_engine_is_reported_on_the_board() {
    let mut h = Harness::new(ChessApp::new(), WIDTH, HEIGHT);
    h.send(mouse(MouseKind::Down(MouseButton::Left), center("e2")));
    h.send(mouse(MouseKind::Up(MouseButton::Left), center("e2")));
    h.send(mouse(MouseKind::Down(MouseButton::Left), center("e4")));
    h.send(mouse(MouseKind::Up(MouseButton::Left), center("e4")));
    assert!(
        h.lines()
            .iter()
            .any(|l| l.contains("The engine stopped working"))
    );
}

// ---- leaving ------------------------------------------------------------------------------------

#[test]
fn esc_leaves_the_game() {
    let mut f = Fixture::new();
    assert!(!f.h.app.should_quit());
    f.h.press(KeyCode::Esc);
    assert!(f.h.app.should_quit());
}

#[test]
fn the_close_item_leaves_the_game() {
    let mut f = Fixture::new();
    // The gap between the two items does nothing.
    f.down((78, 0));
    f.up((78, 0));
    assert!(!f.h.app.should_quit());
    f.down((85, 0));
    f.up((85, 0));
    assert!(f.h.app.should_quit());
}

#[test]
fn other_keys_do_nothing() {
    let mut f = Fixture::new();
    for code in [
        KeyCode::Enter,
        KeyCode::Char('q'),
        KeyCode::Tab,
        KeyCode::F(7),
    ] {
        f.h.press(code);
    }
    f.h.ctrl('c');
    f.h.ctrl('s');
    assert!(!f.h.app.should_quit());
}

#[test]
fn leaving_during_a_search_cancels_it() {
    let mut f = Fixture::new();
    f.click("e2");
    f.click("e4");
    assert_eq!(f.log.borrow().cancels, 0);
    f.h.press(KeyCode::Esc);
    assert!(f.h.app.should_quit());
    assert_eq!(f.log.borrow().cancels, 1);
}

#[test]
fn the_screen_follows_a_resize() {
    let mut f = Fixture::new();
    f.h.resize(100, 33);
    let lines = f.h.lines();
    assert_eq!(lines.len(), 33);
    assert!(lines[0].trim_end().ends_with("Close [x]"));
    assert!(lines[32].starts_with(" Esc = Exit"));
    // Too small for the board: clipped, nothing panics.
    f.h.resize(40, 10);
    assert!(f.h.lines()[0].starts_with(" chess.py"));
    f.h.resize(5, 2);
    f.h.resize(90, 31);
    assert!(f.h.lines()[3].starts_with(" 8 "));
}

#[test]
fn events_of_the_editor_are_ignored() {
    let mut f = Fixture::new();
    let redraw = f.h.app.handle_event(Event::User(AppEvent::Tick(3)));
    assert!(!redraw);
}

// ---- with the real engine -----------------------------------------------------------------------

/// The real engine thread behind the [`Engine`] trait, limited to depth 2 so that a test needs
/// milliseconds (the budget the game asks for is a second).
struct Depth2(engine_thread::EngineClient);

impl Engine for Depth2 {
    fn think(
        &mut self,
        position: Position,
        history: Vec<Position>,
        _budget: Budget,
    ) -> Option<u64> {
        self.0.think(position, history, Budget::depth(2))
    }

    fn cancel(&mut self) {
        self.0.cancel();
    }
}

#[test]
fn the_real_engine_answers_a_move_by_mouse() {
    let (tx, rx) = mpsc::channel();
    let client = engine_thread::spawn(move |answer| tx.send(answer).is_ok());
    let mut app = ChessApp::new();
    app.set_engine(Box::new(Depth2(client)));
    let mut h = Harness::new(app, WIDTH, HEIGHT);
    for (from, to) in [("e2", "e4"), ("g1", "f3")] {
        h.send(mouse(MouseKind::Down(MouseButton::Left), center(from)));
        h.send(mouse(MouseKind::Up(MouseButton::Left), center(from)));
        h.send(mouse(MouseKind::Down(MouseButton::Left), center(to)));
        h.send(mouse(MouseKind::Up(MouseButton::Left), center(to)));
        assert!(h.app.game().is_thinking(), "{from}{to}");
        let answer = rx
            .recv_timeout(Duration::from_secs(20))
            .expect("the engine answers");
        h.send(Event::User(AppEvent::ChessMove(answer)));
        assert_eq!(h.app.game().phase(), Phase::Playing);
        let (from_cell, to_cell) = h.app.game().last_move().expect("the engine's move");
        // The engine's piece moved: black, and now on the highlighted square.
        let piece = h.app.game().rows()[usize::from(to_cell.row)][usize::from(to_cell.col)];
        assert!(piece.is_ascii_lowercase(), "{from_cell:?} {to_cell:?}");
    }
    assert_eq!(h.app.game().history().len(), 5);
}

#[test]
fn leaving_while_the_real_engine_thinks_is_prompt() {
    let (tx, _rx) = mpsc::channel();
    let client = engine_thread::spawn(move |answer| tx.send(answer).is_ok());
    let mut app = ChessApp::new();
    // The standard budget: one second of thinking at least.
    struct Standard(engine_thread::EngineClient);
    impl Engine for Standard {
        fn think(&mut self, p: Position, h: Vec<Position>, b: Budget) -> Option<u64> {
            self.0.think(p, h, b)
        }
        fn cancel(&mut self) {
            self.0.cancel();
        }
    }
    app.set_engine(Box::new(Standard(client)));
    let mut h = Harness::new(app, WIDTH, HEIGHT);
    for name in ["e2", "e4"] {
        h.send(mouse(MouseKind::Down(MouseButton::Left), center(name)));
        h.send(mouse(MouseKind::Up(MouseButton::Left), center(name)));
    }
    assert!(h.app.game().is_thinking());
    // Let the search start, then leave and drop the application, which joins the thread.
    std::thread::sleep(Duration::from_millis(50));
    let started = Instant::now();
    h.press(KeyCode::Esc);
    assert!(h.app.should_quit());
    drop(h);
    assert!(
        started.elapsed() < Duration::from_millis(500),
        "leaving took {:?}",
        started.elapsed()
    );
}

#[test]
fn the_messages_of_the_widgets_are_comparable() {
    assert_eq!(ChessMsg::Exit, ChessMsg::Exit);
    assert_ne!(ChessMsg::ToggleEasy, ChessMsg::ToggleHints);
    assert_eq!(board::BOARD_WIDTH, 64);
}
