//! Invitations to meetings that come by mail, and the answers to them.
//!
//! Only what a message carries is read. There is no calendar here: "yes" is a mail to the
//! organiser with the data their calendar understands, and the event itself can be handed to
//! the calendar program of the desktop.

use calcard::{
    common::timezone::Tz,
    icalendar::{
        ICalendar, ICalendarComponent, ICalendarComponentType, ICalendarEntry, ICalendarFrequency,
        ICalendarMethod, ICalendarParameter, ICalendarParameterName, ICalendarParameterValue,
        ICalendarParticipationStatus, ICalendarProperty, ICalendarRecurrenceRule, ICalendarStatus,
        ICalendarValue, ICalendarWeekday, Uri, dates::TimeOrDelta,
    },
};
use chrono::{DateTime, Datelike as _, NaiveDate, NaiveDateTime, TimeDelta, Utc};
use mailstronaut_config::Account;
use mailstronaut_mail::{
    address,
    compose::{self, Answer, Choice, Content},
};

use crate::{
    mime::{Projection, visible},
    reply::{self, Kind},
    store::drafts::Draft,
};

/// More than any invitation needs, and little enough to read while a message opens.
const BYTES: usize = 512 * 1024;
const NAME: &str = "-//Mailstronaut//Mailstronaut//EN";

/// What the message is about.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Purpose {
    /// Somebody wants to know whether the reader comes.
    Question,
    /// The event does not take place.
    Cancelled,
    /// Somebody answers an invitation of the reader.
    Answered,
    /// An event to know about, without a question.
    Notice,
}

/// When an event takes place.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum When {
    /// Whole days, both included.
    Days(NaiveDate, NaiveDate),
    /// Two instants, the same everywhere.
    Times(DateTime<Utc>, DateTime<Utc>),
    /// What the clock shows in a place that is not known here, with the name it was given.
    Clock(NaiveDateTime, NaiveDateTime, Option<String>),
}

impl When {
    /// Such as "Tuesday 5 January 2027, 14:00–15:00", on the clocks of a zone.
    #[must_use]
    pub fn text(&self, zone: chrono_tz::Tz) -> String {
        let (start, end, place) = match self {
            Self::Days(first, last) if first == last => return long(*first),
            Self::Days(first, last) => return format!("{} – {}", long(*first), long(*last)),
            Self::Times(start, end) => (
                start.with_timezone(&zone).naive_local(),
                end.with_timezone(&zone).naive_local(),
                None,
            ),
            Self::Clock(start, end, place) => (*start, *end, place.as_deref()),
        };
        let mut text = format!("{}, {}", long(start.date()), start.format("%H:%M"));
        if end.date() != start.date() {
            text = format!("{text} – {}, {}", long(end.date()), end.format("%H:%M"));
        } else if end != start {
            text = format!("{text}–{}", end.format("%H:%M"));
        }
        match place {
            Some(place) => format!("{text} ({place})"),
            None => text,
        }
    }

    fn over(&self, now: DateTime<Utc>) -> bool {
        // A day can still be going on elsewhere.
        let clock = now.naive_utc() - TimeDelta::hours(14);
        match self {
            Self::Days(_, last) => *last < clock.date(),
            Self::Times(_, end) => *end < now,
            Self::Clock(_, end, _) => *end < clock,
        }
    }
}

fn long(date: NaiveDate) -> String {
    date.format("%A %-d %B %Y").to_string()
}

/// Somebody who comes, or asks others to.
#[derive(Clone, Eq, PartialEq)]
pub struct Person {
    /// How they are called there.
    pub name: Option<String>,
    /// Where they get mail.
    pub address: String,
    /// What they are known to have answered.
    pub choice: Option<Choice>,
}

