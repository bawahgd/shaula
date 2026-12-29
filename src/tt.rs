//! Transposition table: remembers search results by position so that work is
//! shared between move orders and between iterations.

use crate::types::{MATE_BOUND, MAX_PLY, Move};

pub const MIN_MEGABYTES: usize = 1;
pub const MAX_MEGABYTES: usize = 1024;
pub const DEFAULT_MEGABYTES: usize = 64;

/// How a stored score relates to the true one.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Bound {
    /// The search failed low: the true score is at most this.
    Upper,
    /// The search failed high: the true score is at least this.
    Lower,
    Exact,
}

/// What a lookup returns, with mate scores already relative to the probing ply.
#[derive(Clone, Copy, Debug)]
pub struct Hit {
    pub best_move: Move,
    pub score: i32,
    pub eval: i32,
    pub depth: i32,
    pub bound: Bound,
}

impl Hit {
    /// Whether the stored score alone decides a search with this window.
    #[inline]
    pub fn cuts_off(&self, alpha: i32, beta: i32) -> bool {
        match self.bound {
            Bound::Exact => true,
            Bound::Lower => self.score >= beta,
            Bound::Upper => self.score <= alpha,
        }
    }
}

/// 16 bytes, so that a bucket of four fills one cache line.
#[derive(Clone, Copy, Default)]
struct Entry {
    key: u64,
    best_move: Move,
    score: i16,
    eval: i16,
    depth: u8,
    /// Search generation in the upper six bits, bound in the lower two, where
    /// zero marks an empty entry.
    tag: u8,
}

const GENERATION_STEP: u8 = 4;

impl Entry {
    #[inline]
    fn bound(&self) -> Option<Bound> {
        [
            None,
            Some(Bound::Upper),
            Some(Bound::Lower),
            Some(Bound::Exact),
        ][(self.tag & 3) as usize]
    }

    /// How many searches ago the entry was written.
    #[inline]
    fn age(&self, generation: u8) -> i32 {
        (generation.wrapping_sub(self.tag & !3) / GENERATION_STEP) as i32
    }

    /// Entries with the lowest worth are replaced first: empty ones, then
    /// shallow results from old searches.
    #[inline]
    fn worth(&self, generation: u8) -> i32 {
        if self.tag & 3 == 0 {
            i32::MIN
        } else {
            self.depth as i32 - 4 * self.age(generation)
        }
    }
}

#[derive(Clone, Copy, Default)]
#[repr(align(64))]
struct Bucket([Entry; 4]);

pub struct TranspositionTable {
    buckets: Vec<Bucket>,
    generation: u8,
}

impl TranspositionTable {
    /// Allocates a table of the given size. If the system cannot provide that
    /// much memory the size is halved until it can.
    pub fn new(megabytes: usize) -> TranspositionTable {
        let mut megabytes = megabytes.clamp(MIN_MEGABYTES, MAX_MEGABYTES);
        let mut buckets = Vec::new();
        loop {
            let count = megabytes * 1024 * 1024 / size_of::<Bucket>();
            if megabytes == MIN_MEGABYTES || buckets.try_reserve_exact(count).is_ok() {
                buckets.resize(count, Bucket::default());
                return TranspositionTable {
                    buckets,
                    generation: 0,
                };
            }
            megabytes /= 2;
        }
    }

    pub fn resize(&mut self, megabytes: usize) {
        // Free the old table first, so both never exist at the same time.
        self.buckets = Vec::new();
        *self = TranspositionTable::new(megabytes);
    }

    pub fn clear(&mut self) {
        self.buckets.fill(Bucket::default());
        self.generation = 0;
    }

    /// Marks existing entries as one search older.
    pub fn start_search(&mut self) {
        self.generation = self.generation.wrapping_add(GENERATION_STEP);
    }

    /// Maps the key onto the table without needing a power-of-two size.
    #[inline]
    fn index(&self, key: u64) -> usize {
        ((key as u128 * self.buckets.len() as u128) >> 64) as usize
    }

    #[inline]
    pub fn probe(&self, key: u64, ply: usize) -> Option<Hit> {
        let entry = self.buckets[self.index(key)]
            .0
            .iter()
            .find(|entry| entry.key == key)?;
        Some(Hit {
            best_move: entry.best_move,
            score: score_from_table(entry.score as i32, ply),
            eval: entry.eval as i32,
            depth: entry.depth as i32,
            bound: entry.bound()?,
        })
    }

    pub fn store(&mut self, key: u64, ply: usize, result: Hit) {
        let generation = self.generation;
        let index = self.index(key);
        let bucket = &mut self.buckets[index].0;
        let slot = match bucket.iter().position(|entry| entry.key == key) {
            Some(same) => same,
            None => (0..4)
                .min_by_key(|&i| bucket[i].worth(generation))
                .unwrap_or(0),
        };
        let entry = &mut bucket[slot];

        let mut best_move = result.best_move;
        if entry.key == key && entry.tag & 3 != 0 {
            // Fail-low results have no best move; the old one is still a hint.
            if best_move == Move::NULL {
                best_move = entry.best_move;
            }
            // Do not lose a clearly deeper result from this same search.
            if result.bound != Bound::Exact
                && entry.age(generation) == 0
                && result.depth + 4 <= entry.depth as i32
            {
                entry.best_move = best_move;
                return;
            }
        }
        *entry = Entry {
            key,
            best_move,
            score: score_to_table(result.score, ply) as i16,
            eval: result.eval as i16,
            depth: result.depth.clamp(0, u8::MAX as i32) as u8,
            tag: generation | (result.bound as u8 + 1),
        };
    }

