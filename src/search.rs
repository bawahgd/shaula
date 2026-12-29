//! Iterative deepening alpha-beta search and time management.

use std::cell::OnceCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use crate::bitboard::Bitboard;
use crate::board::Board;
use crate::eval::{PIECE_VALUE, see_at_least};
use crate::movegen::{CheckFinder, MAX_MOVES, MoveGenerator, MoveList, legal_moves};
use crate::nnue::Evaluator;
use crate::tt::{Bound, Hit, TranspositionTable};
use crate::types::{Color, DRAW, INFINITY, MATE, MATE_BOUND, MAX_PLY, Move, PieceType, Square};
use crate::uci;

/// How often the search looks at the clock and the stop flag.
const NODES_BETWEEN_CHECKS: u64 = 2048;

/// Never planned for: covers the operating system and the GUI being slow.
const MOVE_OVERHEAD_MS: u64 = 30;

// ---------------------------------------------------------------------------
// Limits and time management
// ---------------------------------------------------------------------------

/// The parameters of a `go` command. Times are in milliseconds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Limits {
    pub time: [Option<u64>; 2],
    pub increment: [u64; 2],
    pub moves_to_go: Option<u64>,
    pub move_time: Option<u64>,
    pub depth: Option<usize>,
    pub nodes: Option<u64>,
    pub infinite: bool,
}

/// When to stop: after `soft` no new iteration starts, at `hard` the running
/// one is abandoned.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Budget {
    soft: Option<Duration>,
    hard: Option<Duration>,
}

impl Limits {
    fn budget(&self, side: Color) -> Budget {
        let budget = |soft, hard| Budget {
            soft: Some(Duration::from_millis(soft)),
            hard: Some(Duration::from_millis(hard)),
        };
        // On a very short clock half of it is reserve, because losing on time is
        // worse than a shallow search.
        let usable = |ms: u64| (ms - MOVE_OVERHEAD_MS.min(ms / 2)).max(1);

        if self.infinite {
            return Budget::default();
        }
        if let Some(ms) = self.move_time {
            // Not a clock that can run out, so a small reserve is enough.
            let ms = (ms - MOVE_OVERHEAD_MS.min(ms / 10)).max(1);
            return budget(ms, ms);
        }
        let Some(remaining) = self.time[side as usize] else {
            return Budget::default();
        };
        let remaining = usable(remaining);
        let increment = self.increment[side as usize];
        let moves_to_go = self.moves_to_go.unwrap_or(30).clamp(1, 40);

        let share = remaining / moves_to_go + increment * 3 / 4;
        // The last move before a time control may use most of what is left,
        // otherwise leave enough for the moves to come.
        let ceiling = if moves_to_go == 1 {
            remaining * 3 / 4
        } else {
            remaining / 2
        };
        let hard = (share * 4).min(ceiling).max(1);
        budget(share.min(hard), hard)
    }
}

// ---------------------------------------------------------------------------
// Move ordering
// ---------------------------------------------------------------------------

const TT_MOVE_SCORE: i32 = 4_000_000;
const GOOD_NOISY_SCORE: i32 = 3_000_000;
const KILLER_SCORE: i32 = 2_000_000;
/// Captures that lose material score below this, everything else above.
const BAD_NOISY_LIMIT: i32 = -2_000_000;
const BAD_NOISY_SCORE: i32 = -3_000_000;

/// Each history table saturates towards this magnitude, so that even the sum of
/// all of them stays between the killers and the losing captures.
const HISTORY_LIMIT: i32 = 16_384;

/// Distinct values of [`piece_to`].
const PIECE_TO_COUNT: usize = 2 * 6 * 64;
/// Row of the continuation table that stands for "no earlier move".
const NO_MOVE: usize = PIECE_TO_COUNT;

/// Identifies a move by the coloured piece and where it goes.
#[inline]
fn piece_to(board: &Board, m: Move) -> usize {
    let piece = board.piece_on(m.from()).map_or(0, |piece| piece as usize);
    (board.side_to_move() as usize * 6 + piece) * 64 + m.to().index()
}

/// What the ordering of quiet moves depends on besides the position itself.
struct QuietContext {
    killers: [Move; 2],
    /// [`piece_to`] of the moves one and two plies earlier.
    earlier: [usize; 2],
    /// Squares the opponent attacks. Many nodes never need them, so they are
    /// worked out on first use.
    threats: OnceCell<Bitboard>,
}

impl QuietContext {
    /// For searches that look at captures only.
    fn none() -> QuietContext {
        QuietContext {
            killers: [Move::NULL; 2],
            earlier: [NO_MOVE; 2],
            threats: OnceCell::new(),
        }
    }

    /// Whether the move leaves an attacked square and whether it enters one, as
    /// an index into [`History::general`].
    #[inline]
    fn danger(&self, board: &Board, m: Move) -> usize {
        let threats = *self
            .threats
            .get_or_init(|| board.attacked_by(!board.side_to_move()));
        let attacked = |sq: Square| usize::from(threats & sq.bb() != 0);
        2 * attacked(m.from()) + attacked(m.to())
    }
}

/// How well quiet moves have done in the search so far.
struct History {
    /// By colour, [`QuietContext::danger`], origin and destination.
    general: Box<[[[[i16; 64]; 64]; 4]; 2]>,
    /// As an answer or follow-up to an earlier move: rows by the earlier move,
    /// columns by the current one.
    continuation: Vec<[i16; PIECE_TO_COUNT]>,
}

impl History {
    fn new() -> History {
        History {
            general: Box::new([[[[0; 64]; 64]; 4]; 2]),
            continuation: vec![[0; PIECE_TO_COUNT]; PIECE_TO_COUNT + 1],
        }
    }

    #[inline]
    fn score(&self, board: &Board, m: Move, context: &QuietContext) -> i32 {
        let general = &self.general[board.side_to_move() as usize][context.danger(board, m)];
        let column = piece_to(board, m);
        let continuation = context
            .earlier
            .map(|row| self.continuation[row][column] as i32);
        general[m.from().index()][m.to().index()] as i32 + continuation[0] + continuation[1]
    }

