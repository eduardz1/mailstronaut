//! Folders and messages as the server has them.

use core::num::NonZeroU32;
use std::collections::HashMap;

use rusqlite::{OptionalExtension as _, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};

use super::{Error, Store, write_blob};
use crate::mime::{self, Headers, Projection, Status};

/// Observed server flags; fetching a body never changes them.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Flags {
    /// Server reports Seen.
    pub seen: bool,
    /// Server reports Flagged.
    pub starred: bool,
}

/// Server identity for one message. Sequence numbers are deliberately absent.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Membership {
    /// Local folder ID, already bound to this account.
    pub folder: i64,
    /// SELECT's nonzero UIDVALIDITY.
    pub uid_validity: NonZeroU32,
    /// Nonzero IMAP UID.
    pub uid: NonZeroU32,
    /// Observed flags.
    pub flags: Flags,
}

/// Trusted provider metadata from an authenticated Gmail protocol response.
/// This ID must never be populated from an email header.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GmailId(pub core::num::NonZeroU64);

/// Complete unfiltered SEARCH result for one closed UID span.
#[derive(Clone, Debug)]
pub struct UidSnapshot {
    /// Account-local folder identity.
    pub folder: i64,
    /// Selected UID namespace.
    pub uid_validity: NonZeroU32,
    /// First searched UID, inclusive.
    pub first: NonZeroU32,
    /// Last searched UID, inclusive.
    pub last: NonZeroU32,
    /// Every UID returned by the successful unfiltered search.
    pub present: Vec<NonZeroU32>,
}

/// A stable keyset cursor, independent of offset shifts after new mail arrives.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Cursor {
    /// Last row's server internal date in UTC seconds.
    pub received_at: i64,
    /// Last row's immutable local message ID.
    pub message_id: i64,
}

/// An immutable inbox row; account badges use the stable account ID.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Summary {
    /// Immutable local message identity.
    pub id: i64,
    /// Owning account; identical mail in another account remains separate.
    pub account: String,
    /// Decoded subject.
    pub subject: String,
    /// Decoded display sender.
    pub sender: String,
    /// The address whose picture may stand beside it: the sender's, or in a folder of mail the
    /// reader wrote, that of the first person it is for.
    pub address: Option<String>,
    /// Extracted preview, never a generated summary.
    pub preview: String,
    /// Server internal date in UTC seconds.
    pub received_at: i64,
    /// True only when every participating inbox membership is Seen.
    pub seen: bool,
    /// True when any participating inbox membership is Flagged.
    pub starred: bool,
    /// This snapshot has a participating INBOX membership. This role is display
    /// metadata; UID namespace and authenticated context govern flag authority.
    pub inbox: bool,
}
impl Summary {
    /// Continue after this row without using an unstable numeric offset.
    #[must_use]
    pub const fn cursor(&self) -> Cursor {
        Cursor {
            received_at: self.received_at,
            message_id: self.id,
        }
    }
}

/// What was read from a message when it was stored. Its body is read from the original.
#[derive(Serialize, Deserialize)]
pub(super) struct Metadata {
    pub(super) headers: Headers,
    pub(super) status: Status,
}

/// Previews extracted before links and other furniture were left out of them.
pub(super) fn renew_previews(tx: &rusqlite::Transaction<'_>) -> rusqlite::Result<()> {
    let mut read = tx.prepare(
        "SELECT m.id,substr(t.body,1,4096) FROM messages m JOIN message_search t ON t.rowid=m.id
         WHERE m.preview<>''",
    )?;
    let mut write = tx.prepare("UPDATE messages SET preview=?2 WHERE id=?1")?;
    let mut rows = read.query([])?;
    while let Some(row) = rows.next()? {
        let (id, body): (i64, String) = (row.get(0)?, row.get(1)?);
        write.execute(params![id, crate::mime::preview(&body)])?;
    }
    Ok(())
}

