//! Trains the evaluation network.
//!
//! 768 inputs (own or enemy, piece, square), seen once from each side, go
//! through one shared layer of [`HIDDEN`] neurons. Both halves, side to move
//! first, feed a single output. Its weights depend on the number of pieces left
//! ([`BUCKETS`] sets of them). The board is mirrored so that the king of the
//! viewing side is always on files a to d.

use std::cell::RefCell;
use std::fs;
use std::io;
use std::path::Path;
use std::thread;
use std::time::Instant;

use crate::Options;
use crate::board::Board;
use crate::data::{self, Record};
use crate::generate::Random;
use crate::nnue::Evaluator;

thread_local! {
    /// The network the engine uses today, for comparison.
    static ENGINE: RefCell<Evaluator> = RefCell::new(Evaluator::new());
}

pub const INPUTS: usize = 768;
pub const HIDDEN: usize = 256;
/// Sets of output weights, chosen by the number of pieces on the board.
pub const BUCKETS: usize = 8;

/// Centipawns per unit of network output. The sigmoid of the output is the
/// expected result.
const SCALE: f32 = 400.0;
/// Fixed-point units of the stored weights.
const QA: f32 = 255.0;
const QB: f32 = 64.0;
/// Keeps the engine's 16-bit arithmetic from overflowing.
const LARGEST_WEIGHT: f32 = 1.98;
const BATCH: usize = 16_384;

/// Input weights by feature, input biases, output weights and output biases by
/// bucket.
const BIASES: usize = INPUTS * HIDDEN;
const OUTPUTS: usize = BIASES + HIDDEN;
const OUTPUT_BIAS: usize = OUTPUTS + BUCKETS * 2 * HIDDEN;
const PARAMETERS: usize = OUTPUT_BIAS + BUCKETS;

/// Active inputs of a position from the view of each side, White first.
struct Features {
    of: [[u16; 32]; 2],
    len: usize,
}

impl Features {
    fn new(record: &Record) -> Features {
        let mut kings = [0; 2];
        record.pieces(|color, kind, sq| {
            if kind == 5 {
                kings[color] = sq;
            }
        });
        let flip = [0, 1].map(|view| {
            let ranks = if view == 1 { 56 } else { 0 };
            let files = if kings[view] % 8 >= 4 { 7 } else { 0 };
            ranks ^ files
        });
        let mut features = Features {
            of: [[0; 32]; 2],
            len: 0,
        };
        record.pieces(|color, kind, sq| {
            for view in [0, 1] {
                let enemy = usize::from(color != view);
                let index = enemy * 384 + kind * 64 + (sq ^ flip[view]);
                features.of[view][features.len] = index as u16;
            }
            features.len += 1;
        });
        features
    }
}

/// Which output weights a position uses: 2 to 32 pieces in equal steps.
fn bucket(pieces: usize) -> usize {
    (pieces - 2) * BUCKETS / 31
}

fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + (-x).exp())
}

type Half = [f32; HIDDEN];

fn half(values: &[f32]) -> &Half {
    values.try_into().expect("one row")
}

/// Values of the hidden layer before the activation, side to move first.
fn hidden(net: &[f32], features: &Features, side: usize) -> [Half; 2] {
    [side, 1 - side].map(|view| {
        let mut sum = *half(&net[BIASES..OUTPUTS]);
        for &feature in &features.of[view][..features.len] {
            let start = feature as usize * HIDDEN;
            let row = half(&net[start..start + HIDDEN]);
            for (value, weight) in sum.iter_mut().zip(row) {
                *value += weight;
            }
        }
        sum
    })
}

fn output(net: &[f32], layers: &[Half; 2], bucket: usize) -> f32 {
    let mut out = net[OUTPUT_BIAS + bucket];
    for (view, layer) in layers.iter().enumerate() {
        let start = OUTPUTS + (2 * bucket + view) * HIDDEN;
        let weights = half(&net[start..start + HIDDEN]);
        let mut lanes = [0.0; 16];
        for (values, weights) in layer
            .as_chunks::<16>()
            .0
            .iter()
            .zip(weights.as_chunks::<16>().0)
        {
            for i in 0..16 {
                let active = values[i].clamp(0.0, 1.0);
                lanes[i] += active * active * weights[i];
            }
        }
        out += lanes.iter().sum::<f32>();
    }
    out
}

