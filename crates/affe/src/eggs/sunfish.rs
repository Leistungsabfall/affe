//! A Rust port of `sunfish`, the small chess engine of Thomas Ahle that the Python editor
//! shipped as `149165e:src/util/super_important_modules/sunfish.py` (the opponent of the chess easter egg).
//!
//! The port keeps the algorithms of the Python module line by line so that it plays the same moves
//! and visits the same number of nodes (the differential test in `tests.rs` checks that against
//! the Python file):
//!
//! - **Board.** A 120 byte board (`Position::board`) in the layout of the Python string: ten
//!   columns per row (a blank before the eight squares, a line break after them), two padding rows
//!   above and below. The side to move is always upper case and always moves "up" the board; after
//!   every move the position is [rotated](Position::rotate), so Black plays from a rotated board
//!   and a move found for Black must be rotated back (`119 - square`, see [`Move::rotated`]) to
//!   be shown.
//! - **Rules.** Pseudo-legal moves only ([`Position::gen_moves`]): the engine captures the king,
//!   which is the end of the game ([`Position::king_captured`]). Pawns promote to a queen only.
//!   There is no 50-move rule and no draw by repetition except the 3-fold test inside the search
//!   (the positions of the game so far are passed to the search). The castling rights and the "king
//!   passant" square `kp` (the squares the king left, crossed and reached, on which a capture
//!   counts as taking the king) make castling out of, through and into check capture the king.
//! - **Evaluation.** The piece-square tables, applied incrementally: [`Position::score`] is the
//!   value of the position for the side to move.
//! - **Search.** [`Searcher`]: iterative deepening MTD-bi with `bound`, a transposition table of
//!   score bounds (`tp_score`) and best moves (`tp_move`), null-move pruning, quiescence search
//!   and the stalemate/checkmate double check.
//!
//! On top of that this module has what the chess UI needs and Python did not have:
//! [`Position::legal_moves`] and [`Position::is_legal`] (moves that do not leave the own king
//! capturable), [`Position::outcome`], [`Position::from_fen`], and a [`Budget`] with a node limit, a
//! hard time limit and a cancel flag for [`Searcher::think`]. The Python UI accepted any
//! pseudo-legal move of the user (a move into check lost the game at once because the engine takes
//! the king); the Rust UI can use [`Position::is_legal`] instead.
//!
//! The module is pure: no threads, no UI, no clock except the optional time limit of a [`Budget`].
//! [`super::engine_thread`] runs it on a worker thread.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

// ---- piece-square tables ------------------------------------------------------------------------

/// The value of a piece (`piece`): P, N, B, R, Q, K.
const PIECE_VALUES: [i32; 6] = [100, 280, 320, 479, 929, 60000];

/// The `P` table of `pst` before padding (rank 8 first), without the piece value.
const RAW_P: [i32; 64] = [
    0, 0, 0, 0, 0, 0, 0, 0, 78, 83, 86, 73, 102, 82, 85, 90, 7, 29, 21, 44, 40, 31, 44, 7, -17, 16,
    -2, 15, 14, 0, 15, -13, -26, 3, 10, 9, 6, 1, 0, -23, -22, 9, 5, -11, -10, -2, 3, -19, -31, 8,
    -7, -37, -36, -14, 3, -31, 0, 0, 0, 0, 0, 0, 0, 0,
];

/// The `N` table of `pst` before padding (rank 8 first), without the piece value.
const RAW_N: [i32; 64] = [
    -66, -53, -75, -75, -10, -55, -58, -70, -3, -6, 100, -36, 4, 62, -4, -14, 10, 67, 1, 74, 73,
    27, 62, -2, 24, 24, 45, 37, 33, 41, 25, 17, -1, 5, 31, 21, 22, 35, 2, 0, -18, 10, 13, 22, 18,
    15, 11, -14, -23, -15, 2, 0, 2, 0, -23, -20, -74, -23, -26, -24, -19, -35, -22, -69,
];

/// The `B` table of `pst` before padding (rank 8 first), without the piece value.
const RAW_B: [i32; 64] = [
    -59, -78, -82, -76, -23, -107, -37, -50, -11, 20, 35, -42, -39, 31, 2, -22, -9, 39, -32, 41,
    52, -10, 28, -14, 25, 17, 20, 34, 26, 25, 15, 10, 13, 10, 17, 23, 17, 16, 0, 7, 14, 25, 24, 15,
    8, 25, 20, 15, 19, 20, 11, 6, 7, 6, 20, 16, -7, 2, -15, -12, -14, -15, -10, -10,
];

/// The `R` table of `pst` before padding (rank 8 first), without the piece value.
const RAW_R: [i32; 64] = [
    35, 29, 33, 4, 37, 33, 56, 50, 55, 29, 56, 67, 55, 62, 34, 60, 19, 35, 28, 33, 45, 27, 25, 15,
    0, 5, 16, 13, 18, -4, -9, -6, -28, -35, -16, -21, -13, -29, -46, -30, -42, -28, -42, -25, -25,
    -35, -26, -46, -53, -38, -31, -26, -29, -43, -44, -53, -30, -24, -18, 5, -2, -18, -31, -32,
];

