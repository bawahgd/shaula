---
title: Architecture
tags:
  - chess-engine
  - architecture
updated: 2026-12-29
---

# Architecture

Shaula is a UCI chess engine in stable Rust with no external crates and no `unsafe` (`#![forbid(unsafe_code)]` in `main.rs`).

Related: [Roadmap](Roadmap.md) · [Elo Log](Elo-Log.md) · [Bugs and Quirks](Bugs-and-Quirks.md)

## Modules

| File | Responsibility |
| --- | --- |
| `types.rs` | Colours, pieces, squares, 16-bit moves, score constants |
| `bitboard.rs` | Bit tricks, attack tables, magic bitboards |
| `board.rs` | Position, copy-make updates, Zobrist keys, FEN |
| `movegen.rs` | Legal move generation, check detection, perft |
| `nnue.rs`, `shaula.net` | Evaluation by a neural network, and its weights |
| `eval.rs` | Endgame knowledge the network lacks, static exchange evaluation (SEE) |
| `tt.rs` | Transposition table |
| `search.rs` | Time budget, move ordering, search |
| `uci.rs` | Protocol, search thread, `bench` |
| `tests/uci.rs` | End-to-end tests that drive the real executable over pipes |

```mermaid
graph LR
    GUI <-->|stdin, stdout| uci
    uci -->|go, on a second thread| search
    search --> tt
    search --> movegen
    search --> nnue
    search --> eval
    nnue --> eval
    movegen --> board
    eval --> board
    board --> bitboard
```

## Board

- **Bitboards plus mailbox.** Six piece-type boards, two colour boards, and a 64-entry array for "what stands here?" lookups.
- **Copy-make.** `make_move(&self, m) -> Board` copies the board and updates the copy. There is no unmake, so there is no undo bug to have.
- **Incremental fields.** Zobrist key, pawn key and the set of checking pieces are updated by each move. A test rebuilds all of them from scratch across four move trees and compares.
- **En passant square** is stored only when a legal capture exists. Two positions with the same legal moves therefore always share a key, which threefold detection depends on.

## Move generation

Moves are strictly legal when generated. Pins and checks are computed once per position:

1. Pinned pieces may only move along the line through their king.
2. In single check, other pieces must land on the checker or between it and the king.
3. In double check only the king moves.
4. En passant is tested by looking at the resulting occupancy, because it removes two pawns from one line at once.

The generator has a *noisy* half (captures, promotions) and a *quiet* half, so the search can skip the second one.

### Magic bitboards

Attack tables are built by `const fn` at compile time and stored in the binary (about 860 KB). Lookups need no lazy initialisation. The magic factors came from a random search, and a test checks every blocker subset of every square against plain ray walking.

## Evaluation

