//! Stored priority results, and which messages are in the priority group right now.
//!
//! The store owns final eligibility, not whatever produced a result: reading, dismissing
//! and expiry are decided here, so that a late result can never bring a message back.

use std::collections::{HashMap, HashSet};

use chrono::{Days, LocalResult, NaiveDate, NaiveTime, TimeZone as _};
use chrono_tz::Tz;
use rusqlite::{OptionalExtension as _, params};
use serde::{Deserialize, Serialize};

use super::{
    Error, Store,
    history::History,
    personal::{Letter, Reader},
};
use crate::mime::notice::{Notice, Personal};

/// A deadline explicitly entered by the reader.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct DeadlineCorrection {
    /// The selected civil date.
    pub date: NaiveDate,
    /// An explicit time, or the end of the selected date.
    pub time: Option<NaiveTime>,
    /// The timezone in effect when the user made the correction.
    pub zone: String,
    /// The fixed expiration instant in Unix seconds.
    pub ends_at: i64,
}

/// One explicit correction to the deadline of a cached original.
#[derive(Clone, Debug)]
pub struct CorrectDeadline {
    /// The original's owning account.
    pub account: String,
    /// Message ID.
    pub message: i64,
    /// The selected civil date.
    pub date: NaiveDate,
    /// An explicit time, or the end of the selected date.
    pub time: Option<NaiveTime>,
    /// The timezone used to interpret the selection.
    pub zone: Tz,
}

impl CorrectDeadline {
    /// Resolve the civil time. An ambiguous or nonexistent explicit time has no
    /// single instant and must be corrected at the input.
    #[must_use]
    pub fn resolve(&self) -> Option<DeadlineCorrection> {
        let ends_at = if let Some(time) = self.time {
            self.zone
                .from_local_datetime(&self.date.and_time(time))
                .single()?
        } else {
            let next = self.date.checked_add_days(Days::new(1))?;
            let midnight = next.and_hms_opt(0, 0, 0)?;
            let boundary = match self.zone.from_local_datetime(&midnight) {
                LocalResult::Single(at) | LocalResult::Ambiguous(at, _) => at,
                LocalResult::None => self
                    .zone
                    .from_local_datetime(&self.date.and_hms_opt(23, 59, 59)?)
                    .single()?
                    .checked_add_signed(chrono::TimeDelta::seconds(1))?,
            };
            // A calendar date skipped entirely by this zone has no deadline.
            if boundary
                .checked_sub_signed(chrono::TimeDelta::seconds(1))?
                .date_naive()
                != self.date
            {
                return None;
            }
            boundary
        };
        Some(DeadlineCorrection {
            date: self.date,
            time: self.time,
            zone: self.zone.name().into(),
            ends_at: ends_at.timestamp(),
        })
    }
}

/// A newly arrived message, as far as announcing it needs.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NewMail {
    /// Message ID.
    pub id: i64,
    /// Displayed sender.
    pub sender: String,
    /// Decoded subject.
    pub subject: String,
    /// When the message arrived, in Unix seconds.
    pub received_at: i64,
}

/// What is known about a message without looking at what it asks for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Standing {
    /// The reader wrote it.
    Own,
    /// A rule of the reader decides whether it needs attention.
    Rule(bool),
    /// Other people talk in it, with the reader in a way that is not just a subscription, or
    /// without.
    Conversation(Option<Personal>),
    /// A program tells of something that happened.
    Event(History),
    /// None of these.
    Ordinary,
}

/// A message waiting for analysis.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AnalysisInput {
    /// Message ID.
    pub id: i64,
    /// Owning account.
    pub account: String,
    /// Decoded subject.
    pub subject: String,
    /// Readable text, or `None` if there is none, as with encrypted mail.
    pub body: Option<String>,
    /// The sender's address.
    pub from: Option<String>,
    /// Primary recipients' addresses.
    pub to: Vec<String>,
    /// Whether the headers say that a list or a program sent it.
    pub automated: bool,
    /// What it is, by its headers and by what came before it.
    pub standing: Standing,
    /// Whether it was read, so that only a deadline can still make it need attention.
    pub read: bool,
    /// The Date header.
    pub authored: Option<i64>,
    /// When the server received it.
    pub received_at: i64,
}

