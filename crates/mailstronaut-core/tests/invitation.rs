//! Invitations as the common calendars write them, and the answers they get.

use core::num::NonZeroU32;

use chrono::{DateTime, Utc};
use mailstronaut_config::Account;
use mailstronaut_core::{
    invitation::{Invitation, Purpose},
    mime,
    store::{
        Store,
        events::Later,
        mailbox::{Flags, Membership},
    },
};
use mailstronaut_mail::compose::Choice;

const PARIS: chrono_tz::Tz = chrono_tz::Europe::Paris;

fn account() -> Account {
    serde_json::from_value(serde_json::json!({
        "id": "work", "provider": "manual", "address": "robin@example.test",
        "aliases": ["r.reader@example.test"], "displayName": "Robin Reader", "userName": "robin",
        "auth": {"kind": "password", "secretRef": "work"}
    }))
    .expect("account")
}

fn now() -> DateTime<Utc> {
    "2026-12-23T12:00:00Z".parse().expect("time")
}

/// An event with the lines of interest, as Google sends it.
fn event(method: &str, lines: &str) -> String {
    format!(
        "BEGIN:VCALENDAR\nPRODID:-//Google Inc//Google Calendar 70.9054//EN\nVERSION:2.0\nCALSCALE:GREGORIAN\nMETHOD:{method}\nBEGIN:VEVENT\nDTSTAMP:20261222T090000Z\nORGANIZER;CN=Ada Rossi:mailto:ada@example.test\nUID:abc123@google.com\nATTENDEE;CUTYPE=INDIVIDUAL;ROLE=REQ-PARTICIPANT;PARTSTAT=ACCEPTED;CN=Ada Rossi;X-NUM-GUESTS=0:mailto:ada@example.test\nATTENDEE;CUTYPE=INDIVIDUAL;ROLE=REQ-PARTICIPANT;PARTSTAT=NEEDS-ACTION;RSVP=\n TRUE;CN=r.reader@example.test;X-NUM-GUESTS=0:mailto:R.Reader@example.test\nSUMMARY:Observing plan\\, part 2\n{lines}\nEND:VEVENT\nEND:VCALENDAR\n"
    )
    .replace('\n', "\r\n")
}

fn read(method: &str, lines: &str) -> Invitation {
    Invitation::parse(&event(method, lines)).expect("invitation")
}

fn mail(calendar: &str) -> mime::Projection {
    mime::project(mail_text(calendar).as_bytes()).expect("message")
}

fn mail_text(calendar: &str) -> String {
    format!(
        "From: Ada Rossi <ada@example.test>\r\nTo: team@example.test\r\nSubject: Invitation: Observing plan\r\nMessage-ID: <invite@example.test>\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=m\r\n\r\n--m\r\nContent-Type: multipart/alternative; boundary=a\r\n\r\n--a\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nPlease come.\r\n--a\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<p>Please come.</p>\r\n--a\r\nContent-Type: text/calendar; charset=\"UTF-8\"; method=REQUEST\r\nContent-Transfer-Encoding: 7bit\r\n\r\n{calendar}\r\n--a--\r\n--m\r\nContent-Type: application/ics; name=\"invite.ics\"\r\nContent-Disposition: attachment; filename=\"invite.ics\"\r\n\r\n{calendar}\r\n--m--\r\n"
    )
}

#[test]
fn an_invitation_says_when_in_the_readers_own_time() {
    let invitation = read(
        "REQUEST",
        "DTSTART:20270105T130000Z\nDTEND:20270105T140000Z\nLOCATION:Room B204\nSEQUENCE:2",
    );
    assert_eq!(invitation.purpose, Purpose::Question);
    assert_eq!(invitation.title, "Observing plan, part 2");
    assert_eq!(invitation.place.as_deref(), Some("Room B204"));
    assert_eq!(invitation.sequence, 2);
    assert_eq!(invitation.guests.len(), 2);
    assert_eq!(
        invitation
            .organizer
            .as_ref()
            .map(mailstronaut_core::invitation::Person::shown),
        Some("Ada Rossi")
    );
    assert_eq!(
        invitation.when.text(PARIS),
        "Tuesday 5 January 2027, 14:00–15:00"
    );
    assert_eq!(
        invitation.when.text(chrono_tz::Asia::Tokyo),
        "Tuesday 5 January 2027, 22:00–23:00"
    );
    assert_eq!(invitation.known(&account()), None);
}