/// The `Q` table of `pst` before padding (rank 8 first), without the piece value.
const RAW_Q: [i32; 64] = [
    6, 1, -8, -104, 69, 24, 88, 26, 14, 32, 60, -10, 20, 76, 57, 24, -2, 43, 32, 60, 72, 63, 43, 2,
    1, -16, 22, 17, 25, 20, -13, -6, -14, -15, -2, -5, -1, -10, -20, -22, -30, -6, -13, -11, -16,
    -11, -16, -27, -36, -18, 0, -19, -15, -15, -21, -38, -39, -30, -31, -13, -31, -36, -34, -42,
];

/// The `K` table of `pst` before padding (rank 8 first), without the piece value.
const RAW_K: [i32; 64] = [
    4, 54, 47, -99, -99, 60, 83, -62, -32, 10, 55, 56, 56, 55, 10, 3, -62, 12, -57, 44, -67, 28,
    37, -31, -55, 50, 11, -4, -19, 13, 0, -49, -55, -43, -52, -28, -51, -47, -8, -50, -47, -42,
    -43, -79, -64, -32, -29, -32, -4, 3, -14, -50, -57, -18, 13, 4, 17, 30, -3, -14, 6, -1, 40, 18,
];

/// The index of a piece letter (either case) in the tables: P, N, B, R, Q, K.
const fn piece_index(piece: u8) -> Option<usize> {
    match piece.to_ascii_uppercase() {
        b'P' => Some(0),
        b'N' => Some(1),
        b'B' => Some(2),
        b'R' => Some(3),
        b'Q' => Some(4),
        b'K' => Some(5),
        _ => None,
    }
}

/// The padded tables (`pst`): the piece value added to every entry, a zero column on each side of
/// the eight files, two blank rows above and below, so that they are indexed by board position.
const PST: [[i32; 120]; 6] = {
    let raw: [&[i32; 64]; 6] = [&RAW_P, &RAW_N, &RAW_B, &RAW_R, &RAW_Q, &RAW_K];
    let mut table = [[0; 120]; 6];
    let mut k = 0;
    while k < 6 {
        let mut row = 0;
        while row < 8 {
            let mut file = 0;
            while file < 8 {
                table[k][20 + row * 10 + 1 + file] = raw[k][row * 8 + file] + PIECE_VALUES[k];
                file += 1;
            }
            row += 1;
        }
        k += 1;
    }
    table
};

/// `pst[piece][square]` for an upper case piece letter.
#[inline]
fn pst(piece: u8, square: usize) -> i32 {
    piece_index(piece).map_or(0, |k| PST[k][square])
}

// ---- constants ----------------------------------------------------------------------------------

/// The squares a1, h1, a8, h8 of the 120 square board.
pub const A1: usize = 91;
/// See [`A1`].
pub const H1: usize = 98;
/// See [`A1`].
pub const A8: usize = 21;
/// See [`A1`].
pub const H8: usize = 28;

/// The initial board, as in the Python source.
const INITIAL: &str = concat!(
    "         \n",
    "         \n",
    " rnbqkbnr\n",
    " pppppppp\n",
    " ........\n",
    " ........\n",
    " ........\n",
    " ........\n",
    " PPPPPPPP\n",
    " RNBQKBNR\n",
    "         \n",
    "         \n",
);

/// The steps on the 120 square board: north (towards the opponent), east, south, west.
const N: i32 = -10;
const E: i32 = 1;
const S: i32 = 10;
const W: i32 = -1;

/// The move directions of a piece (`directions`), in the order the Python source lists them: the
/// order decides the order of the generated moves and so, through the stable sort, the search.
fn directions(piece: u8) -> &'static [i32] {
    const P: [i32; 4] = [N, N + N, N + W, N + E];
    const KNIGHT: [i32; 8] = [
        N + N + E,
        E + N + E,
        E + S + E,
        S + S + E,
        S + S + W,
        W + S + W,
        W + N + W,
        N + N + W,
    ];
    const B: [i32; 4] = [N + E, S + E, S + W, N + W];
    const R: [i32; 4] = [N, E, S, W];
    const QK: [i32; 8] = [N, E, S, W, N + E, S + E, S + W, N + W];
    match piece {
        b'P' => &P,
        b'N' => &KNIGHT,
        b'B' => &B,
        b'R' => &R,
        b'Q' | b'K' => &QK,
        _ => &[],
    }
}

/// The value of a king for the mate detection: a mate value must exceed 8 queens + 2 (rook +
/// knight + bishop), `MATE_LOWER` is the king minus ten queens and `MATE_UPPER` the king plus ten
/// queens. A mate in 3 scores `MATE_UPPER - 6`.
pub const MATE_LOWER: i32 = 60000 - 10 * 929;
/// See [`MATE_LOWER`].
pub const MATE_UPPER: i32 = 60000 + 10 * 929;

/// The maximum number of entries of a transposition table (`TABLE_SIZE`); a table that grows
/// beyond it is cleared. See [`Searcher::set_table_size`].
pub const TABLE_SIZE: usize = 10_000_000;

/// Quiescence search tries only moves worth at least this much (`QS_LIMIT`).
pub const QS_LIMIT: i32 = 219;
/// The binary search of the score stops when the bounds are this close (`EVAL_ROUGHNESS`).
pub const EVAL_ROUGHNESS: i32 = 13;
/// Whether positions already played count as draws inside the search (`DRAW_TEST`).
pub const DRAW_TEST: bool = true;