/// One message's result.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AnalysisResult {
    /// Message ID.
    pub id: i64,
    /// Version of the rules or model that produced this.
    pub policy: u32,
    /// When priority ends, or `None` if this message does not qualify.
    pub expires_at: Option<i64>,
    /// The accepted deadline as an ISO local date, with a time if one was stated.
    pub due: Option<String>,
    /// The complete versioned result.
    pub data: String,
}

/// A row of the messages that wait for analysis.
struct Waiting {
    id: i64,
    account: String,
    subject: String,
    body: Option<String>,
    metadata: Option<String>,
    received_at: i64,
    hash: String,
    attention: Option<bool>,
    read: bool,
}

/// A message in the priority group.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PriorityItem {
    /// Message ID.
    pub id: i64,
    /// The conversation it belongs to, once mail has been grouped.
    pub conversation: Option<i64>,
    /// When priority ends.
    pub expires_at: i64,
    /// The accepted deadline, if there is one.
    pub due: Option<String>,
}

/// In the inbox or in a folder of the reader's own, where rules put mail.
const HERE: &str = "EXISTS(SELECT 1 FROM effective_memberships s JOIN folders f ON f.id=s.folder_id AND f.account_id=s.account_id AND f.uidvalidity=s.uidvalidity WHERE s.message_id=m.id AND s.account_id=m.account_id AND (f.is_inbox=1 OR f.role IS NULL))";
const HERE_UNREAD: &str = "EXISTS(SELECT 1 FROM effective_memberships s JOIN folders f ON f.id=s.folder_id AND f.account_id=s.account_id AND f.uidvalidity=s.uidvalidity WHERE s.message_id=m.id AND s.account_id=m.account_id AND (f.is_inbox=1 OR f.role IS NULL) AND s.seen=0)";
/// A later message of the conversation in Sent: the reader has dealt with this one.
/// `CROSS JOIN` makes `SQLite` take the tables in this order. Left to itself it begins with every
/// message of the account.
const ANSWERED: &str = "EXISTS(SELECT 1 FROM conversation_members mine
 CROSS JOIN conversation_members other ON other.account_id=mine.account_id AND other.conversation_id=mine.conversation_id
 CROSS JOIN messages reply ON reply.id=other.message_id AND reply.received_at>m.received_at
 CROSS JOIN memberships s ON s.message_id=reply.id AND s.account_id=reply.account_id
 CROSS JOIN folders f ON f.id=s.folder_id AND f.role='sent'
 WHERE mine.account_id=m.account_id AND mine.message_id=m.id)";

/// The messages which need attention at `?2`, soonest deadline first. Like [`ANSWERED`], it has to
/// begin with the few that were found to want something.
pub(super) fn priority_query() -> String {
    format!(
        "WITH active(message_id,ends_at,due) AS (
           SELECT a.message_id,a.expires_at,a.due FROM analysis a
           WHERE a.expires_at>?2 AND a.dismissed=0
             AND NOT EXISTS(SELECT 1 FROM deadline_corrections c WHERE c.message_id=a.message_id)
           UNION ALL
           SELECT c.message_id,c.priority_until,c.due FROM deadline_corrections c
            JOIN analysis a ON a.message_id=c.message_id
           WHERE c.priority_until>?2 AND a.dismissed=0
         )
         SELECT m.id,active.ends_at,active.due,g.conversation_id FROM active CROSS JOIN messages m ON m.id=active.message_id
         LEFT JOIN conversation_members g ON g.account_id=m.account_id AND g.message_id=m.id
         WHERE m.account_id IN (SELECT value FROM json_each(?1))
         AND (active.due IS NOT NULL AND {HERE} OR m.read_cleared=0 AND {HERE_UNREAD})
         AND NOT {ANSWERED}
         ORDER BY active.ends_at,m.id DESC LIMIT ?3"
    )
}

