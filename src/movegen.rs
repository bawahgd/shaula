//! Strictly legal move generation.
//!
//! Pins and checks are resolved up front, so every generated move is legal and
//! nothing has to be tried and taken back. Moves come in two halves, noisy
//! (captures and promotions) and quiet, which lets the search skip the quiet
//! half entirely when a capture already refutes the position.

use std::ops::{Deref, DerefMut};

use crate::bitboard::{
    Bitboard, RANK_1, RANK_3, RANK_6, RANK_8, between, bishop_attacks, forward, king_attacks,
    knight_attacks, line, lsb, more_than_one, pawn_attacks, rook_attacks, sideways, squares,
};
use crate::board::Board;
use crate::types::{Color, Move, PieceType, Square};

/// More than any legal position needs (the known maximum is 218).
pub const MAX_MOVES: usize = 256;

/// Fixed-capacity move buffer that lives on the stack.
pub struct MoveList {
    moves: [Move; MAX_MOVES],
    len: usize,
}

impl MoveList {
    #[inline]
    pub fn new() -> MoveList {
        MoveList {
            moves: [Move::NULL; MAX_MOVES],
            len: 0,
        }
    }

    #[inline]
    pub fn push(&mut self, m: Move) {
        debug_assert!(self.len < MAX_MOVES);
        if let Some(slot) = self.moves.get_mut(self.len) {
            *slot = m;
            self.len += 1;
        }
    }

    pub fn truncate(&mut self, len: usize) {
        self.len = self.len.min(len);
    }
}

impl Deref for MoveList {
    type Target = [Move];

    #[inline]
    fn deref(&self) -> &[Move] {
        &self.moves[..self.len]
    }
}

impl DerefMut for MoveList {
    #[inline]
    fn deref_mut(&mut self) -> &mut [Move] {
        &mut self.moves[..self.len]
    }
}

/// Move generator for one position, holding its pin and check information.
pub struct MoveGenerator<'a> {
    board: &'a Board,
    king: Square,
    pinned: Bitboard,
    /// Where a non-king move may land: anywhere normally, the checker or the
    /// squares in front of it in single check, nowhere in double check.
    targets: Bitboard,
}

