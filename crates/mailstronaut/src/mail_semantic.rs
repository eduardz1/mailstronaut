//! Keeps an index of what cached mail is about, and finds related mail with it.
//!
//! The local model reads the newest mail first, slowly and out of the way. Search never waits
//! for this: related mail is added below the messages that contain the words.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use mailstronaut_core::{
    mime::prose,
    store::{
        browse::{Scope, SearchFilter},
        semantic::{Item, PROJECTION_REVISION},
    },
    worker::Handle,
};
use mailstronaut_search::semantic::{ENCODER_POLICY, Embedding, Index, WINDOWS};
use tokio::{
    runtime::Handle as RuntimeHandle,
    sync::{Notify, watch},
};
use tokio_util::sync::CancellationToken;

use crate::local_model::LocalModel;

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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum State {
    Loading,
    Ready { queued: u64, indexed: u64 },
    Unavailable,
}

impl State {
    pub fn label(self) -> String {
        match self {
            Self::Loading => "Getting related search ready…".into(),
            Self::Unavailable => {
                "Related search is not available right now. Word search still works.".into()
            }
            Self::Ready { queued: 0, indexed } => {
                format!("Related search covers {indexed} messages.")
            }
            Self::Ready { queued, indexed } => format!(
                "Related search covers {indexed} messages and is reading {queued} more in the background."
            ),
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

struct Shared {
    model: Arc<LocalModel>,
    owner: Mutex<Option<Owner>>,
    status: watch::Sender<State>,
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
            wake: Notify::new(),
            cancel,
        });
        runtime.spawn(run(shared.clone(), directory, store));
        Self(shared)
    }

