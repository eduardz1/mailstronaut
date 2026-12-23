//! Finds the unread inbox mail that needs attention, in the background: the local model judges
//! what a message wants, and the priority rules decide.
//!
//! Nothing here opens a message or sets Seen, and nothing leaves the machine. The store
//! decides what is in the priority group; this only supplies results.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use chrono_tz::Tz;
use mailstronaut_config::Config;
use mailstronaut_core::{
    mime::prose,
    store::analysis::{AnalysisInput, AnalysisResult, DeadlineCorrection},
    worker::Handle,
};
use mailstronaut_priority::{
    Analysis, Deadline, Input, Judged, POLICY_VERSION, Reason, analyze, authored,
};
use mailstronaut_search::semantic::{ATTENTION_REVISION, Encoder, Judgement};
use tokio::{
    runtime::Runtime,
    sync::{Notify, mpsc},
};
use tokio_util::sync::{CancellationToken, DropGuard};

use crate::local_model::LocalModel;

/// More than the model reads at once, in any language.
const READ_BYTES: usize = 2048;
const BATCH: u32 = 16;
const BETWEEN_BATCHES: Duration = Duration::from_millis(20);
const AFTER_FAILURE: Duration = Duration::from_mins(1);
/// Older unread mail is backlog, which analysis does not go looking through.
const LOOKBACK_SECONDS: i64 = 30 * 24 * 3600;

/// What the rules need from the configuration.
struct Rules {
    accounts: Vec<String>,
    own: HashMap<String, HashSet<String>>,
    zone: Tz,
    max_ttl_hours: u32,
}

impl Rules {
    fn new(config: &Config) -> Self {
        let own = config
            .accounts
            .iter()
            .map(|account| {
                let addresses = std::iter::once(&account.address)
                    .chain(&account.aliases)
                    .map(|address| address.to_lowercase())
                    .collect();
                (account.id.clone(), addresses)
            })
            .collect();
        Self {
            accounts: config.account_ids(),
            own,
            zone: crate::mailbox::dates::local_zone(config.time_zone.as_deref())
                .parse()
                .unwrap_or(chrono_tz::UTC),
            max_ttl_hours: config.priority.max_ttl_hours,
        }
    }

    fn result(
        &self,
        input: &AnalysisInput,
        correspondents: &HashSet<String>,
        encoder: Option<&Encoder>,
        policy: u32,
    ) -> Option<AnalysisResult> {
        let direct = self.own.get(&input.account).is_some_and(|own| {
            input
                .to
                .iter()
                .any(|address| own.contains(&address.to_lowercase()))
        });
        let known_sender = input
            .from
            .as_ref()
            .is_some_and(|from| correspondents.contains(&from.to_lowercase()));
        let judged = encoder
            .zip(input.body.as_deref())
            .and_then(|(encoder, body)| judge(encoder, &authored(&input.subject, body)));
        let analysis = analyze(&Input {
            subject: &input.subject,
            body: input.body.as_deref(),
            direct,
            automated: input.automated,
            known_sender,
            judged,
            authored: input.authored,
            received_at: input.received_at,
            zone: self.zone,
            max_ttl_hours: self.max_ttl_hours,
        });
        Some(AnalysisResult {
            id: input.id,
            policy,
            expires_at: analysis.expires_at,
            due: due(&analysis),
            data: serde_json::to_string(&analysis).ok()?,
        })
    }
}

/// What the model makes of a message, from its beginning.
fn judge(encoder: &Encoder, text: &str) -> Option<Judged> {
    let projection = encoder
        .document(&prose(text, READ_BYTES), 1, || false)
        .ok()?;
    let judgement = Judgement::of(projection.vectors.first()?);
    Some(Judged {
        task: judgement.task,
        alert: judgement.alert,
    })
}

/// Results of an older policy, or of the rules alone once there is a model, are replaced.
const fn policy(model: bool) -> u32 {
    POLICY_VERSION * 100 + if model { ATTENTION_REVISION } else { 0 }
}

/// The deadline that sets the expiry, as local date and optional time.
fn due(analysis: &Analysis) -> Option<String> {
    let expires_at = analysis.expires_at?;
    let deadline = analysis
        .deadlines
        .iter()
        .find(|deadline| deadline.ends_at == Some(expires_at))?;
    Some(deadline.time.map_or_else(
        || deadline.date.to_string(),
        |time| format!("{}T{}", deadline.date, time.format("%H:%M")),
    ))
}

