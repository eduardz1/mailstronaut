//! Whether mail that a program sent is out of the ordinary, by what it sent before.

use rusqlite::params;

use super::{Error, Store, kinds::Kind, kinds::Outcome};
use crate::mime::notice::Notice;

const DAY: i64 = 24 * 3600;
/// Without mail of one kind for so long, the next is out of the ordinary.
const QUIET: i64 = 30 * DAY;
/// Mail of one kind that is not further apart is about one occasion.
const OCCASION: i64 = 3 * DAY;
/// How far back mail is compared, and how much of it at most.
const LOOK_BACK: i64 = 400 * DAY;
const MOST: u32 = 500;

/// How a message of a program compares with what came from it before.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum History {
    /// Nothing like it came for long, or for much longer than usual.
    Unusual {
        /// It says that something went wrong.
        bad: bool,
        /// It went to many, so that this may be the words of an offer.
        mailing: bool,
    },
    /// Its like keeps coming, or it is no news any more.
    Usual,
    /// There is too little to tell.
    Unknown,
}

/// One message, compared with these others of the same sender. Times are in seconds.
fn compare(kind: &Kind, notice: &Notice, at: i64, others: &[(Kind, i64)]) -> History {
    let settled = |after: i64, before: i64| {
        (others.iter()).any(|(other, sent)| (after..before).contains(sent) && other.settles(kind))
    };
    if kind.outcome == Some(Outcome::Good) || settled(at, i64::MAX) {
        return History::Usual;
    }
    let known = others.iter().any(|(_, sent)| *sent <= at - QUIET);
    let mut before: Vec<i64> = (others.iter())
        .filter(|(other, sent)| *sent <= at && kind.is_like(other, &notice.names))
        .map(|(_, sent)| *sent)
        .collect();
    before.sort_unstable();
    let unusual = History::Unusual {
        bad: kind.outcome == Some(Outcome::Bad),
        mailing: notice.mailing,
    };
    let Some(latest) = before.last().copied() else {
        return if known { unusual } else { History::Unknown };
    };
    let quiet = quiet(&before);
    if at - latest > quiet {
        return unusual;
    }
    // When it began, after the last time it was quiet.
    let mut run = before.windows(2).rev();
    let began = run.find(|pair| pair[1] - pair[0] > quiet);
    let began = began.map_or(before[0], |pair| pair[1]);
    let news = known && at - began <= OCCASION && settled(latest, at);
    if news {
        unusual
    } else if at - latest <= OCCASION || before.len() >= 3 {
        History::Usual
    } else {
        History::Unknown
    }
}

/// After how long without mail of a kind the next one is out of the ordinary: a month, or twice
/// the usual time between two occasions if that is longer.
fn quiet(times: &[i64]) -> i64 {
    let first = times.first().copied();
    let next = times.windows(2).filter(|pair| pair[1] - pair[0] > OCCASION);
    let occasions: Vec<i64> = first.into_iter().chain(next.map(|pair| pair[1])).collect();
    if occasions.len() < 3 {
        return QUIET;
    }
    let mut apart: Vec<i64> = occasions.windows(2).map(|pair| pair[1] - pair[0]).collect();
    apart.sort_unstable();
    QUIET.max(2 * apart[apart.len() / 2])
}