impl Store {
    /// Save user evidence independently of automatic analysis. A date the reader chose is
    /// one to be reminded of, whether or not the message was read, but never brings back
    /// one that was dismissed.
    /// # Errors
    /// Rejects invalid civil times and originals no longer in the declared account.
    pub fn correct_deadline(
        &mut self,
        edit: &CorrectDeadline,
    ) -> Result<DeadlineCorrection, Error> {
        let corrected = edit.resolve().ok_or(Error::InvalidInput)?;
        let due = corrected.time.map_or_else(
            || corrected.date.to_string(),
            |time| format!("{}T{}", corrected.date, time.format("%H:%M")),
        );
        let count = self.connection.execute(
            &format!(
                "INSERT INTO deadline_corrections(message_id,data,due,priority_until)
                 SELECT m.id,?3,?4,CASE WHEN COALESCE(a.dismissed,0)=0 AND {HERE}
                   THEN ?5 END
                 FROM messages m LEFT JOIN analysis a ON a.message_id=m.id
                 WHERE m.account_id=?1 AND m.id=?2
                 ON CONFLICT(message_id) DO UPDATE SET data=excluded.data,due=excluded.due,
                   priority_until=excluded.priority_until"
            ),
            params![
                edit.account,
                edit.message,
                serde_json::to_string(&corrected)?,
                due,
                corrected.ends_at
            ],
        )?;
        if count == 0 {
            return Err(Error::MissingMessage);
        }
        Ok(corrected)
    }

    /// Read the user's correction for an original in the specified account.
    /// # Errors
    /// Reports storage or decoding failures.
    pub fn deadline_correction(
        &self,
        account: &str,
        message: i64,
    ) -> Result<Option<DeadlineCorrection>, Error> {
        let data: Option<String> = self
            .connection
            .query_row(
                "SELECT c.data FROM deadline_corrections c JOIN messages m ON m.id=c.message_id
             WHERE m.account_id=?1 AND m.id=?2 AND NOT EXISTS(
                 SELECT 1 FROM analysis a WHERE a.message_id=m.id AND a.dismissed=1)",
                params![account, message],
                |row| row.get(0),
            )
            .optional()?;
        data.map(|data| serde_json::from_str(&data).map_err(Error::from))
            .transpose()
    }

    /// Mail in the inbox and in the reader's own folders that was received since a moment and not
    /// yet analyzed by this policy, newest first. A reader is needed for each account.
    /// # Errors
    /// Rejects invalid limits and reports storage failures.
    pub fn analysis_pending(
        &self,
        readers: &HashMap<String, Reader>,
        policy: u32,
        since: i64,
        limit: u32,
    ) -> Result<Vec<AnalysisInput>, Error> {
        if readers.len() > 256 || limit == 0 {
            return Err(Error::InvalidInput);
        }
        let accounts: Vec<_> = readers.keys().collect();
        let mut query = self.connection.prepare_cached(&format!(
            "SELECT m.id,m.account_id,m.subject,t.body,m.metadata,m.received_at,m.blob_hash,m.attention,
              m.read_cleared OR NOT {HERE_UNREAD}
             FROM messages m
             LEFT JOIN analysis a ON a.message_id=m.id
             LEFT JOIN message_search t ON t.rowid=m.id
             WHERE m.account_id IN (SELECT value FROM json_each(?1)) AND m.received_at>=?2
             AND (a.message_id IS NULL OR a.policy<?3) AND {HERE}
             ORDER BY m.received_at DESC,m.id DESC LIMIT ?4"
        ))?;
        let rows = query.query_map(
            params![serde_json::to_string(&accounts)?, since, policy, limit],
            |row| {
                Ok(Waiting {
                    id: row.get(0)?,
                    account: row.get(1)?,
                    subject: row.get(2)?,
                    body: row.get(3)?,
                    metadata: row.get(4)?,
                    received_at: row.get(5)?,
                    hash: row.get(6)?,
                    attention: row.get(7)?,
                    read: row.get(8)?,
                })
            },
        )?;
        rows.map(|row| self.analysis_input(row?, readers)).collect()
    }

