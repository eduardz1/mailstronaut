//! Revision-fenced account-local conversation identities and normalized ancestry.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{OptionalExtension as _, TransactionBehavior, params};

use super::{Error, Store};
use crate::{
    mime::Projection,
    threads::{self, Groups, Message},
};

/// One immutable metadata snapshot. It contains no bodies, recipients or subjects.
#[derive(Clone, Debug)]
pub struct Snapshot {
    /// Stable configuration account ID.
    pub account: String,
    /// Account-local metadata generation; commits reject stale helper output.
    pub revision: i64,
    /// The complete bounded account dataset, including cached Sent/Archive roots.
    pub messages: Vec<Message>,
}

/// Extract already-parsed routing metadata without building a second MIME parser.
/// Missing/ambiguous/oversized tokens are omitted, never guessed or sliced.
pub(super) fn routing(projection: &Projection) -> Result<(String, Option<&str>, bool), Error> {
    let valid = !projection.status.headers_truncated;
    let references = if valid {
        projection
            .headers
            .references
            .iter()
            .filter(|id| mailstronaut_mail::compose::valid_id(id))
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    let parent = valid
        .then_some(&projection.headers.in_reply_to)
        .filter(|ids| ids.len() == 1)
        .and_then(|ids| ids.first())
        .filter(|id| mailstronaut_mail::compose::valid_id(id))
        .map(String::as_str);
    Ok((serde_json::to_string(&references)?, parent, valid))
}

impl Store {
    /// Read a bounded complete account snapshot only when its projection is stale.
    /// All cached messages participate, allowing Sent/Archive and missing-inbox
    /// ancestors to connect replies without treating subjects as identity.
    ///
    /// An account with more mail than grouping supports has nothing to project.
    ///
    /// # Errors
    /// Rejects excess metadata, malformed stored routing and storage failures.
    pub fn conversation_snapshot(&self, account: &str) -> Result<Option<Snapshot>, Error> {
        let versions: Option<(i64, Option<i64>)> = self
            .connection
            .query_row(
                "SELECT thread_revision,projected_thread_revision FROM accounts WHERE id=?1",
                [account],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let Some((revision, projected)) = versions else {
            return Ok(None);
        };
        if projected == Some(revision) {
            return Ok(None);
        }
        let mut query=self.connection.prepare("SELECT id,message_id,thread_parent,thread_references,received_at,thread_routing_valid FROM messages WHERE account_id=?1 ORDER BY id LIMIT ?2")?;
        let mut rows = query.query(params![
            account,
            i64::try_from(threads::MAX_MESSAGES + 1).map_err(|_| Error::InvalidInput)?
        ])?;
        let mut messages = Vec::new();
        let mut bytes = 0_usize;
        while let Some(row) = rows.next()? {
            // Too many to group: the list shows every message on its own, which is
            // what it does for any account without a current projection.
            if messages.len() == threads::MAX_MESSAGES {
                return Ok(None);
            }
            let raw: String = row.get(3)?;
            // Each identifier was limited before persistence. Also refuse corrupt
            // oversized index values before deserializing them into many strings.
            if raw.len() > 1024 * 1024 {
                return Err(Error::InvalidInput);
            }
            bytes = bytes
                .checked_add(raw.len() + 192)
                .ok_or(Error::InvalidInput)?;
            if bytes > threads::MAX_INPUT_BYTES {
                return Err(Error::InvalidInput);
            }
            let valid: bool = row.get(5)?;
            let mut message = Message {
                id: row.get(0)?,
                message_id: row.get(1)?,
                parent: row.get(2)?,
                references: serde_json::from_str(&raw)?,
                received_at: row.get(4)?,
            };
            for value in [&mut message.message_id, &mut message.parent] {
                if !valid
                    || value
                        .as_deref()
                        .is_some_and(|id| !mailstronaut_mail::compose::valid_id(id))
                {
                    *value = None;
                }
            }
            if valid {
                message
                    .references
                    .retain(|id| mailstronaut_mail::compose::valid_id(id));
            } else {
                message.references.clear();
            }
            messages.push(message);
        }
        threads::validate(&messages).map_err(|_| Error::InvalidInput)?;
        Ok(Some(Snapshot {
            account: account.into(),
            revision,
            messages,
        }))
    }

    /// Replace one account's derived grouping with one computed from a snapshot. Mail which
    /// arrived since then stays on its own until the next snapshot; it must not keep the
    /// rest ungrouped, or a mailbox still downloading would never show a conversation.
    /// The oldest surviving conversation ID wins a merge; old IDs remain aliases.
    /// A split deterministically retains an ID for the oldest local member only.
    ///
    /// # Errors
    /// Rejects stale/incomplete/mixed-account output and storage failures.
    pub fn commit_conversations(
        &mut self,
        snapshot: &Snapshot,
        groups: &Groups,
    ) -> Result<(), Error> {
        groups
            .validate(&snapshot.messages)
            .map_err(|_| Error::InvalidInput)?;
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let projected: Option<Option<i64>> = tx
            .query_row(
                "SELECT projected_thread_revision FROM accounts WHERE id=?1",
                [&snapshot.account],
                |row| row.get(0),
            )
            .optional()?;
        // A slower computation must not replace a newer one's result.
        if projected.is_none_or(|projected| projected > Some(snapshot.revision)) {
            return Err(Error::OperationConflict);
        }
        let present = {
            let mut statement =
                tx.prepare("SELECT id FROM messages WHERE account_id=?1 ORDER BY id")?;
            statement
                .query_map([&snapshot.account], |row| row.get::<_, i64>(0))?
                .collect::<Result<BTreeSet<_>, _>>()?
        };
        let old = {
            let mut statement = tx.prepare(
                "SELECT message_id,conversation_id FROM conversation_members WHERE account_id=?1",
            )?;
            statement
                .query_map([&snapshot.account], |row| {
                    Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?))
                })?
                .collect::<Result<BTreeMap<_, _>, _>>()?
        };
        let mut ordered = groups.groups.iter().collect::<Vec<_>>();
        ordered.sort_unstable_by_key(|group| group.iter().min().copied());
        // Reserve each prior identity for the new group containing its oldest
        // surviving member before considering merges. A simultaneous split/merge
        // must not steal an identity merely because another group's ID sorts first.
        let mut anchors = BTreeMap::new();
        for (message, conversation) in &old {
            anchors.entry(*conversation).or_insert(*message);
        }
        let mut assignments = Vec::with_capacity(ordered.len());
        for group in ordered {
            let candidates = group
                .iter()
                .filter_map(|message| {
                    old.get(message)
                        .filter(|conversation| anchors.get(*conversation) == Some(message))
                        .copied()
                })
                .collect::<BTreeSet<_>>();
            let conversation = if let Some(oldest) = candidates.first() {
                *oldest
            } else {
                tx.execute(
                    "INSERT INTO conversations(account_id) VALUES(?1)",
                    [&snapshot.account],
                )?;
                tx.last_insert_rowid()
            };
            let losers = candidates
                .iter()
                .copied()
                .filter(|id| *id != conversation)
                .collect::<Vec<_>>();
            if !losers.is_empty() {
                let losers = serde_json::to_string(&losers)?;
                tx.execute("UPDATE conversations SET merged_into=?2 WHERE account_id=?1 AND (id IN (SELECT value FROM json_each(?3)) OR merged_into IN (SELECT value FROM json_each(?3)))",params![snapshot.account,conversation,losers])?;
            }
            assignments.push((conversation, group));
        }
        tx.execute(
            "DELETE FROM conversation_members WHERE account_id=?1",
            [&snapshot.account],
        )?;
        {
            let mut insert=tx.prepare_cached("INSERT INTO conversation_members(account_id,message_id,conversation_id) VALUES(?1,?2,?3)")?;
            for (conversation, messages) in assignments {
                for message in messages.iter().filter(|id| present.contains(id)) {
                    insert.execute(params![snapshot.account, message, conversation])?;
                }
            }
        }
        tx.execute(
            "UPDATE accounts SET projected_thread_revision=?2 WHERE id=?1",
            params![snapshot.account, snapshot.revision],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Resolve a preserved conversation identity after any number of merges.
    ///
    /// # Errors
    /// Rejects unknown/cross-account IDs or invalid stored alias chains.
    pub fn resolve_conversation(&self, account: &str, id: i64) -> Result<i64, Error> {
        self.connection
            .query_row(
                "SELECT COALESCE(merged_into,id) FROM conversations WHERE account_id=?1 AND id=?2",
                params![account, id],
                |row| row.get(0),
            )
            .optional()?
            .ok_or(Error::MissingMessage)
    }

    /// Return only merged identities from a bounded set of previously displayed groups.
    ///
    /// # Errors
    /// Rejects oversized account or identity batches and storage failures.
    pub fn merged_conversations(
        &self,
        accounts: &[String],
        ids: &[i64],
    ) -> Result<Vec<(i64, i64)>, Error> {
        if accounts.len() > 256 || ids.len() > 100 {
            return Err(Error::InvalidInput);
        }
        let mut query = self.connection.prepare_cached(
            "SELECT id, merged_into FROM conversations
             WHERE id IN (SELECT value FROM json_each(?1))
             AND account_id IN (SELECT value FROM json_each(?2))
             AND merged_into IS NOT NULL",
        )?;
        query
            .query_map(
                params![
                    serde_json::to_string(ids)?,
                    serde_json::to_string(accounts)?
                ],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?
            .collect::<Result<_, _>>()
            .map_err(Error::from)
    }
}

/// One account-local inbox conversation with a concrete latest-message identity.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Summary {
    /// Latest inbox member; its own read/star flags are not replaced by aggregates.
    pub latest: super::mailbox::Summary,
    /// Stable projected conversation ID, None while grouping is unavailable/stale.
    pub conversation: Option<i64>,
    /// Cached members with current mailbox memberships, including Sent/Archive.
    pub cached_messages: u32,
    /// Unread inbox messages, never a command to mark every member read.
    pub unread: u32,
    /// Any inbox member is starred.
    pub starred: bool,
    /// Any member in the list has files.
    pub files: bool,
    /// Whom the latest message is for, only in a folder of mail the reader wrote.
    pub recipients: Option<String>,
}

impl Store {
    /// Page account-local inbox conversations once, using latest inbox activity.
    /// Stale/unavailable projection falls back to distinct messages explicitly.
    ///
    /// # Errors
    /// Rejects oversized account/page selections and storage failures.
    pub fn conversation_inbox(
        &self,
        accounts: &[String],
        after: Option<super::mailbox::Cursor>,
        limit: u32,
    ) -> Result<Vec<Summary>, Error> {
        self.conversation_page(accounts, &super::browse::Scope::Inbox, "", after, limit)
    }

    /// Read up to 200 cached members for one selected message's current grouping.
    /// Includes Sent/Archive, never expands across configuration account IDs.
    ///
    /// # Errors
    /// Returns missing-message, invalid projection or storage failures.
    pub fn conversation_messages(
        &self,
        account: &str,
        message: i64,
    ) -> Result<Vec<super::mailbox::Summary>, Error> {
        let mut messages = self.conversation_members(account, message, None, 200, true)?;
        messages.sort_unstable_by_key(|message| (message.received_at, message.id));
        Ok(messages)
    }

    /// Page every cached original in the selected account-local conversation,
    /// including Sent/Archive ancestry, without loading bodies or changing flags.
    /// # Errors
    /// Rejects invalid page sizes/cursors, unknown or cross-account originals.
    pub fn conversation_member_page(
        &self,
        account: &str,
        message: i64,
        after: Option<super::mailbox::Cursor>,
        limit: u32,
    ) -> Result<Vec<super::mailbox::Summary>, Error> {
        if !(1..=100).contains(&limit) || after.is_some_and(|cursor| cursor.message_id <= 0) {
            return Err(Error::InvalidInput);
        }
        self.conversation_members(account, message, after, limit, false)
    }

    fn conversation_members(
        &self,
        account: &str,
        message: i64,
        after: Option<super::mailbox::Cursor>,
        limit: u32,
        selected_first: bool,
    ) -> Result<Vec<super::mailbox::Summary>, Error> {
        let conversation:Option<Option<i64>>=self.connection.query_row("SELECT cm.conversation_id FROM messages m LEFT JOIN conversation_members cm ON cm.account_id=m.account_id AND cm.message_id=m.id WHERE m.account_id=?1 AND m.id=?2",params![account,message],|row|row.get(0)).optional()?;
        let conversation = conversation.ok_or(Error::MissingMessage)?;
        let mut statement=self.connection.prepare_cached("SELECT m.id,m.account_id,m.subject,m.sender,m.preview,m.received_at,MIN(s.seen),MAX(s.starred),MAX(f.is_inbox) FROM messages m JOIN effective_memberships s ON s.account_id=m.account_id AND s.message_id=m.id JOIN folders f ON f.id=s.folder_id AND f.account_id=s.account_id AND f.uidvalidity=s.uidvalidity LEFT JOIN conversation_members cm ON cm.account_id=m.account_id AND cm.message_id=m.id WHERE m.account_id=?1 AND ((?3 IS NULL AND m.id=?2) OR (?3 IS NOT NULL AND cm.conversation_id=?3)) AND (?4 IS NULL OR m.received_at<?4 OR (m.received_at=?4 AND m.id<?5)) GROUP BY m.id ORDER BY CASE WHEN ?7 AND m.id=?2 THEN 0 ELSE 1 END,m.received_at DESC,m.id DESC LIMIT ?6")?;
        let mut members = statement
            .query_map(
                params![
                    account,
                    message,
                    conversation,
                    after.map(|cursor| cursor.received_at),
                    after.map(|cursor| cursor.message_id),
                    limit,
                    selected_first
                ],
                |row| {
                    let mut message = super::mailbox::read_summary(row)?;
                    message.inbox = row.get(8)?;
                    Ok(message)
                },
            )?
            .collect::<Result<Vec<_>, _>>()?;
        self.address(&mut members, false)?;
        Ok(members)
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod identity_regression {
    use super::*;
    #[test]
    fn simultaneous_split_and_merge_reserve_old_ids_for_their_oldest_surviving_members() {
        let root = tempfile::tempdir().expect("profile");
        let mut store = Store::open(root.path()).expect("store");
        store.ensure_account("a").expect("account");
        let a = store.ingest_message("a", b"a").expect("a");
        let b = store.ingest_message("a", b"b").expect("b");
        let c = store.ingest_message("a", b"c").expect("c");
        let d = store.ingest_message("a", b"d").expect("d");
        let snapshot = store
            .conversation_snapshot("a")
            .expect("snapshot")
            .expect("stale");
        store
            .commit_conversations(
                &snapshot,
                &Groups {
                    groups: vec![vec![a, c, d], vec![b]],
                },
            )
            .expect("initial groups");
        let old_a: i64 = store
            .connection
            .query_row(
                "SELECT conversation_id FROM conversation_members WHERE message_id=?1",
                [a],
                |row| row.get(0),
            )
            .expect("a identity");
        let old_b: i64 = store
            .connection
            .query_row(
                "SELECT conversation_id FROM conversation_members WHERE message_id=?1",
                [b],
                |row| row.get(0),
            )
            .expect("b identity");
        store
            .connection
            .execute("DELETE FROM messages WHERE id=?1", [a])
            .expect("purge old anchor fixture");
        let snapshot = store
            .conversation_snapshot("a")
            .expect("snapshot")
            .expect("stale");
        store
            .commit_conversations(
                &snapshot,
                &Groups {
                    groups: vec![vec![b, d], vec![c]],
                },
            )
            .expect("simultaneous split/merge");
        let c_identity: i64 = store
            .connection
            .query_row(
                "SELECT conversation_id FROM conversation_members WHERE message_id=?1",
                [c],
                |row| row.get(0),
            )
            .expect("oldest surviving a member");
        let b_identity: i64 = store
            .connection
            .query_row(
                "SELECT conversation_id FROM conversation_members WHERE message_id=?1",
                [b],
                |row| row.get(0),
            )
            .expect("b member");
        assert_eq!(c_identity, old_a);
        assert_eq!(b_identity, old_b);
        assert_eq!(
            store
                .resolve_conversation("a", old_a)
                .expect("a still resolves"),
            old_a
        );
    }
}
