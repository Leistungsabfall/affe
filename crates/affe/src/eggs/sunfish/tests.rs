use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use super::*;

fn fen(text: &str) -> Position {
    Position::from_fen(text).unwrap_or_else(|e| panic!("{text}: {e}"))
}

fn mv(text: &str) -> Move {
    Move::parse(text).unwrap()
}

/// The moves of `pos` as sorted `e2e4` strings in the frame of `pos`.
fn names(moves: &[Move]) -> Vec<String> {
    let mut names: Vec<String> = moves.iter().map(|m| m.render()).collect();
    names.sort();
    names
}

/// The legal moves of `pos` as seen by the player (Black's moves rotated back to the real board).
fn player_moves(pos: &Position, black: bool) -> Vec<String> {
    let moves: Vec<Move> = pos
        .legal_moves()
        .into_iter()
        .map(|m| if black { m.rotated() } else { m })
        .collect();
    names(&moves)
}

/// The positions of a game played from the start, one move at a time. Moves are written on the
/// real board (`e2e4`, `e7e5`, ...); Black's are rotated into the frame of the position.
fn play(moves: &[&str]) -> Vec<Position> {
    let mut history = vec![Position::initial()];
    for (ply, text) in moves.iter().enumerate() {
        let m = mv(text);
        let m = if ply % 2 == 1 { m.rotated() } else { m };
        let last = *history.last().unwrap();
        assert!(last.is_pseudo_legal(m), "{text} at ply {ply}");
        history.push(last.make_move(m));
    }
    history
}

fn perft(pos: &Position, depth: u32) -> u64 {
    let moves = pos.legal_moves();
    if depth <= 1 {
        return moves.len() as u64;
    }
    moves
        .into_iter()
        .map(|m| perft(&pos.make_move(m), depth - 1))
        .sum()
}

// ---- the board and the tables ---------------------------------------------------------------------

#[test]
fn the_initial_position_is_the_python_string_and_scores_zero() {
    let pos = Position::initial();
    assert_eq!(pos.board.len(), 120);
    assert_eq!(pos.score, 0);
    assert_eq!(Position::evaluate(&pos.board), INITIAL_EVALUATION);
    assert_eq!(pos.board[A1], b'R');
    assert_eq!(pos.board[H1], b'R');
    assert_eq!(pos.board[A8], b'r');
    assert_eq!(pos.board[H8], b'r');
    assert_eq!(pos.board[9], b'\n');
    assert_eq!(&pos.board[91..99], b"RNBQKBNR");
    assert_eq!(pos.rows()[0], *b"rnbqkbnr");
    assert_eq!(pos.rows()[7], *b"RNBQKBNR");
}

#[test]
fn the_padded_tables_hold_the_python_numbers() {
    // pst['P'] before padding starts with a zero row, then 78 83 86 ... (+ the piece value).
    assert_eq!(&PST[0][..21], &[0; 21]);
    assert_eq!(PST[0][21], 100);
    assert_eq!(PST[0][31], 100 + 78);
    assert_eq!(PST[0][38], 100 + 90);
    assert_eq!(PST[0][30], 0, "the padding column");
    assert_eq!(PST[0][39], 0);
    // The last row of the king table: 17 30 -3 -14 6 -1 40 18.
    assert_eq!(PST[5][91], 60000 + 17);
    assert_eq!(PST[5][98], 60000 + 18);
    assert_eq!(PST[5][99], 0);
    assert_eq!(PST[1][21], 280 - 66);
    assert_eq!(PST[2][21], 320 - 59);
    assert_eq!(PST[3][21], 479 + 35);
    assert_eq!(PST[4][24], 929 - 104);
    assert_eq!(MATE_LOWER, 50710);
    assert_eq!(MATE_UPPER, 69290);
}

#[test]
fn squares_parse_and_render_like_python() {
    assert_eq!(parse_square("a1"), Some(91));
    assert_eq!(parse_square("h1"), Some(98));
    assert_eq!(parse_square("a8"), Some(21));
    assert_eq!(parse_square("h8"), Some(28));
    assert_eq!(parse_square("e4"), Some(A1 + 4 - 30));
    assert_eq!(parse_square("i1"), None);
    assert_eq!(parse_square("a9"), None);
    assert_eq!(parse_square("e"), None);
    for square in [91, 98, 21, 28, 65] {
        assert_eq!(parse_square(&render_square(square)), Some(square));
    }
    assert_eq!(mv("e2e4").render(), "e2e4");
    assert_eq!(mv("e2e4").rotated().render(), "d7d5");
    assert_eq!(Move::parse("e2"), None);
    assert_eq!(Move::parse("e2e9"), None);
    assert_eq!(row_col(A8), Some((0, 0)));
    assert_eq!(row_col(H1), Some((7, 7)));
    assert_eq!(row_col(29), None);
    assert_eq!(square_at(7, 0), A1);
}

