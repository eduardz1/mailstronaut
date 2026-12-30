use super::super::browse::PageRequest;
use super::super::mailbox::{Flags, Membership};
use super::*;
use core::num::NonZeroU32;

fn folder(store: &mut Store, account: &str, name: &str, inbox: bool) -> i64 {
    store.ensure_account(account).expect("account");
    let folder = store
        .ensure_folder(account, name, inbox)
        .expect("folder")
        .id;
    store
        .select_folder(account, folder, NonZeroU32::new(42).expect("namespace"))
        .expect("selected");
    folder
}
fn cache(store: &mut Store, account: &str, folder: i64, uid: u32, mime: &str) -> i64 {
    store.cache_message(account, Membership { folder, uid_validity: NonZeroU32::new(42).expect("namespace"), uid: NonZeroU32::new(uid).expect("UID"), flags: Flags::default() }, i64::from(uid)*100, None,
    format!("From: Alpha <alpha@example.test>\r\nTo: reader@example.test\r\nSubject: Notice {uid}\r\nMessage-ID: <{account}-{uid}@example.test>\r\n{mime}").as_bytes()).expect("cached")
}
fn fixture() -> (tempfile::TempDir, Store, i64) {
    let root = tempfile::tempdir().expect("private store");
    let mut store = Store::open(root.path()).expect("store");
    let inbox = folder(&mut store, "a", "INBOX", true);
    (root, store, inbox)
}
#[test]
fn independent_frontiers_survive_lexical_acknowledgment_replay_and_deletion() {
    let (_root, mut store, inbox) = fixture();
    let id = cache(&mut store, "a", inbox, 1, "\r\nReadable body.");
    let batch = store.semantic_pending(1, 0).expect("semantic change");
    assert_eq!(batch.queued, 1);
    assert_eq!(batch.items[0].id, id);
    let source = batch.items[0].source.as_ref().expect("readable");
    assert_eq!(source.body, "Readable body.");
    assert_eq!(source.revision.len(), 64);
    let lexical = store.search_pending(1).expect("lexical");
    store
        .search_indexed(lexical.through.expect("lexical cursor"))
        .expect("lexical acknowledgment");
    assert_eq!(store.semantic_pending(1, 0).expect("independent"), batch);
    store.requeue_semantic().expect("model revision changed");
    store
        .semantic_indexed(&batch.changes)
        .expect("old acknowledgment");
    assert_eq!(
        store
            .semantic_pending(1, 0)
            .expect("replay retained")
            .queued,
        1
    );
    assert_eq!(
        store.search_pending(1).expect("lexical unchanged").queued,
        0
    );
    let changes = store.semantic_pending(1, 0).expect("batch").changes;
    store
        .semantic_indexed(&changes)
        .expect("durable vector acknowledged");
    store
        .connection
        .execute_batch("DELETE FROM memberships; DELETE FROM message_search; DELETE FROM messages;")
        .expect("remove mail");
    assert_eq!(
        store
            .semantic_pending(1, 0)
            .expect("deletion retained after lexical cleanup")
            .items,
        [Item { id, source: None }]
    );
    assert!(store.semantic_pending(0, 0).is_err());
    assert!(store.semantic_pending(33, 0).is_err());
}
#[test]
fn scope_and_sender_dates_are_canonical_and_do_not_change_seen() {
    let (_root, mut store, inbox) = fixture();
    let sent = folder(&mut store, "a", "Sent", false);
    let foreign = folder(&mut store, "b", "INBOX", true);
    let first = cache(&mut store, "a", inbox, 1, "\r\nDoctoral registration.");
    let second = cache(&mut store, "a", sent, 2, "\r\nSent ancestry.");
    cache(&mut store, "b", foreign, 3, "\r\nForeign copy.");
    let accounts = vec!["a".to_owned()];
    let before = store.unread_counts(&accounts).expect("unread");
    let keys = store
        .semantic_candidates(&accounts, &Scope::Inbox, &SearchFilter::default())
        .expect("inbox");
    assert_eq!(keys.keys().copied().collect::<Vec<_>>(), [first]);
    let mut filter = SearchFilter {
        received_from: Some(150),
        received_before: Some(250),
        sender: "ALPHA@EXAMPLE.TEST".into(),
        unread: false,
    };
    let scope = Scope::Account("a".into());
    assert_eq!(
        store
            .semantic_candidates(&accounts, &scope, &filter)
            .expect("metadata restrictions")
            .keys()
            .copied()
            .collect::<Vec<_>>(),
        [second]
    );
    filter.sender = "reader@example.test".into();
    assert_eq!(
        store
            .semantic_candidates(&accounts, &scope, &filter)
            .expect("recipient excluded"),
        BTreeMap::new()
    );
    assert_eq!(
        store
            .semantic_candidates(&[], &Scope::Inbox, &SearchFilter::default())
            .expect("disabled"),
        BTreeMap::new()
    );
    assert!(
        store
            .semantic_candidates(
                &accounts,
                &Scope::Account("b".into()),
                &SearchFilter::default()
            )
            .is_err()
    );
    assert_eq!(
        store.unread_counts(&accounts).expect("still unread"),
        before
    );
    store
        .select_folder("a", inbox, NonZeroU32::new(99).expect("new namespace"))
        .expect("UID reset");
    assert_eq!(
        store
            .semantic_candidates(&accounts, &Scope::Inbox, &SearchFilter::default())
            .expect("stale membership excluded"),
        BTreeMap::new()
    );
}
#[test]
fn a_source_changed_after_retrieval_is_fenced_without_losing_its_cursor_rank() {
    let (_root, mut store, inbox) = fixture();
    let first = cache(&mut store, "a", inbox, 1, "\r\nFirst meaning match.");
    let second = cache(&mut store, "a", inbox, 2, "\r\nSecond meaning match.");
    let accounts = vec!["a".into()];
    let unread = store.unread_counts(&accounts).expect("unread");
    let sources = store
        .semantic_candidates(&accounts, &Scope::Inbox, &SearchFilter::default())
        .expect("retrieval snapshot");
    let mut page = PageRequest {
        accounts,
        scope: Scope::Inbox,
        query: "cross-language phrase".into(),
        hits: Some(vec![second, first]),
        sources: Some(sources),
        filter: SearchFilter::default(),
        reading: None,
        after: None,
        limit: 1,
    };
    let before = store.conversation_page(&page).expect("ranked original");
    assert_eq!(before[0].latest.id, second);
    let cursor = before[0].latest.cursor();
    // A replacement arrives between vector retrieval and presentation.
    let replacement = "b".repeat(64);
    store
        .connection
        .execute(
            "UPDATE messages SET blob_hash=?2 WHERE id=?1",
            params![second, replacement],
        )
        .expect("source changed");
    assert_eq!(
        store
            .conversation_page(&page)
            .expect("stale source excluded")[0]
            .latest
            .id,
        first
    );
    page.after = Some(cursor);
    assert_eq!(
        store
            .conversation_page(&page)
            .expect("old rank cursor retained")[0]
            .latest
            .id,
        first
    );
    page.after = None;
    let sources = page.sources.as_mut().expect("sources");
    sources.insert(second, replacement);
    assert_eq!(
        store
            .conversation_page(&page)
            .expect("fresh source positive control")[0]
            .latest
            .id,
        second
    );
    page.sources.as_mut().expect("sources").remove(&second);
    assert!(store.conversation_page(&page).is_err());
    assert_eq!(
        store
            .unread_counts(&page.accounts)
            .expect("no read side effects"),
        unread
    );
}

