//! Trains the attention classifier from `training/attention.tsv`, and reports how well it does
//! on examples it has not seen and how far it ends up from the weights in this repository.
//! Usage: `train_attention MODEL_DIRECTORY [OUTPUT]`. See `training/README.md`.

use std::{fs, path::Path};

use mailstronaut_models::{DIMENSIONS, Encoder};

const EXAMPLES: &str = include_str!("../training/attention.tsv");
const COMMITTED: &[u8] = include_bytes!("../models/attention.bin");
const KINDS: [&str; 4] = ["task", "alert", "info", "promo"];
const FOLDS: usize = 6;
const STEPS: u32 = 1500;
const RATE: f64 = 1.;
const MOMENTUM: f64 = 0.9;
/// Keeps weights small, as there are more coordinates than examples.
const DECAY: f64 = 1e-3;

type Rows = [[f64; DIMENSIONS + 1]; 4];
type Example = (usize, Vec<f64>);

fn shares(rows: &Rows, input: &[f64]) -> [f64; 4] {
    let scores = rows.map(|row| {
        row[DIMENSIONS]
            + row[..DIMENSIONS]
                .iter()
                .zip(input)
                .map(|(weight, value)| weight * value)
                .sum::<f64>()
    });
    let highest = scores.iter().copied().fold(f64::MIN, f64::max);
    let shares = scores.map(|score| (score - highest).exp());
    let total: f64 = shares.iter().sum();
    shares.map(|share| share / total)
}

/// Multinomial logistic regression, every kind counting equally however many examples it has.
#[expect(
    clippy::cast_precision_loss,
    reason = "a few hundred examples are counted exactly"
)]
fn train(examples: &[&Example]) -> Rows {
    let mut counts = [0_usize; 4];
    for (kind, _) in examples {
        counts[*kind] += 1;
    }
    let mut rows = [[0.; DIMENSIONS + 1]; 4];
    let mut speed = rows;
    for _ in 0..STEPS {
        let mut slope = [[0.; DIMENSIONS + 1]; 4];
        for (kind, input) in examples {
            let importance = 1. / (4 * counts[*kind]) as f64;
            for (index, share) in shares(&rows, input).into_iter().enumerate() {
                let error = (share - f64::from(u8::from(index == *kind))) * importance;
                for (slot, value) in slope[index].iter_mut().zip(input) {
                    *slot += error * value;
                }
                slope[index][DIMENSIONS] = error.mul_add(0.3, slope[index][DIMENSIONS]);
            }
        }
        for ((row, speed), slope) in rows.iter_mut().zip(&mut speed).zip(&slope) {
            for (index, ((weight, speed), slope)) in
                row.iter_mut().zip(speed).zip(slope).enumerate()
            {
                let decay = if index < DIMENSIONS { DECAY } else { 0. };
                *speed = MOMENTUM.mul_add(*speed, decay.mul_add(*weight, *slope));
                *weight = RATE.mul_add(-*speed, *weight);
            }
        }
    }
    rows
}

fn main() {
    let arguments: Vec<_> = std::env::args_os().skip(1).collect();
    let crate_root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let encoder = Encoder::load(arguments[0].as_ref()).expect("installed model");
    let examples: Vec<Example> = EXAMPLES
        .lines()
        .map(|line| {
            let mut fields = line.split('\t');
            let mut next = || fields.next().expect("kind, subject and body");
            let (kind, subject, body) = (next(), next(), next());
            let kind = KINDS
                .iter()
                .position(|name| *name == kind)
                .expect("known kind");
            let vectors = encoder
                .document(&format!("{subject}\n\n{body}"), 1, || false)
                .expect("embedding")
                .vectors;
            (kind, vectors[0].iter().copied().map(f64::from).collect())
        })
        .collect();
    let (mut found, mut wrong, mut missed) = (0, 0, 0);
    for fold in 0..FOLDS {
        let (unseen, seen): (Vec<_>, Vec<_>) = examples
            .iter()
            .enumerate()
            .partition(|(index, _)| index % FOLDS == fold);
        let seen: Vec<_> = seen.into_iter().map(|(_, example)| example).collect();
        let rows = train(&seen);
        for (_, (kind, input)) in unseen {
            let shares = shares(&rows, input);
            match (*kind < 2, shares[0] + shares[1] > 0.5) {
                (true, true) => found += 1,
                (false, true) => wrong += 1,
                (true, false) => missed += 1,
                (false, false) => (),
            }
        }
    }
    println!(
        "{} examples; unseen: {found} found, {wrong} wrongly, {missed} missed",
        examples.len()
    );
    let rows = train(&examples.iter().collect::<Vec<_>>());
    let mut bytes = Vec::new();
    for value in rows.as_flattened() {
        #[expect(
            clippy::cast_possible_truncation,
            reason = "stored in single precision"
        )]
        bytes.extend((*value as f32).to_le_bytes());
    }
    if bytes == COMMITTED {
        println!("Identical to the weights in this repository.");
    } else {
        // Another processor may round differently in the last digits.
        let (new, _) = bytes.as_chunks::<4>();
        let (old, _) = COMMITTED.as_chunks::<4>();
        let difference = new
            .iter()
            .zip(old)
            .map(|(new, old)| (f32::from_le_bytes(*new) - f32::from_le_bytes(*old)).abs())
            .fold(0_f32, f32::max);
        println!("Differs from the weights in this repository by at most {difference:.6}.");
    }
    let output = arguments.get(1).map_or_else(
        || crate_root.join("models/attention.bin"),
        std::convert::Into::into,
    );
    fs::write(output, bytes).expect("weights");
}