// ---- moves and squares ----------------------------------------------------------------------------

/// A move: the source and destination square on the 120 square board of the position it is made
/// in (the Python tuple `(i, j)`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Move {
    /// The square moved from.
    pub from: u8,
    /// The square moved to.
    pub to: u8,
}

impl Move {
    fn new(from: i32, to: i32) -> Move {
        Move {
            from: from as u8,
            to: to as u8,
        }
    }

    /// The same move seen from the other side of the board (`119 - square`): the move the engine
    /// finds from a rotated position, as the opponent displays it.
    pub fn rotated(self) -> Move {
        Move {
            from: 119 - self.from,
            to: 119 - self.to,
        }
    }

    /// Parses `e2e4` (the Python `parse` of both halves). Squares are those of the unrotated board.
    pub fn parse(text: &str) -> Option<Move> {
        if text.len() != 4 || !text.is_ascii() {
            return None;
        }
        Some(Move {
            from: parse_square(&text[..2])? as u8,
            to: parse_square(&text[2..])? as u8,
        })
    }

    /// `e2e4`: the squares as [`render_square`] writes them.
    pub fn render(self) -> String {
        format!(
            "{}{}",
            render_square(usize::from(self.from)),
            render_square(usize::from(self.to))
        )
    }
}

impl fmt::Display for Move {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.render())
    }
}

/// `parse(c)`: the board index of a square name like `e2`; `None` if it is not a square.
pub fn parse_square(name: &str) -> Option<usize> {
    let [file, rank] = name.as_bytes() else {
        return None;
    };
    if !(b'a'..=b'h').contains(file) || !(b'1'..=b'8').contains(rank) {
        return None;
    }
    Some(A1 + usize::from(file - b'a') - 10 * usize::from(rank - b'1'))
}

/// `render(i)`: the name of a board index. Indexes outside the board give names outside `a1`..`h8`
/// (as in Python).
pub fn render_square(square: usize) -> String {
    let offset = square as i32 - A1 as i32;
    let (rank, file) = (offset.div_euclid(10), offset.rem_euclid(10));
    let file = char::from(b'a'.wrapping_add(file as u8));
    format!("{file}{}", -rank + 1)
}

/// The board index of the square in `row` (0 is the top row, rank 8 of an unrotated board) and
/// `col` (0 is the a-file), both 0 to 7.
pub fn square_at(row: usize, col: usize) -> usize {
    A8 + 10 * row + col
}

/// The inverse of [`square_at`]: `(row, col)` of a square on the board, `None` for padding.
pub fn row_col(square: usize) -> Option<(usize, usize)> {
    let (row, col) = (square.checked_sub(A8)? / 10, square.checked_sub(A8)? % 10);
    (row < 8 && col < 8).then_some((row, col))
}

// ---- positions ----------------------------------------------------------------------------------

/// A state of a chess game (`Position`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Position {
    /// The 120 byte board: `.` for an empty square, upper case for the side to move.
    pub board: [u8; 120],
    /// The evaluation for the side to move.
    pub score: i32,
    /// The castling rights of the side to move: `[west/queen side, east/king side]`.
    pub wc: [bool; 2],
    /// The castling rights of the opponent: `[west/king side, east/queen side]` of the rotated
    /// board.
    pub bc: [bool; 2],
    /// The en passant square (0 for none).
    pub ep: u8,
    /// The king passant square (0 for none): the middle square of the castling that just
    /// happened.
    pub kp: u8,
}

impl Position {
    /// The starting position of a game, White to move.
    pub fn initial() -> Position {
        let mut board = [b' '; 120];
        board.copy_from_slice(INITIAL.as_bytes());
        Position {
            board,
            score: 0,
            wc: [true, true],
            bc: [true, true],
            ep: 0,
            kp: 0,
        }
    }

    /// The pseudo-legal moves of the side to move, in the order of the Python generator: by source
    /// square, then by direction. Includes moves that leave the own king capturable and, as the
    /// last two "moves" of a castling, the move of the king (`(king, king ± 2)`).
    pub fn gen_moves(&self) -> Vec<Move> {
        let mut moves = Vec::with_capacity(48);
        self.gen_moves_into(&mut moves);
        moves
    }

    /// Appends the moves of [`gen_moves`](Position::gen_moves) to `out`.
    pub fn gen_moves_into(&self, out: &mut Vec<Move>) {
        let board = &self.board;
        let (ep, kp) = (i32::from(self.ep), i32::from(self.kp));
        for i in 0..120usize {
            let p = board[i];
            if !p.is_ascii_uppercase() {
                continue;
            }
            let i = i as i32;
            for &d in directions(p) {
                let mut j = i + d;
                loop {
                    let q = board[j as usize];
                    // Stay inside the board, and off friendly pieces.
                    if q.is_ascii_whitespace() || q.is_ascii_uppercase() {
                        break;
                    }
                    // Pawn move, double move and capture.
                    if p == b'P' && (d == N || d == N + N) && q != b'.' {
                        break;
                    }
                    if p == b'P'
                        && d == N + N
                        && (i < A1 as i32 + N || board[(i + N) as usize] != b'.')
                    {
                        break;
                    }
                    if p == b'P'
                        && (d == N + W || d == N + E)
                        && q == b'.'
                        && j != ep
                        && j != kp
                        && j != kp - 1
                        && j != kp + 1
                    {
                        break;
                    }
                    out.push(Move::new(i, j));
                    // Stop crawlers from sliding, and sliding after captures.
                    if matches!(p, b'P' | b'N' | b'K') || q.is_ascii_lowercase() {
                        break;
                    }
                    // Castling, by sliding the rook next to the king.
                    if i == A1 as i32 && board[(j + E) as usize] == b'K' && self.wc[0] {
                        out.push(Move::new(j + E, j + W));
                    }
                    if i == H1 as i32 && board[(j + W) as usize] == b'K' && self.wc[1] {
                        out.push(Move::new(j + W, j + E));
                    }
                    j += d;
                }
            }
        }
    }

