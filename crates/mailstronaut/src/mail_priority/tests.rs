use chrono::TimeZone as _;

use mailstronaut_core::store::analysis::DeadlineCorrection;
use mailstronaut_priority::Analysis;

use super::*;

#[test]
fn replacing_the_engine_releases_its_idle_worker() {
    let runtime = Runtime::new().expect("runtime");
    runtime.block_on(async {
        let root = tempfile::tempdir().expect("profile");
        let store = mailstronaut_core::worker::Worker::open(root.path().to_owned())
            .await
            .expect("store");
        let config: Config = serde_json::from_str(r#"{"schemaVersion":1}"#).expect("configuration");
        let (engine, mut changed) = PriorityEngine::start(
            &runtime,
            store.handle(),
            &config,
            None,
            CancellationToken::new(),
        );
        drop(engine);
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(3), changed.recv())
                .await
                .expect("worker stopped"),
            None
        );
        store.shutdown().await.expect("shutdown");
    });
}

fn result(body: &str, direct: bool) -> Analysis {
    let written = chrono_tz::Europe::Paris
        .with_ymd_and_hms(2026, 11, 4, 9, 0, 0)
        .single()
        .expect("date")
        .timestamp();
    analyze(&Input {
        subject: "Synthetic",
        body: Some(body),
        direct,
        automated: false,
        known_sender: false,
        standing: mailstronaut_priority::Standing::Open,
        judged: None,
        authored: Some(written),
        received_at: written,
        zone: chrono_tz::Europe::Paris,
        max_ttl_hours: 168,
    })
}

fn today() -> chrono::NaiveDate {
    "2026-11-04".parse().expect("date")
}

#[test]
fn a_priority_message_says_what_it_wants_in_one_line_and_quotes_its_evidence() {
    let analysis = result("Merci de répondre avant le 15 novembre.", true);
    let shown = note(Some(&analysis), None, today()).expect("note");
    assert_eq!(shown.headline, "Due 15 Nov");
    assert_eq!(
        shown.reasons,
        [
            "Needs attention: addressed to you, asks you for something, states a deadline.",
            "“avant le 15 novembre” is read as 15 November 2026 (Europe/Paris, assumed).",
        ]
    );
    let timed = result("Please reply by 5 November at 17:30 UTC.", true);
    let shown = note(Some(&timed), None, today()).expect("note");
    assert_eq!(shown.headline, "Reply by tomorrow, 17:30");
    assert_eq!(
        shown.reasons.last().map(String::as_str),
        Some("“reply by 5 November at 17:30 UTC” is read as 5 November 2026, 17:30 (as stated).")
    );
}

#[test]
fn a_date_the_reader_chose_replaces_what_was_read() {
    let analysis = result("Please reply by 5 November.", true);
    let chosen = DeadlineCorrection {
        date: "2026-11-03".parse().expect("date"),
        time: None,
        zone: "Europe/Paris".into(),
        ends_at: 0,
    };
    let shown = note(Some(&analysis), Some(&chosen), today()).expect("note");
    assert_eq!(shown.headline, "Was due yesterday");
    assert_eq!(shown.reasons, ["You chose this date (Europe/Paris)."]);
}

#[test]
fn an_uncertain_date_is_shown_as_uncertain_and_an_ordinary_message_claims_nothing() {
    let shown = note(Some(&result("Due 03/04/2027.", true)), None, today()).expect("note");
    assert_eq!(shown.headline, "Possible deadline: “Due 03/04/2027”");
    assert_eq!(
        shown.reasons,
        ["“Due 03/04/2027” could not be read with certainty."]
    );
    let ordinary = result("Here are the notes from yesterday.", true);
    assert_eq!(note(Some(&ordinary), None, today()), None);
    let offer = result(
        "Newsletter: the sale ends, order by 15 November. Unsubscribe",
        false,
    );
    assert_eq!(note(Some(&offer), None, today()), None);
}