impl Store {
    /// Find out for some of the newest mail cached before this was recorded whether it has
    /// files, and which event it is about. Returns whether there was any left to look at.
    ///
    /// # Errors
    /// Reports storage failures. An unreadable original counts as having none.
    pub fn look_for_files(&self, limit: u32) -> Result<bool, Error> {
        let waiting: Vec<(i64, String, String)> = self
            .connection
            .prepare_cached(
                "SELECT id,blob_hash,account_id FROM messages WHERE files IS NULL
                 ORDER BY received_at DESC LIMIT ?1",
            )?
            .query_map([limit], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
            .collect::<Result<_, _>>()?;
        for (id, hash, account) in &waiting {
            let message = super::read_blob(&self.blobs, hash)
                .ok()
                .and_then(|original| mime::project(&original).ok());
            if let Some(message) = &message {
                super::events::note(&self.connection, account, *id, message)?;
            }
            let files = message.is_some_and(|message| !message.listed_attachments().is_empty());
            self.connection.execute(
                "UPDATE messages SET files=?2 OR omitted IS NOT NULL WHERE id=?1 AND blob_hash=?3",
                params![id, files, hash],
            )?;
        }
        Ok(!waiting.is_empty())
    }

    /// Observe flags for an already cached UID without fetching its original
    /// again. Read-cleared analysis history is monotonic across later Unseen.
    ///
    /// On Gmail a message is in one folder for each of its labels. One that is known from another
    /// folder is recorded here as well, and counts as cached.
    ///
    /// # Errors
    /// Rejects stale/wrong-account generations and storage failures.
    pub fn observe_membership(
        &mut self,
        account: &str,
        membership: Membership,
        gmail: Option<GmailId>,
    ) -> Result<bool, Error> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        check_generation(&tx, account, membership)?;
        let mut changed = tx.execute("UPDATE memberships SET seen=?5,starred=?6 WHERE account_id=?1 AND folder_id=?2 AND uidvalidity=?3 AND uid=?4",params![account,membership.folder,membership.uid_validity.get(),membership.uid.get(),membership.flags.seen,membership.flags.starred])?;
        if let Some(gmail) = gmail.filter(|_| changed == 0) {
            changed = tx.execute("INSERT INTO memberships(account_id,folder_id,uidvalidity,uid,message_id,seen,starred) SELECT ?1,?2,?3,?4,message_id,?5,?6 FROM provider_ids WHERE account_id=?1 AND provider_id=?7",params![account,membership.folder,membership.uid_validity.get(),membership.uid.get(),membership.flags.seen,membership.flags.starred,gmail.0.get().to_string()])?;
        }
        if changed != 0 && membership.flags.seen {
            tx.execute("UPDATE messages SET read_cleared=1 WHERE account_id=?1 AND id IN (SELECT message_id FROM memberships WHERE account_id=?1 AND folder_id=?2 AND uidvalidity=?3 AND uid=?4)",params![account,membership.folder,membership.uid_validity.get(),membership.uid.get()])?;
        }
        tx.commit()?;
        Ok(changed != 0)
    }

    /// Retire expunged memberships only inside a successfully searched closed
    /// UID span. The caller must pass an unfiltered UID SEARCH result (no SINCE,
    /// UNSEEN or other filter). Originals/user-owned state remain intact. Returns how many
    /// there were.
    ///
    /// # Errors
    /// Rejects over 1000 messages, duplicate/out-of-range UIDs and stale generations.
    pub fn reconcile_span(
        &mut self,
        account: &str,
        snapshot: &UidSnapshot,
    ) -> Result<usize, Error> {
        let UidSnapshot {
            folder,
            uid_validity: validity,
            first,
            last,
            present,
        } = snapshot;
        if last < first || present.len() > mailstronaut_mail::imap::MAX_SPAN {
            return Err(Error::InvalidInput);
        }
        let unique = present
            .iter()
            .copied()
            .collect::<std::collections::BTreeSet<_>>();
        if unique.len() != present.len() || unique.iter().any(|uid| uid < first || uid > last) {
            return Err(Error::InvalidInput);
        }
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        check_generation(
            &tx,
            account,
            Membership {
                folder: *folder,
                uid_validity: *validity,
                uid: *first,
                flags: Flags::default(),
            },
        )?;
        let present =
            serde_json::to_string(&present.iter().map(|uid| uid.get()).collect::<Vec<_>>())?;
        let gone = tx.execute("DELETE FROM memberships WHERE account_id=?1 AND folder_id=?2 AND uidvalidity=?3 AND uid BETWEEN ?4 AND ?5 AND uid NOT IN (SELECT value FROM json_each(?6))",params![account,folder,validity.get(),first.get(),last.get(),present])?;
        tx.commit()?;
        Ok(gone)
    }

