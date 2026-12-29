#![forbid(unsafe_code)]
// The attack tables are computed by the compiler, which takes a moment.
#![allow(long_running_const_eval)]

mod bitboard;
mod board;
mod eval;
mod movegen;
mod nnue;
mod search;
mod tt;
mod types;
mod uci;

fn main() {
    uci::run();
}
