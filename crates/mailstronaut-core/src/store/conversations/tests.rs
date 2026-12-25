use super::*;
use crate::store::browse::{PageRequest, Scope};
use crate::store::mailbox::{Flags, Membership};
use core::num::NonZeroU32;
use mailstronaut_mail::imap::FlagChange;
const CONTEXT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
fn setup() -> (tempfile::TempDir, Store, i64, i64, i64) {
    let root = tempfile::tempdir().expect("profile");
    let mut store = Store::open(root.path()).expect("store");
    for account in ["a", "b"] {
        store.ensure_account(account).expect("account");
        store
            .bind_mailbox_context(account, CONTEXT)
            .expect("context");
    }
    let inbox = store.ensure_folder("a", "INBOX", true).expect("inbox").id;
    let sent = store.ensure_folder("a", "Sent", false).expect("sent").id;
    let other = store
        .ensure_folder("b", "INBOX", true)
        .expect("other inbox")
        .id;
    for (account, folder) in [("a", inbox), ("a", sent), ("b", other)] {
        store
            .select_folder(account, folder, NonZeroU32::new(42).expect("namespace"))
            .expect("select");
    }
    (root, store, inbox, sent, other)
}
fn add(
    store: &mut Store,
    account: &str,
    folder: i64,
    uid: u32,
    id: &str,
    references: &[&str],
    date: i64,
) -> i64 {
    let references = references
        .iter()
        .map(|id| format!("<{id}>"))
        .collect::<Vec<_>>()
        .join(" ");
    let raw = format!(
        "From: sender@example.test\r\nTo: reader@example.test\r\nSubject: Same subject\r\nMessage-ID: <{id}>\r\nReferences: {references}\r\n\r\nSynthetic body {uid}.\r\n"
    );
    store
        .cache_message(
            account,
            Membership {
                folder,
                uid_validity: NonZeroU32::new(42).expect("generation"),
                uid: NonZeroU32::new(uid).expect("UID"),
                flags: Flags::default(),
            },
            date,
            None,
            raw.as_bytes(),
        )
        .expect("cache")
}
fn group(store: &mut Store, account: &str) {
    let snapshot = store
        .conversation_snapshot(account)
        .expect("snapshot")
        .expect("stale");
    let groups = crate::threads::project(&snapshot.messages).expect("synthetic RFC grouping");
    store
        .commit_conversations(&snapshot, &groups)
        .expect("projection commit");
}
fn identity(store: &Store, account: &str, message: i64) -> i64 {
    store.connection.query_row("SELECT conversation_id FROM conversation_members WHERE account_id=?1 AND message_id=?2",params![account,message],|row|row.get(0)).expect("conversation identity")
}