    /// Rotates the board, preserving en passant (`rotate`).
    pub fn rotate(&self) -> Position {
        let mut board = self.board;
        board.reverse();
        for c in &mut board {
            *c = swap_case(*c);
        }
        Position {
            board,
            score: -self.score,
            wc: self.bc,
            bc: self.wc,
            ep: if self.ep != 0 { 119 - self.ep } else { 0 },
            kp: if self.kp != 0 { 119 - self.kp } else { 0 },
        }
    }

    /// Like [`rotate`](Position::rotate), but clears `ep` and `kp` (`nullmove`).
    pub fn nullmove(&self) -> Position {
        let mut rotated = self.rotate();
        rotated.ep = 0;
        rotated.kp = 0;
        rotated
    }

    /// Makes `mv` and rotates the result, so that it is ready for the next player (`move`).
    pub fn make_move(&self, mv: Move) -> Position {
        let (i, j) = (usize::from(mv.from), usize::from(mv.to));
        let p = self.board[i];
        let mut board = self.board;
        let (mut wc, mut bc, mut ep, mut kp) = (self.wc, self.bc, 0u8, 0u8);
        let score = self.score + self.value(mv);
        // Actual move.
        board[j] = board[i];
        board[i] = b'.';
        // Castling rights: we move the rook or capture the opponent's.
        if i == A1 {
            wc[0] = false;
        }
        if i == H1 {
            wc[1] = false;
        }
        if j == A8 {
            bc[1] = false;
        }
        if j == H8 {
            bc[0] = false;
        }
        // Castling.
        if p == b'K' {
            wc = [false, false];
            if i.abs_diff(j) == 2 {
                let middle = (i + j) / 2;
                kp = middle as u8;
                board[if j < i { A1 } else { H1 }] = b'.';
                board[middle] = b'R';
            }
        }
        // Pawn promotion, double move and en passant capture.
        if p == b'P' {
            if (A8..=H8).contains(&j) {
                board[j] = b'Q';
            }
            if j as i32 - i as i32 == 2 * N {
                ep = (i as i32 + N) as u8;
            }
            if j == usize::from(self.ep) {
                board[j + S as usize] = b'.';
            }
        }
        Position {
            board,
            score,
            wc,
            bc,
            ep,
            kp,
        }
        .rotate()
    }

    /// The change of the score that `mv` brings (`value`), for the side that makes it.
    pub fn value(&self, mv: Move) -> i32 {
        let (i, j) = (usize::from(mv.from), usize::from(mv.to));
        let (p, q) = (self.board[i], self.board[j]);
        // Actual move.
        let mut score = pst(p, j) - pst(p, i);
        // Capture.
        if q.is_ascii_lowercase() {
            score += pst(q.to_ascii_uppercase(), 119 - j);
        }
        // Castling check detection.
        if (j as i32 - i32::from(self.kp)).abs() < 2 {
            score += pst(b'K', 119 - j);
        }
        // Castling.
        if p == b'K' && i.abs_diff(j) == 2 {
            score += pst(b'R', (i + j) / 2);
            score -= pst(b'R', if j < i { A1 } else { H1 });
        }
        // Special pawn stuff.
        if p == b'P' {
            if (A8..=H8).contains(&j) {
                score += pst(b'Q', j) - pst(b'P', j);
            }
            if j == usize::from(self.ep) {
                score += pst(b'P', 119 - (j + S as usize));
            }
        }
        score
    }

    /// Whether the side to move has lost its king: `score <= -MATE_LOWER`, the termination test of
    /// the search and the "You lost" / "You won" test of the Python UI.
    pub fn king_captured(&self) -> bool {
        self.score <= -MATE_LOWER
    }

    /// The evaluation of a board from the point of view of the upper case side, computed from the
    /// board alone. The initial position is *defined* to score 0 in Python, but this sum gives
    /// [`INITIAL_EVALUATION`] for it (the tables are not exactly symmetrical); `score` is this sum
    /// minus that offset for White and plus it for a rotated board, unless a capture on the king
    /// passant squares was in the game.
    pub fn evaluate(board: &[u8; 120]) -> i32 {
        board
            .iter()
            .enumerate()
            .map(|(i, &c)| {
                if c.is_ascii_uppercase() {
                    pst(c, i)
                } else if c.is_ascii_lowercase() {
                    -pst(c.to_ascii_uppercase(), 119 - i)
                } else {
                    0
                }
            })
            .sum()
    }

