//! Universal Chess Interface.
//!
//! The main thread reads commands and a second thread searches, so `stop`,
//! `isready` and `quit` are answered at once even during a long search. The
//! [`Searcher`] moves into the search thread and comes back when it is joined,
//! which rules out shared mutable state without any locking.

use std::io::{self, BufRead, Write};
use std::str::SplitWhitespace;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use crate::board::Board;
use crate::movegen::{legal_moves, perft};
use crate::nnue::Evaluator;
use crate::search::{Limits, Searcher};
use crate::tt::{DEFAULT_MEGABYTES, MAX_MEGABYTES, MIN_MEGABYTES};

const NAME: &str = concat!(
    "Shaula ",
    env!("CARGO_PKG_VERSION_MAJOR"),
    ".",
    env!("CARGO_PKG_VERSION_MINOR")
);
const AUTHOR: &str = "@bawahgd";

/// Generous for the deepest recursion, even in debug builds.
const SEARCH_STACK_BYTES: usize = 16 * 1024 * 1024;

/// Writes one line of protocol output and flushes it.
pub fn send(line: &str) {
    let mut out = io::stdout().lock();
    // Failure means the GUI has closed the pipe. The input loop will see that
    // too and end the program, so there is nothing to handle here.
    let _ = writeln!(out, "{line}").and_then(|()| out.flush());
}

/// Reads commands from standard input until `quit` or the end of the input.
pub fn run() {
    let mut engine = Engine::new();
    for line in io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        if !engine.handle(&line) {
            return;
        }
    }
    // The input ended without `quit`, e.g. commands piped in from a file. Let a
    // search that ends by itself finish, so its result is not lost.
    engine.take_searcher();
}

/// Where the searcher currently is.
enum Worker {
    Idle(Box<Searcher>),
    Searching {
        thread: JoinHandle<Box<Searcher>>,
        infinite: bool,
    },
}

struct Engine {
    board: Board,
    /// Keys of the positions played before `board`, for repetition detection.
    keys: Vec<u64>,
    /// `None` only while a command is using the searcher.
    worker: Option<Worker>,
    stop: Arc<AtomicBool>,
    megabytes: usize,
}

impl Engine {
    fn new() -> Engine {
        let mut engine = Engine {
            board: Board::start(),
            keys: Vec::new(),
            worker: None,
            stop: Arc::new(AtomicBool::new(false)),
            megabytes: DEFAULT_MEGABYTES,
        };
        // Allocate the hash table now, not on the clock of the first move.
        engine.worker = Some(Worker::Idle(engine.take_searcher()));
        engine
    }

    /// Executes one command. Returns false once the program should end.
    fn handle(&mut self, line: &str) -> bool {
        let mut words = line.split_whitespace();
        match words.next() {
            Some("uci") => {
                send(&format!("id name {NAME}"));
                send(&format!("id author {AUTHOR}"));
                send(&format!(
                    "option name Hash type spin default {DEFAULT_MEGABYTES} \
                     min {MIN_MEGABYTES} max {MAX_MEGABYTES}"
                ));
                send("uciok");
            }
            Some("isready") => send("readyok"),
            Some("ucinewgame") => self.with_searcher(Searcher::new_game),
            Some("setoption") => self.set_option(line),
            Some("position") => {
                if let Err(message) = self.set_position(words) {
                    send(&format!("info string {message}"));
                }
            }
            Some("go") => match words.clone().next() {
                Some("perft") => self.perft(words.nth(1)),
                _ => self.go(parse_limits(words)),
            },
            Some("stop") => self.stop.store(true, Ordering::Relaxed),
            Some("quit") => {
                self.stop.store(true, Ordering::Relaxed);
                return false;
            }
            Some("perft") => self.perft(words.next()),
            Some("bench") => self.bench(words.next()),
            Some("d") => send(&self.board.to_string()),
            Some("eval") => send(&format!(
                "info string static eval {} cp",
                Evaluator::new().evaluate(&self.board, 0)
            )),
            // The protocol asks engines to ignore anything they do not know.
            _ => {}
        }
        true
    }

