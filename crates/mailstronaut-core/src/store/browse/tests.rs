use super::*;
use crate::{
    store::{
        folders::FolderRole,
        mailbox::{Flags, Membership},
        moves::Source,
    },
    threads,
};
use core::num::NonZeroU32;
use mailstronaut_mail::imap::FlagChange;
fn cache(store: &mut Store, account: &str, folder: i64, uid: u32, parent: bool, body: &str) -> i64 {
    let raw = format!(
        "From: Named Sender <sender@example.test>\r\nTo: reader@example.test\r\nSubject: Café dossier\r\nMessage-ID: <{uid}@{account}.test>\r\nReferences: <root@{account}.test>\r\n\r\n{body}"
    );
    store
        .cache_message(
            account,
            Membership {
                folder,
                uid_validity: NonZeroU32::new(42).expect("namespace"),
                uid: NonZeroU32::new(uid).expect("UID"),
                flags: Flags {
                    seen: parent,
                    starred: false,
                },
            },
            i64::from(uid),
            None,
            raw.as_bytes(),
        )
        .expect("message")
}
fn project(store: &mut Store, account: &str) {
    let snapshot = store
        .conversation_snapshot(account)
        .expect("snapshot")
        .expect("stale");
    let groups = threads::project(&snapshot.messages).expect("synthetic grouping");
    store
        .commit_conversations(&snapshot, &groups)
        .expect("commit");
}
fn fixture() -> (tempfile::TempDir, Store, [i64; 4], [i64; 1]) {
    let root = tempfile::tempdir().expect("profile");
    let mut store = Store::open(root.path()).expect("store");
    for account in ["a", "b"] {
        store.ensure_account(account).expect("account");
    }
    let inbox = store.ensure_folder("a", "INBOX", true).expect("inbox").id;
    let sent = store.ensure_folder("a", "Sent", false).expect("sent").id;
    let other = store.ensure_folder("b", "INBOX", true).expect("other").id;
    for (account, folder) in [("a", inbox), ("a", sent), ("b", other)] {
        store
            .select_folder(account, folder, NonZeroU32::new(42).expect("namespace"))
            .expect("select");
    }
    let needle = cache(&mut store, "a", inbox, 1, false, "Needle questionnaire");
    let latest = cache(&mut store, "a", inbox, 2, false, "Later ordinary reply");
    let ancestor = cache(&mut store, "a", sent, 3, true, "Private sent marker");
    let foreign = cache(
        &mut store,
        "b",
        other,
        4,
        false,
        "Needle other-account marker",
    );
    project(&mut store, "a");
    project(&mut store, "b");
    (root, store, [needle, latest, ancestor, foreign], [sent])
}
/// A page of what these words find, or of everything.
fn page(
    accounts: &[String],
    scope: &Scope,
    query: &str,
    after: Option<Cursor>,
    limit: u32,
) -> PageRequest {
    PageRequest {
        query: query.into(),
        after,
        limit,
        ..PageRequest::newest(accounts.to_vec(), scope.clone())
    }
}

#[test]
fn metadata_filters_select_matching_originals_without_clearing_unread_siblings() {
    let (_root, store, [needle, latest, _, foreign], _) = fixture();
    for hits in [None, Some(vec![foreign, latest, needle])] {
        let mut request = PageRequest {
            accounts: vec!["a".into(), "b".into()],
            scope: Scope::Inbox,
            query: String::new(),
            hits,
            sources: None,
            filter: SearchFilter {
                received_from: Some(1),
                received_before: Some(2),
                sender: "SENDER@EXAMPLE.TEST".into(),
                unread: false,
            },
            reading: None,
            after: None,
            limit: 100,
        };
        let rows = store.conversation_page(&request).expect("filtered read");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].latest.id, needle);
        assert_eq!(rows[0].latest.sender, "Named Sender");
        assert_eq!(rows[0].unread, 2, "unmatched sibling still unread");
        assert!(!rows[0].latest.seen);
        request.filter.received_from = Some(2);
        assert!(
            store.conversation_page(&request).is_err(),
            "empty/reversed interval rejected"
        );
        request.filter = SearchFilter {
            sender: "sender%_@example.test".into(),
            ..SearchFilter::default()
        };
        assert!(
            store
                .conversation_page(&request)
                .expect("literal sender")
                .is_empty(),
            "wildcards are literal"
        );
        request.filter.sender = "reader@example.test".into();
        assert!(
            store
                .conversation_page(&request)
                .expect("recipient")
                .is_empty(),
            "a From restriction never matches To"
        );
    }
}