    /// The eight rows of the board as stored (row 0 is the top of the board the side to move sees,
    /// rank 8 of an unrotated board): the Python `get_pos`.
    pub fn rows(&self) -> [[u8; 8]; 8] {
        let mut rows = [[b'.'; 8]; 8];
        for (row, cells) in rows.iter_mut().enumerate() {
            cells.copy_from_slice(&self.board[square_at(row, 0)..square_at(row, 0) + 8]);
        }
        rows
    }

    /// Whether the move that `mv` makes can be made (is in the pseudo-legal list): the validation
    /// the Python UI did (`move in hist[-1].gen_moves()`).
    pub fn is_pseudo_legal(&self, mv: Move) -> bool {
        self.gen_moves().contains(&mv)
    }

    /// Whether the side to move could capture the opponent's king (or a square the king crossed
    /// when castling) right now, that is, whether the *opponent* is in check. A position in which
    /// this is true is not reachable by legal play.
    fn is_dead(&self) -> bool {
        self.gen_moves()
            .iter()
            .any(|&m| self.value(m) >= MATE_LOWER)
    }

    /// Whether the side to move is in check.
    pub fn in_check(&self) -> bool {
        self.nullmove().is_dead()
    }

    /// The moves of [`gen_moves`](Position::gen_moves) after which the own king cannot be captured:
    /// no move into check, no castling out of, through or into check.
    pub fn legal_moves(&self) -> Vec<Move> {
        self.gen_moves()
            .into_iter()
            .filter(|&m| !self.make_move(m).is_dead())
            .collect()
    }

    /// Whether `mv` is a legal move (see [`legal_moves`](Position::legal_moves)).
    pub fn is_legal(&self, mv: Move) -> bool {
        self.is_pseudo_legal(mv) && !self.make_move(mv).is_dead()
    }

    /// The state of the game from the point of view of the side to move.
    pub fn outcome(&self) -> Outcome {
        if self.king_captured() {
            return Outcome::KingCaptured;
        }
        if !self.legal_moves().is_empty() {
            return Outcome::Ongoing;
        }
        if self.in_check() {
            Outcome::Checkmate
        } else {
            Outcome::Stalemate
        }
    }

    /// Builds a position from a FEN string (placement, side to move, castling, en passant square;
    /// the move counters are ignored). The side to move is made the upper case side.
    pub fn from_fen(fen: &str) -> Result<Position, String> {
        let mut fields = fen.split_whitespace();
        let placement = fields.next().ok_or("empty FEN")?;
        let side = fields.next().unwrap_or("w");
        let castling = fields.next().unwrap_or("-");
        let en_passant = fields.next().unwrap_or("-");

        let mut board = [b' '; 120];
        for row in 0..12 {
            board[row * 10 + 9] = b'\n';
        }
        let ranks: Vec<&str> = placement.split('/').collect();
        if ranks.len() != 8 {
            return Err(format!("expected 8 ranks, found {}", ranks.len()));
        }
        for (row, rank) in ranks.iter().enumerate() {
            let mut col = 0;
            for c in rank.bytes() {
                if let b'1'..=b'8' = c {
                    for _ in 0..c - b'0' {
                        if col >= 8 {
                            return Err(format!("rank {} is too long", 8 - row));
                        }
                        board[square_at(row, col)] = b'.';
                        col += 1;
                    }
                } else if piece_index(c).is_some() {
                    if col >= 8 {
                        return Err(format!("rank {} is too long", 8 - row));
                    }
                    board[square_at(row, col)] = c;
                    col += 1;
                } else {
                    return Err(format!("unexpected {:?} in the placement", char::from(c)));
                }
            }
            if col != 8 {
                return Err(format!("rank {} has {col} squares", 8 - row));
            }
        }
        let wc = [castling.contains('Q'), castling.contains('K')];
        let bc = [castling.contains('k'), castling.contains('q')];
        let ep = if en_passant == "-" {
            0
        } else {
            parse_square(en_passant).ok_or(format!("bad en passant square {en_passant:?}"))? as u8
        };
        let position = Position {
            board,
            score: Position::evaluate(&board) - INITIAL_EVALUATION,
            wc,
            bc,
            ep,
            kp: 0,
        };
        match side {
            "w" => Ok(position),
            "b" => Ok(position.rotate()),
            _ => Err(format!("bad side to move {side:?}")),
        }
    }
}

/// [`Position::evaluate`] of the initial board, which Python gives the score 0.
pub const INITIAL_EVALUATION: i32 = 38;

/// How a game stands for the side to move (see [`Position::outcome`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// There are legal moves.
    Ongoing,
    /// No legal move and in check: the side to move has lost.
    Checkmate,
    /// No legal move and not in check: a draw.
    Stalemate,
    /// The king of the side to move is gone (a move that left it capturable was made): lost.
    KingCaptured,
}

/// Swaps the case of a piece letter; the board's other characters stay.
fn swap_case(c: u8) -> u8 {
    if c.is_ascii_uppercase() {
        c.to_ascii_lowercase()
    } else if c.is_ascii_lowercase() {
        c.to_ascii_uppercase()
    } else {
        c
    }
}

// ---- search -------------------------------------------------------------------------------------

/// `lower <= s(pos) <= upper` (`Entry`).
#[derive(Debug, Clone, Copy)]
struct Entry {
    lower: i32,
    upper: i32,
}