#[test]
fn an_invitation_is_read_in_its_character_set_and_tells_of_other_events() {
    let calendar = event("REQUEST", "DTSTART:20270105T130000Z").replace("Observing", "Réunion");
    let raw = mail_text(&calendar).replace("charset=\"UTF-8\"", "charset=\"iso-8859-1\"");
    let raw: Vec<u8> = raw
        .chars()
        .map(|letter| u8::try_from(u32::from(letter)).expect("Latin 1"))
        .collect();
    let message = mime::project(&raw).expect("message");
    let (_, invitation) = Invitation::of(&message).expect("invitation");
    assert_eq!(invitation.title, "Réunion plan, part 2");
    assert_eq!(invitation.others, 0);
    assert_eq!(invitation.asker(&message).as_deref(), Some("Ada Rossi"));
    let elsewhere = calendar.replace("Rossi:mailto:ada@", "Rossi:mailto:eve@");
    assert_eq!(
        Invitation::parse(&elsewhere).and_then(|invitation| invitation.asker(&message)),
        Some("Ada Rossi (eve@example.test)".into()),
        "the answer would go elsewhere than to the sender"
    );

    let end = calendar.find("BEGIN:VEVENT").expect("event");
    let again = calendar[end..].replace("abc123", "another");
    let both = format!("{}{again}", calendar.trim_end_matches("END:VCALENDAR\r\n"));
    let invitation = Invitation::parse(&both).expect("invitation");
    assert_eq!(invitation.others, 1);
}

#[test]
fn zones_are_understood_by_every_name_or_left_as_written() {
    let start = |zone: &str| {
        read(
            "REQUEST",
            &format!("DTSTART;TZID={zone}:20270705T090000\nDURATION:PT45M"),
        )
        .when
        .text(PARIS)
    };
    assert_eq!(start("America/New_York"), "Monday 5 July 2027, 15:00–15:45");
    // As Outlook calls Paris.
    assert_eq!(
        start("Romance Standard Time"),
        "Monday 5 July 2027, 09:00–09:45"
    );
    assert_eq!(
        start("Customized Time Zone"),
        "Monday 5 July 2027, 09:00–09:45 (Customized Time Zone)"
    );
}

#[test]
fn whole_days_long_events_and_missing_ends_read_naturally() {
    let text = |lines| read("REQUEST", lines).when.text(PARIS);
    assert_eq!(
        text("DTSTART;VALUE=DATE:20270105"),
        "Tuesday 5 January 2027"
    );
    // The end of whole days is the day after.
    assert_eq!(
        text("DTSTART;VALUE=DATE:20270105\nDTEND;VALUE=DATE:20270108"),
        "Tuesday 5 January 2027 – Thursday 7 January 2027"
    );
    assert_eq!(
        text("DTSTART:20270105T130000Z\nDTEND:20270106T090000Z"),
        "Tuesday 5 January 2027, 14:00 – Wednesday 6 January 2027, 10:00"
    );
    assert_eq!(
        text("DTSTART:20270105T130000Z"),
        "Tuesday 5 January 2027, 14:00"
    );
}

#[test]
fn repetition_is_described_and_never_unrolled() {
    let repeats = |rule: &str| {
        let lines = format!("DTSTART:20200105T130000Z\nDTEND:20200105T140000Z\nRRULE:{rule}");
        let invitation = read("REQUEST", &lines);
        // The first one is long over, a later one is not.
        assert!(invitation.asks(&account(), now()));
        invitation.repeats.expect("rule")
    };
    assert_eq!(
        repeats("FREQ=WEEKLY;BYDAY=MO,WE,FR"),
        "Every week on Monday, Wednesday and Friday"
    );
    assert_eq!(
        repeats("FREQ=WEEKLY;INTERVAL=2;UNTIL=20270630T120000Z;BYDAY=TU"),
        "Every 2 weeks on Tuesday, until 30 June 2027"
    );
    assert_eq!(repeats("FREQ=DAILY;COUNT=5"), "Every day, 5 times");
    assert_eq!(repeats("FREQ=SECONDLY"), "Every second");
}

#[test]
fn only_a_question_by_somebody_else_about_something_to_come_asks() {
    let soon = "DTSTART:20270105T130000Z\nDTEND:20270105T140000Z";
    let asks = |invitation: &Invitation| invitation.asks(&account(), now());
    assert!(asks(&read("REQUEST", soon)));
    let past = read(
        "REQUEST",
        "DTSTART:20261201T130000Z\nDTEND:20261201T140000Z",
    );
    assert!(!asks(&past));
    let cancelled = read("CANCEL", soon);
    assert_eq!(cancelled.purpose, Purpose::Cancelled);
    assert!(!asks(&cancelled));
    let called_off = read("REQUEST", &format!("{soon}\nSTATUS:CANCELLED"));
    assert_eq!(called_off.purpose, Purpose::Cancelled);
    assert_eq!(read("PUBLISH", soon).purpose, Purpose::Notice);
    assert_eq!(read("REPLY", soon).purpose, Purpose::Answered);
    let own = event("REQUEST", soon).replace(
        "ORGANIZER;CN=Ada Rossi:mailto:ada@",
        "ORGANIZER:MAILTO:Robin@",
    );
    assert!(!asks(&Invitation::parse(&own).expect("own")));
    for nothing in [
        "",
        "hello",
        "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\n",
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nEND:VCALENDAR\r\n",
    ] {
        assert!(Invitation::parse(nothing).is_none());
    }
}

