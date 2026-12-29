//! Bitboard helpers and precomputed attack tables.
//!
//! Every table is built by `const fn`s at compile time, so a lookup is a plain
//! array read: no lazy initialisation, no locking and no `unsafe`.

use crate::types::{Color, Square};

pub type Bitboard = u64;

pub const FILE_A: Bitboard = 0x0101_0101_0101_0101;
pub const FILE_H: Bitboard = FILE_A << 7;
pub const RANK_1: Bitboard = 0xFF;
pub const RANK_3: Bitboard = RANK_1 << 16;
pub const RANK_6: Bitboard = RANK_1 << 40;
pub const RANK_8: Bitboard = RANK_1 << 56;
pub const DARK_SQUARES: Bitboard = 0xAA55_AA55_AA55_AA55;

/// Iterates over the set squares of a bitboard, a1 first.
pub struct Squares(Bitboard);

#[inline]
pub fn squares(bb: Bitboard) -> Squares {
    Squares(bb)
}

impl Iterator for Squares {
    type Item = Square;

    #[inline]
    fn next(&mut self) -> Option<Square> {
        if self.0 == 0 {
            return None;
        }
        let sq = lsb(self.0);
        self.0 &= self.0 - 1;
        Some(sq)
    }
}

/// Lowest set square. `bb` must not be empty.
#[inline]
pub fn lsb(bb: Bitboard) -> Square {
    debug_assert!(bb != 0);
    Square::new(bb.trailing_zeros() as u8)
}

#[inline]
pub fn more_than_one(bb: Bitboard) -> bool {
    bb & bb.wrapping_sub(1) != 0
}

/// Shifts every square one rank towards `color`'s promotion rank.
#[inline]
pub fn forward(bb: Bitboard, color: Color) -> Bitboard {
    match color {
        Color::White => bb << 8,
        Color::Black => bb >> 8,
    }
}

/// Every square next to a set square on the same rank.
#[inline]
pub fn sideways(bb: Bitboard) -> Bitboard {
    (bb & !FILE_H) << 1 | (bb & !FILE_A) >> 1
}

// ---------------------------------------------------------------------------
// Leapers
// ---------------------------------------------------------------------------

const KNIGHT_STEPS: [(i32, i32); 8] = [
    (1, 2),
    (2, 1),
    (2, -1),
    (1, -2),
    (-1, -2),
    (-2, -1),
    (-2, 1),
    (-1, 2),
];
const KING_STEPS: [(i32, i32); 8] = [
    (1, 0),
    (1, 1),
    (0, 1),
    (-1, 1),
    (-1, 0),
    (-1, -1),
    (0, -1),
    (1, -1),
];

static KNIGHT_ATTACKS: [Bitboard; 64] = leaper_table(&KNIGHT_STEPS);
static KING_ATTACKS: [Bitboard; 64] = leaper_table(&KING_STEPS);
static PAWN_ATTACKS: [[Bitboard; 64]; 2] = [
    leaper_table(&[(-1, 1), (1, 1)]),
    leaper_table(&[(-1, -1), (1, -1)]),
];

/// The square `(file, rank)` as a bitboard, or empty if it is off the board.
const fn square_bb(file: i32, rank: i32) -> Bitboard {
    if file < 0 || file > 7 || rank < 0 || rank > 7 {
        0
    } else {
        1 << (rank * 8 + file)
    }
}

const fn leaper_table(steps: &[(i32, i32)]) -> [Bitboard; 64] {
    let mut table = [0; 64];
    let mut sq = 0;
    while sq < 64 {
        let mut i = 0;
        while i < steps.len() {
            let (df, dr) = steps[i];
            table[sq] |= square_bb(sq as i32 % 8 + df, sq as i32 / 8 + dr);
            i += 1;
        }
        sq += 1;
    }
    table
}

#[inline]
pub fn knight_attacks(sq: Square) -> Bitboard {
    KNIGHT_ATTACKS[sq.index()]
}

#[inline]
pub fn king_attacks(sq: Square) -> Bitboard {
    KING_ATTACKS[sq.index()]
}

/// Squares attacked by a pawn of `color` standing on `sq`.
#[inline]
pub fn pawn_attacks(color: Color, sq: Square) -> Bitboard {
    PAWN_ATTACKS[color as usize][sq.index()]
}

// ---------------------------------------------------------------------------
// Sliders: fancy magic bitboards
// ---------------------------------------------------------------------------

/// Ray directions, in opposite pairs.
type Directions = [(i32, i32); 4];