#[test]
#[ignore = "explicit 50,000-original conversation identity measurement"]
fn a_late_sent_ancestor_merges_the_right_threads_at_the_account_limit() {
    let (root, mut store, inbox, sent, _) = setup();
    let limit = i64::try_from(crate::threads::MAX_MESSAGES).expect("account budget");
    super::super::scale_tests::seed(root.path(), "a", 1, limit - 9);
    let parent = "missing@ancestry.test";
    let first = add(
        &mut store,
        "a",
        inbox,
        90_001,
        "one@ancestry.test",
        &[parent],
        101,
    );
    let second = add(
        &mut store,
        "a",
        inbox,
        90_002,
        "two@ancestry.test",
        &[parent],
        102,
    );
    let root_id = "root@ancestry.test";
    let root_message = add(&mut store, "a", inbox, 90_003, root_id, &[], 103);
    let duplicate = "duplicate@ancestry.test";
    let original = add(&mut store, "a", inbox, 90_004, duplicate, &[], 104);
    let copy = add(&mut store, "a", inbox, 90_005, duplicate, &[], 105);
    let reply = add(
        &mut store,
        "a",
        inbox,
        90_006,
        "reply@ancestry.test",
        &[duplicate],
        106,
    );
    let cycle = add(
        &mut store,
        "a",
        inbox,
        90_007,
        "a@cycle.test",
        &["b@cycle.test"],
        107,
    );
    let cycle_reply = add(
        &mut store,
        "a",
        inbox,
        90_008,
        "b@cycle.test",
        &["a@cycle.test"],
        108,
    );

    let started = std::time::Instant::now();
    group(&mut store, "a");
    let initial = started.elapsed();
    let siblings = identity(&store, "a", first);
    let separate = identity(&store, "a", root_message);
    assert_eq!(identity(&store, "a", second), siblings);
    assert_ne!(separate, siblings);
    assert_ne!(identity(&store, "a", original), identity(&store, "a", copy));
    assert_eq!(
        identity(&store, "a", original),
        identity(&store, "a", reply)
    );
    assert_eq!(
        identity(&store, "a", cycle),
        identity(&store, "a", cycle_reply)
    );

    // A UID from Sent can equal one from INBOX. Both originals must survive.
    let late = add(&mut store, "a", sent, 90_001, parent, &[root_id], 99);
    assert_ne!(late, first);
    let started = std::time::Instant::now();
    group(&mut store, "a");
    let merged = started.elapsed();
    drop(store);
    let store = Store::open(root.path()).expect("reopen");
    let winner = siblings.min(separate);
    for id in [first, second, root_message, late] {
        assert_eq!(identity(&store, "a", id), winner);
    }
    assert_eq!(
        store
            .resolve_conversation("a", siblings.max(separate))
            .expect("alias"),
        winner
    );
    let count: i64 = store
        .connection
        .query_row(
            "SELECT COUNT(*) FROM conversation_members WHERE account_id='a'",
            [],
            |row| row.get(0),
        )
        .expect("exact local coverage");
    assert_eq!(count, limit);
    println!("{limit} originals: initial grouping {initial:?}, late Sent merge {merged:?}");
}
#[test]
fn original_pages_reach_every_member_with_tied_dates_and_isolate_accounts() {
    let (_root, mut store, inbox, sent, other) = setup();
    let parent = add(&mut store, "a", sent, 1, "parent@example.test", &[], 100);
    let mut expected = vec![parent];
    for uid in 2..=211 {
        expected.push(add(
            &mut store,
            "a",
            inbox,
            uid,
            &format!("reply-{uid}@example.test"),
            &["parent@example.test"],
            100,
        ));
    }
    let foreign = add(&mut store, "b", other, 1, "parent@example.test", &[], 100);
    group(&mut store, "a");
    group(&mut store, "b");
    let mut cursor = None;
    let mut actual = Vec::new();
    let mut sizes = Vec::new();
    loop {
        let page = store
            .conversation_member_page("a", parent, cursor, 100)
            .expect("bounded metadata page");
        if page.is_empty() {
            break;
        }
        sizes.push(page.len());
        assert!(page.iter().all(|row| row.account == "a" && !row.seen));
        cursor = page.last().map(super::super::mailbox::Summary::cursor);
        actual.extend(page.iter().map(|row| row.id));
    }
    expected.reverse();
    assert_eq!(
        actual, expected,
        "no gap/duplicate at equal-date page boundaries"
    );
    assert_eq!(sizes, [100, 100, 11]);
    assert_eq!(
        store
            .connection
            .query_row("SELECT COUNT(*) FROM pending_operations", [], |row| row
                .get::<_, u32>(0))
            .expect("passive counts"),
        0
    );
    assert!(matches!(
        store.conversation_member_page("a", foreign, None, 100),
        Err(Error::MissingMessage)
    ));
    for limit in [0, 101] {
        assert!(matches!(
            store.conversation_member_page("a", parent, None, limit),
            Err(Error::InvalidInput)
        ));
    }
    assert!(matches!(
        store.conversation_member_page(
            "a",
            parent,
            Some(super::super::mailbox::Cursor {
                received_at: 100,
                message_id: 0
            }),
            100
        ),
        Err(Error::InvalidInput)
    ));
}
#[test]
fn conversation_inbox_is_account_local_includes_sent_and_updates_flags_per_message() {
    let (_root, mut store, inbox, sent, other) = setup();
    let first = add(
        &mut store,
        "a",
        inbox,
        1,
        "first@example.test",
        &["parent@example.test"],
        10,
    );
    let second = add(
        &mut store,
        "a",
        inbox,
        2,
        "second@example.test",
        &["parent@example.test"],
        20,
    );
    let parent = add(&mut store, "a", sent, 3, "parent@example.test", &[], 30);
    add(
        &mut store,
        "b",
        other,
        1,
        "first@example.test",
        &["parent@example.test"],
        25,
    );
    group(&mut store, "a");
    group(&mut store, "b");
    let rows = store
        .conversation_page(&PageRequest::newest(
            vec!["a".into(), "b".into()],
            Scope::Inbox,
        ))
        .expect("inbox");
    assert_eq!(rows.len(), 2);
    let row = rows
        .iter()
        .find(|row| row.latest.account == "a")
        .expect("account a");
    assert_eq!(row.latest.id, second);
    assert_eq!(row.cached_messages, 3);
    assert_eq!(row.unread, 2);
    assert_eq!(
        store
            .conversation_messages("a", second)
            .expect("members")
            .iter()
            .map(|message| message.id)
            .collect::<Vec<_>>(),
        [first, second, parent]
    );
    assert!(matches!(
        store.conversation_messages("b", second),
        Err(Error::MissingMessage)
    ));
    store
        .set_flag("a", second, FlagChange::Seen, true, CONTEXT)
        .expect("read selected member");
    let row = store
        .conversation_page(&PageRequest::newest(vec!["a".into()], Scope::Inbox))
        .expect("updated inbox")
        .remove(0);
    assert_eq!(row.unread, 1);
    assert!(row.latest.seen);
    assert!(
        !store.conversation_messages("a", second).expect("members")[0].seen,
        "reading one never reads its siblings"
    );
    assert!(
        store
            .conversation_snapshot("a")
            .expect("flags do not invalidate ancestry")
            .is_none()
    );
}
#[test]
fn merges_keep_oldest_identity_and_aliases_survive_restart_and_later_merges() {
    let (root, mut store, inbox, _, _) = setup();
    let a = add(&mut store, "a", inbox, 1, "a@example.test", &[], 1);
    let b = add(&mut store, "a", inbox, 2, "b@example.test", &[], 2);
    let c = add(&mut store, "a", inbox, 3, "c@example.test", &[], 3);
    group(&mut store, "a");
    let ids = [
        identity(&store, "a", a),
        identity(&store, "a", b),
        identity(&store, "a", c),
    ];
    add(
        &mut store,
        "a",
        inbox,
        4,
        "bridge@example.test",
        &["a@example.test", "b@example.test"],
        4,
    );
    group(&mut store, "a");
    assert_eq!(
        store
            .resolve_conversation("a", ids[1])
            .expect("first alias"),
        ids[0]
    );
    add(
        &mut store,
        "a",
        inbox,
        5,
        "bridge-two@example.test",
        &["c@example.test", "a@example.test"],
        5,
    );
    group(&mut store, "a");
    drop(store);
    let store = Store::open(root.path()).expect("restart");
    for id in ids {
        assert_eq!(
            store.resolve_conversation("a", id).expect("stable alias"),
            ids[0]
        );
    }
    let mut aliases = store
        .merged_conversations(&["a".into()], &ids)
        .expect("merged identities only");
    aliases.sort_unstable();
    assert_eq!(aliases, [(ids[1], ids[0]), (ids[2], ids[0])]);
    assert_eq!(
        store
            .merged_conversations(&["b".into()], &ids)
            .expect("other account"),
        []
    );
    assert!(matches!(
        store.merged_conversations(&["a".into()], &[1; 101]),
        Err(Error::InvalidInput)
    ));
    assert!(matches!(
        store.resolve_conversation("b", ids[0]),
        Err(Error::MissingMessage)
    ));
    assert_eq!(
        store
            .conversation_page(&PageRequest::newest(vec!["a".into()], Scope::Inbox))
            .expect("grouped")
            .len(),
        1
    );
}
#[test]
fn mail_arriving_meanwhile_keeps_groups_and_only_older_results_are_refused() {
    let (_root, mut store, inbox, _, _) = setup();
    let first = add(&mut store, "a", inbox, 1, "first@example.test", &[], 1);
    let old = store
        .conversation_snapshot("a")
        .expect("snapshot")
        .expect("stale");
    let groups = crate::threads::project(&old.messages).expect("groups");
    add(
        &mut store,
        "a",
        inbox,
        2,
        "reply@example.test",
        &["first@example.test"],
        2,
    );
    // Mail arriving meanwhile does not undo the grouping of what was already there.
    store
        .commit_conversations(&old, &groups)
        .expect("older mail");
    let current = store
        .conversation_snapshot("a")
        .expect("snapshot")
        .expect("stale");
    assert!(matches!(
        store.commit_conversations(
            &current,
            &Groups {
                groups: vec![vec![first]]
            }
        ),
        Err(Error::InvalidInput)
    ));
    assert_eq!(
        store
            .conversation_page(&PageRequest::newest(vec!["a".into()], Scope::Inbox))
            .expect("the reply is not grouped yet")
            .len(),
        2
    );
    group(&mut store, "a");
    assert!(matches!(
        store.commit_conversations(&old, &groups),
        Err(Error::OperationConflict)
    ));
    add(&mut store, "a", inbox, 3, "other@example.test", &[], 3);
    assert_eq!(
        store
            .conversation_page(&PageRequest::newest(vec!["a".into()], Scope::Inbox))
            .expect("groups remain while mail arrives")
            .len(),
        2
    );
    assert_eq!(
        store
            .conversation_page(&PageRequest::newest(vec!["a".into()], Scope::Inbox))
            .expect("grouped")
            .len(),
        2
    );
}
#[test]
fn a_bounded_member_page_always_contains_the_selected_message() {
    let (_root, mut store, inbox, _, _) = setup();
    let mut ids = Vec::new();
    for uid in 1..=205 {
        ids.push(add(
            &mut store,
            "a",
            inbox,
            uid,
            &format!("{uid}@large.test"),
            &["missing@large.test"],
            i64::from(uid),
        ));
    }
    group(&mut store, "a");
    let members = store.conversation_messages("a", ids[0]).expect("members");
    assert_eq!(members.len(), 200);
    assert_eq!(members.first().expect("selected member").id, ids[0]);
    assert_eq!(members.last().expect("latest member").id, ids[204]);
    assert!(!members.iter().any(|message| message.id == ids[1]));
    let row = store
        .conversation_page(&PageRequest::newest(vec!["a".into()], Scope::Inbox))
        .expect("inbox")
        .remove(0);
    assert_eq!(
        row.cached_messages, 205,
        "counts describe the complete cache"
    );
}
#[test]
fn splitting_preserves_only_one_old_identity_and_deleted_roots_do_not_erase_surviving_thread_ids() {
    let (_root, mut store, inbox, _, _) = setup();
    let a = add(&mut store, "a", inbox, 1, "a@example.test", &[], 1);
    let b = add(
        &mut store,
        "a",
        inbox,
        2,
        "b@example.test",
        &["a@example.test"],
        2,
    );
    group(&mut store, "a");
    let old = identity(&store, "a", a);
    store
        .connection
        .execute(
            "DELETE FROM memberships WHERE account_id='a' AND message_id=?1",
            [a],
        )
        .expect("retire fixture memberships");
    store
        .connection
        .execute("DELETE FROM messages WHERE id=?1", [a])
        .expect("purge fixture root");
    group(&mut store, "a");
    assert_eq!(identity(&store, "a", b), old);
    let c = add(
        &mut store,
        "a",
        inbox,
        3,
        "c@example.test",
        &["b@example.test"],
        3,
    );
    group(&mut store, "a");
    store
        .connection
        .execute(
            "UPDATE messages SET thread_references='[]',thread_parent=NULL WHERE id=?1",
            [c],
        )
        .expect("changed ancestry fixture");
    group(&mut store, "a");
    assert_eq!(identity(&store, "a", b), old);
    assert_ne!(identity(&store, "a", c), old);
    assert_eq!(
        store
            .resolve_conversation("a", old)
            .expect("old identity stays valid"),
        old
    );
}

/// A list has to show the mail of an account that is too large to be grouped.
#[test]
fn an_account_which_cannot_be_grouped_is_no_error() {
    let (_root, mut store, inbox, ..) = setup();
    add(&mut store, "a", inbox, 1, "one@example.test", &[], 1);
    let too_much = "x".repeat(crate::threads::MAX_INPUT_BYTES);
    store
        .connection
        .execute(
            "UPDATE messages SET thread_references=?1,thread_routing_valid=1",
            [too_much],
        )
        .expect("references");
    assert!(
        store
            .conversation_snapshot("a")
            .expect("no error")
            .is_none()
    );
}
