use super::{
    Priority, PriorityItem, Row, Rows, Shape,
    cells::display_text,
    cut_group,
    dates::{date, due_brief, due_label},
};
use gpui::px;
use std::collections::HashMap;

const ROW: gpui::Pixels = Shape::Two.row();
const HEADING: gpui::Pixels = Shape::Two.heading();

pub(super) fn row(account: &str, id: i64, conversation: Option<i64>) -> Row {
    Row {
        account: account.into(),
        id,
        conversation,
        sender: String::new(),
        address: None,
        recipients: None,
        subject: String::new(),
        preview: String::new(),
        unread: 1,
        messages: 1,
        received_at: id,
        seen: false,
        starred: false,
        files: false,
        expires_at: None,
        source: None,
    }
}

#[test]
fn an_open_message_keeps_its_place_in_the_group_until_another_is_opened() {
    let mut shown = Rows::default();
    shown.priority.rows = vec![row("a", 1, None), row("a", 2, None), row("a", 3, None)];
    let mailbox = [1, 2, 3].map(|id| {
        let mut row = row("a", id, None);
        row.seen = id == 2;
        row
    });
    let group = || Priority {
        rows: vec![row("a", 1, None), row("a", 3, None)],
        ..Priority::default()
    };
    let ids = |group: &Priority| group.rows.iter().map(|row| row.id).collect::<Vec<_>>();
    let mut kept = group();
    shown.keep_open(&row("a", 2, None), &mut kept, &mailbox);
    assert_eq!(ids(&kept), [1, 2, 3]);
    assert!(kept.rows[1].seen, "it shows as read");
    let mut other = group();
    shown.keep_open(&row("a", 3, None), &mut other, &mailbox);
    assert_eq!(ids(&other), [1, 3]);
    shown.priority.rows[1].expires_at = Some(0);
    let mut expired = group();
    shown.keep_open(&row("a", 2, None), &mut expired, &mailbox);
    assert_eq!(
        ids(&expired),
        [1, 3],
        "an expired one leaves even while open"
    );
}

#[test]
fn a_deadline_shows_on_every_row_of_its_conversation() {
    let rows = Rows {
        priority: Priority {
            items: vec![PriorityItem {
                id: 1,
                conversation: Some(10),
                due: Some("2026-11-15".into()),
                expires_at: 0,
            }],
            ..Priority::default()
        },
        ..Rows::default()
    };
    assert_eq!(rows.due(&row("a", 1, None)), Some("2026-11-15"));
    assert_eq!(rows.due(&row("a", 2, Some(10))), Some("2026-11-15"));
    assert_eq!(rows.due(&row("a", 2, None)), None);
}

#[test]
fn what_follows_a_moved_message_is_the_next_one_else_the_one_before() {
    let mut rows = Rows {
        items: vec![row("a", 3, None), row("a", 4, None)],
        ..Rows::default()
    };
    rows.priority.rows = vec![row("a", 1, None), row("a", 2, None)];
    let next = |id| {
        rows.neighbour(&[row("a", id, None)])
            .and_then(|place| rows.row(place))
            .map(|row| row.id)
    };
    assert_eq!(next(1), Some(2));
    assert_eq!(next(2), Some(3), "across the end of the priority group");
    assert_eq!(next(4), Some(3), "the last one has only one before it");
    assert_eq!(next(9), None);
    let after = |ids: &[i64]| {
        let left: Vec<_> = ids.iter().map(|id| row("a", *id, None)).collect();
        rows.neighbour(&left)
            .and_then(|place| rows.row(place))
            .map(|row| row.id)
    };
    assert_eq!(after(&[1, 3]), Some(2), "the first gap left behind");
    assert_eq!(after(&[3, 4]), Some(2));
    assert_eq!(after(&[1, 2, 3, 4]), None);
}

#[test]
fn related_mail_comes_last_and_never_repeats_what_is_listed() {
    let mut rows = Rows {
        items: vec![row("a", 1, Some(10)), row("a", 2, None)],
        more: true,
        ..Rows::default()
    };
    rows.relate(vec![row("a", 3, Some(10)), row("a", 4, None)]);
    assert_eq!(rows.related.len(), 1);
    assert!(!rows.shows_related(), "more matches are still to come");
    rows.more = false;
    assert!(rows.shows_related());
    let found = rows.position(row("a", 4, None), &HashMap::new());
    let expected = gpui::component::IndexPath::new(0).section(1);
    assert_eq!(found, Some(expected));
    assert_eq!(rows.row(expected).map(|row| row.id), Some(4));
}