    /// Cache one PEEK-fetched original, its identity and server flags in
    /// one transaction. Manual exact copies require both Message-ID and raw hash;
    /// Gmail label copies use the account-scoped provider ID. No cross-account
    /// deduplication or subject-based identity is permitted.
    ///
    /// # Errors
    /// Rejects stale generations, conflicting UIDs/provider identities, oversized
    /// or unparseable MIME, corrupt blobs and storage failures.
    pub fn cache_message(
        &mut self,
        account: &str,
        membership: Membership,
        received_at: i64,
        gmail: Option<GmailId>,
        original: &[u8],
    ) -> Result<i64, Error> {
        self.cache(account, membership, received_at, gmail, original, None)
    }

    /// Cache the small copy of a message too large to keep, and what it leaves out, in one
    /// transaction: a message cannot appear without knowing that it is incomplete.
    ///
    /// # Errors
    /// As [`Self::cache_message`].
    pub fn cache_reduced(
        &mut self,
        account: &str,
        membership: Membership,
        received_at: i64,
        gmail: Option<GmailId>,
        reduced: &[u8],
        omitted: &crate::outline::Omitted,
    ) -> Result<i64, Error> {
        let omitted = serde_json::to_string(omitted)?;
        self.cache(
            account,
            membership,
            received_at,
            gmail,
            reduced,
            Some(&omitted),
        )
    }

    /// What a stored message leaves on the server, if anything.
    ///
    /// # Errors
    /// Reports storage failures and unreadable stored data.
    pub fn omitted(
        &self,
        account: &str,
        message: i64,
    ) -> Result<Option<crate::outline::Omitted>, Error> {
        let stored: Option<Option<String>> = self
            .connection
            .query_row(
                "SELECT omitted FROM messages WHERE account_id=?1 AND id=?2",
                params![account, message],
                |row| row.get(0),
            )
            .optional()?;
        stored
            .flatten()
            .as_deref()
            .map(serde_json::from_str)
            .transpose()
            .map_err(Error::from)
    }

