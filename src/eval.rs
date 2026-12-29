//! What the network cannot know, and static exchange evaluation.
//!
//! The evaluation itself is the network in [`crate::nnue`]. It has learned from
//! ordinary games, so it gets help with rare and drawn endings here.

use crate::bitboard::{Bitboard, DARK_SQUARES, bishop_attacks, lsb, rook_attacks};
use crate::board::Board;
use crate::types::{Color, Move, PieceType, Square};

/// Piece values used by exchange evaluation and capture ordering.
pub const PIECE_VALUE: [i32; 6] = [100, 320, 330, 500, 950, 20_000];

/// What pieces are worth in the endgame. These are the endgame values of PeSTO,
/// published by Ronald Friederich, the author of RofChade.
const PIECES: [(PieceType, i32); 4] = [
    (PieceType::Knight, 281),
    (PieceType::Bishop, 297),
    (PieceType::Rook, 512),
    (PieceType::Queen, 936),
];

/// Keeps evaluations well away from mate scores.
const LARGEST_EVAL: i32 = 20_000;

/// Completes the network's opinion, both for the side to move.
pub fn finish(board: &Board, value: i32) -> i32 {
    let (us, them) = (board.side_to_move(), !board.side_to_move());
    // Next to the noise of a network that hardly knows such endings, the way to
    // the mate would be lost.
    let value = if is_decided_without_pawns(board) {
        piece_lead(board, us)
    } else {
        value
    };
    let value = value + mating_drive(board, us) - mating_drive(board, them);
    let value = value * winning_chances(board, if value > 0 { us } else { them }) / 4;
    value.clamp(-LARGEST_EVAL, LARGEST_EVAL)
}

#[inline]
fn count(bb: Bitboard) -> i32 {
    bb.count_ones() as i32
}

/// How far one side is ahead in pieces, not counting pawns.
fn piece_lead(board: &Board, us: Color) -> i32 {
    let lead = |kind| count(board.pieces(us, kind)) - count(board.pieces(!us, kind));
    PIECES
        .into_iter()
        .map(|(kind, value)| lead(kind) * value)
        .sum()
}

/// No pawns, and one side is far ahead or the other has only its king left.
fn is_decided_without_pawns(board: &Board) -> bool {
    board.kind(PieceType::Pawn) == 0
        && [Color::White, Color::Black].iter().any(|&side| {
            board.color(side) == board.king(side).bb() || piece_lead(board, side) >= MATING_LEAD
        })
}

/// What it takes to mate without pawns: a rook, or a queen against a rook, but
/// not just an extra minor piece or a rook against one.
const MATING_LEAD: i32 = 400;

/// How much of an advantage can be expected to win the game, in quarters.
fn winning_chances(board: &Board, leader: Color) -> i32 {
    if board.pieces(leader, PieceType::Pawn) == 0 {
        let knights = board.pieces(leader, PieceType::Knight);
        let two_knights =
            count(knights) == 2 && board.color(leader) == knights | board.king(leader).bb();
        if two_knights || piece_lead(board, leader) < MATING_LEAD {
            return 1;
        }
    }
    let bishops = board.kind(PieceType::Bishop);
    let only_bishops =
        board.occupied() == bishops | board.kind(PieceType::Pawn) | board.kind(PieceType::King);
    let one_each = [Color::White, Color::Black]
        .iter()
        .all(|&c| count(bishops & board.color(c)) == 1);
    if only_bishops && one_each && count(bishops & DARK_SQUARES) == 1 {
        // Neither side can fight for the squares of the other's bishop.
        return 2;
    }
    4
}

/// Against a side without pawns that is hopelessly behind, mate is usually too
/// far away for the search. This shows the way there: drive the king to the edge
/// and bring up the own one.
fn mating_drive(board: &Board, us: Color) -> i32 {
    if board.pieces(!us, PieceType::Pawn) != 0 || piece_lead(board, us) < MATING_LEAD {
        return 0;
    }
    let target = board.king(!us);
    let (file, rank) = (target.file() as i32, target.rank() as i32);
    let bishops = board.pieces(us, PieceType::Bishop);
    let knights = board.pieces(us, PieceType::Knight);
    let bishop_and_knight = count(bishops) == 1
        && count(knights) == 1
        && board.color(us) == bishops | knights | board.king(us).bb();
    let cornered = if bishop_and_knight {
        // They can mate only in a corner of the bishop's colour. This is 7 in
        // both of those and 0 on the diagonal between the other two.
        let dark = bishops & DARK_SQUARES != 0;
        60 * if dark {
            (7 - file - rank).abs()
        } else {
            (file - rank).abs()
        }
    } else {
        10 * ((3 - file).max(file - 4) + (3 - rank).max(rank - 4))
    };
    cornered + 5 * (7 - board.king(us).distance(target))
}