impl Person {
    fn of(entry: &ICalendarEntry) -> Option<Self> {
        let (address, misplaced) = calendar_user(entry)?;
        let address = address::parse(address)?.to_string();
        let name = entry
            .parameter(&ICalendarParameterName::Cn)
            .and_then(ICalendarParameterValue::as_text)
            .or(misplaced)
            .map(visible)
            .filter(|name| !name.is_empty() && *name != address);
        let choice = match entry.parameter(&ICalendarParameterName::Partstat) {
            Some(ICalendarParameterValue::Partstat(status)) => match status {
                ICalendarParticipationStatus::Accepted => Some(Choice::Accepted),
                ICalendarParticipationStatus::Tentative => Some(Choice::Tentative),
                ICalendarParticipationStatus::Declined => Some(Choice::Declined),
                _ => None,
            },
            _ => None,
        };
        Some(Self {
            name,
            address,
            choice,
        })
    }

    /// The name, or else the address.
    #[must_use]
    pub fn shown(&self) -> &str {
        self.name.as_deref().unwrap_or(&self.address)
    }

    /// Whether this is the reader, by any address of the account.
    #[must_use]
    pub fn is(&self, account: &Account) -> bool {
        core::iter::once(&account.address)
            .chain(&account.aliases)
            .any(|own| reply::same_address(own, &self.address))
    }
}

impl core::fmt::Debug for Person {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Person(<private>)")
    }
}

/// The address of a guest or organiser. Some calendars write `ORGANIZER:CN=Ada:MAILTO:…`, with the
/// name where the address should begin; it comes second.
fn calendar_user(entry: &ICalendarEntry) -> Option<(&str, Option<&str>)> {
    let value = entry.calendar_address()?.trim();
    let scheme = "mailto:";
    let Some(at) = value.to_ascii_lowercase().rfind(scheme) else {
        return Some((value, None));
    };
    let name = value[..at].trim_end_matches(':').strip_prefix("CN=");
    Some((value[at + scheme.len()..].trim(), name))
}

/// One event as a message describes it.
#[derive(Clone)]
pub struct Invitation {
    /// What the message is about.
    pub purpose: Purpose,
    /// What the event is called.
    pub title: String,
    /// The event, or the first one of several.
    pub when: When,
    /// Such as "Every week on Tuesday", if it takes place more than once.
    pub repeats: Option<String>,
    /// A room, an address, or often a link.
    pub place: Option<String>,
    /// Who gets the answer.
    pub organizer: Option<Person>,
    /// Everybody who is asked.
    pub guests: Vec<Person>,
    /// What stays the same when the event changes.
    pub event: String,
    /// Which version of the event this is.
    pub sequence: i64,
    /// How many other events came along.
    pub others: usize,
    calendar: ICalendar,
    component: usize,
}

impl core::fmt::Debug for Invitation {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Invitation(<private mail>)")
    }
}

impl Invitation {
    /// The first event a message carries, and which attachment it is.
    #[must_use]
    pub fn of(message: &Projection) -> Option<(usize, Self)> {
        message
            .attachments
            .iter()
            .enumerate()
            .filter(|(_, part)| {
                let kind = part.media_type.as_deref().unwrap_or_default();
                let named = part.name.as_deref().is_some_and(|name| {
                    std::path::Path::new(name)
                        .extension()
                        .is_some_and(|extension| extension.eq_ignore_ascii_case("ics"))
                });
                part.decoded_size <= BYTES
                    && (named
                        || kind.eq_ignore_ascii_case("text/calendar")
                        || kind.eq_ignore_ascii_case("application/ics"))
            })
            .find_map(|(index, _)| Some((index, Self::parse(&message.attachment_text(index)?)?)))
    }