const BISHOP_DIRECTIONS: Directions = [(1, 1), (-1, -1), (1, -1), (-1, 1)];
const ROOK_DIRECTIONS: Directions = [(1, 0), (-1, 0), (0, 1), (0, -1)];

const BISHOP_ENTRIES: usize = 5_248;
const ROOK_ENTRIES: usize = 102_400;

/// Hashes the blockers relevant to one square into its slice of
/// [`SLIDER_ATTACKS`].
#[derive(Clone, Copy)]
struct Magic {
    mask: Bitboard,
    factor: u64,
    offset: u32,
    shift: u32,
}

impl Magic {
    #[inline]
    const fn index(&self, occupied: Bitboard) -> usize {
        let hash = (occupied & self.mask).wrapping_mul(self.factor) >> (self.shift & 63);
        self.offset as usize + hash as usize
    }
}

static BISHOP_MAGICS: [Magic; 64] = build_magics(&BISHOP_FACTORS, &BISHOP_DIRECTIONS, 0);
static ROOK_MAGICS: [Magic; 64] = build_magics(&ROOK_FACTORS, &ROOK_DIRECTIONS, BISHOP_ENTRIES);
static SLIDER_ATTACKS: [Bitboard; BISHOP_ENTRIES + ROOK_ENTRIES] = build_slider_attacks();

/// Reference attack generator: walks each ray until it hits a blocker.
const fn walk_rays(sq: usize, occupied: Bitboard, directions: &[(i32, i32)]) -> Bitboard {
    let mut attacks = 0;
    let mut i = 0;
    while i < directions.len() {
        let (df, dr) = directions[i];
        let (mut file, mut rank) = (sq as i32 % 8 + df, sq as i32 / 8 + dr);
        loop {
            let bb = square_bb(file, rank);
            attacks |= bb;
            if bb == 0 || occupied & bb != 0 {
                break;
            }
            file += df;
            rank += dr;
        }
        i += 1;
    }
    attacks
}

/// Attacks both ways along one line through `sq`, which `line` excludes.
/// Subtracting the slider borrows from the first blocker above it; the mirrored
/// board does the same downwards. Far cheaper for the compiler to evaluate than
/// walking rays.
const fn line_attacks(sq: usize, line: Bitboard, occupied: Bitboard) -> Bitboard {
    let slider: Bitboard = 1 << sq;
    let blockers = occupied & line;
    let up = blockers.wrapping_sub(slider << 1);
    let down = blockers
        .reverse_bits()
        .wrapping_sub(slider.reverse_bits() << 1)
        .reverse_bits();
    (up ^ down) & line
}

/// Blockers that can change the attack set. The last square of each ray never
/// matters, because the slider reaches it whether or not it is occupied.
const fn relevant_blockers(sq: usize, directions: &Directions) -> Bitboard {
    let own_rank = RANK_1 << (sq / 8 * 8);
    let own_file = FILE_A << (sq % 8);
    let edges = ((RANK_1 | RANK_8) & !own_rank) | ((FILE_A | FILE_H) & !own_file);
    walk_rays(sq, 0, directions) & !edges
}

const fn build_magics(
    factors: &[u64; 64],
    directions: &Directions,
    first_offset: usize,
) -> [Magic; 64] {
    let mut magics = [Magic {
        mask: 0,
        factor: 0,
        offset: 0,
        shift: 0,
    }; 64];
    let mut offset = first_offset as u32;
    let mut sq = 0;
    while sq < 64 {
        let mask = relevant_blockers(sq, directions);
        let bits = mask.count_ones();
        magics[sq] = Magic {
            mask,
            factor: factors[sq],
            offset,
            shift: 64 - bits,
        };
        offset += 1 << bits;
        sq += 1;
    }
    magics
}

const fn build_slider_attacks() -> [Bitboard; BISHOP_ENTRIES + ROOK_ENTRIES] {
    let mut table = [0; BISHOP_ENTRIES + ROOK_ENTRIES];
    fill_slider_attacks(&mut table, &BISHOP_MAGICS, &BISHOP_DIRECTIONS);
    fill_slider_attacks(&mut table, &ROOK_MAGICS, &ROOK_DIRECTIONS);
    table
}

const fn fill_slider_attacks(
    table: &mut [Bitboard; BISHOP_ENTRIES + ROOK_ENTRIES],
    magics: &[Magic; 64],
    directions: &Directions,
) {
    let mut sq = 0;
    while sq < 64 {
        let magic = magics[sq];
        let (first, second) = directions.split_at(2);
        let (first, second) = (walk_rays(sq, 0, first), walk_rays(sq, 0, second));
        let mut blockers: Bitboard = 0;
        loop {
            table[magic.index(blockers)] =
                line_attacks(sq, first, blockers) | line_attacks(sq, second, blockers);
            // Carry-rippler: steps through every subset of the mask.
            blockers = blockers.wrapping_sub(magic.mask) & magic.mask;
            if blockers == 0 {
                break;
            }
        }
        sq += 1;
    }
}

