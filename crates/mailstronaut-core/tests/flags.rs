//! Offline coalescing, exact membership scope and callback fencing.

use core::num::NonZeroU32;

use mailstronaut_core::store::{
    Error, Store,
    browse::{PageRequest, Scope},
    flags::{Attempt, Confirmed},
    mailbox::{Flags, Membership, Summary},
};
use mailstronaut_mail::imap::{FlagChange, Metadata};

const CONTEXT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const OTHER: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const RAW:&[u8]=b"From: sender@example.test\r\nTo: reader@example.test\r\nMessage-ID: <flags@example.test>\r\nSubject: Flags fixture\r\n\r\nOffline synthetic body.\r\n";
const fn nz(value: u32) -> NonZeroU32 {
    NonZeroU32::new(value).expect("nonzero")
}
fn setup() -> (tempfile::TempDir, Store, i64, i64) {
    let root = tempfile::tempdir().expect("profile");
    let mut store = Store::open(root.path()).expect("store");
    store.ensure_account("a").expect("account");
    store.ensure_account("b").expect("other account");
    store
        .bind_mailbox_context("a", CONTEXT)
        .expect("authenticated context");
    let folder = store.ensure_folder("a", "INBOX", true).expect("folder").id;
    store.select_folder("a", folder, nz(42)).expect("namespace");
    let mut message = 0;
    for uid in [11, 12] {
        message = store
            .cache_message(
                "a",
                Membership {
                    folder,
                    uid_validity: nz(42),
                    uid: nz(uid),
                    flags: Flags::default(),
                },
                100,
                None,
                RAW,
            )
            .expect("cache exact copies");
    }
    (root, store, message, folder)
}
/// What the inbox holds, newest first.
fn inbox_rows(store: &Store, accounts: &[&str]) -> Vec<Summary> {
    let accounts = accounts.iter().map(|&account| account.into()).collect();
    store
        .conversation_page(&PageRequest::newest(accounts, Scope::Inbox))
        .expect("inbox")
        .into_iter()
        .map(|row| row.latest)
        .collect()
}
/// How many of an account's changes are in this state.
fn changes(root: &tempfile::TempDir, account: &str, state: &str) -> u32 {
    rusqlite::Connection::open(root.path().join("mail.sqlite3"))
        .and_then(|database| {
            database.query_row(
                "SELECT COUNT(*) FROM pending_operations WHERE account_id=?1 AND state=?2",
                [account, state],
                |row| row.get(0),
            )
        })
        .expect("inspect")
}
fn observation(uid: u32, seen: bool, starred: bool) -> Metadata {
    Metadata {
        uid: nz(uid),
        size: u32::try_from(RAW.len()).expect("size"),
        received_at: 100,
        seen,
        starred,
        gmail_id: None,
    }
}
/// What the server says about the messages of an attempt.
fn shown(attempt: &Attempt, seen: bool, starred: bool) -> Vec<Metadata> {
    let uids = attempt.uids();
    uids.iter()
        .map(|uid| observation(uid.get(), seen, starred))
        .collect()
}
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "One regression follows the same originals through copy coalescing, exact folder/UID acknowledgement and server namespace replacement."
)]
fn explicit_read_targets_current_copies_and_sent_original_without_marking_siblings() {
    use mailstronaut_core::store::browse::Scope;
    let (root, mut store, original, _) = setup();
    let archive = store
        .ensure_folder("a", "Archive", false)
        .expect("archive")
        .id;
    let sent = store.ensure_folder("a", "Sent", false).expect("sent").id;
    for folder in [archive, sent] {
        store.select_folder("a", folder, nz(42)).expect("select");
    }
    let copy = store
        .cache_message(
            "a",
            Membership {
                folder: archive,
                uid_validity: nz(42),
                uid: nz(7),
                flags: Flags::default(),
            },
            100,
            None,
            RAW,
        )
        .expect("canonical archive copy");
    assert_eq!(copy, original);
    let sent_raw = b"From: reader@example.test\r\nTo: sender@example.test\r\nMessage-ID: <sent@example.test>\r\nSubject: Sent original\r\n\r\nSynthetic sent original.\r\n";
    let sent_message = store
        .cache_message(
            "a",
            Membership {
                folder: sent,
                uid_validity: nz(42),
                uid: nz(9),
                flags: Flags::default(),
            },
            101,
            None,
            sent_raw,
        )
        .expect("sent original");
    let sibling = store
        .cache_message(
            "a",
            Membership {
                folder: sent,
                uid_validity: nz(42),
                uid: nz(10),
                flags: Flags::default(),
            },
            102,
            None,
            b"Message-ID: <sibling@example.test>\r\n\r\nUnread sibling.",
        )
        .expect("unread sibling");
    store
        .set_flag("a", original, FlagChange::Seen, true, CONTEXT)
        .expect("explicit read");
    store
        .set_flag("a", sent_message, FlagChange::Seen, true, CONTEXT)
        .expect("explicit Sent read");
    let rows = store
        .conversation_page(&PageRequest::newest(
            vec!["a".into()],
            Scope::Account("a".into()),
        ))
        .expect("all cached originals");
    assert!(
        rows.iter()
            .filter(|row| [original, sent_message].contains(&row.latest.id))
            .all(|row| row.latest.seen)
    );
    assert!(
        !rows
            .iter()
            .find(|row| row.latest.id == sibling)
            .expect("sibling")
            .latest
            .seen
    );
    let mut targets = Vec::new();
    while let Some(attempt) = store.begin_flags("a", CONTEXT).expect("claim") {
        let uids = attempt.uids();
        targets.extend(uids.iter().map(|uid| (attempt.folder.clone(), uid.get())));
        assert_eq!(attempt.validity, nz(42));
        store
            .confirm_flags(&attempt, &shown(&attempt, true, false))
            .expect("exact namespace acknowledgement");
    }
    targets.sort();
    assert_eq!(
        targets,
        [
            ("Archive".into(), 7),
            ("INBOX".into(), 11),
            ("INBOX".into(), 12),
            ("Sent".into(), 9)
        ]
    );
    store
        .select_folder("a", sent, nz(43))
        .expect("server replaces UID namespace");
    assert!(matches!(
        store.set_flag("a", sent_message, FlagChange::Seen, false, CONTEXT),
        Err(Error::MissingMessage)
    ));
    assert_eq!(changes(&root, "b", "pending"), 0);
}
#[test]
fn offline_flags_overlay_all_inbox_copies_and_survive_restart_without_touching_other_accounts() {
    let (root, mut store, message, _) = setup();
    assert!(matches!(
        store.set_flag("b", message, FlagChange::Seen, true, CONTEXT),
        Err(Error::StaleMailbox)
    ));
    store
        .set_flag("a", message, FlagChange::Seen, true, CONTEXT)
        .expect("local read");
    store
        .set_flag("a", message, FlagChange::Starred, true, CONTEXT)
        .expect("local star");
    let rows = inbox_rows(&store, &["a"]);
    assert!(rows[0].seen && rows[0].starred);
    assert_eq!(changes(&root, "a", "pending"), 4);
    assert_eq!(changes(&root, "b", "pending"), 0);
    drop(store);
    let store = Store::open(root.path()).expect("restart");
    assert_eq!(inbox_rows(&store, &["a"]), rows);
}
#[test]
fn opposite_edit_while_submitted_survives_old_ack_and_stale_callback_cannot_complete_new_attempt() {
    let (_root, mut store, message, _) = setup();
    store
        .set_flag("a", message, FlagChange::Seen, true, CONTEXT)
        .expect("read");
    let first = store
        .begin_flags("a", CONTEXT)
        .expect("claim")
        .expect("first");
    assert!(matches!(
        store.begin_flags("a", CONTEXT),
        Err(Error::OperationConflict)
    ));
    store
        .set_flag("a", message, FlagChange::Seen, false, CONTEXT)
        .expect("newer unread");
    store
        .confirm_flags(&first, &shown(&first, true, true))
        .expect("old ack");
    assert!(!inbox_rows(&store, &["a"])[0].seen);
    let newer = store
        .begin_flags("a", CONTEXT)
        .expect("claim newer")
        .expect("newer");
    assert!(!newer.desired);
    assert!(matches!(
        store.confirm_flags(&first, &shown(&first, true, true)),
        Err(Error::OperationConflict)
    ));
    store
        .confirm_flags(&newer, &shown(&newer, false, true))
        .expect("new ack");
    let second = store
        .begin_flags("a", CONTEXT)
        .expect("claim remaining copy")
        .expect("second");
    store
        .confirm_flags(&second, &shown(&second, false, false))
        .expect("copy ack");
    assert!(store.begin_flags("a", CONTEXT).expect("drained").is_none());
    let row = &inbox_rows(&store, &["a"])[0];
    assert!(!row.seen && row.starred);
}
#[test]
fn a_mark_that_fails_once_waits_for_the_next_pass_and_then_goes_alone() {
    let (root, mut store, message, _) = setup();
    store
        .set_flag("a", message, FlagChange::Seen, true, CONTEXT)
        .expect("read");
    let both = store
        .begin_flags("a", CONTEXT)
        .expect("claim")
        .expect("both copies");
    assert_eq!(both.uids(), [nz(11), nz(12)]);
    // An answer that shows the old value is no success.
    let mixed = [observation(11, false, false), observation(12, true, false)];
    assert_eq!(
        store.confirm_flags(&both, &mixed).expect("answer"),
        Confirmed {
            done: 1,
            refused: 1
        }
    );
    assert_eq!(changes(&root, "a", "failed"), 1);
    assert!(
        store
            .begin_flags("a", CONTEXT)
            .expect("nothing is tried twice in one pass")
            .is_none()
    );
    // Another mark is not held up by it, nor sent with it.
    store.retry_flags("a", CONTEXT).expect("next pass");
    store
        .set_flag("a", message, FlagChange::Starred, true, CONTEXT)
        .expect("star");
    let stars = store.begin_flags("a", CONTEXT).expect("claim");
    let stars = stars.expect("stars");
    assert_eq!((stars.flag, stars.uids().len()), (FlagChange::Starred, 2));
    store.fail_flags(&stars, false).expect("failed");
    let retry = store.begin_flags("a", CONTEXT).expect("claim");
    let retry = retry.expect("the failed one");
    assert_eq!((retry.flag, retry.uids()), (FlagChange::Seen, vec![nz(11)]));
    assert!(matches!(
        store.fail_flags(&both, false),
        Err(Error::OperationConflict)
    ));
    // The answer to an attempt can get lost here too, when the database is busy.
    store.retry_flags("a", CONTEXT).expect("next pass");
    let again = store.begin_flags("a", CONTEXT).expect("claim");
    assert_eq!(again.expect("taken up again").uids().len(), 1);
}
#[test]
fn marking_a_place_as_read_takes_the_copies_of_its_mail_along_and_nothing_else() {
    let (root, mut store, _, _) = setup();
    let mut add = |name: &str, uid: u32, id: &str| {
        let folder = store
            .ensure_folder("a", name, name == "INBOX")
            .expect("folder")
            .id;
        store.select_folder("a", folder, nz(42)).expect("select");
        let place = Membership {
            folder,
            uid_validity: nz(42),
            uid: nz(uid),
            flags: Flags::default(),
        };
        let raw = format!("Message-ID: <{id}@example.test>\r\n\r\nWords.");
        store
            .cache_message("a", place, 100, None, raw.as_bytes())
            .expect("message");
        folder
    };
    let lists = add("Lists", 1, "both");
    add("INBOX", 13, "both");
    add("Lists", 2, "list only");
    let accounts = ["a".to_owned()];
    let place = Scope::Folder {
        account: "a".into(),
        folder: lists,
    };
    let unread = |store: &Store, scope: &Scope| store.unread_in(&accounts, scope).expect("count");
    assert_eq!(
        (unread(&store, &place), unread(&store, &Scope::Inbox)),
        (2, 2)
    );
    assert!(store.mark_all_read("b", &place, CONTEXT).is_err());
    let marked = store.mark_all_read("a", &place, CONTEXT).expect("read");
    assert_eq!(marked, 2);
    assert_eq!(
        (unread(&store, &place), unread(&store, &Scope::Inbox)),
        (0, 1)
    );
    assert_eq!(changes(&root, "a", "pending"), 3, "one is in two folders");
    let mut commands = 0;
    while let Some(attempt) = store.begin_flags("a", CONTEXT).expect("claim") {
        store
            .confirm_flags(&attempt, &shown(&attempt, true, false))
            .expect("answer");
        commands += 1;
    }
    assert_eq!(commands, 2, "one for each folder");
    assert_eq!(store.mark_all_read("a", &place, CONTEXT).expect("again"), 0);
}
#[test]
fn changed_server_or_uid_namespace_retires_old_work_without_rebinding_identical_uid_numbers() {
    let (root, mut store, message, folder) = setup();
    store
        .set_flag("a", message, FlagChange::Seen, true, CONTEXT)
        .expect("read");
    let first = store
        .begin_flags("a", CONTEXT)
        .expect("claim")
        .expect("first");
    assert!(
        store
            .bind_mailbox_context("a", OTHER)
            .expect("new authenticated server")
    );
    store
        .select_folder("a", folder, nz(42))
        .expect("same numeric namespace on different server");
    assert!(matches!(
        store.confirm_flags(&first, &shown(&first, true, false)),
        Err(Error::OperationConflict)
    ));
    assert!(
        store
            .begin_flags("a", OTHER)
            .expect("no old UID replay")
            .is_none()
    );
    assert!(matches!(
        store.set_flag("a", message, FlagChange::Seen, true, OTHER),
        Err(Error::MissingMessage)
    ));
    assert_eq!(changes(&root, "a", "conflict"), 2);
    assert!(
        store.message("a", message).is_ok(),
        "original/user state retained"
    );
}
#[tokio::test]
async fn only_the_exclusive_owner_recovers_interrupted_idempotent_flags() {
    let (root, mut store, message, _) = setup();
    store
        .set_flag("a", message, FlagChange::Starred, true, CONTEXT)
        .expect("star");
    let old = store
        .begin_flags("a", CONTEXT)
        .expect("claim")
        .expect("old");
    let mut independent = Store::open(root.path()).expect("independent integrity reader");
    assert!(matches!(
        independent.begin_flags("a", CONTEXT),
        Err(Error::OperationConflict)
    ));
    drop(independent);
    drop(store);
    let owner = mailstronaut_core::worker::Worker::open(root.path().to_owned())
        .await
        .expect("exclusive recovery");
    let handle = owner.handle();
    let claim = async || {
        let claimed = handle.begin_flags("a".into(), CONTEXT.into()).await;
        claimed.expect("claim").expect("a star")
    };
    // One at a time, as one of them may be what ended the program.
    let first = claim().await;
    assert_eq!(first.uids(), old.uids()[..1]);
    handle.fail_flags(first, false).await.expect("refused");
    let second = claim().await;
    assert_eq!(second.uids(), old.uids()[1..]);
    assert_eq!(second.flag, FlagChange::Starred);
    owner.shutdown().await.expect("shutdown");
}