#[test]
fn appending_batches_preserves_prefix_and_scoped_canonical_identity() {
    let mut rows = Rows {
        items: vec![row("a", 1, Some(10)), row("a", 2, None)],
        ..Rows::default()
    };
    rows.priority.rows.push(row("a", 3, Some(20)));
    rows.append(vec![
        row("a", 4, Some(10)),
        row("a", 2, Some(30)),
        row("a", 5, Some(20)),
        row("a", 1, None),
        row("b", 1, Some(10)),
        row("a", 6, Some(40)),
        row("a", 7, Some(40)),
    ]);
    let ids = rows
        .items
        .iter()
        .map(|r| (r.account.as_str(), r.id))
        .collect::<Vec<_>>();
    assert_eq!(ids, [("a", 1), ("a", 2), ("b", 1), ("a", 6)]);
    assert_eq!(rows.priority.rows.len(), 1);
    assert!(rows.items.iter().all(|r| !r.seen));
}

#[test]
fn list_dates_say_only_what_tells_them_apart() {
    let today = "2026-12-22".parse().expect("date");
    for (date, expected) in [
        ("2026-12-22T09:05:00Z", "10:05"),
        // Local midnight decides the day, not UTC.
        ("2026-12-21T23:30:00Z", "00:30"),
        ("2026-12-21T12:00:00Z", "Yesterday"),
        ("2026-12-17T12:00:00Z", "Thursday"),
        ("2026-12-15T12:00:00Z", "15 Dec"),
        ("2025-12-22T12:00:00Z", "22 Dec 2025"),
    ] {
        let timestamp = chrono::DateTime::parse_from_rfc3339(date).expect("time");
        assert_eq!(
            super::dates::short_date(timestamp.timestamp(), "Europe/Paris", today),
            expected
        );
    }
}

#[test]
fn the_next_day_begins_at_midnight_of_the_zone() {
    let time = |text: &str| {
        let time = chrono::DateTime::parse_from_rfc3339(text);
        time.expect("time").timestamp()
    };
    for (zone, now, begins) in [
        (
            "Europe/Paris",
            "2026-12-31T22:59:59Z",
            "2026-12-31T23:00:00Z",
        ),
        (
            "Europe/Paris",
            "2026-12-31T23:00:00Z",
            "2027-01-01T23:00:00Z",
        ),
        // This day has no midnight: the clocks go from 24:00 to 01:00.
        (
            "America/Havana",
            "2026-03-07T20:00:00Z",
            "2026-03-08T05:00:00Z",
        ),
        ("no zone", "2026-12-31T12:00:00Z", "2027-01-01T00:00:00Z"),
    ] {
        assert_eq!(
            super::dates::tomorrow(zone, time(now)),
            time(begins),
            "{zone}"
        );
    }
}

#[test]
fn rows_are_listed_under_how_long_ago_they_came_except_in_a_search() {
    let today: chrono::NaiveDate = "2026-12-23".parse().expect("a Wednesday");
    for (days, expected) in [
        (0, "Today"),
        (1, "Yesterday"),
        (2, "This week"),
        (3, "Last week"),
        (9, "Last week"),
        (10, "Earlier this month"),
        (23, "November"),
        (400, "November 2025"),
    ] {
        let noon = (today - chrono::Days::new(days))
            .and_hms_opt(12, 0, 0)
            .expect("noon");
        assert_eq!(
            super::date_heading(noon.and_utc().timestamp(), "Europe/Rome", today),
            expected
        );
    }
    let now = chrono::Utc::now().timestamp();
    let mut rows = Rows::default();
    let old = |id| Row {
        received_at: id,
        ..row("a", id, None)
    };
    let recent = Row {
        received_at: now,
        ..row("a", 1000, None)
    };
    rows.append(vec![recent, old(3), old(2)]);
    assert_eq!(rows.sections(), 2);
    assert_eq!(rows.section(1).len(), 2);
    let place = rows.position(old(2), &HashMap::new()).expect("place");
    assert_eq!((place.section, place.row), (1, 1));
    let offsets: Vec<_> = rows.positions().map(|(_, y)| y).collect();
    let older = HEADING * 2. + ROW;
    assert_eq!(offsets, [HEADING, older, older + ROW]);
    rows.shape = Shape::Wide;
    let offsets: Vec<_> = rows.positions().map(|(_, y)| y).collect();
    let (line, gap) = (Shape::Wide.row(), Shape::Wide.heading());
    let older = gap * 2. + line;
    assert_eq!(offsets, [gap, older, older + line]);
    assert!(gap < line, "headings are beside the rows");
    rows.searching = true;
    rows.set_dates();
    assert!(!rows.has_headings() && rows.sections() == 1);
}