// ---------------------------------------------------------------------------
// Static exchange evaluation
// ---------------------------------------------------------------------------

/// Whether the capture sequence that `m` starts on its destination square wins
/// at least `threshold` centipawns, both sides always recapturing with their
/// least valuable piece and stopping when that is better.
pub fn see_at_least(board: &Board, m: Move, threshold: i32) -> bool {
    let (from, to) = (m.from(), m.to());
    let value = |kind: PieceType| PIECE_VALUE[kind as usize];

    let mut occupied = (board.occupied() ^ from.bb()) | to.bb();
    let mut balance = -threshold;
    if m.is_en_passant() {
        occupied ^= Square::from_coords(to.file(), from.rank()).bb();
        balance += value(PieceType::Pawn);
    } else if let Some(victim) = board.piece_on(to) {
        balance += value(victim);
    }
    let mut on_square = board.piece_on(from).map_or(0, value);
    if let Some(promoted) = m.promotion() {
        on_square = value(promoted);
        balance += on_square - value(PieceType::Pawn);
    }
    if balance < 0 {
        return false;
    }
    // Good enough even if the piece is lost for nothing?
    balance -= on_square;
    if balance >= 0 {
        return true;
    }

    let mut side = !board.side_to_move();
    let mut attackers = board.attackers_to(to, occupied) & occupied;
    loop {
        let own = attackers & board.color(side);
        let Some(&kind) = PieceType::ALL
            .iter()
            .find(|&&kind| own & board.kind(kind) != 0)
        else {
            break;
        };
        occupied ^= lsb(own & board.kind(kind)).bb();
        // Removing the attacker may uncover a slider behind it.
        if matches!(kind, PieceType::Pawn | PieceType::Bishop | PieceType::Queen) {
            attackers |= bishop_attacks(to, occupied) & board.diagonal_sliders();
        }
        if matches!(kind, PieceType::Rook | PieceType::Queen) {
            attackers |= rook_attacks(to, occupied) & board.straight_sliders();
        }
        attackers &= occupied;
        side = !side;
        balance = -balance - 1 - value(kind);
        if balance >= 0 {
            // A king cannot recapture on a square that is still defended.
            if kind == PieceType::King && attackers & board.color(side) != 0 {
                side = !side;
            }
            break;
        }
    }
    // Whoever is to act now has lost the exchange.
    side != board.side_to_move()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::START_FEN;
    use crate::movegen::legal_moves;

    fn board(fen: &str) -> Board {
        Board::from_fen(fen).unwrap()
    }

    #[test]
    fn drawn_endings_are_recognised() {
        let chances = |fen| winning_chances(&board(fen), Color::White);
        for (fen, expected) in [
            ("8/8/8/4k3/8/8/2NN4/4K3 w - - 0 1", 1),
            ("8/8/4b3/4k3/8/8/3R4/4K3 w - - 0 1", 1),
            ("8/8/4r3/4k3/8/8/2BR4/4K3 w - - 0 1", 1),
            // A third knight makes the difference.
            ("8/8/8/4k3/8/8/1NNN4/4K3 w - - 0 1", 4),
            // A lone bishop cannot win, whatever the pawns do.
            ("8/4p3/8/4k3/8/8/3B4/4K3 w - - 0 1", 1),
            // Bishops of opposite and of the same colour.
            ("8/5k2/4b3/p4p1p/P4P1P/4B1P1/5K2/8 w - - 0 1", 2),
            ("8/5k2/3b4/p4p1p/P4P1P/4B1P1/5K2/8 w - - 0 1", 4),
            // Enough to win.
            ("8/8/8/4k3/8/8/3R4/4K3 w - - 0 1", 4),
            ("8/8/8/4k3/8/8/2BN4/4K3 w - - 0 1", 4),
            ("8/8/4r3/4k3/8/8/3Q4/4K3 w - - 0 1", 4),
            (START_FEN, 4),
        ] {
            assert_eq!(chances(fen), expected, "{fen}");
        }
    }

    #[test]
    fn the_losing_king_is_driven_to_the_edge() {
        let drive = |fen| mating_drive(&board(fen), Color::White);
        let centre = drive("8/8/8/4k3/8/8/8/R3K3 w - - 0 1");
        let edge = drive("4k3/8/8/8/8/8/8/R3K3 w - - 0 1");
        let both = drive("4k3/8/4K3/8/8/8/8/R7 w - - 0 1");
        assert!(centre < edge && edge < both);
        // A dark-squared bishop mates on a1 or h8, not on a8 or h1.
        let right = drive("7k/8/5K2/8/8/8/3BN3/8 w - - 0 1");
        let wrong = drive("k7/8/2K5/8/8/8/3BN3/8 w - - 0 1");
        assert_eq!(right - wrong, 60 * 7);
        // Any pawn or too small a lead and there is nothing to drive for.
        assert_eq!(drive("4k3/7p/8/8/8/8/8/R3K3 w - - 0 1"), 0);
        assert_eq!(drive("4k3/7b/8/8/8/8/8/R3K3 w - - 0 1"), 0);
    }

    #[test]
    fn decided_endings_are_judged_without_the_network() {
        let judge = |fen, value| finish(&board(fen), value);
        for fen in [
            "8/8/8/4k3/8/8/2BB4/4K3 w - - 0 1",
            "8/8/8/4k3/8/8/2BN4/4K3 b - - 0 1",
            "8/8/4r3/4k3/8/8/2RR4/4K3 w - - 0 1",
            "8/8/4r3/4k3/8/8/3Q4/4K3 b - - 0 1",
        ] {
            assert_eq!(judge(fen, 0), judge(fen, 500), "{fen}");
        }
        for fen in [
            START_FEN,
            "8/4p3/8/4k3/8/8/2BB4/4K3 w - - 0 1",
            "8/8/4r3/4k3/8/8/3R4/4K3 w - - 0 1",
        ] {
            assert!(judge(fen, 0) < judge(fen, 500), "{fen}");
        }
    }

    /// Finds the exact exchange value by bisecting the threshold.
    fn see(fen: &str, text: &str) -> i32 {
        let board = board(fen);
        let m = *legal_moves(&board)
            .iter()
            .find(|m| m.to_string() == text)
            .unwrap();
        let (mut low, mut high) = (-30_000i32, 30_000);
        while low < high {
            let middle = (low + high + 1).div_euclid(2);
            if see_at_least(&board, m, middle) {
                low = middle
            } else {
                high = middle - 1
            }
        }
        low
    }

    #[test]
    fn exchange_evaluation() {
        let [pawn, knight, bishop, rook, queen, _] = PIECE_VALUE;
        // Undefended pawn.
        assert_eq!(
            see("1k1r4/1pp4p/p7/4p3/8/P5P1/1PP4P/2K1R3 w - - 0 1", "e1e5"),
            pawn
        );
        // Defended pawn taken by a knight, with x-rays on both sides.
        let xray = "1k1r3q/1ppn3p/p4b2/4p3/8/P2N2P1/1PP1R1BP/2K1Q3 w - - 0 1";
        assert_eq!(see(xray, "d3e5"), pawn - knight);
        // Rook takes a pawn defended by a pawn.
        assert_eq!(
            see("4k3/8/3p4/4p3/8/8/4R3/4K3 w - - 0 1", "e2e5"),
            pawn - rook
        );
        // En passant.
        assert_eq!(see("4k3/8/8/3pP3/8/8/8/4K3 w - d6 0 1", "e5d6"), pawn);
        // Promotion, free and into a recapture.
        assert_eq!(see("8/P6k/8/8/8/8/8/4K3 w - - 0 1", "a7a8q"), queen - pawn);
        assert_eq!(see("1r6/P6k/8/8/8/8/8/4K3 w - - 0 1", "a7a8q"), -pawn);
        // The king may take back only if the square is no longer defended.
        assert_eq!(see("8/8/4k3/3p4/8/8/3R4/3RK3 w - - 0 1", "d2d5"), pawn);
        assert_eq!(
            see("8/8/4k3/3p4/8/8/3R4/4K3 w - - 0 1", "d2d5"),
            pawn - rook
        );
        // A quiet move onto an attacked square loses the piece.
        assert_eq!(see("4k3/8/3p4/8/8/8/6B1/4K3 w - - 0 1", "g2e4"), 0);
        assert_eq!(see("4k3/8/3p4/8/8/6B1/8/4K3 w - - 0 1", "g3e5"), -bishop);
    }
}