    fn adjust(&mut self, board: &Board, m: Move, context: &QuietContext, change: i32) {
        // Pulls the value towards the limit, more weakly the closer it is.
        let update = |value: &mut i16| {
            let old = *value as i32;
            *value = (old + change - old * change.abs() / HISTORY_LIMIT) as i16;
        };
        let general = &mut self.general[board.side_to_move() as usize][context.danger(board, m)];
        update(&mut general[m.from().index()][m.to().index()]);
        let column = piece_to(board, m);
        for row in context.earlier {
            update(&mut self.continuation[row][column]);
        }
    }
}

/// Learns how far search results tend to differ from the static evaluation, and
/// shifts the evaluation accordingly. One table goes by the pawn structure, the
/// other two by the pieces of one side. The shift is the sum of all three.
struct Correction {
    /// By table, hash of the position's part, and side to move.
    tables: [Vec<[i32; 2]>; 3],
}

impl Correction {
    const ENTRIES: usize = 16_384;
    /// Fixed-point scale of the stored centipawn values.
    const GRAIN: i32 = 256;
    const LIMIT: i32 = 64 * Self::GRAIN;

    fn new() -> Correction {
        Correction {
            tables: std::array::from_fn(|_| vec![[0; 2]; Self::ENTRIES]),
        }
    }

    /// Where the position is found in each table.
    #[inline]
    fn slots(board: &Board) -> [usize; 3] {
        [
            board.pawn_hash(),
            piece_hash(board, Color::White),
            piece_hash(board, Color::Black),
        ]
        .map(|hash| hash as usize % Self::ENTRIES)
    }

    #[inline]
    fn total(&self, slots: [usize; 3], side: Color) -> i32 {
        let entries = self.tables.iter().zip(slots);
        entries.map(|(table, i)| table[i][side as usize]).sum()
    }

    #[inline]
    fn apply(&self, board: &Board, eval: i32) -> i32 {
        let shift = self.total(Self::slots(board), board.side_to_move());
        (eval + shift / Self::GRAIN).clamp(-MATE_BOUND + 1, MATE_BOUND - 1)
    }

    /// Moves the shift towards `error`, faster for deeper searches. Every table
    /// learns from what all of them together still get wrong.
    fn learn(&mut self, board: &Board, error: i32, depth: i32) {
        let (slots, side) = (Self::slots(board), board.side_to_move());
        let target = (error * Self::GRAIN).clamp(-Self::LIMIT, Self::LIMIT);
        let step = (target - self.total(slots, side)) * (depth + 1).min(16) / 256;
        for (table, i) in self.tables.iter_mut().zip(slots) {
            let entry = &mut table[i][side as usize];
            *entry = (*entry + step).clamp(-Self::LIMIT, Self::LIMIT);
        }
    }
}

/// Hash of where one side's pieces stand, leaving out its pawns.
#[inline]
fn piece_hash(board: &Board, color: Color) -> u64 {
    [
        PieceType::Knight,
        PieceType::Bishop,
        PieceType::Rook,
        PieceType::Queen,
        PieceType::King,
    ]
    .into_iter()
    .fold(0, |hash: u64, kind| {
        let mixed = (hash ^ board.pieces(color, kind)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        mixed ^ (mixed >> 32)
    })
}

/// Yields moves best first: hash move, winning and equal captures by MVV-LVA,
/// killers, quiet moves by history, losing captures.
///
/// Quiet moves are generated only once the good captures are exhausted, and
/// exchanges are evaluated only for captures that are actually reached.
struct MovePicker<'a> {
    board: &'a Board,
    generator: MoveGenerator<'a>,
    tt_move: Move,
    moves: MoveList,
    scores: [i32; MAX_MOVES],
    /// Moves before this index have been handed out.
    next: usize,
    quiets_pending: bool,
}

impl<'a> MovePicker<'a> {
    /// All moves, for the main search.
    fn new(
        board: &'a Board,
        tt_move: Move,
        history: &History,
        context: &QuietContext,
    ) -> MovePicker<'a> {
        let mut picker = MovePicker::noisy_only(board, tt_move);
        picker.quiets_pending = true;
        // A quiet hash move is due first, so the quiet moves are needed now.
        if tt_move != Move::NULL && tt_move.is_quiet() {
            picker.add_quiets(history, context);
        }
        picker
    }

    /// Captures and promotions only, for quiescence search.
    fn noisy_only(board: &'a Board, tt_move: Move) -> MovePicker<'a> {
        let generator = MoveGenerator::new(board);
        let mut moves = MoveList::new();
        generator.noisy(&mut moves);
        let mut scores = [0; MAX_MOVES];
        for (score, &m) in scores.iter_mut().zip(moves.iter()) {
            *score = if m == tt_move {
                TT_MOVE_SCORE
            } else {
                GOOD_NOISY_SCORE + mvv_lva(board, m)
            };
        }
        MovePicker {
            board,
            generator,
            tt_move,
            moves,
            scores,
            next: 0,
            quiets_pending: false,
        }
    }

    fn add_quiets(&mut self, history: &History, context: &QuietContext) {
        self.quiets_pending = false;
        let first = self.moves.len();
        self.generator.quiet(&mut self.moves);
        for (score, &m) in self.scores.iter_mut().zip(self.moves.iter()).skip(first) {
            *score = if m == self.tt_move {
                TT_MOVE_SCORE
            } else if m == context.killers[0] {
                KILLER_SCORE + 1
            } else if m == context.killers[1] {
                KILLER_SCORE
            } else {
                history.score(self.board, m, context)
            };
        }
    }

    /// The best remaining move and its ordering score.
    fn next(&mut self, history: &History, context: &QuietContext) -> Option<(Move, i32)> {
        loop {
            let remaining = &self.scores[self.next..self.moves.len()];
            let mut best = 0;
            for (i, &score) in remaining.iter().enumerate() {
                if score > remaining[best] {
                    best = i;
                }
            }
            let score = remaining.get(best).copied();
            if self.quiets_pending && score.is_none_or(|score| score < GOOD_NOISY_SCORE) {
                self.add_quiets(history, context);
                continue;
            }
            let score = score?;
            let index = self.next + best;
            let m = self.moves[index];
            if (GOOD_NOISY_SCORE..TT_MOVE_SCORE).contains(&score) && !see_at_least(self.board, m, 0)
            {
                self.scores[index] = score - GOOD_NOISY_SCORE + BAD_NOISY_SCORE;
                continue;
            }
            self.moves.swap(self.next, index);
            self.scores.swap(self.next, index);
            self.next += 1;
            return Some((m, score));
        }
    }

    /// Drops all remaining quiet moves except those that give check.
    fn keep_forcing(&mut self, checks: &CheckFinder) {
        let mut kept = self.next;
        for i in self.next..self.moves.len() {
            if !self.moves[i].is_quiet() || checks.gives_check(self.moves[i]) {
                self.moves.swap(kept, i);
                self.scores.swap(kept, i);
                kept += 1;
            }
        }
        self.moves.truncate(kept);
    }
}

