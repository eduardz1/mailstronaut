use super::{page::conversation_prefix, *};
use mailstronaut_core::{
    store::mailbox::{Flags, Membership},
    worker::Worker,
};
use std::num::NonZeroU32;
use tokio_util::sync::CancellationToken;

#[tokio::test]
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
    let page = PageRequest::newest(vec!["a".to_owned()], Scope::Inbox);
    let first = conversation_prefix(&store, None, page.clone(), Until::default(), &cancel)
        .await
        .expect("initial prefix");
    assert_eq!(first.len(), 100);
    let last = first.last().expect("boundary");
    let boundary = last.latest.cursor();
    let until = Until {
        boundary: Some(boundary),
        all: false,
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
    let refreshed = conversation_prefix(&store, None, page.clone(), until, &cancel)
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
        conversation_prefix(&store, None, page.clone(), until, &cancel)
            .await
            .is_err()
    );
    owner.shutdown().await.expect("shutdown");
}
