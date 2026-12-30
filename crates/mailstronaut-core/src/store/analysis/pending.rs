//! Which mail still has to be analyzed, and what is known about it.

use std::collections::HashMap;

use rusqlite::{Row, params};

use super::{HERE, HERE_UNREAD, Standing};
use crate::{
    mime::{Headers, notice::Notice},
    store::{
        Error, Store,
        personal::{Letter, Reader},
    },
};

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
    /// The Date header.
    pub authored: Option<i64>,
    /// When the server received it.
    pub received_at: i64,
}

/// A message that is read or older, so that it can only want something by a day still ahead.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Older {
    /// Message ID.
    pub id: i64,
    /// Readable text, if there is any.
    pub body: Option<String>,
    /// The Date header.
    pub authored: Option<i64>,
    /// When the server received it.
    pub received_at: i64,
}

/// Which mail is analyzed, by when it was received.
#[derive(Clone, Copy, Debug)]
pub struct Since {
    /// Unread mail from here on is current. The rest of it is [`Older`].
    pub current: i64,
    /// Nothing before this is looked at.
    pub first: i64,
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
}

impl Waiting {
    const COLUMNS: &str =
        "m.id,m.account_id,m.subject,t.body,m.metadata,m.received_at,m.blob_hash,m.attention";

    fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            account: row.get(1)?,
            subject: row.get(2)?,
            body: row.get(3)?,
            metadata: row.get(4)?,
            received_at: row.get(5)?,
            hash: row.get(6)?,
            attention: row.get(7)?,
        })
    }

    /// What the message says about itself, and its text unless that could not be read.
    fn opened(&mut self) -> Result<(Option<Headers>, Option<String>), Error> {
        let metadata = (self.metadata.as_deref())
            .map(serde_json::from_str::<crate::store::mailbox::Metadata>)
            .transpose()?;
        let unreadable =
            (metadata.as_ref()).is_some_and(|metadata| metadata.status.encrypted_unsupported);
        let body = self.body.take();
        let body = body.filter(|text| !unreadable && !text.trim().is_empty());
        Ok((metadata.map(|metadata| metadata.headers), body))
    }
}

impl Store {
    /// Current mail in the inbox and in the reader's own folders that was not yet analyzed by this
    /// policy, newest first. What has yet to be sorted waits, as it matters where it is. A reader is needed for each account.
    /// # Errors
    /// Rejects invalid limits and reports storage failures.
    pub fn analysis_pending(
        &self,
        readers: &HashMap<String, Reader>,
        policy: u32,
        since: Since,
        limit: u32,
    ) -> Result<Vec<AnalysisInput>, Error> {
        let accounts: Vec<_> = readers.keys().cloned().collect();
        let waiting = self.unanalyzed(&accounts, policy, since, (true, limit))?;
        (waiting.into_iter())
            .map(|one| self.analysis_input(one, readers))
            .collect()
    }

    /// The rest of the mail that was not yet analyzed by this policy, newest first. There can be
    /// very much of it, so its originals are not read here.
    /// # Errors
    /// Rejects invalid limits and reports storage failures.
    pub fn older_pending(
        &self,
        accounts: &[String],
        policy: u32,
        since: Since,
        limit: u32,
    ) -> Result<Vec<Older>, Error> {
        let waiting = self.unanalyzed(accounts, policy, since, (false, limit))?;
        let older = waiting.into_iter().map(|mut one| {
            let (headers, body) = one.opened()?;
            Ok(Older {
                id: one.id,
                body,
                authored: headers.and_then(|headers| headers.date),
                received_at: one.received_at,
            })
        });
        older.collect()
    }

    /// The same as [`Self::analysis_pending`] for these messages.
    /// # Errors
    /// Reports storage failures.
    pub fn analysis_inputs(
        &self,
        readers: &HashMap<String, Reader>,
        messages: &[i64],
    ) -> Result<Vec<AnalysisInput>, Error> {
        let waiting = self
            .connection
            .prepare_cached(&format!(
                "SELECT {} FROM messages m LEFT JOIN message_search t ON t.rowid=m.id
                 WHERE m.id IN (SELECT value FROM json_each(?1))",
                Waiting::COLUMNS
            ))?
            .query_map([serde_json::to_string(messages)?], Waiting::read)?
            .collect::<Result<Vec<_>, _>>()?;
        (waiting.into_iter())
            .map(|one| self.analysis_input(one, readers))
            .collect()
    }

    fn unanalyzed(
        &self,
        accounts: &[String],
        policy: u32,
        since: Since,
        (current, limit): (bool, u32),
    ) -> Result<Vec<Waiting>, Error> {
        if accounts.len() > 256 || limit == 0 {
            return Err(Error::InvalidInput);
        }
        // Only the text of what is chosen is read, and nothing has to be sorted for that.
        let mut query = self.connection.prepare_cached(&format!(
            "SELECT {} FROM (
              SELECT m.id,m.received_at FROM messages m INDEXED BY inbox_order
              LEFT JOIN analysis a ON a.message_id=m.id
              WHERE m.account_id IN (SELECT value FROM json_each(?1)) AND m.received_at>=?2 AND m.unsorted=0
              AND (a.message_id IS NULL OR a.policy<?3) AND {HERE}
              AND (m.received_at>=?4 AND m.read_cleared=0 AND {HERE_UNREAD})=?5
              ORDER BY m.received_at DESC,m.id DESC LIMIT ?6
             ) p JOIN messages m ON m.id=p.id
             LEFT JOIN message_search t ON t.rowid=m.id
             ORDER BY p.received_at DESC,p.id DESC",
            Waiting::COLUMNS
        ))?;
        let first = if current { since.current } else { since.first };
        let accounts = serde_json::to_string(accounts)?;
        let rows = query.query_map(
            params![accounts, first, policy, since.current, current, limit],
            Waiting::read,
        )?;
        rows.collect::<Result<_, _>>().map_err(Error::from)
    }

    fn analysis_input(
        &self,
        mut waiting: Waiting,
        readers: &HashMap<String, Reader>,
    ) -> Result<AnalysisInput, Error> {
        let (headers, body) = waiting.opened()?;
        let addresses = |people: Option<&Vec<crate::mime::Mailbox>>| -> Vec<String> {
            let people = people.into_iter().flatten();
            people.filter_map(|one| one.address.clone()).collect()
        };
        let headers = headers.as_ref();
        let from = addresses(headers.map(|headers| &headers.from))
            .into_iter()
            .next();
        let to = addresses(headers.map(|headers| &headers.to));
        let start = crate::store::blob_start(&self.blobs, &waiting.hash).unwrap_or_default();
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
            authored: headers.and_then(|headers| headers.date),
            received_at: waiting.received_at,
        })
    }
}
