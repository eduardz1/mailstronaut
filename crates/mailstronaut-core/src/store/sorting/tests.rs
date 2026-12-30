use mailstronaut_config::Condition;

use super::*;
use crate::store::{
    folders::FolderRole,
    mailbox::{Flags, Membership},
};

const CONTEXT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const FORGE: &str = "List-Id: acme/api <1.api.acme.forge.example>\r\nSubject: Failed pipeline";

struct Fixture {
    _root: tempfile::TempDir,
    store: Store,
    inbox: i64,
    next: u32,
}

fn number(value: u32) -> NonZeroU32 {
    NonZeroU32::new(value).expect("not zero")
}

/// An inbox whose mail from UID 10 on is new.
fn fixture() -> Fixture {
    let root = tempfile::tempdir().expect("fixture");
    let mut store = Store::open(root.path()).expect("open");
    store.ensure_account("a").expect("account");
    store.bind_mailbox_context("a", CONTEXT).expect("context");
    let mut inbox = 0;
    for name in ["Forge", "Trash", "INBOX"] {
        inbox = store
            .ensure_folder("a", name, name == "INBOX")
            .expect("folder")
            .id;
        store.select_folder("a", inbox, number(1)).expect("UIDs");
    }
    let trash = [("Trash".into(), FolderRole::Trash)];
    store.assign_folder_roles("a", &trash).expect("role");
    store.sort_from(inbox, number(10)).expect("start");
    Fixture {
        _root: root,
        store,
        inbox,
        next: 10,
    }
}

impl Fixture {
    fn arrive(&mut self, headers: &str) -> i64 {
        self.next += 1;
        self.arrive_as(self.next, headers)
    }

    fn arrive_as(&mut self, uid: u32, headers: &str) -> i64 {
        let place = Membership {
            folder: self.inbox,
            uid_validity: number(1),
            uid: number(uid),
            flags: Flags::default(),
        };
        let raw = format!(
            "From: Forge <no-reply@forge.example>\r\nTo: me@example.test\r\nMessage-ID: <{uid}@forge.example>\r\n{headers}\r\n\r\nHello.\r\n"
        );
        (self.store)
            .cache_message("a", place, 1_000, None, raw.as_bytes())
            .expect("message")
    }

    /// The reader wrote a message with this Message-ID.
    fn has_sent(&mut self, id: &str) {
        let sent = (self.store.ensure_folder("a", "Sent", false)).expect("folder");
        self.store
            .select_folder("a", sent.id, number(1))
            .expect("UIDs");
        let roles = [("Sent".into(), FolderRole::Sent)];
        self.store.assign_folder_roles("a", &roles).expect("role");
        let place = Membership {
            folder: sent.id,
            uid_validity: number(1),
            uid: number(1),
            flags: Flags::default(),
        };
        let raw = format!("From: me@example.test\r\nMessage-ID: {id}\r\n\r\nHungry?\r\n");
        (self.store)
            .cache_message("a", place, 900, None, raw.as_bytes())
            .expect("message");
    }

    fn sort(&mut self, rules: &[Rule]) -> u32 {
        (self.store)
            .sort("a", &sorter(rules), CONTEXT)
            .expect("sorted")
    }

    /// Where a message goes, and whether it is read and starred.
    fn state(&self, message: i64) -> (Option<String>, bool, bool) {
        let connection = &self.store.connection;
        let to = connection
            .query_row(
                "SELECT destination FROM pending_moves WHERE message_id=?1",
                [message],
                |row| row.get(0),
            )
            .optional()
            .expect("move");
        let marked = |kind| {
            connection
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM pending_operations WHERE message_id=?1 AND kind=?2 AND desired=1)",
                    params![message, kind],
                    |row| row.get(0),
                )
                .expect("marks")
        };
        (to, marked("seen"), marked("starred"))
    }
}

fn sorter(rules: &[Rule]) -> Sorter {
    Sorter {
        reader: Reader {
            addresses: vec!["me@example.test".into()],
            name: "Ada Rossi".into(),
        },
        rules: rules.to_vec(),
    }
}

fn rule(field: &str, value: &str, folder: Option<&str>) -> Rule {
    Rule {
        conditions: vec![Condition {
            field: field.into(),
            test: mailstronaut_config::Test::Contains,
            values: vec![value.into()],
            not: false,
        }],
        move_to: folder.map(str::to_owned),
        ..Rule::default()
    }
}

fn to(folder: &str) -> (Option<String>, bool, bool) {
    (Some(folder.into()), false, false)
}

const STAYS: (Option<String>, bool, bool) = (None, false, false);

