//! Whether a message wants something from its reader, judged from its sentence embedding.
//!
//! This is a small linear classifier on top of the encoder that search already uses, so it
//! costs one short inference per message. It was trained only on the invented examples in
//! `training/attention.tsv`; nobody's mail is used, and nothing is learned from yours.
//! `cargo run --release --example train_attention -- MODEL_DIRECTORY` rebuilds its weights.

use crate::DIMENSIONS;

/// Bumped with the weights, so that stored results can be told apart.
pub const ATTENTION_REVISION: u32 = 1;
/// One weight per coordinate and one bias, for each kind.
const COLUMNS: usize = DIMENSIONS + 1;
static WEIGHTS: &[u8] = include_bytes!("../models/attention.bin");

/// How likely each kind of message is. Together they add up to one.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Judgement {
    /// Somebody asks the reader to do something.
    pub task: f32,
    /// Something of the reader's stops working or is at risk unless they act.
    pub alert: f32,
    /// It only tells the reader something.
    pub notice: f32,
    /// It advertises or campaigns.
    pub promotion: f32,
}

impl Judgement {
    /// Judge the embedding of a message's first window.
    #[must_use]
    pub fn of(embedding: &[f32]) -> Self {
        let mut scores = [0_f32; 4];
        let (rows, _) = WEIGHTS.as_chunks::<{ COLUMNS * 4 }>();
        for (score, row) in scores.iter_mut().zip(rows) {
            let (weights, _) = row.as_chunks::<4>();
            // The bias comes last and stands on its own.
            *score = weights
                .iter()
                .zip(embedding.iter().take(DIMENSIONS).chain(&[1.]))
                .map(|(weight, value)| f32::from_le_bytes(*weight) * value)
                .sum();
        }
        let highest = scores.iter().copied().fold(f32::MIN, f32::max);
        let shares = scores.map(|score| (score - highest).exp());
        let total: f32 = shares.iter().sum();
        let [task, alert, notice, promotion] = shares.map(|share| share / total);
        Self {
            task,
            alert,
            notice,
            promotion,
        }
    }

    /// How likely the message needs its reader at all.
    #[must_use]
    pub fn attention(&self) -> f32 {
        self.task + self.alert
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_weights_fit_the_encoder_and_shares_add_up() {
        assert_eq!(WEIGHTS.len(), 4 * COLUMNS * 4);
        let judged = Judgement::of(&[0.05; DIMENSIONS]);
        let total = judged.task + judged.alert + judged.notice + judged.promotion;
        assert!((total - 1.).abs() < 1e-5);
    }
}