#[test]
fn an_answer_goes_to_the_organiser_in_the_words_calendars_expect() {
    let zone = "BEGIN:VTIMEZONE\r\nTZID:Romance Standard Time\r\nBEGIN:STANDARD\r\nDTSTART:16010101T030000\r\nTZOFFSETFROM:+0200\r\nTZOFFSETTO:+0100\r\nEND:STANDARD\r\nEND:VTIMEZONE\r\nBEGIN:VEVENT";
    let calendar = event(
        "REQUEST",
        "DTSTART;TZID=Romance Standard Time:20270105T140000\nDTEND;TZID=Romance Standard Time:20270105T150000\nSEQUENCE:3\nDESCRIPTION:Private agenda",
    )
    .replace("BEGIN:VEVENT", zone);
    let message = mail(&calendar);
    let (index, invitation) = Invitation::of(&message).expect("invitation");
    assert_eq!(
        message.attachments[index].media_type.as_deref(),
        Some("text/calendar")
    );
    // The page shows the words, not the data.
    let page = message.page().expect("page");
    assert!(page.contains("Please come.") && !page.contains("VCALENDAR"));

    let account = account();
    let draft = invitation
        .answer(&account, &message, Choice::Accepted, PARIS, now())
        .expect("answer");
    assert_eq!(draft.content.to, "Ada Rossi <ada@example.test>");
    // The address that was invited, not the main one.
    assert_eq!(draft.content.from, "Robin Reader <r.reader@example.test>");
    assert_eq!(draft.content.subject, "Accepted: Observing plan, part 2");
    assert!(draft.content.body.contains("Robin Reader will come."));
    assert!(
        draft
            .content
            .body
            .contains("Tuesday 5 January 2027, 14:00–15:00")
    );
    assert_eq!(
        draft.content.in_reply_to.as_deref(),
        Some("invite@example.test")
    );

    let sent = draft.content.freeze().expect("message");
    let sent = mime::project(sent.original()).expect("sent");
    let raw = String::from_utf8_lossy(&sent.original).into_owned();
    assert!(raw.contains("multipart/alternative"));
    assert!(raw.contains("text/calendar; method=REPLY; charset=utf-8"));
    let (index, answer) = Invitation::of(&sent).expect("answer");
    assert_eq!(answer.purpose, Purpose::Answered);
    assert_eq!(answer.event, invitation.event);
    assert_eq!((answer.sequence, answer.when), (3, invitation.when));
    assert_eq!(answer.guests.len(), 1, "only the one who answers");
    assert_eq!(answer.guests[0].address, "R.Reader@example.test");
    assert_eq!(answer.guests[0].choice, Some(Choice::Accepted));
    let data = sent.attachment_bytes(index).expect("data");
    let data = String::from_utf8(data).expect("text");
    let unfolded = data.replace("\r\n ", "");
    assert!(unfolded.contains("METHOD:REPLY") && unfolded.contains("DTSTAMP:20261223T120000Z"));
    assert!(!unfolded.contains("Private agenda") && !unfolded.contains("RSVP"));
    let (zone, event) = (data.find("BEGIN:VTIMEZONE"), data.find("BEGIN:VEVENT"));
    assert!(zone.is_some() && zone < event);
}

#[test]
fn an_answer_is_remembered_until_another_or_until_it_was_not_sent() {
    let root = tempfile::tempdir().expect("folder");
    let mut store = Store::open(root.path()).expect("store");
    store.ensure_account("work").expect("account");
    let account = account();
    let calendar = event(
        "REQUEST",
        "DTSTART:20270105T130000Z\nDTEND:20270105T140000Z",
    );
    let message = mail(&calendar);
    let (_, invitation) = Invitation::of(&message).expect("invitation");
    let queue = |store: &mut Store, choice| {
        let draft = invitation
            .answer(&account, &message, choice, PARIS, now())
            .expect("answer");
        store.save_draft(&draft).expect("saved");
        assert_eq!(store.drafts(&["work".into()]).expect("drafts").len(), 1);
        store
            .queue_draft("work", &draft.id, draft.revision, false)
            .expect("queued")
            .id
    };
    let known = |store: &Store| {
        let answer = store.answered("work", &invitation.event).expect("read");
        answer.map(|answer| answer.choice)
    };
    assert_eq!(known(&store), None);
    queue(&mut store, Choice::Accepted);
    assert_eq!(known(&store), Some(Choice::Accepted));
    let second = queue(&mut store, Choice::Declined);
    assert_eq!(known(&store), Some(Choice::Declined));
    store
        .cancel_submission("work", &second)
        .expect("not sent after all");
    assert_eq!(known(&store), Some(Choice::Accepted));
    assert!(store.answered("work", "another").expect("read").is_none());
}