#[test]
fn sender_only_filters_page_and_scope_without_hiding_thread_members() {
    let (_root, store, [needle, latest, ancestor, foreign], _) = fixture();
    let mut request = PageRequest {
        accounts: vec!["a".into(), "b".into()],
        scope: Scope::Inbox,
        query: String::new(),
        hits: None,
        sources: None,
        filter: SearchFilter {
            sender: "SENDER@EXAMPLE.TEST".into(),
            ..SearchFilter::default()
        },
        reading: None,
        after: None,
        limit: 1,
    };
    let first = store.conversation_page(&request).expect("first");
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].latest.id, foreign);
    request.after = Some(Cursor {
        received_at: first[0].latest.received_at,
        message_id: foreign,
    });
    let second = store.conversation_page(&request).expect("second");
    assert_eq!(second.len(), 1);
    assert_eq!(second[0].latest.id, latest);
    assert_eq!(second[0].unread, 2);
    request.after = None;
    request.scope = Scope::Account("a".into());
    assert_eq!(
        store.conversation_page(&request).expect("scope")[0]
            .latest
            .id,
        ancestor
    );
    request.query = "Needle".into();
    assert_eq!(
        store.conversation_page(&request).expect("query")[0]
            .latest
            .id,
        needle
    );
    request.filter.received_from = Some(2);
    assert!(
        store
            .conversation_page(&request)
            .expect("same original")
            .is_empty(),
        "text and date must match the same original, not separate thread members"
    );
}

#[test]
fn local_search_opens_a_matching_member_and_respects_account_folder_and_namespace() {
    let (_root, store, [needle, latest, ancestor, foreign], [sent]) = fixture();
    let accounts = vec!["a".into(), "b".into()];
    let results = store
        .conversation_page(&page(&accounts, &Scope::Inbox, "needle", None, 100))
        .expect("search");
    assert_eq!(results.len(), 2);
    assert_eq!(results[0].latest.id, foreign);
    assert_eq!(results[1].latest.id, needle);
    assert_eq!(
        results[1].unread, 2,
        "counts include the nonmatching sibling"
    );
    assert_eq!(
        store
            .conversation_page(&page(&accounts, &Scope::Inbox, "", None, 100))
            .expect("latest")[1]
            .latest
            .id,
        latest
    );
    let result = store
        .conversation_page(&page(
            &accounts,
            &Scope::Account("a".into()),
            "sent marker",
            None,
            100,
        ))
        .expect("account search");
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].latest.id, ancestor);
    assert!(!result[0].latest.inbox);
    assert_eq!(
        store
            .conversation_page(&page(&accounts, &Scope::Inbox, "sent marker", None, 100))
            .expect("inbox excludes Sent"),
        Vec::new()
    );
    let scope = Scope::Folder {
        account: "a".into(),
        folder: sent,
    };
    assert_eq!(
        store
            .conversation_page(&page(&accounts, &scope, "cafe", None, 100))
            .expect("Unicode search")[0]
            .latest
            .id,
        ancestor
    );
    assert!(matches!(
        store.conversation_page(&page(
            &["a".into()],
            &Scope::Account("b".into()),
            "",
            None,
            100
        )),
        Err(Error::InvalidInput)
    ));
    assert!(matches!(
        store.conversation_page(&page(
            &accounts,
            &Scope::Folder {
                account: "b".into(),
                folder: sent
            },
            "",
            None,
            100
        )),
        Err(Error::InvalidInput)
    ));
    assert_eq!(
        store.folders(&["a".into()]).expect("known folders").len(),
        2
    );
}