#[inline]
pub fn bishop_attacks(sq: Square, occupied: Bitboard) -> Bitboard {
    SLIDER_ATTACKS[BISHOP_MAGICS[sq.index()].index(occupied)]
}

#[inline]
pub fn rook_attacks(sq: Square, occupied: Bitboard) -> Bitboard {
    SLIDER_ATTACKS[ROOK_MAGICS[sq.index()].index(occupied)]
}

// ---------------------------------------------------------------------------
// Lines, used for pins and check evasions
// ---------------------------------------------------------------------------

static BETWEEN: [[Bitboard; 64]; 64] = build_lines(false);
static LINE: [[Bitboard; 64]; 64] = build_lines(true);

const fn build_lines(whole_line: bool) -> [[Bitboard; 64]; 64] {
    let mut table = [[0; 64]; 64];
    let mut i = 0;
    while i < 4 * 64 {
        let (axis, a) = (i / 64, i % 64);
        let directions = if axis < 2 {
            &BISHOP_DIRECTIONS
        } else {
            &ROOK_DIRECTIONS
        };
        let (first, second) = directions.split_at(2);
        let from_a = walk_rays(a, 0, if axis % 2 == 0 { first } else { second });
        let whole = from_a | 1 << a;
        let mut rest = from_a;
        while rest != 0 {
            let b = rest.trailing_zeros() as usize;
            rest &= rest - 1;
            table[a][b] = if whole_line {
                whole
            } else {
                line_attacks(a, from_a, 1 << b) & line_attacks(b, whole ^ 1 << b, 1 << a)
            };
        }
        i += 1;
    }
    table
}

/// Squares strictly between two aligned squares; empty if they are not aligned.
#[inline]
pub fn between(a: Square, b: Square) -> Bitboard {
    BETWEEN[a.index()][b.index()]
}

/// The full board-wide line through two aligned squares; empty if not aligned.
#[inline]
pub fn line(a: Square, b: Square) -> Bitboard {
    LINE[a.index()][b.index()]
}

// Magic factors found by a random search with a fixed seed. The tests below
// check every one of them against the ray-walking reference.

#[rustfmt::skip]
const BISHOP_FACTORS: [u64; 64] = [
    0x10102002004A1420, 0x8020040400584008, 0x10510800811201C8, 0x5204042080000088,
    0x2204106880000002, 0x1401042004000000, 0x0400880410042004, 0x0028208200A02020,
    0x1500241990010E00, 0x8001200182020A40, 0x40004101030B0000, 0x8002041042000100,
    0x4010011041020038, 0x0000010421044000, 0x1500210808020A00, 0x8000088400880520,
    0x0405004010040100, 0x1005823210040108, 0x2708008102040011, 0x4048200404009100,
    0x0018104101400024, 0x0003000601190101, 0x8004803108491000, 0x8014241200820800,
    0x0006E080100C3040, 0x0501044A11041800, 0x9020300008004045, 0x0894080000220040,
    0x1001010083104000, 0x5004030040900080, 0x000400422C012400, 0x0002128698404812,
    0x1010108404900440, 0x0928021182084100, 0x2006080409020024, 0x1010202020180080,
    0xA010008200202200, 0x2098015100019004, 0x0002041440810811, 0x802A02020000B098,
    0x0009015090004060, 0x4000821082081001, 0x0100210040420800, 0x0800004010488A00,
    0x2000081104004040, 0x4C8E029015000082, 0x0420340322224842, 0x1298260043400210,
    0x0000822802400008, 0x00008A0101600000, 0x3040003412080021, 0x3040290220884800,
    0x4A1500401041004A, 0x8010200282020781, 0x0020203142209091, 0x0070300600902110,
    0x0040808800B62048, 0x0000810400C44420, 0x00080400440C0441, 0x8340080020840411,
    0x0000000104208200, 0x0000800810D00080, 0x0400530411080200, 0x4040702400932244,
];