impl Store {
    /// Compare a message with the mail that the same sender wrote before it. It counts where it
    /// is now as little as whether it was read.
    pub(super) fn history(&self, message: i64, notice: &Notice) -> Result<History, Error> {
        let mut query = self.connection.prepare_cached(
            "SELECT o.id,o.subject,o.received_at FROM messages m
             JOIN messages o ON o.account_id=m.account_id AND o.sender=m.sender
             WHERE m.id=?1 AND o.received_at>=m.received_at-?2
             ORDER BY o.received_at DESC LIMIT ?3",
        )?;
        let mut others = Vec::new();
        let mut asked = None;
        let mut rows = query.query(params![message, LOOK_BACK, MOST])?;
        while let Some(row) = rows.next()? {
            let kind = Kind::of(row.get_ref(1)?.as_str().unwrap_or_default());
            let at = row.get(2)?;
            if row.get::<_, i64>(0)? == message {
                asked = Some((kind, at));
            } else {
                others.push((kind, at));
            }
        }
        Ok(asked.map_or(History::Unknown, |(kind, at)| {
            compare(&kind, notice, at, &others)
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FAILED: &str = "api | Failed pipeline for main | 1a2b3c4d";
    const FIXED: &str = "api | Fixed pipeline for main | 5e6f7a8b";
    /// Long before the first message that is asked about.
    const HELLO: (&str, i64) = ("Welcome to the forge", 0);

    /// What becomes of the last of these, given the day of each.
    fn last(mail: &[(&str, i64)]) -> History {
        let ((subject, day), before) = mail.split_last().expect("mail");
        let others: Vec<_> = (before.iter())
            .map(|(subject, day)| (Kind::of(subject), day * DAY))
            .collect();
        compare(&Kind::of(subject), &Notice::default(), day * DAY, &others)
    }

    fn days(subject: &str, days: impl IntoIterator<Item = i64>) -> Vec<(&str, i64)> {
        core::iter::once(HELLO)
            .chain(days.into_iter().map(|day| (subject, day)))
            .collect()
    }

    #[test]
    fn a_failure_after_months_of_quiet_is_news_and_one_of_many_is_not() {
        let bad = History::Unusual {
            bad: true,
            mailing: false,
        };
        assert_eq!(last(&days(FAILED, [100])), bad);
        assert_eq!(last(&days(FAILED, [100, 101])), History::Usual);
        assert_eq!(last(&days(FAILED, 100..140)), History::Usual);
        assert_eq!(last(&days(FAILED, [100, 101, 102, 300])), bad);
        // Back from holidays.
        assert_eq!(last(&days(FAILED, (100..110).chain([130]))), History::Usual);
    }

    #[test]
    fn many_successes_do_not_hide_the_first_failure() {
        let mut mail = days("api | Successful pipeline for main | 1", 60..100);
        mail.push((FAILED, 100));
        assert_eq!(
            last(&mail),
            History::Unusual {
                bad: true,
                mailing: false
            }
        );
    }

    #[test]
    fn a_fix_takes_the_failure_back_and_the_next_one_is_news_again() {
        let mail = days(FAILED, [100]);
        let fixed = [&mail[..], &[(FIXED, 101)]].concat();
        assert_eq!(last(&fixed), History::Usual);
        let failed = (Kind::of(FAILED), 100 * DAY);
        let after = [(Kind::of(FIXED), 101 * DAY)];
        assert_eq!(
            compare(&failed.0, &Notice::default(), failed.1, &after),
            History::Usual
        );
        let again = [&fixed[..], &[(FAILED, 102)]].concat();
        assert_eq!(
            last(&again),
            History::Unusual {
                bad: true,
                mailing: false
            }
        );
        // One that fails and is fixed all the time is nothing new.
        let flaky: Vec<_> = (100..120)
            .flat_map(|day| [(FAILED, day), (FIXED, day)])
            .chain([(FAILED, 120)])
            .collect();
        assert_eq!(last(&[&[HELLO], &flaky[..]].concat()), History::Usual);
    }

    #[test]
    fn what_comes_every_few_months_is_expected_then() {
        let mail = "Rappel : déclaration de TVA";
        let good = History::Unusual {
            bad: false,
            mailing: false,
        };
        assert_eq!(last(&days(mail, [91, 182])), good);
        assert_eq!(last(&days(mail, [91, 182, 273, 364])), History::Usual);
    }

    #[test]
    fn a_sender_that_just_began_has_no_history() {
        assert_eq!(last(&[(FAILED, 100)]), History::Unknown);
        assert_eq!(last(&[(FAILED, 90), (FAILED, 100)]), History::Unknown);
    }
}