#[test]
fn rotating_twice_gives_the_same_position_and_the_score_is_kept_consistent() {
    let history = play(&["e2e4", "e7e5", "g1f3", "b8c6", "f1c4", "g8f6", "e1g1"]);
    for (ply, pos) in history.iter().enumerate() {
        assert_eq!(pos.rotate().rotate(), *pos);
        assert_eq!(pos.rotate().score, -pos.score);
        // The incremental score equals the one computed from the board (no castling capture
        // detection is involved in this game); the starting score 0 is 38 off the sum.
        let offset = if ply % 2 == 0 {
            INITIAL_EVALUATION
        } else {
            -INITIAL_EVALUATION
        };
        assert_eq!(
            pos.score,
            Position::evaluate(&pos.board) - offset,
            "ply {ply}"
        );
    }
}

// ---- move generation ------------------------------------------------------------------------------

#[test]
fn the_starting_position_has_exactly_20_legal_moves() {
    let pos = Position::initial();
    assert_eq!(pos.legal_moves().len(), 20);
    assert_eq!(pos.gen_moves().len(), 20, "no pseudo-legal extras either");
    let names = names(&pos.legal_moves());
    for expected in [
        "b1a3", "b1c3", "g1f3", "g1h3", "a2a3", "a2a4", "e2e3", "e2e4",
    ] {
        assert!(names.contains(&expected.to_owned()), "{expected}");
    }
    // The same for Black after any first move.
    let after = pos.make_move(mv("e2e4"));
    assert_eq!(after.legal_moves().len(), 20);
    assert_eq!(pos.outcome(), Outcome::Ongoing);
}

#[test]
fn perft_of_the_starting_position() {
    let pos = Position::initial();
    assert_eq!(perft(&pos, 1), 20);
    assert_eq!(perft(&pos, 2), 400);
    assert_eq!(perft(&pos, 3), 8902);
}

#[test]
fn perft_of_kiwipete_which_has_castling_pins_and_en_passant() {
    let pos = fen("r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1");
    assert_eq!(perft(&pos, 1), 48);
    assert_eq!(perft(&pos, 2), 2039);
}

#[test]
fn perft_of_a_rook_endgame_with_en_passant_and_discovered_checks() {
    let pos = fen("8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1");
    assert_eq!(perft(&pos, 1), 14);
    assert_eq!(perft(&pos, 2), 191);
    assert_eq!(perft(&pos, 3), 2812);
}

#[test]
fn kiwipete_to_three_plies() {
    let pos = fen("r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1");
    assert_eq!(perft(&pos, 3), 97862);
}

#[test]
fn a_king_cannot_move_into_check() {
    // The rook on d8 covers the d-file: Kd1 and Kd2 are pseudo-legal but not legal.
    let pos = fen("3rk3/8/8/8/8/8/8/4K3 w - - 0 1");
    let legal = names(&pos.legal_moves());
    assert_eq!(legal, ["e1e2", "e1f1", "e1f2"]);
    assert!(pos.is_pseudo_legal(mv("e1d1")));
    assert!(!pos.is_legal(mv("e1d1")));
    assert!(!pos.is_legal(mv("e1d2")));
    assert!(pos.is_legal(mv("e1f2")));
    // A moved-into-check position is one where the king can be taken.
    assert!(
        pos.make_move(mv("e1d1"))
            .gen_moves()
            .iter()
            .any(|&m| { pos.make_move(mv("e1d1")).value(m) >= MATE_LOWER })
    );
}

#[test]
fn a_pinned_piece_cannot_leave_the_line() {
    let pos = fen("4r1k1/8/8/8/8/8/4B3/4K3 w - - 0 1");
    let bishop: Vec<String> = names(&pos.legal_moves())
        .into_iter()
        .filter(|m| m.starts_with("e2"))
        .collect();
    assert!(bishop.is_empty(), "the bishop is pinned: {bishop:?}");
    assert!(pos.is_pseudo_legal(mv("e2d3")));
}

