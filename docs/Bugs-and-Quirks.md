---
title: Bugs and Quirks
tags:
  - chess-engine
  - bugs
updated: 2026-12-29
---

# Bugs and Quirks

Defects found while building, and behaviour that looks odd but is intended. Design background is in [Architecture](Architecture.md).

## Bugs fixed

### Short mates were overlooked

- **Symptom:** the smothered mate `5r1k/6pp/7N/8/8/1Q6/8/6K1 w` (Qg8+, then Nf7#) was found only at depth 11 instead of 4.
- **Cause:** late move and futility pruning dropped quiet moves near the leaves, and the mating move is quiet.
- **Fix:** quiet moves that give check are exempt (`CheckFinder` in `movegen.rs`).
- **Found by:** the unit test `finds_forced_mates`. The fix also gained strength, see [Search features](Elo-Log.md#search-features).

### Won endgames were not won

- **Symptom:** king, bishop and knight mated a bare king in only 4 of 20 random positions within the fifty-move limit. Two rooks against one failed 4 times in 20.
- **Cause:** mate was too far away for the search, and the evaluation saw no difference between making progress and shuffling.
- **Fix:** `mating_drive` in `eval.rs` rewards pushing the king to the edge (for bishop and knight, to the corner where mate is possible) and bringing up the own king. Now they win 38 of 40 and 37 of 40, at only 20,000 positions per move (about 10 ms).

### The network forgot how to mate with two bishops

- **Symptom:** after the change to a neural network, two bishops mated a bare king in only 5 of 20 random positions, bishop and knight in 6 of 20. Before, it was 20 and 15.
- **Cause:** such endings are probably very rare in the training games. The network's opinion about them was noise that drowned out `mating_drive`.
- **Fix:** against a bare king and without pawns, `finish` in `eval.rs` ignores the network. Now it is 20 and 18 of 20, at 20,000 positions per move.

### Bigger networks could not win with two rooks against one

- **Symptom:** test versions with 256 or 512 neurons won two rooks against one rook in only 9 or 10 of 20 random positions within the fifty-move limit. With 128 neurons it was 19 or 20.
- **Cause:** probably the same as above. The rule that ignores the network covered only a bare king.
- **Fix:** `finish` in `eval.rs` now ignores the network in every ending without pawns in which one side is far ahead. Two rooks against one is won 20 of 20 times again, and queen against rook 20 of 20 instead of 12 with the first network.

### Drawn endgames were scored as won

- **Symptom:** two knights against a bare king were worth +5.4 pawns, although mate cannot be forced.
- **Fix:** `winning_chances` in `eval.rs` divides the score by four when the leading side has no pawns and no more than a minor piece extra, and by two when only bishops of opposite colours are left.

### One game lost on time

- **Symptom:** one loss in 220 games at 0.5 s per game, 11 ms over the limit.
- **Cause:** the safety reserve was too small when the operating system paused the process.
- **Fix:** up to 30 ms are kept in reserve, or half of what is left if the clock is shorter than that.

### A second `go` cancelled the first

- **Symptom:** with commands piped in from a file, only the last search ran to its depth.
- **Fix:** commands that need the searcher now wait for a search that ends by itself. Only infinite searches are stopped.
- **Follow-up bug:** the clock of the waiting `go` was already running, so a second `go movetime 500` stopped at depth 1. The clock now starts when the search does.

### `bench` measured the wrong thing

- **Symptom:** speed readings jumped around, and prefetching looked 9 % faster than it was.
- **Cause:** the timer included wiping the 64 MB hash table before each position.
- **Fix:** only the searches are timed.

### Training filled the system drive

- **Symptom:** almost no free space was left while a network was being trained.
- **Cause:** the trainer took 6.4 GB of memory, far more than its data needs, so Windows enlarged its page file.
- **Fix:** it reserves only what the positions need, 28 bytes each.

### A test that tested nothing

- **Symptom:** none, which was the problem. One position in the check detection test had two black kings, failed to load, and was skipped silently.
- **Fix:** tests unwrap their positions, so a bad one fails loudly.

## Quirks

### Rules and positions

- **The en passant square may be missing from printed FENs.** After `e2e4` most tools print `e3`. This engine prints `-` unless a black pawn can legally capture there. See [Board](Architecture.md#board).
- **Contradictory castling rights are dropped.** A FEN claiming `KQkq` without the king and rook at home loads without the impossible rights.
- **One repetition inside the search counts as a draw.** Positions from before the search must occur three times, as in the rules.

### Protocol

- **`bestmove 0000`** is the answer when there is no legal move.
- **A bare `go`** has no limit, so it is treated as `go infinite`.
- **Closing the input without `quit`** lets a limited search finish before the program exits, which makes `"go depth 12" | chess_engine` work. An infinite search is stopped.
- **`perft` cannot be interrupted.** It runs on the input thread and blocks other commands until it is done.
- **`quit` ends everything at once**, including a running `bench`. To see its result from a script, leave `quit` out: the program ends by itself when the input does.
- **`go searchmoves`, `go mate` and pondering are not supported.** They are not advertised and are ignored.

### Strength

- **Very short clocks waste time on purpose.** Below about 60 ms, half of the clock is reserve. See [Time management](Elo-Log.md#time-management).
- **Queen against rook may not always be won.** This ending is hard without tablebases. The current version converted 20 of 20 random positions within the fifty-move limit at 20,000 positions per move (about 10 ms), earlier ones only 31 of 40 and 12 of 20.
- **Quiescence search does not look at checks.** It follows captures and promotions only, as specified. The main search never hands it a king in check, because the check extension adds a ply first. A capture inside quiescence can still give check, and is then scored as if it did not.

### Building

- The attack tables are computed by the compiler, which trips the `long_running_const_eval` lint. `main.rs` allows it.