    /// Where the server has a message now: its folder's wire name, UID namespace and UID.
    /// An inbox copy is preferred, as the one most likely to still be there.
    ///
    /// # Errors
    /// Reports storage failures.
    pub fn location(
        &self,
        account: &str,
        message: i64,
    ) -> Result<Option<(String, NonZeroU32, NonZeroU32)>, Error> {
        let found: Option<(String, u32, u32)> = self
            .connection
            .query_row(
                "SELECT f.name,s.uidvalidity,s.uid FROM memberships s
                 JOIN folders f ON f.id=s.folder_id AND f.account_id=s.account_id AND f.uidvalidity=s.uidvalidity
                 WHERE s.account_id=?1 AND s.message_id=?2 ORDER BY f.is_inbox DESC,s.uid LIMIT 1",
                params![account, message],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        Ok(found.and_then(|(name, validity, uid)| {
            Some((name, NonZeroU32::new(validity)?, NonZeroU32::new(uid)?))
        }))
    }

    fn cache(
        &mut self,
        account: &str,
        membership: Membership,
        received_at: i64,
        gmail: Option<GmailId>,
        original: &[u8],
        omitted: Option<&str>,
    ) -> Result<i64, Error> {
        let projection = mime::project(original).map_err(Error::Mime)?;
        let headers = &projection.headers;
        let metadata = serde_json::to_string(&Metadata {
            headers: headers.clone(),
            status: projection.status.clone(),
        })?;
        let (references, parent, valid) = super::conversations::routing(&projection)?;
        let subject = headers.subject.as_deref().unwrap_or_default();
        let files = omitted.is_some() || !projection.listed_attachments().is_empty();
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        check_generation(&tx, account, membership)?;
        let hash = write_blob(&self.blobs, original)?;
        let known = canonical(
            &tx,
            account,
            membership,
            gmail,
            headers.message_id.as_deref(),
            &hash,
        )?;
        let id: i64 = tx.query_row(
            "INSERT INTO messages(id,account_id,message_id,subject,preview,blob_hash,received_at,
                sender,metadata,read_cleared,thread_references,thread_parent,thread_routing_valid,
                omitted,files,unsorted)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,
                EXISTS(SELECT 1 FROM folders WHERE id=?16 AND is_inbox=1 AND ?17>=sorted_from))
             ON CONFLICT(id) DO UPDATE SET message_id=excluded.message_id,subject=excluded.subject,
                preview=excluded.preview,blob_hash=excluded.blob_hash,sender=excluded.sender,
                metadata=excluded.metadata,read_cleared=MAX(read_cleared,excluded.read_cleared),
                thread_references=excluded.thread_references,thread_parent=excluded.thread_parent,
                thread_routing_valid=excluded.thread_routing_valid,omitted=excluded.omitted,
                files=excluded.files
             RETURNING id",
            params![
                known,
                account,
                headers.message_id,
                subject,
                projection.preview.as_deref().unwrap_or_default(),
                hash,
                received_at,
                display_sender(headers),
                metadata,
                membership.flags.seen,
                references,
                parent,
                valid,
                omitted,
                files,
                membership.folder,
                membership.uid.get(),
            ],
            |row| row.get(0),
        )?;
        if let Some(provider) = gmail {
            tx.execute("INSERT INTO provider_ids(account_id, provider_id, message_id) VALUES (?1,?2,?3) ON CONFLICT(account_id, provider_id) DO NOTHING", params![account, provider.0.get().to_string(), id])?;
        }
        tx.execute("INSERT INTO memberships(account_id, folder_id, uidvalidity, uid, message_id, seen, starred) VALUES (?1,?2,?3,?4,?5,?6,?7) ON CONFLICT(account_id, folder_id, uidvalidity, uid) DO UPDATE SET seen=excluded.seen, starred=excluded.starred", params![account, membership.folder, membership.uid_validity.get(), membership.uid.get(), id, membership.flags.seen, membership.flags.starred])?;
        super::events::note(&tx, account, id, &projection)?;
        tx.execute("DELETE FROM message_search WHERE rowid=?1", params![id])?;
        tx.execute(
            "INSERT INTO message_search(rowid, subject, addresses, body) VALUES (?1,?2,?3,?4)",
            params![
                id,
                subject,
                search_addresses(headers),
                projection.readable_text().unwrap_or_default()
            ],
        )?;
        tx.execute(
            "INSERT OR REPLACE INTO search_pending(message_id) VALUES (?1)",
            params![id],
        )?;
        tx.commit()?;
        Ok(id)
    }

    /// Read and verify the original for the selected local message.
    /// No renderer, model, network request or attachment execution is involved.
    ///
    /// # Errors
    /// Returns a missing-message, integrity, MIME or storage error.
    pub fn message(&self, account: &str, id: i64) -> Result<Projection, Error> {
        let hash: String = self
            .connection
            .query_row(
                "SELECT blob_hash FROM messages WHERE account_id=?1 AND id=?2",
                params![account, id],
                |row| row.get(0),
            )
            .optional()?
            .ok_or(Error::MissingMessage)?;
        let original = super::read_blob(&self.blobs, &hash)?;
        mime::project(&original).map_err(Error::Mime)
    }
}

