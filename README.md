# Shaula

Shaula is a free, open source chess engine for Windows, written in Rust. It is named after a
star in the tail of Scorpius, the scorpion.

> **Made with Claude:** the code was written with the help of
> [Claude](https://claude.com), an AI model by Anthropic.

It has no window of its own. You use it inside a chess program that supports the
UCI protocol, such as [Cute Chess](https://cutechess.com).

## Strength

About **3480** on the scale of the CCRL Blitz list. This is the author's own
estimate from matches against rated engines at 10 seconds plus 0.1 per move, with
one thread each. It is not an official rating and could be 50 points off either
way. In the latest match, Shaula scored 43 % in 500 games against Leorik 3.2
(3489 on that list).

## Download

| File | For |
| --- | --- |
| `shaula-1.0-windows.exe` | PCs since about 2015. Faster, so try this one first. |
| `shaula-1.0-windows-old-pc.exe` | Any other 64-bit Windows PC |

If the first one closes at once or your chess program cannot start it, use the
second one. Windows may show a warning, because the program is not signed.

## Playing against it in Cute Chess

1. Open **Tools > Settings > Engines** and click **+**.
2. Choose the downloaded file under **Command**. The protocol is **UCI**.
3. Click **OK**, then **Game > New**, and pick Shaula as your opponent.

If you open the program directly, you only see an empty black window. It is
waiting for UCI commands, which is normal.

## Settings

| Option | Default | Meaning |
| --- | --- | --- |
| `Hash` | 64 | Memory for positions it has already searched, 1 to 1024 MB |

Shaula uses one processor thread. It has no opening book and does not use endgame
tablebases.

## How it works

- **Board:** bitboards with magic bitboards for bishops, rooks and queens
- **Search:** principal variation search with iterative deepening, a transposition
  table, null move pruning, late move reductions, singular extensions and ProbCut
- **Evaluation:** a small neural network (NNUE), updated move by move and trained
  only on games that Shaula played against itself. The first of those games were
  played by an early version with a hand-made evaluation based on the PeSTO tables.

## Commands for the curious

Besides the usual UCI commands, these work when you type them into its window:

| Command | What it does |
| --- | --- |
| `perft 5` | Counts all move sequences of that length, to check the move generator |
| `bench` | Searches a fixed set of positions and shows the speed |
| `d` | Shows the current position |
| `eval` | Shows the network's opinion of the current position |

## Building it yourself

You need a current version of [Rust](https://rustup.rs). No other packages are used.

```
cargo build --release
cargo test --release
```

The program ends up in `target/release`. By default it is built for processors
since about 2015. For older ones, remove `.cargo/config.toml` first.

## Development history

This repository starts with version 1.0, because the project was not kept in git
before that. How Shaula got there is written down in the notes:

- [docs/Elo-Log.md](docs/Elo-Log.md): the test matches, including ideas that failed
- [docs/Architecture.md](docs/Architecture.md): how the engine works
- [training](training): the program that plays the training games and trains the network

## Licence

MIT, see [LICENSE](LICENSE). You may use, change and share Shaula, as long as you
keep the copyright notice.

## Credits

Made by [@bawahgd](https://github.com/bawahgd) with the help of Claude, an AI
model by Anthropic. Claude wrote the code and the training tools, and ran the
test matches. @bawahgd started and directed the project, and tried the engine out.

Shaula did not start from another engine's code, but it uses ideas and some numbers
that others have published:

- **PeSTO** by Ronald Friederich: the piece values for endings without pawns, and
  the tables of the early hand-made evaluation
- **Ethereal** by Andrew Grant: the form of the formula for late move reductions
- **NNUE** by Yu Nasu, and the search techniques that the chess programming
  community has described over the years

Tested against Stockfish, Leorik and Monolith. Thanks to their authors, to the
makers of Cute Chess, and to the testers of the CCRL rating lists.