/// The expected result to learn, for the side to move: mostly the engine's own
/// score, partly how the game ended.
fn target(record: &Record, result_share: f32) -> f32 {
    let by_score = sigmoid(record.score() as f32 / SCALE);
    let white = by_score * (1.0 - result_share) + record.result() * result_share;
    if record.side() == 0 {
        white
    } else {
        1.0 - white
    }
}

/// Adds the gradient of the squared error of all records and returns the error.
fn learn(net: &[f32], records: &[Record], share: f32, gradient: &mut [f32]) -> f64 {
    let mut total = 0.0;
    for record in records {
        let features = Features::new(record);
        let side = record.side();
        let layers = hidden(net, &features, side);
        let bucket = bucket(features.len);
        let expected = sigmoid(output(net, &layers, bucket));
        let error = expected - target(record, share);
        total += (error * error) as f64;

        let slope = 2.0 * error * expected * (1.0 - expected);
        gradient[OUTPUT_BIAS + bucket] += slope;
        for (i, view) in [side, 1 - side].into_iter().enumerate() {
            let start = OUTPUTS + (2 * bucket + i) * HIDDEN;
            let weights = half(&net[start..start + HIDDEN]);
            let mut back = [0.0; HIDDEN];
            let outputs = &mut gradient[start..start + HIDDEN];
            for j in 0..HIDDEN {
                let value = layers[i][j];
                let active = value.clamp(0.0, 1.0);
                outputs[j] += slope * active * active;
                let inside = if value > 0.0 && value < 1.0 { 1.0 } else { 0.0 };
                back[j] = slope * weights[j] * 2.0 * active * inside;
            }
            let mut add = |start: usize| {
                for (value, change) in gradient[start..start + HIDDEN].iter_mut().zip(&back) {
                    *value += change;
                }
            };
            add(BIASES);
            for &feature in &features.of[view][..features.len] {
                add(feature as usize * HIDDEN);
            }
        }
    }
    total
}

/// Mean squared error on records that are not trained on.
fn error_of(
    records: &[Record],
    share: f32,
    threads: usize,
    judge: impl Fn(&Record) -> f32 + Sync,
) -> f64 {
    let sum: f64 = thread::scope(|scope| {
        let judge = &judge;
        let parts = records.chunks(records.len().div_ceil(threads).max(1));
        let workers: Vec<_> = parts
            .map(|part| {
                scope.spawn(move || {
                    let errors = part.iter().map(|r| (judge(r) - target(r, share)) as f64);
                    errors.map(|e| e * e).sum::<f64>()
                })
            })
            .collect();
        workers
            .into_iter()
            .map(|w| w.join().expect("no panic"))
            .sum()
    });
    sum / records.len().max(1) as f64
}

struct Adam {
    mean: Vec<f32>,
    square: Vec<f32>,
    step: i32,
}

impl Adam {
    fn update(&mut self, net: &mut [f32], gradient: &[f32], rate: f32) {
        const B1: f32 = 0.9;
        const B2: f32 = 0.999;
        self.step += 1;
        let rate = rate * (1.0 - B2.powi(self.step)).sqrt() / (1.0 - B1.powi(self.step));
        for i in 0..PARAMETERS {
            let g = gradient[i];
            self.mean[i] = B1 * self.mean[i] + (1.0 - B1) * g;
            self.square[i] = B2 * self.square[i] + (1.0 - B2) * g * g;
            let next = net[i] - rate * self.mean[i] / (self.square[i].sqrt() + 1e-8);
            net[i] = next.clamp(-LARGEST_WEIGHT, LARGEST_WEIGHT);
        }
    }
}