    /// Permille of the table used by the current search, from a small sample.
    pub fn permille_used(&self) -> usize {
        let sample = &self.buckets[..self.buckets.len().min(250)];
        let used = |entry: &&Entry| entry.tag & 3 != 0 && entry.age(self.generation) == 0;
        sample
            .iter()
            .flat_map(|bucket| &bucket.0)
            .filter(used)
            .count()
    }
}

// Mate scores count plies from the root, but the same position can be reached
// at different plies. The table therefore stores "mate in N from here".

#[inline]
fn score_to_table(score: i32, ply: usize) -> i32 {
    if score >= MATE_BOUND {
        score + ply as i32
    } else if score <= -MATE_BOUND {
        score - ply as i32
    } else {
        score
    }
}

#[inline]
fn score_from_table(score: i32, ply: usize) -> i32 {
    if score >= MATE_BOUND {
        score - ply as i32
    } else if score <= -MATE_BOUND {
        score + ply as i32
    } else {
        score
    }
}

const _: () = assert!(size_of::<Bucket>() == 64);
const _: () = assert!(MAX_PLY <= u8::MAX as usize);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{MATE, Square};

    fn result(score: i32, depth: i32, bound: Bound) -> Hit {
        let best_move = Move::new(Square::new(12), Square::new(28), Move::DOUBLE_PUSH);
        Hit {
            best_move,
            score,
            eval: 17,
            depth,
            bound,
        }
    }

    #[test]
    fn stores_and_finds_entries() {
        let mut table = TranspositionTable::new(1);
        assert!(
            table.probe(0, 0).is_none(),
            "an empty table must not match key 0"
        );
        table.store(42, 3, result(-55, 7, Bound::Lower));
        let hit = table.probe(42, 9).unwrap();
        assert_eq!(
            (hit.score, hit.eval, hit.depth, hit.bound),
            (-55, 17, 7, Bound::Lower)
        );
        assert_eq!(hit.best_move.to_string(), "e2e4");
        assert!(table.probe(43, 0).is_none());
        table.clear();
        assert!(table.probe(42, 0).is_none());
    }

    #[test]
    fn mate_scores_are_relative_to_the_probing_ply() {
        let mut table = TranspositionTable::new(1);
        // Mate 3 plies below a node at ply 4, i.e. 7 plies from the root.
        table.store(1, 4, result(MATE - 7, 5, Bound::Exact));
        assert_eq!(table.probe(1, 4).unwrap().score, MATE - 7);
        assert_eq!(table.probe(1, 10).unwrap().score, MATE - 13);
        table.store(2, 4, result(-MATE + 7, 5, Bound::Exact));
        assert_eq!(table.probe(2, 0).unwrap().score, -MATE + 3);
    }

    #[test]
    fn cutoffs_respect_the_bound() {
        assert!(result(50, 1, Bound::Exact).cuts_off(0, 1));
        assert!(result(50, 1, Bound::Lower).cuts_off(0, 50));
        assert!(!result(50, 1, Bound::Lower).cuts_off(0, 51));
        assert!(result(50, 1, Bound::Upper).cuts_off(50, 51));
        assert!(!result(50, 1, Bound::Upper).cuts_off(49, 51));
    }

    #[test]
    fn replacement_prefers_old_and_shallow_entries() {
        let mut table = TranspositionTable::new(1);
        // Keys this small all fall into the first bucket.
        table.store(1, 0, result(0, 9, Bound::Exact));
        table.start_search();
        for (key, depth) in [(2, 8), (3, 6), (4, 7)] {
            table.store(key, 0, result(0, depth, Bound::Exact));
        }
        // Depth 9 from the previous search is worth 5 now, less than depth 6.
        table.store(5, 0, result(0, 1, Bound::Exact));
        assert!(table.probe(1, 0).is_none());
        table.store(6, 0, result(0, 1, Bound::Exact));
        assert!(table.probe(5, 0).is_none());
        for key in [2, 3, 4, 6] {
            assert!(
                table.probe(key, 0).is_some(),
                "key {key} should have survived"
            );
        }
    }

    #[test]
    fn shallow_bounds_do_not_overwrite_deep_results() {
        let mut table = TranspositionTable::new(1);
        table.store(1, 0, result(30, 12, Bound::Exact));
        let mut shallow = result(80, 2, Bound::Upper);
        shallow.best_move = Move::NULL;
        table.store(1, 0, shallow);
        assert_eq!(table.probe(1, 0).unwrap().depth, 12);
        // A fail-low result deep enough to be stored keeps the known move.
        shallow.depth = 12;
        table.store(1, 0, shallow);
        let hit = table.probe(1, 0).unwrap();
        assert_eq!(
            (hit.bound, hit.best_move.to_string().as_str()),
            (Bound::Upper, "e2e4")
        );
    }

    #[test]
    fn resizing_changes_the_capacity() {
        let mut table = TranspositionTable::new(1);
        assert_eq!(table.buckets.len(), 1024 * 1024 / 64);
        table.resize(3);
        assert_eq!(table.buckets.len(), 3 * 1024 * 1024 / 64);
        assert_eq!(table.permille_used(), 0);
        table.resize(0);
        assert_eq!(table.buckets.len(), 1024 * 1024 / 64);
    }
}