    // -- Search thread ------------------------------------------------------

    fn go(&mut self, limits: Limits) {
        let mut searcher = self.take_searcher();
        self.stop.store(false, Ordering::Relaxed);
        // Commands may be piped in all at once, so only now is it this one's
        // turn; waiting for an earlier search must not use up its time.
        let start = Instant::now();
        let (board, keys, infinite) = (self.board, self.keys.clone(), limits.infinite);
        let thread = spawn_search(move || {
            let best = searcher.search(&board, &keys, &limits, start);
            send(&format!("bestmove {best}"));
            searcher
        });
        self.worker = Some(Worker::Searching { thread, infinite });
    }

    /// Hands out the searcher, waiting for a running search to finish first.
    /// An infinite search would never do so by itself and is stopped.
    fn take_searcher(&mut self) -> Box<Searcher> {
        let searcher = match self.worker.take() {
            Some(Worker::Idle(searcher)) => Some(searcher),
            Some(Worker::Searching { thread, infinite }) => {
                if infinite {
                    self.stop.store(true, Ordering::Relaxed);
                }
                thread.join().ok()
            }
            None => None,
        };
        // A search that panicked took its searcher along. That is a bug, but
        // carrying on with a new one beats losing the game on the spot.
        searcher.unwrap_or_else(|| Box::new(Searcher::new(self.megabytes, Arc::clone(&self.stop))))
    }

    /// Runs `action` on the searcher between searches.
    fn with_searcher(&mut self, action: impl FnOnce(&mut Searcher)) {
        let mut searcher = self.take_searcher();
        action(&mut searcher);
        self.worker = Some(Worker::Idle(searcher));
    }

    // -- Commands -----------------------------------------------------------

    /// `setoption name <name> value <value>`; names are case-insensitive.
    fn set_option(&mut self, line: &str) {
        let words: Vec<&str> = line.split_whitespace().collect();
        if let ["setoption", "name", name, "value", value] = words[..]
            && name.eq_ignore_ascii_case("hash")
        {
            match value.parse::<usize>() {
                Ok(megabytes) => {
                    self.megabytes = megabytes.clamp(MIN_MEGABYTES, MAX_MEGABYTES);
                    let megabytes = self.megabytes;
                    self.with_searcher(|searcher| searcher.resize_hash(megabytes));
                }
                Err(_) => send(&format!("info string bad Hash value: {value}")),
            }
        }
    }

    /// `position (startpos | fen <fen>) [moves <move>...]`. On an error the
    /// position stays as it was.
    fn set_position(&mut self, mut words: SplitWhitespace) -> Result<(), String> {
        let mut board = match words.next() {
            Some("startpos") => {
                let board = Board::start();
                match words.next() {
                    None | Some("moves") => board,
                    Some(word) => return Err(format!("expected moves, found {word}")),
                }
            }
            Some("fen") => {
                let fen: Vec<&str> = words.by_ref().take_while(|&word| word != "moves").collect();
                Board::from_fen(&fen.join(" "))?
            }
            _ => return Err("expected startpos or fen".into()),
        };
        let mut keys = Vec::new();
        for text in words {
            let moves = legal_moves(&board);
            let m = moves.iter().find(|m| m.to_string() == text);
            let &m = m.ok_or(format!("illegal move {text}"))?;
            keys.push(board.hash());
            board = board.make_move(m);
        }
        self.board = board;
        self.keys = keys;
        Ok(())
    }