#[test]
fn an_organiser_is_found_however_the_calendar_writes_the_address() {
    let long = format!("2_{}@imip.example.test", "GEYDGNBV".repeat(10));
    let written = "ORGANIZER;CN=Ada Rossi:mailto:ada@example.test";
    for (line, address) in [
        // As iCloud does, with more than 64 characters before the @.
        (
            format!("ORGANIZER;CN=Ada Rossi;EMAIL=ada@example.test:mailto:{long}"),
            long.as_str(),
        ),
        // As a leave calendar does, with the name in the wrong place.
        (
            "ORGANIZER:CN=Ada Rossi:MAILTO:ada@example.test".into(),
            "ada@example.test",
        ),
    ] {
        let calendar = event(
            "REQUEST",
            "DTSTART:20270105T130000Z\nDTEND:20270105T140000Z",
        )
        .replace(written, &line);
        let message = mail(&calendar);
        let (_, invitation) = Invitation::of(&message).expect("invitation");
        assert!(invitation.asks(&account(), now()), "{line}");
        let organizer = invitation.organizer.as_ref().expect("organiser");
        assert_eq!(
            (organizer.shown(), organizer.address.as_str()),
            ("Ada Rossi", address)
        );
        let answer = invitation
            .answer(&account(), &message, Choice::Accepted, PARIS, now())
            .expect("answer");
        let sent = answer.content.freeze().expect("mail");
        let recipients: Vec<_> = sent
            .envelope()
            .to()
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(recipients, [address]);
    }
}

#[test]
fn an_invitation_knows_what_a_later_message_made_of_its_event() {
    let root = tempfile::tempdir().expect("folder");
    let mut store = Store::open(root.path()).expect("store");
    store.ensure_account("work").expect("account");
    let one = NonZeroU32::MIN;
    let folder = store.ensure_folder("work", "INBOX", true).expect("folder");
    store
        .select_folder("work", folder.id, one)
        .expect("selected");
    let mut uid = 0;
    // The later a message comes, the higher its number.
    let mut come = |store: &mut Store, method: &str, lines: &str| {
        uid += 1;
        let place = Membership {
            folder: folder.id,
            uid_validity: one,
            uid: NonZeroU32::new(uid).expect("UID"),
            flags: Flags::default(),
        };
        let raw = mail_text(&event(method, lines)).replace("invite@", &format!("{uid}@"));
        store
            .cache_message("work", place, uid.into(), None, raw.as_bytes())
            .expect("cached")
    };
    let later = |store: &Store, id| {
        let message = store.message("work", id).expect("message");
        let (_, invitation) = Invitation::of(&message).expect("invitation");
        store.later("work", id, &invitation).expect("read")
    };
    let day = "DTSTART:20270105T130000Z";
    let first = come(&mut store, "REQUEST", day);
    assert_eq!(later(&store, first), None);
    // An answer and a copy change nothing.
    come(&mut store, "REPLY", &format!("{day}\nSEQUENCE:4"));
    let copy = come(&mut store, "REQUEST", day);
    assert_eq!((later(&store, first), later(&store, copy)), (None, None));
    let moved = come(
        &mut store,
        "REQUEST",
        "DTSTART:20270106T130000Z\nSEQUENCE:1",
    );
    assert_eq!(later(&store, first), Some(Later::Changed));
    assert_eq!(later(&store, moved), None);
    // One day of a repeated event.
    let single = "RECURRENCE-ID:20270113T130000Z\nDTSTART:20270113T140000Z";
    let single = come(&mut store, "REQUEST", single);
    assert_eq!(later(&store, single), None);
    // Many calendars cancel without a new version.
    let end = come(&mut store, "CANCEL", "DTSTART:20270106T130000Z\nSEQUENCE:1");
    for id in [first, moved, single] {
        assert_eq!(later(&store, id), Some(Later::Cancelled));
    }
    assert_eq!(later(&store, end), None);
    // It takes place after all.
    let again = come(
        &mut store,
        "REQUEST",
        "DTSTART:20270107T130000Z\nSEQUENCE:2",
    );
    assert_eq!(later(&store, again), None);
    assert_eq!(later(&store, first), Some(Later::Changed));
}
