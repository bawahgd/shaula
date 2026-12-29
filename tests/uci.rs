//! Drives the real executable the way a GUI does: over pipes, with timeouts.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::{Duration, Instant};

/// Long enough for a busy machine; a healthy engine answers far sooner.
const PATIENCE: Duration = Duration::from_secs(20);

struct Session {
    process: Child,
    input: Option<ChildStdin>,
    output: Receiver<String>,
}

impl Session {
    fn start() -> Session {
        let mut process = Command::new(env!("CARGO_BIN_EXE_chess_engine"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let input = process.stdin.take();
        let stdout = BufReader::new(process.stdout.take().unwrap());
        // A reader thread makes it possible to wait with a timeout.
        let (sender, output) = channel();
        thread::spawn(move || {
            stdout
                .lines()
                .map_while(Result::ok)
                .try_for_each(|line| sender.send(line))
        });
        Session {
            process,
            input,
            output,
        }
    }

    fn send(&mut self, line: &str) {
        writeln!(self.input.as_mut().unwrap(), "{line}").unwrap();
    }

    /// Collects output up to and including the first line starting with `prefix`.
    fn read_until(&mut self, prefix: &str) -> Vec<String> {
        let mut lines = Vec::new();
        loop {
            match self.output.recv_timeout(PATIENCE) {
                Ok(line) => {
                    let found = line.starts_with(prefix);
                    lines.push(line);
                    if found {
                        return lines;
                    }
                }
                Err(_) => panic!("no {prefix:?} in {lines:#?}"),
            }
        }
    }

    fn assert_exits(&mut self) {
        let deadline = Instant::now() + PATIENCE;
        while Instant::now() < deadline {
            if let Some(status) = self.process.try_wait().unwrap() {
                return assert!(status.success(), "exit status {status}");
            }
            thread::sleep(Duration::from_millis(5));
        }
        panic!("the engine did not exit");
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

#[test]
fn handshake_and_fixed_depth_search() {
    let mut session = Session::start();
    session.send("uci");
    let lines = session.read_until("uciok");
    assert!(lines.iter().any(|line| line.starts_with("id name ")));
    assert!(lines.iter().any(|line| line.starts_with("id author ")));
    let hash = "option name Hash type spin default 64 min 1 max 1024";
    assert!(lines.iter().any(|line| line == hash));

    session.send("setoption name Hash value 16");
    session.send("ucinewgame");
    session.send("isready");
    session.read_until("readyok");

    session.send("position startpos moves e2e4 e7e5");
    session.send("go depth 8");
    let lines = session.read_until("bestmove");
    let last = &lines[lines.len() - 2];
    assert!(last.starts_with("info depth 8 "), "{last}");
    for field in [" score cp ", " nodes ", " nps ", " time ", " pv "] {
        assert!(last.contains(field), "no {field:?} in {last}");
    }
    // The announced move is the first move of the principal variation.
    let best = lines.last().unwrap().split_whitespace().nth(1).unwrap();
    assert!(
        last.contains(&format!(" pv {best}")),
        "{best} does not start {last}"
    );

    session.send("quit");
    session.assert_exits();
}

#[test]
fn stays_responsive_during_an_infinite_search() {
    let mut session = Session::start();
    session.send("go infinite");
    session.read_until("info depth 6 ");
    session.send("isready");
    let lines = session.read_until("readyok");
    assert!(
        !lines.iter().any(|line| line.starts_with("bestmove")),
        "gave up too early"
    );
    session.send("stop");
    session.read_until("bestmove");

    // A forced mate is found at once, but the answer still has to wait.
    session.send("position fen 6k1/5ppp/8/8/8/8/5PPP/R5K1 w - - 0 1");
    session.send("go infinite");
    thread::sleep(Duration::from_millis(100));
    session.send("isready");
    let lines = session.read_until("readyok");
    assert!(
        !lines.iter().any(|line| line.starts_with("bestmove")),
        "answered before stop"
    );
    session.send("stop");
    assert_eq!(
        session.read_until("bestmove").last().unwrap(),
        "bestmove a1a8"
    );
}

#[test]
fn quit_ends_a_running_search() {
    let mut session = Session::start();
    session.send("go infinite");
    session.read_until("info depth 5 ");
    session.send("quit");
    session.assert_exits();
}

#[test]
fn closed_input_finishes_the_search_and_exits() {
    let mut session = Session::start();
    session.send("go depth 7");
    session.input = None;
    session.read_until("bestmove");
    session.assert_exits();

    // An infinite search would never end, so it must not keep the process alive.
    let mut session = Session::start();
    session.send("go infinite");
    session.input = None;
    session.read_until("bestmove");
    session.assert_exits();
}

#[test]
fn plays_on_a_nearly_empty_clock() {
    let mut session = Session::start();
    for clock in [
        "wtime 1 btime 1",
        "wtime 30 btime 30",
        "wtime 100 btime 100 winc 1000 binc 1000",
    ] {
        session.send("position startpos");
        session.send(&format!("go {clock}"));
        session.read_until("bestmove");
    }
    session.send("position fen 7k/5K2/6Q1/8/8/8/8/8 b - - 0 1");
    session.send("go movetime 50");
    assert_eq!(
        session.read_until("bestmove").last().unwrap(),
        "bestmove 0000"
    );
}

#[test]
fn piped_searches_each_get_their_full_time() {
    let mut session = Session::start();
    session.send("go movetime 300\ngo movetime 300");
    session.read_until("bestmove");
    // Counting from when it was sent, the second one would have no time left.
    let lines = session.read_until("bestmove");
    assert!(
        lines.iter().any(|line| line.starts_with("info depth 5 ")),
        "{lines:#?}"
    );
}

#[test]
fn survives_nonsense() {
    let mut session = Session::start();
    for line in [
        "",
        "   ",
        "hello world",
        "position",
        "position fen 8/8/8/8/8/8/8/8 w - - 0 1",
        "position startpos moves e2e5",
        "setoption name Hash value -5",
        "setoption name",
        "perft",
        "perft x",
        "go depth",
        "stop",
        "stop",
    ] {
        session.send(line);
    }
    session.send("perft 3");
    assert_eq!(session.read_until("Nodes:").last().unwrap(), "Nodes: 8902");
    session.send("quit");
    session.assert_exits();
}
