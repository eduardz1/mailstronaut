//! How dates read in the list.

/// The declared timezone, else the system's, else UTC. Civil-time features such as
/// "tomorrow morning" need a real zone even when the configuration leaves it out.
pub fn local_zone(declared: Option<&str>) -> String {
    declared
        .map(str::to_owned)
        .or_else(|| iana_time_zone::get_timezone().ok())
        .filter(|zone| zone.parse::<chrono_tz::Tz>().is_ok())
        .unwrap_or_else(|| "UTC".into())
}

fn civil(timestamp: i64, zone: &str) -> Option<chrono::DateTime<chrono_tz::Tz>> {
    let zone = zone.parse::<chrono_tz::Tz>().unwrap_or(chrono_tz::UTC);
    Some(chrono::DateTime::from_timestamp(timestamp, 0)?.with_timezone(&zone))
}

/// As little of a date as tells it apart from the others in a list.
pub fn short_date(timestamp: i64, zone: &str, today: chrono::NaiveDate) -> String {
    use chrono::Datelike as _;
    let Some(date) = civil(timestamp, zone) else {
        return String::new();
    };
    let format = match (today - date.date_naive()).num_days() {
        0 => "%H:%M",
        1 => "Yesterday",
        2..=6 => "%A",
        _ if date.year() == today.year() => "%-d %b",
        _ => "%-d %b %Y",
    };
    date.format(format).to_string()
}

/// The heading a row belongs under: the further back, the coarser.
pub fn date_heading(timestamp: i64, zone: &str, today: chrono::NaiveDate) -> String {
    use chrono::Datelike as _;
    let Some(date) = civil(timestamp, zone).map(|date| date.date_naive()) else {
        return "Undated".into();
    };
    let week = |date: chrono::NaiveDate| date.week(chrono::Weekday::Mon).first_day();
    let format = match (today - date).num_days() {
        ..=0 => "Today",
        1 => "Yesterday",
        _ if week(date) == week(today) => "This week",
        _ if week(date) == week(today) - chrono::Days::new(7) => "Last week",
        _ if date.year() != today.year() => "%B %Y",
        _ if date.month() == today.month() => "Earlier this month",
        _ => "%B",
    };
    date.format(format).to_string()
}

/// A date and time without the zone, for the top of an open message.
pub fn long_date(timestamp: i64, zone: &str) -> String {
    civil(timestamp, zone).map_or_else(String::new, |date| {
        date.format("%a %-d %b %Y, %H:%M").to_string()
    })
}

/// Display follows the declared timezone; date formatting stays in Chrono.
pub fn date(timestamp: i64, zone: &str) -> String {
    civil(timestamp, zone).map_or_else(
        || "Date unavailable".into(),
        |date| date.format("%-d %b %Y, %H:%M %Z").to_string(),
    )
}

/// The day of a deadline as a person says it, relative to today in the same zone. The year
/// is left out only while the day and month cannot be taken for another one.
pub fn due_day(date: chrono::NaiveDate, today: chrono::NaiveDate) -> String {
    match (date - today).num_days() {
        0 => "today".to_owned(),
        1 => "tomorrow".to_owned(),
        -1 => "yesterday".to_owned(),
        days if days.abs() > 180 => date.format("%-d %b %Y").to_string(),
        _ => date.format("%-d %b").to_string(),
    }
}

/// A time soon before or after this one, as a person says it.
pub fn day_and_time(timestamp: i64, zone: &str, now: i64) -> String {
    let (Some(at), Some(now)) = (civil(timestamp, zone), civil(now, zone)) else {
        return "Date unavailable".into();
    };
    let day = match (at.date_naive() - now.date_naive()).num_days() {
        -1 => "Yesterday".into(),
        0 => "Today".into(),
        1 => "Tomorrow".into(),
        2..=6 => at.format("%A").to_string(),
        _ => at.format("%-d %b %Y").to_string(),
    };
    format!("{day}, {}", at.format("%H:%M"))
}

/// A stored deadline, which is an ISO local date with or without a time.
pub fn due_label(due: &str, today: chrono::NaiveDate) -> String {
    let (date, time) = due
        .split_once(['T', ' '])
        .map_or((due, None), |(date, time)| (date, Some(time)));
    let Ok(date) = date.parse::<chrono::NaiveDate>() else {
        return "Has a deadline".into();
    };
    let day = due_day(date, today);
    let due = if date < today { "Was due" } else { "Due" };
    time.map_or_else(
        || format!("{due} {day}"),
        |time| format!("{due} {day}, {time}"),
    )
}

/// The same in one word, beside a ring that says what it is.
pub fn due_brief(due: &str, today: chrono::NaiveDate) -> String {
    match crate::countdown::day(due) {
        None => "Deadline".into(),
        Some(date) if date < today => "Overdue".into(),
        Some(date) if date == today => "Today".into(),
        Some(date) if Some(date) == today.succ_opt() => "Tomorrow".into(),
        Some(date) => due_day(date, today),
    }
}

/// When the next day begins in a zone.
pub fn tomorrow(zone: &str, now: i64) -> i64 {
    let next = || {
        let zone = zone.parse::<chrono_tz::Tz>().unwrap_or(chrono_tz::UTC);
        let day = civil(now, zone.name())?.date_naive().succ_opt()?;
        // Where the clocks go forward at midnight, the day begins at one.
        (0..3).find_map(|hour| {
            let begins = day.and_hms_opt(hour, 0, 0)?.and_local_timezone(zone);
            Some(begins.earliest()?.timestamp())
        })
    };
    next().unwrap_or(now + 3600)
}

pub fn mailbox_today(zone: &str) -> chrono::NaiveDate {
    let zone = zone.parse::<chrono_tz::Tz>().unwrap_or(chrono_tz::UTC);
    chrono::Utc::now().with_timezone(&zone).date_naive()
}