#[test]
fn only_new_mail_is_sorted_and_only_once() {
    let mut fixture = fixture();
    let rules = [rule("list", "forge.example", Some("Forge"))];
    let old = fixture.arrive_as(3, FORGE);
    let new = fixture.arrive(FORGE);
    let other = fixture.arrive("Subject: Hello");
    assert_eq!(fixture.sort(&rules), 1);
    assert_eq!(fixture.state(old), STAYS);
    assert_eq!(fixture.state(new), to("Forge"));
    assert_eq!(fixture.state(other), STAYS);
    // Whoever takes it back wants to have it there.
    fixture.store.undo_move("a", new).expect("undone");
    assert_eq!(fixture.sort(&rules), 0);
    assert_eq!(fixture.state(new), STAYS);
    let used = fixture.store.rules_used("a", &rules).expect("used");
    assert_eq!(used[0].messages, 1);
}

#[test]
fn a_rule_works_on_older_mail_when_it_is_asked_to() {
    let mut fixture = fixture();
    let rules = [rule("list", "forge.example", Some("Forge"))];
    let old = fixture.arrive_as(3, FORGE);
    fixture.arrive_as(4, "Subject: Hello");
    let store = &mut fixture.store;
    let (rest, fitting) = store.fitting_below("a", &rules, i64::MAX).expect("some");
    assert_eq!(fitting.len(), 1);
    assert_eq!(fitting[0].len(), 1);
    assert_eq!(fitting[0][0].1, "Failed pipeline");
    let (last, none) = (store.fitting_below("a", &rules, rest.expect("more"))).expect("none left");
    assert_eq!((last, none), (None, vec![Vec::new()]));
    let sorted = |marked| Sorted {
        moved: vec![old],
        marked,
    };
    let star = Rule {
        star: true,
        ..rule("subject", "hello", None)
    };
    let both = sorter(&[rules[0].clone(), star]);
    let mut sort = || (store.sort_below("a", &both, CONTEXT, i64::MAX, i64::MAX)).expect("sorted");
    assert_eq!(sort(), (rest, sorted(1)));
    assert!(store.undo_sorting("a", &[old]).expect("taken back"));
    // What has its star already is not counted again.
    let mut sort = || (store.sort_below("a", &both, CONTEXT, i64::MAX, i64::MAX)).expect("sorted");
    assert_eq!(sort(), (rest, sorted(0)));
    store.hold_moves("a", &[old], 0).expect("released");
    let attempt = store.begin_move("a", CONTEXT).expect("the server");
    assert!(attempt.is_some());
    assert!(!store.undo_sorting("a", &[old]).expect("too late"));
    assert_eq!(fixture.state(old), to("Forge"));
}

#[test]
fn marks_add_up_and_the_first_folder_ends_it() {
    let mut fixture = fixture();
    let read = Rule {
        mark_read: true,
        attention: Some(Attention::Never),
        ..rule("subject", "pipeline", None)
    };
    let late = Rule {
        star: true,
        ..rule("subject", "pipeline", Some("trash"))
    };
    let new = fixture.arrive(FORGE);
    let forge = rule("list", "forge", Some("Forge"));
    assert_eq!(fixture.sort(&[read, forge, late.clone()]), 1);
    assert_eq!(fixture.state(new), (Some("Forge".into()), true, false));
    let attention: Option<bool> = (fixture.store.connection)
        .query_row("SELECT attention FROM messages WHERE id=?1", [new], |row| {
            row.get(0)
        })
        .expect("attention");
    assert_eq!(attention, Some(false));
    // A purpose stands for the folder that has it.
    let next = fixture.arrive(FORGE);
    fixture.sort(&[late]);
    assert_eq!(fixture.state(next), (Some("Trash".into()), false, true));
}

#[test]
fn without_its_folder_a_message_stays_and_what_is_for_the_reader_stays_unread() {
    let mut fixture = fixture();
    let gone = fixture.arrive(FORGE);
    assert_eq!(fixture.sort(&[rule("list", "forge", Some("Gone"))]), 0);
    assert_eq!(fixture.state(gone), STAYS);
    let read = Rule {
        mark_read: true,
        ..rule("list", "forge", Some("Forge"))
    };
    let mine = fixture.arrive(&format!("{FORGE}\r\nX-GitLab-NotificationReason: assigned"));
    fixture.sort(&[read]);
    assert_eq!(fixture.state(mine), to("Forge"));
    // One person answers another, without a list or a website between them.
    let read = Rule {
        mark_read: true,
        ..rule("subject", "lunch", None)
    };
    fixture.has_sent("<question@example.test>");
    let answer = fixture.arrive("Subject: Re: Lunch\r\nIn-Reply-To: <question@example.test>");
    let other = fixture.arrive("Subject: Lunch");
    fixture.sort(&[read]);
    assert_eq!(fixture.state(answer), STAYS);
    assert_eq!(fixture.state(other), (None, true, false));
}

#[test]
fn an_inbox_that_the_server_numbered_anew_has_no_new_mail_at_first() {
    let mut fixture = fixture();
    let inbox = fixture.inbox;
    let select = fixture.store.select_folder("a", inbox, number(2));
    select.expect("other UIDs");
    let from: Option<u32> = (fixture.store.connection)
        .query_row(
            "SELECT sorted_from FROM folders WHERE id=?1",
            [inbox],
            |row| row.get(0),
        )
        .expect("folder");
    assert_eq!(from, None);
}
