//! Keeps an index of what cached mail is about, and finds related mail with it.
//!
//! The local model reads the newest mail first, slowly and out of the way. Search never waits
//! for this: related mail is added below the messages that contain the words.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use mailstronaut_core::{
    mime::prose,
    store::{
        browse::{Scope, SearchFilter},
        semantic::{Item, Older, PROJECTION_REVISION},
    },
    worker::Handle,
};
use mailstronaut_search::semantic::{ENCODER_POLICY, Embedding, Index, WINDOWS};
use tokio::{
    runtime::Handle as RuntimeHandle,
    sync::{Notify, watch},
};
use tokio_util::sync::CancellationToken;

use crate::{
    local_model::LocalModel,
    numbers::{grouped, messages},
};

const BATCH: u32 = 8;
/// More than the model's windows hold together, in any language.
const READ_BYTES: usize = 6 * 1024;
const HITS: usize = 20;
/// "Thanks!" is near every short query. Such mail has words to search for, but no subject matter.
const FEWEST_WORDS: usize = 5;
/// Cosine similarity below which mail has nothing to do with a query.
const RELATED_FLOOR: f32 = 0.45;
/// The graph is only saved now and then: the vectors themselves are always safe.
const CHECKPOINT: Duration = Duration::from_mins(10);
const BETWEEN_BATCHES: Duration = Duration::from_millis(20);
/// Another window may just be closing the index.
const TO_OPEN: Duration = Duration::from_secs(15);
const AFTER_FAILURE: Duration = Duration::from_mins(5);
/// Mail that is older may have to wait for the reader to agree, in seconds.
const RECENT: i64 = 30 * 24 * 3600;
/// How long the model takes for a message, before it has read any.
const PACE: Duration = Duration::from_millis(150);
/// Reading for longer than this shows how far it is, until it is done.
const LONG: Duration = Duration::from_mins(2);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum State {
    Loading,
    Ready(Progress),
    Unavailable,
}

/// How far the model is with the mail.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Progress {
    /// Messages that it will read now.
    pub queued: u64,
    pub indexed: u64,
    /// Older messages that it does not read for now.
    pub waiting: u64,
    pub older: Older,
    /// How long it takes for one.
    pub pace: Duration,
    /// So much was to be read that it is shown until nothing is left.
    pub long: bool,
}

impl Progress {
    /// How long it takes for this many, in words. More exact words would be wrong.
    pub fn takes(&self, messages: u64) -> String {
        let minutes = (self.pace.as_millis() * u128::from(messages)).div_ceil(60_000);
        match minutes {
            0..=1 => "a minute".into(),
            2..=9 => "a few minutes".into(),
            10..=54 => format!("about {} minutes", minutes.next_multiple_of(5)),
            55..=90 => "about an hour".into(),
            _ => format!("about {} hours", (minutes + 30) / 60),
        }
    }

    /// The percentage that was read, while so much is read that somebody may wonder.
    pub fn percent(&self) -> Option<u64> {
        let all = self.queued + self.indexed;
        self.long.then(|| 100 * self.indexed / all.max(1))
    }

    /// Whether to show how far it is, if it was shown before.
    fn lasts(&self, before: bool) -> bool {
        let left = self.pace.as_millis() * u128::from(self.queued);
        self.queued > 0 && (before || left >= LONG.as_millis())
    }
}

impl State {
    pub fn label(self) -> String {
        match self {
            Self::Loading => "Getting related search ready…".into(),
            Self::Unavailable => {
                "Related search is not available right now. Word search still works.".into()
            }
            Self::Ready(progress) => {
                let Progress {
                    queued,
                    indexed,
                    waiting,
                    ..
                } = progress;
                let covers = format!("Related search covers {}", messages(indexed));
                if queued > 0 {
                    let left = progress.takes(queued);
                    let queued = grouped(queued);
                    format!("{covers} and is reading {queued} more in the background, for {left}.")
                } else if waiting > 0 {
                    format!(
                        "{covers}. Older mail is left out so far: {}.",
                        grouped(waiting)
                    )
                } else {
                    format!("{covers}.")
                }
            }
        }
    }
}

pub struct Hits {
    pub ids: Vec<i64>,
    pub sources: BTreeMap<i64, String>,
}

struct Owner {
    index: Index,
    query: Option<(String, Vec<f32>)>,
    checkpoint: Instant,
    dirty: bool,
}

/// The time that the model took for so many messages.
type Taken = (Duration, u32);

struct Shared {
    model: Arc<LocalModel>,
    owner: Mutex<Option<Owner>>,
    status: watch::Sender<State>,
    taken: Mutex<Taken>,
    /// Older mail is not to be read any more, also what is on its way to the model.
    paused: AtomicBool,
    wake: Notify,
    cancel: CancellationToken,
}

/// The running indexer. Cloning shares it; cancelling its token stops it.
#[derive(Clone)]
pub struct Meaning(Arc<Shared>);