/// Most valuable victim first, least valuable attacker as the tie-break.
fn mvv_lva(board: &Board, m: Move) -> i32 {
    let promoted = m.promotion().map_or(0, |piece| PIECE_VALUE[piece as usize]);
    let attacker = board.piece_on(m.from()).map_or(0, |piece| piece as i32);
    (captured_value(board, m) + promoted) * 8 - attacker
}

fn captured_value(board: &Board, m: Move) -> i32 {
    let victim = if m.is_en_passant() {
        Some(PieceType::Pawn)
    } else {
        board.piece_on(m.to())
    };
    victim.map_or(0, |piece| PIECE_VALUE[piece as usize])
}

// ---------------------------------------------------------------------------
// Search
// ---------------------------------------------------------------------------

/// The best line found from one node.
#[derive(Clone, Copy)]
struct Line {
    moves: [Move; MAX_PLY],
    len: usize,
}

/// Everything that lives as long as the engine: tables that carry over between
/// moves, plus the state of the running search.
pub struct Searcher {
    tt: TranspositionTable,
    history: History,
    correction: Correction,
    evaluator: Evaluator,
    killers: [[Move; 2]; MAX_PLY],
    /// Late move reductions by depth and move number.
    reductions: Box<[[i32; 64]; 64]>,

    /// Keys of all earlier positions of the game and the current search path.
    keys: Vec<u64>,
    /// Static evaluation and [`piece_to`] of the move being searched, by ply.
    evals: [i32; MAX_PLY],
    moves_made: [usize; MAX_PLY],
    /// Late move reduction of the move being searched, by ply.
    reduced: [i32; MAX_PLY],
    /// Move left out by a singular extension search, by ply.
    excluded: [Move; MAX_PLY],
    lines: Vec<Line>,
    root_best: Move,
    /// Score of the last completed iteration.
    root_score: i32,
    nodes: u64,
    /// Nodes spent below the current best root move in this iteration.
    best_nodes: u64,
    max_ply: usize,

    stop: Arc<AtomicBool>,
    stopped: bool,
    start: Instant,
    budget: Budget,
    node_limit: u64,
    /// Whether to print `info` lines.
    pub verbose: bool,
}

impl Searcher {
    pub fn new(megabytes: usize, stop: Arc<AtomicBool>) -> Searcher {
        let mut reductions = Box::new([[0; 64]; 64]);
        for (depth, row) in reductions.iter_mut().enumerate().skip(1) {
            for (number, reduction) in row.iter_mut().enumerate().skip(1) {
                *reduction = (0.75 + (depth as f64).ln() * (number as f64).ln() / 2.25) as i32;
            }
        }
        Searcher {
            tt: TranspositionTable::new(megabytes),
            history: History::new(),
            correction: Correction::new(),
            evaluator: Evaluator::new(),
            killers: [[Move::NULL; 2]; MAX_PLY],
            reductions,
            keys: Vec::with_capacity(1024),
            evals: [0; MAX_PLY],
            moves_made: [NO_MOVE; MAX_PLY],
            reduced: [0; MAX_PLY],
            excluded: [Move::NULL; MAX_PLY],
            best_nodes: 0,
            lines: vec![
                Line {
                    moves: [Move::NULL; MAX_PLY],
                    len: 0
                };
                MAX_PLY + 1
            ],
            root_best: Move::NULL,
            root_score: 0,
            nodes: 0,
            max_ply: 0,
            stop,
            stopped: false,
            start: Instant::now(),
            budget: Budget::default(),
            node_limit: u64::MAX,
            verbose: true,
        }
    }

    pub fn resize_hash(&mut self, megabytes: usize) {
        self.tt.resize(megabytes);
    }

    /// Forgets everything learned in earlier games.
    pub fn new_game(&mut self) {
        self.tt.clear();
        self.history = History::new();
        self.correction = Correction::new();
    }

    /// Nodes visited by the last search.
    pub fn nodes(&self) -> u64 {
        self.nodes
    }

    /// What the last search thinks of its position, for the side to move.
    #[allow(dead_code)] // Used by the training tools only.
    pub fn score(&self) -> i32 {
        self.root_score
    }

    /// Searches `board` and returns the best move, or [`Move::NULL`] if there
    /// is none. `earlier_keys` are the positions played before `board`, and
    /// time limits count from `start`.
    pub fn search(
        &mut self,
        board: &Board,
        earlier_keys: &[u64],
        limits: &Limits,
        start: Instant,
    ) -> Move {
        self.start = start;
        self.budget = limits.budget(board.side_to_move());
        self.node_limit = limits.nodes.unwrap_or(u64::MAX);
        self.keys.clear();
        self.keys.extend_from_slice(earlier_keys);
        self.killers = [[Move::NULL; 2]; MAX_PLY];
        self.root_best = Move::NULL;
        self.root_score = 0;
        self.nodes = 0;
        self.stopped = false;
        self.tt.start_search();

        let moves = legal_moves(board);
        if moves.is_empty() {
            let score = if board.in_check() { "mate 0" } else { "cp 0" };
            self.report(format!("info depth 0 score {score}"));
        } else {
            self.deepen(board, limits, moves.len() == 1);
        }

        // In infinite mode the answer must wait until the GUI asks for it.
        while limits.infinite && !self.stop.load(Ordering::Relaxed) {
            thread::sleep(Duration::from_millis(1));
        }
        if self.root_best == Move::NULL {
            return moves.first().copied().unwrap_or(Move::NULL);
        }
        self.root_best
    }

