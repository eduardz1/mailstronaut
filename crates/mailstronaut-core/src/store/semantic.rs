//! The queue that keeps the index of meanings in step with cached mail.
//!
//! This supplies readable projections and revision allowlists.
//! Inference and derived-index ownership stay outside the store.

use super::{
    Error, Store,
    browse::{Scope, SearchFilter},
    search::SENDER_TEXT,
};
use rusqlite::{OptionalExtension as _, params};
use std::collections::BTreeMap;

/// Change this when the readable source projection changes; combine with model policy.
pub const PROJECTION_REVISION: &str = "readable-subject-body-16k-v2";
const TEXT_BYTES: usize = 16 * 1024;
/// So many older messages take the model a few minutes, which needs no question.
const FEW: i64 = 1000;

/// What becomes of mail that is not recent. A large mailbox keeps the model busy for hours, and
/// that is for the reader to decide.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Older {
    /// It is read like all other mail.
    #[default]
    Read,
    /// There is much of it, and the reader was not asked yet.
    Ask,
    /// The reader does not want it, or it is still being fetched.
    Wait,
}

/// Readable content for one inference job, without opening/marking it Seen.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Source {
    /// SHA-256 of the original.
    pub revision: String,
    /// Decoded subject.
    pub subject: String,
    /// Decoded readable body.
    pub body: String,
    /// Some decoded subject/body was omitted by MIME or this projection's limits.
    pub truncated: bool,
}
/// A source replacement, or removal from the derived index when unavailable.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Item {
    /// Original ID.
    pub id: i64,
    /// Absent for deleted, encrypted, headers-only or unavailable projections.
    pub source: Option<Source>,
}
/// Work retained until the separate semantic consumer commits it.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Batch {
    /// Up to 32 queued changes.
    pub items: Vec<Item>,
    /// Acknowledge these changes only once their embeddings are stored.
    pub changes: Vec<i64>,
    /// All changes that are to be read, including this batch, as far as this is known.
    pub queued: u64,
    /// Older messages that are not read for now.
    pub waiting: u64,
    /// Why they wait, if they do.
    pub older: Older,
}

impl Store {
    /// Whether the model may read all older mail.
    /// # Errors
    /// Reports storage failures.
    pub fn want_older(&self, yes: bool) -> Result<(), Error> {
        self.connection.execute(
            "INSERT OR REPLACE INTO older_wanted(only,yes) VALUES(0,?1)",
            [yes],
        )?;
        Ok(())
    }

