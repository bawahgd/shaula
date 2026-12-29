//! Neural network evaluation.
//!
//! 768 inputs (own or enemy, piece, square), seen once from each side, go
//! through one shared layer of [`HIDDEN`] neurons. Both halves, side to move
//! first, feed a single output. Its weights depend on the number of pieces left
//! ([`BUCKETS`] sets of them). The board is mirrored so that the king of the
//! viewing side is always on files a to d.
//!
//! A move changes only a few inputs, so the hidden layer is not computed from
//! scratch but derived from the one of a nearby position in the search tree.
//!
//! The weights in `shaula.net` come from the program in the folder `training`.

use std::sync::OnceLock;

use crate::bitboard::{Bitboard, squares};
use crate::board::Board;
use crate::eval::finish;
use crate::types::{Color, MAX_PLY, PieceType};

const INPUTS: usize = 768;
const HIDDEN: usize = 256;
/// Sets of output weights, chosen by the number of pieces on the board.
const BUCKETS: usize = 8;

/// Centipawns per unit of network output.
const SCALE: i64 = 400;
/// Fixed-point units of the weights before and after the hidden layer.
const QA: i16 = 255;
const QB: i64 = 64;

type Row = [i16; HIDDEN];

struct Network {
    inputs: Vec<Row>,
    biases: Row,
    outputs: [[Row; 2]; BUCKETS],
    output_biases: [i64; BUCKETS],
}

static NETWORK: OnceLock<Network> = OnceLock::new();

fn network() -> &'static Network {
    NETWORK.get_or_init(|| {
        let bytes = include_bytes!("shaula.net");
        assert_eq!(
            bytes.len(),
            2 * ((INPUTS + 1 + 2 * BUCKETS) * HIDDEN + BUCKETS)
        );
        let mut values = bytes
            .as_chunks()
            .0
            .iter()
            .map(|&pair| i16::from_le_bytes(pair));
        let mut value = || values.next().expect("the length was checked");
        let mut row = || std::array::from_fn(|_| value());
        Network {
            inputs: (0..INPUTS).map(|_| row()).collect(),
            biases: row(),
            outputs: std::array::from_fn(|_| [row(), row()]),
            output_biases: std::array::from_fn(|_| value() as i64),
        }
    })
}

/// The hidden layer from the view of one side, with the position it belongs to.
#[derive(Clone, Copy)]
struct View {
    values: Row,
    pieces: [[Bitboard; 6]; 2],
    mirrored: bool,
}

/// Evaluates positions along a search path.
pub struct Evaluator {
    network: &'static Network,
    /// Hidden layers of the last positions evaluated at each ply.
    views: Vec<[View; 2]>,
}

impl Evaluator {
    pub fn new() -> Evaluator {
        let network = network();
        let empty = View {
            values: network.biases,
            pieces: [[0; 6]; 2],
            mirrored: false,
        };
        Evaluator {
            network,
            views: vec![[empty; 2]; MAX_PLY + 1],
        }
    }

    /// Centipawns from the side to move's point of view.
    pub fn evaluate(&mut self, board: &Board, ply: usize) -> i32 {
        let pieces = [Color::White, Color::Black]
            .map(|color| PieceType::ALL.map(|kind| board.pieces(color, kind)));
        for color in [Color::White, Color::Black] {
            self.update(board, &pieces, color, ply);
        }
        let (us, them) = (board.side_to_move(), !board.side_to_move());
        let views = &self.views[ply];
        let bucket = (board.occupied().count_ones() as usize - 2) * BUCKETS / 31;
        let outputs = &self.network.outputs[bucket];
        let sum = activate(&views[us as usize].values, &outputs[0])
            + activate(&views[them as usize].values, &outputs[1]);
        let output = sum / QA as i64 + self.network.output_biases[bucket];
        finish(board, (output * SCALE / (QA as i64 * QB)) as i32)
    }

    /// Brings one view at `ply` up to date, starting from whatever is closest:
    /// the last position seen at this ply, the one before it, or an empty board.
    fn update(&mut self, board: &Board, pieces: &[[Bitboard; 6]; 2], side: Color, ply: usize) {
        let mirrored = board.king(side).file() >= 4;
        let distance = |view: &View| {
            if view.mirrored != mirrored {
                return u32::MAX;
            }
            let pairs = view.pieces.iter().flatten().zip(pieces.iter().flatten());
            pairs.map(|(old, new)| (old ^ new).count_ones()).sum()
        };
        let here = distance(&self.views[ply][side as usize]);
        if here == 0 {
            return;
        }
        let before = if ply > 0 {
            distance(&self.views[ply - 1][side as usize])
        } else {
            u32::MAX
        };
        let empty = board.occupied().count_ones();
        let start = View {
            values: self.network.biases,
            pieces: [[0; 6]; 2],
            mirrored,
        };
        let (earlier, later) = self.views.split_at_mut(ply);
        let view = &mut later[0][side as usize];
        let copy;
        let from = if before <= here && before <= empty {
            &earlier[ply - 1][side as usize]
        } else if empty < here {
            &start
        } else {
            copy = *view;
            &copy
        };

        let flip = if side == Color::Black { 56 } else { 0 } ^ if mirrored { 7 } else { 0 };
        let mut added = [&self.network.biases; 32];
        let mut removed = added;
        let (mut adds, mut subs) = (0, 0);
        for color in 0..2 {
            let enemy = if color == side as usize { 0 } else { 384 };
            for kind in 0..6 {
                let (old, new) = (from.pieces[color][kind], pieces[color][kind]);
                if old == new {
                    continue;
                }
                let row = |sq: usize| &self.network.inputs[enemy + kind * 64 + (sq ^ flip)];
                for sq in squares(new & !old) {
                    added[adds] = row(sq.index());
                    adds += 1;
                }
                for sq in squares(old & !new) {
                    removed[subs] = row(sq.index());
                    subs += 1;
                }
            }
        }
        combine(
            &from.values,
            &mut view.values,
            &added[..adds],
            &removed[..subs],
        );
        view.pieces = *pieces;
        view.mirrored = mirrored;
    }
}