    pub fn changes(&self) -> watch::Receiver<State> {
        self.0.status.subscribe()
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
            match encoder.document(&text, WINDOWS, || self.cancel.is_cancelled()) {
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
    let batch = store.semantic_pending(BATCH).await.map_err(|_| ())?;
    let idle = batch.changes.is_empty();
    let left = batch.queued.saturating_sub(batch.changes.len() as u64);
    for item in batch.items {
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
    shared.status.send_replace(State::Ready {
        queued: left,
        indexed,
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
mod tests {
    use super::*;
    use core::num::NonZeroU32;
    use mailstronaut_core::{
        store::{
            browse::FilteredPage,
            mailbox::{Flags, Membership},
        },
        worker::Worker,
    };

    const CONTEXT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    async fn seed(store: &Handle, account: &str, uid: u32, body: &str) -> i64 {
        store.ensure_account(account.into()).await.expect("account");
        store
            .bind_mailbox_context(account.into(), CONTEXT.into())
            .await
            .expect("context");
        let folder = store
            .ensure_folder(account.into(), "INBOX".into(), true)
            .await
            .expect("folder");
        let namespace = NonZeroU32::new(42).expect("namespace");
        store
            .select_folder(account.into(), folder.id, namespace)
            .await
            .expect("select");
        store.cache_message(account.into(),Membership { folder: folder.id, uid_validity: namespace, uid: NonZeroU32::new(uid).expect("UID"), flags: Flags::default() },i64::from(uid),None,
            format!("From: École <ecole@example.test>\r\nSubject: Avis {uid}\r\nMessage-ID: <{account}-{uid}@example.test>\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n{body}").into_bytes()).await.expect("cached")
    }
    async fn wait(
        changed: &mut watch::Receiver<State>,
        predicate: impl Fn(&State) -> bool + Send + Sync,
    ) -> State {
        tokio::time::timeout(Duration::from_secs(180), async {
            loop {
                let state = *changed.borrow();
                if predicate(&state) {
                    return state;
                }
                assert_ne!(state, State::Unavailable);
                changed.changed().await.expect("status notification");
            }
        })
        .await
        .expect("bounded model operation")
    }
    #[test]
    fn codes_are_not_given_a_meaning() {
        for code in ["7f3k", "2026-12", "INV_0042", "a b", "", "#1234"] {
            assert!(!means_something(code), "{code}");
        }
        for words in ["train tickets", "l'école", "invoice 0042", "发票"] {
            assert!(means_something(words), "{words}");
        }
    }

    #[tokio::test]
    async fn an_unreadable_model_finds_nothing_and_leaves_its_work_queued() {
        let root = tempfile::tempdir().expect("private profile");
        let worker = Worker::open(root.path().join("mail")).await.expect("owner");
        let store = worker.handle();
        seed(&store, "a", 1, "A local cached original.").await;
        let runtime = RuntimeHandle::current();
        let cancel = CancellationToken::new();
        let engine = Meaning::start(
            &runtime,
            root.path().join("meaning"),
            LocalModel::at(root.path().join("missing-model"), &runtime),
            store.clone(),
            cancel.clone(),
        );
        let mut changed = engine.changes();
        tokio::time::timeout(
            Duration::from_secs(10),
            changed.wait_for(|state| *state == State::Unavailable),
        )
        .await
        .expect("bounded")
        .expect("status");
        let left = store.semantic_pending(1).await.expect("queue untouched");
        assert_eq!(left.queued, 1);
        let hits = engine
            .hits(
                "cached original".into(),
                store.clone(),
                vec!["a".into()],
                Scope::Inbox,
                SearchFilter::default(),
            )
            .await;
        assert!(hits.is_none());
        cancel.cancel();
        worker.shutdown().await.expect("shutdown");
    }

    #[tokio::test]
    #[ignore = "Requires explicitly installed pinned MiniLM; local CPU acceptance only"]
    #[expect(
        clippy::too_many_lines,
        reason = "One synthetic lifecycle retains the same worker/model across scoped retrieval, deletion and cancellation."
    )]
    async fn real_meaning_worker_indexes_french_mail_scopes_results_and_handles_removal_without_seen()
     {
        let model = std::env::var("MAILSTRONAUT_TEST_MODEL_DIR").expect("explicit pinned model");
        let root = tempfile::tempdir().expect("private profile");
        let worker = Worker::open(root.path().join("mail")).await.expect("owner");
        let store = worker.handle();
        let french = "Rappel : la campagne de réinscription en doctorat est ouverte. Les doctorants doivent renouveler leur inscription auprès de l’école doctorale avant vendredi et transmettre les pièces demandées.";
        let expected = seed(&store, "a", 1, french).await;
        seed(
            &store,
            "a",
            2,
            "La bibliothèque ferme demain pour travaux. Les prêts sont prolongés.",
        )
        .await;
        let foreign = seed(&store, "b", 3, french).await;
        let accounts = vec!["a".into(), "b".into()];
        let unread = store.unread_counts(accounts.clone()).await.expect("unread");
        let runtime = RuntimeHandle::current();
        let cancel = CancellationToken::new();
        let engine = Meaning::start(
            &runtime,
            root.path().join("meaning"),
            LocalModel::at(model.into(), &runtime),
            store.clone(),
            cancel.clone(),
        );
        let mut changed = engine.changes();
        wait(&mut changed, |state| {
            matches!(
                state,
                State::Ready {
                    queued: 0,
                    indexed: 3
                }
            )
        })
        .await;
        let phrase = "reminder about doctoral school re-enrollment";
        let found = engine
            .hits(
                phrase.into(),
                store.clone(),
                accounts.clone(),
                Scope::Account("a".into()),
                SearchFilter::default(),
            )
            .await
            .expect("semantic retrieval");
        assert_eq!(found.ids[0], expected);
        assert!(!found.ids.contains(&foreign));
        let rows = store
            .revisioned_conversation_page(
                FilteredPage {
                    accounts: accounts.clone(),
                    scope: Scope::Account("a".into()),
                    query: phrase.into(),
                    hits: Some(found.ids),
                    filter: SearchFilter::default(),
                    after: None,
                    limit: 100,
                },
                found.sources,
            )
            .await
            .expect("canonical presentation");
        assert_eq!(rows[0].latest.id, expected);
        assert_eq!(
            store
                .unread_counts(accounts.clone())
                .await
                .expect("still unread"),
            unread
        );
        let mail = root.path().join("mail");
        tokio::task::spawn_blocking(move || {
            mailstronaut_core::store::Store::open(&mail)
                .expect("independent cache owner")
                .evict_cached_before("a", CONTEXT, i64::MAX)
                .expect("canonical removal")
        })
        .await
        .expect("remove cached mail");
        assert_eq!(
            engine
                .hits(
                    phrase.into(),
                    store.clone(),
                    accounts.clone(),
                    Scope::Account("a".into()),
                    SearchFilter::default()
                )
                .await
                .expect("immediate canonical exclusion")
                .ids,
            Vec::<i64>::new()
        );
        engine.wake();
        wait(&mut changed, |state| {
            matches!(
                state,
                State::Ready {
                    queued: 0,
                    indexed: 1
                }
            )
        })
        .await;
        cancel.cancel();
        assert!(
            engine
                .hits(
                    phrase.into(),
                    store,
                    accounts,
                    Scope::Inbox,
                    SearchFilter::default()
                )
                .await
                .is_none()
        );
        worker.shutdown().await.expect("shutdown");
    }
}