pub fn run(options: &Options) -> io::Result<()> {
    let out = Path::new(options.text("out", "nets/shaula.net"));
    let epochs: usize = options.number("epochs", 20);
    let threads: usize = options.number("threads", 6);
    let share: f32 = options.number("result", 0.25);
    let first_rate: f32 = options.number("rate", 0.001);

    // More games to learn from, for example older ones. None of them are used
    // for testing, so that the errors stay comparable.
    let also: Vec<&Path> = options
        .text("also", "")
        .split(';')
        .filter(|dir| !dir.is_empty())
        .map(Path::new)
        .collect();
    // Growing a vector of this size would need up to twice the memory. Windows
    // then enlarges its page file, which has filled the system drive before.
    let mut positions = data::count(Path::new(options.text("dir", "data")))?;
    for dir in &also {
        positions += data::count(dir)?;
    }
    let (mut records, mut unseen) = (Vec::with_capacity(positions), Vec::new());

    // Neighbouring records come from the same game, so the test positions are
    // taken in one piece from the end of each file.
    for file in data::files(Path::new(options.text("dir", "data")))? {
        let mut part = data::read(&file)?;
        unseen.extend(part.split_off(part.len() - part.len() / 50));
        records.append(&mut part);
    }
    for dir in also {
        for file in data::files(dir)? {
            records.append(&mut data::read(&file)?);
        }
    }
    // For trying out how much the amount of data matters.
    records.truncate((options.number("millions", 1000.0) * 1e6) as usize);
    println!(
        "{} positions to learn from, {} to test with",
        records.len(),
        unseen.len()
    );
    if records.len() < BATCH || unseen.is_empty() {
        println!("Not enough data.");
        return Ok(());
    }
    let known = error_of(&unseen, share, threads, |r| {
        ENGINE.with_borrow_mut(|engine| sigmoid(engine.evaluate(&r.board(), 0) as f32 / SCALE))
    });
    println!("the engine's current evaluation on the unseen positions: {known:.6}");
    if let Some(dir) = out.parent() {
        fs::create_dir_all(dir)?;
    }

    let mut random = Random(1);
    let mut uniform = |limit: f32| ((random.next() >> 40) as f32 / 8_388_608.0 - 1.0) * limit;
    let mut net = vec![0.0; PARAMETERS];
    net[..BIASES].fill_with(|| uniform(0.1));
    net[BIASES..OUTPUTS].fill(0.1);
    net[OUTPUTS..OUTPUT_BIAS].fill_with(|| uniform(0.1));
    let mut adam = Adam {
        mean: vec![0.0; PARAMETERS],
        square: vec![0.0; PARAMETERS],
        step: 0,
    };
    let mut gradients = vec![vec![0.0; PARAMETERS]; threads];
    let batches = records.len() / BATCH;
    let start = Instant::now();
    let mut best = f64::INFINITY;
    for epoch in 0..epochs {
        for i in (1..records.len()).rev() {
            records.swap(i, random.below(i + 1));
        }
        let mut total = 0.0;
        for (number, batch) in records.as_chunks::<BATCH>().0.iter().enumerate() {
            let progress = (epoch * batches + number) as f32 / (epochs * batches) as f32;
            let rate =
                first_rate * (0.01 + 0.99 * (0.5 + 0.5 * (std::f32::consts::PI * progress).cos()));
            let current = &net;
            total += thread::scope(|scope| {
                let parts = batch.chunks(BATCH.div_ceil(threads));
                let workers: Vec<_> = parts
                    .zip(&mut gradients)
                    .map(|(part, gradient)| {
                        scope.spawn(move || {
                            gradient.fill(0.0);
                            learn(current, part, share, gradient)
                        })
                    })
                    .collect();
                workers
                    .into_iter()
                    .map(|w| w.join().expect("no panic"))
                    .sum::<f64>()
            });
            let (sum, rest) = gradients.split_first_mut().expect("at least one thread");
            for other in rest {
                for (value, more) in sum.iter_mut().zip(other.iter()) {
                    *value += more;
                }
            }
            sum.iter_mut().for_each(|value| *value /= BATCH as f32);
            adam.update(&mut net, sum, rate);
        }
        let stored = Stored::from_floats(&net);
        let by_floats = error_of(&unseen, share, threads, |r| {
            let features = Features::new(r);
            let layers = hidden(&net, &features, r.side());
            sigmoid(output(&net, &layers, bucket(features.len)))
        });
        let error = error_of(&unseen, share, threads, |r| {
            sigmoid(stored.evaluate(r) as f32 / SCALE)
        });
        // Too many rounds make a network memorise, so the best one counts.
        let improved = error < best;
        if improved {
            best = error;
            fs::write(out, stored.to_bytes())?;
        }
        println!(
            "round {:>3}: error {:.6}, on unseen positions {by_floats:.6}, as stored {error:.6}  ({:.0} s){}",
            epoch + 1,
            total / (batches * BATCH) as f64,
            start.elapsed().as_secs_f64(),
            if improved { "  saved" } else { "" }
        );
    }
    println!("saved {}", out.display());
    Ok(())
}

/// The network as the engine uses it: 16-bit fixed-point numbers.
struct Stored(Vec<i16>);

