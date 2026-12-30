use super::*;
use core::num::NonZeroU32;
use mailstronaut_core::{
    store::{
        browse::PageRequest,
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
fn it_says_how_long_reading_takes_and_how_far_it_is() {
    let progress = |queued| Progress {
        queued,
        indexed: 1_000,
        pace: Duration::from_millis(120),
        ..Progress::default()
    };
    // It is shown to the end once it was, and never for the few messages of a day.
    assert!(progress(1_000).lasts(false) && !progress(999).lasts(false));
    assert!(progress(1).lasts(true) && !progress(0).lasts(true));
    let progress = Progress {
        long: true,
        ..progress(143_000)
    };
    assert_eq!(progress.takes(143_000), "about 5 hours");
    assert_eq!(progress.takes(12_000), "about 25 minutes");
    assert_eq!(progress.takes(1), "a minute");
    assert_eq!(progress.percent(), Some(0));
    assert_eq!(Progress::default().percent(), None);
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
    let left = store.semantic_pending(1, 0).await.expect("queue untouched");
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
async fn real_meaning_worker_indexes_french_mail_scopes_results_and_handles_removal_without_seen() {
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
            State::Ready(Progress {
                queued: 0,
                indexed: 3,
                ..
            })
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
        .conversation_page(PageRequest {
            query: phrase.into(),
            hits: Some(found.ids),
            sources: Some(found.sources),
            ..PageRequest::newest(accounts.clone(), Scope::Account("a".into()))
        })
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
            State::Ready(Progress {
                queued: 0,
                indexed: 1,
                ..
            })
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