#[test]
fn search_forgets_a_replaced_folder_and_survives_a_restart() {
    let (root, mut store, [needle, ..], [sent]) = fixture();
    let accounts = vec!["a".into(), "b".into()];
    let scope = Scope::Folder {
        account: "a".into(),
        folder: sent,
    };
    store
        .select_folder("a", sent, NonZeroU32::new(43).expect("changed namespace"))
        .expect("retire old Sent");
    assert_eq!(
        store
            .conversation_page(&page(&accounts, &scope, "sent marker", None, 100))
            .expect("no stale membership"),
        Vec::new()
    );
    drop(store);
    let store = Store::open(root.path()).expect("offline restart");
    assert_eq!(
        store
            .conversation_page(&page(
                &["a".into()],
                &Scope::Inbox,
                "questionnaire",
                None,
                100
            ))
            .expect("persistent index")[0]
            .latest
            .id,
        needle
    );
}
#[test]
fn authenticated_catalog_keeps_wire_names_but_replaces_the_inbox_role() {
    let (_root, mut store, _, [sent]) = fixture();
    let names = ["Custom inbox", "&AMk-tudes", "INBOX", "Sent"].map(String::from);
    store
        .remember_folders("a", &names, "Custom inbox")
        .expect("catalog");
    let folders = store.folders(&["a".into(), "b".into()]).expect("folders");
    assert!(
        folders
            .iter()
            .any(|folder| folder.account == "a" && folder.name == "Custom inbox" && folder.inbox)
    );
    assert!(
        folders
            .iter()
            .any(|folder| folder.account == "a" && folder.name == "&AMk-tudes")
    );
    assert!(
        folders.iter().any(|folder| folder.account == "a"
            && folder.id == sent
            && folder.uid_validity.is_some())
    );
    assert!(
        !folders
            .iter()
            .any(|folder| folder.account == "a" && folder.name == "INBOX" && folder.inbox)
    );
    assert!(
        folders
            .iter()
            .any(|folder| folder.account == "b" && folder.inbox)
    );
    assert!(
        store
            .remember_folders("a", &["new".into(), "bad\r\nSELECT".into()], "INBOX")
            .is_err()
    );
    assert_eq!(
        store
            .folders(&["a".into(), "b".into()])
            .expect("unchanged catalog"),
        folders
    );
}
/// Everything the list shows for a row.
fn summary(row: &crate::store::conversations::Summary) -> impl PartialEq + core::fmt::Debug {
    (
        (
            row.latest.id,
            row.latest.account.clone(),
            row.latest.subject.clone(),
            row.latest.sender.clone(),
            row.latest.preview.clone(),
            row.latest.received_at,
        ),
        (
            row.latest.seen,
            row.latest.starred,
            row.latest.inbox,
            row.conversation,
            row.cached_messages,
            row.unread,
            row.starred,
            row.files,
        ),
    )
}

fn agree(store: &Store, accounts: &[String], scope: &Scope) {
    let everything = store.conversation_page(&page(accounts, scope, "", None, 100));
    let everything = everything.expect("page");
    let read = everything.iter().find(|row| row.unread == 0);
    // All mail, unread mail, and unread mail while something else is being read.
    let reading = read.map(|row| row.latest.id);
    for (unread, reading) in [(false, None), (true, None), (true, reading)] {
        agree_on(store, unread, reading, |after, limit| {
            page(accounts, scope, "", after, limit)
        });
    }
}

