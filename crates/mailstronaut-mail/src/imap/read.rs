//! Lists folders and fetches messages.

use core::{
    num::{NonZeroU32, NonZeroU64},
    time::Duration,
};
use std::collections::{BTreeMap, BTreeSet};

use async_imap::imap_proto::{MailboxDatum, NameAttribute, Response};
use chrono::NaiveDate;
use tokio_util::sync::CancellationToken;

use super::{
    Connection, Error, OPERATION_TIMEOUT,
    answers::{self, Item},
    limited,
};

/// Maximum original accepted by the MIME/store boundary, in bytes.
pub const MAX_ORIGINAL: u32 = 32 * 1024 * 1024;
/// Maximum metadata records in a single FETCH operation.
pub const MAX_BATCH: usize = 250;
/// Maximum messages in one searched span.
pub const MAX_SPAN: usize = 1000;
/// Slowest useful transfer, in bytes per second. Waiting is extended by it for large mail.
const SLOWEST_TRANSFER: u32 = 64 * 1024;

/// Exact server mailbox identity. Keep the wire name opaque; `display_name` is for
/// showing it and must never change the name sent back to SELECT.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Folder {
    /// Original wire name, including modified UTF-7 on `IMAP4rev1` servers.
    pub wire_name: String,
    /// Whether SELECT is permitted for this entry.
    pub selectable: bool,
    /// Server hierarchy delimiter, without filesystem semantics.
    pub delimiter: Option<String>,
    /// Owned server attributes, including SPECIAL-USE extensions.
    pub attributes: Vec<String>,
}

/// Server metadata, keyed exclusively by UID.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Metadata {
    /// Nonzero UID in the selected mailbox's UIDVALIDITY namespace.
    pub uid: NonZeroU32,
    /// Original octets advertised by the server. Some servers, iCloud among them, report a
    /// size that differs from the message they send, so this only guides what to fetch.
    pub size: u32,
    /// Server INTERNALDATE as UTC seconds.
    pub received_at: i64,
    /// Observed read flag; obtaining this metadata never sets it.
    pub seen: bool,
    /// Observed star flag.
    pub starred: bool,
    /// Authenticated provider identity, only when X-GM-EXT-1 was advertised.
    pub gmail_id: Option<NonZeroU64>,
}

/// A complete original fetched without changing Seen. No Debug implementation
/// exists because message bodies must not enter diagnostic output.
pub struct MessageData {
    /// Fresh metadata from the same response as the body.
    pub metadata: Metadata,
    /// Untrusted RFC message bytes, ready for the MIME/store boundary.
    pub original: Vec<u8>,
}

impl Connection {
    /// List up to 4096 folders without decoding or normalizing their identities. One whose
    /// name cannot be sent back is left out: the others still have mail.
    ///
    /// # Errors
    /// Returns a redacted protocol/limit error and drops the connection, unless the server only
    /// refused. There is always an inbox, so that a list of nothing is no list.
    pub async fn folders(&mut self, cancel: &CancellationToken) -> Result<Vec<Folder>, Error> {
        let mut session = self.session.take().ok_or(Error::Disconnected)?;
        let mut folders = Vec::new();
        let command = "LIST \"\" \"*\"".to_owned();
        let listing = answers::ask(&mut session, command, OPERATION_TIMEOUT, |answer| {
            let Response::MailboxData(MailboxDatum::List(entry)) = answer else {
                return Ok(());
            };
            if folders.len() >= 4096 || entry.name_attributes.len() > 64 {
                return Err(Error::ResponseLimit);
            }
            let wire_name = unquoted(&entry.name);
            if validate_mailbox(&wire_name).is_ok() {
                folders.push(Folder {
                    wire_name,
                    selectable: !entry.name_attributes.contains(&NameAttribute::NoSelect),
                    delimiter: entry.delimiter.as_deref().map(unquoted),
                    attributes: entry.name_attributes.iter().map(attribute).collect(),
                });
            }
            Ok(())
        });
        let listed = limited(cancel, listing).await;
        self.keep(session, listed)?;
        if folders.is_empty() {
            return Err(Error::Refused);
        }
        Ok(folders)
    }