#[test]
fn changed_server_cannot_reuse_provider_ids_to_replace_originals_or_user_state() {
    use core::num::NonZeroU64;
    use mailstronaut_core::store::mailbox::GmailId;
    let root = tempfile::tempdir().expect("profile");
    let mut store = Store::open(root.path()).expect("store");
    store.ensure_account("a").expect("account");
    store
        .bind_mailbox_context("a", CONTEXT)
        .expect("old server");
    let folder = store.ensure_folder("a", "INBOX", true).expect("folder").id;
    store.select_folder("a", folder, nz(42)).expect("namespace");
    let membership = Membership {
        folder,
        uid_validity: nz(42),
        uid: nz(11),
        flags: Flags::default(),
    };
    let provider = Some(GmailId(NonZeroU64::new(123).expect("provider ID")));
    let old = store
        .cache_message("a", membership, 100, provider, RAW)
        .expect("old original");
    let db = rusqlite::Connection::open(root.path().join("mail.sqlite3")).expect("user state");
    db.execute(
        "INSERT INTO reminders(id,message_id,due_at,state) VALUES('keep',?1,123,'pending')",
        [old],
    )
    .expect("reminder");
    store
        .bind_mailbox_context("a", OTHER)
        .expect("different authenticated server");
    store
        .select_folder("a", folder, nz(42))
        .expect("same numeric generation");
    let different=b"From: other@example.test\r\nSubject: Different account original\r\nMessage-ID: <other@example.test>\r\n\r\nDifferent synthetic content.\r\n";
    let new = store
        .cache_message("a", membership, 101, provider, different)
        .expect("reused numeric provider ID");
    assert_ne!(old, new);
    assert_eq!(
        store
            .message("a", old)
            .expect("retained original")
            .headers
            .subject
            .as_deref(),
        Some("Flags fixture")
    );
    assert_eq!(
        store
            .message("a", new)
            .expect("new original")
            .headers
            .subject
            .as_deref(),
        Some("Different account original")
    );
    assert_eq!(
        db.query_row(
            "SELECT message_id FROM reminders WHERE id='keep'",
            [],
            |row| row.get::<_, i64>(0)
        )
        .expect("retained reminder"),
        old
    );
}