#[test]
fn castling_is_generated_when_the_path_is_free_and_the_rights_exist() {
    let pos = fen("4k3/8/8/8/8/8/8/R3K2R w KQ - 0 1");
    let legal = names(&pos.legal_moves());
    assert!(legal.contains(&"e1g1".to_owned()), "O-O");
    assert!(legal.contains(&"e1c1".to_owned()), "O-O-O");
    let after = pos.make_move(mv("e1g1"));
    // After O-O the rook is on f1: from the rotated board that is the square 119 - f1.
    assert_eq!(after.board[119 - parse_square("f1").unwrap()], b'r');
    assert_eq!(after.board[119 - parse_square("g1").unwrap()], b'k');
    assert_eq!(after.board[119 - parse_square("h1").unwrap()], b'.');
    assert_eq!(after.bc, [false, false], "White lost both rights");
    assert_eq!(usize::from(after.kp), 119 - parse_square("f1").unwrap());
}

#[test]
fn castling_needs_the_right() {
    // Only the queen side right: no O-O.
    let pos = fen("4k3/8/8/8/8/8/8/R3K2R w Q - 0 1");
    let legal = names(&pos.legal_moves());
    assert!(!legal.contains(&"e1g1".to_owned()));
    assert!(legal.contains(&"e1c1".to_owned()));
    assert!(!pos.is_pseudo_legal(mv("e1g1")));
    // No rights at all.
    let pos = fen("4k3/8/8/8/8/8/8/R3K2R w - - 0 1");
    assert!(!pos.is_pseudo_legal(mv("e1g1")));
    assert!(!pos.is_pseudo_legal(mv("e1c1")));
}

#[test]
fn the_rights_are_lost_when_the_rook_or_the_king_moves() {
    let pos = fen("r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1");
    // Rook out and back: the right is gone for good.
    let h = play_from(&pos, true, &["h1h2", "a8a7", "h2h1", "a7a8"]);
    let last = h.last().unwrap();
    assert!(!last.is_pseudo_legal(mv("e1g1")), "the h1 rook moved");
    assert!(
        last.is_pseudo_legal(mv("e1c1")),
        "the queen side right is intact"
    );
    // King out and back: no castling at all.
    let h = play_from(&pos, true, &["e1e2", "a8a7", "e2e1", "a7a8"]);
    let last = h.last().unwrap();
    assert!(!last.is_pseudo_legal(mv("e1g1")));
    assert!(!last.is_pseudo_legal(mv("e1c1")));
    // A rook that is captured takes the right with it: after Black's Rxh1 White may still castle
    // on the queen side only.
    let pos = fen("r3k2r/8/8/8/8/8/8/R3K2R b KQkq - 0 1");
    let h = play_from(&pos, false, &["h8h1"]);
    assert_eq!(
        h[1].wc,
        [true, false],
        "[queen side, king side] after the h1 rook was taken"
    );
}

/// The positions of a game that starts at `start`, where White (`white_first`) or Black moves
/// first. Moves are written on the real board.
fn play_from(start: &Position, white_first: bool, moves: &[&str]) -> Vec<Position> {
    let mut history = vec![*start];
    for (ply, text) in moves.iter().enumerate() {
        let m = mv(text);
        let m = if white_first == (ply % 2 == 0) {
            m
        } else {
            m.rotated()
        };
        let last = *history.last().unwrap();
        assert!(last.is_pseudo_legal(m), "{text} at ply {ply}");
        history.push(last.make_move(m));
    }
    history
}

#[test]
fn a_fen_of_the_starting_position_is_the_starting_position() {
    let start = fen("rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1");
    assert_eq!(start, Position::initial());
    assert!(Position::from_fen("").is_err());
    assert!(Position::from_fen("8/8/8 w").is_err());
    assert!(Position::from_fen("9/8/8/8/8/8/8/8 w").is_err());
    assert!(Position::from_fen("8/8/8/8/8/8/8/8 x").is_err());
    // Black to move: the board is rotated, the score negated, the en passant square rotated.
    let black = fen("rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq e3 0 1");
    let played = Position::initial().make_move(mv("e2e4"));
    assert_eq!(black.board, played.board);
    assert_eq!(black.ep, played.ep);
    assert_eq!(black.score, played.score);
}

