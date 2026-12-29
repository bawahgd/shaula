//! Tools for the neural network: play training games, train, inspect.
//!
//! ```text
//! training generate [dir=data] [hours=8] [threads=6] [nodes=5000] [millions=24]
//! training train    [dir=data] [out=nets/shaula.net] [epochs=20] [threads=6]
//!                   [result=0.25] [rate=0.001] [also=<more folders, separated by ;>]
//! training convert  <text file> <data file>     lines of "fen|score|result"
//! training info     [dir=data]
//! training eval     <net> <fen>
//! ```
#![forbid(unsafe_code)]
#![allow(dead_code, long_running_const_eval)]

#[path = "../../src/bitboard.rs"]
mod bitboard;
#[path = "../../src/board.rs"]
mod board;
#[path = "../../src/eval.rs"]
mod eval;
#[path = "../../src/movegen.rs"]
mod movegen;
#[path = "../../src/nnue.rs"]
mod nnue;
#[path = "../../src/search.rs"]
mod search;
#[path = "../../src/tt.rs"]
mod tt;
#[path = "../../src/types.rs"]
mod types;
#[path = "../../src/uci.rs"]
mod uci;

mod data;
mod generate;
mod train;

use std::collections::HashMap;
use std::io;
use std::path::Path;
use std::str::FromStr;

/// `key=value` arguments.
pub struct Options(HashMap<String, String>);

impl Options {
    fn text<'a>(&'a self, key: &str, default: &'a str) -> &'a str {
        self.0.get(key).map_or(default, String::as_str)
    }

    fn number<T: FromStr>(&self, key: &str, default: T) -> T {
        self.0.get(key).map_or(default, |value| {
            value
                .parse()
                .unwrap_or_else(|_| panic!("{key}={value} is not a number"))
        })
    }
}

fn main() -> io::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (pairs, plain): (Vec<&String>, Vec<&String>) =
        args.iter().skip(1).partition(|arg| arg.contains('='));
    let pairs = pairs.iter().filter_map(|arg| arg.split_once('='));
    let options = Options(pairs.map(|(k, v)| (k.to_string(), v.to_string())).collect());

    match (args.first().map(String::as_str), plain.as_slice()) {
        (Some("generate"), []) => generate::run(&options),
        (Some("train"), []) => train::run(&options),
        (Some("convert"), [from, to]) => data::convert(Path::new(from), Path::new(to)),
        (Some("info"), []) => data::info(Path::new(options.text("dir", "data"))),
        (Some("eval"), [net, fen]) => train::show(Path::new(net), fen),
        _ => {
            eprintln!("usage: training generate | train | convert | info | eval");
            std::process::exit(2);
        }
    }
}