Since 2026-12-24 a small neural network (NNUE) judges positions. The first one replaced the hand-made evaluation of the original specification and was about 170 Elo stronger. The second, twice as big, followed on 2026-12-25 and added about 70 more. The third, from 2026-12-27, learned from more games, has output weights that depend on the number of pieces, and added about 50, see [Neural network](Elo-Log.md#neural-network).

- **Inputs:** 768, one for each combination of own or enemy, piece and square.
- **Hidden layer:** 256 neurons, computed twice with the same weights, once from each side's view. The board is mirrored so that the viewer's king is always on files a to d.
- **Output:** one number. Each hidden value is limited to the range 0 to 1 and squared before it is weighted. There are eight sets of output weights, chosen by the number of pieces on the board, so that a full board and a bare ending can be judged differently.
- **Arithmetic:** 16-bit integers. Weights are limited in size so that nothing can overflow, and a test checks this.
- **Updates:** a move changes only a few inputs, so the hidden layer is derived from the previous position in the search. It starts from whichever is closest: the last position at the same depth, the one before it, or an empty board.

The network learned from ordinary games, so `eval.rs` adds what it cannot know:

| Addition | Purpose |
| --- | --- |
| Mating drive | Push a hopelessly outgunned king to the edge |
| Drawish endings | Scale the score down when the material cannot win |
| Decided endings without pawns | When one side is far ahead or the other has only its king, count the pieces instead of asking the network |

The version with the hand-made evaluation (tapered PeSTO tables, pawn structure, mobility, king safety and threats) is not part of this repository. [Evaluation](Elo-Log.md#evaluation) describes how its weights were found.

## Transposition table

- 16 bytes per entry, four entries per 64-byte bucket, so a lookup touches one cache line.
- An entry holds the full 64-bit key, best move, score, static evaluation, depth, bound type and age.
- Replacement removes empty entries first, then shallow results from old searches.
- Mate scores are stored as "mate in N from here" and converted to the current ply when read.
- Any size from 1 to 1024 MB works, not only powers of two. If the system cannot provide the memory, the size is halved until it can.

## Search

Iterative deepening with aspiration windows around a fail-soft principal variation search.

### Move ordering

1. Hash move
2. Winning and equal captures, by MVV-LVA (SEE decides whether a capture loses)
3. Two killer moves per ply
4. Quiet moves by history: how often the move worked before, alone and as a reply to the last two moves. The first of these is kept separately by whether the move leaves an attacked square and whether it enters one, because fleeing and walking into danger are different things
5. Losing captures

Quiet moves are generated only when the search gets that far, and SEE runs only for captures that are actually reached.

### Selectivity

| Technique | What it does | In the original specification |
| --- | --- | --- |
| Check extension | One ply more when in check | yes |
| Null move pruning | Off in check and with only pawns left | yes |
| Late move reductions | Quiet moves, adjusted by history and by whether a refutation is expected | yes |
| Correcting a reduction | After a reduced move, one ply more if the evaluation says it cost its side nothing, one less if it cost a lot | added |
| Reduction of late losing captures | One or two plies | added |
| Quiescence search | Captures and promotions, stand-pat, delta pruning | yes |
| Reverse futility pruning | Stop when far above beta near the leaves | added |
| Futility, late move and history pruning | Skip hopeless quiet moves near the leaves, never checks | added |
| SEE pruning | Skip moves that lose too much material | added |
| Internal iterative reduction | Search less deeply without a hash move | added |
| Singular extension | One ply more when only one move holds | added |
| ProbCut | Stop when a capture beats beta by a margin in a shallow search | added |
| Correction history | Learns how wrong the evaluation tends to be, by pawn structure and by the pieces of each side | added |

### Draws

- Fifty-move rule, with checkmate on the last ply still counting as mate.
- Repetition: one repeat inside the search is enough, positions from before the search need three occurrences.
- Material that cannot mate.

### Time management

- **Soft limit:** the share of the clock planned for this move. No new iteration starts after it. It grows when the best move keeps changing and shrinks once the choice is settled.
- **Hard limit:** at most four shares and never more than half the clock (three quarters on the last move before a time control). The running iteration is abandoned.
- The clock is read every 2048 nodes, which is about once per millisecond.
- Up to 30 ms are kept in reserve for the operating system and the GUI.

## UCI and threads

The main thread reads commands, a second thread searches. `stop`, `isready` and `quit` are therefore answered at once. The `Searcher` *moves* into the search thread and comes back when it ends, so there is no shared state besides one atomic stop flag.

Commands beyond the original specification:

| Command | Purpose |
| --- | --- |
| `go nodes <n>` | Search a fixed number of positions |
| `go perft <n>` | Same as `perft <n>` |
| `bench [depth]` | Fixed set of searches. The node total changes only if search or evaluation change. |
| `d` | Show the board |
| `eval` | Show the static evaluation |

## Building and testing

```powershell
cargo build --release
cargo test --release
```

> [!NOTE]
> **Needs a processor from about 2015 or later**
>
> `.cargo/config.toml` allows the instruction set `x86-64-v3`, which makes the network about a quarter faster. Remove that file to build for older processors.

## Neural network training

The folder `training` holds a separate program that shares the engine's source files.

| Command | Purpose |
| --- | --- |
| `start-training-games.cmd` | Plays the engine against itself and stores quiet positions with score and result. Can be stopped and started at any time. |
| `run-when-idle.ps1` | Runs the training games at low priority. Freezes them while other programs use 10 % of the processor or more (average of about 20 s) and continues once they stay below 6 % for a minute. Windows services do not count. |
| `training train` | Learns a network from the stored positions |
| `training info` | Counts and describes the stored positions |

- **Data:** 28 bytes per position, one folder per generation of the engine.
	- First round: 30 million, played with the hand-made evaluation. The first network learned from these.
	- Second round: 37 million, played with the first network. The second network learned from both rounds.
	- Third round: 30 million, played with the second network. The third network learned from all three.
	- Fourth round: 38 million, played with the third network. The current, fourth network learned from all four.
- **Where the games go:** `training/data`, or the folder set as `GAMES` in a file `training/local.cmd`.
- **Target:** 75 % the engine's own score after 5,000 positions, 25 % the result of the game.
- **Learning:** 15 rounds take about 17 minutes for the current size and 134 million positions, which need 3.8 GB of memory. `also=<folder>;<folder>` adds older games to learn from, while the error is measured on the newest only. The round with the smallest error on unseen positions is saved.
- **A new network** goes to `src/shaula.net`. The size of the hidden layer and the number of output sets are set in both `nnue.rs` and `train.rs`.
