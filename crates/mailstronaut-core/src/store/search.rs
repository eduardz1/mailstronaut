//! The queue that keeps the rebuildable search index in step with cached mail. It lives
//! in the same transactions as the mail itself, so that the index can only ever lag.

use super::{Error, Store};

mod excerpts;

// Both query paths use the same parsed From metadata. Do not include To/Cc here:
// a sender restriction must not match a recipient, nor lose named senders' addresses.
pub(super) const SENDER_TEXT: &str = "m.sender || ' ' || COALESCE((
 SELECT group_concat(COALESCE(json_extract(sender.value,'$.name'),'') || ' ' ||
 COALESCE(json_extract(sender.value,'$.address'),''),' ')
 FROM json_each(m.metadata,'$.headers.from') sender), '')";

/// A message's searchable text.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SearchText {
    /// Owning account.
    pub account: String,
    /// When the message arrived.
    pub received_at: i64,
    /// Subject line.
    pub subject: String,
    /// Parsed From names and addresses, with the displayed sender as a fallback.
    pub sender: String,
    /// Every address on the message.
    pub addresses: String,
    /// Readable body, already bounded by the MIME projection.
    pub body: String,
}

/// One queued message; without text, it must leave the index.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SearchItem {
    /// Canonical message ID.
    pub id: i64,
    /// Current text, if the message still has any.
    pub text: Option<SearchText>,
}

/// The oldest queued changes.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SearchBatch {
    /// Up to the requested number of messages.
    pub items: Vec<SearchItem>,
    /// Acknowledge through this position once the index has committed them.
    pub through: Option<i64>,
    /// Everything queued, including this batch.
    pub queued: u64,
}

impl Store {
    /// Canonical original IDs in the enabled account/folder/inbox scope.
    /// Supply these to the text collector before its hit limit; recheck scope
    /// when projecting results because memberships may change during a search.
    /// This reads identifiers only, including headers-only cached mail.
    /// # Errors
    /// Rejects invalid/disabled scopes and storage failures.
    pub fn search_scope(
        &self,
        accounts: &[String],
        scope: &super::browse::Scope,
    ) -> Result<std::collections::BTreeSet<i64>, Error> {
        if accounts.len() > 256 {
            return Err(Error::InvalidInput);
        }
        let (account, folder, wanted) = scope.parts(accounts)?;
        let mut query = self.connection.prepare_cached(&format!(
            "SELECT m.id FROM messages m
             WHERE m.account_id IN (SELECT value FROM json_each(?1))
             AND (?2 IS NULL OR m.account_id=?2)
             AND EXISTS(SELECT 1 FROM effective_memberships s JOIN folders f
              ON f.id=s.folder_id AND f.account_id=s.account_id AND f.uidvalidity=s.uidvalidity
              WHERE s.message_id=m.id AND s.account_id=m.account_id
              AND (?3 IS NULL OR f.id=?3) AND {})",
            super::browse::Scope::wanted("?4")
        ))?;
        query
            .query_map(
                rusqlite::params![serde_json::to_string(accounts)?, account, folder, wanted],
                |row| row.get(0),
            )?
            .collect::<Result<_, _>>()
            .map_err(Error::from)
    }
    /// Read the oldest queued changes without removing them.
    /// # Errors
    /// Rejects an empty batch size and reports storage failures.
    pub fn search_pending(&self, limit: u32) -> Result<SearchBatch, Error> {
        if limit == 0 {
            return Err(Error::InvalidInput);
        }
        let queued =
            self.connection
                .query_row("SELECT COUNT(*) FROM search_pending", [], |row| {
                    row.get::<_, i64>(0)
                })?;
        let mut query = self.connection.prepare_cached(&format!(
            "SELECT p.seq,p.message_id,m.account_id,m.received_at,f.subject,{SENDER_TEXT},f.addresses,f.body
             FROM search_pending p
             LEFT JOIN messages m ON m.id=p.message_id
             LEFT JOIN message_search f ON f.rowid=p.message_id
             ORDER BY p.seq LIMIT ?1",
        ))?;
        let mut batch = SearchBatch {
            queued: u64::try_from(queued).unwrap_or_default(),
            ..SearchBatch::default()
        };
        let rows = query.query_map([limit], |row| {
            let seq: i64 = row.get(0)?;
            let id: i64 = row.get(1)?;
            let account: Option<String> = row.get(2)?;
            let subject: Option<String> = row.get(4)?;
            let text = match (account, subject) {
                (Some(account), Some(subject)) => Some(SearchText {
                    account,
                    received_at: row.get(3)?,
                    subject,
                    sender: row.get(5)?,
                    addresses: row.get(6)?,
                    body: row.get(7)?,
                }),
                _ => None,
            };
            Ok((seq, SearchItem { id, text }))
        })?;
        for row in rows {
            let (seq, item) = row?;
            batch.through = Some(seq);
            batch.items.push(item);
        }
        Ok(batch)
    }

    /// Forget changes the index has committed. A message queued again since it was read
    /// has a later position and stays queued.
    /// # Errors
    /// Reports storage failures.
    pub fn search_indexed(&mut self, through: i64) -> Result<(), Error> {
        self.connection
            .execute("DELETE FROM search_pending WHERE seq<=?1", [through])?;
        Ok(())
    }

    /// Queue every message again, for an index that had to be recreated.
    /// # Errors
    /// Reports storage failures.
    pub fn requeue_search(&mut self) -> Result<(), Error> {
        self.connection.execute(
            "INSERT OR REPLACE INTO search_pending(message_id) SELECT id FROM messages",
            [],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