impl Stored {
    fn from_floats(net: &[f32]) -> Stored {
        let scaled = |value: f32, unit: f32| (value * unit).round() as i16;
        let inputs = net[..OUTPUTS].iter().map(|&v| scaled(v, QA));
        let outputs = net[OUTPUTS..OUTPUT_BIAS].iter().map(|&v| scaled(v, QB));
        let biases = net[OUTPUT_BIAS..].iter().map(|&v| scaled(v, QA * QB));
        Stored(inputs.chain(outputs).chain(biases).collect())
    }

    fn to_bytes(&self) -> Vec<u8> {
        self.0
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect()
    }

    /// Centipawns for the side to move, computed the way the engine does it.
    fn evaluate(&self, record: &Record) -> i32 {
        let features = Features::new(record);
        let bucket = bucket(features.len);
        let mut out = 0i64;
        for (i, view) in [record.side(), 1 - record.side()].into_iter().enumerate() {
            for j in 0..HIDDEN {
                let mut sum = self.0[BIASES + j] as i64;
                for &feature in &features.of[view][..features.len] {
                    sum += self.0[feature as usize * HIDDEN + j] as i64;
                }
                let active = sum.clamp(0, QA as i64);
                out += active * active * self.0[OUTPUTS + (2 * bucket + i) * HIDDEN + j] as i64;
            }
        }
        let out = out / QA as i64 + self.0[OUTPUT_BIAS + bucket] as i64;
        (out * SCALE as i64 / (QA * QB) as i64) as i32
    }
}

pub fn show(net: &Path, fen: &str) -> io::Result<()> {
    let bytes = fs::read(net)?;
    let values = bytes
        .as_chunks()
        .0
        .iter()
        .map(|&pair| i16::from_le_bytes(pair));
    let net = Stored(values.collect());
    assert_eq!(net.0.len(), PARAMETERS, "not a network of this size");
    let board = Board::from_fen(fen).expect("a valid position");
    println!("{}", net.evaluate(&Record::new(&board, 0)));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(fen: &str, score: i32) -> Record {
        let mut record = Record::new(&Board::from_fen(fen).unwrap(), score);
        record.set_result(2);
        record
    }

    fn random_net() -> Vec<f32> {
        let mut random = Random(7);
        let mut next = || (random.next() >> 40) as f32 / 8_388_608.0 - 1.0;
        (0..PARAMETERS).map(|_| next() * 0.2).collect()
    }

    /// The gradient must match what small changes of each weight really do.
    #[test]
    fn gradient_is_correct() {
        let records = [
            record(
                "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R b KQkq - 0 1",
                150,
            ),
            record("8/5pk1/8/8/3R4/6P1/5PK1/8 w - - 0 1", 600),
        ];
        let mut net = random_net();
        let mut gradient = vec![0.0; PARAMETERS];
        learn(&net, &records, 0.25, &mut gradient);
        let largest = (0..PARAMETERS)
            .step_by(97)
            .chain(OUTPUTS..PARAMETERS)
            .chain(BIASES..OUTPUTS)
            .filter(|&i| gradient[i].abs() > 1e-3);
        let mut checked = 0;
        for i in largest.collect::<Vec<_>>() {
            let old = net[i];
            let mut error = |value| {
                net[i] = value;
                learn(&net, &records, 0.25, &mut vec![0.0; PARAMETERS])
            };
            let slope = (error(old + 1e-3) - error(old - 1e-3)) / 2e-3;
            net[i] = old;
            assert!(
                (slope as f32 - gradient[i]).abs() < 2e-3 + 0.05 * gradient[i].abs(),
                "{i}: {slope} {}",
                gradient[i]
            );
            checked += 1;
        }
        assert!(checked > 50, "{checked}");
    }

    /// Swapping colours, or mirroring left and right, changes nothing.
    #[test]
    fn symmetric_positions_are_equal() {
        let net = Stored::from_floats(&random_net());
        let score = |fen| net.evaluate(&record(fen, 0));
        let here = score("4k3/2p5/8/3N4/8/8/PP3r2/K7 w - - 0 1");
        assert_eq!(here, score("k7/pp3R2/8/8/3n4/8/2P5/4K3 b - - 0 1"));
        assert_eq!(here, score("3k4/5p2/8/4N3/8/8/2r3PP/7K w - - 0 1"));
        assert_ne!(here, score("4k3/2p5/8/3N4/8/8/PP3r2/K7 b - - 0 1"));
    }
}
