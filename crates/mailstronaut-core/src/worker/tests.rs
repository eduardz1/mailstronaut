use super::*;
use crate::store::{drafts::Draft, outbox};

/// Hand a request over, and leave without waiting for its answer.
async fn abandon<T>(request: impl Future<Output = Result<T, Error>>) {
    let mut request = Box::pin(request);
    let first = std::future::poll_fn(|cx| std::task::Poll::Ready(request.as_mut().poll(cx)));
    assert!(
        first.await.is_pending(),
        "the request was accepted, not answered"
    );
}

#[tokio::test]
async fn a_full_store_queue_defers_admission_without_committing_cancelled_requests() {
    let root = tempfile::tempdir().expect("fixture");
    let owner = Worker::open(root.path().to_owned()).await.expect("owner");
    let handle = owner.handle();
    assert_eq!(handle.0.max_capacity(), 16);
    let reserved = handle.0.reserve_many(16).await.expect("all queue slots");
    assert!(
        tokio::time::timeout(
            std::time::Duration::from_millis(25),
            handle.ensure_account("cancelled".into()),
        )
        .await
        .is_err()
    );
    drop(reserved);
    handle
        .ensure_account("admitted".into())
        .await
        .expect("room");
    owner.shutdown().await.expect("shutdown");
    let database = rusqlite::Connection::open(root.path().join("mail.sqlite3")).expect("store");
    let accounts: String = database
        .query_row("SELECT group_concat(id) FROM accounts", [], |row| {
            row.get(0)
        })
        .expect("only the admitted request committed");
    assert_eq!(accounts, "admitted");
}

#[tokio::test]
async fn accepted_draft_and_smtp_result_commands_survive_dropped_ui_waiters() {
    let root = tempfile::tempdir().expect("fixture");
    let owner = Worker::open(root.path().to_owned()).await.expect("owner");
    let handle = owner.handle();
    handle.ensure_account("a".into()).await.expect("account");
    let mut draft = Draft::new("a".into(), "sender@example.test".into());
    draft.content.to = "to@example.test".into();
    draft.content.body = "Durable synthetic edit.".into();
    abandon(handle.save_draft(draft.clone())).await;
    assert_eq!(
        handle
            .draft("a".into(), draft.id.clone())
            .await
            .expect("FIFO barrier")
            .content
            .body,
        "Durable synthetic edit."
    );
    let queued = handle
        .queue_draft("a".into(), draft.id, draft.revision, false)
        .await
        .expect("freeze");
    let submission = handle
        .begin_submission("a".into(), queued.id.clone())
        .await
        .expect("claim");
    abandon(handle.finish_submission(submission, mailstronaut_mail::smtp::Outcome::Accepted)).await;
    assert_eq!(
        handle.outbox(vec!["a".into()]).await.expect("FIFO barrier")[0].phase,
        outbox::Phase::Accepted,
        "known DATA acknowledgment must not turn ambiguous because a view closed"
    );
    owner.shutdown().await.expect("shutdown");
}