#[test]
fn en_passant_is_generated_for_one_move_only_and_removes_the_pawn() {
    let history = play(&["e2e4", "a7a6", "e4e5", "d7d5"]);
    let pos = history.last().unwrap();
    assert!(pos.is_legal(mv("e5d6")), "exd6 e.p.");
    let after = pos.make_move(mv("e5d6"));
    // The captured pawn stood on d5 = 119 - d5 on the rotated board and is gone.
    assert_eq!(after.board[119 - parse_square("d5").unwrap()], b'.');
    assert_eq!(after.board[119 - parse_square("d6").unwrap()], b'p');
    assert_eq!(after.score, -(pos.score + pos.value(mv("e5d6"))));
    // One move later the right is gone.
    let later = play(&["e2e4", "a7a6", "e4e5", "d7d5", "h2h3", "h7h6"]);
    assert!(!later.last().unwrap().is_pseudo_legal(mv("e5d6")));
    // Only on the right square: the pawn on e5 cannot take on f6 when nothing is there.
    assert!(!pos.is_pseudo_legal(mv("e5f6")));
}

#[test]
fn a_pawn_promotes_to_a_queen_only() {
    let pos = fen("8/P6k/8/8/8/8/8/K7 w - - 0 1");
    let promotions: Vec<Move> = pos
        .legal_moves()
        .into_iter()
        .filter(|m| m.render() == "a7a8")
        .collect();
    assert_eq!(promotions.len(), 1, "one move, no choice of piece");
    let after = pos.make_move(promotions[0]);
    assert_eq!(after.board[119 - parse_square("a8").unwrap()], b'q');
    // Capturing promotion.
    let pos = fen("1r5k/P7/8/8/8/8/8/K7 w - - 0 1");
    let after = pos.make_move(mv("a7b8"));
    assert_eq!(after.board[119 - parse_square("b8").unwrap()], b'q');
}

#[test]
fn checkmate_stalemate_and_a_captured_king_are_detected() {
    // Fool's mate.
    let mate = fen("rnb1kbnr/pppp1ppp/8/4p3/6Pq/5P2/PPPPP2P/RNBQKBNR w KQkq - 1 3");
    assert!(mate.in_check());
    assert!(mate.legal_moves().is_empty());
    assert_eq!(mate.outcome(), Outcome::Checkmate);
    // Stalemate: Black has no move and is not in check.
    let stale = fen("7k/5Q2/6K1/8/8/8/8/8 b - - 0 1");
    assert!(!stale.in_check());
    assert_eq!(stale.outcome(), Outcome::Stalemate);
    // Check but not mate.
    let check = fen("4k3/8/8/8/8/8/4r3/4K3 w - - 0 1");
    assert!(check.in_check());
    assert_eq!(check.outcome(), Outcome::Ongoing);
    // A move into check lets the opponent take the king: "You lost" for the Python UI.
    let pos = fen("3rk3/8/8/8/8/8/8/4K3 w - - 0 1");
    let blunder = pos.make_move(mv("e1d1"));
    assert!(!blunder.king_captured());
    let taken = blunder.make_move(
        *blunder
            .gen_moves()
            .iter()
            .find(|&&m| blunder.value(m) >= MATE_LOWER)
            .unwrap(),
    );
    assert!(taken.king_captured());
    assert_eq!(taken.outcome(), Outcome::KingCaptured);
}

// ---- castling through, out of and into check -------------------------------------------------------

#[test]
fn castling_out_of_through_and_into_check_is_illegal() {
    // Black rook on e8 gives check: no castling at all.
    let pos = fen("4r1k1/8/8/8/8/8/8/R3K2R w KQ - 0 1");
    assert!(pos.in_check());
    assert!(pos.is_pseudo_legal(mv("e1g1")), "pseudo-legal ...");
    assert!(!pos.is_legal(mv("e1g1")), "... but out of check");
    assert!(!pos.is_legal(mv("e1c1")));
    // Black rook on f8 covers f1: O-O passes through check, O-O-O is fine.
    let pos = fen("5rk1/8/8/8/8/8/8/R3K2R w KQ - 0 1");
    assert!(!pos.is_legal(mv("e1g1")), "through check");
    assert!(pos.is_legal(mv("e1c1")));
    // Black rook on g8 covers g1: O-O ends in check.
    let pos = fen("6rk/8/8/8/8/8/8/R3K2R w KQ - 0 1");
    assert!(!pos.is_legal(mv("e1g1")), "into check");
    assert!(pos.is_legal(mv("e1c1")));
    // Black rook on d8 covers d1: O-O-O passes through check; O-O is fine.
    let pos = fen("3r2k1/8/8/8/8/8/8/R3K2R w KQ - 0 1");
    assert!(!pos.is_legal(mv("e1c1")));
    assert!(pos.is_legal(mv("e1g1")));
    // A rook on b8 covers b1, which the king does not cross: O-O-O is legal.
    let pos = fen("1r4k1/8/8/8/8/8/8/R3K2R w KQ - 0 1");
    assert!(pos.is_legal(mv("e1c1")));
    // Black's castling through the same checks (a rotated frame).
    let pos = fen("r3k2r/8/8/8/8/8/8/4R1K1 b kq - 0 1");
    assert!(!pos.is_legal(mv("e8g8").rotated()), "out of check from Re1");
    let pos = fen("r3k2r/8/8/8/8/8/8/5RK1 b kq - 0 1");
    assert!(!pos.is_legal(mv("e8g8").rotated()), "through check on f8");
    assert!(pos.is_legal(mv("e8c8").rotated()));
}