/// What a message wants of its reader, in one line, and what that is based on.
#[derive(Debug, Eq, PartialEq)]
pub struct Note {
    pub headline: String,
    pub reasons: Vec<String>,
}

/// The date that decides how long a message needs attention, or else the first certain one.
fn certain_deadline(analysis: &Analysis) -> Option<&Deadline> {
    let certain = |deadline: &&Deadline| deadline.ends_at.is_some();
    let mut deadlines = analysis.deadlines.iter().filter(certain);
    deadlines
        .clone()
        .find(|deadline| deadline.ends_at == analysis.expires_at)
        .or_else(|| deadlines.next())
}

/// The deadline that [`note`] names.
pub fn shown_deadline(analysis: &Analysis) -> Option<&Deadline> {
    certain_deadline(analysis).or_else(|| analysis.deadlines.first())
}

/// One line about a message that wants something. Nothing is said about mail that wants
/// nothing, such as an advertisement with a date in it.
pub fn note(
    analysis: Option<&Analysis>,
    corrected: Option<&DeadlineCorrection>,
    today: chrono::NaiveDate,
) -> Option<Note> {
    if let Some(chosen) = corrected {
        return Some(Note {
            headline: due_on("Due", chosen.date, chosen.time, today),
            reasons: vec![format!("You chose this date ({}).", chosen.zone)],
        });
    }
    let analysis = analysis?;
    let because = |reason| analysis.reasons.contains(&reason);
    if !analysis.priority && (because(Reason::BulkMail) || because(Reason::NoActionNeeded)) {
        return None;
    }
    let headline = if let Some(deadline) = certain_deadline(analysis) {
        let quote = deadline.quote.to_lowercase();
        let verb = if REPLY.iter().any(|word| quote.contains(word)) {
            "Reply by"
        } else {
            "Due"
        };
        due_on(verb, deadline.date, deadline.time, today)
    } else if analysis.priority {
        if because(Reason::ActionRequested) {
            "Asks you for something"
        } else if because(Reason::Problem) {
            "Something may need fixing"
        } else if because(Reason::Urgent) {
            "Says it is urgent"
        } else {
            "Needs attention"
        }
        .to_owned()
    } else {
        // An uncertain date is quoted for the reader to judge, and decides nothing.
        let unsure = analysis.deadlines.first()?;
        format!("Possible deadline: “{}”", unsure.quote)
    };
    Some(Note {
        headline,
        reasons: why(analysis)
            .into_iter()
            .chain(analysis.deadlines.iter().map(evidence))
            .collect(),
    })
}

/// Words that make a deadline one for an answer, in the languages dates are read in.
const REPLY: [&str; 7] = [
    "reply", "respond", "answer", "rsvp", "répon", "repon", "rispo",
];

fn due_on(
    verb: &str,
    date: chrono::NaiveDate,
    time: Option<chrono::NaiveTime>,
    today: chrono::NaiveDate,
) -> String {
    let verb = if date < today { "Was due" } else { verb };
    let day = crate::mailbox::dates::due_day(date, today);
    time.map_or_else(
        || format!("{verb} {day}"),
        |time| format!("{verb} {day}, {}", time.format("%H:%M")),
    )
}

/// Why a message was put in the priority group, in words, if it was.
fn why(analysis: &Analysis) -> Option<String> {
    let reasons: Vec<_> = analysis
        .reasons
        .iter()
        .filter(|_| analysis.priority)
        .filter_map(|reason| match reason {
            Reason::DirectRecipient => Some("addressed to you"),
            Reason::KnownSender => Some("from someone you have written to"),
            Reason::ActionRequested => Some("asks you for something"),
            Reason::Problem => Some("something may need fixing"),
            Reason::Urgent => Some("says it is urgent"),
            Reason::Deadline => Some("states a deadline"),
            Reason::NoActionNeeded | Reason::BulkMail | Reason::AlreadyExpired => None,
        })
        .collect();
    (!reasons.is_empty()).then(|| format!("Needs attention: {}.", reasons.join(", ")))
}

