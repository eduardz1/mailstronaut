//! Finds the mail that needs attention, in the background: the local model judges
//! what a message wants, and the priority rules decide.
//!
//! Nothing here opens a message or sets Seen, and nothing leaves the machine. The store
//! decides what is in the priority group; this only supplies results.

mod note;

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use chrono_tz::Tz;
use mailstronaut_config::Config;
use mailstronaut_core::{
    mime::{notice::Personal, prose},
    store::{
        analysis::{self, AnalysisInput, AnalysisResult},
        history::History,
        personal::Reader,
    },
    worker::Handle,
};
use mailstronaut_priority::{
    Input, Judged, POLICY_VERSION, Reason, Standing, analyze, authored, states_deadline,
};
use mailstronaut_search::semantic::{ATTENTION_REVISION, Encoder, Judgement};
use tokio::{
    runtime::Runtime,
    sync::{Notify, mpsc},
};
use tokio_util::sync::{CancellationToken, DropGuard};

use crate::local_model::LocalModel;
use note::due;
pub use note::{note, shown_deadline};

/// More than the model reads at once, in any language.
const READ_BYTES: usize = 2048;
const BATCH: u32 = 16;
const BETWEEN_BATCHES: Duration = Duration::from_millis(20);
const AFTER_FAILURE: Duration = Duration::from_mins(1);
/// Mail that is older is not looked at.
const LOOKBACK_SECONDS: i64 = 366 * 24 * 3600;
/// Mail that is older can only want something if it states a day, as nothing else lasts so long.
const CURRENT_SECONDS: i64 = 30 * 24 * 3600;

/// What the rules need from the configuration.
struct Rules {
    accounts: Vec<String>,
    readers: Arc<HashMap<String, Reader>>,
    zone: Tz,
    max_ttl_hours: u32,
}

impl Rules {
    fn new(config: &Config) -> Self {
        let readers = config.accounts.iter();
        Self {
            accounts: config.account_ids(),
            readers: Arc::new(
                readers
                    .map(|account| (account.id.clone(), Reader::of(account)))
                    .collect(),
            ),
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
        (now, policy): (i64, u32),
    ) -> Option<AnalysisResult> {
        let direct = (self.readers.get(&input.account))
            .is_some_and(|reader| input.to.iter().any(|to| reader.is(Some(to))));
        let known_sender = input
            .from
            .as_ref()
            .is_some_and(|from| correspondents.contains(&from.to_lowercase()));
        let mut asked = Input {
            subject: &input.subject,
            body: input.body.as_deref(),
            direct,
            automated: input.automated,
            known_sender,
            standing: standing(input.standing),
            judged: None,
            authored: input.authored,
            received_at: input.received_at,
            zone: self.zone,
            max_ttl_hours: self.max_ttl_hours,
        };
        // The model is slow, and it is not needed where only a day still ahead could matter
        // and there is none.
        let current = !input.read && input.received_at >= now - CURRENT_SECONDS;
        if current || states_deadline(&asked, now) {
            asked.judged = encoder
                .zip(input.body.as_deref())
                .and_then(|(encoder, body)| judge(encoder, &authored(&input.subject, body)));
        } else {
            asked.standing = Standing::Unwanted;
        }
        let analysis = analyze(&asked);
        Some(AnalysisResult {
            id: input.id,
            policy,
            expires_at: analysis.expires_at,
            due: due(&analysis),
            data: serde_json::to_string(&analysis).ok()?,
        })
    }
}

/// What the rules make of what is known about a message.
const fn standing(known: analysis::Standing) -> Standing {
    match known {
        analysis::Standing::Own
        | analysis::Standing::Rule(false)
        | analysis::Standing::Conversation(None) => Standing::Unwanted,
        analysis::Standing::Rule(true) => Standing::Wanted(Reason::Rule),
        analysis::Standing::Conversation(Some(personal)) => Standing::Wanted(match personal {
            Personal::Assigned => Reason::Assigned,
            Personal::ReviewAsked => Reason::ReviewAsked,
            Personal::Mentioned => Reason::Mentioned,
            Personal::Answered => Reason::Answered,
            Personal::Addressed => Reason::Addressed,
        }),
        analysis::Standing::Event(History::Unusual { bad, mailing }) => {
            Standing::Unusual { bad, mailing }
        }
        analysis::Standing::Event(History::Usual) => Standing::Usual,
        analysis::Standing::Event(History::Unknown) | analysis::Standing::Ordinary => {
            Standing::Open
        }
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

/// The active configuration owns the worker, including an idle worker waiting for mail.
pub struct PriorityEngine {
    wake: Arc<Notify>,
    _lifetime: DropGuard,
}

impl PriorityEngine {
    /// The receiver hears of messages that were found to need attention.
    pub fn start(
        runtime: &Runtime,
        store: Handle,
        config: &Config,
        model: Option<Arc<LocalModel>>,
        cancel: CancellationToken,
    ) -> (Self, mpsc::Receiver<Vec<i64>>) {
        let wake: Arc<Notify> = Arc::default();
        let (changed, receiver) = mpsc::channel(4);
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
    changed: mpsc::Sender<Vec<i64>>,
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
            Ok(Some(found)) => {
                if !found.is_empty()
                    && !crate::cancellable_send::send(&changed, found, &cancel).await
                {
                    return;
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

/// What needs attention in the next few messages. None means that there are no more.
async fn batch(
    rules: &Arc<Rules>,
    model: Option<&Arc<LocalModel>>,
    store: &Handle,
    cancel: &CancellationToken,
) -> Result<Option<Vec<i64>>, ()> {
    let now = chrono::Utc::now().timestamp();
    let policy = policy(model.is_some());
    let inputs = store
        .analysis_pending(rules.readers.clone(), policy, now - LOOKBACK_SECONDS, BATCH)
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
            .filter_map(|input| {
                rules.result(input, &correspondents, encoder.as_deref(), (now, policy))
            })
            .collect()
    })
    .await
    .map_err(|_| ())?;
    if results.is_empty() {
        return Err(());
    }
    let found = (results.iter())
        .filter(|result| result.expires_at.is_some_and(|ends| ends > now))
        .map(|result| result.id)
        .collect();
    store
        .store_analysis(results, cancel.clone())
        .await
        .map_err(|_| ())?;
    Ok(Some(found))
}

#[cfg(test)]
mod tests;