#[test]
fn the_player_sees_the_same_moves_for_black() {
    let history = play(&["e2e4"]);
    let black = history.last().unwrap();
    let moves = player_moves(black, true);
    assert_eq!(moves.len(), 20);
    assert!(moves.contains(&"e7e5".to_owned()));
    assert!(moves.contains(&"g8f6".to_owned()));
}

// ---- search ---------------------------------------------------------------------------------------

/// Plays the engine's move in the position of `fen`; `black` tells which side is to move.
fn best(fen_text: &str, depth: u32) -> (SearchResult, Move, Position) {
    let pos = fen(fen_text);
    let result = Searcher::new().think(&pos, &[pos], &Budget::depth(depth), None);
    let found = result.mv.expect("a move");
    (result, found, pos)
}

fn assert_mates(fen_text: &str, expected: &[&str]) {
    let black = fen_text.split_whitespace().nth(1) == Some("b");
    let (result, found, pos) = best(fen_text, 3);
    assert!(pos.is_legal(found), "{fen_text}: {found} is not legal");
    let real = if black { found.rotated() } else { found };
    assert!(
        expected.contains(&real.render().as_str()),
        "{fen_text}: found {real}, expected one of {expected:?}"
    );
    assert!(
        result.score >= MATE_LOWER,
        "{fen_text}: score {}",
        result.score
    );
    assert_eq!(pos.make_move(found).outcome(), Outcome::Checkmate);
}

#[test]
fn the_engine_finds_a_back_rank_mate_in_one() {
    assert_mates("6k1/5ppp/8/8/8/8/5PPP/R5K1 w - - 0 1", &["a1a8"]);
}

#[test]
fn the_engine_finds_scholars_mate() {
    assert_mates(
        "r1bqkb1r/pppp1ppp/2n2n2/4p2Q/2B1P3/8/PPPP1PPP/RNB1K1NR w KQkq - 4 4",
        &["h5f7"],
    );
}

#[test]
fn the_engine_finds_a_queen_mate_in_one() {
    // Qg7 and Qg8 both mate (the king on f7 protects them).
    assert_mates("7k/5K2/8/8/8/8/8/6Q1 w - - 0 1", &["g1g7", "g1g8"]);
}

#[test]
fn the_engine_finds_a_mate_in_one_as_black() {
    assert_mates("r5k1/8/8/8/8/8/5PPP/6K1 b - - 0 1", &["a8a1"]);
}

#[test]
fn the_engine_finds_a_mate_in_two() {
    // Two rooks ladder: 1.Ra7 (any) 2.Rb8#.
    let pos = fen("7k/8/8/8/8/8/R7/1R4K1 w - - 0 1");
    let result = Searcher::new().think(&pos, &[pos], &Budget::depth(4), None);
    assert!(result.score >= MATE_LOWER, "{}", result.score);
}

#[test]
fn the_engine_takes_a_hanging_queen() {
    let (_, found, _) = best("4k3/8/8/3q4/8/8/8/3RK3 w - - 0 1", 3);
    assert_eq!(found.render(), "d1d5");
}