impl Meaning {
    pub fn start(
        runtime: &RuntimeHandle,
        directory: PathBuf,
        model: Arc<LocalModel>,
        store: Handle,
        cancel: CancellationToken,
    ) -> Self {
        let status = watch::Sender::new(State::Loading);
        let shared = Arc::new(Shared {
            model,
            owner: Mutex::new(None),
            status,
            taken: Mutex::default(),
            paused: AtomicBool::new(false),
            wake: Notify::new(),
            cancel,
        });
        runtime.spawn(run(shared.clone(), directory, store));
        Self(shared)
    }

    pub fn changes(&self) -> watch::Receiver<State> {
        self.0.status.subscribe()
    }

    /// Read all older mail, or leave it. This shows at once.
    pub fn want_older(
        &self,
        store: Handle,
        yes: bool,
    ) -> impl Future<Output = bool> + Send + use<> {
        self.0.paused.store(!yes, Ordering::Relaxed);
        self.0.status.send_modify(|state| {
            if let State::Ready(progress) = state {
                let all = progress.queued + progress.waiting;
                (progress.older, progress.queued, progress.waiting) = if yes {
                    (Older::Read, all, 0)
                } else {
                    (Older::Wait, 0, all)
                };
                progress.long = progress.lasts(false);
            }
        });
        let shared = self.0.clone();
        async move {
            let done = store.want_older(yes).await.is_ok();
            shared.wake.notify_one();
            done
        }
    }

    /// New mail may have been cached.
    pub fn wake(&self) {
        self.0.wake.notify_one();
    }

    pub fn state(&self) -> State {
        *self.0.status.borrow()
    }

    /// The closest mail in this scope, best first, or nothing if none is close.
    pub async fn hits(
        &self,
        query: String,
        store: Handle,
        accounts: Vec<String>,
        scope: Scope,
        filter: SearchFilter,
    ) -> Option<Hits> {
        if !means_something(&query) {
            return None;
        }
        // Dropping an outdated query also retires it while it waits for the index.
        let pending = self.0.cancel.child_token();
        let _retire = pending.clone().drop_guard();
        let allowed = store
            .semantic_candidates(accounts, scope, filter)
            .await
            .ok()?;
        let shared = self.0.clone();
        tokio::task::spawn_blocking(move || {
            let known = shared.owner().as_ref()?.query.clone();
            let vector = match known {
                Some((text, vector)) if text == query => vector,
                _ if pending.is_cancelled() => return None,
                _ => shared.model.encoder().ok()?.query(&query).ok()?,
            };
            if pending.is_cancelled() {
                return None;
            }
            let mut slot = shared.owner();
            let owner = slot.as_mut()?;
            let ids = owner
                .index
                .search_above(&vector, &allowed, HITS, RELATED_FLOOR)
                .ok()?;
            owner.query = Some((query, vector));
            drop(slot);
            let sources = ids
                .iter()
                .filter_map(|id| allowed.get(id).map(|source| (*id, source.clone())))
                .collect();
            Some(Hits { ids, sources })
        })
        .await
        .ok()?
    }
}

impl Shared {
    /// A panic cannot leave a half-changed index behind: it refuses work after a failure.
    fn owner(&self) -> std::sync::MutexGuard<'_, Option<Owner>> {
        self.owner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Open the index, unless it is open. Another copy of the application may still have it.
    fn open(&self, directory: &Path) -> Result<bool, ()> {
        let mut slot = self.owner();
        if slot.is_some() {
            return Ok(false);
        }
        let policy = format!("{ENCODER_POLICY}:{PROJECTION_REVISION}:{WINDOWS}");
        let index = Index::open(directory, &policy).map_err(|_| ())?;
        let fresh = index.is_fresh();
        *slot = Some(Owner {
            index,
            query: None,
            checkpoint: Instant::now(),
            dirty: false,
        });
        drop(slot);
        Ok(fresh)
    }

    fn ingest(&self, item: Item) -> Result<(), ()> {
        let Some(source) = item.source else {
            return self.change(|owner| {
                let known = owner.index.has_original(item.id).map_err(|_| ())?;
                if known {
                    owner.index.remove(item.id).map_err(|_| ())?;
                }
                Ok(known)
            });
        };
        let text = prose(&format!("{}\n{}", source.subject, source.body), READ_BYTES);
        let known = match &*self.owner() {
            Some(owner) => owner.index.contains(item.id, &source.revision),
            None => return Err(()),
        };
        if known.map_err(|_| ())? {
            return Ok(());
        }
        // The index stays free for searches while the model reads.
        let projection = if text.split_whitespace().take(FEWEST_WORDS).count() < FEWEST_WORDS {
            None
        } else {
            let encoder = self.model.encoder().map_err(|_| ())?;
            let began = Instant::now();
            let read = encoder.document(&text, WINDOWS, || self.cancel.is_cancelled());
            let mut taken = self.taken.lock().unwrap_or_else(PoisonError::into_inner);
            *taken = (taken.0 + began.elapsed(), taken.1 + 1);
            drop(taken);
            match read {
                Ok(projection) => Some(projection),
                Err(mailstronaut_search::semantic::ModelError::Input) => None,
                Err(_) => return Err(()),
            }
        };
        self.change(|owner| {
            match projection {
                Some(projection) => owner.index.put(Embedding {
                    id: item.id,
                    source: source.revision,
                    vectors: projection.vectors,
                    truncated: source.truncated || projection.truncated,
                }),
                None => owner.index.remove(item.id),
            }
            .map_err(|_| ())?;
            Ok(true)
        })
    }

