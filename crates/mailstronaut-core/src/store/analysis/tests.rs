use core::num::NonZeroU32;
use std::collections::HashMap;

use super::super::browse::{PageRequest, Scope};
use super::super::mailbox::{Flags, Membership};
use super::super::{moves::Source, personal::Reader};
use super::*;

const CONTEXT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

struct Fixture {
    _root: tempfile::TempDir,
    store: Store,
    inbox: i64,
    archive: i64,
}

fn fixture() -> Fixture {
    let root = tempfile::tempdir().expect("fixture");
    let mut store = Store::open(root.path()).expect("open");
    store.ensure_account("a").expect("account");
    store.ensure_account("b").expect("account");
    store.bind_mailbox_context("a", CONTEXT).expect("context");
    let mut folder = |account: &str, name: &str, inbox: bool| {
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
    folder("b", "INBOX", true);
    Fixture {
        _root: root,
        store,
        inbox,
        archive,
    }
}

fn cache(fixture: &mut Fixture, folder: i64, uid: u32, seen: bool, received_at: i64) -> i64 {
    fixture
        .store
        .cache_message(
            "a",
            Membership {
                folder,
                uid_validity: NonZeroU32::new(42).expect("namespace"),
                uid: NonZeroU32::new(uid).expect("UID"),
                flags: Flags {
                    seen,
                    starred: false,
                },
            },
            received_at,
            None,
            format!(
                "From: Sender <sender@example.test>\r\nTo: Reader <reader@example.test>\r\nDate: Wed, 4 Nov 2026 09:00:00 +0100\r\nSubject: Subject {uid}\r\nMessage-ID: <{uid}@example.test>\r\n\r\nBody {uid}."
            )
            .as_bytes(),
        )
        .expect("message")
}

fn accounts() -> [String; 1] {
    ["a".to_owned()]
}

/// Everything is current.
const ALL: Since = Since {
    current: 0,
    first: 0,
};

fn readers() -> HashMap<String, Reader> {
    let reader = Reader {
        addresses: vec!["reader@example.test".into()],
        name: "Ada Rossi".into(),
    };
    [("a".to_owned(), reader)].into()
}

fn pending(fixture: &Fixture, policy: u32) -> Vec<i64> {
    fixture
        .store
        .analysis_pending(&readers(), policy, ALL, 100)
        .expect("pending")
        .into_iter()
        .map(|input| input.id)
        .collect()
}

fn give_priority(fixture: &mut Fixture, id: i64, expires_at: i64) {
    rank(fixture, id, expires_at, None);
}

fn give_deadline(fixture: &mut Fixture, id: i64, expires_at: i64) {
    rank(fixture, id, expires_at, Some("2026-11-15".into()));
}

fn rank(fixture: &mut Fixture, id: i64, expires_at: i64, due: Option<String>) {
    fixture
        .store
        .store_analysis(
            &[AnalysisResult {
                id,
                policy: 1,
                expires_at: Some(expires_at),
                due,
                data: "{}".into(),
            }],
            || true,
        )
        .expect("result");
}

#[test]
fn retiring_rules_before_commit_rolls_back_the_entire_analysis_batch() {
    let mut f = fixture();
    let inbox = f.inbox;
    let ids = [
        cache(&mut f, inbox, 1, false, 200),
        cache(&mut f, inbox, 2, false, 100),
    ];
    let results = ids.map(|id| AnalysisResult {
        id,
        policy: 1,
        expires_at: Some(500),
        due: None,
        data: "{}".into(),
    });
    let active = std::cell::Cell::new(true);
    f.store
        .store_analysis(&results, || active.replace(false))
        .expect("retired batch");
    assert_eq!(pending(&f, 1), ids);
    f.store
        .store_analysis(&results, || true)
        .expect("replacement batch");
    assert_eq!(pending(&f, 1), [] as [i64; 0]);
}

fn group(fixture: &Fixture, now: i64) -> Vec<i64> {
    fixture
        .store
        .priority_items(&accounts(), now, 100)
        .expect("items")
        .into_iter()
        .map(|item| item.id)
        .collect()
}

#[test]
fn recent_mail_here_waits_and_it_carries_what_analysis_needs() {
    use crate::store::folders::FolderRole;
    let mut fixture = fixture();
    let (inbox, archive) = (fixture.inbox, fixture.archive);
    let role = [("Archive".to_owned(), FolderRole::Archive)];
    fixture.store.assign_folder_roles("a", &role).expect("role");
    let wanted = cache(&mut fixture, inbox, 1, false, 1_000);
    let read = cache(&mut fixture, inbox, 2, true, 900);
    let old = cache(&mut fixture, inbox, 3, false, 400);
    cache(&mut fixture, inbox, 5, false, 10);
    cache(&mut fixture, archive, 4, false, 1_000);
    let since = Since {
        current: 500,
        first: 100,
    };
    let found = fixture
        .store
        .analysis_pending(&readers(), 1, since, 100)
        .expect("pending");
    let ids: Vec<_> = found.iter().map(|input| input.id).collect();
    assert_eq!(ids, [wanted]);
    assert_eq!(found[0].account, "a");
    assert_eq!(found[0].subject, "Subject 1");
    assert!(
        found[0]
            .body
            .as_deref()
            .is_some_and(|body| body.contains("Body 1."))
    );
    assert_eq!(found[0].to, ["reader@example.test"]);
    assert_eq!(found[0].authored, Some(1_793_779_200 + 7200 - 3600 - 3600));
    assert_eq!(found[0].received_at, 1_000);
    let older = |fixture: &Fixture| -> Vec<i64> {
        let older = fixture.store.older_pending(&accounts(), 1, since, 100);
        let older = older.expect("older mail");
        older.into_iter().map(|older| older.id).collect()
    };
    assert_eq!(older(&fixture), [read, old]);
    let known = fixture.store.analysis_inputs(&readers(), &[old]);
    assert_eq!(known.expect("message")[0].subject, "Subject 3");
    fixture
        .store
        .pass_over(&[read], 1, "{}")
        .expect("nothing wanted");
    assert_eq!(older(&fixture), [old]);
}

#[test]
fn a_stored_result_stops_waiting_until_the_policy_changes() {
    let mut fixture = fixture();
    let inbox = fixture.inbox;
    let id = cache(&mut fixture, inbox, 1, false, 1_000);
    assert_eq!(pending(&fixture, 1), [id]);
    give_priority(&mut fixture, id, 5_000);
    assert_eq!(pending(&fixture, 1), Vec::<i64>::new());
    assert_eq!(pending(&fixture, 2), [id]);
    assert_eq!(
        fixture.store.analysis_data(id).expect("data").as_deref(),
        Some("{}")
    );
}

#[test]
fn the_group_is_ordered_by_what_ends_soonest_and_only_while_it_lasts() {
    let mut fixture = fixture();
    let inbox = fixture.inbox;
    let later = cache(&mut fixture, inbox, 1, false, 1_000);
    let sooner = cache(&mut fixture, inbox, 2, false, 1_000);
    give_priority(&mut fixture, later, 9_000);
    give_deadline(&mut fixture, sooner, 5_000);
    assert_eq!(group(&fixture, 1_000), [sooner, later]);
    assert_eq!(group(&fixture, 4_999), [sooner, later]);
    assert_eq!(group(&fixture, 5_000), [later], "the end is exclusive");
    assert_eq!(group(&fixture, 9_000), Vec::<i64>::new());
    let item = &fixture
        .store
        .priority_items(&accounts(), 1_000, 1)
        .expect("items")[0];
    assert_eq!(item.due.as_deref(), Some("2026-11-15"));
}

#[test]
fn reading_is_final_even_after_marking_unread_again() {
    use mailstronaut_mail::imap::FlagChange;
    let mut fixture = fixture();
    let inbox = fixture.inbox;
    let id = cache(&mut fixture, inbox, 1, false, 1_000);
    let sibling = cache(&mut fixture, inbox, 2, false, 1_000);
    give_priority(&mut fixture, id, 5_000);
    assert_eq!(group(&fixture, 1_000), [id]);
    fixture
        .store
        .set_flag("a", id, FlagChange::Seen, true, CONTEXT)
        .expect("read");
    assert_eq!(group(&fixture, 1_000), Vec::<i64>::new());
    // Reading one message says nothing about another that qualifies later.
    give_priority(&mut fixture, sibling, 5_000);
    assert_eq!(group(&fixture, 1_000), [sibling]);
    fixture.store.dismiss_priority(sibling).expect("dismiss");
    fixture
        .store
        .set_flag("a", id, FlagChange::Seen, false, CONTEXT)
        .expect("unread");
    assert_eq!(group(&fixture, 1_000), Vec::<i64>::new());
    // A result arriving late cannot bring it back either.
    give_priority(&mut fixture, id, 9_000);
    assert_eq!(group(&fixture, 1_000), Vec::<i64>::new());
}

#[test]
fn a_deadline_stays_after_reading_until_it_passes_is_dismissed_or_answered() {
    use mailstronaut_mail::imap::FlagChange;
    let mut fixture = fixture();
    let inbox = fixture.inbox;
    let ids = [1, 2, 3].map(|uid| cache(&mut fixture, inbox, uid, false, 1_000));
    for id in ids {
        give_deadline(&mut fixture, id, 5_000);
        fixture
            .store
            .set_flag("a", id, FlagChange::Seen, true, CONTEXT)
            .expect("read");
    }
    let [kept, dismissed, answered] = ids;
    assert_eq!(group(&fixture, 1_000), [answered, dismissed, kept]);
    assert_eq!(group(&fixture, 5_000), Vec::<i64>::new(), "passed");
    fixture.store.dismiss_priority(dismissed).expect("dismiss");
    assert_eq!(group(&fixture, 1_000), [answered, kept]);

    let sent = fixture
        .store
        .ensure_folder("a", "Sent", false)
        .expect("folder")
        .id;
    fixture
        .store
        .select_folder("a", sent, NonZeroU32::new(42).expect("namespace"))
        .expect("generation");
    fixture
        .store
        .assign_folder_roles(
            "a",
            &[("Sent".into(), super::super::folders::FolderRole::Sent)],
        )
        .expect("role");
    let reply = cache(&mut fixture, sent, 9, true, 2_000);
    fixture
        .store
        .connection
        .execute_batch(&format!(
            "INSERT INTO conversations(id,account_id) VALUES(77,'a');
                 INSERT INTO conversation_members VALUES('a',{answered},77),('a',{reply},77);"
        ))
        .expect("conversation");
    assert_eq!(group(&fixture, 1_000), [kept]);
}

#[test]
fn dismissing_is_final_and_does_not_read_the_message() {
    let mut fixture = fixture();
    let inbox = fixture.inbox;
    let id = cache(&mut fixture, inbox, 1, false, 1_000);
    give_priority(&mut fixture, id, 5_000);
    fixture.store.dismiss_priority(id).expect("dismiss");
    assert_eq!(group(&fixture, 1_000), Vec::<i64>::new());
    give_priority(&mut fixture, id, 9_000);
    assert_eq!(group(&fixture, 1_000), Vec::<i64>::new(), "late result");
    let rows = fixture
        .store
        .conversation_page(&PageRequest::newest(accounts().into(), Scope::Inbox))
        .expect("inbox");
    assert!(!rows[0].latest.seen);
    fixture.store.dismiss_priority(999_999).expect("no result");
}

#[test]
fn leaving_the_inbox_or_being_another_accounts_mail_ends_it() {
    let mut fixture = fixture();
    let inbox = fixture.inbox;
    let id = cache(&mut fixture, inbox, 1, false, 1_000);
    give_priority(&mut fixture, id, 5_000);
    assert_eq!(
        fixture
            .store
            .priority_items(&["b".to_owned()], 1_000, 100)
            .expect("items"),
        []
    );
    fixture
        .store
        .assign_folder_roles(
            "a",
            &[("Archive".into(), super::super::folders::FolderRole::Archive)],
        )
        .expect("role");
    fixture
        .store
        .queue_move("a", id, Source::Inbox, "Archive", CONTEXT)
        .expect("move");
    assert_eq!(group(&fixture, 1_000), Vec::<i64>::new());
}

#[test]
fn a_result_for_a_message_that_has_gone_is_ignored() {
    let mut fixture = fixture();
    fixture
        .store
        .store_analysis(
            &[AnalysisResult {
                id: 999_999,
                policy: 1,
                expires_at: Some(5_000),
                due: None,
                data: "{}".into(),
            }],
            || true,
        )
        .expect("ignored");
    assert_eq!(group(&fixture, 1_000), Vec::<i64>::new());
}

#[test]
fn new_mail_is_what_arrived_after_a_baseline_and_is_still_unread_in_the_inbox() {
    use mailstronaut_mail::imap::FlagChange;
    let mut fixture = fixture();
    let (inbox, archive) = (fixture.inbox, fixture.archive);
    let existing = cache(&mut fixture, inbox, 1, false, 1_000);
    let ids =
        |(_, mail): (i64, Vec<NewMail>)| mail.into_iter().map(|item| item.id).collect::<Vec<_>>();
    // The first look only records where things stand.
    let (baseline, mail) = fixture.store.new_mail("a", None, 0, 100).expect("baseline");
    assert_eq!(baseline, existing);
    assert_eq!(mail, []);
    let new = cache(&mut fixture, inbox, 2, false, 2_000);
    let newer = cache(&mut fixture, inbox, 3, false, 3_000);
    cache(&mut fixture, inbox, 4, true, 3_000);
    cache(&mut fixture, archive, 5, false, 3_000);
    let found = |fixture: &Fixture, since| {
        ids(fixture
            .store
            .new_mail("a", Some(baseline), since, 100)
            .expect("new mail"))
    };
    assert_eq!(found(&fixture, 0), [newer, new], "newest first");
    // Older mail fetched on request gets a new ID, and is still not new mail.
    assert_eq!(found(&fixture, 2_500), [newer]);
    fixture
        .store
        .set_flag("a", newer, FlagChange::Seen, true, CONTEXT)
        .expect("read");
    assert_eq!(found(&fixture, 0), [new], "already read elsewhere");
    assert_eq!(
        ids(fixture
            .store
            .new_mail("b", Some(0), 0, 100)
            .expect("other account")),
        Vec::<i64>::new()
    );
    assert!(fixture.store.new_mail("a", None, 0, 0).is_err());
}

#[test]
fn mail_in_a_folder_of_ones_own_is_news_if_it_needs_attention() {
    let mut fixture = fixture();
    let (inbox, own) = (fixture.inbox, fixture.archive);
    let ids = [
        cache(&mut fixture, own, 1, false, 2_000),
        cache(&mut fixture, own, 2, false, 2_000),
        cache(&mut fixture, own, 3, true, 2_000),
        cache(&mut fixture, own, 4, false, 1_000),
        cache(&mut fixture, inbox, 5, false, 2_000),
    ];
    let (_, mail) = fixture.store.new_mail("a", Some(0), 0, 100).expect("mail");
    let inbox_only: Vec<_> = mail.iter().map(|mail| mail.id).collect();
    assert_eq!(inbox_only, [ids[4]]);
    for id in [ids[0], ids[2], ids[3], ids[4]] {
        give_priority(&mut fixture, id, 9_000);
    }
    let worth = |now| {
        let mail = fixture.store.worth_announcing(&ids, 1_500, now);
        let mail = mail.expect("mail").into_iter();
        mail.map(|(account, mail)| (account, mail.id))
            .collect::<Vec<_>>()
    };
    assert_eq!(worth(3_000), [("a".to_owned(), ids[0])]);
    assert_eq!(worth(9_000), []);
}

fn correction(message: i64) -> CorrectDeadline {
    CorrectDeadline {
        account: "a".into(),
        message,
        date: NaiveDate::from_ymd_opt(2026, 10, 25).expect("date"),
        time: None,
        zone: chrono_tz::Europe::Paris,
    }
}

#[test]
fn a_correction_controls_active_expiry_and_survives_reanalysis_and_cache_clear() {
    let mut fixture = fixture();
    let inbox = fixture.inbox;
    let now = 1_792_908_000;
    let id = cache(&mut fixture, inbox, 1, false, now);
    let unowned = cache(&mut fixture, inbox, 2, false, now);
    give_priority(&mut fixture, id, now + 100);
    let edit = correction(id);
    let corrected = fixture
        .store
        .correct_deadline(&edit)
        .expect("correct deadline");
    let end = chrono::DateTime::parse_from_rfc3339("2026-10-26T00:00:00+01:00")
        .expect("first instant after the long local day")
        .timestamp();
    assert_eq!(corrected.ends_at, end);
    give_priority(&mut fixture, id, now + 200);
    let items = fixture
        .store
        .priority_items(&accounts(), now + 300, 10)
        .expect("group");
    assert_eq!(
        items,
        [PriorityItem {
            id,
            conversation: None,
            expires_at: end,
            due: Some("2026-10-25".into())
        }]
    );
    assert_eq!(group(&fixture, end), Vec::<i64>::new());
    assert_eq!(
        fixture.store.deadline_correction("b", id).expect("foreign"),
        None
    );
    assert!(
        fixture
            .store
            .correct_deadline(&CorrectDeadline {
                account: "b".into(),
                ..edit
            })
            .is_err()
    );

    fixture
        .store
        .evict_cached_before("a", CONTEXT, i64::MAX)
        .expect("remove old mail");
    assert_eq!(
        fixture
            .store
            .deadline_correction("a", id)
            .expect("saved correction"),
        Some(corrected)
    );
    assert!(matches!(
        fixture.store.message("a", unowned),
        Err(Error::MissingMessage)
    ));
}

#[test]
fn a_date_the_reader_chose_counts_unless_the_message_was_dismissed() {
    let mut fixture = fixture();
    let inbox = fixture.inbox;
    let now = 1_792_908_000;
    let expired = cache(&mut fixture, inbox, 1, false, now - 200);
    let dismissed = cache(&mut fixture, inbox, 2, false, now);
    let read = cache(&mut fixture, inbox, 3, true, now);
    give_priority(&mut fixture, expired, now - 1);
    give_priority(&mut fixture, dismissed, now + 100);
    give_priority(&mut fixture, read, now + 100);
    fixture.store.dismiss_priority(dismissed).expect("dismiss");
    for id in [expired, dismissed, read] {
        fixture
            .store
            .correct_deadline(&correction(id))
            .expect("save evidence");
        give_priority(&mut fixture, id, now + 9000);
    }
    assert_eq!(group(&fixture, now), [read, expired]);
}

#[test]
fn an_explicit_time_in_a_dst_fold_or_gap_is_rejected() {
    let mut edit = correction(1);
    edit.time = NaiveTime::from_hms_opt(2, 30, 0);
    assert_eq!(edit.resolve(), None);
    edit.date = NaiveDate::from_ymd_opt(2026, 3, 29).expect("gap date");
    assert_eq!(edit.resolve(), None);
}

#[test]
fn invalid_limits_are_refused() {
    let fixture = fixture();
    assert!(
        fixture
            .store
            .analysis_pending(&readers(), 1, ALL, 0)
            .is_err()
    );
    assert!(fixture.store.priority_items(&accounts(), 0, 0).is_err());
}

/// What is known about the last of these messages, all from one website and each a day later.
fn standing(folder: Option<&str>, mail: &[(&str, &str)]) -> Option<Standing> {
    const DAY: i64 = 24 * 3600;
    let mut fixture = fixture();
    let store = &mut fixture.store;
    let folder = folder.map_or(fixture.inbox, |name| {
        let folder = store.ensure_folder("a", name, false).expect("folder").id;
        let validity = NonZeroU32::new(42).expect("namespace");
        store.select_folder("a", folder, validity).expect("UIDs");
        folder
    });
    let mut last = 0;
    for (uid, (headers, text)) in (1..).zip(mail) {
        let place = Membership {
            folder,
            uid_validity: NonZeroU32::new(42).expect("namespace"),
            uid: NonZeroU32::new(uid).expect("UID"),
            flags: Flags::default(),
        };
        let raw = format!(
            "From: Forge <forge@example.test>\r\nTo: reader@example.test\r\nMessage-ID: <{uid}@example.test>\r\n{headers}\r\n\r\n{text}\r\n"
        );
        last = store
            .cache_message("a", place, i64::from(uid) * DAY, None, raw.as_bytes())
            .expect("message");
    }
    let pending = store.analysis_pending(&readers(), 1, ALL, 100);
    let mut pending = pending.expect("pending").into_iter();
    pending
        .find(|input| input.id == last)
        .map(|input| input.standing)
}

#[test]
fn a_conversation_is_for_the_reader_only_where_it_says_so() {
    const TALK: &str = "List-Id: acme/api <api.forge.example>\r\nX-GitLab-Issue-ID: 7\r\nReferences: <1@example.test>\r\nIn-Reply-To: <1@example.test>";
    let given = "List-Id: acme/api <api.forge.example>\r\nX-GitLab-Issue-ID: 7\r\nX-GitLab-NotificationReason: assigned";
    let conversation = |personal| Some(Standing::Conversation(personal));
    let last = |mail: &[(&str, &str)]| standing(Some("Forge"), mail);
    assert_eq!(last(&[(TALK, "I see it too.")]), conversation(None));
    assert_eq!(
        last(&[(given, "Please look.")]),
        conversation(Some(Personal::Assigned))
    );
    // What others say about what was given to the reader is for them too.
    assert_eq!(
        last(&[(given, "Please look."), (TALK, "I see it too.")]),
        conversation(Some(Personal::Answered))
    );
    let called = format!("{TALK}\r\nX-GitHub-Recipient: ada\r\nX-GitHub-Reason: subscribed");
    assert_eq!(
        last(&[(&called, "What do you think, @ada?")]),
        conversation(Some(Personal::Mentioned))
    );
    assert_eq!(
        last(&[(TALK, "Thanks!\r\n\r\nOn Monday Ada Rossi wrote:\r\n> Hello")]),
        conversation(None),
        "only what is new counts"
    );
    assert_eq!(
        standing(Some("Sent"), &[("", "Hello")]),
        Some(Standing::Ordinary)
    );
}

#[test]
fn an_event_is_compared_with_what_its_sender_wrote_before() {
    const FAILED: (&str, &str) = (
        "Auto-Submitted: auto-generated\r\nSubject: Failed pipeline",
        "It failed.",
    );
    let quiet = (
        "Auto-Submitted: auto-generated\r\nSubject: Weekly digest",
        "",
    );
    let mut mail = vec![quiet; 40];
    mail.push(FAILED);
    assert_eq!(
        standing(None, &mail),
        Some(Standing::Event(History::Unusual {
            bad: true,
            mailing: false
        }))
    );
    mail.push(FAILED);
    assert_eq!(standing(None, &mail), Some(Standing::Event(History::Usual)));
}

#[test]
fn mail_is_judged_again_once_there_is_something_to_compare_it_with() {
    let mut f = fixture();
    let inbox = f.inbox;
    let id = cache(&mut f, inbox, 1, false, 100);
    give_priority(&mut f, id, 1_000);
    assert_eq!(pending(&f, 1), [0; 0]);
    let mut pass = crate::store::backfill::Pass {
        uid_validity: 42,
        context: [0; 32],
        cap_days: None,
        next_before: Some(1),
        total: Some(1),
        reviewed: 1,
        finished_at: None,
        covered: 2,
    };
    f.store.save_backfill("a", inbox, &pass).expect("under way");
    assert_eq!(pending(&f, 1), [0; 0]);
    pass.finished_at = Some(5);
    f.store.save_backfill("a", inbox, &pass).expect("finished");
    assert_eq!(pending(&f, 1), [id]);
    give_priority(&mut f, id, 1_000);
    f.store.save_backfill("a", inbox, &pass).expect("again");
    assert_eq!(pending(&f, 1), [0; 0], "once is enough");
}
