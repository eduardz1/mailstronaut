//! What the reader is told about a message that needs attention.

use mailstronaut_core::store::analysis::DeadlineCorrection;
use mailstronaut_priority::{Analysis, Deadline, Reason};

/// The deadline that sets the expiry, as local date and optional time.
pub(super) fn due(analysis: &Analysis) -> Option<String> {
    let expires_at = analysis.expires_at?;
    let deadline = analysis
        .deadlines
        .iter()
        .find(|deadline| deadline.ends_at == Some(expires_at))?;
    Some(deadline.time.map_or_else(
        || deadline.date.to_string(),
        |time| format!("{}T{}", deadline.date, time.format("%H:%M")),
    ))
}

/// What a message wants of its reader, in one line, and what that is based on.
#[derive(Debug, Eq, PartialEq)]
pub struct Note {
    pub headline: String,
    pub reasons: Vec<String>,
}

/// The date that decides how long a message needs attention, or else the first certain one.
fn certain_deadline(analysis: &Analysis) -> Option<&Deadline> {
    let certain = |deadline: &&Deadline| deadline.ends_at.is_some();
    let mut deadlines = analysis.deadlines.iter().filter(certain);
    deadlines
        .clone()
        .find(|deadline| deadline.ends_at == analysis.expires_at)
        .or_else(|| deadlines.next())
}

/// The deadline that [`note`] names.
pub fn shown_deadline(analysis: &Analysis) -> Option<&Deadline> {
    certain_deadline(analysis).or_else(|| analysis.deadlines.first())
}

/// One line about a message that wants something. Nothing is said about mail that wants
/// nothing, such as an advertisement with a date in it.
pub fn note(
    analysis: Option<&Analysis>,
    corrected: Option<&DeadlineCorrection>,
    today: chrono::NaiveDate,
) -> Option<Note> {
    if let Some(chosen) = corrected {
        return Some(Note {
            headline: due_on("Due", chosen.date, chosen.time, today),
            reasons: vec![format!("You chose this date ({}).", chosen.zone)],
        });
    }
    let analysis = analysis?;
    let because = |reason| analysis.reasons.contains(&reason);
    if !analysis.priority && (because(Reason::BulkMail) || because(Reason::NoActionNeeded)) {
        return None;
    }
    let headline = if let Some(deadline) = certain_deadline(analysis) {
        let quote = deadline.quote.to_lowercase();
        let verb = if REPLY.iter().any(|word| quote.contains(word)) {
            "Reply by"
        } else {
            "Due"
        };
        due_on(verb, deadline.date, deadline.time, today)
    } else if analysis.priority {
        let said = analysis.reasons.iter().find_map(|reason| {
            Some(match reason {
                Reason::Assigned => "Assigned to you",
                Reason::ReviewAsked => "Asks for your review",
                Reason::Mentioned => "Mentions you",
                Reason::Answered => "Replies to you",
                Reason::Addressed => "Sent to you directly, and to a list",
                Reason::Problem => "Something may need fixing",
                Reason::Unusual => "Unusual for this sender",
                Reason::Rule => "Marked by one of your rules",
                Reason::ActionRequested => "Asks you for something",
                Reason::Urgent => "Says it is urgent",
                _ => return None,
            })
        });
        said.unwrap_or("Needs attention").to_owned()
    } else {
        // An uncertain date is quoted for the reader to judge, and decides nothing.
        let unsure = analysis.deadlines.first()?;
        format!("Possible deadline: “{}”", unsure.quote)
    };
    Some(Note {
        headline,
        reasons: why(analysis)
            .into_iter()
            .chain(analysis.deadlines.iter().map(evidence))
            .collect(),
    })
}

/// Words that make a deadline one for an answer, in the languages dates are read in.
const REPLY: [&str; 7] = [
    "reply", "respond", "answer", "rsvp", "répon", "repon", "rispo",
];

fn due_on(
    verb: &str,
    date: chrono::NaiveDate,
    time: Option<chrono::NaiveTime>,
    today: chrono::NaiveDate,
) -> String {
    let verb = if date < today { "Was due" } else { verb };
    let day = crate::mailbox::dates::due_day(date, today);
    time.map_or_else(
        || format!("{verb} {day}"),
        |time| format!("{verb} {day}, {}", time.format("%H:%M")),
    )
}

/// Why a message was put in the priority group, in words, if it was.
fn why(analysis: &Analysis) -> Option<String> {
    let reasons: Vec<_> = analysis
        .reasons
        .iter()
        .filter(|_| analysis.priority)
        .filter_map(|reason| match reason {
            Reason::DirectRecipient => Some("addressed to you"),
            Reason::KnownSender => Some("from someone you have written to"),
            Reason::ActionRequested => Some("asks you for something"),
            Reason::Problem => Some("something may need fixing"),
            Reason::Urgent => Some("says it is urgent"),
            Reason::Deadline => Some("states a deadline"),
            Reason::Rule => Some("one of your rules says so"),
            Reason::Assigned => Some("assigned to you"),
            Reason::ReviewAsked => Some("asks for your review"),
            Reason::Mentioned => Some("mentions you"),
            Reason::Answered => Some("replies to you or about what is yours"),
            Reason::Addressed => Some("sent to you directly and to a list"),
            Reason::Unusual => Some("this sender has sent nothing like it for a while"),
            Reason::NoActionNeeded | Reason::BulkMail | Reason::AlreadyExpired | Reason::Usual => {
                None
            }
        })
        .collect();
    (!reasons.is_empty()).then(|| format!("Needs attention: {}.", reasons.join(", ")))
}

/// A date with the exact words it came from and anything assumed about it.
fn evidence(deadline: &Deadline) -> String {
    if deadline.ends_at.is_none() {
        return format!("“{}” could not be read with certainty.", deadline.quote);
    }
    let date = deadline.date.format("%-d %B %Y");
    let when = deadline.time.map_or_else(
        || date.to_string(),
        |time| format!("{date}, {}", time.format("%H:%M")),
    );
    let zone = if deadline.zone_assumed {
        format!("{}, assumed", deadline.zone)
    } else {
        "as stated".to_owned()
    };
    format!("“{}” is read as {when} ({zone}).", deadline.quote)
}
