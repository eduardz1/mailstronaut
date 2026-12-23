use std::num::NonZeroU32;

use mailstronaut_core::{
    store::{
        browse::{PageRequest, Scope},
        mailbox::{Flags, Membership},
    },
    threads::Groups,
    worker::Worker,
};

use super::*;

const CONTEXT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

#[tokio::test]
async fn a_row_is_read_whole_while_an_open_message_is_read_alone() {
    let root = tempfile::tempdir().expect("private profile");
    let owner = Worker::open(root.path().to_owned()).await.expect("worker");
    let store = owner.handle();
    store.ensure_account("a".into()).await.expect("account");
    store
        .bind_mailbox_context("a".into(), CONTEXT.into())
        .await
        .expect("context");
    let folder = store
        .ensure_folder("a".into(), "INBOX".into(), true)
        .await
        .expect("folder")
        .id;
    let uid_validity = NonZeroU32::new(42).expect("validity");
    store
        .select_folder("a".into(), folder, uid_validity)
        .await
        .expect("select");
    let mut ids = Vec::new();
    for uid in 1..=3 {
        let place = Membership {
            folder,
            uid_validity,
            uid: NonZeroU32::new(uid).expect("uid"),
            flags: Flags::default(),
        };
        let mail = format!("Message-ID: <{uid}@example.test>\r\nSubject: S\r\n\r\nText.");
        let cached = store
            .cache_message("a".into(), place, i64::from(uid), None, mail.into_bytes())
            .await;
        ids.push(cached.expect("cache"));
    }
    let snapshot = store
        .conversation_snapshot("a".into())
        .await
        .expect("snapshot")
        .expect("projection needed");
    let groups = vec![ids.clone()];
    store
        .commit_conversations(snapshot, Groups { groups })
        .await
        .expect("project");
    let row = || async {
        let mut rows = store
            .conversation_page(PageRequest::newest(vec!["a".into()], Scope::Inbox))
            .await
            .expect("rows");
        assert_eq!(rows.len(), 1);
        Row::from(rows.remove(0))
    };
    let read = |row: Row, extent, desired| {
        let store = &store;
        async move {
            mark(
                store,
                &row,
                extent,
                FlagChange::Seen,
                desired,
                CONTEXT.into(),
            )
            .await
            .expect("mark");
        }
    };
    assert_eq!(row().await.unread, 3);
    read(row().await, Extent::Message, true).await;
    assert_eq!(row().await.unread, 2);
    read(row().await, Extent::Conversation, true).await;
    assert_eq!(row().await.unread, 0);
    read(row().await, Extent::Conversation, false).await;
    assert_eq!(
        row().await.unread,
        1,
        "the newest is enough to find it again"
    );
    owner.shutdown().await.expect("shutdown");
}

#[test]
fn a_count_reads_as_a_person_says_it() {
    assert_eq!(super::conversations(1), "1 conversation");
    assert_eq!(super::conversations(12), "12 conversations");
}