    /// Iterative deepening: repeats the search one ply deeper each time until a
    /// limit is hit. Each iteration orders the moves for the next.
    fn deepen(&mut self, board: &Board, limits: &Limits, only_move: bool) {
        let max_depth = limits.depth.unwrap_or(MAX_PLY - 1).clamp(1, MAX_PLY - 1);
        let mut score = 0;
        let mut previous_best = Move::NULL;
        let mut settled = 0;
        for depth in 1..=max_depth {
            self.max_ply = 0;
            let nodes_before = self.nodes;
            score = self.search_window(board, depth as i32, score);
            if self.stopped {
                break;
            }
            self.root_score = score;
            self.report(self.info(depth, score));

            if let Some(mut soft) = self.budget.soft {
                if self.budget.hard > self.budget.soft {
                    // Think longer while the best move keeps changing or takes
                    // little of the effort, and shorter once it is settled.
                    settled = if self.root_best == previous_best {
                        settled + 1
                    } else {
                        0
                    };
                    previous_best = self.root_best;
                    let effort = self.best_nodes as f64 / (self.nodes - nodes_before).max(1) as f64;
                    let stability = [1.6, 1.2, 1.0, 0.9, 0.8][settled.min(4)];
                    soft = soft.mul_f64(stability * (1.7 - effort.min(1.0)));
                }
                let mate_proven = score.abs() >= MATE - depth as i32;
                if only_move || mate_proven || self.start.elapsed() >= soft {
                    break;
                }
            }
        }
    }

    /// Aspiration window: assume the score stays close to the last iteration's
    /// and widen the window only when that turns out wrong.
    fn search_window(&mut self, board: &Board, depth: i32, previous: i32) -> i32 {
        let mut delta = 20;
        let (mut alpha, mut beta) = (-INFINITY, INFINITY);
        if depth >= 5 {
            alpha = (previous - delta).max(-INFINITY);
            beta = (previous + delta).min(INFINITY);
        }
        loop {
            let score = self.negamax(board, alpha, beta, depth, 0, false);
            if self.stopped {
                return score;
            }
            delta *= 2;
            if score <= alpha {
                beta = (alpha + beta) / 2;
                alpha = (score - delta).max(-INFINITY);
            } else if score >= beta {
                beta = (score + delta).min(INFINITY);
            } else {
                return score;
            }
            if score.abs() >= MATE_BOUND {
                (alpha, beta) = (-INFINITY, INFINITY);
            }
        }
    }

