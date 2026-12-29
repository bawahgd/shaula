//! Position state: piece placement, incremental copy-make updates, Zobrist
//! hashing, attack queries and FEN.

use std::fmt;

use crate::bitboard::{
    Bitboard, DARK_SQUARES, RANK_1, RANK_8, between, bishop_attacks, forward, king_attacks,
    knight_attacks, lsb, more_than_one, pawn_attacks, rook_attacks, sideways, squares,
};
use crate::types::{Color, Move, PieceType, Square};

pub const START_FEN: &str = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1";

// Castling rights, one bit each.
const WHITE_SHORT: u8 = 1;
const WHITE_LONG: u8 = 2;
const BLACK_SHORT: u8 = 4;
const BLACK_LONG: u8 = 8;

/// FEN letter, right, king home square and rook home square.
const CASTLING: [(char, u8, Color, u8, u8); 4] = [
    ('K', WHITE_SHORT, Color::White, 4, 7),
    ('Q', WHITE_LONG, Color::White, 4, 0),
    ('k', BLACK_SHORT, Color::Black, 60, 63),
    ('q', BLACK_LONG, Color::Black, 60, 56),
];

/// Rights that survive a move from or to each square. Moving the king or a
/// rook, or capturing a rook at home, clears the matching bits.
static SURVIVING_RIGHTS: [u8; 64] = {
    let mut table = [15; 64];
    let mut i = 0;
    while i < CASTLING.len() {
        let (_, right, _, king, rook) = CASTLING[i];
        table[king as usize] &= !right;
        table[rook as usize] &= !right;
        i += 1;
    }
    table
};

struct Zobrist {
    pieces: [[[u64; 64]; 6]; 2],
    castling: [u64; 16],
    en_passant_file: [u64; 8],
    black_to_move: u64,
}

static ZOBRIST: Zobrist = Zobrist::generate();

impl Zobrist {
    const fn generate() -> Zobrist {
        let mut keys = Zobrist {
            pieces: [[[0; 64]; 6]; 2],
            castling: [0; 16],
            en_passant_file: [0; 8],
            black_to_move: 0,
        };
        let mut counter = 0;
        let mut i = 0;
        while i < 2 * 6 * 64 {
            counter += 1;
            keys.pieces[i / 384][i / 64 % 6][i % 64] = splitmix64(counter);
            i += 1;
        }
        i = 0;
        while i < 16 {
            counter += 1;
            keys.castling[i] = splitmix64(counter);
            i += 1;
        }
        i = 0;
        while i < 8 {
            counter += 1;
            keys.en_passant_file[i] = splitmix64(counter);
            i += 1;
        }
        keys.black_to_move = splitmix64(counter + 1);
        keys
    }
}