    /// Read calendar data. `None` if there is no event in it.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let calendar = ICalendar::parse(text.trim_start_matches('\u{feff}')).ok()?;
        let events = || {
            let components = calendar.components.iter().enumerate();
            components.filter(|(_, component)| component.component_type.is_event())
        };
        // Changed days of a repeated event come along with the event itself.
        let (component, event) = events()
            .find(|(_, event)| !event.has_property(&ICalendarProperty::RecurrenceId))
            .or_else(|| events().next())?;
        let cancelled = event
            .status()
            .is_some_and(|status| *status == ICalendarStatus::Cancelled);
        let method = calendar.components.first().and_then(|root| {
            let value = root.property(&ICalendarProperty::Method)?.values.first()?;
            match value {
                ICalendarValue::Method(method) => Some(method.clone()),
                _ => None,
            }
        });
        let purpose = match method {
            Some(ICalendarMethod::Cancel) => Purpose::Cancelled,
            _ if cancelled => Purpose::Cancelled,
            Some(ICalendarMethod::Request) => Purpose::Question,
            Some(ICalendarMethod::Reply) => Purpose::Answered,
            Some(ICalendarMethod::Publish) | None => Purpose::Notice,
            // Proposals of other times and the like are for a calendar to handle.
            Some(_) => return None,
        };
        let text = |name| {
            let value = event.property(&name)?.values.first()?.as_text()?;
            Some(visible(value)).filter(|value| !value.is_empty())
        };
        let person = |name| event.properties(&name).filter_map(Person::of).collect();
        let mut organizers: Vec<_> = person(ICalendarProperty::Organizer);
        let day = event
            .property(&ICalendarProperty::RecurrenceId)
            .and_then(|entry| entry.values.first()?.as_partial_date_time())
            .and_then(|date| Some(date.to_date_time()?.date_time.to_string()))
            .unwrap_or_default();
        Some(Self {
            purpose,
            title: text(ICalendarProperty::Summary).unwrap_or_else(|| "Event".into()),
            when: when(&calendar, component, event)?,
            repeats: event.property(&ICalendarProperty::Rrule).and_then(|entry| {
                match entry.values.first()? {
                    ICalendarValue::RecurrenceRule(rule) => Some(repeats(rule)),
                    _ => None,
                }
            }),
            place: text(ICalendarProperty::Location),
            organizer: (!organizers.is_empty()).then(|| organizers.remove(0)),
            guests: person(ICalendarProperty::Attendee),
            event: format!("{} {day}", event.uid()?),
            sequence: event
                .property(&ICalendarProperty::Sequence)
                .and_then(|entry| entry.values.first()?.as_integer())
                .unwrap_or_default(),
            others: events()
                .filter(|(other, event)| {
                    *other != component && !event.has_property(&ICalendarProperty::RecurrenceId)
                })
                .count(),
            component,
            calendar,
        })
    }

    /// What [`Self::event`] is for all days of an event that is repeated.
    #[must_use]
    pub fn series(&self) -> String {
        let event = &self.calendar.components[self.component];
        format!("{} ", event.uid().unwrap_or_default())
    }

    /// Who gets the answer, with their address if the message is from another one.
    #[must_use]
    pub fn asker(&self, message: &Projection) -> Option<String> {
        let who = self.organizer.as_ref()?;
        let sent = message.headers.from.iter().any(|from| {
            let from = from.address.as_deref();
            from.is_some_and(|from| reply::same_address(from, &who.address))
        });
        Some(match &who.name {
            Some(name) if !sent => format!("{name} ({})", who.address),
            _ => who.shown().to_owned(),
        })
    }

    /// Whether an answer from this account means something: somebody else asks, and the event
    /// is not over.
    #[must_use]
    pub fn asks(&self, account: &Account, now: DateTime<Utc>) -> bool {
        self.purpose == Purpose::Question
            && self.organizer.as_ref().is_some_and(|who| !who.is(account))
            && (self.repeats.is_some() || !self.when.over(now))
    }

    /// What the organiser already knows of this account's answer.
    #[must_use]
    pub fn known(&self, account: &Account) -> Option<Choice> {
        self.guests.iter().find(|who| who.is(account))?.choice
    }

    /// The mail that answers, ready to send.
    ///
    /// # Errors
    /// If the message cannot be answered at all, or names nobody to answer to.
    pub fn answer(
        &self,
        account: &Account,
        message: &Projection,
        choice: Choice,
        zone: chrono_tz::Tz,
        now: DateTime<Utc>,
    ) -> Result<Draft, reply::Error> {
        let organizer = self.organizer.as_ref().ok_or(reply::Error::Addresses)?;
        let invalid = |_| reply::Error::Addresses;
        let mut draft = reply::prepare(account, &[], message, Kind::Reply)?;
        // An invitation often reaches an address other than the one it names.
        let invited = self.guests.iter().find(|who| who.is(account));
        if let Some(own) = invited.and_then(|who| {
            core::iter::once(&account.address)
                .chain(&account.aliases)
                .find(|own| reply::same_address(own, &who.address))
        }) {
            draft.content.from = compose::sender(own, &account.display_name).map_err(invalid)?;
        }
        let from = compose::address(&draft.content.from).map_err(invalid)?;
        let word = match choice {
            Choice::Accepted => "Accepted",
            Choice::Tentative => "Maybe",
            Choice::Declined => "Declined",
        };
        let will = match choice {
            Choice::Accepted => "will come",
            Choice::Tentative => "may come",
            Choice::Declined => "cannot come",
        };
        let name = Some(account.display_name.as_str()).filter(|name| !name.is_empty());
        let mut title = self.title.clone();
        title.truncate(title.floor_char_boundary(500));
        draft.content = Content {
            to: compose::sender(
                &organizer.address,
                organizer.name.as_deref().unwrap_or_default(),
            )
            .map_err(invalid)?,
            cc: String::new(),
            subject: format!("{word}: {title}"),
            body: format!(
                "{} {will}.\n\n{title}\n{}",
                name.unwrap_or(&from),
                self.when.text(zone)
            ),
            quote: String::new(),
            answer: Some(Answer {
                calendar: self.reply(&from, name, choice, now),
                event: self.event.clone(),
                sequence: self.sequence,
                choice,
            }),
            ..draft.content
        };
        Ok(draft)
    }

    /// The answer in the words of RFC 5546: the same event, with only the one who answers.
    fn reply(
        &self,
        address: &str,
        name: Option<&str>,
        choice: Choice,
        now: DateTime<Utc>,
    ) -> String {
        use ICalendarProperty as P;
        let source = &self.calendar.components[self.component];
        let mut attendee = source
            .properties(&P::Attendee)
            .find(|entry| {
                calendar_user(entry).is_some_and(|(known, _)| reply::same_address(known, address))
            })
            .cloned()
            .unwrap_or_else(|| {
                ICalendarEntry::new(P::Attendee)
                    .with_param_opt(name.map(|name| ICalendarParameter::cn(name.to_owned())))
                    .with_value(ICalendarValue::Uri(Uri::Location(format!(
                        "mailto:{address}"
                    ))))
            });
        attendee.params.retain(|param| {
            !matches!(
                param.name,
                ICalendarParameterName::Partstat | ICalendarParameterName::Rsvp
            )
        });
        attendee.add_param(ICalendarParameter::new(
            ICalendarParameterName::Partstat,
            match choice {
                Choice::Accepted => ICalendarParticipationStatus::Accepted,
                Choice::Tentative => ICalendarParticipationStatus::Tentative,
                Choice::Declined => ICalendarParticipationStatus::Declined,
            },
        ));
        let mut event = ICalendarComponent::new(ICalendarComponentType::VEvent);
        event.entries = source
            .entries
            .iter()
            .filter(|entry| {
                matches!(
                    entry.name,
                    P::Uid
                        | P::RecurrenceId
                        | P::Sequence
                        | P::Organizer
                        | P::Dtstart
                        | P::Dtend
                        | P::Duration
                        | P::Rrule
                        | P::Summary
                        | P::Location
                )
            })
            .cloned()
            .collect();
        event.add_dtstamp(calcard::common::PartialDateTime::from_utc_timestamp(
            now.timestamp(),
        ));
        event.entries.push(attendee);
        let mut root = ICalendarComponent::new(ICalendarComponentType::VCalendar);
        root.add_property(P::Version, "2.0");
        root.add_property(P::Prodid, NAME);
        root.add_property(P::Method, ICalendarMethod::Reply);
        root.component_ids = vec![1];
        let mut answer = ICalendar {
            components: vec![root, event],
        };
        answer.copy_timezones(&self.calendar);
        // Zones go before what uses them.
        let zones = &mut answer.components[0].component_ids;
        zones.rotate_left(1);
        answer.to_string()
    }
}