    /// Principal variation search. Returns a fail-soft score from the point of
    /// view of the side to move.
    ///
    /// `cut_node` says that a move refuting this position is expected, because
    /// the parent already has a better alternative.
    fn negamax(
        &mut self,
        board: &Board,
        mut alpha: i32,
        mut beta: i32,
        mut depth: i32,
        ply: usize,
        cut_node: bool,
    ) -> i32 {
        let is_root = ply == 0;
        let is_pv = beta - alpha > 1;
        let in_check = board.in_check();
        self.lines[ply].len = 0;

        if !is_root {
            if self.is_draw(board, ply) {
                return DRAW;
            }
            // Even mating next move cannot beat a shorter mate already found.
            alpha = alpha.max(-MATE + ply as i32);
            beta = beta.min(MATE - ply as i32 - 1);
            if alpha >= beta {
                return alpha;
            }
        }

        // Check extension. Also keeps quiescence from starting in check.
        if in_check {
            depth += 1;
        }
        if depth <= 0 {
            return self.quiescence(board, alpha, beta, ply);
        }
        if self.out_of_budget() {
            return DRAW;
        }
        self.nodes += 1;
        self.max_ply = self.max_ply.max(ply);
        if ply >= MAX_PLY - 1 {
            return self.evaluator.evaluate(board, ply);
        }

        let excluded = self.excluded[ply];
        let hit = self.tt.probe(board.hash(), ply);
        if let Some(hit) = hit
            && !is_pv
            && excluded == Move::NULL
            && hit.depth >= depth
            && hit.cuts_off(alpha, beta)
            // Near the fifty-move limit equal positions are no longer equal.
            && board.halfmove_clock() < 90
        {
            return hit.score;
        }
        let tt_move = match hit {
            _ if is_root && self.root_best != Move::NULL => self.root_best,
            Some(hit) => hit.best_move,
            None => Move::NULL,
        };

        let raw_eval = match hit {
            Some(hit) => hit.eval,
            None => self.evaluator.evaluate(board, ply),
        };
        let static_eval = self.correction.apply(board, raw_eval);
        // A side in check keeps its last quiet evaluation for later comparison.
        self.evals[ply] = if in_check && ply >= 2 {
            self.evals[ply - 2]
        } else {
            static_eval
        };
        let improving = !in_check && ply >= 2 && static_eval > self.evals[ply - 2];
        // An earlier search of this position knows more than its evaluation.
        let eval = match hit {
            Some(hit) if hit.score.abs() < MATE_BOUND => match hit.bound {
                Bound::Exact => hit.score,
                Bound::Lower => static_eval.max(hit.score),
                Bound::Upper => static_eval.min(hit.score),
            },
            _ => static_eval,
        };

        // Was the reduction that led here right? Look deeper again if the move
        // is not bad for its side after all, and even less deeply if it is.
        if !is_root && !in_check && excluded == Move::NULL {
            let reduction = self.reduced[ply - 1];
            // Both evaluations are from their own side to move, so the sum is
            // what the move has cost the side that made it.
            let cost = static_eval + self.evals[ply - 1];
            if reduction >= 3 && cost <= 0 {
                depth += 1;
            } else if reduction >= 2 && depth >= 2 && cost > 170 {
                depth -= 1;
            }
        }

        if !is_pv && !in_check && beta > -MATE_BOUND && excluded == Move::NULL {
            // Reverse futility pruning: too far above beta for the opponent to
            // catch up in the few plies that are left.
            if depth <= 7 && eval - 80 * (depth - i32::from(improving)) >= beta && eval < MATE_BOUND
            {
                return eval;
            }

            // Null move pruning: if even passing fails high, a real move will
            // too. Without pieces zugzwang is common, so passing proves nothing.
            // Not twice in a row, that would only waste depth.
            if self.moves_made[ply - 1] != NO_MOVE
                && depth >= 3
                && eval >= beta
                && board.has_non_pawn_material(board.side_to_move())
            {
                let reduced = depth - 4 - depth / 4 - ((eval - beta) / 200).min(3);
                let child = board.make_null();
                self.moves_made[ply] = NO_MOVE;
                self.keys.push(board.hash());
                let score = -self.negamax(&child, -beta, -beta + 1, reduced, ply + 1, !cut_node);
                self.keys.pop();
                if self.stopped {
                    return DRAW;
                }
                if score >= beta {
                    // A mate found after passing is not a real mate.
                    return if score >= MATE_BOUND { beta } else { score };
                }
            }
        }

        // ProbCut: a capture that beats beta by a margin in a shallow search
        // would almost certainly beat beta itself in the full one.
        let target = beta + 180;
        if !is_pv
            && !in_check
            && excluded == Move::NULL
            && depth >= 5
            && beta.abs() < MATE_BOUND - 200
            && !hit.is_some_and(|hit| hit.depth >= depth - 3 && hit.score < target)
        {
            let context = QuietContext::none();
            let first = if tt_move.is_quiet() {
                Move::NULL
            } else {
                tt_move
            };
            let mut picker = MovePicker::noisy_only(board, first);
            while let Some((m, order)) = picker.next(&self.history, &context) {
                if order < BAD_NOISY_LIMIT {
                    break;
                }
                // It has to win enough material to get there at all.
                if !see_at_least(board, m, target - static_eval) {
                    continue;
                }
                let child = board.make_move(m);
                self.moves_made[ply] = piece_to(board, m);
                self.keys.push(board.hash());
                // Quiescence search first, it sorts out most candidates cheaply.
                let mut score = -self.negamax(&child, -target, -target + 1, 0, ply + 1, !cut_node);
                if score >= target && !self.stopped {
                    score =
                        -self.negamax(&child, -target, -target + 1, depth - 4, ply + 1, !cut_node);
                }
                self.keys.pop();
                if self.stopped {
                    return DRAW;
                }
                if score >= target {
                    let result = Hit {
                        best_move: m,
                        score,
                        eval: raw_eval,
                        depth: depth - 3,
                        bound: Bound::Lower,
                    };
                    self.tt.store(board.hash(), ply, result);
                    return score;
                }
            }
        }

        // Without a hash move the ordering is poor. Search less deeply now; the
        // next iteration will have a move to start with.
        if depth >= 4 && tt_move == Move::NULL {
            depth -= 1;
        }

        // Singular extension: if every other move is clearly worse than the
        // hash move, everything depends on it, so look one ply deeper there.
        let mut singular = 0;
        if !is_root
            && depth >= 7
            && excluded == Move::NULL
            && let Some(hit) = hit
            && hit.best_move != Move::NULL
            && hit.bound != Bound::Upper
            && hit.depth >= depth - 3
            && hit.score.abs() < MATE_BOUND
        {
            let target = hit.score - 2 * depth;
            self.excluded[ply] = hit.best_move;
            let score = self.negamax(board, target - 1, target, (depth - 1) / 2, ply, cut_node);
            self.excluded[ply] = Move::NULL;
            if self.stopped {
                return DRAW;
            }
            if score < target {
                singular = 1;
            } else if target >= beta {
                // Several moves beat beta, so one of them surely holds up.
                return target;
            } else if hit.score >= beta {
                singular = -1;
            }
            self.lines[ply].len = 0;
        }

        let earlier = |back| {
            if ply >= back {
                self.moves_made[ply - back]
            } else {
                NO_MOVE
            }
        };
        let context = QuietContext {
            killers: self.killers[ply],
            earlier: [earlier(1), earlier(2)],
            threats: OnceCell::new(),
        };
        let mut picker = MovePicker::new(board, tt_move, &self.history, &context);
        let mut best_score = -INFINITY;
        let mut best_move = Move::NULL;
        let mut bound = Bound::Upper;
        let mut searched = 0;
        let mut quiets_tried = MoveList::new();
        let mut forcing_only = false;

        while let Some((m, order)) = picker.next(&self.history, &context) {
            if m == excluded {
                continue;
            }
            let quiet = m.is_quiet();

            // Close to the leaves, skip moves with little hope of raising alpha,
            // as soon as one move is known not to lose by force.
            if !is_root && depth <= 7 && best_score > -MATE_BOUND {
                if quiet && !in_check && !forcing_only {
                    // The ordering has already tried everything promising.
                    let enough = (3 + depth * depth) / (2 - i32::from(improving));
                    let late = quiets_tried.len() as i32 >= enough;
                    // A quiet move will not make up this much ground.
                    let futile = static_eval + 100 + 90 * depth <= alpha;
                    // It has rarely worked elsewhere, and what follows is worse.
                    let unpromising = order < -4096 * depth;
                    if late || futile || unpromising {
                        // Checks stay, or simple mates would be overlooked.
                        forcing_only = true;
                        let checks = CheckFinder::new(board);
                        picker.keep_forcing(&checks);
                        if !checks.gives_check(m) {
                            continue;
                        }
                    }
                }
                let hangs = if quiet {
                    !see_at_least(board, m, -60 * depth)
                } else {
                    order < BAD_NOISY_LIMIT && !see_at_least(board, m, -20 * depth * depth)
                };
                if hangs {
                    continue;
                }
            }

            let child = board.make_move(m);
            searched += 1;
            self.moves_made[ply] = piece_to(board, m);
            self.keys.push(board.hash());
            let nodes_before = self.nodes;

            let score = if searched == 1 {
                let extension = if m == tt_move { singular } else { 0 };
                -self.negamax(
                    &child,
                    -beta,
                    -alpha,
                    depth - 1 + extension,
                    ply + 1,
                    !is_pv && !cut_node,
                )
            } else {
                // Late move reduction: quiet moves and losing captures this far
                // down the list rarely matter, so look at them less deeply first.
                let mut reduction = 0;
                if depth >= 3 && searched > 3 && !in_check && order < BAD_NOISY_LIMIT {
                    reduction = 1 + i32::from(depth >= 8);
                } else if depth >= 3 && searched > 3 && !in_check && quiet {
                    reduction = self.reductions[depth.min(63) as usize][searched.min(63)];
                    reduction += i32::from(!improving);
                    reduction += i32::from(cut_node);
                    reduction += i32::from(tt_move != Move::NULL && !tt_move.is_quiet());
                    reduction -= i32::from(is_pv);
                    reduction -= i32::from(child.in_check());
                    reduction -= i32::from(order >= KILLER_SCORE);
                    reduction -= self.history.score(board, m, &context) / 8192;
                    reduction = reduction.clamp(0, depth - 2);
                }
                // Everything after the first move only has to be proven worse,
                // which a zero-width window does cheaply.
                let expect_cut = reduction > 0 || !cut_node;
                let reduced = depth - 1 - reduction;
                self.reduced[ply] = reduction;
                let mut score =
                    -self.negamax(&child, -alpha - 1, -alpha, reduced, ply + 1, expect_cut);
                self.reduced[ply] = 0;
                if score > alpha && reduction > 0 {
                    score =
                        -self.negamax(&child, -alpha - 1, -alpha, depth - 1, ply + 1, !cut_node);
                }
                if score > alpha && score < beta {
                    score = -self.negamax(&child, -beta, -alpha, depth - 1, ply + 1, false);
                }
                score
            };

            self.keys.pop();
            if self.stopped {
                return DRAW;
            }

            if score > best_score {
                best_score = score;
                if score > alpha {
                    alpha = score;
                    best_move = m;
                    bound = Bound::Exact;
                    if is_pv {
                        self.extend_line(ply, m);
                    }
                    if is_root {
                        self.root_best = m;
                        self.best_nodes = self.nodes - nodes_before;
                    }
                    if score >= beta {
                        bound = Bound::Lower;
                        if quiet {
                            self.reward_quiet(board, m, &quiets_tried, &context, depth, ply);
                        }
                        break;
                    }
                }
            }
            if quiet {
                quiets_tried.push(m);
            }
        }

        if searched == 0 {
            if excluded != Move::NULL {
                // The hash move is the only one.
                return alpha;
            }
            return if in_check { -MATE + ply as i32 } else { DRAW };
        }
        if excluded != Move::NULL {
            return best_score;
        }
        // Learn from quiet positions only: a capture changes the material the
        // evaluation was based on. Bounds count when they point the right way.
        if !in_check
            && best_score.abs() < MATE_BOUND
            && (best_move == Move::NULL || best_move.is_quiet())
            && match bound {
                Bound::Exact => true,
                Bound::Lower => best_score > static_eval,
                Bound::Upper => best_score < static_eval,
            }
        {
            self.correction.learn(board, best_score - raw_eval, depth);
        }
        let result = Hit {
            best_move,
            score: best_score,
            eval: raw_eval,
            depth,
            bound,
        };
        self.tt.store(board.hash(), ply, result);
        best_score
    }

