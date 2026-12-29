//! Small value types shared by every module: colours, pieces, squares, moves
//! and score constants.

use std::fmt;
use std::ops::Not;
use std::str::FromStr;

/// Deepest ply the search may reach. Sizes every per-ply table.
pub const MAX_PLY: usize = 128;

/// Larger than any reachable score; still fits the 16-bit score field of the
/// transposition table.
pub const INFINITY: i32 = 32_000;
/// Score of delivering mate at the root. A mate found `n` plies deep scores
/// `MATE - n`, so shorter mates are always preferred.
pub const MATE: i32 = 31_000;
/// Scores at least this far from zero are "mate in N" scores.
pub const MATE_BOUND: i32 = MATE - MAX_PLY as i32;
pub const DRAW: i32 = 0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Color {
    White,
    Black,
}

impl Not for Color {
    type Output = Color;

    #[inline]
    fn not(self) -> Color {
        match self {
            Color::White => Color::Black,
            Color::Black => Color::White,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum PieceType {
    Pawn,
    Knight,
    Bishop,
    Rook,
    Queen,
    King,
}

impl PieceType {
    /// Every piece type, least valuable first.
    pub const ALL: [PieceType; 6] = [
        PieceType::Pawn,
        PieceType::Knight,
        PieceType::Bishop,
        PieceType::Rook,
        PieceType::Queen,
        PieceType::King,
    ];

    /// Parses a FEN piece letter of either case.
    pub fn from_char(c: char) -> Option<PieceType> {
        Some(match c.to_ascii_lowercase() {
            'p' => PieceType::Pawn,
            'n' => PieceType::Knight,
            'b' => PieceType::Bishop,
            'r' => PieceType::Rook,
            'q' => PieceType::Queen,
            'k' => PieceType::King,
            _ => return None,
        })
    }

    /// Lower-case FEN letter.
    pub fn to_char(self) -> char {
        ['p', 'n', 'b', 'r', 'q', 'k'][self as usize]
    }
}

/// A board square, numbered a1 = 0, b1 = 1, ... h8 = 63.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Square(u8);

impl Square {
    #[inline]
    pub const fn new(index: u8) -> Square {
        Square(index & 63)
    }

    #[inline]
    pub const fn from_coords(file: u8, rank: u8) -> Square {
        Square(((rank & 7) << 3) | (file & 7))
    }

    /// Table index. The mask is redundant at run time but lets the compiler
    /// drop the bounds check on every 64-entry table.
    #[inline]
    pub const fn index(self) -> usize {
        (self.0 & 63) as usize
    }

    #[inline]
    pub const fn file(self) -> u8 {
        self.0 & 7
    }

    #[inline]
    pub const fn rank(self) -> u8 {
        self.0 >> 3
    }

    /// Bitboard with only this square set.
    #[inline]
    pub const fn bb(self) -> u64 {
        1 << (self.0 & 63)
    }

    /// The square as seen from `color`'s side of the board, so that rank 0 is
    /// always that side's back rank.
    #[inline]
    pub const fn relative_to(self, color: Color) -> Square {
        match color {
            Color::White => self,
            Color::Black => Square(self.0 ^ 56),
        }
    }

    /// How many moves a king needs from here to `other`.
    #[inline]
    pub const fn distance(self, other: Square) -> i32 {
        let files = self.file().abs_diff(other.file());
        let ranks = self.rank().abs_diff(other.rank());
        if files > ranks {
            files as i32
        } else {
            ranks as i32
        }
    }
}

impl fmt::Display for Square {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let file = (b'a' + self.file()) as char;
        let rank = (b'1' + self.rank()) as char;
        write!(f, "{file}{rank}")
    }
}

impl FromStr for Square {
    type Err = ();

    fn from_str(s: &str) -> Result<Square, ()> {
        match s.as_bytes() {
            [file @ b'a'..=b'h', rank @ b'1'..=b'8'] => {
                Ok(Square::from_coords(file - b'a', rank - b'1'))
            }
            _ => Err(()),
        }
    }
}

/// A move packed into 16 bits: 6 bits origin, 6 bits destination, 4 flag bits.
///
/// Flag bit 2 marks captures and flag bit 3 marks promotions; for promotions
/// the two low bits select the piece.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Move(u16);

impl Move {
    /// "No move". Never produced by the move generator (a1 to a1).
    pub const NULL: Move = Move(0);

    pub const QUIET: u16 = 0;
    pub const DOUBLE_PUSH: u16 = 1;
    pub const CASTLE_KING: u16 = 2;
    pub const CASTLE_QUEEN: u16 = 3;
    pub const CAPTURE: u16 = 4;
    pub const EN_PASSANT: u16 = 5;
    pub const PROMOTION: u16 = 8;

    const PROMOTION_PIECES: [PieceType; 4] = [
        PieceType::Knight,
        PieceType::Bishop,
        PieceType::Rook,
        PieceType::Queen,
    ];

    #[inline]
    pub const fn new(from: Square, to: Square, flag: u16) -> Move {
        Move(from.0 as u16 | (to.0 as u16) << 6 | flag << 12)
    }

    #[inline]
    pub const fn from(self) -> Square {
        Square((self.0 & 63) as u8)
    }

    #[inline]
    pub const fn to(self) -> Square {
        Square((self.0 >> 6 & 63) as u8)
    }

    #[inline]
    const fn flag(self) -> u16 {
        self.0 >> 12
    }

    #[inline]
    pub const fn is_capture(self) -> bool {
        self.flag() & Move::CAPTURE != 0
    }

    #[inline]
    pub const fn is_en_passant(self) -> bool {
        self.flag() == Move::EN_PASSANT
    }

    #[inline]
    pub const fn is_double_push(self) -> bool {
        self.flag() == Move::DOUBLE_PUSH
    }

    #[inline]
    pub const fn is_castle(self) -> bool {
        matches!(self.flag(), Move::CASTLE_KING | Move::CASTLE_QUEEN)
    }

    #[inline]
    pub fn promotion(self) -> Option<PieceType> {
        if self.flag() & Move::PROMOTION != 0 {
            Some(Move::PROMOTION_PIECES[(self.flag() & 3) as usize])
        } else {
            None
        }
    }

    /// Neither a capture nor a promotion.
    #[inline]
    pub const fn is_quiet(self) -> bool {
        self.flag() & (Move::CAPTURE | Move::PROMOTION) == 0
    }
}

/// Long algebraic notation as used by UCI, e.g. `e2e4` or `e7e8q`.
impl fmt::Display for Move {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if *self == Move::NULL {
            return write!(f, "0000");
        }
        write!(f, "{}{}", self.from(), self.to())?;
        match self.promotion() {
            Some(piece) => write!(f, "{}", piece.to_char()),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn square_text_round_trips() {
        for i in 0..64 {
            let sq = Square::new(i);
            assert_eq!(sq.to_string().parse(), Ok(sq));
        }
        assert_eq!("e4".parse(), Ok(Square::from_coords(4, 3)));
        for bad in ["", "e", "e9", "i1", "e44"] {
            assert!(bad.parse::<Square>().is_err(), "{bad:?} should not parse");
        }
    }

    #[test]
    fn move_packing_keeps_every_field() {
        let (from, to) = (Square::from_coords(6, 6), Square::from_coords(7, 7));
        let m = Move::new(from, to, Move::PROMOTION | Move::CAPTURE | 3);
        assert_eq!((m.from(), m.to()), (from, to));
        assert_eq!(m.promotion(), Some(PieceType::Queen));
        assert!(m.is_capture() && !m.is_en_passant() && !m.is_castle() && !m.is_quiet());
        assert_eq!(m.to_string(), "g7h8q");

        let castle = Move::new(Square::new(4), Square::new(6), Move::CASTLE_KING);
        assert!(castle.is_castle() && castle.is_quiet() && castle.promotion().is_none());
        assert_eq!(Move::NULL.to_string(), "0000");
    }
}