    /// The UID of the message at this position in the selected mailbox. Only good for
    /// choosing a span: another program can change every position at any moment.
    ///
    /// # Errors
    /// Malformed responses, cancellation and timeouts drop the connection.
    pub async fn uid_at(
        &mut self,
        position: NonZeroU32,
        cancel: &CancellationToken,
    ) -> Result<Option<NonZeroU32>, Error> {
        let mut session = self.session.take().ok_or(Error::Disconnected)?;
        let mut found = None;
        let command = format!("FETCH {position} (UID)");
        let limits = (1000, OPERATION_TIMEOUT);
        let asked = answers::fetch(&mut session, command, limits, |item| {
            if item.position == position.get() {
                found = item.uid().or(found);
            }
            Ok(())
        });
        let asked = limited(cancel, asked).await;
        self.keep(session, asked)?;
        Ok(found)
    }

    /// Search a closed span of UIDs with at most [`MAX_SPAN`] messages, optionally restricted
    /// by the server's civil INTERNALDATE. Empty gaps never become sequence-number work.
    ///
    /// # Errors
    /// Invalid spans are rejected before I/O. Malformed responses, cancellation and
    /// timeouts drop the connection; UIDs nobody asked about are ignored. A refusal is an
    /// error: only an answer says that the others are gone.
    pub async fn search(
        &mut self,
        first: NonZeroU32,
        last: NonZeroU32,
        since: Option<NaiveDate>,
        cancel: &CancellationToken,
    ) -> Result<Vec<NonZeroU32>, Error> {
        if last < first {
            return Err(Error::Configuration);
        }
        let query = format!(
            "UID {}:{}{}",
            first,
            last,
            since.map_or_else(String::new, |date| format!(
                " SINCE {}",
                date.format("%d-%b-%Y")
            ))
        );
        let mut session = self.session.take().ok_or(Error::Disconnected)?;
        let found = limited(cancel, answers::search(&mut session, &query)).await;
        let found = self.keep(session, found)?.into_iter();
        let found: Vec<_> = found.filter(|uid| (first..=last).contains(uid)).collect();
        if found.len() > MAX_SPAN {
            return Err(Error::ResponseLimit);
        }
        Ok(found)
    }

    /// Fetch at most [`MAX_BATCH`] messages' flags, size, INTERNALDATE and optional Gmail ID.
    /// Missing UIDs are allowed: a message can be expunged after SEARCH. One whose own
    /// metadata is unusable is left out rather than failing its whole batch.
    ///
    /// # Errors
    /// Rejects invalid batches or malformed responses, which also drop the connection. A server
    /// that refuses only one of them refuses the batch.
    pub async fn metadata(
        &mut self,
        uids: &[NonZeroU32],
        cancel: &CancellationToken,
    ) -> Result<Vec<Metadata>, Error> {
        let ids: BTreeSet<_> = uids.iter().copied().collect();
        if ids.is_empty() || ids.len() != uids.len() || ids.len() > MAX_BATCH {
            return Err(Error::Configuration);
        }
        let sequence = uids
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let gmail = self.supports("X-GM-EXT-1");
        let query = if gmail {
            "(UID FLAGS RFC822.SIZE INTERNALDATE X-GM-MSGID)"
        } else {
            "(UID FLAGS RFC822.SIZE INTERNALDATE)"
        };
        let mut session = self.session.take().ok_or(Error::Disconnected)?;
        let mut result = BTreeMap::new();
        let command = format!("UID FETCH {sequence} {query}");
        let limits = (1000, OPERATION_TIMEOUT);
        let asked = answers::fetch(&mut session, command, limits, |item| {
            if item.section(None).is_some() {
                return Err(Error::ResponseLimit);
            }
            // Servers may emit unrelated FLAGS-only updates; do not replace complete metadata
            // with a partial unsolicited response. A repeated record carries the newer flags.
            if let Some(uid) = item.uid().filter(|uid| ids.contains(uid))
                && item.size().is_some()
                && let Ok(entry) = metadata(&item, gmail)
            {
                result.insert(uid, entry);
            }
            Ok(())
        });
        let asked = limited(cancel, asked).await;
        self.keep(session, asked)?;
        Ok(result.into_values().collect())
    }