/// Adds and removes rows. Ordinary moves and captures take a single pass.
fn combine(from: &Row, to: &mut Row, added: &[&Row], removed: &[&Row]) {
    match (added, removed) {
        ([a], [b]) => {
            for i in 0..HIDDEN {
                to[i] = from[i] + a[i] - b[i];
            }
        }
        ([a], [b, c]) => {
            for i in 0..HIDDEN {
                to[i] = from[i] + a[i] - b[i] - c[i];
            }
        }
        _ => {
            *to = *from;
            for row in added {
                for i in 0..HIDDEN {
                    to[i] += row[i];
                }
            }
            for row in removed {
                for i in 0..HIDDEN {
                    to[i] -= row[i];
                }
            }
        }
    }
}
/// Clamps each value to 0..=1, squares it and sums up the weighted results.
#[inline]
fn activate(values: &Row, weights: &Row) -> i64 {
    let mut lanes = [0i32; 8];
    for (values, weights) in values
        .as_chunks::<8>()
        .0
        .iter()
        .zip(weights.as_chunks::<8>().0)
    {
        for i in 0..8 {
            let value = values[i].clamp(0, QA);
            // Output weights are at most 127, so this product fits 16 bits.
            lanes[i] += (value * weights[i]) as i32 * value as i32;
        }
    }
    lanes.iter().map(|&lane| lane as i64).sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::START_FEN;
    use crate::movegen::legal_moves;

    /// Wherever the search has been before, the result must be the same as from
    /// a fresh start.
    #[test]
    fn updates_match_a_fresh_start() {
        let mut evaluator = Evaluator::new();
        let mut seed = 1u64;
        for _ in 0..40 {
            let mut board = Board::from_fen(
                "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
            )
            .unwrap();
            for ply in 0..80 {
                // Skipping some plies leaves outdated entries behind.
                if !seed.is_multiple_of(3) {
                    let fresh = Evaluator::new().evaluate(&board, 0);
                    assert_eq!(evaluator.evaluate(&board, ply), fresh, "{}", board.to_fen());
                }
                let moves = legal_moves(&board);
                if moves.is_empty() {
                    break;
                }
                seed = seed
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1442695040888963407);
                board = board.make_move(moves[(seed >> 33) as usize % moves.len()]);
            }
        }
    }

    fn board(fen: &str) -> Board {
        Board::from_fen(fen).unwrap()
    }

    fn evaluate(board: &Board) -> i32 {
        Evaluator::new().evaluate(board, 0)
    }

    /// The same position with colours swapped and the board turned around.
    fn mirrored(fen: &str) -> Board {
        let mut fields: Vec<String> = fen.split_whitespace().map(String::from).collect();
        let swap_case = |c: char| {
            if c.is_ascii_uppercase() {
                c.to_ascii_lowercase()
            } else {
                c.to_ascii_uppercase()
            }
        };
        let ranks: Vec<String> = fields[0]
            .split('/')
            .rev()
            .map(|rank| rank.chars().map(swap_case).collect())
            .collect();
        fields[0] = ranks.join("/");
        fields[1] = if fields[1] == "w" {
            "b".into()
        } else {
            "w".into()
        };
        fields[2] = fields[2].chars().map(swap_case).collect();
        fields[3] = "-".into();
        board(&fields.join(" "))
    }

    #[test]
    fn evaluation_is_colour_blind() {
        for fen in [
            START_FEN,
            "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
            "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1",
            "r4rk1/1pp1qppp/p1np1n2/2b1p1B1/2B1P1b1/P1NP1N2/1PP1QPPP/R4RK1 w - - 0 10",
            "2kr3r/pp3ppp/2p5/8/3P4/P3P3/1P3P1P/2KR2R1 b - - 0 20",
            "8/P4k2/8/8/2p5/8/5K1P/8 w - - 0 1",
            "8/8/8/3k4/8/8/2BN4/4K3 b - - 0 1",
            "8/5k2/4b3/p4p1p/P4P1P/4B1P1/5K2/8 b - - 0 1",
        ] {
            assert_eq!(evaluate(&board(fen)), evaluate(&mirrored(fen)), "{fen}");
        }
    }

    /// Every extra piece must count for the side that has it.
    #[test]
    fn more_material_is_better() {
        let values = [
            "rnb1kbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
            "rnbqkbn1/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQq - 0 1",
            "rnbqkb1r/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
            START_FEN,
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKB1R w KQkq - 0 1",
        ]
        .map(|fen| evaluate(&board(fen)));
        assert!(values.is_sorted_by(|a, b| a > b), "{values:?}");
        assert!(values[3].abs() < 100, "{values:?}");
    }

    #[test]
    fn weights_cannot_overflow() {
        let network = network();
        for row in network.outputs.iter().flatten() {
            assert!(row.iter().all(|weight| weight.abs() <= 127));
        }
        // Up to 32 pieces add their weight to each value.
        for i in 0..HIDDEN {
            let mut weights: Vec<i32> = network
                .inputs
                .iter()
                .map(|row| row[i].abs() as i32)
                .collect();
            weights.sort_unstable();
            let worst: i32 = weights.iter().rev().take(32).sum();
            assert!(worst + (network.biases[i].abs() as i32) < i16::MAX as i32);
        }
    }
}