/// A date with the exact words it came from and anything assumed about it.
fn evidence(deadline: &Deadline) -> String {
    if deadline.ends_at.is_none() {
        return format!("“{}” could not be read with certainty.", deadline.quote);
    }
    let date = deadline.date.format("%-d %B %Y");
    let when = deadline.time.map_or_else(
        || date.to_string(),
        |time| format!("{date}, {}", time.format("%H:%M")),
    );
    let zone = if deadline.zone_assumed {
        format!("{}, assumed", deadline.zone)
    } else {
        "as stated".to_owned()
    };
    format!("“{}” is read as {when} ({zone}).", deadline.quote)
}

/// The active configuration owns the worker, including an idle worker waiting for mail.
pub struct PriorityEngine {
    wake: Arc<Notify>,
    _lifetime: DropGuard,
}

impl PriorityEngine {
    /// The receiver hears whenever the priority group may have changed.
    pub fn start(
        runtime: &Runtime,
        store: Handle,
        config: &Config,
        model: Option<Arc<LocalModel>>,
        cancel: CancellationToken,
    ) -> (Self, mpsc::Receiver<()>) {
        let wake: Arc<Notify> = Arc::default();
        let (changed, receiver) = mpsc::channel(1);
        runtime.spawn(run(
            Arc::new(Rules::new(config)),
            model,
            store,
            wake.clone(),
            changed,
            cancel.clone(),
        ));
        (
            Self {
                wake,
                _lifetime: cancel.drop_guard(),
            },
            receiver,
        )
    }

    /// New mail may have been cached.
    pub fn wake(&self) {
        self.wake.notify_one();
    }
}

async fn run(
    rules: Arc<Rules>,
    model: Option<Arc<LocalModel>>,
    store: Handle,
    wake: Arc<Notify>,
    changed: mpsc::Sender<()>,
    cancel: CancellationToken,
) {
    loop {
        let Some(result) = cancel
            .run_until_cancelled(batch(&rules, model.as_ref(), &store, &cancel))
            .await
        else {
            return;
        };
        let wait = match result {
            Ok(None) => None,
            Ok(Some(has_priority)) => {
                if has_priority {
                    // A full channel already says the same thing.
                    _ = changed.try_send(());
                }
                Some(BETWEEN_BATCHES)
            }
            Err(()) => Some(AFTER_FAILURE),
        };
        tokio::select! {
            () = cancel.cancelled() => return,
            () = wake.notified() => {}
            () = tokio::time::sleep(wait.unwrap_or_default()), if wait.is_some() => {}
        }
    }
}

/// None means the queue is empty. An ordinary-only batch still advances the queue.
async fn batch(
    rules: &Arc<Rules>,
    model: Option<&Arc<LocalModel>>,
    store: &Handle,
    cancel: &CancellationToken,
) -> Result<Option<bool>, ()> {
    let now = i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs(),
    )
    .unwrap_or_default();
    let policy = policy(model.is_some());
    let inputs = store
        .analysis_pending(
            rules.accounts.clone(),
            policy,
            now - LOOKBACK_SECONDS,
            BATCH,
        )
        .await
        .map_err(|_| ())?;
    if inputs.is_empty() {
        return Ok(None);
    }
    let correspondents = store
        .correspondents(rules.accounts.clone())
        .await
        .map_err(|_| ())?;
    let (rules, model, stop) = (rules.clone(), model.cloned(), cancel.clone());
    let results: Vec<_> = tokio::task::spawn_blocking(move || {
        // The rules alone are still worth something if the model cannot be read.
        let encoder = model.and_then(|model| model.encoder().ok());
        inputs
            .iter()
            .take_while(|_| !stop.is_cancelled())
            .filter_map(|input| rules.result(input, &correspondents, encoder.as_deref(), policy))
            .collect()
    })
    .await
    .map_err(|_| ())?;
    if results.is_empty() {
        return Err(());
    }
    let has_priority = results.iter().any(|result| result.expires_at.is_some());
    store
        .store_analysis(results, cancel.clone())
        .await
        .map_err(|_| ())?;
    Ok(Some(has_priority))
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone as _;

    use super::*;

    #[test]
    fn replacing_the_engine_releases_its_idle_worker() {
        let runtime = Runtime::new().expect("runtime");
        runtime.block_on(async {
            let root = tempfile::tempdir().expect("profile");
            let store = mailstronaut_core::worker::Worker::open(root.path().to_owned())
                .await
                .expect("store");
            let config: Config =
                serde_json::from_str(r#"{"schemaVersion":1}"#).expect("configuration");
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
            Some(
                "“reply by 5 November at 17:30 UTC” is read as 5 November 2026, 17:30 (as stated)."
            )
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
}
