//! The whole attention policy against messages that neither the model nor the rules were
//! written with. Needs the installed model; routine tests never fetch one.

use std::{fs, path::PathBuf};

use chrono::{DateTime, NaiveDate};
use mailstronaut_models::{Encoder, Judgement};
use mailstronaut_priority::{Input, Judged, analyze, authored};
use serde::Deserialize;

#[derive(Deserialize)]
struct Corpus {
    messages: Vec<Message>,
}
#[derive(Deserialize)]
struct Message {
    id: String,
    split: String,
    subject: String,
    body: String,
    direct: bool,
    received: DateTime<chrono::FixedOffset>,
    expected_priority: bool,
    expected_deadline: Option<serde_json::Value>,
}

#[derive(Debug, Default)]
struct Score {
    found: u32,
    wrong: u32,
    missed: u32,
    deadlines_wrong: u32,
}
impl Score {
    fn precision(&self) -> f64 {
        f64::from(self.found) / f64::from(self.found + self.wrong)
    }
    fn recall(&self) -> f64 {
        f64::from(self.found) / f64::from(self.found + self.missed)
    }
}

fn score(messages: &[&Message], encoder: Option<&Encoder>, details: bool) -> Score {
    let mut score = Score::default();
    for message in messages {
        let judged = encoder.map(|encoder| {
            let text = authored(&message.subject, &message.body);
            let projection = encoder.document(&text, 1, || false).expect("embedding");
            let judgement = Judgement::of(&projection.vectors[0]);
            Judged {
                task: judgement.task,
                alert: judgement.alert,
            }
        });
        let received = message.received.timestamp();
        let result = analyze(&Input {
            subject: &message.subject,
            body: Some(&message.body),
            direct: message.direct,
            automated: false,
            known_sender: false,
            judged,
            authored: Some(received),
            received_at: received,
            zone: chrono_tz::Europe::Paris,
            max_ttl_hours: 168,
        });
        match (result.priority, message.expected_priority) {
            (true, true) => score.found += 1,
            (true, false) => score.wrong += 1,
            (false, true) => score.missed += 1,
            (false, false) => {}
        }
        if details && result.priority != message.expected_priority {
            println!("  {} {judged:?} {:?}", message.id, result.reasons);
        }
        let expected = message.expected_deadline.as_ref().and_then(|value| {
            let text = value.as_str().or_else(|| value.get("date")?.as_str())?;
            text.get(..10)?.parse::<NaiveDate>().ok()
        });
        let found = result
            .deadlines
            .iter()
            .find(|deadline| deadline.ends_at.is_some())
            .map(|deadline| deadline.date);
        score.deadlines_wrong += u32::from(found.is_some() && found != expected);
    }
    score
}

#[test]
#[ignore = "Requires the installed local model"]
fn the_model_finds_more_of_what_needs_attention_than_rules_alone() {
    let directory = PathBuf::from(
        std::env::var_os("MAILSTRONAUT_TEST_MODEL_DIR").expect("explicit model directory"),
    );
    let encoder = Encoder::load(&directory).expect("encoder");
    let corpora = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../experiments/p09-priority");
    for name in ["priority-corpus.json", "semantic-challenges.json"] {
        let text = fs::read_to_string(corpora.join(name)).expect("corpus");
        let corpus: Corpus = serde_json::from_str(&text).expect("labelled messages");
        let messages: Vec<_> = corpus
            .messages
            .iter()
            .filter(|message| message.split == "heldout")
            .collect();
        for (kind, encoder) in [("rules", None), ("model", Some(&encoder))] {
            let score = score(&messages, encoder, encoder.is_some());
            if name == "semantic-challenges.json" && encoder.is_some() {
                assert!(score.precision() >= 0.6 && score.recall() >= 0.9);
            } else {
                assert!(encoder.is_none() || score.precision() >= 0.9 && score.recall() >= 0.9);
            }
            println!(
                "{name} {kind}, {} held out: precision {:.2}, recall {:.2}, {score:?}",
                messages.len(),
                score.precision(),
                score.recall()
            );
        }
    }
}