fn agree_on(
    store: &Store,
    unread: bool,
    reading: Option<i64>,
    page: impl Fn(Option<Cursor>, u32) -> PageRequest,
) {
    let page = |after, limit| {
        let mut page = page(after, limit);
        page.filter.unread = unread;
        page.reading = reading;
        page
    };
    let mut seen = 0;
    for limit in [100, 7] {
        let mut after = None;
        loop {
            let fast = store.conversation_page(&page(after, limit)).expect("page");
            let complete = store
                .page(&page(after, limit), &LITERAL_PAGE.sql(), None)
                .expect("complete");
            assert_eq!(
                fast.iter().map(summary).collect::<Vec<_>>(),
                complete.iter().map(summary).collect::<Vec<_>>(),
                "unread {unread} after {after:?}"
            );
            if unread {
                let read = fast.iter().filter(|row| row.unread == 0);
                seen += read.count();
            }
            let Some(last) = fast.last() else { break };
            after = Some(Cursor {
                received_at: last.latest.received_at,
                message_id: last.latest.id,
            });
        }
    }
    let expected = usize::from(reading.is_some()) * 2;
    assert_eq!(seen, expected, "only what is being read, for either limit");
}

/// Intentions that are not on the server yet change what the list shows.
fn add_pending_intentions(store: &mut Store, messages: &[(&str, i64)]) {
    const CONTEXT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    for (index, (account, id)) in messages.iter().enumerate() {
        match index % 11 {
            0 => store
                .set_flag(
                    account,
                    *id,
                    mailstronaut_mail::imap::FlagChange::Seen,
                    true,
                    CONTEXT,
                )
                .expect("read"),
            3 => store
                .set_flag(
                    account,
                    *id,
                    mailstronaut_mail::imap::FlagChange::Starred,
                    true,
                    CONTEXT,
                )
                .expect("star"),
            7 => {
                // A message with nothing left to move is fine here.
                _ = store.queue_move(account, *id, Source::Inbox, "Archive", CONTEXT);
            }
            _ => {}
        }
    }
}

#[test]
fn each_row_has_its_own_people_and_only_written_mail_names_its_recipients() {
    let root = tempfile::tempdir().expect("profile");
    let mut store = Store::open(root.path()).expect("store");
    store.ensure_account("a").expect("account");
    let namespace = NonZeroU32::new(42).expect("namespace");
    let mut shown = Vec::new();
    for name in ["INBOX", "Sent"] {
        let folder = store
            .ensure_folder("a", name, name == "INBOX")
            .expect("folder")
            .id;
        store
            .select_folder("a", folder, namespace)
            .expect("generation");
        store
            .assign_folder_roles("a", &[("Sent".into(), FolderRole::Sent)])
            .expect("role");
        for (uid, people) in (1..).zip([
            "From: Me <me@example.test>\r\nTo: Ada L. <ada@example.test>, bob@example.test\r\n",
            "Subject: From and for nobody\r\n",
            "From: Cleo <cleo@example.test>\r\nTo: Dan <dan@example.test>\r\n",
        ]) {
            let place = Membership {
                folder,
                uid_validity: namespace,
                uid: NonZeroU32::new(uid).expect("UID"),
                flags: Flags::default(),
            };
            let mail = format!("{people}Message-ID: <{name}{uid}@example.test>\r\n\r\nHello");
            store
                .cache_message("a", place, i64::from(uid), None, mail.as_bytes())
                .expect("mail");
        }
        let scope = Scope::Folder {
            account: "a".into(),
            folder,
        };
        let rows = store
            .conversation_page(&page(&["a".into()], &scope, "", None, 10))
            .expect("page");
        shown.push(
            rows.into_iter()
                .map(|row| (row.latest.address, row.recipients))
                .collect::<Vec<_>>(),
        );
    }
    let of = |address: &str| Some(format!("{address}@example.test"));
    assert_eq!(
        shown,
        [
            [(of("cleo"), None), (None, None), (of("me"), None)],
            [
                (of("dan"), Some("Dan".to_owned())),
                (None, None),
                (of("ada"), Some("Ada L., bob@example.test".to_owned())),
            ],
        ]
    );
}