/// A fast, non-cryptographic hasher (FxHash) for the tables: positions are 130 bytes and hashed
/// millions of times.
#[derive(Default, Clone, Copy)]
struct FastHasher(u64);

impl FastHasher {
    const SEED: u64 = 0x51_7c_c1_b7_27_22_0a_95;

    #[inline]
    fn add(&mut self, word: u64) {
        self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(Self::SEED);
    }
}

impl Hasher for FastHasher {
    fn write(&mut self, bytes: &[u8]) {
        let (chunks, rest) = bytes.as_chunks::<8>();
        for chunk in chunks {
            self.add(u64::from_le_bytes(*chunk));
        }
        if !rest.is_empty() {
            let mut word = [0u8; 8];
            word[..rest.len()].copy_from_slice(rest);
            self.add(u64::from_le_bytes(word));
        }
    }

    fn write_u8(&mut self, i: u8) {
        self.add(u64::from(i));
    }

    fn write_u32(&mut self, i: u32) {
        self.add(u64::from(i));
    }

    fn write_i32(&mut self, i: i32) {
        self.add(i as u64);
    }

    fn write_u64(&mut self, i: u64) {
        self.add(i);
    }

    fn write_usize(&mut self, i: usize) {
        self.add(i as u64);
    }

    fn finish(&self) -> u64 {
        self.0
    }
}

type FastBuild = BuildHasherDefault<FastHasher>;

/// Why a search ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReason {
    /// The depth limit of the [`Budget`] was reached (or depth 999, the Python limit).
    Depth,
    /// A depth was finished after the soft time limit.
    SoftTime,
    /// The node limit was reached inside a depth.
    Nodes,
    /// The hard time limit passed inside a depth.
    HardTime,
    /// The cancel flag was set.
    Cancelled,
}

/// What a search may spend. Depth 1 is always finished (unless cancelled), so there is a move.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Budget {
    /// The deepest iteration to run.
    pub max_depth: u32,
    /// Stop after the first finished depth that took longer than this in total: the Python
    /// `if time.time() - start > 1: break` after each yield.
    pub soft_time: Option<Duration>,
    /// Abort the running depth after this much time; the last finished depth gives the move.
    pub hard_time: Option<Duration>,
    /// Abort the running depth after this many nodes (counted from the start of the search).
    pub max_nodes: Option<u64>,
}

impl Budget {
    /// The limit of Python: iterate deeper until a depth ends after one second, plus a hard stop
    /// at three seconds so that the thread never hangs on an unlucky depth.
    pub fn standard() -> Budget {
        Budget {
            max_depth: 999,
            soft_time: Some(Duration::from_secs(1)),
            hard_time: Some(Duration::from_secs(3)),
            max_nodes: None,
        }
    }

    /// Easy mode of Python (`self.easy_mode`): the search stops after depth 1.
    pub fn easy() -> Budget {
        Budget {
            max_depth: 1,
            ..Budget::standard()
        }
    }

    /// Exactly `depth` iterations and no other limit (deterministic).
    pub fn depth(depth: u32) -> Budget {
        Budget {
            max_depth: depth,
            soft_time: None,
            hard_time: None,
            max_nodes: None,
        }
    }

    /// Iterates deeper until `nodes` is reached inside a depth (deterministic).
    pub fn nodes(nodes: u64) -> Budget {
        Budget {
            max_depth: 999,
            soft_time: None,
            hard_time: None,
            max_nodes: Some(nodes),
        }
    }
}

/// What [`Searcher::think`] found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchResult {
    /// The best move of the deepest finished depth, from the searched position's point of view
    /// (rotate it back with [`Move::rotated`] for Black); `None` if the game is over.
    pub mv: Option<Move>,
    /// Its score (the lower bound of the Python `search` yield); `MATE_UPPER` is a forced win.
    pub score: i32,
    /// The deepest finished depth (0 if the search was cancelled before depth 1 ended).
    pub depth: u32,
    /// The nodes visited by the whole search.
    pub nodes: u64,
    /// The time the search took.
    pub elapsed: Duration,
    /// Why it ended.
    pub stop: StopReason,
}

/// The search was cut short.
#[derive(Debug, Clone, Copy)]
struct Aborted(StopReason);

/// The limits that apply inside a depth.
struct Control<'a> {
    max_nodes: Option<u64>,
    deadline: Option<Instant>,
    cancel: Option<&'a AtomicBool>,
}

impl Control<'static> {
    /// No limits.
    const NONE: Control<'static> = Control {
        max_nodes: None,
        deadline: None,
        cancel: None,
    };
}

impl Control<'_> {
    /// Called at every node: the cheap checks every time, the clock and the flag every 256 nodes.
    #[inline]
    fn check(&self, nodes: u64) -> Result<(), Aborted> {
        if self.max_nodes.is_some_and(|max| nodes > max) {
            return Err(Aborted(StopReason::Nodes));
        }
        if nodes.is_multiple_of(256) {
            if self.cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                return Err(Aborted(StopReason::Cancelled));
            }
            if self.deadline.is_some_and(|d| Instant::now() >= d) {
                return Err(Aborted(StopReason::HardTime));
            }
        }
        Ok(())
    }
}

