//! Finds the unread inbox mail that needs attention, in the background: the local model judges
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
    mime::prose,
    store::analysis::{AnalysisInput, AnalysisResult},
    worker::Handle,
};
use mailstronaut_priority::{Input, Judged, POLICY_VERSION, analyze, authored};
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
    let now = chrono::Utc::now().timestamp();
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
mod tests;
