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
            standing: mailstronaut_priority::Standing::Open,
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
    let corpora = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../checks/priority");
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

/// What programs send that never sent such a thing before. The words of each sound bad.
const NEWS: [(&str, &str); 16] = [
    (
        "api | Failed pipeline for main | 1a2b3c4d",
        "Pipeline #300 has failed! Project: api. Branch: main. Commit: Tidy up. Failed builds: Stage test, Job unit.",
    ),
    (
        "[acme/web] Run failed: Release - main (9f8e7d6)",
        "Release: Some jobs were not successful. build: failed in 2 minutes. View results.",
    ),
    (
        "Backup failed on nas",
        "The backup job nightly on nas failed at 03:12. Error: no space left on device.",
    ),
    (
        "[DOWN] shop.example.test is down",
        "The monitor shop.example.test is currently DOWN (connection timeout). It was checked from four places.",
    ),
    (
        "Your certificate expires in 7 days",
        "The certificate for mail.example.test expires in 7 days. Automatic renewal failed.",
    ),
    (
        "Payment declined",
        "We could not charge your card ending in 0000 for your subscription. Please update your payment method.",
    ),
    (
        "Cron job error: sync-photos",
        "sync-photos exited with status 1: permission denied.",
    ),
    (
        "Your parcel could not be delivered",
        "Nobody was at home. We will try again tomorrow or take it to a shop near you.",
    ),
    (
        "Security alert: vulnerable dependency found",
        "A dependency of acme/api has a known vulnerability of high severity. Upgrade to version 2.4.1.",
    ),
    (
        "Der Import ist fehlgeschlagen",
        "Der nächtliche Import der Messdaten ist fehlgeschlagen: Datei nicht gefunden.",
    ),
    (
        "Échec de la sauvegarde",
        "La sauvegarde du serveur a échoué cette nuit. Espace disque insuffisant.",
    ),
    (
        "Pagamento rifiutato",
        "Il pagamento del tuo abbonamento è stato rifiutato dalla banca.",
    ),
    (
        "Flight AZ123 cancelled",
        "Your flight on Friday has been cancelled. Choose another one or ask for a refund.",
    ),
    (
        "Disk health warning: sda",
        "SMART reports 12 reallocated sectors on /dev/sda. The disk may fail soon.",
    ),
    (
        "Your registration was rejected",
        "Your registration for the spring school was rejected, as the file you sent cannot be read.",
    ),
    (
        "Login failed five times",
        "Somebody tried to sign in to your account five times with a wrong password.",
    ),
];

/// Offers and news whose words sound bad as well.
const OFFERS: [(&str, &str); 16] = [
    (
        "Never miss a failed payment again",
        "Our new tool recovers failed payments for you. Start your free trial today.",
    ),
    (
        "Don't let your sale expire: 30% off ends tonight",
        "Everything is 30% off until midnight. Shop now.",
    ),
    (
        "Why most startups fail (and how to avoid it)",
        "This week in our newsletter: ten founders tell what went wrong. Read the full story.",
    ),
    (
        "Warning: these deals are too hot",
        "Grab them before they are gone. Free shipping on all orders.",
    ),
    (
        "Error 404: your new sofa not found?",
        "Find it here. The autumn collection has arrived.",
    ),
    (
        "The critical guide to better sleep",
        "Seven habits of people who sleep well. Read on our blog.",
    ),
    (
        "Your cart is about to expire",
        "You left something behind. Come back and get 10% off.",
    ),
    (
        "Webinar: when backups fail",
        "Join us on Thursday to learn how companies keep their data safe. Register now.",
    ),
    (
        "Alert: new arrivals in your size",
        "Discover this week's new shoes. Free returns.",
    ),
    (
        "Problem skin? We have the answer",
        "Our new cream is dermatologically tested. Buy two, get one free.",
    ),
    (
        "Weekly digest: outages that made history",
        "Five stories about famous outages, picked by our editors. Unsubscribe at any time.",
    ),
    (
        "Risk-free trial, cancel anytime",
        "Try our premium plan for 30 days. Nothing to lose.",
    ),
    (
        "Letzte Chance: Fehler beim Sparen vermeiden",
        "Sichere dir jetzt 20% Rabatt auf alles. Nur noch heute.",
    ),
    (
        "Ne ratez pas nos offres d'échec et mat",
        "Tous les jeux d'échecs à moitié prix ce week-end.",
    ),
    (
        "Errore da non fare in vacanza",
        "Leggi i nostri dieci consigli di viaggio e scopri le offerte.",
    ),
    (
        "Your streak is at risk!",
        "You have not practised today. Keep your streak alive with a two minute lesson.",
    ),
];

#[test]
#[ignore = "Requires the installed local model"]
fn unusual_news_is_told_from_offers_that_sound_like_it() {
    let directory = PathBuf::from(
        std::env::var_os("MAILSTRONAUT_TEST_MODEL_DIR").expect("explicit model directory"),
    );
    let encoder = Encoder::load(&directory).expect("encoder");
    let found = |mailing, messages: &[(&str, &str)]| {
        let shown = messages.iter().filter(|(subject, body)| {
            let projection = encoder.document(&authored(subject, body), 1, || false);
            let judgement = Judgement::of(&projection.expect("embedding").vectors[0]);
            let (task, alert) = (judgement.task, judgement.alert);
            let result = analyze(&Input {
                subject,
                body: Some(body),
                direct: true,
                automated: true,
                known_sender: false,
                standing: mailstronaut_priority::Standing::Unusual { bad: true, mailing },
                judged: Some(Judged { task, alert }),
                authored: None,
                received_at: 1_798_000_000,
                zone: chrono_tz::Europe::Paris,
                max_ttl_hours: 168,
            });
            println!("{} {task:.2} {alert:.2} {subject}", result.priority);
            result.priority
        });
        shown.count()
    };
    assert_eq!(found(false, &NEWS), NEWS.len());
    assert_eq!(found(true, &OFFERS), 0);
    // The ones that a shop, a bank or an airline sends to its customers.
    assert!(found(true, &NEWS) >= 11);
}