    fn analysis_input(
        &self,
        waiting: Waiting,
        readers: &HashMap<String, Reader>,
    ) -> Result<AnalysisInput, Error> {
        let metadata = (waiting.metadata.as_deref())
            .map(serde_json::from_str::<super::mailbox::Metadata>)
            .transpose()?;
        let unreadable =
            (metadata.as_ref()).is_some_and(|metadata| metadata.status.encrypted_unsupported);
        let body = waiting
            .body
            .filter(|text| !unreadable && !text.trim().is_empty());
        let headers = metadata.map(|metadata| metadata.headers);
        let addresses = |people: Option<&Vec<crate::mime::Mailbox>>| -> Vec<String> {
            let people = people.into_iter().flatten();
            people.filter_map(|one| one.address.clone()).collect()
        };
        let headers = headers.as_ref();
        let from = addresses(headers.map(|headers| &headers.from))
            .into_iter()
            .next();
        let to = addresses(headers.map(|headers| &headers.to));
        let start = super::blob_start(&self.blobs, &waiting.hash).unwrap_or_default();
        let notice = Notice::of(&start);
        let reader = readers.get(&waiting.account);
        let own = reader.is_some_and(|reader| reader.is(from.as_deref()));
        let standing = if own {
            Standing::Own
        } else if let Some(wanted) = waiting.attention {
            Standing::Rule(wanted)
        } else if let Some(reader) = reader.filter(|_| notice.conversation) {
            let copies = addresses(headers.map(|headers| &headers.cc));
            let letter = Letter {
                id: waiting.id,
                notice: &notice,
                text: body.as_deref().unwrap_or_default(),
                to: to.iter().chain(&copies).map(String::as_str).collect(),
            };
            Standing::Conversation(self.personal(&waiting.account, reader, &letter)?)
        } else if notice.automated {
            Standing::Event(self.history(waiting.id, &notice)?)
        } else {
            Standing::Ordinary
        };
        Ok(AnalysisInput {
            id: waiting.id,
            account: waiting.account,
            subject: waiting.subject,
            body,
            from,
            to,
            automated: notice.automated,
            standing,
            read: waiting.read,
            authored: headers.and_then(|headers| headers.date),
            received_at: waiting.received_at,
        })
    }