#[test]
fn the_engine_has_no_move_when_the_game_is_over() {
    let mate = fen("rnb1kbnr/pppp1ppp/8/4p3/6Pq/5P2/PPPPP2P/RNBQKBNR w KQkq - 1 3");
    let result = Searcher::new().think(&mate, &[mate], &Budget::depth(2), None);
    assert!(result.score <= -MATE_LOWER, "{}", result.score);
    let stale = fen("7k/5Q2/6K1/8/8/8/8/8 b - - 0 1");
    let result = Searcher::new().think(&stale, &[stale], &Budget::depth(2), None);
    assert_eq!(result.score, 0, "stalemate is a draw");
}

/// Plays the engine against itself and checks that no move it returns is illegal.
#[test]
fn the_engine_never_plays_an_illegal_move() {
    let starts = [
        "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
        // Castling and check rich middlegame.
        "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
        "r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1",
        "4k3/8/8/8/8/8/8/R3K2R b K - 0 1",
        "3rk3/8/8/8/8/8/8/4K3 w - - 0 1",
    ];
    let mut searcher = Searcher::new();
    for start in starts {
        let mut pos = fen(start);
        let mut history = vec![pos];
        for ply in 0..24 {
            if pos.outcome() != Outcome::Ongoing {
                break;
            }
            let result = searcher.think(&pos, &history, &Budget::depth(2), None);
            let found = result
                .mv
                .unwrap_or_else(|| panic!("{start}: no move at ply {ply}"));
            assert!(
                pos.is_legal(found),
                "{start}: illegal move {found} at ply {ply} in {pos:?}"
            );
            pos = pos.make_move(found);
            history.push(pos);
        }
    }
}

#[test]
fn the_same_position_and_budget_give_the_same_move() {
    let pos = Position::initial();
    for budget in [Budget::depth(3), Budget::nodes(30_000)] {
        let a = Searcher::new().think(&pos, &[pos], &budget, None);
        let b = Searcher::new().think(&pos, &[pos], &budget, None);
        assert_eq!(
            (a.mv, a.score, a.depth, a.nodes),
            (b.mv, b.score, b.depth, b.nodes)
        );
        assert!(a.mv.is_some());
    }
}

#[test]
fn the_search_iterator_reports_every_depth_like_the_python_generator() {
    let pos = Position::initial();
    let mut searcher = Searcher::new();
    let depths: Vec<_> = searcher.search(&pos, &[pos]).take(3).collect();
    assert_eq!(depths.iter().map(|d| d.0).collect::<Vec<_>>(), [1, 2, 3]);
    assert!(depths.iter().all(|d| d.1.is_some()));
    let thought = Searcher::new().think(&pos, &[pos], &Budget::depth(3), None);
    assert_eq!(thought.mv, depths[2].1);
    assert_eq!(thought.score, depths[2].2);
}

#[test]
fn easy_mode_stops_after_depth_one() {
    let pos = Position::initial();
    let result = Searcher::new().think(&pos, &[pos], &Budget::easy(), None);
    assert_eq!(result.depth, 1);
    assert_eq!(result.stop, StopReason::Depth);
    assert!(result.mv.is_some());
}

#[test]
fn a_node_budget_stops_the_search_in_the_middle_of_a_depth() {
    let pos = fen("r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1");
    let start = Instant::now();
    let result = Searcher::new().think(&pos, &[pos], &Budget::nodes(5_000), None);
    assert!(result.mv.is_some(), "depth 1 is always finished");
    assert!(
        result.nodes <= 5_001 || result.depth == 1,
        "{}",
        result.nodes
    );
    assert!(start.elapsed() < Duration::from_secs(5));
    assert!(matches!(result.stop, StopReason::Nodes));
}

#[test]
fn a_time_budget_returns_promptly() {
    let pos = Position::initial();
    let budget = Budget {
        max_depth: 999,
        soft_time: None,
        hard_time: Some(Duration::from_millis(100)),
        max_nodes: None,
    };
    let start = Instant::now();
    let result = Searcher::new().think(&pos, &[pos], &budget, None);
    let took = start.elapsed();
    assert_eq!(result.stop, StopReason::HardTime);
    assert!(took < Duration::from_secs(3), "{took:?}");
    assert!(result.mv.is_some());
}

#[test]
fn a_set_cancel_flag_ends_the_search_at_once() {
    let pos = Position::initial();
    let cancel = AtomicBool::new(true);
    let start = Instant::now();
    let result = Searcher::new().think(&pos, &[pos], &Budget::standard(), Some(&cancel));
    assert_eq!(result.stop, StopReason::Cancelled);
    assert!(result.nodes <= 1024, "{}", result.nodes);
    assert!(start.elapsed() < Duration::from_secs(1));
}

