---
title: Elo Log
tags:
  - chess-engine
  - testing
updated: 2026-12-29
---

# Elo Log

Every strength measurement, including the ones that did not work out. Ideas come from [Roadmap](Roadmap.md), the design is in [Architecture](Architecture.md).

> [!WARNING]
> **Two kinds of numbers**
>
> Only the section [Rating](#rating) compares the engine with a rated opponent. Everything after it is self-play between two builds of this engine: it shows whether a change helped, not where the engine stands. Self-play also tends to exaggerate, against other engines the same change usually gains less.

## Rating

**Best estimate: about 3480 on the CCRL Blitz scale** for the current version, with the [fourth network](#fourth-network) (2026-12-29). The version with the [second network](#second-network) was at about 3410, from 2,000 games against two rated engines on 2026-12-25. The current version did about 70 Elo better in the same 500 games against Leorik 3.2 ([Leorik 3.2, with the fourth network](#leorik-32-with-the-fourth-network)). It has not played Monolith again, so 3480 assumes a similar gain there. Leorik alone suggests 3440. The version with the [third network](#third-network) was at about 3450 by the same method.

| Opponent | CCRL Blitz | Games | Wins | Draws | Losses | Score | Elo difference | Suggests |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Monolith 3 | 3259 ± 15 | 1000 | 642 | 256 | 102 | 77.0 % | +210 [+191, +230] | 3469 |
| Leorik 3.2 | 3489 ± 11 | 1000 | 168 | 322 | 510 | 32.9 % | −124 [−141, −107] | 3365 |
| Leorik 3.2, third network | 3489 ± 11 | 500 | 98 | 193 | 209 | 38.9 % | −78 [−100, −57] | 3411 |
| Leorik 3.2, fourth network (current) | 3489 ± 11 | 500 | 112 | 206 | 182 | 43.0 % | **−49 [−71, −27]** | 3440 |

The first two results, both by the version with the second network, are about 100 points apart, more than chance explains, so the true value depends on the opponents and could well be 50 points higher or lower. 3410 is the rating that fits those two scores best. The games were faster (10 s + 0.1 s) than those of the list (2 min + 1 s), so this is not an official rating.

### Against Monolith 3

| Time control | Games | Wins | Draws | Losses | Score | Elo difference |
| --- | --- | --- | --- | --- | --- | --- |
| 10 s + 0.1 s | 1000 | 642 | 256 | 102 | 77.0 % | **+210 [+191, +230]** |

- **Monolith 3:** 3259 ± 15 in the CCRL Blitz list of 2026-12-22 (2 min + 1 s, 1283 games).
- **Conditions:** cutechess-cli, one thread and 64 MB hash each, four games at a time, 500 openings each played with both colours, clear games adjudicated when both engines agreed. No loss on time, no crash, no interruption.
- **Colours:** 77.2 % with White, 76.8 % with Black.
- **Games:** `Shaula vs Monolith 3.pgn` in `rating-games.zip` with the release.
- **Limits:** a rating list averages over many opponents, and the difference can change with more thinking time.
- **Before that:** ten games in Cute Chess at 5 minutes per game gave 8 wins, 2 draws and 0 losses, with hardly any variety in the openings.

### Against Leorik 3.2

Same conditions and openings as against Monolith: 1,000 games at 10 s + 0.1 s, 168 wins, 322 draws, 510 losses, **−124 [−141, −107]**. No loss on time, no crash, no interruption.

- **Leorik 3.2:** 3489 ± 11 in the CCRL Blitz list of 2026-12-22 (2317 games). The program calls itself 3.2.1.
- **Depth:** Leorik reported 18.7 plies on average, this engine 16.5. Engines count depth differently, so this is only a hint.
- **Network:** Leorik uses 640 neurons with 5 king and 8 piece-count buckets, trained on over 6 billion positions. This engine has 256 neurons without buckets, trained on 66 million.
- **Games:** `Shaula vs Leorik 3.2.pgn` in `rating-games.zip` with the release.

### Leorik 3.2 again, with the third network

500 games on 2026-12-27 under the same conditions: 98 wins, 193 draws, 209 losses, **−78 [−100, −57]**. No loss on time, no crash, no interruption.

- **Gain since the last match:** about 45 ± 28 Elo. Compared only with the same 500 games of the last match (same openings and colours), it is about 36 [+4, +68]. In self-play the same changes gave about 60.
- **Length:** planned for 1,000 games, shortened to 500 after 487 games were known. The first 500 count, and the unfinished games after them were dropped.
- **Colours:** 41.4 % with White, 36.4 % with Black.
- **Games:** `Shaula (third network) vs Leorik 3.2.pgn` in `rating-games.zip` with the release.

### Leorik 3.2, with the fourth network

500 games on 2026-12-29 under the same conditions: 112 wins, 206 draws, 182 losses, **−49 [−71, −27]**. No loss on time, no crash, no interruption.

- **Same 500 games with each version** (same openings and colours): second network −115, third −78, fourth −49.
- **Gain over the third network:** about 30 [−1, +61], so this match alone does not quite prove it. The 1,000 games in self-play gave +20 [+5, +34].
- **Gain over the second network:** about 70 [+35, +102].
- **Colours:** 44.4 % with White, 41.6 % with Black.
- **Games:** `Shaula (fourth network) vs Leorik 3.2.pgn` in `rating-games.zip` with the release.

### Against Stockfish with limited strength

**About 3170 ± 80** at 2 minutes plus 1 second per move, measured on 2026-12-25 against Stockfish 19 with limited strength (`UCI_LimitStrength`, `UCI_Elo`). This is the version with the [second neural network](#second-network).

| Stockfish level | Time control | Games | Wins | Draws | Losses | Points |
| --- | --- | --- | --- | --- | --- | --- |
| 3000 | 120 s + 1 s | 28 | 16 | 7 | 5 | 19.5 of 28 |
| 3190 | 120 s + 1 s | 28 | 10 | 8 | 10 | 14 of 28 |

- No game was lost on time and nothing interrupted the run. Openings and settings were the same as for the version before.
- The gain of about 75 points agrees with the +72 from self-play, but the margins of the two ratings overlap, so the rating games alone do not prove it.
- 3190 is the highest level Stockfish offers and this version is level with it. The next one needs other rated opponents.
- This is about 240 points below the estimate from rated engines. The cause is not known. A limited Stockfish plays deliberate mistakes instead of like a normal engine of that strength, so its scale may not match the CCRL list. Ratings measured this way are only comparable with each other.

### With the first neural network

**About 3095 ± 80**, measured the same way on 2026-12-24.

| Stockfish level | Time control | Games | Wins | Draws | Losses | Points |
| --- | --- | --- | --- | --- | --- | --- |
| 2800 | 5 s + 0.05 s | 12 | 9 | 0 | 3 | 9 of 12 |
| 3000 | 5 s + 0.05 s | 12 | 5 | 2 | 5 | 6 of 12 |
| 3190 | 5 s + 0.05 s | 12 | 1 | 2 | 9 | 2 of 12 |
| 3000 | 120 s + 1 s | 28 | 15 | 5 | 8 | 17.5 of 28 |
| 3190 | 120 s + 1 s | 28 | 3 | 15 | 10 | 10.5 of 28 |

The quick games give about 2970 ± 110. No game was lost on time.

### Before the neural network

**About 2960 ± 90**, measured the same way on 2026-12-22.

| Stockfish level | Time control | Games | Wins | Draws | Losses | Points |
| --- | --- | --- | --- | --- | --- | --- |
| 2400 | 5 s + 0.05 s | 8 | 7 | 0 | 1 | 7 of 8 |
| 2600 | 5 s + 0.05 s | 8 | 6 | 0 | 2 | 6 of 8 |
| 2800 | 5 s + 0.05 s | 8 | 3 | 2 | 3 | 4 of 8 |
| 3000 | 5 s + 0.05 s | 8 | 0 | 2 | 6 | 1 of 8 |
| 2800 | 120 s + 1 s | 25 | 20 | 1 | 4 | 20.5 of 25 |
| 3000 | 120 s + 1 s | 24 | 6 | 4 | 14 | 8 of 24 |

- **Quick games:** about 2760 ± 120. A limited Stockfish picks its move at a fixed shallow depth, so extra time helps this engine much more than its opponent.
- **Scale:** Stockfish's levels are calibrated at 120 s + 1 s and tied to the CCRL list of engine ratings. The calibration is approximate, and human ratings (FIDE, Lichess, Chess.com) are a different scale.
- **Conditions:** one thread, 64 MB hash (16 MB in the quick games), four games at a time.

> [!NOTE]
> **Seven games left out**
>
> 56 long games were played. The run was interrupted twice while the clocks kept going, and seven games were lost on time that way, four by this engine and three by Stockfish. Counting them would give 2947 instead of 2960.

### Against full-strength Stockfish 19

| Time control | Valid games | Wins | Draws | Losses |
| --- | --- | --- | --- | --- |
| 1 s + 0.01 s | 50 | 0 | 1 | 49 |
| 15 min + 10 s, stopped early | 3 | 0 | 1 | 2 |

Four more long games do not count: the run was interrupted and they were lost on time. One of them was scored as a win for this engine, although Stockfish was clearly ahead.

## How it is measured

- Paired games: each opening is played twice with colours swapped.
- Openings: 8 or 9 random plies, kept only if the engine scores them within ±0.70.
- *Fixed nodes* gives both sides the same number of positions per move, so results do not depend on machine load. *Clock* tests include speed.
- The range in brackets is the 95 % confidence interval.

## Milestones

| Step | Compared with | Conditions | Games | Elo |
| --- | --- | --- | --- | --- |
| Search features | baseline | 0.4 s + 4 ms | 86 | +263 [+193, +358] |
| Fitted evaluation with new terms | previous step | 10,000 nodes | 400 | +197 [+165, +231] |
| Fitted evaluation with new terms | previous step | 1 s + 10 ms | 120 | +111 [+65, +160] |
| Endgame knowledge | previous step | 10,000 nodes | 1,000 | +10 [+3, +18] |
| Second fit with twice the games | previous step | 10,000 nodes | 1,000 | +48 [+30, +65] |
| Search refinements | previous step | 20,000 nodes | 2,000 | +13 [+1, +24] |
| **Finished engine** | **baseline** | 1 s + 10 ms | 120 | **+497 [+396, +719]** |
| ProbCut and wider correction history | finished engine | 20,000 nodes | 1,000 | +21 [+4, +37] |
| **Neural network** | previous step | 2 s + 20 ms | 250 | **+171 [+137, +209]** |
| **Second network, twice as big** | previous step | 2 s + 20 ms | 400 | **+72 [+45, +100]** |
| Attacked pieces in the history, corrected reductions | previous step | 2 s + 20 ms | 3,000 | +10 [+2, +18] |
| **Third network, output weights by piece count** | previous step | 2 s + 20 ms | 1,000 | **+52 [+38, +67]** |
| **Fourth network, more games** | previous step | 2 s + 20 ms | 1,000 | **+20 [+5, +34]** |

- **Baseline:** exactly the features in the original specification.
- **Fitted evaluation:** gains less on the clock than at equal nodes because it is about 20 % slower.
- **Endgame knowledge:** driving the king to the edge, and recognising endings that cannot be won.
- **Second fit:** the first fit used games of the old, weaker engine. The second added as many games of the improved one, which also made a few more terms worthwhile.
- **Finished engine:** 110 wins, 7 draws, 3 losses. With a result this lopsided the exact number means little.

## Search features

Fixed 10,000 nodes per move unless noted.

| Change | Compared with | Games | Elo |
| --- | --- | --- | --- |
| Reverse futility pruning | baseline | 300 | −43 [−77, −10] |
| + late move and futility pruning | previous row | 300 | +43 [+10, +77] |
| + SEE pruning | previous row | 180 | +140 [+95, +191] |
| + internal iterative reduction | previous row | 120 | +6 [−45, +57] |
| + LMR by history, killers, improving | previous row | 120 | +26 [−23, +77] |
| + continuation history | previous row | 300 | +6 [−25, +37] |
| All seven features | first three | 300 | +53 [+19, +87] |
| All seven features | the same without reverse futility | 258 | +88 [+54, +124] |
| Quiet checks exempt from pruning | all seven | 440 | +27 [+1, +54] |
| Correction history | previous row | 940 | +12 [−6, +30] |
| Singular extensions, 40,000 nodes | previous row | 140 | +17 [−22, +57] |
| Refinements (see below), 20,000 nodes | previous row, older evaluation | 1,000 | +17 [+1, +34] |
| The same, other openings | previous row, final evaluation | 1,000 | +8 [−9, +25] |
| Correction history by remaining pieces too, 20,000 nodes | finished engine | 1,000 | +29 [+13, +45] |
| ProbCut, 20,000 nodes | finished engine | 1,000 | +10 [−6, +26] |
| The same, other openings | without it, in a set with two others | 1,000 | +7 [−9, +22] |

*Refinements* are four small changes tested together: reduce more where a refutation is expected, reduce more when the hash move is a capture, reduce losing captures, and skip quiet moves with a very poor history.

> [!NOTE]
> **Why reverse futility pruning stayed**
>
> Alone it lost, in the finished set it is worth +88. Features interact, so the decisive test is removing one from the full set, not adding one to a bare engine.

> [!NOTE]
> **Kept without firm proof**
>
> The intervals of correction history and singular extensions include zero, and the refinements are only just clear of it when both runs are pooled. All are standard in strong engines, so they stayed. Proving gains this small takes many thousands of games.

### More search techniques

Ten ideas on 2026-12-26, tested one at a time against the version with the second network. Fixed 20,000 nodes per move.

| Change | Compared with | Games | Elo |
| --- | --- | --- | --- |
| **History of quiet moves by attacked squares** | second network | 1,000 | **+29 [+13, +45]** |
| **Correcting a reduction by the evaluation after it** | with and without the row above | 4,000 | **+10 [+2, +17]** |
| Both together, on the clock (2 s + 20 ms) | second network | 3,000 | **+10 [+2, +18]** |

- **Smaller on the clock:** the sum of the two single results suggested more. The best of ten is partly lucky, and longer searches may need the help less.
- **Speed:** no clear difference in `bench`. In the last 2,000 games the new version searched about 3 % fewer positions per second.
- **How the decision was made:** the first 1,000 games on the clock gave +10 [−4, +25], so 2,000 more were added and all were counted together. Adding games after looking makes the interval slightly too optimistic.
- **Disturbance:** another program was busy during the first 1,000 games. Seven were lost on time, three by the new version and four by the old one. None in the other 2,000.
- **Endgames:** won endings are still won. Bishop and knight against the bare king worked in 16 of 20 positions, 18 before, which is within chance.

The eight others are under [Tried and dropped](#tried-and-dropped).

## Time management

| Change | Conditions | Games | Elo |
| --- | --- | --- | --- |
| Soft limit adapts to how settled the best move is | 0.5 s + 5 ms | 220 | +10 [−24, +43] |
| The same with a larger safety reserve | 1 s + 10 ms | 120 | +41 [−1, +83] |
| Larger safety reserve alone | 0.1 s + 1 ms | 300 | −108 [−147, −71] |

> [!NOTE]
> **Safety has a price at absurd speeds**
>
> With 0.1 s for a whole game the reserve costs a lot, because half the clock stays unused. It was adopted anyway after one loss on time, see [One game lost on time](Bugs-and-Quirks.md#one-game-lost-on-time). The reserve never exceeds 30 ms, so it matters less the longer the clock is.

## Evaluation

Weights are fitted so that the evaluation predicts the outcome of self-play games: 14,000 games, 947,000 quiet positions. The error is the mean squared difference between prediction and outcome, in millionths. Lower is better.

| Evaluation | Error |
| --- | --- |
| PeSTO tables alone | 36,099 |
| Plus the terms in the original specification, hand-picked weights | 35,060 |
| All terms, fitted | 32,376 |

How much the error grows when one term is left out and the rest is fitted again:

| Left out | Error increase |
| --- | --- |
| Mobility | 478 ± 22 |
| Tempo | 438 ± 7 |
| Passed pawns: king distances | 355 ± 37 |
| Pieces attacked by a cheaper piece | 275 ± 15 |
| Passed pawns: rank | 274 ± 42 |
| Undefended pieces under attack | 252 ± 3 |
| Safe checks | 170 ± 21 |
| Pawn shield | 142 ± 26 |
| Rooks on open and semi-open files | 97 ± 16 |
| King pressure | 91 ± 26 |
| Bishop pair | 81 ± 23 |
| Supported and side-by-side pawns | 78 ± 29 |
| Pawn moves that threaten a piece | 51 ± 7 |
| Passed pawns: free path | 44 ± 11 |
| Doubled pawns | 43 ± 12 |
| Isolated pawns | 38 ± 24 |

The fitted error and all increases come from five-fold cross-validation: they are measured on games the fit had not seen.

> [!TIP]
> **More games change the answer**
>
> With 7,000 games, mobility tables and supported pawns looked useless. With 14,000 games both clearly helped. A "no" from little data is not final.

## Neural network

Trained on 30 million positions from self-play. Three variants learned either the whole evaluation or only a correction to what was already there. The opponent is the previous version. In all rows but the last, both sides were built for the same newer processors.

| Network | Conditions | Games | Elo |
| --- | --- | --- | --- |
| Added to the whole evaluation | 10,000 nodes | 300 | +230 [+193, +273] |
| Alone | 10,000 nodes | 300 | +210 [+174, +250] |
| Added to the piece-square tables | 10,000 nodes | 300 | +171 [+137, +209] |
| Added to the whole evaluation | 1 s + 10 ms | 200 | +162 [+121, +208] |
| Alone | 1 s + 10 ms | 200 | +184 [+141, +234] |
| Added to the whole evaluation, against alone | 1 s + 10 ms | 200 | +5 [−33, +43] |
| **Alone, as installed** | 2 s + 20 ms | 250 | **+171 [+137, +209]** |

- **Bare king endings** were repaired after these games, see [The network forgot how to mate with two bishops](Bugs-and-Quirks.md#the-network-forgot-how-to-mate-with-two-bishops). In 300 more games at 10,000 nodes this changed nothing: 0 [−3, +3].
- **Choice:** on the clock the first two are equally strong. The network alone is faster and simpler, so it was adopted.
- **Error on unseen positions:** 0.0067, against 0.0093 for the hand-made evaluation.
- **Speed:** about 2.0 million positions per second, as fast as the previous version. Newer processor instructions make up for the extra work.

### Second network

Five networks, trained on 2026-12-25. *New* games are 37 million positions played with the first network, *old* ones the 30 million from before. The error is measured on new positions that no network has learned from. There the first network has 0.00906.

| Neurons | Learned from | Error | Speed |
| --- | --- | --- | --- |
| 128 | new | 0.00788 | same |
| 128 | new and old | 0.00795 | same |
| 256 | new | 0.00775 | −12 % |
| **256** | **new and old** | **0.00769** | −12 % |
| 512 | new and old | 0.00772 | −32 % |

The opponent is the version with the first network.

| Neurons | Learned from | Conditions | Games | Elo |
| --- | --- | --- | --- | --- |
| 128 | new | 1 s + 10 ms | 300 | +12 [−19, +43] |
| 256 | new | 1 s + 10 ms | 300 | +20 [−11, +50] |
| 256 | new and old | 1 s + 10 ms | 300 | +58 [+28, +90] |
| 512 | new and old | 1 s + 10 ms | 300 | +8 [−23, +39] |
| **256, as installed** | **new and old** | 2 s + 20 ms | 400 | **+72 [+45, +100]** |

- **Last row:** 177 wins, 128 draws, 95 losses on openings that were not used to pick the network. It includes the new ending rule, see [Bigger networks could not win with two rooks against one](Bugs-and-Quirks.md#bigger-networks-could-not-win-with-two-rooks-against-one).
- **512 neurons** judge no better with this much data and cost a third of the speed. They may pay off with more games.
- **Not measured:** 128 neurons with new and old games on the clock, and the variants at equal nodes. Those games were played, but the scores were not saved.

### Third network

Three networks, trained on 2026-12-27 on all 97 million positions: the 67 million from before and 30 million new ones, played with the second network. With 8 *output sets* the network has separate output weights for eight ranges of the number of pieces left. The error is measured on new positions that no network has learned from. There the second network has 0.00881.

| Neurons | Output sets | Error | Speed |
| --- | --- | --- | --- |
| 256 | 1 | 0.00832 | same |
| **256** | **8** | **0.00821** | same |
| 512 | 8 | 0.00809 | −20 % |

The opponent is the previous version unless noted.

| Neurons | Output sets | Conditions | Games | Elo |
| --- | --- | --- | --- | --- |
| 256 | 1 | 1 s + 10 ms | 400 | +42 [+16, +68] |
| 256 | 8 | 1 s + 10 ms | 400 | +34 [+10, +58] |
| 512 | 8 | 1 s + 10 ms | 400 | +6 [−20, +33] |
| 256 | 8 against 1 | 1 s + 10 ms | 1,000 | +18 [+3, +34] |
| **256, as installed** | **8** | 2 s + 20 ms | 1,000 | **+52 [+38, +67]** |

- **Last row:** 391 wins, 368 draws, 241 losses on openings that were not used to pick the network. No loss on time.
- **512 neurons** judge best, but still lose that advantage through their lower speed.
- **Endings:** all won endings tested are won in 20 of 20 games, except bishop and knight with 16 of 20, the same as the previous version.
- **Shallow mates:** the two networks that were not installed need depth 8 instead of 6 for one mate in two in the unit tests. The installed one passes them unchanged.

### Fourth network

Trained on 2026-12-29. Same shape as the third network (256 neurons, 8 output sets), with 38 million new positions played with the third network. The question was whether the oldest games still help. The error is measured on new positions, where the third network has 0.00895.

| Learned from | Positions | Error | 400 games at 1 s + 10 ms |
| --- | --- | --- | --- |
| **All four rounds** | 134 million | 0.00852 | **+35 [+9, +61]** |
| Rounds 2 to 4 | 104 million | 0.00830 | −11 [−37, +14] |
| Rounds 3 and 4 | 67 million | 0.00833 | −45 [−71, −20] |

**Deciding match of the first one, as installed:** 1,000 games at 2 s + 20 ms on other openings, 317 wins, 423 draws, 260 losses, **+20 [+5, +34]**.

- **The error on unseen positions misleads here.** The network with the largest error plays best. The unseen positions all come from the newest round, so networks trained mostly on that round look better than they are. Only compare errors of networks that learned from the same games.
- **Losses on time:** another program disturbed two of the short matches. 6 of 400 games were lost on time in the match of rounds 3 and 4, 7 of 400 in that of all rounds (4 by the new network, 3 by the old), and 3 of 1,000 in the deciding match.
- **Endings:** same as before, 20 of 20 everywhere except bishop and knight with 16 of 20.
- **Unit test changed:** a mate in two by a queen sacrifice is now found at depth 8 (about 3 ms) instead of 6. The test for forced mates therefore searches 8 plies instead of 6.
- **Not finished:** 384 neurons on all rounds, stopped after 11 of 15 rounds for lack of disk space. It had 0.00844, against 0.00855 for 256 neurons at that point.

### Practice runs

Networks trained on only 1.1 million positions from the tuning games, to test the tools. None was used. The opponent is the version before the network unless noted.

| Network | Conditions | Games | Elo |
| --- | --- | --- | --- |
| Alone | 10,000 nodes | 300 | −248 [−297, −207] |
| Added to the piece-square tables | 10,000 nodes | 400 | −197 [−237, −161] |
| Added to the whole evaluation | 10,000 nodes | 400 | −46 [−75, −18] |
| Added to the whole evaluation | 1 s + 10 ms | 200 | −200 [−246, −160] |
| Alone, 0.56 against 0.28 million positions | 10,000 nodes | 300 | +59 [+24, +94] |
| Alone, 1.13 against 0.56 million positions | 10,000 nodes | 300 | +77 [+42, +113] |

More data helps a lot, so the real attempt needs tens of millions of positions.

## Tried and dropped

| Idea | Result |
| --- | --- |
| Prefetching hash table entries | Within noise (2.9–3.1 Mnps either way). Would have needed `unsafe`. |
| Outposts, bad bishops, backward pawns, blocked or protected passed pawns, pawn storms | No better predictions with 7,000 games. Not repeated with 14,000. |
| Separate weights by piece type for attacks by a cheaper piece | Seven weights predict no better than one |
| Separate weights by piece type for king pressure | Ten weights predict worse than one |
| Pawn shield as a count of pawns | Fitted to exactly zero next to the penalty for files without pawns |
| Adjusting the PeSTO material values | Within noise once mobility has its tables |
| Razoring | −19 [−36, −3] in 1,000 games |
| Futility pruning of captures | +14 [−1, +28] alone, then −7 [−22, +9] in the set |
| History for captures | −9 [−24, +7] in 1,000 games, tried with one weight only |
| Double extensions | −3 [−20, +14] in 1,000 games. May need longer searches to pay off. |
| Adjusting the depth of the second search after a reduction | −5 [−22, +11] in 1,000 games |
| Rewarding hash moves that cut off at once | +1 [−15, +17] in 1,000 games |
| Rewarding the opponent's last quiet move when nothing works against it | +6 [−11, +22] alone, then −9 [−25, +7] with attacked squares |
| Reductions in fractions of a ply | 0 [−16, +16] in 1,000 games |
| Searching less deeply again after a score above the aspiration window | −1 [−17, +15] in 1,000 games |
| Reducing less where the position was once on the main line | −6 [−21, +9] in 1,000 games |
| Continuation history by the move four plies earlier | −9 [−25, +7] in 1,000 games, tried with half weight only |
| Correction history by the last two moves | −11 [−28, +6] in 1,000 games |
| Moving scores above beta halfway towards it | −12 [−27, +4] in 1,000 games |
| Reducing more where many neighbouring moves were refuted | −14 [−30, +2] in 1,000 games |