/// The `n`-th output of the SplitMix64 generator.
const fn splitmix64(n: u64) -> u64 {
    let mut z = n.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// A complete chess position. Small and `Copy`, so making a move means copying
/// the board and updating the copy; there is nothing to undo.
#[derive(Clone, Copy)]
pub struct Board {
    pieces: [Bitboard; 6],
    colors: [Bitboard; 2],
    mailbox: [Option<PieceType>; 64],
    hash: u64,
    /// Key of the pawn structure alone.
    pawn_hash: u64,
    /// Enemy pieces giving check to the side to move.
    checkers: Bitboard,
    /// Set only when an en passant capture is actually legal, so that equal
    /// positions always have equal hashes.
    en_passant: Option<Square>,
    side: Color,
    castling: u8,
    halfmove_clock: u8,
    plies_since_null: u8,
    fullmove_number: u16,
}

impl Board {
    fn empty() -> Board {
        Board {
            pieces: [0; 6],
            colors: [0; 2],
            mailbox: [None; 64],
            hash: 0,
            pawn_hash: 0,
            checkers: 0,
            en_passant: None,
            side: Color::White,
            castling: 0,
            halfmove_clock: 0,
            plies_since_null: 0,
            fullmove_number: 1,
        }
    }

    pub fn start() -> Board {
        Board::from_fen(START_FEN).expect("the starting position is valid")
    }

    // -- Queries ------------------------------------------------------------

    #[inline]
    pub fn side_to_move(&self) -> Color {
        self.side
    }

    #[inline]
    pub fn hash(&self) -> u64 {
        self.hash
    }

    #[inline]
    pub fn pawn_hash(&self) -> u64 {
        self.pawn_hash
    }

    #[inline]
    pub fn occupied(&self) -> Bitboard {
        self.colors[0] | self.colors[1]
    }

    /// All pieces of one colour.
    #[inline]
    pub fn color(&self, color: Color) -> Bitboard {
        self.colors[color as usize]
    }

    /// All pieces of one type, both colours.
    #[inline]
    pub fn kind(&self, kind: PieceType) -> Bitboard {
        self.pieces[kind as usize]
    }

    #[inline]
    pub fn pieces(&self, color: Color, kind: PieceType) -> Bitboard {
        self.pieces[kind as usize] & self.colors[color as usize]
    }

    /// Bishops and queens of both colours.
    #[inline]
    pub fn diagonal_sliders(&self) -> Bitboard {
        self.kind(PieceType::Bishop) | self.kind(PieceType::Queen)
    }

    /// Rooks and queens of both colours.
    #[inline]
    pub fn straight_sliders(&self) -> Bitboard {
        self.kind(PieceType::Rook) | self.kind(PieceType::Queen)
    }

    #[inline]
    pub fn piece_on(&self, sq: Square) -> Option<PieceType> {
        self.mailbox[sq.index()]
    }

    #[inline]
    pub fn king(&self, color: Color) -> Square {
        lsb(self.pieces(color, PieceType::King))
    }

    #[inline]
    pub fn checkers(&self) -> Bitboard {
        self.checkers
    }

    #[inline]
    pub fn in_check(&self) -> bool {
        self.checkers != 0
    }

    #[inline]
    pub fn en_passant(&self) -> Option<Square> {
        self.en_passant
    }

    #[inline]
    pub fn halfmove_clock(&self) -> usize {
        self.halfmove_clock as usize
    }

    /// How many plies back the current position could possibly have occurred
    /// before: irreversible moves and null moves both end the window.
    #[inline]
    pub fn repetition_window(&self) -> usize {
        self.halfmove_clock.min(self.plies_since_null) as usize
    }

    #[inline]
    pub fn can_castle_short(&self, color: Color) -> bool {
        self.castling & [WHITE_SHORT, BLACK_SHORT][color as usize] != 0
    }

    #[inline]
    pub fn can_castle_long(&self, color: Color) -> bool {
        self.castling & [WHITE_LONG, BLACK_LONG][color as usize] != 0
    }

    /// Whether `color` has anything besides pawns and the king. Without such a
    /// piece zugzwang is common and null-move pruning is unsound.
    #[inline]
    pub fn has_non_pawn_material(&self, color: Color) -> bool {
        let simple = self.kind(PieceType::Pawn) | self.kind(PieceType::King);
        self.color(color) & !simple != 0
    }

    /// Neither side can ever deliver mate: bare kings, a single minor piece, or
    /// only bishops that all live on one square colour.
    pub fn is_material_draw(&self) -> bool {
        let knights = self.kind(PieceType::Knight);
        let bishops = self.kind(PieceType::Bishop);
        if self.occupied() != knights | bishops | self.kind(PieceType::King) {
            return false;
        }
        !more_than_one(knights | bishops)
            || knights == 0 && (bishops & DARK_SQUARES == 0 || bishops & !DARK_SQUARES == 0)
    }

    // -- Attacks ------------------------------------------------------------

    /// Pieces of both colours attacking `sq`, given an occupancy.
    #[inline]
    pub fn attackers_to(&self, sq: Square, occupied: Bitboard) -> Bitboard {
        pawn_attacks(Color::Black, sq) & self.pieces(Color::White, PieceType::Pawn)
            | pawn_attacks(Color::White, sq) & self.pieces(Color::Black, PieceType::Pawn)
            | knight_attacks(sq) & self.kind(PieceType::Knight)
            | king_attacks(sq) & self.kind(PieceType::King)
            | bishop_attacks(sq, occupied) & self.diagonal_sliders()
            | rook_attacks(sq, occupied) & self.straight_sliders()
    }

    #[inline]
    pub fn is_attacked(&self, sq: Square, by: Color, occupied: Bitboard) -> bool {
        let enemy = self.color(by);
        pawn_attacks(!by, sq) & self.kind(PieceType::Pawn) & enemy != 0
            || knight_attacks(sq) & self.kind(PieceType::Knight) & enemy != 0
            || king_attacks(sq) & self.kind(PieceType::King) & enemy != 0
            || bishop_attacks(sq, occupied) & self.diagonal_sliders() & enemy != 0
            || rook_attacks(sq, occupied) & self.straight_sliders() & enemy != 0
    }

    /// Every square that `color` attacks, including those of its own pieces.
    pub fn attacked_by(&self, color: Color) -> Bitboard {
        let own = self.color(color);
        let leapers = squares(self.pieces(color, PieceType::Knight)).map(knight_attacks);
        let diagonal =
            squares(own & self.diagonal_sliders()).map(|sq| bishop_attacks(sq, self.occupied()));
        let straight =
            squares(own & self.straight_sliders()).map(|sq| rook_attacks(sq, self.occupied()));
        leapers.chain(diagonal).chain(straight).fold(
            sideways(forward(self.pieces(color, PieceType::Pawn), color))
                | king_attacks(self.king(color)),
            |all, attacks| all | attacks,
        )
    }

    /// Pieces of the side to move that are the only thing between the king of
    /// `king_color` and an enemy slider aiming at it. For the mover's own king
    /// these are the pinned pieces, for the other king they can discover check.
    pub fn lone_blockers(&self, king_color: Color) -> Bitboard {
        let king = self.king(king_color);
        let snipers = self.color(!king_color)
            & (bishop_attacks(king, 0) & self.diagonal_sliders()
                | rook_attacks(king, 0) & self.straight_sliders());
        let mut found = 0;
        for sniper in squares(snipers) {
            let blockers = between(king, sniper) & self.occupied();
            if !more_than_one(blockers) {
                found |= blockers;
            }
        }
        found & self.color(self.side)
    }

    /// Whether capturing en passant from `from` to `to` leaves the mover's own
    /// king safe. Two pawns vanish from their squares at once, which can open
    /// lines that ordinary pin detection does not see, so the resulting
    /// occupancy is tested directly.
    pub fn en_passant_is_safe(&self, from: Square, to: Square) -> bool {
        let captured = Square::from_coords(to.file(), from.rank()).bb();
        let occupied = self.occupied() ^ from.bb() ^ captured | to.bb();
        let attackers = self.attackers_to(self.king(self.side), occupied);
        attackers & self.color(!self.side) & !captured == 0
    }

    // -- Updates ------------------------------------------------------------

    #[inline]
    fn toggle_key(&mut self, color: Color, kind: PieceType, sq: Square) {
        let key = ZOBRIST.pieces[color as usize][kind as usize][sq.index()];
        self.hash ^= key;
        if kind == PieceType::Pawn {
            self.pawn_hash ^= key;
        }
    }

    #[inline]
    fn put(&mut self, color: Color, kind: PieceType, sq: Square) {
        self.pieces[kind as usize] |= sq.bb();
        self.colors[color as usize] |= sq.bb();
        self.mailbox[sq.index()] = Some(kind);
        self.toggle_key(color, kind, sq);
    }

    #[inline]
    fn remove(&mut self, color: Color, kind: PieceType, sq: Square) {
        self.pieces[kind as usize] ^= sq.bb();
        self.colors[color as usize] ^= sq.bb();
        self.mailbox[sq.index()] = None;
        self.toggle_key(color, kind, sq);
    }

    #[inline]
    fn switch_side(&mut self) {
        self.side = !self.side;
        self.hash ^= ZOBRIST.black_to_move;
        if let Some(sq) = self.en_passant.take() {
            self.hash ^= ZOBRIST.en_passant_file[sq.file() as usize];
        }
    }

    /// Records the en passant square if the side to move has a legal capture
    /// there.
    fn set_en_passant(&mut self, target: Square) {
        let candidates = pawn_attacks(!self.side, target) & self.pieces(self.side, PieceType::Pawn);
        if candidates != 0 && squares(candidates).any(|from| self.en_passant_is_safe(from, target))
        {
            self.en_passant = Some(target);
            self.hash ^= ZOBRIST.en_passant_file[target.file() as usize];
        }
    }

    fn update_checkers(&mut self) {
        let king = self.king(self.side);
        self.checkers = self.attackers_to(king, self.occupied()) & self.color(!self.side);
    }

    /// The position after `m`, which must be legal here.
    pub fn make_move(&self, m: Move) -> Board {
        let mut board = *self;
        let (us, them) = (self.side, !self.side);
        let (from, to) = (m.from(), m.to());
        let piece = self
            .piece_on(from)
            .expect("a move must start on an occupied square");

        board.halfmove_clock = board.halfmove_clock.saturating_add(1);
        board.plies_since_null = board.plies_since_null.saturating_add(1);
        if us == Color::Black {
            board.fullmove_number = board.fullmove_number.saturating_add(1);
        }

        if m.is_capture() {
            let target = if m.is_en_passant() {
                Square::from_coords(to.file(), from.rank())
            } else {
                to
            };
            let captured = self.piece_on(target).expect("a capture must have a victim");
            board.remove(them, captured, target);
            board.halfmove_clock = 0;
        }
        board.remove(us, piece, from);
        board.put(us, m.promotion().unwrap_or(piece), to);

        if piece == PieceType::Pawn {
            board.halfmove_clock = 0;
        } else if m.is_castle() {
            let (rook_from, rook_to) = if to.file() > from.file() {
                (7, 5)
            } else {
                (0, 3)
            };
            board.remove(
                us,
                PieceType::Rook,
                Square::from_coords(rook_from, from.rank()),
            );
            board.put(
                us,
                PieceType::Rook,
                Square::from_coords(rook_to, from.rank()),
            );
        }

        let rights = self.castling & SURVIVING_RIGHTS[from.index()] & SURVIVING_RIGHTS[to.index()];
        if rights != self.castling {
            board.hash ^= ZOBRIST.castling[(self.castling & 15) as usize]
                ^ ZOBRIST.castling[(rights & 15) as usize];
            board.castling = rights;
        }

        board.switch_side();
        if m.is_double_push() {
            board.set_en_passant(Square::from_coords(
                to.file(),
                (from.rank() + to.rank()) / 2,
            ));
        }
        board.update_checkers();
        board
    }

    /// The position after passing the turn. Must not be called while in check.
    pub fn make_null(&self) -> Board {
        debug_assert!(!self.in_check());
        let mut board = *self;
        board.halfmove_clock = board.halfmove_clock.saturating_add(1);
        board.plies_since_null = 0;
        board.switch_side();
        board
    }

    // -- FEN ----------------------------------------------------------------

    /// Parses a FEN. The move counters may be missing, as in EPD records.
    /// Positions the engine cannot search safely are rejected.
    pub fn from_fen(fen: &str) -> Result<Board, String> {
        let mut fields = fen.split_whitespace();
        let mut board = Board::empty();
        board.parse_placement(fields.next().ok_or("empty FEN")?)?;

        board.side = match fields.next() {
            Some("w") => Color::White,
            Some("b") => Color::Black,
            other => return Err(format!("bad side to move: {}", other.unwrap_or("missing"))),
        };
        if board.side == Color::Black {
            board.hash ^= ZOBRIST.black_to_move;
        }

        board.parse_castling(fields.next().unwrap_or("-"))?;
        board.hash ^= ZOBRIST.castling[(board.castling & 15) as usize];
        board.validate()?;

        // Needs a validated board, because it looks up the kings.
        let en_passant = fields.next().unwrap_or("-");
        if en_passant != "-" {
            let target = en_passant
                .parse()
                .map_err(|()| format!("bad en passant square: {en_passant}"))?;
            if board.double_push_just_passed(target) {
                board.set_en_passant(target);
            }
        }

        let mut counter = |name: &str, default: u16| match fields.next() {
            Some(text) => text
                .parse::<u16>()
                .map_err(|_| format!("bad {name}: {text}")),
            None => Ok(default),
        };
        board.halfmove_clock = counter("halfmove clock", 0)?.min(u8::MAX.into()) as u8;
        board.fullmove_number = counter("fullmove number", 1)?.max(1);
        board.plies_since_null = board.halfmove_clock;
        board.update_checkers();
        Ok(board)
    }

    fn parse_placement(&mut self, placement: &str) -> Result<(), String> {
        let rows: Vec<&str> = placement.split('/').collect();
        if rows.len() != 8 {
            return Err(format!("expected 8 ranks, found {}", rows.len()));
        }
        for (row, rank) in rows.iter().zip((0..8).rev()) {
            let mut file = 0;
            for c in row.chars() {
                if let Some(skip @ 1..=8) = c.to_digit(10) {
                    file += skip as u8;
                } else {
                    let kind = PieceType::from_char(c).ok_or(format!("bad piece letter: {c}"))?;
                    let color = if c.is_ascii_uppercase() {
                        Color::White
                    } else {
                        Color::Black
                    };
                    if file < 8 {
                        self.put(color, kind, Square::from_coords(file, rank));
                    }
                    file += 1;
                }
                if file > 8 {
                    break;
                }
            }
            if file != 8 {
                return Err(format!("rank {} does not have 8 files: {row}", rank + 1));
            }
        }
        Ok(())
    }

    fn parse_castling(&mut self, text: &str) -> Result<(), String> {
        if text == "-" {
            return Ok(());
        }
        for c in text.chars() {
            let &(_, right, color, king, rook) = CASTLING
                .iter()
                .find(|entry| entry.0 == c)
                .ok_or(format!("bad castling rights: {text}"))?;
            // Ignore rights that contradict the placement.
            let king_home = self.pieces(color, PieceType::King) & Square::new(king).bb() != 0;
            let rook_home = self.pieces(color, PieceType::Rook) & Square::new(rook).bb() != 0;
            if king_home && rook_home {
                self.castling |= right;
            }
        }
        Ok(())
    }

    fn validate(&self) -> Result<(), String> {
        for color in [Color::White, Color::Black] {
            if self.pieces(color, PieceType::King).count_ones() != 1 {
                return Err(format!("{color:?} must have exactly one king"));
            }
            if self.color(color).count_ones() > 16 {
                return Err(format!("{color:?} has more than 16 pieces"));
            }
        }
        if self.kind(PieceType::Pawn) & (RANK_1 | RANK_8) != 0 {
            return Err("pawn on the first or last rank".into());
        }
        if self.is_attacked(self.king(!self.side), self.side, self.occupied()) {
            return Err("the side not to move is in check".into());
        }
        Ok(())
    }

    /// Whether the placement is consistent with the opponent having just
    /// played a double pawn push over `target`.
    fn double_push_just_passed(&self, target: Square) -> bool {
        let seen_by_mover = target.relative_to(!self.side);
        if seen_by_mover.rank() != 2 {
            return false;
        }
        let relative = |rank| Square::from_coords(target.file(), rank).relative_to(!self.side);
        let (origin, destination) = (relative(1), relative(3));
        self.occupied() & (origin.bb() | target.bb()) == 0
            && self.pieces(!self.side, PieceType::Pawn) & destination.bb() != 0
    }

    pub fn to_fen(self) -> String {
        let mut fen = String::new();
        for rank in (0..8).rev() {
            let mut empty = 0;
            for file in 0..8 {
                match self.fen_letter(Square::from_coords(file, rank)) {
                    Some(letter) => {
                        if empty > 0 {
                            fen += &empty.to_string();
                            empty = 0;
                        }
                        fen.push(letter);
                    }
                    None => empty += 1,
                }
            }
            if empty > 0 {
                fen += &empty.to_string();
            }
            if rank > 0 {
                fen.push('/');
            }
        }
        let side = if self.side == Color::White { 'w' } else { 'b' };
        let mut castling: String = CASTLING
            .iter()
            .filter(|e| self.castling & e.1 != 0)
            .map(|e| e.0)
            .collect();
        if castling.is_empty() {
            castling.push('-');
        }
        let en_passant = self.en_passant.map_or("-".into(), |sq| sq.to_string());
        let (halfmove, fullmove) = (self.halfmove_clock, self.fullmove_number);
        format!("{fen} {side} {castling} {en_passant} {halfmove} {fullmove}")
    }

    fn fen_letter(&self, sq: Square) -> Option<char> {
        let letter = self.piece_on(sq)?.to_char();
        let white = self.color(Color::White) & sq.bb() != 0;
        Some(if white {
            letter.to_ascii_uppercase()
        } else {
            letter
        })
    }
}

/// Text diagram for the `d` debugging command.
impl fmt::Display for Board {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for rank in (0..8).rev() {
            write!(f, "{} ", rank + 1)?;
            for file in 0..8 {
                let letter = self
                    .fen_letter(Square::from_coords(file, rank))
                    .unwrap_or('.');
                write!(f, " {letter}")?;
            }
            writeln!(f)?;
        }
        writeln!(f, "   a b c d e f g h\n")?;
        writeln!(f, "fen {}", self.to_fen())?;
        write!(f, "key {:016x}", self.hash)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::movegen::legal_moves;

    const KIWIPETE: &str = "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1";

    #[test]
    fn attacked_squares_match_the_single_square_check() {
        let kiwipete = Board::from_fen(KIWIPETE).unwrap();
        let mut boards = vec![Board::start(), kiwipete];
        boards.extend(
            legal_moves(&kiwipete)
                .iter()
                .map(|&m| kiwipete.make_move(m)),
        );
        for board in boards {
            for color in [Color::White, Color::Black] {
                let expected = squares(!0)
                    .filter(|&sq| board.is_attacked(sq, color, board.occupied()))
                    .fold(0, |all, sq| all | sq.bb());
                assert_eq!(board.attacked_by(color), expected, "{}", board.to_fen());
            }
        }
    }

    /// Rebuilds every incrementally maintained field from scratch.
    fn assert_consistent(board: &Board) {
        let mut fresh = Board::empty();
        for sq in squares(!0) {
            let on = |color| board.color(color) & sq.bb() != 0;
            assert!(!(on(Color::White) && on(Color::Black)));
            if let Some(kind) = board.piece_on(sq) {
                fresh.put(
                    if on(Color::White) {
                        Color::White
                    } else {
                        Color::Black
                    },
                    kind,
                    sq,
                );
            }
        }
        fresh.side = board.side;
        fresh.castling = board.castling;
        if board.side == Color::Black {
            fresh.hash ^= ZOBRIST.black_to_move;
        }
        fresh.hash ^= ZOBRIST.castling[board.castling as usize];
        if let Some(sq) = board.en_passant {
            fresh.set_en_passant(sq);
            assert_eq!(
                fresh.en_passant, board.en_passant,
                "unusable ep square stored"
            );
        }
        fresh.update_checkers();

        assert_eq!(fresh.pieces, board.pieces);
        assert_eq!(fresh.colors, board.colors);
        assert_eq!(fresh.hash, board.hash, "{}", board.to_fen());
        assert_eq!(fresh.pawn_hash, board.pawn_hash);
        assert_eq!(fresh.checkers, board.checkers);
    }

    fn walk(board: &Board, depth: u32) {
        assert_consistent(board);
        if depth > 0 {
            for &m in legal_moves(board).iter() {
                walk(&board.make_move(m), depth - 1);
            }
        }
    }

    #[test]
    fn incremental_state_matches_a_rebuild() {
        for fen in [
            START_FEN,
            KIWIPETE,
            "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1",
            "r3k2r/Pppp1ppp/1b3nbN/nP6/BBP1P3/q4N2/Pp1P2PP/R2Q1RK1 w kq - 0 1",
        ] {
            walk(&Board::from_fen(fen).unwrap(), 3);
        }
    }

    #[test]
    fn fen_round_trips() {
        for fen in [
            START_FEN,
            KIWIPETE,
            "rnbqkbnr/ppp1p1pp/8/3pPp2/8/8/PPPP1PPP/RNBQKBNR w KQkq f6 0 3",
            "8/8/8/8/8/4k3/8/4K2R b K - 37 91",
        ] {
            assert_eq!(Board::from_fen(fen).unwrap().to_fen(), fen);
        }
    }

    #[test]
    fn bad_fens_are_rejected_without_panicking() {
        for fen in [
            "",
            "hello",
            "8/8/8/8/8/8/8/8 w - - 0 1",
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR",
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR x KQkq - 0 1",
            "rnbqkbnr/pppppppp/9/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNRR w KQkq - 0 1",
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP w KQkq - 0 1",
            "4k3/8/8/8/8/8/8/4K2P w - - 0 1",
            "4k3/8/8/8/8/8/8/KK6 w - - 0 1",
            "4k3/4R3/8/8/8/8/8/4K3 w - - 0 1",
            "4k3/8/8/8/8/8/8/4K3 w - e9 0 1",
            "4k3/8/8/8/8/8/8/4K3 w X - 0 1",
        ] {
            assert!(Board::from_fen(fen).is_err(), "accepted {fen:?}");
        }
    }

    #[test]
    fn en_passant_square_is_kept_only_when_capturable() {
        let play = |board: &Board, text: &str| {
            let moves = legal_moves(board);
            let m = moves.iter().find(|m| m.to_string() == text).unwrap();
            board.make_move(*m)
        };
        // Nobody can capture on e3, so the hash must equal the plain position.
        let after = play(&Board::start(), "e2e4");
        assert_eq!(after.en_passant(), None);
        let with_square = "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq e3 0 1";
        assert_eq!(Board::from_fen(with_square).unwrap().hash(), after.hash());

        // A black pawn on d4 can.
        let fen = "4k3/8/8/8/3p4/8/4P3/4K3 w - - 0 1";
        let after = play(&Board::from_fen(fen).unwrap(), "e2e4");
        assert_eq!(after.en_passant(), Some("e3".parse().unwrap()));

        // Capturing would expose the black king along the fourth rank.
        let fen = "8/8/8/8/k2p3R/8/4P3/4K3 w - - 0 1";
        let after = play(&Board::from_fen(fen).unwrap(), "e2e4");
        assert_eq!(after.en_passant(), None);
    }

    #[test]
    fn transpositions_share_a_hash() {
        let play = |moves: &[&str]| {
            moves.iter().fold(Board::start(), |board, text| {
                let legal = legal_moves(&board);
                board.make_move(*legal.iter().find(|m| m.to_string() == *text).unwrap())
            })
        };
        let a = play(&["g1f3", "g8f6", "b1c3", "b8c6"]);
        let b = play(&["b1c3", "b8c6", "g1f3", "g8f6"]);
        assert_eq!(a.hash(), b.hash());
        // Losing castling rights changes the position even if the pieces return.
        let c = play(&[
            "g1f3", "g8f6", "h1g1", "f6g8", "g1h1", "g8f6", "b1c3", "b8c6",
        ]);
        assert_ne!(a.hash(), c.hash());
    }

    #[test]
    fn material_draws() {
        let is_draw = |fen: &str| Board::from_fen(fen).unwrap().is_material_draw();
        assert!(is_draw("4k3/8/8/8/8/8/8/4K3 w - - 0 1"));
        assert!(is_draw("4k3/8/8/8/8/8/8/4KN2 w - - 0 1"));
        assert!(is_draw("4kb2/8/8/8/8/8/8/2B1K3 w - - 0 1"));
        assert!(!is_draw("2b1k3/8/8/8/8/8/8/2B1K3 w - - 0 1"));
        assert!(!is_draw("4k3/8/8/8/8/8/8/3NKN2 w - - 0 1"));
        assert!(!is_draw("4k3/8/8/8/8/8/4P3/4K3 w - - 0 1"));
        assert!(!is_draw("4k3/8/8/8/8/8/8/4K2R w - - 0 1"));
    }
}