/// The searcher (`Searcher`): the transposition tables and the played positions.
pub struct Searcher {
    tp_score: HashMap<(Position, i32, bool), Entry, FastBuild>,
    tp_move: HashMap<Position, Option<Move>, FastBuild>,
    history: HashSet<Position, FastBuild>,
    nodes: u64,
    table_size: usize,
}

impl Default for Searcher {
    fn default() -> Searcher {
        Searcher::new()
    }
}

impl Searcher {
    /// A searcher with empty tables.
    pub fn new() -> Searcher {
        Searcher {
            tp_score: HashMap::default(),
            tp_move: HashMap::default(),
            history: HashSet::default(),
            nodes: 0,
            table_size: TABLE_SIZE,
        }
    }

    /// The nodes visited by the last search so far (`nodes`).
    pub fn nodes(&self) -> u64 {
        self.nodes
    }

    /// Changes the size at which a table is cleared (default [`TABLE_SIZE`]).
    pub fn set_table_size(&mut self, size: usize) {
        self.table_size = size;
    }

    /// The best move found for `pos` so far (the transposition table's `tp_move`).
    pub fn best_move(&self, pos: &Position) -> Option<Move> {
        self.tp_move.get(pos).copied().flatten()
    }

    /// The start of a search (the first lines of `search`).
    fn begin(&mut self, history: &[Position]) {
        self.nodes = 0;
        if DRAW_TEST {
            self.history = history.iter().copied().collect();
            self.tp_score.clear();
        }
    }