    /// Fetch preflighted originals using BODY.PEEK[], never BODY[], in one round trip. An
    /// expunged message is simply missing from the result. The literal's own length decides
    /// what an original is, whatever size the server advertised.
    ///
    /// What arrived before a failure is returned along with it, so that one message the server
    /// cannot deliver costs none of the others. Only the wait for each message is limited, so a
    /// slow connection is not mistaken for a dead one.
    pub async fn originals(
        &mut self,
        expected: &[Metadata],
        cancel: &CancellationToken,
    ) -> (Vec<MessageData>, Result<(), Error>) {
        let mut arrived = Vec::new();
        let result = self.read_originals(expected, &mut arrived, cancel).await;
        (arrived, result)
    }

    async fn read_originals(
        &mut self,
        expected: &[Metadata],
        arrived: &mut Vec<MessageData>,
        cancel: &CancellationToken,
    ) -> Result<(), Error> {
        let wanted: BTreeMap<_, _> = expected.iter().map(|entry| (entry.uid, entry)).collect();
        if wanted.is_empty() || wanted.len() != expected.len() || wanted.len() > MAX_BATCH {
            return Err(Error::Configuration);
        }
        let largest = expected.iter().map(|entry| entry.size).max().unwrap_or(0);
        if largest > MAX_ORIGINAL {
            return Err(Error::ResponseLimit);
        }
        let patience =
            super::OPERATION_TIMEOUT + Duration::from_secs(u64::from(largest / SLOWEST_TRANSFER));
        let gmail = self.supports("X-GM-EXT-1");
        let query = if gmail {
            "(UID FLAGS RFC822.SIZE INTERNALDATE X-GM-MSGID BODY.PEEK[])"
        } else {
            "(UID FLAGS RFC822.SIZE INTERNALDATE BODY.PEEK[])"
        };
        let sequence = wanted
            .keys()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let mut session = self.session.take().ok_or(Error::Disconnected)?;
        let command = format!("UID FETCH {sequence} {query}");
        let limits = (1000 + wanted.len(), patience);
        let asked = answers::fetch(&mut session, command, limits, |item| {
            let (Some(entry), Some(body)) = (
                item.uid().and_then(|uid| wanted.get(&uid)),
                item.section(None),
            ) else {
                return Ok(());
            };
            let observed = metadata(&item, gmail)?;
            let size = u32::try_from(body.len())
                .ok()
                .filter(|size| *size <= MAX_ORIGINAL)
                .ok_or(Error::ResponseLimit)?;
            if observed.gmail_id != entry.gmail_id {
                return Err(Error::Protocol);
            }
            let known = |message: &MessageData| message.metadata.uid == entry.uid;
            if !arrived.iter().any(known) {
                arrived.push(MessageData {
                    metadata: Metadata { size, ..observed },
                    original: body.to_vec(),
                });
            }
            Ok(())
        });
        let asked = cancel.run_until_cancelled(asked).await;
        self.keep(session, asked.unwrap_or(Err(Error::Cancelled)))
    }
}

pub(super) fn metadata(item: &Item<'_>, gmail: bool) -> Result<Metadata, Error> {
    let gmail_id = item.gmail_id().filter(|_| gmail);
    if gmail && gmail_id.is_none() {
        return Err(Error::Protocol);
    }
    Ok(Metadata {
        uid: item.uid().ok_or(Error::Protocol)?,
        size: item.size().ok_or(Error::Protocol)?,
        received_at: item.received_at().ok_or(Error::Protocol)?,
        seen: item.has_flag("\\Seen"),
        starred: item.has_flag("\\Flagged"),
        gmail_id,
    })
}

/// The parser leaves a quoted name as it was sent, and the library quotes it again itself.
fn unquoted(name: &str) -> String {
    let mut characters = name.chars();
    let mut result = String::with_capacity(name.len());
    while let Some(character) = characters.next() {
        let escaped = (character == '\\').then(|| characters.next()).flatten();
        result.push(escaped.unwrap_or(character));
    }
    result
}
fn attribute(value: &NameAttribute<'_>) -> String {
    match value {
        NameAttribute::Extension(value) => value.to_string(),
        other => format!("\\{other:?}"),
    }
}
pub(super) fn validate_mailbox(name: &str) -> Result<(), Error> {
    // UTF8=ACCEPT is not enabled by this baseline. Preserve modified UTF-7
    // names exactly and reject unsupported raw UTF-8 rather than misaddressing.
    if name.is_empty()
        || name.len() > 4096
        || !name.is_ascii()
        || name.chars().any(char::is_control)
    {
        Err(Error::Configuration)
    } else {
        Ok(())
    }
}
