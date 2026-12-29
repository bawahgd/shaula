//! Plays the engine against itself and stores quiet positions.
//!
//! Every finished game is written at once, so the program can be closed at any
//! time and started again later. Each run adds its own files.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::Options;
use crate::board::Board;
use crate::data::{self, RECORD_BYTES, Record};
use crate::movegen::legal_moves;
use crate::search::{Limits, Searcher};
use crate::types::{Color, Move};

/// Random openings worse than this for one side teach little.
const OPENING_LIMIT: i32 = 300;
/// A game is over once the score stays this far from equal.
const WON: i32 = 1500;
const MAX_PLIES: usize = 400;

pub struct Random(pub u64);

impl Random {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    pub fn below(&mut self, limit: usize) -> usize {
        (self.next() % limit as u64) as usize
    }
}

/// Plays 8 or 9 random moves. `None` if the game ended on the way.
fn random_opening(random: &mut Random) -> Option<(Board, Vec<u64>)> {
    let mut board = Board::start();
    let mut keys = Vec::new();
    for _ in 0..8 + random.below(2) {
        let moves = legal_moves(&board);
        if moves.is_empty() {
            return None;
        }
        keys.push(board.hash());
        board = board.make_move(moves[random.below(moves.len())]);
    }
    (!legal_moves(&board).is_empty()).then_some((board, keys))
}

/// Plays one game and returns its quiet positions, or `None` if the opening was
/// too one-sided.
fn play(searcher: &mut Searcher, random: &mut Random, nodes: u64) -> Option<Vec<Record>> {
    let (mut board, mut keys) = random_opening(random)?;
    let limits = Limits {
        nodes: Some(nodes),
        ..Limits::default()
    };
    searcher.new_game();
    let mut records = Vec::new();
    let (mut won, mut level) = (0, 0);
    let half_points = loop {
        let side = board.side_to_move();
        let ply = keys.len();
        if legal_moves(&board).is_empty() {
            break match (board.in_check(), side) {
                (false, _) => 1,
                (true, Color::White) => 0,
                (true, Color::Black) => 2,
            };
        }
        let repeated = keys.iter().filter(|&&key| key == board.hash()).count() >= 2;
        if repeated || board.halfmove_clock() >= 100 || board.is_material_draw() || ply >= MAX_PLIES
        {
            break 1;
        }

        let best = searcher.search(&board, &keys, &limits, Instant::now());
        let score = match side {
            Color::White => searcher.score(),
            Color::Black => -searcher.score(),
        };
        if records.is_empty() && ply < 10 && score.abs() > OPENING_LIMIT {
            return None;
        }
        won = if score.abs() >= WON { won + 1 } else { 0 };
        level = if score.abs() <= 5 && ply >= 80 {
            level + 1
        } else {
            0
        };
        if won >= 4 {
            break if score > 0 { 2 } else { 0 };
        }
        if level >= 12 {
            break 1;
        }
        // The network judges quiet positions; the search resolves the others.
        if !board.in_check() && best != Move::NULL && best.is_quiet() && score.abs() < WON {
            records.push(Record::new(&board, score));
        }
        keys.push(board.hash());
        board = board.make_move(best);
    };
    for record in &mut records {
        record.set_result(half_points);
    }
    Some(records)
}

pub fn run(options: &Options) -> io::Result<()> {
    let dir = Path::new(options.text("dir", "data"));
    let hours: f64 = options.number("hours", 8.0);
    let threads: usize = options.number("threads", 6);
    let nodes: u64 = options.number("nodes", 5000);
    let target = (options.number("millions", 24.0) * 1e6) as usize;

    fs::create_dir_all(dir)?;
    let before = data::count(dir)?;
    println!(
        "{:.2} million positions so far, target {:.0} million",
        before as f64 / 1e6,
        target as f64 / 1e6
    );
    println!("Close this window to stop. Finished games are already saved.\n");
    if before >= target {
        return Ok(());
    }
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("the clock is past 1970")
        .as_millis() as u64;
    let start = Instant::now();
    let limit = Duration::from_secs_f64(hours * 3600.0);
    let (made, games) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let running = AtomicUsize::new(threads);
    let done = || start.elapsed() >= limit || before + made.load(Ordering::Relaxed) >= target;

    thread::scope(|scope| {
        let workers: Vec<_> = (0..threads)
            .map(|worker| {
                let (made, games, running, done) = (&made, &games, &running, &done);
                scope.spawn(move || -> io::Result<()> {
                    let work = || -> io::Result<()> {
                        let mut file = File::create(dir.join(format!("{stamp}-{worker}.bin")))?;
                        let mut random =
                            Random(stamp.wrapping_mul(1000).wrapping_add(worker as u64));
                        let mut searcher = Searcher::new(8, Arc::new(AtomicBool::new(false)));
                        searcher.verbose = false;
                        while !done() {
                            let Some(records) = play(&mut searcher, &mut random, nodes) else {
                                continue;
                            };
                            let mut bytes = Vec::with_capacity(records.len() * RECORD_BYTES);
                            for record in &records {
                                bytes.extend_from_slice(&record.0);
                            }
                            file.write_all(&bytes)?;
                            made.fetch_add(records.len(), Ordering::Relaxed);
                            games.fetch_add(1, Ordering::Relaxed);
                        }
                        Ok(())
                    };
                    let result = work();
                    running.fetch_sub(1, Ordering::Relaxed);
                    result
                })
            })
            .collect();

        let mut reported = Instant::now();
        while running.load(Ordering::Relaxed) > 0 {
            thread::sleep(Duration::from_millis(200));
            if reported.elapsed() >= Duration::from_secs(30) {
                reported = Instant::now();
                let new = made.load(Ordering::Relaxed);
                let speed = new as f64 / start.elapsed().as_secs_f64();
                let left = (target.saturating_sub(before + new) as f64 / speed.max(1.0))
                    .min(limit.saturating_sub(start.elapsed()).as_secs_f64());
                println!(
                    "{:.2} million positions, {} games, {:.2} million per hour, {:.1} hours left",
                    (before + new) as f64 / 1e6,
                    games.load(Ordering::Relaxed),
                    speed * 3600.0 / 1e6,
                    left / 3600.0
                );
            }
        }
        for worker in workers {
            worker.join().expect("a worker crashed")?;
        }
        Ok::<(), io::Error>(())
    })?;
    println!(
        "\nDone: {:.2} million positions in total.",
        data::count(dir)? as f64 / 1e6
    );
    Ok(())
}
