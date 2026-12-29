//! Training positions, 28 bytes each.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use crate::bitboard::squares;
use crate::board::Board;
use crate::types::{Color, PieceType};

pub const RECORD_BYTES: usize = 28;

/// Occupied squares (8 bytes), a nibble per piece in square order (16), the
/// score in centipawns for White (2), White's result as 0, 1 or 2 half points
/// (1), and the side to move (1).
#[derive(Clone, Copy)]
pub struct Record(pub [u8; RECORD_BYTES]);

impl Record {
    pub fn new(board: &Board, white_score: i32) -> Record {
        let mut bytes = [0; RECORD_BYTES];
        bytes[..8].copy_from_slice(&board.occupied().to_le_bytes());
        for (i, sq) in squares(board.occupied()).enumerate() {
            let kind = board.piece_on(sq).expect("the square is occupied") as u8;
            let black = board.color(Color::Black) & sq.bb() != 0;
            bytes[8 + i / 2] |= (kind | u8::from(black) << 3) << (4 * (i % 2));
        }
        let score = white_score.clamp(-30_000, 30_000) as i16;
        bytes[24..26].copy_from_slice(&score.to_le_bytes());
        bytes[27] = board.side_to_move() as u8;
        Record(bytes)
    }

    pub fn set_result(&mut self, white_half_points: u8) {
        self.0[26] = white_half_points;
    }

    pub fn score(&self) -> i32 {
        i16::from_le_bytes([self.0[24], self.0[25]]) as i32
    }

    /// White's result: 0, 0.5 or 1.
    pub fn result(&self) -> f32 {
        self.0[26] as f32 / 2.0
    }

    pub fn side(&self) -> usize {
        self.0[27] as usize & 1
    }

    /// The position as a board, without castling and en passant rights.
    pub fn board(&self) -> Board {
        let mut squares = [None; 64];
        self.pieces(|color, kind, sq| {
            let letter = PieceType::ALL[kind].to_char();
            squares[sq] = Some(if color == 0 {
                letter.to_ascii_uppercase()
            } else {
                letter
            });
        });
        let mut fen = String::new();
        for rank in (0..8).rev() {
            for file in 0..8 {
                fen.push(squares[rank * 8 + file].unwrap_or('1'));
            }
            fen.push(if rank > 0 { '/' } else { ' ' });
        }
        fen += if self.side() == 0 {
            "w - - 0 1"
        } else {
            "b - - 0 1"
        };
        Board::from_fen(&fen).expect("records hold valid positions")
    }

    /// Calls `each` with colour, kind and square index of every piece.
    #[inline]
    pub fn pieces(&self, mut each: impl FnMut(usize, usize, usize)) {
        let occupied = u64::from_le_bytes(self.0[..8].try_into().expect("eight bytes"));
        for (i, sq) in squares(occupied).enumerate() {
            let nibble = self.0[8 + i / 2] >> (4 * (i % 2)) & 15;
            each((nibble >> 3) as usize, (nibble & 7) as usize, sq.index());
        }
    }
}

/// All data files of a folder, in a fixed order.
pub fn files(dir: &Path) -> io::Result<Vec<PathBuf>> {
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut files: Vec<PathBuf> = fs::read_dir(dir)?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.extension().is_some_and(|extension| extension == "bin"))
        .collect();
    files.sort();
    Ok(files)
}

pub fn count(dir: &Path) -> io::Result<usize> {
    let mut bytes = 0;
    for file in files(dir)? {
        bytes += fs::metadata(file)?.len() as usize / RECORD_BYTES;
    }
    Ok(bytes)
}

/// The records of one file. An incomplete one at the end, left by an
/// interrupted run, is ignored.
pub fn read(file: &Path) -> io::Result<Vec<Record>> {
    let bytes = fs::read(file)?;
    let records = bytes.as_chunks().0.iter();
    Ok(records.map(|&chunk| Record(chunk)).collect())
}

pub fn convert(from: &Path, to: &Path) -> io::Result<()> {
    let text = fs::read_to_string(from)?;
    let mut out = Vec::new();
    for line in text.lines() {
        let mut parts = line.split('|');
        let (Some(fen), Some(score), Some(result)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let board = Board::from_fen(fen).unwrap_or_else(|error| panic!("{fen}: {error}"));
        let mut record = Record::new(&board, score.parse().expect("a score"));
        record.set_result((result.parse::<f64>().expect("a result") * 2.0) as u8);
        out.extend_from_slice(&record.0);
    }
    fs::File::create(to)?.write_all(&out)?;
    println!("{} positions", out.len() / RECORD_BYTES);
    Ok(())
}

pub fn info(dir: &Path) -> io::Result<()> {
    let (mut total, mut results, mut pieces, mut sum) = (0usize, [0usize; 3], 0usize, 0f64);
    for file in files(dir)? {
        let records = read(&file)?;
        println!("{:>10}  {}", records.len(), file.display());
        for record in &records {
            results[record.0[26] as usize] += 1;
            record.pieces(|_, _, _| pieces += 1);
            sum += record.score().abs() as f64;
        }
        total += records.len();
    }
    let share = |n: usize| 100.0 * n as f64 / total.max(1) as f64;
    println!(
        "{total} positions: White wins {:.1} %, draws {:.1} %, Black wins {:.1} %",
        share(results[2]),
        share(results[1]),
        share(results[0])
    );
    println!(
        "average: {:.1} pieces, score {:.0} centipawns from equal",
        pieces as f64 / total.max(1) as f64,
        sum / total.max(1) as f64
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Square;

    #[test]
    fn records_keep_the_position() {
        let fens = [
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
            "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R b KQkq - 0 1",
            "8/8/4k3/8/8/3KP3/8/8 b - - 0 1",
        ];
        for (fen, score) in fens.iter().zip([0, -345, 30_000]) {
            let board = Board::from_fen(fen).unwrap();
            let mut record = Record::new(&board, score);
            record.set_result(1);
            assert_eq!(record.score(), score);
            assert_eq!(record.result(), 0.5);
            assert_eq!(record.side(), board.side_to_move() as usize);
            let mut seen = 0;
            record.pieces(|color, kind, sq| {
                let sq = Square::new(sq as u8);
                let color = [Color::White, Color::Black][color];
                assert!(board.pieces(color, PieceType::ALL[kind]) & sq.bb() != 0);
                seen += 1;
            });
            assert_eq!(seen, board.occupied().count_ones());
        }
    }
}
