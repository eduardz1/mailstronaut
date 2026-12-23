use super::*;
use mailstronaut_core::{
    store::mailbox::{Flags, Membership},
    worker::Worker,
};
use std::num::NonZeroU32;

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "One scenario exercises initial load, prefix refresh and cancellation with explicit query filters."
)]
async fn refreshing_a_loaded_prefix_keeps_its_old_boundary_after_new_mail() {
    let root = tempfile::tempdir().expect("private store");
    let owner = Worker::open(root.path().to_owned()).await.expect("worker");
    let store = owner.handle();
    store.ensure_account("a".into()).await.expect("account");
    let folder = store
        .ensure_folder("a".into(), "INBOX".into(), true)
        .await
        .expect("folder")
        .id;
    let validity = NonZeroU32::new(42).expect("validity");
    store
        .select_folder("a".into(), folder, validity)
        .await
        .expect("select");
    for uid in 1..=205 {
        store
            .cache_message(
                "a".into(),
                Membership {
                    folder,
                    uid_validity: validity,
                    uid: NonZeroU32::new(uid).expect("UID"),
                    flags: Flags::default(),
                },
                i64::from(uid),
                None,
                format!("Subject: Synthetic letter {uid}\r\n\r\nLocal fixture.").into_bytes(),
            )
            .await
            .expect("cache");
    }
    let cancel = CancellationToken::new();
    let accounts = vec!["a".to_owned()];
    let first = conversation_prefix(
        &store,
        None,
        accounts.clone(),
        Scope::Inbox,
        String::new(),
        None,
        &cancel,
        SearchFilter::default(),
    )
    .await
    .expect("initial prefix");
    assert_eq!(first.len(), 100);
    let last = first.last().expect("boundary");
    let boundary = Cursor {
        received_at: last.latest.received_at,
        message_id: last.latest.id,
    };
    store
        .cache_message(
            "a".into(),
            Membership {
                folder,
                uid_validity: validity,
                uid: NonZeroU32::new(206).expect("UID"),
                flags: Flags::default(),
            },
            206,
            None,
            b"Subject: New synthetic letter\r\n\r\nArrived later.".to_vec(),
        )
        .await
        .expect("new mail");
    let refreshed = conversation_prefix(
        &store,
        None,
        accounts.clone(),
        Scope::Inbox,
        String::new(),
        Some(boundary),
        &cancel,
        SearchFilter::default(),
    )
    .await
    .expect("refresh");
    assert_eq!(refreshed.len(), 200);
    assert_eq!(refreshed.first().expect("newest").latest.received_at, 206);
    assert!(
        refreshed
            .iter()
            .any(|row| row.latest.id == boundary.message_id)
    );
    assert!(refreshed.iter().all(|row| !row.latest.seen));
    cancel.cancel();
    assert!(
        conversation_prefix(
            &store,
            None,
            accounts,
            Scope::Inbox,
            String::new(),
            Some(boundary),
            &cancel,
            SearchFilter::default(),
        )
        .await
        .is_err()
    );
    owner.shutdown().await.expect("shutdown");
}