    /// Resolves captures and promotions until the position is quiet enough for
    /// the static evaluation to be trusted.
    fn quiescence(&mut self, board: &Board, mut alpha: i32, beta: i32, ply: usize) -> i32 {
        /// Positional gain that a capture might bring on top of the material.
        const DELTA_MARGIN: i32 = 200;

        self.lines[ply].len = 0;
        if self.out_of_budget() {
            return DRAW;
        }
        self.nodes += 1;
        self.max_ply = self.max_ply.max(ply);
        if board.is_material_draw() {
            return DRAW;
        }

        let is_pv = beta - alpha > 1;
        let hit = self.tt.probe(board.hash(), ply);
        if let Some(hit) = hit
            && !is_pv
            && hit.cuts_off(alpha, beta)
        {
            return hit.score;
        }

        // Standing pat: nobody is forced to capture.
        let raw_eval = match hit {
            Some(hit) => hit.eval,
            None => self.evaluator.evaluate(board, ply),
        };
        let eval = self.correction.apply(board, raw_eval);
        if eval >= beta || ply >= MAX_PLY - 1 {
            return eval;
        }
        alpha = alpha.max(eval);

        let context = QuietContext::none();
        let tt_move = hit.map_or(Move::NULL, |hit| hit.best_move);
        let mut picker = MovePicker::noisy_only(board, tt_move);
        let mut best_score = eval;
        let mut best_move = Move::NULL;
        let mut bound = Bound::Upper;

        while let Some((m, order)) = picker.next(&self.history, &context) {
            // Losing captures come last and are not worth resolving.
            if order < BAD_NOISY_LIMIT {
                break;
            }
            // Delta pruning: winning the piece would still leave us below alpha.
            let optimistic = eval + captured_value(board, m) + DELTA_MARGIN;
            if m.promotion().is_none() && optimistic <= alpha {
                best_score = best_score.max(optimistic);
                continue;
            }

            let child = board.make_move(m);
            let score = -self.quiescence(&child, -beta, -alpha, ply + 1);
            if self.stopped {
                return DRAW;
            }
            if score > best_score {
                best_score = score;
                if score > alpha {
                    alpha = score;
                    best_move = m;
                    bound = Bound::Exact;
                    if is_pv {
                        self.extend_line(ply, m);
                    }
                    if score >= beta {
                        bound = Bound::Lower;
                        break;
                    }
                }
            }
        }

        let result = Hit {
            best_move,
            score: best_score,
            eval: raw_eval,
            depth: 0,
            bound,
        };
        self.tt.store(board.hash(), ply, result);
        best_score
    }

    // -- Helpers ------------------------------------------------------------

    /// Fifty-move rule, dead material and repetition.
    fn is_draw(&self, board: &Board, ply: usize) -> bool {
        if board.is_material_draw() {
            return true;
        }
        // Checkmate on the hundredth ply still counts.
        if board.halfmove_clock() >= 100 {
            return !board.in_check() || !legal_moves(board).is_empty();
        }
        // One repetition of a position inside the search is enough: whatever
        // was best the first time is best again. Positions from before the
        // search need to be repeated twice.
        let mut seen = 0;
        let window = board.repetition_window().min(self.keys.len());
        for distance in (4..=window).step_by(2) {
            if self.keys[self.keys.len() - distance] == board.hash() {
                seen += 1;
                if distance < ply || seen == 2 {
                    return true;
                }
            }
        }
        false
    }

    #[inline]
    fn out_of_budget(&mut self) -> bool {
        if self.nodes >= self.node_limit {
            self.stopped = true;
        } else if self.nodes.is_multiple_of(NODES_BETWEEN_CHECKS) && self.nodes > 0 {
            let late = self
                .budget
                .hard
                .is_some_and(|hard| self.start.elapsed() >= hard);
            self.stopped |= late || self.stop.load(Ordering::Relaxed);
        }
        self.stopped
    }