fn when(calendar: &ICalendar, id: usize, event: &ICalendarComponent) -> Option<When> {
    let entry = event.property(&ICalendarProperty::Dtstart)?;
    let date = entry.values.first()?.as_partial_date_time()?;
    // One is enough; those that repeat forever would not end.
    let mut single = calendar.clone();
    for (other, component) in single.components.iter_mut().enumerate() {
        if other == id {
            component.entries.retain(|entry| {
                !matches!(
                    entry.name,
                    ICalendarProperty::Rrule
                        | ICalendarProperty::Rdate
                        | ICalendarProperty::Exdate
                        | ICalendarProperty::RecurrenceId
                )
            });
        } else if component.component_type.has_time_ranges() {
            component.entries.clear();
        }
    }
    let found = single.expand_dates(Tz::Floating, 1).events;
    let found = found
        .into_iter()
        .find(|found| found.comp_id as usize == id)?;
    let start = found.start;
    let end = match found.end {
        TimeOrDelta::Time(end) => end,
        // Without an end the library fills the day, which nobody said.
        TimeOrDelta::Delta(_)
            if date.has_time() && !event.has_property(&ICalendarProperty::Duration) =>
        {
            start
        }
        TimeOrDelta::Delta(length) => start.checked_add_signed(length)?,
    };
    let end = end.max(start);
    Some(if !date.has_time() {
        let first = start.naive_local().date();
        let last = end.naive_local().date().pred_opt()?;
        When::Days(first, last.max(first))
    } else if start.timezone().is_floating() {
        let zone = entry.tz_id().map(visible).filter(|zone| !zone.is_empty());
        When::Clock(start.naive_local(), end.naive_local(), zone)
    } else {
        When::Times(start.with_timezone(&Utc), end.with_timezone(&Utc))
    })
}