    /// Everyone the reader has written to, in lower case: the recipients of the newest sent
    /// mail in these accounts.
    /// # Errors
    /// Rejects too many accounts and reports storage failures.
    pub fn correspondents(&self, accounts: &[String]) -> Result<HashSet<String>, Error> {
        if accounts.len() > 256 {
            return Err(Error::InvalidInput);
        }
        let mut query = self.connection.prepare_cached(
            "SELECT lower(json_extract(person.value,'$.address')) FROM (
               SELECT DISTINCT m.id,m.metadata FROM folders f
               JOIN effective_memberships s ON s.folder_id=f.id AND s.account_id=f.account_id AND s.uidvalidity=f.uidvalidity
               JOIN messages m ON m.id=s.message_id
               WHERE f.role='sent' AND f.account_id IN (SELECT value FROM json_each(?1))
               ORDER BY m.received_at DESC LIMIT 20000
             ) sent, json_each(sent.metadata,'$.headers.to') person
             WHERE json_extract(person.value,'$.address') IS NOT NULL",
        )?;
        query
            .query_map([serde_json::to_string(accounts)?], |row| row.get(0))?
            .collect::<Result<_, _>>()
            .map_err(Error::from)
    }

    /// Store results, unless they are no longer wanted by then. A dismissal survives any later
    /// result for the same message, and a message that has since gone away is ignored.
    /// # Errors
    /// Reports storage failures, leaving none of the batch stored.
    pub fn store_analysis(
        &mut self,
        results: &[AnalysisResult],
        active: impl Fn() -> bool,
    ) -> Result<(), Error> {
        if !active() {
            return Ok(());
        }
        let tx = self.connection.transaction()?;
        for result in results {
            tx.execute(
                "INSERT INTO analysis(message_id,data,policy,expires_at,due)
                 SELECT id,?2,?3,?4,?5 FROM messages WHERE id=?1
                 ON CONFLICT(message_id) DO UPDATE SET data=excluded.data,policy=excluded.policy,expires_at=excluded.expires_at,due=excluded.due",
                params![result.id, result.data, result.policy, result.expires_at, result.due],
            )?;
        }
        // A write may have waited for SQLite while the account was reconfigured.
        if active() {
            tx.commit()?;
        }
        Ok(())
    }

    /// The priority group right now, soonest to expire first. A message with a deadline stays
    /// until that passes, it is answered or it is dismissed. For any other, reading is final:
    /// marked read once, it stays out of the group even if it is later marked unread.
    /// # Errors
    /// Rejects invalid limits and reports storage failures.
    pub fn priority_items(
        &self,
        accounts: &[String],
        now: i64,
        limit: u32,
    ) -> Result<Vec<PriorityItem>, Error> {
        if accounts.len() > 256 || limit == 0 {
            return Err(Error::InvalidInput);
        }
        let mut query = self.connection.prepare_cached(&priority_query())?;
        query
            .query_map(
                params![serde_json::to_string(accounts)?, now, limit],
                |row| {
                    Ok(PriorityItem {
                        id: row.get(0)?,
                        expires_at: row.get(1)?,
                        due: row.get(2)?,
                        conversation: row.get(3)?,
                    })
                },
            )?
            .collect::<Result<Vec<_>, _>>()
            .map_err(Error::from)
    }

    /// Take a message out of the priority group for good, without reading it.
    /// # Errors
    /// Reports storage failures; dismissing a message with no result does nothing.
    pub fn dismiss_priority(&mut self, message: i64) -> Result<(), Error> {
        self.connection.execute(
            "UPDATE analysis SET dismissed=1 WHERE message_id=?1",
            [message],
        )?;
        Ok(())
    }

    /// The account's newest message, and any unread mail after a given one that arrived since a
    /// moment, newest first. The moment keeps older mail fetched on request from being announced
    /// as new. With nothing to compare against, it lists nothing.
    ///
    /// Only the inbox counts. What is in a folder of the reader's own is news if it needs
    /// attention, which [`Self::worth_announcing`] tells.
    /// # Errors
    /// Rejects an empty limit and reports storage failures.
    pub fn new_mail(
        &self,
        account: &str,
        after: Option<i64>,
        since: i64,
        limit: u32,
    ) -> Result<(i64, Vec<NewMail>), Error> {
        if limit == 0 {
            return Err(Error::InvalidInput);
        }
        let newest: i64 = self.connection.query_row(
            "SELECT COALESCE(MAX(id),0) FROM messages WHERE account_id=?1",
            [account],
            |row| row.get(0),
        )?;
        let Some(after) = after else {
            return Ok((newest, Vec::new()));
        };
        let mut query = self.connection.prepare_cached(
            "SELECT m.id,m.sender,m.subject,m.received_at FROM messages m
             WHERE m.account_id=?1 AND m.id>?2 AND m.id<=?3 AND m.received_at>=?4 AND m.read_cleared=0
             AND EXISTS(SELECT 1 FROM effective_memberships s
              JOIN folders f ON f.id=s.folder_id AND f.account_id=s.account_id AND f.uidvalidity=s.uidvalidity
              WHERE s.message_id=m.id AND s.account_id=m.account_id AND s.seen=0 AND f.is_inbox=1)
             ORDER BY m.received_at DESC,m.id DESC LIMIT ?5",
        )?;
        let mail = query
            .query_map(params![account, after, newest, since, limit], |row| {
                Ok(NewMail {
                    id: row.get(0)?,
                    sender: row.get(1)?,
                    subject: row.get(2)?,
                    received_at: row.get(3)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok((newest, mail))
    }

    /// Those of these messages that need attention, are unread, arrived since a moment and are
    /// not in the inbox, whose mail is announced anyway.
    /// # Errors
    /// Reports storage failures.
    pub fn worth_announcing(
        &self,
        messages: &[i64],
        since: i64,
        now: i64,
    ) -> Result<Vec<(String, NewMail)>, Error> {
        let mut query = self.connection.prepare_cached(&format!(
            "SELECT m.account_id,m.id,m.sender,m.subject,m.received_at FROM messages m
             JOIN analysis a ON a.message_id=m.id AND a.dismissed=0 AND a.expires_at>?3
             WHERE m.id IN (SELECT value FROM json_each(?1)) AND m.received_at>=?2 AND m.read_cleared=0 AND {HERE_UNREAD}
             AND NOT EXISTS(SELECT 1 FROM effective_memberships s JOIN folders f ON f.id=s.folder_id AND f.is_inbox=1
              WHERE s.message_id=m.id AND s.account_id=m.account_id)
             ORDER BY m.received_at DESC,m.id DESC"
        ))?;
        let mail = query.query_map(
            params![serde_json::to_string(messages)?, since, now],
            |row| {
                let mail = NewMail {
                    id: row.get(1)?,
                    sender: row.get(2)?,
                    subject: row.get(3)?,
                    received_at: row.get(4)?,
                };
                Ok((row.get(0)?, mail))
            },
        )?;
        Ok(mail.collect::<Result<_, _>>()?)
    }

    /// The complete stored result for a message, if it has one.
    /// # Errors
    /// Reports storage failures.
    pub fn analysis_data(&self, message: i64) -> Result<Option<String>, Error> {
        self.connection
            .query_row(
                "SELECT data FROM analysis WHERE message_id=?1 AND dismissed=0",
                [message],
                |row| row.get(0),
            )
            .optional()
            .map_err(Error::from)
    }
}

#[cfg(test)]
mod tests;