    /// Sets the best line at `ply` to `m` followed by the child's best line.
    fn extend_line(&mut self, ply: usize, m: Move) {
        let (upper, lower) = self.lines.split_at_mut(ply + 1);
        let (line, rest) = (&mut upper[ply], &lower[0]);
        let len = rest.len.min(MAX_PLY - 1);
        line.moves[0] = m;
        line.moves[1..=len].copy_from_slice(&rest.moves[..len]);
        line.len = len + 1;
    }

    /// A quiet move refuted this node: remember it as a killer, raise its
    /// history score and lower that of the quiet moves tried before it.
    fn reward_quiet(
        &mut self,
        board: &Board,
        best: Move,
        tried: &[Move],
        context: &QuietContext,
        depth: i32,
        ply: usize,
    ) {
        if self.killers[ply][0] != best {
            self.killers[ply] = [best, self.killers[ply][0]];
        }
        let bonus = (16 * depth * depth).min(1600);
        self.history.adjust(board, best, context, bonus);
        for &m in tried {
            self.history.adjust(board, m, context, -bonus);
        }
    }

    // -- Output -------------------------------------------------------------

    fn report(&self, line: String) {
        if self.verbose {
            uci::send(&line);
        }
    }

    fn info(&self, depth: usize, score: i32) -> String {
        let elapsed = self.start.elapsed();
        let nps = (self.nodes as f64 / elapsed.as_secs_f64().max(1e-6)) as u64;
        let line = &self.lines[0];
        let pv: Vec<String> = line.moves[..line.len].iter().map(Move::to_string).collect();
        format!(
            "info depth {depth} seldepth {} score {} nodes {} nps {nps} hashfull {} time {} pv {}",
            self.max_ply,
            format_score(score),
            self.nodes,
            self.tt.permille_used(),
            elapsed.as_millis(),
            pv.join(" "),
        )
    }
}