    /// Searches a fixed set of positions to a fixed depth. The node total only
    /// changes when the search or evaluation does; the speed is comparable
    /// between builds.
    fn bench(&mut self, depth: Option<&str>) {
        let depth = depth.and_then(|text| text.parse().ok()).unwrap_or(15);
        let mut searcher = self.take_searcher();
        self.stop.store(false, Ordering::Relaxed);
        let thread = spawn_search(move || {
            let limits = Limits {
                depth: Some(depth),
                ..Limits::default()
            };
            let (mut nodes, mut seconds) = (0, 0.0);
            searcher.verbose = false;
            for fen in BENCH_POSITIONS {
                let board = Board::from_fen(fen).expect("bench positions are valid");
                // Clearing the tables is not part of the measured time.
                searcher.new_game();
                let start = Instant::now();
                searcher.search(&board, &[], &limits, start);
                seconds += start.elapsed().as_secs_f64();
                nodes += searcher.nodes();
            }
            searcher.new_game();
            searcher.verbose = true;
            send(&format!(
                "bench: {nodes} nodes {:.0} nps",
                nodes as f64 / seconds
            ));
            searcher
        });
        self.worker = Some(Worker::Searching {
            thread,
            infinite: false,
        });
    }

    /// Prints the node count below each root move, then the total.
    fn perft(&mut self, depth: Option<&str>) {
        let Some(depth @ 1..) = depth.and_then(|text| text.parse::<u32>().ok()) else {
            return send("info string usage: perft <depth>, with depth at least 1");
        };
        let start = Instant::now();
        let mut total = 0;
        for &m in legal_moves(&self.board).iter() {
            let nodes = perft(&self.board.make_move(m), depth - 1);
            total += nodes;
            send(&format!("{m}: {nodes}"));
        }
        let seconds = start.elapsed().as_secs_f64();
        let nps = (total as f64 / seconds.max(1e-6)) as u64;
        send(&format!(
            "\nNodes: {total}\nTime: {:.0} ms\nNPS: {nps}",
            seconds * 1000.0
        ));
    }
}

/// Starts a thread with enough stack for the deepest recursion.
fn spawn_search(
    work: impl FnOnce() -> Box<Searcher> + Send + 'static,
) -> JoinHandle<Box<Searcher>> {
    thread::Builder::new()
        .name("search".into())
        .stack_size(SEARCH_STACK_BYTES)
        .spawn(work)
        .expect("the system refused to start a thread")
}

/// Positions for `bench`: openings, middlegames and endgames.
const BENCH_POSITIONS: [&str; 10] = [
    "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
    "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
    "r1bqkbnr/pp1ppppp/2n5/2p5/4P3/5N2/PPPP1PPP/RNBQKB1R w KQkq - 2 3",
    "r4rk1/1pp1qppp/p1np1n2/2b1p1B1/2B1P1b1/P1NP1N2/1PP1QPPP/R4RK1 w - - 0 10",
    "r1bq1rk1/pp2bppp/2n2n2/2pp4/3P4/2NBPN2/PP3PPP/R1BQ1RK1 w - - 0 9",
    "2rq1rk1/pb1n1ppN/4p3/1pb5/3P1Pn1/P1N5/1PQ1B1PP/R1B2RK1 b - - 0 16",
    "3r1rk1/p5pp/bpp1pp2/8/q1PP1P2/b3P3/P2NQRPP/1R2B1K1 b - - 6 22",
    "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1",
    "8/8/1p1k2p1/p1pP2Pp/P1P1K2P/1P6/8/8 w - - 0 1",
    "6k1/5pp1/7p/3R4/8/r5PP/5PK1/8 w - - 0 1",
];