impl<'a> MoveGenerator<'a> {
    pub fn new(board: &'a Board) -> MoveGenerator<'a> {
        let king = board.king(board.side_to_move());
        let checkers = board.checkers();
        let targets = if checkers == 0 {
            !0
        } else if more_than_one(checkers) {
            0
        } else {
            between(king, lsb(checkers)) | checkers
        };
        let pinned = board.lone_blockers(board.side_to_move());
        MoveGenerator {
            board,
            king,
            pinned,
            targets,
        }
    }

    /// Captures and promotions, including promotions without capture.
    pub fn noisy(&self, list: &mut MoveList) {
        let enemy = self.board.color(!self.board.side_to_move());
        self.pawn_noisy(enemy, list);
        self.piece_moves(enemy, Move::CAPTURE, list);
    }

    /// Everything [`noisy`](Self::noisy) leaves out.
    pub fn quiet(&self, list: &mut MoveList) {
        self.pawn_quiet(list);
        self.piece_moves(!self.board.occupied(), Move::QUIET, list);
        self.castling(list);
    }

    /// A pinned piece may only move along the line through its king.
    #[inline]
    fn respects_pin(&self, from: Square, to: Square) -> bool {
        self.pinned & from.bb() == 0 || line(self.king, from) & to.bb() != 0
    }

    fn piece_moves(&self, destinations: Bitboard, flag: u16, list: &mut MoveList) {
        let us = self.board.side_to_move();
        let occupied = self.board.occupied();

        // The king must not hide behind itself when it backs away from a slider.
        let without_king = occupied ^ self.king.bb();
        for to in squares(king_attacks(self.king) & destinations) {
            if !self.board.is_attacked(to, !us, without_king) {
                list.push(Move::new(self.king, to, flag));
            }
        }

        let destinations = destinations & self.targets;
        if destinations == 0 {
            return;
        }
        let mut add = |from: Square, attacks: Bitboard| {
            for to in squares(attacks & destinations) {
                list.push(Move::new(from, to, flag));
            }
        };
        // A pinned knight can never stay on the pin line.
        for from in squares(self.board.pieces(us, PieceType::Knight) & !self.pinned) {
            add(from, knight_attacks(from));
        }
        let pin_line = |from: Square| {
            if self.pinned & from.bb() == 0 {
                !0
            } else {
                line(self.king, from)
            }
        };
        let own = self.board.color(us);
        for from in squares(self.board.diagonal_sliders() & own) {
            add(from, bishop_attacks(from, occupied) & pin_line(from));
        }
        for from in squares(self.board.straight_sliders() & own) {
            add(from, rook_attacks(from, occupied) & pin_line(from));
        }
    }

    fn pawn_noisy(&self, enemy: Bitboard, list: &mut MoveList) {
        let us = self.board.side_to_move();
        let pawns = self.board.pieces(us, PieceType::Pawn);
        let last_rank = RANK_1 | RANK_8;

        for to in squares(sideways(forward(pawns, us)) & enemy & self.targets) {
            // Our pawns that attack `to` stand where an enemy pawn on `to`
            // would attack.
            for from in squares(pawn_attacks(!us, to) & pawns) {
                if self.respects_pin(from, to) {
                    if to.bb() & last_rank != 0 {
                        push_promotions(from, to, Move::CAPTURE, list);
                    } else {
                        list.push(Move::new(from, to, Move::CAPTURE));
                    }
                }
            }
        }

        let promotions = forward(pawns, us) & last_rank & !self.board.occupied() & self.targets;
        for to in squares(promotions) {
            let from = behind(to, 1, us);
            if self.respects_pin(from, to) {
                push_promotions(from, to, Move::QUIET, list);
            }
        }

        if let Some(to) = self.board.en_passant() {
            for from in squares(pawn_attacks(!us, to) & pawns) {
                if self.board.en_passant_is_safe(from, to) {
                    list.push(Move::new(from, to, Move::EN_PASSANT));
                }
            }
        }
    }

    fn pawn_quiet(&self, list: &mut MoveList) {
        let us = self.board.side_to_move();
        let empty = !self.board.occupied();
        let third_rank = match us {
            Color::White => RANK_3,
            Color::Black => RANK_6,
        };
        let single = forward(self.board.pieces(us, PieceType::Pawn), us) & empty;
        let double = forward(single & third_rank, us) & empty;
        for to in squares(single & self.targets & !(RANK_1 | RANK_8)) {
            let from = behind(to, 1, us);
            if self.respects_pin(from, to) {
                list.push(Move::new(from, to, Move::QUIET));
            }
        }
        for to in squares(double & self.targets) {
            let from = behind(to, 2, us);
            if self.respects_pin(from, to) {
                list.push(Move::new(from, to, Move::DOUBLE_PUSH));
            }
        }
    }

    fn castling(&self, list: &mut MoveList) {
        if self.board.in_check() {
            return;
        }
        let us = self.board.side_to_move();
        let occupied = self.board.occupied();
        let square = |file| Square::from_coords(file, self.king.rank());
        let empty = |files: &[u8]| files.iter().all(|&f| occupied & square(f).bb() == 0);
        let safe = |file| !self.board.is_attacked(square(file), !us, occupied);

        if self.board.can_castle_short(us) && empty(&[5, 6]) && safe(5) && safe(6) {
            list.push(Move::new(self.king, square(6), Move::CASTLE_KING));
        }
        if self.board.can_castle_long(us) && empty(&[1, 2, 3]) && safe(3) && safe(2) {
            list.push(Move::new(self.king, square(2), Move::CASTLE_QUEEN));
        }
    }
}

/// Recognises quiet moves that give check without playing them.
pub struct CheckFinder<'a> {
    board: &'a Board,
    enemy_king: Square,
    /// From where each piece type would attack the enemy king.
    direct: [Bitboard; 6],
    /// Pieces that uncover a check by stepping aside.
    discovering: Bitboard,
}

