use core::num::NonZeroU32;

use super::super::mailbox::{Flags, Membership};
use super::*;

fn cache(store: &mut Store, folder: i64, uid: u32, body: &str) -> i64 {
    store
        .cache_message(
            "a",
            Membership {
                folder,
                uid_validity: NonZeroU32::new(42).expect("namespace"),
                uid: NonZeroU32::new(uid).expect("UID"),
                flags: Flags::default(),
            },
            i64::from(uid),
            None,
            format!(
                "From: Sender <sender@example.test>\r\nTo: reader@example.test\r\nSubject: Subject {uid}\r\nMessage-ID: <{uid}@example.test>\r\n\r\n{body}"
            )
            .as_bytes(),
        )
        .expect("message")
}

fn fixture() -> (tempfile::TempDir, Store, i64) {
    let root = tempfile::tempdir().expect("fixture");
    let mut store = Store::open(root.path()).expect("open");
    store.ensure_account("a").expect("account");
    let folder = store.ensure_folder("a", "INBOX", true).expect("folder").id;
    store
        .select_folder("a", folder, NonZeroU32::new(42).expect("namespace"))
        .expect("generation");
    (root, store, folder)
}

#[test]
fn scope_candidates_follow_current_memberships_and_enabled_accounts_without_reading() {
    use super::super::browse::Scope;
    let (_root, mut store, inbox) = fixture();
    let first = cache(&mut store, inbox, 1, "Inbox original.");
    let sent = store.ensure_folder("a", "Sent", false).expect("Sent").id;
    store
        .select_folder("a", sent, NonZeroU32::new(42).expect("namespace"))
        .expect("select Sent");
    let second = cache(&mut store, sent, 2, "Sent original.");
    let accounts = vec!["a".into()];
    assert_eq!(
        store.search_scope(&accounts, &Scope::Inbox).expect("inbox"),
        [first].into()
    );
    assert_eq!(
        store
            .search_scope(&accounts, &Scope::Account("a".into()))
            .expect("account"),
        [first, second].into()
    );
    assert_eq!(
        store
            .search_scope(
                &accounts,
                &Scope::Folder {
                    account: "a".into(),
                    folder: sent
                }
            )
            .expect("Sent"),
        [second].into()
    );
    assert_eq!(
        store.search_scope(&[], &Scope::Inbox).expect("no accounts"),
        std::collections::BTreeSet::new()
    );
    assert!(
        store
            .search_scope(&[], &Scope::Account("a".into()))
            .is_err()
    );
    store.ensure_account("b").expect("other account");
    let foreign = store
        .ensure_folder("b", "Sent", false)
        .expect("foreign folder")
        .id;
    assert_eq!(
        store
            .search_scope(
                &accounts,
                &Scope::Folder {
                    account: "a".into(),
                    folder: foreign
                }
            )
            .expect("foreign empty"),
        std::collections::BTreeSet::new()
    );
    assert_eq!(
        store
            .connection
            .query_row("SELECT count(*) FROM memberships WHERE seen=1", [], |row| {
                row.get::<_, i64>(0)
            })
            .expect("flags"),
        0
    );
    store
        .select_folder("a", inbox, NonZeroU32::new(43).expect("new namespace"))
        .expect("reset UIDVALIDITY");
    assert_eq!(
        store
            .search_scope(&accounts, &Scope::Inbox)
            .expect("retired memberships"),
        std::collections::BTreeSet::new()
    );
}

#[test]
fn cached_mail_is_queued_with_its_text_and_stays_queued_until_acknowledged() {
    let (_root, mut store, folder) = fixture();
    let first = cache(&mut store, folder, 1, "First body.");
    let second = cache(&mut store, folder, 2, "Second body.");
    let batch = store.search_pending(1).expect("batch");
    assert_eq!(batch.queued, 2);
    assert_eq!(batch.items.len(), 1);
    assert_eq!(batch.items[0].id, first);
    let text = batch.items[0].text.as_ref().expect("text");
    assert_eq!(text.account, "a");
    assert_eq!(text.subject, "Subject 1");
    assert!(text.sender.contains("Sender"));
    assert!(text.sender.contains("sender@example.test"));
    assert!(!text.sender.contains("reader@example.test"));
    assert!(text.addresses.contains("reader@example.test"));
    assert!(text.body.contains("First body."));
    assert_eq!(store.search_pending(1).expect("again").items[0].id, first);
    store
        .search_indexed(batch.through.expect("position"))
        .expect("acknowledge");
    let batch = store.search_pending(10).expect("rest");
    assert_eq!(batch.queued, 1);
    assert_eq!(batch.items[0].id, second);
}

#[test]
fn a_message_changed_while_being_indexed_stays_queued() {
    let (_root, mut store, folder) = fixture();
    let first = cache(&mut store, folder, 1, "Original.");
    let batch = store.search_pending(10).expect("batch");
    // The message is queued again before the index acknowledges the earlier read.
    store.requeue_search().expect("requeue");
    store
        .search_indexed(batch.through.expect("position"))
        .expect("acknowledge");
    let batch = store.search_pending(10).expect("still queued");
    assert_eq!(batch.items.len(), 1);
    assert_eq!(batch.items[0].id, first);
}

#[test]
fn deleted_mail_is_queued_for_removal() {
    let (_root, mut store, folder) = fixture();
    let first = cache(&mut store, folder, 1, "One.");
    cache(&mut store, folder, 2, "Two.");
    let through = store.search_pending(10).expect("batch").through;
    store
        .search_indexed(through.expect("position"))
        .expect("acknowledge");
    store
        .connection
        .execute_batch(&format!(
            "DELETE FROM memberships WHERE message_id={first}; DELETE FROM message_search WHERE rowid={first}; DELETE FROM messages WHERE id={first};"
        ))
        .expect("delete");
    let batch = store.search_pending(10).expect("removal");
    assert_eq!(
        batch.items,
        [SearchItem {
            id: first,
            text: None
        }]
    );
}

#[test]
fn a_recreated_index_gets_everything_again() {
    let (_root, mut store, folder) = fixture();
    cache(&mut store, folder, 1, "One.");
    cache(&mut store, folder, 2, "Two.");
    let through = store.search_pending(10).expect("batch").through;
    store
        .search_indexed(through.expect("position"))
        .expect("acknowledge");
    assert_eq!(store.search_pending(10).expect("empty").queued, 0);
    store.requeue_search().expect("requeue");
    assert_eq!(store.search_pending(10).expect("batch").queued, 2);
}

#[test]
fn nothing_queued_has_no_acknowledgment_and_a_zero_batch_is_refused() {
    let (_root, store, _folder) = fixture();
    let batch = store.search_pending(10).expect("batch");
    assert_eq!(batch.through, None);
    assert_eq!(batch.items, []);
    assert!(store.search_pending(0).is_err());
}
