use core::num::NonZeroU32;

use super::super::{
    folders::FolderRole,
    mailbox::{Flags, Membership},
};
use super::*;

const DAY: i64 = 86_400;
const NOW: i64 = 1000 * DAY;

struct Fixture {
    _root: tempfile::TempDir,
    store: Store,
    uid: u32,
}

impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().expect("fixture");
        let mut store = Store::open(root.path()).expect("open");
        store.ensure_account("a").expect("account");
        store
            .bind_mailbox_context("a", &"a".repeat(64))
            .expect("context");
        Self {
            _root: root,
            store,
            uid: 0,
        }
    }

    fn folder(&mut self, name: &str) -> i64 {
        let id = self
            .store
            .ensure_folder("a", name, name == "INBOX")
            .expect("folder")
            .id;
        self.store
            .select_folder("a", id, NonZeroU32::new(42).expect("namespace"))
            .expect("generation");
        id
    }

    fn mail(&mut self, folder: i64, received_at: i64, headers: &str) {
        self.uid += 1;
        self.store
            .cache_message(
                "a",
                Membership {
                    folder,
                    uid_validity: NonZeroU32::new(42).expect("namespace"),
                    uid: NonZeroU32::new(self.uid).expect("UID"),
                    flags: Flags::default(),
                },
                received_at,
                None,
                format!(
                    "{headers}\r\nSubject: Synthetic\r\nMessage-ID: <{}@example.test>\r\n\r\nBody.",
                    self.uid
                )
                .as_bytes(),
            )
            .expect("message");
    }

    fn mailboxes(&self) -> Vec<String> {
        self.store
            .people(&["a".to_owned()], NOW)
            .expect("people")
            .iter()
            .map(Person::mailbox)
            .collect()
    }
}

#[test]
fn people_the_reader_writes_to_come_before_those_who_only_write() {
    let mut fixture = Fixture::new();
    let (inbox, sent, junk) = (
        fixture.folder("INBOX"),
        fixture.folder("Sent"),
        fixture.folder("Junk"),
    );
    fixture
        .store
        .assign_folder_roles(
            "a",
            &[
                ("Sent".to_owned(), FolderRole::Sent),
                ("Junk".to_owned(), FolderRole::Junk),
            ],
        )
        .expect("roles");
    for day in 0..5 {
        fixture.mail(
            inbox,
            NOW - day * DAY,
            "From: Weekly <news@example.test>\r\nTo: me@example.test",
        );
    }
    fixture.mail(
        inbox,
        NOW - DAY,
        "From: No Reply <no-reply@example.test>\r\nTo: me@example.test",
    );
    fixture.mail(
        junk,
        NOW,
        "From: Prize <prize@example.test>\r\nTo: me@example.test",
    );
    fixture.mail(
        sent,
        NOW - 700 * DAY,
        "From: me@example.test\r\nTo: Old Friend <old@example.test>",
    );
    fixture.mail(
        sent,
        NOW - 3 * DAY,
        "From: me@example.test\r\nTo: Ada <ADA@example.test>\r\nCc: bob@example.test",
    );
    // The name the reader wrote stays, and one address in two spellings is one person.
    fixture.mail(
        inbox,
        NOW - 2 * DAY,
        "From: \"Rossi, Ada\" <ada@example.test>\r\nTo: me@example.test",
    );
    assert_eq!(
        fixture.mailboxes(),
        [
            "Ada <ADA@example.test>",
            "bob@example.test",
            "Weekly <news@example.test>",
            "Old Friend <old@example.test>",
        ]
    );
}

#[test]
fn other_accounts_and_an_empty_store_offer_nobody() {
    let mut fixture = Fixture::new();
    assert_eq!(fixture.mailboxes().len(), 0);
    let inbox = fixture.folder("INBOX");
    fixture.mail(inbox, NOW, "From: Ada <ada@example.test>");
    let others = fixture
        .store
        .people(&["b".to_owned()], NOW)
        .expect("people");
    assert_eq!(others.len(), 0);
}