impl<'a> CheckFinder<'a> {
    pub fn new(board: &'a Board) -> CheckFinder<'a> {
        let them = !board.side_to_move();
        let king = board.king(them);
        let diagonal = bishop_attacks(king, board.occupied());
        let straight = rook_attacks(king, board.occupied());
        CheckFinder {
            board,
            enemy_king: king,
            direct: [
                pawn_attacks(them, king),
                knight_attacks(king),
                diagonal,
                straight,
                diagonal | straight,
                0,
            ],
            discovering: board.lone_blockers(them),
        }
    }

    /// Castling with check is rare and reported as no check.
    pub fn gives_check(&self, m: Move) -> bool {
        let Some(piece) = self.board.piece_on(m.from()) else {
            return false;
        };
        self.direct[piece as usize] & m.to().bb() != 0
            || self.discovering & m.from().bb() != 0
                && line(self.enemy_king, m.from()) & m.to().bb() == 0
    }
}

/// The square `steps` ranks behind `sq` from `color`'s side.
#[inline]
fn behind(sq: Square, steps: u8, color: Color) -> Square {
    let index = sq.index() as u8;
    match color {
        Color::White => Square::new(index.wrapping_sub(8 * steps)),
        Color::Black => Square::new(index.wrapping_add(8 * steps)),
    }
}

/// Pushes all four promotions, queen first.
fn push_promotions(from: Square, to: Square, flag: u16, list: &mut MoveList) {
    for piece in (0..4).rev() {
        list.push(Move::new(from, to, Move::PROMOTION | flag | piece));
    }
}

/// All legal moves.
pub fn legal_moves(board: &Board) -> MoveList {
    let mut list = MoveList::new();
    let generator = MoveGenerator::new(board);
    generator.noisy(&mut list);
    generator.quiet(&mut list);
    list
}

/// Counts the leaf nodes of the legal move tree. The last ply is counted
/// without being played.
pub fn perft(board: &Board, depth: u32) -> u64 {
    if depth == 0 {
        return 1;
    }
    let moves = legal_moves(board);
    if depth == 1 {
        return moves.len() as u64;
    }
    moves
        .iter()
        .map(|&m| perft(&board.make_move(m), depth - 1))
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Checks `counts[i]` against perft depth `i + 1`.
    fn check_perft(fen: &str, counts: &[u64]) {
        let board = Board::from_fen(fen).unwrap();
        for (depth, &expected) in (1..).zip(counts) {
            assert_eq!(perft(&board, depth), expected, "{fen} at depth {depth}");
        }
    }

    #[test]
    fn perft_startpos() {
        check_perft(
            crate::board::START_FEN,
            &[20, 400, 8_902, 197_281, 4_865_609],
        );
    }

    #[test]
    fn perft_kiwipete() {
        check_perft(
            "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
            &[48, 2_039, 97_862, 4_085_603],
        );
    }

    // Further reference positions from the Chess Programming Wiki. They stress
    // en passant pins, promotions and castling more than the two above.

    #[test]
    fn perft_rook_endgame_with_en_passant_pins() {
        check_perft(
            "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1",
            &[14, 191, 2_812, 43_238, 674_624, 11_030_083],
        );
    }

    #[test]
    fn perft_promotions_and_checks() {
        let counts = [6, 264, 9_467, 422_333, 15_833_292];
        check_perft(
            "r3k2r/Pppp1ppp/1b3nbN/nP6/BBP1P3/q4N2/Pp1P2PP/R2Q1RK1 w kq - 0 1",
            &counts,
        );
        // The same position with colours swapped must give the same counts.
        check_perft(
            "r2q1rk1/pP1p2pp/Q4n2/bbp1p3/Np6/1B3NBn/pPPP1PPP/R3K2R b KQ - 0 1",
            &counts,
        );
    }

    #[test]
    fn perft_promotion_with_capture() {
        check_perft(
            "rnbq1k1r/pp1Pbppp/2p5/8/2B5/8/PPP1NnPP/RNBQK2R w KQ - 1 8",
            &[44, 1_486, 62_379, 2_103_487],
        );
    }

    #[test]
    fn perft_quiet_middlegame() {
        check_perft(
            "r4rk1/1pp1qppp/p1np1n2/2b1p1B1/2B1P1b1/P1NP1N2/1PP1QPPP/R4RK1 w - - 0 10",
            &[46, 2_079, 89_890, 3_894_594],
        );
    }

    #[test]
    fn noisy_and_quiet_halves_do_not_overlap() {
        fn walk(board: &Board, depth: u32) {
            let generator = MoveGenerator::new(board);
            let (mut noisy, mut quiet) = (MoveList::new(), MoveList::new());
            generator.noisy(&mut noisy);
            generator.quiet(&mut quiet);
            assert!(noisy.iter().all(|m| !m.is_quiet()));
            assert!(quiet.iter().all(|m| m.is_quiet()));
            if depth > 0 {
                for &m in legal_moves(board).iter() {
                    walk(&board.make_move(m), depth - 1);
                }
            }
        }
        let fen = "r3k2r/Pppp1ppp/1b3nbN/nP6/BBP1P3/q4N2/Pp1P2PP/R2Q1RK1 w kq - 0 1";
        walk(&Board::from_fen(fen).unwrap(), 2);
    }

    #[test]
    fn check_finder_agrees_with_playing_the_move() {
        fn walk(board: &Board, depth: u32) {
            let finder = CheckFinder::new(board);
            for &m in legal_moves(board).iter() {
                let child = board.make_move(m);
                if m.is_quiet() && !m.is_castle() {
                    let fen = board.to_fen();
                    assert_eq!(finder.gives_check(m), child.in_check(), "{m} in {fen}");
                }
                if depth > 1 {
                    walk(&child, depth - 1);
                }
            }
        }
        for fen in [
            "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
            "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1",
            "r3k2r/Pppp1ppp/1b3nbN/nP6/BBP1P3/q4N2/Pp1P2PP/R2Q1RK1 w kq - 0 1",
            // Knights that discover checks along a file, a rank and a diagonal.
            "4k1NR/8/2N1N3/8/B7/8/4R3/4K3 w - - 0 1",
        ] {
            walk(&Board::from_fen(fen).unwrap(), 3);
        }
    }

    #[test]
    fn checkmate_and_stalemate_have_no_moves() {
        let mated = Board::from_fen("7k/5KQ1/8/8/8/8/8/8 b - - 0 1").unwrap();
        assert!(legal_moves(&mated).is_empty() && mated.in_check());
        let stalemated = Board::from_fen("7k/5K2/6Q1/8/8/8/8/8 b - - 0 1").unwrap();
        assert!(legal_moves(&stalemated).is_empty() && !stalemated.in_check());
    }
}