    fn pace(&self) -> Duration {
        let (time, messages) = *self.taken.lock().unwrap_or_else(PoisonError::into_inner);
        time.checked_div(messages).unwrap_or(PACE)
    }

    fn change(&self, change: impl FnOnce(&mut Owner) -> Result<bool, ()>) -> Result<(), ()> {
        let mut slot = self.owner();
        let owner = slot.as_mut().ok_or(())?;
        let changed = change(owner);
        if changed.is_err() {
            // A failed index answers nothing, so that it is opened and restored again.
            *slot = None;
        } else if changed == Ok(true) {
            owner.dirty = true;
        }
        drop(slot);
        changed.map(|_| ())
    }

    /// Save the graph if it is time, and count what is indexed.
    fn settle(&self, now: bool) -> Result<u64, ()> {
        let mut slot = self.owner();
        let owner = slot.as_mut().ok_or(())?;
        if owner.dirty && (now || owner.checkpoint.elapsed() >= CHECKPOINT) {
            owner.index.checkpoint().map_err(|_| ())?;
            owner.checkpoint = Instant::now();
            owner.dirty = false;
        }
        let (indexed, _) = owner.index.coverage().map_err(|_| ())?;
        drop(slot);
        Ok(indexed)
    }
}

async fn run(shared: Arc<Shared>, directory: PathBuf, store: Handle) {
    let directory: Arc<Path> = directory.into();
    loop {
        let wait = match shared
            .cancel
            .run_until_cancelled(batch(&shared, &directory, &store))
            .await
        {
            None => break,
            Some(Ok(true)) => Some(BETWEEN_BATCHES),
            Some(Ok(false)) => None,
            Some(Err(())) => {
                shared.status.send_replace(State::Unavailable);
                let closed = shared.owner().is_none();
                Some(if closed { TO_OPEN } else { AFTER_FAILURE })
            }
        };
        tokio::select! {
            () = shared.cancel.cancelled() => break,
            () = shared.wake.notified() => {}
            () = tokio::time::sleep(wait.unwrap_or_default()), if wait.is_some() => {}
        }
    }
    // Release the index and its lock, also when a view still holds on to this.
    _ = tokio::task::spawn_blocking(move || {
        _ = shared.settle(true);
        shared.owner().take();
    })
    .await;
}

/// Returns whether there may be more to read.
async fn batch(shared: &Arc<Shared>, directory: &Arc<Path>, store: &Handle) -> Result<bool, ()> {
    let (opening, path) = (shared.clone(), directory.clone());
    let fresh = tokio::task::spawn_blocking(move || opening.open(&path))
        .await
        .map_err(|_| ())??;
    if fresh {
        store.requeue_semantic().await.map_err(|_| ())?;
    }
    let recent = chrono::Utc::now().timestamp() - RECENT;
    let batch = (store.semantic_pending(BATCH, recent).await).map_err(|_| ())?;
    let idle = batch.changes.is_empty();
    // What is recent comes first, and tells how long the rest would take.
    let older = if idle || batch.older != Older::Ask {
        batch.older
    } else {
        Older::Wait
    };
    let waiting = batch.waiting;
    let left = batch.queued.saturating_sub(batch.changes.len() as u64);
    for item in batch.items {
        if batch.older == Older::Read && shared.paused.load(Ordering::Relaxed) {
            return Ok(true);
        }
        let reading = shared.clone();
        tokio::task::spawn_blocking(move || reading.ingest(item))
            .await
            .map_err(|_| ())??;
    }
    if !idle {
        // Only what is safely stored is acknowledged, so an interruption repeats a batch.
        store
            .semantic_indexed(batch.changes)
            .await
            .map_err(|_| ())?;
    }
    let settling = shared.clone();
    let indexed = tokio::task::spawn_blocking(move || settling.settle(idle))
        .await
        .map_err(|_| ())??;
    let mut progress = Progress {
        queued: left,
        indexed,
        waiting,
        older,
        pace: shared.pace(),
        long: false,
    };
    shared.status.send_modify(|state| {
        let before = matches!(state, State::Ready(before) if before.long);
        progress.long = progress.lasts(before);
        *state = State::Ready(progress);
    });
    Ok(!idle)
}

/// Codes, numbers and fragments of words are only worth finding literally: the model would put
/// them next to arbitrary mail.
fn means_something(query: &str) -> bool {
    query
        .split(|c: char| c.is_whitespace() || (c.is_ascii_punctuation() && c != '_'))
        .any(|word| {
            word.chars().all(char::is_alphabetic)
                && (word.chars().count() >= 3 || word.chars().any(|c| c >= '\u{2e80}'))
        })
}

#[cfg(test)]
mod tests;