    /// Iterative deepening MTD-bi search as an iterator over the depths (`search`): every item is
    /// `(depth, best move, score)` of a finished depth. `history` are the positions played so far
    /// (including `pos`), for the repetition test. Never stops by itself before depth 999; take as
    /// many items as the budget allows. Use [`think`](Searcher::think) for node, time and cancel
    /// limits.
    pub fn search<'a>(&'a mut self, pos: &Position, history: &[Position]) -> Deepening<'a> {
        self.begin(history);
        Deepening {
            searcher: self,
            pos: *pos,
            depth: 1,
        }
    }

    /// Searches `pos` within `budget`, returning the result of the deepest finished depth. The
    /// `cancel` flag is polled every 256 nodes; when it is set the search ends at once (with the
    /// result so far, or no move if not even depth 1 was finished).
    pub fn think(
        &mut self,
        pos: &Position,
        history: &[Position],
        budget: &Budget,
        cancel: Option<&AtomicBool>,
    ) -> SearchResult {
        let start = Instant::now();
        self.begin(history);
        let mut result = SearchResult {
            mv: None,
            score: 0,
            depth: 0,
            nodes: 0,
            elapsed: Duration::ZERO,
            stop: StopReason::Depth,
        };
        for depth in 1..=budget.max_depth.min(999) {
            // Depth 1 is cheap and always finished, so that there is a move to play.
            let control = Control {
                max_nodes: if depth > 1 { budget.max_nodes } else { None },
                deadline: if depth > 1 {
                    budget.hard_time.map(|t| start + t)
                } else {
                    None
                },
                cancel,
            };
            match self.deepen(&control, pos, depth as i32) {
                Ok((mv, score)) => {
                    (result.mv, result.score, result.depth) = (mv, score, depth);
                    if budget.soft_time.is_some_and(|t| start.elapsed() > t) {
                        result.stop = StopReason::SoftTime;
                        break;
                    }
                    if budget.max_nodes.is_some_and(|max| self.nodes > max) {
                        result.stop = StopReason::Nodes;
                        break;
                    }
                }
                Err(Aborted(reason)) => {
                    result.stop = reason;
                    break;
                }
            }
        }
        result.nodes = self.nodes;
        result.elapsed = start.elapsed();
        result
    }

    /// One depth of the iterative deepening: the binary search on the score, then the call that
    /// must fail high so that the move is in the table.
    fn deepen(
        &mut self,
        control: &Control<'_>,
        pos: &Position,
        depth: i32,
    ) -> Result<(Option<Move>, i32), Aborted> {
        let (mut lower, mut upper) = (-MATE_UPPER, MATE_UPPER);
        while lower < upper - EVAL_ROUGHNESS {
            let gamma = (lower + upper + 1).div_euclid(2);
            let score = self.bound(control, pos, gamma, depth, true)?;
            if score >= gamma {
                lower = score;
            }
            if score < gamma {
                upper = score;
            }
        }
        self.bound(control, pos, lower, depth, true)?;
        let score = self
            .tp_score
            .get(&(*pos, depth, true))
            .map_or(-MATE_UPPER, |e| e.lower);
        Ok((self.best_move(pos), score))
    }

    /// Records a score of a move at a node: `best = max(best, score)` and, on a cutoff, the move
    /// goes to the table. Returns whether there was a cutoff.
    fn consider(
        &mut self,
        pos: &Position,
        mv: Option<Move>,
        score: i32,
        best: &mut i32,
        gamma: i32,
    ) -> bool {
        *best = (*best).max(score);
        if *best >= gamma {
            // Clear before setting, so we always have a value.
            if self.tp_move.len() > self.table_size {
                self.tp_move.clear();
            }
            // Save the move for pv construction and killer heuristic.
            self.tp_move.insert(*pos, mv);
            return true;
        }
        false
    }

    /// Returns `r` where `s(pos) <= r < gamma` if `gamma > s(pos)`, and `gamma <= r <= s(pos)`
    /// if `gamma <= s(pos)` (`bound`).
    fn bound(
        &mut self,
        control: &Control<'_>,
        pos: &Position,
        gamma: i32,
        depth: i32,
        root: bool,
    ) -> Result<i32, Aborted> {
        self.nodes += 1;
        control.check(self.nodes)?;

        // Depth <= 0 is quiescence search; from there on there is no difference in behaviour
        // depending on depth, so the transposition table does not keep different depths.
        let depth = depth.max(0);

        // Sunfish is a king-capture engine, so we always check if we still have a king. This is
        // the only termination check: the rest has to be comfortable with being mated, stalemated
        // or able to capture the opponent king.
        if pos.score <= -MATE_LOWER {
            return Ok(-MATE_UPPER);
        }

        // Positions actually played count as draws (before the table, the position may have been
        // reached before with a different score).
        if DRAW_TEST && !root && self.history.contains(pos) {
            return Ok(0);
        }

        // Look in the table if this position was searched before, over the same nodes.
        let entry = self
            .tp_score
            .get(&(*pos, depth, root))
            .copied()
            .unwrap_or(Entry {
                lower: -MATE_UPPER,
                upper: MATE_UPPER,
            });
        if entry.lower >= gamma && (!root || self.best_move(pos).is_some()) {
            return Ok(entry.lower);
        }
        if entry.upper < gamma {
            return Ok(entry.upper);
        }

        // Run through the moves in the order the Python generator yields them, shortcutting when
        // possible.
        let mut best = -MATE_UPPER;
        'moves: {
            // First try not moving at all, if at least one major piece is left (zugzwang).
            if depth > 0
                && !root
                && pos
                    .board
                    .iter()
                    .any(|c| matches!(c, b'R' | b'B' | b'N' | b'Q'))
            {
                let score = -self.bound(control, &pos.nullmove(), 1 - gamma, depth - 3, false)?;
                if self.consider(pos, None, score, &mut best, gamma) {
                    break 'moves;
                }
            }
            // For quiescence search the null move is to stop and capture nothing more.
            if depth == 0 && self.consider(pos, None, pos.score, &mut best, gamma) {
                break 'moves;
            }
            // Then the killer move, which is searched twice (the table fixes things). In quiescence
            // search it must be a capture, otherwise we would not be deterministic.
            if let Some(killer) = self.best_move(pos)
                && (depth > 0 || pos.value(killer) >= QS_LIMIT)
            {
                let score =
                    -self.bound(control, &pos.make_move(killer), 1 - gamma, depth - 1, false)?;
                if self.consider(pos, Some(killer), score, &mut best, gamma) {
                    break 'moves;
                }
            }
            // Then all the other moves, best intrinsic value first (stable, as Python's `sorted`).
            let mut moves = pos.gen_moves();
            moves.sort_by_key(|&m| Reverse(pos.value(m)));
            for mv in moves {
                // In quiescence search only captures and promotions are tried.
                if depth > 0 || pos.value(mv) >= QS_LIMIT {
                    let score =
                        -self.bound(control, &pos.make_move(mv), 1 - gamma, depth - 1, false)?;
                    if self.consider(pos, Some(mv), score, &mut best, gamma) {
                        break 'moves;
                    }
                }
            }
        }

        // Stalemate checking: if we failed low because we cannot (legally) move, the real score is
        // -infinity, but the position may be a draw. Do not do that for a position we may mate.
        if best < gamma && best < 0 && depth > 0 {
            let is_dead = |p: &Position| p.is_dead();
            if pos.gen_moves().iter().all(|&m| is_dead(&pos.make_move(m))) {
                let in_check = is_dead(&pos.nullmove());
                best = if in_check { -MATE_UPPER } else { 0 };
            }
        }

        // Clear before setting, so we always have a value. Table part 2.
        if self.tp_score.len() > self.table_size {
            self.tp_score.clear();
        }
        if best >= gamma {
            self.tp_score.insert(
                (*pos, depth, root),
                Entry {
                    lower: best,
                    upper: entry.upper,
                },
            );
        }
        if best < gamma {
            self.tp_score.insert(
                (*pos, depth, root),
                Entry {
                    lower: entry.lower,
                    upper: best,
                },
            );
        }
        Ok(best)
    }
}

/// The depths of an iterative deepening search, see [`Searcher::search`].
pub struct Deepening<'a> {
    searcher: &'a mut Searcher,
    pos: Position,
    depth: i32,
}

impl Deepening<'_> {
    /// The nodes visited so far by this search (Python's `searcher.nodes` between two items).
    pub fn nodes(&self) -> u64 {
        self.searcher.nodes
    }
}

impl Iterator for Deepening<'_> {
    /// `(depth, best move, score)`.
    type Item = (u32, Option<Move>, i32);

    fn next(&mut self) -> Option<Self::Item> {
        if self.depth >= 1000 {
            return None;
        }
        let depth = self.depth;
        self.depth += 1;
        // Without limits a depth cannot be aborted.
        let (mv, score) = self
            .searcher
            .deepen(&Control::NONE, &self.pos, depth)
            .ok()?;
        Some((depth as u32, mv, score))
    }
}

#[cfg(test)]
mod tests;