/// Reads the parameters of `go`. Unknown words are skipped.
fn parse_limits(mut words: SplitWhitespace) -> Limits {
    let mut limits = Limits::default();
    while let Some(word) = words.next() {
        if word == "infinite" {
            limits.infinite = true;
            continue;
        }
        if !matches!(
            word,
            "wtime" | "btime" | "winc" | "binc" | "movestogo" | "movetime" | "depth" | "nodes"
        ) {
            continue;
        }
        // GUIs may send a negative clock when a side has overstepped its time.
        let Some(value) = words.next().and_then(|text| text.parse::<i64>().ok()) else {
            continue;
        };
        let value = value.max(0) as u64;
        match word {
            "wtime" => limits.time[0] = Some(value),
            "btime" => limits.time[1] = Some(value),
            "winc" => limits.increment[0] = value,
            "binc" => limits.increment[1] = value,
            "movestogo" => limits.moves_to_go = Some(value),
            "movetime" => limits.move_time = Some(value),
            "depth" => limits.depth = Some(value as usize),
            _ => limits.nodes = Some(value),
        }
    }
    // A bare `go` has nothing that would ever end it.
    if limits == Limits::default() {
        limits.infinite = true;
    }
    limits
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn go_parameters() {
        let parse = |text: &str| parse_limits(text.split_whitespace());
        let clock = parse("wtime 60000 btime 55000 winc 1000 binc 500 movestogo 20");
        assert_eq!(clock.time, [Some(60_000), Some(55_000)]);
        assert_eq!(
            (clock.increment, clock.moves_to_go),
            ([1_000, 500], Some(20))
        );
        assert!(!clock.infinite);
        assert_eq!(parse("depth 7").depth, Some(7));
        assert_eq!(parse("movetime 250").move_time, Some(250));
        assert_eq!(parse("nodes 9000").nodes, Some(9_000));
        assert!(parse("infinite").infinite);
        assert!(parse("").infinite, "a bare go has no limit");
        // Broken or unknown input must neither panic nor swallow what follows.
        assert_eq!(parse("wtime -50 btime 10").time, [Some(0), Some(10)]);
        assert_eq!(parse("ponder depth 3").depth, Some(3));
        assert_eq!(parse("depth").depth, None);
    }

    fn position(engine: &mut Engine, text: &str) -> Result<(), String> {
        engine.set_position(text.split_whitespace())
    }

    #[test]
    fn position_command() {
        let mut engine = Engine::new();
        // Castling, en passant and promotion all arrive as plain square pairs.
        position(
            &mut engine,
            "startpos moves e2e4 a7a6 e4e5 d7d5 e5d6 g8f6 g1f3 b8c6 f1e2 e7d6 e1g1",
        )
        .unwrap();
        assert_eq!(engine.keys.len(), 11);
        assert_eq!(
            engine.board.to_fen(),
            "r1bqkb1r/1pp2ppp/p1np1n2/8/8/5N2/PPPPBPPP/RNBQ1RK1 b kq - 1 6"
        );
        position(&mut engine, "fen 8/P6k/8/8/8/8/8/K7 w - - 0 1 moves a7a8n").unwrap();
        assert_eq!(engine.board.to_fen(), "N7/7k/8/8/8/8/8/K7 b - - 0 1");
        position(&mut engine, "startpos").unwrap();
        assert_eq!(engine.board.hash(), Board::start().hash());
        assert!(engine.keys.is_empty());
    }

    #[test]
    fn bad_positions_leave_the_old_one_in_place() {
        let mut engine = Engine::new();
        position(&mut engine, "startpos moves e2e4").unwrap();
        let before = engine.board.hash();
        for bad in [
            "",
            "nonsense",
            "fen",
            "fen x w - -",
            "startpos moves e2e5",
            "startpos e2e4",
        ] {
            assert!(position(&mut engine, bad).is_err(), "accepted {bad:?}");
            assert_eq!((engine.board.hash(), engine.keys.len()), (before, 1));
        }
    }

    #[test]
    fn hash_option_is_clamped() {
        let mut engine = Engine::new();
        for (text, expected) in [("8", 8), ("0", 1), ("x", 1), ("2", 2)] {
            engine.set_option(&format!("setoption name Hash value {text}"));
            assert_eq!(engine.megabytes, expected);
        }
        engine.set_option("setoption name Unknown value 3");
        engine.set_option("setoption");
        assert_eq!(engine.megabytes, 2);
    }
}