#[rustfmt::skip]
const ROOK_FACTORS: [u64; 64] = [
    0x1080004008801020, 0x0840092002C03000, 0x1900200010400900, 0x0880100008000480,
    0x4200100420080200, 0x8100020100080400, 0x0200040110886200, 0x0200008040220411,
    0x0404800084400220, 0x0000401000402000, 0x0086001081220440, 0x0408800800100280,
    0x000A001201040820, 0x8848800200840080, 0x4001000100040200, 0x0442000102105084,
    0x9080010020804100, 0x0040404000201009, 0x0000808010002009, 0x2200090021D00100,
    0x0008008008040080, 0x0004004002010040, 0x0011040008015042, 0x00000A0001768104,
    0x0000800080204009, 0x2010004140002001, 0x9800200280100080, 0x1000100080080080,
    0x0442000A00049020, 0x2100040080020080, 0x0800120400900148, 0x0010040A00128541,
    0x2800804000800030, 0x1010002000400041, 0x4000200011004100, 0x0610008410800800,
    0x0400802402800800, 0xC100020080800400, 0x0002000802000401, 0x0182085882000401,
    0x0220204000808000, 0x2860100040024022, 0x0001002004110040, 0x99101042000A0020,
    0x0004080004008080, 0x0010040002008080, 0x2012004881020004, 0x8300842444820011,
    0x0088403882010200, 0x0820400080210100, 0x0110910040A00300, 0x0801100280080480,
    0x0242009008200600, 0x1002000489500200, 0x0040800200010080, 0x0091800041000080,
    0x0000209300488001, 0x04C1002414824001, 0x020020000B001041, 0x7000100004200901,
    0x8002002004100802, 0x30010002084C0007, 0x0888221800813004, 0x4000002840840112,
];

#[cfg(test)]
mod tests {
    use super::*;

    fn bb(names: &[&str]) -> Bitboard {
        names
            .iter()
            .map(|n| n.parse::<Square>().unwrap().bb())
            .fold(0, |a, b| a | b)
    }

    fn sq(name: &str) -> Square {
        name.parse().unwrap()
    }

    /// Exhaustive: every blocker subset of every square, for both sliders.
    #[test]
    fn magic_lookups_match_ray_walking() {
        for i in 0..64 {
            let square = Square::new(i);
            for (directions, lookup) in [
                (
                    &BISHOP_DIRECTIONS,
                    bishop_attacks as fn(Square, Bitboard) -> Bitboard,
                ),
                (&ROOK_DIRECTIONS, rook_attacks),
            ] {
                let mask = relevant_blockers(square.index(), directions);
                let mut blockers: Bitboard = 0;
                loop {
                    let expected = walk_rays(square.index(), blockers, directions);
                    assert_eq!(lookup(square, blockers), expected, "{square} {blockers:#x}");
                    // Pieces outside the mask must not disturb the lookup.
                    let noise = !mask & !walk_rays(square.index(), 0, directions);
                    assert_eq!(lookup(square, blockers | noise), expected);
                    blockers = blockers.wrapping_sub(mask) & mask;
                    if blockers == 0 {
                        break;
                    }
                }
            }
        }
    }

    #[test]
    fn leaper_attacks_do_not_wrap_around_the_board() {
        assert_eq!(knight_attacks(sq("a1")), bb(&["b3", "c2"]));
        assert_eq!(knight_attacks(sq("h8")), bb(&["g6", "f7"]));
        assert_eq!(king_attacks(sq("h1")), bb(&["g1", "g2", "h2"]));
        assert_eq!(pawn_attacks(Color::White, sq("a2")), bb(&["b3"]));
        assert_eq!(pawn_attacks(Color::Black, sq("h7")), bb(&["g6"]));
        assert_eq!(pawn_attacks(Color::White, sq("e4")), bb(&["d5", "f5"]));
    }

    #[test]
    fn between_and_line() {
        assert_eq!(between(sq("a1"), sq("d4")), bb(&["b2", "c3"]));
        assert_eq!(between(sq("e8"), sq("e5")), bb(&["e7", "e6"]));
        assert_eq!(between(sq("a1"), sq("b3")), 0);
        assert_eq!(between(sq("a1"), sq("b1")), 0);
        assert_eq!(line(sq("c1"), sq("e1")), RANK_1);
        assert_eq!(line(sq("b1"), sq("a2")), bb(&["b1", "a2"]));
        assert_eq!(line(sq("a1"), sq("c2")), 0);
    }

    #[test]
    fn fills_and_shifts() {
        assert_eq!(sideways(bb(&["a4", "h4"])), bb(&["b4", "g4"]));
        assert_eq!(squares(bb(&["a1", "c3", "h8"])).count(), 3);
        assert!(more_than_one(3) && !more_than_one(4) && !more_than_one(0));
        assert_eq!(
            DARK_SQUARES & bb(&["a1", "b1", "h8", "a8"]),
            bb(&["a1", "h8"])
        );
    }
}