pub(super) fn read_summary(row: &rusqlite::Row<'_>) -> rusqlite::Result<Summary> {
    Ok(Summary {
        id: row.get(0)?,
        account: row.get(1)?,
        subject: row.get(2)?,
        sender: row.get(3)?,
        address: None,
        preview: row.get(4)?,
        received_at: row.get(5)?,
        seen: row.get(6)?,
        starred: row.get(7)?,
        inbox: true,
    })
}
impl Store {
    /// Add the address to each of these messages.
    pub(super) fn address<'a>(
        &self,
        rows: impl IntoIterator<Item = &'a mut Summary>,
        outgoing: bool,
    ) -> Result<(), Error> {
        let rows: Vec<_> = rows.into_iter().collect();
        let ids: Vec<_> = rows.iter().map(|row| row.id).collect();
        let mut query = self.connection.prepare_cached(
            "SELECT id,json_extract(metadata,CASE WHEN ?2 THEN '$.headers.to[0].address' ELSE '$.headers.from[0].address' END)
             FROM messages WHERE id IN (SELECT value FROM json_each(?1)) AND json_valid(metadata)",
        )?;
        let mut found = query
            .query_map(params![serde_json::to_string(&ids)?, outgoing], |found| {
                Ok((found.get(0)?, found.get(1)?))
            })?
            .collect::<Result<HashMap<i64, Option<String>>, _>>()?;
        for row in rows {
            row.address = found.remove(&row.id).flatten();
        }
        Ok(())
    }
}
fn check_generation(
    tx: &Transaction<'_>,
    account: &str,
    membership: Membership,
) -> Result<(), Error> {
    let valid: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM folders WHERE account_id=?1 AND id=?2 AND uidvalidity=?3)",
        params![account, membership.folder, membership.uid_validity.get()],
        |row| row.get(0),
    )?;
    if valid {
        Ok(())
    } else {
        Err(Error::StaleMailbox)
    }
}
fn canonical(
    tx: &Transaction<'_>,
    account: &str,
    membership: Membership,
    gmail: Option<GmailId>,
    message_id: Option<&str>,
    hash: &str,
) -> Result<Option<i64>, Error> {
    let binding: Option<(i64, String)> = tx.query_row("SELECT m.id,m.blob_hash FROM memberships s JOIN messages m ON m.id=s.message_id WHERE s.account_id=?1 AND s.folder_id=?2 AND s.uidvalidity=?3 AND s.uid=?4", params![account, membership.folder, membership.uid_validity.get(), membership.uid.get()], |row| Ok((row.get(0)?,row.get(1)?))).optional()?;
    let provider: Option<i64> = if let Some(id) = gmail {
        tx.query_row(
            "SELECT message_id FROM provider_ids WHERE account_id=?1 AND provider_id=?2",
            params![account, id.0.get().to_string()],
            |row| row.get(0),
        )
        .optional()?
    } else {
        None
    };
    if let Some((id, old_hash)) = binding {
        if let Some(incoming) = gmail {
            let previous: Option<String> = tx.query_row(
                "SELECT provider_id FROM provider_ids WHERE account_id=?1 AND message_id=?2 LIMIT 1",
                params![account, id], |row| row.get(0),
            ).optional()?;
            if previous.is_some_and(|value| value != incoming.0.get().to_string()) {
                return Err(Error::IdentityConflict);
            }
        }
        if provider.is_some_and(|other| other != id) || (old_hash != hash && provider != Some(id)) {
            return Err(Error::IdentityConflict);
        }
        return Ok(Some(id));
    }
    // A known Gmail ID, including an as-yet uncached one, takes precedence over
    // Message-ID/raw-hash fallback. Different Gmail IDs remain distinct.
    if gmail.is_some() {
        return Ok(provider);
    }
    if let Some(message_id) = message_id.filter(|value| !value.is_empty()) {
        return tx.query_row("SELECT id FROM messages WHERE account_id=?1 AND message_id=?2 AND blob_hash=?3 ORDER BY id LIMIT 1", params![account, message_id, hash], |row| row.get(0)).optional().map_err(Error::from);
    }
    // Without an ID, the same bytes in two places may be two messages. But if there is one that
    // left its folder, it was moved here.
    let left: Vec<i64> = tx.prepare_cached("SELECT m.id FROM messages m WHERE m.account_id=?1 AND m.message_id IS NULL AND m.blob_hash=?2 AND NOT EXISTS(SELECT 1 FROM memberships s WHERE s.message_id=m.id) LIMIT 2")?.query_map(params![account, hash], |row| row.get(0))?.collect::<Result<_, _>>()?;
    Ok(match left[..] {
        [id] => Some(id),
        _ => None,
    })
}
fn display_sender(headers: &Headers) -> String {
    headers.from.first().map_or_else(String::new, |sender| {
        // An address as the name of another one is a disguise.
        let name = sender
            .name
            .as_deref()
            .filter(|name| !name.contains('@') || name.contains(' ') || sender.address.is_none());
        name.or(sender.address.as_deref())
            .unwrap_or_default()
            .to_owned()
    })
}
fn search_addresses(headers: &Headers) -> String {
    headers
        .from
        .iter()
        .chain(&headers.to)
        .chain(&headers.cc)
        .filter_map(|mailbox| mailbox.address.as_deref())
        .collect::<Vec<_>>()
        .join(" ")
}