#[test]
fn bounded_unicode_sources_report_coverage_and_exclude_encrypted_or_headers_only_mail() {
    let (_root, mut store, inbox) = fixture();
    let long = cache(
        &mut store,
        "a",
        inbox,
        1,
        &format!(
            "Content-Type: text/plain; charset=utf-8\r\n\r\n{}",
            "é".repeat(40000)
        ),
    );
    let encrypted = cache(
        &mut store,
        "a",
        inbox,
        2,
        "Content-Type: application/pkcs7-mime\r\n\r\nopaque encrypted bytes",
    );
    let outline = cache(
        &mut store,
        "a",
        inbox,
        3,
        "\r\nBody not retained in this outline.",
    );
    store
        .connection
        .execute("UPDATE messages SET omitted='{}' WHERE id=?1", [outline])
        .expect("headers-only state");
    let batch = store.semantic_pending(32, 0).expect("batch");
    let source = batch
        .items
        .iter()
        .find(|item| item.id == long)
        .expect("long message")
        .source
        .as_ref()
        .expect("readable");
    assert_eq!(source.body.len(), TEXT_BYTES);
    assert!(source.truncated);
    assert!(
        batch
            .items
            .iter()
            .filter(|item| [encrypted, outline].contains(&item.id))
            .all(|item| item.source.is_none())
    );
    assert_eq!(
        store
            .semantic_candidates(&["a".into()], &Scope::Inbox, &SearchFilter::default())
            .expect("readable candidates")
            .keys()
            .copied()
            .collect::<Vec<_>>(),
        [long]
    );
}

#[test]
fn much_older_mail_waits_until_the_reader_has_agreed() {
    let (_root, mut store, inbox) = fixture();
    let ids = |batch: &Batch| batch.items.iter().map(|item| item.id).collect::<Vec<_>>();
    let old = cache(&mut store, "a", inbox, 1, "\r\nReadable body.");
    let recent = cache(&mut store, "a", inbox, 9, "\r\nReadable body.");
    let pending = |store: &Store| store.semantic_pending(32, 500).expect("batch");
    // A few are read without a question.
    assert_eq!(ids(&pending(&store)), [recent, old]);

    let more = format!(
        "WITH n(i) AS (SELECT 10000 UNION ALL SELECT i+1 FROM n WHERE i<{})
         INSERT INTO messages(id,account_id,blob_hash,received_at,subject,sender) SELECT i,'a',i,1,'','' FROM n;
         INSERT INTO semantic_pending(message_id) SELECT id FROM messages WHERE id>=10000;",
        10_000 + FEW
    );
    store.connection.execute_batch(&more).expect("many");
    let asked = pending(&store);
    assert_eq!((ids(&asked), asked.older), (vec![recent], Older::Ask));
    assert_eq!(i64::try_from(asked.waiting), Ok(FEW + 2));

    store.want_older(false).expect("not now");
    assert_eq!(pending(&store).older, Older::Wait);
    store.want_older(true).expect("yes");
    let batch = pending(&store);
    assert_eq!((batch.items.len(), batch.waiting), (32, 0));
}
