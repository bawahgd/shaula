---
title: Roadmap
tags:
  - chess-engine
  - roadmap
updated: 2026-12-29
---

# Roadmap

Target: 2200–2500+ Elo. Design in [Architecture](Architecture.md), measurements in [Elo Log](Elo-Log.md), defects in [Bugs and Quirks](Bugs-and-Quirks.md).

## Milestone 1: Rules

- [x] Types, bitboards, magic attack tables
- [x] Board with copy-make and incremental Zobrist keys
- [x] Legal move generation
- [x] Perft: start position to depth 5, Kiwipete to depth 4, four extra positions
- [x] FEN parsing that rejects bad input instead of panicking

## Milestone 2: Playing engine

- [x] Tapered evaluation with PeSTO tables and positional terms
- [x] Static exchange evaluation
- [x] Transposition table
- [x] Iterative deepening, aspiration windows, PVS
- [x] Quiescence search
- [x] Move ordering
- [x] Null move pruning, late move reductions, check extensions
- [x] Time management
- [x] UCI protocol, `perft` and `bench` commands
- [x] End-to-end tests against the real executable

## Milestone 3: Strength

- [x] Self-play test setup
- [x] Forward pruning: reverse futility, futility, late move, SEE
- [x] Continuation history
- [x] Correction history and singular extensions
- [x] Time management that reacts to how settled the best move is
- [x] Evaluation weights fitted to self-play games
- [x] New evaluation terms: mobility, king pressure, threats, king distance to passed pawns
- [x] Endgame knowledge: mating the bare king, recognising drawn endings
- [x] Search refinements: stronger reductions where a refutation is expected, history pruning
- [x] Target rating confirmed: about 2960 ± 90 against Stockfish with limited strength, see [Rating](Elo-Log.md#rating)
- [x] More search techniques: eight tried, ProbCut and a wider correction history kept, see [Tried and dropped](Elo-Log.md#tried-and-dropped)
- [x] Neural network evaluation (NNUE), trained on 30 million positions from self-play: about +170 in self-play, see [Neural network](Elo-Log.md#neural-network). Rating then about 3095 ± 80
- [x] Second network, twice as big, trained on 66 million positions: about +72 in self-play, see [Second network](Elo-Log.md#second-network). Rating then about 3170 ± 80 against Stockfish's limited levels
- [x] Ten more search techniques: two kept, together about +10 on the clock, see [More search techniques](Elo-Log.md#more-search-techniques)
- [x] Third network, trained on 97 million positions, with output weights that depend on the number of pieces: about +52 in self-play, see [Third network](Elo-Log.md#third-network)
- [x] Fourth network, trained on 134 million positions: about +20 in self-play, see [Fourth network](Elo-Log.md#fourth-network)

## Release 1.0

- [x] Rating estimated from matches against Monolith 3 and Leorik 3.2: about 3480 on the CCRL Blitz scale, see [Rating](Elo-Log.md#rating)
- [x] One program for processors since about 2015 (`x86-64-v3`) and one for older ones (`x86-64`), both with the runtime built in
- [x] Published as open source under the MIT licence