#[test]
fn an_avatar_shows_initials_of_words() {
    assert_eq!(super::face("Lamp & Lens"), "Lamp Lens");
    assert_eq!(super::face("\"Ada Rossi\""), "Ada Rossi");
}

#[test]
fn a_refresh_keeps_the_visible_original_and_intra_row_offset() {
    let mut rows = Rows {
        items: (1..=10).map(|id| row("a", id, None)).collect(),
        ..Rows::default()
    };
    let anchor = rows.anchor(-px(130.)).expect("third row");
    assert_eq!(anchor.0.id, 3);
    rows.items.insert(0, row("a", 11, None));
    assert_eq!(
        rows.anchored_offset(anchor.clone(), &HashMap::new()),
        Some(-px(130.) - ROW)
    );
    // A priority section adds two fixed header heights, without opening anything.
    rows.priority.rows.push(row("b", 12, None));
    assert_eq!(
        rows.anchored_offset(anchor, &HashMap::new()),
        Some(-px(130.) - (ROW + HEADING) * 2.)
    );
    assert!(
        rows.anchor(px(0.)).is_none(),
        "at the top newer mail should be visible"
    );
}

#[test]
fn merge_preserves_passive_selection_and_intra_row_offset_across_sections() {
    let mut rows = Rows {
        items: vec![row("a", 10, Some(1)), row("a", 20, Some(2))],
        ..Rows::default()
    };
    let anchor = rows
        .anchor(-ROW - px(40.))
        .expect("40 pixels into the losing group");
    let selected = rows.items[1].clone();
    rows.items.clear();
    // A new original now represents the merged group in the priority section.
    rows.priority.rows = vec![row("b", 90, Some(9)), row("a", 30, Some(1))];
    let aliases = HashMap::from([(2, 1)]);
    assert_eq!(
        rows.position(selected.clone(), &aliases),
        Some(gpui::component::IndexPath::new(1))
    );
    assert_eq!(
        rows.anchored_offset(anchor.clone(), &aliases),
        Some(-HEADING - ROW - px(40.))
    );
    assert!(rows.priority.rows.iter().all(|row| !row.seen));
    rows.priority.rows[1].account = "b".into();
    assert!(rows.position(selected, &aliases).is_none());
    assert!(rows.anchored_offset(anchor, &aliases).is_none());
}

#[test]
fn a_full_priority_group_shows_its_limit_and_says_more_remain() {
    let mut items: Vec<u32> = (0..21).collect();
    assert!(cut_group(&mut items, 20, false));
    assert_eq!(items.len(), 20);
    assert_eq!(items.last(), Some(&19));
}

#[test]
fn a_group_of_exactly_the_limit_has_nothing_more() {
    let mut items: Vec<u32> = (0..20).collect();
    assert!(!cut_group(&mut items, 20, false));
    assert_eq!(items.len(), 20);
}

#[test]
fn show_all_keeps_every_row_and_cuts_nothing() {
    let mut items: Vec<u32> = (0..45).collect();
    assert!(!cut_group(&mut items, 20, true));
    assert_eq!(items.len(), 45);
}