/// `cp <centipawns>` or `mate <moves>`, negative when being mated.
fn format_score(score: i32) -> String {
    if score.abs() < MATE_BOUND {
        return format!("cp {score}");
    }
    let plies = MATE - score.abs();
    let moves = (plies + 1) / 2;
    format!("mate {}", if score > 0 { moves } else { -moves })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::START_FEN;

    fn searcher() -> Searcher {
        let mut searcher = Searcher::new(4, Arc::new(AtomicBool::new(false)));
        searcher.verbose = false;
        searcher
    }

    fn board(fen: &str) -> Board {
        Board::from_fen(fen).unwrap()
    }

    fn depth(depth: usize) -> Limits {
        Limits {
            depth: Some(depth),
            ..Limits::default()
        }
    }

    /// Best move and score after a fixed-depth search from scratch.
    fn solve(fen: &str, plies: usize) -> (String, i32) {
        let (mut searcher, board) = (searcher(), board(fen));
        let best = searcher.search(&board, &[], &depth(plies), Instant::now());
        let score = searcher
            .tt
            .probe(board.hash(), 0)
            .map_or(0, |hit| hit.score);
        (best.to_string(), score)
    }

    #[test]
    fn finds_forced_mates() {
        // The depth at which a sacrifice is found depends on the network, because
        // pruning relies on its scores. The smothered mate and the queen sacrifice
        // took 2 and 6 plies with the third network, 2 and 8 with the fourth.
        for (fen, best, plies_to_mate) in [
            ("6k1/5ppp/8/8/8/8/5PPP/R5K1 w - - 0 1", "a1a8", 1),
            ("r5k1/5ppp/8/8/8/8/5PPP/6K1 b - - 0 1", "a8a1", 1),
            // One wrong queen move here is stalemate.
            ("7k/8/6K1/8/8/8/8/5Q2 w - - 0 1", "f1f8", 1),
            (
                "r1bq2r1/b4pk1/p1pp1p2/1p2pP2/1P2P1PB/3P4/1PPQ2P1/R3K2R w - - 0 1",
                "d2h6",
                3,
            ),
            // Smothered mate: a queen sacrifice, then the knight.
            ("5r1k/6pp/7N/8/8/1Q6/8/6K1 w - - 0 1", "b3g8", 3),
        ] {
            assert_eq!(
                solve(fen, 8),
                (best.to_string(), MATE - plies_to_mate),
                "{fen}"
            );
        }
    }

    #[test]
    fn sees_when_it_is_being_mated() {
        let (_, score) = solve("7k/8/5K2/8/8/8/8/6Q1 b - - 0 1", 5);
        assert_eq!(score, -MATE + 2);
        assert_eq!(format_score(score), "mate -1");
        assert_eq!(format_score(MATE - 3), "mate 2");
        assert_eq!(format_score(MATE - 1), "mate 1");
        assert_eq!(format_score(-35), "cp -35");
    }

    #[test]
    fn positions_without_moves_return_the_null_move() {
        for fen in [
            "7k/5KQ1/8/8/8/8/8/8 b - - 0 1",
            "7k/5K2/6Q1/8/8/8/8/8 b - - 0 1",
        ] {
            assert_eq!(solve(fen, 4).0, "0000");
        }
    }

    #[test]
    fn wins_material() {
        // The knight forks king and queen.
        assert_eq!(solve("q3k3/8/8/3N4/8/8/8/4K3 w - - 0 1", 6).0, "d5c7");
        // Promoting to a queen would be stalemate, a rook mates in two.
        assert_eq!(solve("8/k1P5/2K5/8/8/8/8/8 w - - 0 1", 10).0, "c7c8r");
    }

    #[test]
    fn evaluation_errors_are_learned() {
        let mut correction = Correction::new();
        let here = board("r1bqkbnr/pppp1ppp/2n5/4p3/4P3/5N2/PPPP1PPP/RNBQKB1R w KQkq - 0 1");
        for _ in 0..200 {
            correction.learn(&here, 40, 10);
        }
        // All tables together reach the error, and do not add up beyond it.
        assert!((38..=40).contains(&correction.apply(&here, 0)));

        // The same pieces with other pawns share only part of the experience.
        let similar = board("r1bqkbnr/ppp2ppp/2np4/4p3/4P3/3P1N2/PPP2PPP/RNBQKB1R w KQkq - 0 1");
        let shared = correction.apply(&similar, 0);
        assert!((1..38).contains(&shared), "{shared}");

        // The other side to move has learned nothing.
        let other = board("r1bqkbnr/pppp1ppp/2n5/4p3/4P3/5N2/PPPP1PPP/RNBQKB1R b KQkq - 0 1");
        assert_eq!(correction.apply(&other, 0), 0);
    }

    #[test]
    fn fifty_move_rule() {
        // Mate on the last possible ply wins; it must not be scored as a draw.
        let (best, score) = solve("6k1/R7/8/8/8/8/8/KR6 w - - 99 80", 4);
        assert_eq!((best.as_str(), score), ("b1b8", MATE - 1));
        // One ply later nothing can be won any more.
        let mut searcher = searcher();
        assert!(searcher.is_draw(&board("6k1/R7/8/8/8/8/8/KR6 w - - 100 80"), 1));
        // The pawn move resets the counter, everything else gives up the win.
        let late = board("7k/8/8/8/8/4K3/P7/8 w - - 99 80");
        let best = searcher.search(&late, &[], &depth(6), Instant::now());
        assert_eq!(best.from().to_string(), "a2");
    }

    #[test]
    fn repetition_rules() {
        let shuffle = ["g1f3", "g8f6", "f3g1", "f6g8"];
        let mut searcher = searcher();
        let mut board = Board::start();
        let mut play = |searcher: &mut Searcher, text: &str| {
            let m = *legal_moves(&board)
                .iter()
                .find(|m| m.to_string() == text)
                .unwrap();
            searcher.keys.push(board.hash());
            board = board.make_move(m);
            board
        };
        for text in shuffle {
            let now = play(&mut searcher, text);
            assert!(!searcher.is_draw(&now, 0) || text == "f6g8");
        }
        // Back at the start for the second time.
        let twice = board;
        assert!(
            !searcher.is_draw(&twice, 0),
            "twice in the game is not a draw yet"
        );
        assert!(
            !searcher.is_draw(&twice, 4),
            "neither is returning to the root once"
        );
        assert!(
            searcher.is_draw(&twice, 5),
            "a repetition within the search is"
        );
        let mut play = |searcher: &mut Searcher, text: &str| {
            let m = *legal_moves(&board)
                .iter()
                .find(|m| m.to_string() == text)
                .unwrap();
            searcher.keys.push(board.hash());
            board = board.make_move(m);
        };
        for text in shuffle {
            play(&mut searcher, text);
        }
        assert!(searcher.is_draw(&board, 0), "three times in the game");
        // Passing the turn starts a new window.
        assert_eq!(board.make_null().repetition_window(), 0);
    }

    #[test]
    fn principal_variations_are_legal() {
        for fen in [
            START_FEN,
            "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
            "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1",
            "r3k2r/Pppp1ppp/1b3nbN/nP6/BBP1P3/q4N2/Pp1P2PP/R2Q1RK1 w kq - 0 1",
        ] {
            let (mut searcher, mut board) = (searcher(), board(fen));
            let best = searcher.search(&board, &[], &depth(9), Instant::now());
            let line = searcher.lines[0];
            assert_eq!(line.moves[0], best);
            for &m in &line.moves[..line.len] {
                assert!(
                    legal_moves(&board).contains(&m),
                    "{m} in {}",
                    board.to_fen()
                );
                board = board.make_move(m);
            }
        }
    }

    #[test]
    fn searches_are_reproducible() {
        let board = Board::start();
        let run = |searcher: &mut Searcher| {
            searcher.new_game();
            let best = searcher.search(&board, &[], &depth(9), Instant::now());
            (best, searcher.nodes())
        };
        let mut searcher = searcher();
        assert_eq!(run(&mut searcher), run(&mut searcher));
    }

    #[test]
    fn node_limit_is_exact() {
        let mut searcher = searcher();
        let limits = Limits {
            nodes: Some(5_000),
            ..Limits::default()
        };
        assert_ne!(
            searcher.search(&Board::start(), &[], &limits, Instant::now()),
            Move::NULL
        );
        assert_eq!(searcher.nodes(), 5_000);
    }

    #[test]
    fn stop_flag_ends_an_infinite_search() {
        let mut searcher = searcher();
        let stop = Arc::clone(&searcher.stop);
        let limits = Limits {
            infinite: true,
            ..Limits::default()
        };
        let timer = thread::spawn(move || {
            thread::sleep(Duration::from_millis(50));
            stop.store(true, Ordering::Relaxed);
        });
        let start = Instant::now();
        assert_ne!(
            searcher.search(&Board::start(), &[], &limits, start),
            Move::NULL
        );
        assert!(start.elapsed() >= Duration::from_millis(50));
        timer.join().unwrap();
    }

    #[test]
    fn time_budgets() {
        let clock = |time, increment, moves_to_go| {
            let limits = Limits {
                time: [Some(time), Some(1)],
                increment: [increment, 0],
                moves_to_go,
                ..Limits::default()
            };
            let budget = limits.budget(Color::White);
            (
                budget.soft.unwrap().as_millis() as u64,
                budget.hard.unwrap().as_millis() as u64,
            )
        };
        // No situation may plan to use more than what is on the clock.
        for time in [1, 5, 10, 50, 100, 1_000, 60_000, 7_200_000] {
            for increment in [0, 10, 1_000, 30_000] {
                for moves_to_go in [None, Some(0), Some(1), Some(2), Some(40), Some(500)] {
                    let (soft, hard) = clock(time, increment, moves_to_go);
                    assert!(soft <= hard, "{time}+{increment} {moves_to_go:?}");
                    assert!(
                        hard < time || time == 1,
                        "{time}+{increment} {moves_to_go:?}"
                    );
                }
            }
        }
        // More time, more increment and fewer moves to go all mean longer thinks.
        assert!(clock(60_000, 0, None) < clock(120_000, 0, None));
        assert!(clock(60_000, 0, None) < clock(60_000, 1_000, None));
        assert!(clock(60_000, 0, Some(40)) < clock(60_000, 0, Some(5)));

        let fixed = Limits {
            move_time: Some(1_000),
            ..Limits::default()
        };
        assert_eq!(
            fixed.budget(Color::Black).hard,
            Some(Duration::from_millis(970))
        );
        assert_eq!(depth(5).budget(Color::White), Budget::default());
    }
}