fn repeats(rule: &ICalendarRecurrenceRule) -> String {
    let unit = match rule.freq {
        ICalendarFrequency::Yearly => "year",
        ICalendarFrequency::Monthly => "month",
        ICalendarFrequency::Weekly => "week",
        ICalendarFrequency::Daily => "day",
        ICalendarFrequency::Hourly => "hour",
        ICalendarFrequency::Minutely => "minute",
        ICalendarFrequency::Secondly => "second",
    };
    let mut text = match rule.interval {
        Some(interval) if interval > 1 => format!("Every {interval} {unit}s"),
        _ => format!("Every {unit}"),
    };
    let days: Vec<_> = rule
        .byday
        .iter()
        .filter(|day| day.ordwk.is_none())
        .map(|day| match day.weekday {
            ICalendarWeekday::Monday => "Monday",
            ICalendarWeekday::Tuesday => "Tuesday",
            ICalendarWeekday::Wednesday => "Wednesday",
            ICalendarWeekday::Thursday => "Thursday",
            ICalendarWeekday::Friday => "Friday",
            ICalendarWeekday::Saturday => "Saturday",
            ICalendarWeekday::Sunday => "Sunday",
        })
        .collect();
    if rule.freq == ICalendarFrequency::Weekly
        && let Some((last, others)) = days.split_last()
    {
        text.push_str(" on ");
        if !others.is_empty() {
            text.push_str(&others.join(", "));
            text.push_str(" and ");
        }
        text.push_str(last);
    }
    if let Some(count) = rule.count {
        text = format!("{text}, {count} times");
    } else if let Some(until) = rule.until.as_ref().and_then(|date| {
        let (year, month) = (date.year?, date.month?);
        NaiveDate::from_ymd_opt(year.into(), month.into(), date.day?.into())
    }) {
        text = format!("{text}, until {} {}", until.format("%-d %B"), until.year());
    }
    text
}