/// Random conversations, copies, ties, pending flags and moves in two accounts.
fn random_mailbox(seed: u64) -> (tempfile::TempDir, Store, Vec<(&'static str, i64)>) {
    use crate::store::folders::FolderRole;
    const CONTEXT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let root = tempfile::tempdir().expect("profile");
    let mut store = Store::open(root.path()).expect("store");
    let mut folders = Vec::new();
    for account in ["a", "b"] {
        store.ensure_account(account).expect("account");
        store
            .bind_mailbox_context(account, CONTEXT)
            .expect("context");
        for (name, inbox) in [("INBOX", true), ("Archive", false), ("Sent", false)] {
            let id = store
                .ensure_folder(account, name, inbox)
                .expect("folder")
                .id;
            store
                .select_folder(account, id, NonZeroU32::new(42).expect("namespace"))
                .expect("generation");
            folders.push((account, id));
        }
        store
            .assign_folder_roles(account, &[("Archive".into(), FolderRole::Archive)])
            .expect("role");
    }
    let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let mut messages = Vec::new();
    for uid in 1..=180_u32 {
        let (account, folder) = folders[usize::try_from(next() % 6).expect("index")];
        // Equal dates, so ties have to break the same way too.
        let received_at = i64::try_from(next() % 40).expect("date");
        let thread = next() % 12;
        let file = if next() % 6 == 0 {
            "Content-Type: application/pdf\r\nContent-Disposition: attachment; filename=a.pdf\r\n"
        } else {
            ""
        };
        let raw = format!(
            "From: sender@example.test\r\nTo: reader@example.test\r\nSubject: Thread {thread}\r\nMessage-ID: <{uid}@{account}.test>\r\nReferences: <root{thread}@{account}.test>\r\n{file}\r\nBody {uid}."
        );
        let flags = Flags {
            seen: next() % 3 == 0,
            starred: next() % 5 == 0,
        };
        let id = store
            .cache_message(
                account,
                Membership {
                    folder,
                    uid_validity: NonZeroU32::new(42).expect("namespace"),
                    uid: NonZeroU32::new(uid).expect("UID"),
                    flags,
                },
                received_at,
                None,
                raw.as_bytes(),
            )
            .expect("message");
        // Some originals have a second copy elsewhere with its own flags.
        if next() % 4 == 0 {
            let copy = folders
                .iter()
                .find(|(owner, other)| *owner == account && *other != folder)
                .expect("another folder");
            store
                .cache_message(
                    account,
                    Membership {
                        folder: copy.1,
                        uid_validity: NonZeroU32::new(42).expect("namespace"),
                        uid: NonZeroU32::new(uid + 1000).expect("UID"),
                        flags: Flags {
                            seen: next() % 2 == 0,
                            starred: false,
                        },
                    },
                    received_at,
                    None,
                    raw.as_bytes(),
                )
                .expect("copy");
        }
        messages.push((account, id));
    }
    project(&mut store, "a");
    // Leave account b with outdated groups on odd seeds, so it lists ungrouped.
    if seed.is_multiple_of(2) {
        project(&mut store, "b");
    }
    add_pending_intentions(&mut store, &messages);
    (root, store, folders)
}

#[test]
fn mail_cached_before_files_were_recorded_is_looked_at_once() {
    let (_root, store, _) = random_mailbox(5);
    let with_files = |store: &Store| {
        store
            .conversation_page(&page(
                &["a".into(), "b".into()],
                &Scope::Inbox,
                "",
                None,
                100,
            ))
            .expect("inbox")
            .iter()
            .filter(|row| row.files)
            .count()
    };
    let known = with_files(&store);
    assert!(known > 0);
    store
        .connection
        .execute("UPDATE messages SET files=NULL", [])
        .expect("older schema");
    assert_eq!(with_files(&store), 0);
    let mut rounds = 0;
    while store.look_for_files(50).expect("look") {
        rounds += 1;
    }
    assert_eq!((with_files(&store), rounds), (known, 4), "180 messages");
}

#[test]
fn page_without_a_search_agrees_with_the_complete_query() {
    for seed in [1_u64, 2, 3, 4] {
        let (_root, store, folders) = random_mailbox(seed);
        let accounts = ["a".to_owned(), "b".to_owned()];
        agree(&store, &accounts, &Scope::Inbox);
        agree(&store, &accounts, &Scope::Account("a".into()));
        agree(&store, &accounts, &Scope::Account("b".into()));
        for (account, folder) in &folders {
            agree(
                &store,
                &accounts,
                &Scope::Folder {
                    account: (*account).to_owned(),
                    folder: *folder,
                },
            );
        }
        agree(&store, &["a".to_owned()], &Scope::Inbox);
    }
}

#[test]
fn ranked_pages_keep_the_given_order_group_conversations_and_respect_scope() {
    let (_root, store, [needle, latest, ancestor, foreign], [sent]) = fixture();
    let accounts = ["a".to_owned(), "b".to_owned()];
    let page = |scope: &Scope, hits: &[i64], after, limit| {
        store
            .conversation_page(&PageRequest {
                hits: Some(hits.to_vec()),
                ..super::tests::page(&accounts, scope, "", after, limit)
            })
            .expect("ranked page")
            .into_iter()
            .map(|row| row.latest.id)
            .collect::<Vec<_>>()
    };
    let all = Scope::Inbox;
    // Account a's three messages are one conversation: one row, at its best-ranked member.
    assert_eq!(page(&all, &[latest, needle], None, 100), [latest]);
    assert_eq!(page(&all, &[needle, latest], None, 100), [needle]);
    // The given order wins, whatever the dates say.
    assert_eq!(page(&all, &[foreign, needle], None, 100), [foreign, needle]);
    assert_eq!(page(&all, &[needle, foreign], None, 100), [needle, foreign]);
    // Scope still applies, and is checked here rather than trusted from the index.
    let account = Scope::Account("a".into());
    assert_eq!(page(&account, &[foreign, needle], None, 100), [needle]);
    let folder = Scope::Folder {
        account: "a".into(),
        folder: sent,
    };
    assert_eq!(page(&folder, &[needle, ancestor], None, 100), [ancestor]);
    // Unknown IDs simply do not appear, and no hits means no rows.
    assert_eq!(page(&all, &[999_999, needle], None, 100), [needle]);
    assert_eq!(page(&all, &[], None, 100), Vec::<i64>::new());
    // Paging continues from the cursor's place in the order.
    assert_eq!(page(&all, &[foreign, needle], None, 1), [foreign]);
    let cursor = |message_id| {
        Some(Cursor {
            received_at: 0,
            message_id,
        })
    };
    assert_eq!(page(&all, &[foreign, needle], cursor(foreign), 1), [needle]);
    assert_eq!(
        page(&all, &[foreign, needle], cursor(needle), 1),
        Vec::<i64>::new()
    );
}

#[test]
fn unread_counts_follow_what_the_user_sees_in_each_folder() {
    const CONTEXT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let root = tempfile::tempdir().expect("fixture");
    let mut store = Store::open(root.path()).expect("open");
    // Binding resets folder generations, so it comes first.
    store.ensure_account("a").expect("account");
    store.bind_mailbox_context("a", CONTEXT).expect("context");
    let mut folder = |account: &str, name: &str, inbox: bool| {
        store.ensure_account(account).expect("account");
        let id = store
            .ensure_folder(account, name, inbox)
            .expect("folder")
            .id;
        store
            .select_folder(account, id, NonZeroU32::new(42).expect("namespace"))
            .expect("generation");
        id
    };
    let inbox = folder("a", "INBOX", true);
    let archive = folder("a", "Archive", false);
    let other = folder("b", "INBOX", true);
    store
        .assign_folder_roles("a", &[("Archive".into(), FolderRole::Archive)])
        .expect("role");
    let first = cache(&mut store, "a", inbox, 1, false, "one");
    cache(&mut store, "a", inbox, 2, false, "two");
    let third = cache(&mut store, "a", inbox, 3, false, "three");
    cache(&mut store, "a", inbox, 4, true, "already read");
    cache(&mut store, "a", archive, 5, false, "archived");
    cache(&mut store, "b", other, 1, false, "another account");
    let counts = |store: &Store, accounts: &[&str]| {
        let accounts: Vec<String> = accounts.iter().map(|&name| name.to_owned()).collect();
        let mut counts = store.unread_counts(&accounts).expect("counts");
        counts.sort_unstable();
        counts
    };
    assert_eq!(counts(&store, &["a"]), [(inbox, 3), (archive, 1)]);
    assert_eq!(
        counts(&store, &["a", "b"]),
        [(inbox, 3), (archive, 1), (other, 1)]
    );
    store
        .set_flag("a", first, FlagChange::Seen, true, CONTEXT)
        .expect("explicit read");
    assert_eq!(
        counts(&store, &["a"]),
        [(inbox, 2), (archive, 1)],
        "a read not yet on the server already counts as read"
    );
    store
        .queue_move("a", third, Source::Inbox, "Archive", CONTEXT)
        .expect("move");
    assert_eq!(
        counts(&store, &["a"]),
        [(inbox, 1), (archive, 1)],
        "a message being moved away no longer counts where it was"
    );
    store
        .select_folder("a", inbox, NonZeroU32::new(43).expect("namespace"))
        .expect("new generation");
    assert_eq!(
        counts(&store, &["a"]),
        [(archive, 1)],
        "copies from an old UIDVALIDITY are not current mail"
    );
}

#[test]
fn query_text_cannot_supply_fts_operators_or_sql() {
    let (_root, store, _, _) = fixture();
    let accounts = vec!["a".into(), "b".into()];
    assert_eq!(
        store
            .conversation_page(&page(
                &accounts,
                &Scope::Inbox,
                "needle OR missing",
                None,
                100
            ))
            .expect("literal OR"),
        Vec::new()
    );
    for query in [
        "\"",
        "*",
        "subject:needle",
        "needle) OR *",
        "' ; DELETE FROM messages; --",
    ] {
        let _literal = store
            .conversation_page(&page(&accounts, &Scope::Inbox, query, None, 100))
            .expect("punctuation stays literal");
    }
}
#[test]
fn local_search_is_bounded_and_pages_equal_dates_without_duplicates() {
    let root = tempfile::tempdir().expect("profile");
    let mut store = Store::open(root.path()).expect("store");
    store.ensure_account("a").expect("account");
    let folder = store.ensure_folder("a", "INBOX", true).expect("folder").id;
    store
        .select_folder("a", folder, NonZeroU32::new(42).expect("namespace"))
        .expect("select");
    for uid in 1..=12 {
        let id = cache(&mut store, "a", folder, uid, false, "Synthetic page");
        store
            .connection
            .execute(
                "UPDATE messages SET thread_references='[]',received_at=1 WHERE id=?1",
                [id],
            )
            .expect("independent messages with equal dates");
    }
    project(&mut store, "a");
    let mut after = None;
    let mut ids = Vec::new();
    loop {
        let page = store
            .conversation_page(&page(&["a".into()], &Scope::Inbox, "synthetic", after, 3))
            .expect("page");
        if page.is_empty() {
            break;
        }
        after = page.last().map(|row| row.latest.cursor());
        ids.extend(page.iter().map(|row| row.latest.id));
    }
    assert_eq!(ids.len(), 12);
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), 12);
    assert!(search_expression(&"x".repeat(1025)).is_err());
    assert!(search_expression(&"term ".repeat(33)).is_err());
    assert_eq!(search_expression(" \t ").expect("empty"), None);
}