#[test]
fn deadlines_read_as_a_person_says_them() {
    let today = "2026-11-04".parse().expect("date");
    assert_eq!(due_label("2026-11-04", today), "Due today");
    assert_eq!(due_label("2026-11-05", today), "Due tomorrow");
    assert_eq!(due_label("2026-11-15", today), "Due 15 Nov");
    assert_eq!(due_label("2027-01-02", today), "Due 2 Jan");
    assert_eq!(due_label("2030-11-15", today), "Due 15 Nov 2030");
    assert_eq!(due_label("2025-11-15", today), "Was due 15 Nov 2025");
    assert_eq!(due_label("2026-11-15T17:30", today), "Due 15 Nov, 17:30");
    assert_eq!(due_label("2026-11-05T09:00", today), "Due tomorrow, 09:00");
    assert_eq!(due_label("2026-11-03", today), "Was due yesterday");
    assert_eq!(due_label("not a date", today), "Has a deadline");
    assert_eq!(due_brief("2026-11-04T17:30", today), "Today");
    assert_eq!(due_brief("2026-11-05", today), "Tomorrow");
    assert_eq!(due_brief("2026-11-15", today), "15 Nov");
    assert_eq!(due_brief("2026-11-03", today), "Overdue");
    assert_eq!(due_brief("not a date", today), "Deadline");
}

#[test]
fn displayed_text_has_no_carriage_returns_for_the_input_to_draw() {
    assert_eq!(display_text("one\r\ntwo\rthree\n"), "one\ntwo\nthree\n");
    assert_eq!(display_text("Bonjour · 世界"), "Bonjour · 世界");
}

#[test]
fn received_dates_use_declared_zone_across_the_autumn_clock_change() {
    // Two UTC instants map to the repeated Paris 02:30, with distinct offsets.
    let before = chrono::DateTime::parse_from_rfc3339("2026-10-25T00:30:00Z")
        .expect("instant")
        .timestamp();
    let after = before + 3600;
    assert_eq!(date(before, "Europe/Paris"), "25 Oct 2026, 02:30 CEST");
    assert_eq!(date(after, "Europe/Paris"), "25 Oct 2026, 02:30 CET");
    assert_eq!(date(after, "UTC"), "25 Oct 2026, 01:30 UTC");
    assert_eq!(date(i64::MAX, "UTC"), "Date unavailable");
}

#[test]
fn reading_on_goes_through_the_sections_in_their_order() {
    let mut rows = Rows {
        items: vec![row("a", 2, None), row("a", 3, None)],
        ..Rows::default()
    };
    rows.priority.rows = vec![row("a", 1, None)];
    let next = |id, after| rows.beside(&row("a", id, None), after).map(|row| row.id);
    assert_eq!(
        [next(1, true), next(2, true), next(3, true)],
        [Some(2), Some(3), None]
    );
    assert_eq!([next(1, false), next(2, false)], [None, Some(1)]);
    // One that has left the list goes on from where it was.
    let mail = |id, received_at| Row {
        received_at,
        ..row("a", id, None)
    };
    rows.items = vec![mail(4, 40), mail(3, 30), mail(1, 10)];
    let next = |at, after| rows.beside(&mail(9, at), after).map(|row| row.id);
    assert_eq!([next(20, true), next(20, false)], [Some(1), Some(3)]);
    assert_eq!([next(50, true), next(50, false)], [Some(4), None]);
    assert_eq!([next(5, true), next(5, false)], [None, Some(1)]);
}

#[test]
fn a_reminder_says_its_day_in_the_time_zone_of_the_reader() {
    let at = |text: &str| {
        chrono::DateTime::parse_from_rfc3339(text)
            .expect("a time")
            .timestamp()
    };
    let now = at("2026-11-04T22:30:00Z");
    let said = |text, zone| super::dates::day_and_time(at(text), zone, now);
    assert_eq!(said("2026-11-04T22:45:00Z", "UTC"), "Today, 22:45");
    assert_eq!(said("2026-11-04T23:15:00Z", "UTC"), "Today, 23:15");
    assert_eq!(
        said("2026-11-04T23:15:00Z", "Europe/Paris"),
        "Tomorrow, 00:15"
    );
    assert_eq!(
        said("2026-11-09T08:00:00Z", "Europe/Paris"),
        "Monday, 09:00"
    );
    assert_eq!(
        said("2026-11-20T08:00:00Z", "Europe/Paris"),
        "20 Nov 2026, 09:00"
    );
}