#[test]
fn the_cancel_flag_stops_a_running_search_from_another_thread() {
    let pos = fen("r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1");
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&cancel);
    let worker = thread::spawn(move || {
        // No limit but the flag: this would run for minutes.
        let budget = Budget::depth(999);
        let start = Instant::now();
        let result = Searcher::new().think(&pos, &[pos], &budget, Some(&flag));
        (result, start.elapsed())
    });
    thread::sleep(Duration::from_millis(100));
    cancel.store(true, Ordering::Relaxed);
    let (result, took) = worker.join().unwrap();
    assert_eq!(result.stop, StopReason::Cancelled);
    assert!(took < Duration::from_secs(3), "{took:?}");
}

// ---- golden test against the Python module ---------------------------------------------------------

enum Case {
    Game(&'static [&'static str]),
    Fen(&'static str),
}

fn differential_cases() -> Vec<(u32, Case)> {
    vec![
        (5, Case::Game(&[])),
        (
            5,
            Case::Game(&["e2e4", "e7e5", "g1f3", "b8c6", "f1c4", "g8f6"]),
        ),
        (
            5,
            Case::Game(&["d2d4", "d7d5", "c2c4", "e7e6", "b1c3", "g8f6", "c1g5"]),
        ),
        (
            5,
            Case::Fen("r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1"),
        ),
        (
            5,
            Case::Fen("r1bqkb1r/pppp1ppp/2n2n2/4p2Q/2B1P3/8/PPPP1PPP/RNB1K1NR w KQkq - 4 4"),
        ),
        (6, Case::Fen("6k1/5ppp/8/8/8/8/5PPP/R5K1 w - - 0 1")),
        (6, Case::Fen("r5k1/8/8/8/8/8/5PPP/6K1 b - - 0 1")),
        (6, Case::Fen("7k/8/8/8/8/8/R7/1R4K1 w - - 0 1")),
        (6, Case::Fen("8/P6k/8/8/8/8/8/K7 w - - 0 1")),
        (6, Case::Fen("8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1")),
        (6, Case::Fen("r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1")),
        (
            5,
            Case::Fen("rnb1kbnr/pppp1ppp/8/4p3/6Pq/5P2/PPPPP2P/RNBQKBNR w KQkq - 1 3"),
        ),
    ]
}

/// The history a case stands for and the search depth, as the Rust side searches it.
fn case_history(case: &Case) -> Vec<Position> {
    match case {
        Case::Game(moves) => play(moves),
        Case::Fen(text) => vec![fen(text)],
    }
}

/// The golden table: `<position index> <depth> <move or -> <score> <nodes>`, one line per iterative
/// deepening step. Generated with the real `149165e:src/util/super_important_modules/sunfish.py` of
/// the Python implementation (see `tests/fixtures/README.md`) searching the positions of
/// [`differential_cases`].
const PYTHON_GOLDEN: &str = include_str!("../../../tests/fixtures/sunfish_golden.txt");

#[test]
fn the_rust_search_matches_the_python_search_depth_by_depth() {
    let mut expected = String::new();
    for (index, (depth, case)) in differential_cases().iter().enumerate() {
        let history = case_history(case);
        let pos = *history.last().unwrap();
        let mut searcher = Searcher::new();
        let mut depths = searcher.search(&pos, &history);
        while let Some((d, found, score)) = depths.next() {
            let text = found.map_or("-".to_owned(), |m| m.render());
            expected.push_str(&format!("{index} {d} {text} {score} {}\n", depths.nodes()));
            if d >= *depth {
                break;
            }
        }
    }
    assert_eq!(
        PYTHON_GOLDEN, expected,
        "Python (left) and Rust (right) searched differently"
    );
    assert!(PYTHON_GOLDEN.lines().count() >= 30);
}

// ---- speed ----------------------------------------------------------------------------------------

/// `cargo test -p affe --release -- --ignored --nocapture nodes_per_second`
#[test]
#[ignore = "a measurement, not a test"]
fn nodes_per_second() {
    let pos = Position::initial();
    let start = Instant::now();
    let result = Searcher::new().think(&pos, &[pos], &Budget::depth(6), None);
    let seconds = start.elapsed().as_secs_f64();
    eprintln!(
        "depth {} in {seconds:.2} s: {} nodes, {:.0} nodes/s",
        result.depth,
        result.nodes,
        result.nodes as f64 / seconds
    );
}