    /// What to do with mail that was received before this moment.
    fn older(&self, recent: i64) -> Result<Older, Error> {
        let answer = self
            .connection
            .prepare_cached("SELECT yes FROM older_wanted")?
            .query_row([], |row| row.get(0))
            .optional()?;
        if let Some(yes) = answer {
            return Ok(if yes { Older::Read } else { Older::Wait });
        }
        let (fetching, count): (bool, i64) = self
            .connection
            .prepare_cached(
                "SELECT EXISTS(SELECT 1 FROM backfill WHERE fetched=0),
                 (SELECT COUNT(*) FROM (SELECT 1 FROM semantic_pending q JOIN messages o ON o.id=q.message_id
                  WHERE o.received_at<?1 LIMIT ?2))",
            )?
            .query_row(params![recent, FEW + 1], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })?;
        Ok(match (fetching, count > FEW) {
            // How much there is will only be known when all of it is here.
            (true, _) => Older::Wait,
            (false, true) => Older::Ask,
            (false, false) => Older::Read,
        })
    }

    /// Read a small embedding batch, newest mail first, without consuming any work. Mail that was
    /// received before `recent` may have to wait.
    /// # Errors
    /// Rejects a size outside 1..=32 and reports storage failures.
    pub fn semantic_pending(&self, limit: u32, recent: i64) -> Result<Batch, Error> {
        if !(1..=32).contains(&limit) {
            return Err(Error::InvalidInput);
        }
        let older = self.older(recent)?;
        let from = (older != Older::Read).then_some(recent);
        let all: i64 =
            self.connection
                .query_row("SELECT COUNT(*) FROM semantic_pending", [], |row| {
                    row.get(0)
                })?;
        let mut query = self.connection.prepare_cached(
            "SELECT p.seq,p.message_id,m.blob_hash,
         substr(f.subject,1,16384),substr(f.body,1,16384),
         length(f.subject)>16384 OR length(f.body)>16384
         OR COALESCE(json_extract(m.metadata,'$.status.body_truncated'),0)
         OR COALESCE(json_extract(m.metadata,'$.status.headers_truncated'),0)
         FROM (SELECT q.seq,q.message_id,o.received_at FROM semantic_pending q
          LEFT JOIN messages o ON o.id=q.message_id
          WHERE ?2 IS NULL OR o.id IS NULL OR o.received_at>=?2
          ORDER BY o.received_at DESC NULLS FIRST,q.seq DESC LIMIT ?1) p
         LEFT JOIN messages m ON m.id=p.message_id
         LEFT JOIN message_search f ON f.rowid=p.message_id AND m.omitted IS NULL
         AND COALESCE(json_extract(m.metadata,'$.status.encrypted_unsupported'),0)=0
         ORDER BY p.received_at DESC NULLS FIRST,p.seq DESC",
        )?;
        let mut rows = query.query(params![limit, from])?;
        let mut batch = Batch {
            older,
            ..Batch::default()
        };
        while let Some(row) = rows.next()? {
            let subject: Option<String> = row.get(3)?;
            let source = match subject {
                Some(mut subject) => {
                    let mut body: String = row.get(4)?;
                    subject.truncate(subject.floor_char_boundary(TEXT_BYTES.min(subject.len())));
                    body.truncate(body.floor_char_boundary(TEXT_BYTES.min(body.len())));
                    Some(Source {
                        revision: row.get(2)?,
                        subject,
                        body,
                        truncated: row.get(5)?,
                    })
                }
                None => None,
            };
            batch.changes.push(row.get(0)?);
            batch.items.push(Item {
                id: row.get(1)?,
                source,
            });
        }
        let all = u64::try_from(all).unwrap_or_default();
        batch.queued = match older {
            Older::Read => all,
            Older::Ask | Older::Wait => batch.items.len() as u64,
        };
        batch.waiting = all - batch.queued;
        Ok(batch)
    }

    /// Acknowledge only this consumer. A concurrent replacement has another sequence.
    /// # Errors
    /// Rejects oversized batches and reports storage failures.
    pub fn semantic_indexed(&mut self, changes: &[i64]) -> Result<(), Error> {
        if changes.len() > 32 {
            return Err(Error::InvalidInput);
        }
        self.connection.execute(
            "DELETE FROM semantic_pending WHERE seq IN (SELECT value FROM json_each(?1))",
            [serde_json::to_string(changes)?],
        )?;
        Ok(())
    }

    /// Queue every original again for a new/invalidated semantic index.
    /// # Errors
    /// Reports storage failures; does not consume or recreate the lexical frontier.
    pub fn requeue_semantic(&mut self) -> Result<(), Error> {
        self.connection.execute(
            "INSERT OR REPLACE INTO semantic_pending(message_id) SELECT id FROM messages",
            [],
        )?;
        Ok(())
    }

    /// Current enabled/scope/filter revisions, before any vector hit limit.
    /// This metadata-only query neither loads source bodies nor changes flags.
    /// # Errors
    /// Rejects invalid scope/filters and reports storage failures.
    pub fn semantic_candidates(
        &self,
        accounts: &[String],
        scope: &Scope,
        filter: &SearchFilter,
    ) -> Result<BTreeMap<i64, String>, Error> {
        if accounts.len() > 256 {
            return Err(Error::InvalidInput);
        }
        filter.validate()?;
        let (account, folder, wanted) = scope.parts(accounts)?;
        let mut query = self.connection.prepare_cached(&format!("SELECT m.id,m.blob_hash FROM messages m
         WHERE m.account_id IN (SELECT value FROM json_each(?1)) AND (?2 IS NULL OR m.account_id=?2)
         AND m.omitted IS NULL AND COALESCE(json_extract(m.metadata,'$.status.encrypted_unsupported'),0)=0
         AND EXISTS(SELECT 1 FROM message_search t WHERE t.rowid=m.id)
         AND (?5 IS NULL OR m.received_at>=?5) AND (?6 IS NULL OR m.received_at<?6)
         AND CASE WHEN ?7='' THEN 1 ELSE instr(lower({SENDER_TEXT}),lower(?7))>0 END
         AND EXISTS(SELECT 1 FROM effective_memberships s JOIN folders f ON f.id=s.folder_id
          AND f.account_id=s.account_id AND f.uidvalidity=s.uidvalidity
          WHERE s.message_id=m.id AND s.account_id=m.account_id AND (?3 IS NULL OR f.id=?3) AND {})", Scope::wanted("?4")))?;
        let rows = query.query_map(
            params![
                serde_json::to_string(accounts)?,
                account,
                folder,
                wanted,
                filter.received_from,
                filter.received_before,
                filter.sender
            ],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }
}

#[cfg(test)]
mod tests;
