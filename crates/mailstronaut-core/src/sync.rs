//! Fetches new mail, one step at a time. What to do and when is decided elsewhere.

mod folders;
mod history;

pub use folders::{Discovered, Kept, create, discover};
pub use history::{Progress, REWALK_SECONDS, Step, backfill_step};

use core::{error::Error as StdError, fmt, num::NonZeroU32};
use std::sync::Arc;

use mailstronaut_mail::imap::{self, Connection, Metadata};
use sha2::{Digest as _, Sha256};
use tokio_util::sync::CancellationToken;

use crate::{
    store::folders::Folder,
    store::mailbox::{Flags, GmailId, Membership, UidSnapshot},
    store::sorting::Sorter,
    worker,
};

const UID_WINDOW: u32 = 200;

/// So many of the newest messages are compared with the server in every pass: that is how
/// marks and deletions made elsewhere are seen. Counted in messages, as UIDs can be far apart.
const RECENT_MESSAGES: u32 = 400;

/// A window downloads at most this much, unless one message alone is larger.
const BODY_BUDGET: u32 = 32 * 1024 * 1024;

/// Originals asked for in one round trip. Each arrives on its own, but they are committed
/// together, so this is also how much an interruption can cost.
const FETCH_MESSAGES: usize = 25;

const FETCH_BYTES: u32 = 4 * 1024 * 1024;

/// A paging cursor is meaningful only inside its exact mailbox UID namespace.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Position {
    /// Hash of the authenticated public configuration; discovery cannot make a
    /// prior server/principal's cursor valid merely by rebinding the account.
    pub context: [u8; 32],
    /// Local folder identity, scoped to the owning database.
    pub folder: i64,
    /// SELECT generation when this cursor was committed.
    pub uid_validity: NonZeroU32,
    /// Exclusive upper UID bound for the next page.
    pub before: NonZeroU32,
    /// UIDNEXT when this walk from the newest message began.
    pub top: NonZeroU32,
}

/// One explicitly requested account/folder page. Account workers serialize work
/// for their selected connection; callers bound the number of concurrent workers.
pub struct Request<'a> {
    /// Stable enabled configuration account ID.
    pub account: &'a str,
    /// Fingerprint of the authenticated public account configuration.
    pub context: &'a str,
    /// Opaque server wire mailbox name.
    pub folder: &'a str,
    /// This folder participates in unified inbox queries.
    pub inbox: bool,
    /// Exclusive upper UID bound; None starts from SELECT's current UIDNEXT.
    pub before: Option<Position>,
    /// Skip downloading older originals, while still reconciling cached flags.
    pub earliest: i64,
    /// Larger originals are not kept: only their headers and text are.
    pub max_original: u32,
    /// Messages the server repeatedly failed to deliver. Passing over them lets everything
    /// around them arrive.
    pub unreadable: Vec<NonZeroU32>,
    /// A message whose reading failed. It is asked for on its own, so that a second failure
    /// can only be its own fault.
    pub suspect: Option<NonZeroU32>,
    /// The rules that sort new mail of the inbox.
    pub sorter: Arc<Sorter>,
    /// Called after mail was committed, so that a window can show it while more arrives.
    pub arrived: &'a (dyn Fn() + Sync),
}

/// Counts describe this page only. None means the UID namespace has been
/// scanned to its beginning, not that every message/attachment is cached.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Page {
    /// Continue strictly before this UID; only advanced after committed work.
    pub next_before: Option<Position>,
    /// Newly committed original messages.
    pub downloaded: u32,
    /// Messages that were known: their marks were read again, or they are gone.
    pub refreshed: u32,
    /// Originals omitted because of age, size, unsupported MIME or concurrent expunge.
    pub skipped: u32,
    /// UIDs of this window whose metadata was reviewed, kept or not. A window cut short by
    /// the body budget counts only the UIDs above its stopping point.
    pub reviewed: u32,
    /// What is below this page is already known or is left to the walk through history, so
    /// nothing is missing between it and the newest message.
    pub joined: bool,
    /// Messages that the rules sent to another folder, where they are yet to be moved.
    pub sorted: u32,
}

/// Redacted transport/storage errors; no credentials, bodies or server diagnostics.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// Protocol, TLS, cancellation or network failure.
    Transport(imap::Error),
    /// Reading this one message failed, and with it the connection.
    Message(NonZeroU32, imap::Error),
    /// Cache operation failed.
    Storage(worker::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Transport(error) | Self::Message(_, error) => error.fmt(f),
            Self::Storage(error) => error.fmt(f),
        }
    }
}

impl StdError for Error {}

/// Tie a failure to the message being read, unless the caller stopped the work.
const fn while_reading(uid: NonZeroU32, error: imap::Error) -> Error {
    if matches!(error, imap::Error::Cancelled) {
        Error::Transport(error)
    } else {
        Error::Message(uid, error)
    }
}

impl From<imap::Error> for Error {
    fn from(value: imap::Error) -> Self {
        Self::Transport(value)
    }
}

impl From<worker::Error> for Error {
    fn from(value: worker::Error) -> Self {
        Self::Storage(value)
    }
}

/// Reconcile one closed UID window and fetch PEEK originals serially.
///
/// No local/network transaction spans an await. A disconnected/cancelled page
/// can be retried: cached UID bindings make repeated originals idempotent.
///
/// # Errors
/// Returns redacted connection/storage failures. Its cursor is returned only
/// after every preceding storage operation commits. That the newest mail joins what was
/// there is saved only when it does, so an interrupted walk begins again from the newest.
pub async fn page(
    store: &worker::Handle,
    connection: &mut Connection,
    request: &Request<'_>,
    cancel: &CancellationToken,
) -> Result<Page, Error> {
    if request.max_original == 0 || request.max_original > imap::MAX_ORIGINAL {
        return Err(imap::Error::Configuration.into());
    }
    let selected = select_folder(store, connection, request, cancel).await?;
    let position = continued(request, &selected);
    let (upper, top) = position.map_or((selected.next, selected.next), |position| {
        (position.before.get().min(selected.next), position.top.get())
    });
    let upper = upper.saturating_sub(1);
    let first = if position.is_some() {
        None
    } else if selected.exists <= RECENT_MESSAGES {
        Some(1)
    } else {
        let oldest = NonZeroU32::new(selected.exists - RECENT_MESSAGES + 1);
        connection
            .uid_at(oldest.ok_or(imap::Error::Protocol)?, cancel)
            .await?
            .map(NonZeroU32::get)
    };
    let first = first
        .unwrap_or_else(|| upper.saturating_sub(UID_WINDOW - 1))
        .max(1);
    let mut page = window(
        store,
        connection,
        request,
        &selected,
        (first, upper),
        cancel,
    )
    .await?;
    if let (Some(position), Some(top)) = (&mut page.next_before, NonZeroU32::new(top)) {
        position.top = top;
    }
    page.joined = join(store, request, &selected, page.next_before, top).await?;
    Ok(page)
}

/// Record that everything from the newest message down to here was looked at, if this reaches
/// what was looked at before. Without a pass there is nothing to join: it begins at the newest.
async fn join(
    store: &worker::Handle,
    request: &Request<'_>,
    selected: &Selected,
    reached: Option<Position>,
    top: u32,
) -> Result<bool, Error> {
    let account = request.account.to_owned();
    let pass = store
        .backfill_pass(account.clone(), selected.folder.id)
        .await?
        .filter(|pass| {
            pass.uid_validity == selected.validity.get() && pass.context == digest(request.context)
        });
    let Some(mut pass) = pass else {
        return Ok(true);
    };
    if reached.is_some_and(|position| position.before.get() > pass.covered) {
        return Ok(false);
    }
    if top > pass.covered {
        pass.covered = top;
        store
            .save_backfill(account, selected.folder.id, pass)
            .await?;
    }
    Ok(true)
}

/// Have the walk through history begin again, as there is a gap below this position.
///
/// # Errors
/// Returns storage failures.
pub async fn leave_gap(
    store: &worker::Handle,
    account: &str,
    position: Position,
) -> Result<(), Error> {
    Ok(store
        .forget_backfill(account.into(), position.folder)
        .await?)
}

/// Reconcile and fetch one closed window of UIDs, newest first.
async fn window(
    store: &worker::Handle,
    connection: &mut Connection,
    request: &Request<'_>,
    selected: &Selected,
    (first, upper): (u32, u32),
    cancel: &CancellationToken,
) -> Result<Page, Error> {
    let folder = &selected.folder;
    let validity = selected.validity;
    let Some(last) = NonZeroU32::new(upper) else {
        return Ok(Page::default());
    };
    let first = NonZeroU32::new(first.clamp(1, upper)).ok_or(imap::Error::Protocol)?;
    let uids = connection.search(first, last, None, cancel).await?;
    let gone = store
        .reconcile_span(
            request.account.into(),
            UidSnapshot {
                folder: folder.id,
                uid_validity: validity,
                first,
                last,
                present: uids.clone(),
            },
        )
        .await?;
    let mut page = Page {
        refreshed: u32::try_from(gone).unwrap_or(u32::MAX),
        next_before: (first.get() > 1).then(|| position(request, folder.id, validity, first)),
        ..Page::default()
    };
    let mut downloaded_bytes = 0;
    // Most recent UIDs first. No borrowed protocol stream survives while the blocking store
    // is awaited.
    let descending = uids.into_iter().rev().collect::<Vec<_>>();
    for batch in descending.chunks(imap::MAX_BATCH) {
        let (passed, batch): (Vec<_>, Vec<_>) =
            (batch.iter().copied()).partition(|uid| request.unreadable.contains(uid));
        page.skipped += u32::try_from(passed.len()).unwrap_or(u32::MAX);
        let mut metadata = describe(connection, &batch, cancel).await?;
        metadata.sort_unstable_by_key(|entry| core::cmp::Reverse(entry.uid));
        let mut wanted = Vec::new();
        for observed in metadata {
            if cancel.is_cancelled() {
                return Err(imap::Error::Cancelled.into());
            }
            let binding = membership(folder.id, validity, &observed);
            if store
                .observe_membership(
                    request.account.into(),
                    binding,
                    observed.gmail_id.map(GmailId),
                )
                .await?
            {
                page.refreshed += 1;
            } else if observed.received_at < request.earliest {
                page.skipped += 1;
            } else if observed.size > request.max_original {
                // Too large to keep, but it still arrived: show what can be read.
                count(
                    &mut page,
                    cache_reduced(
                        store, connection, request, folder.id, validity, &observed, cancel,
                    )
                    .await?,
                );
                sort(store, request, &mut page).await?;
            } else {
                wanted.push(observed);
            }
        }
        for group in groups(wanted, request.suspect) {
            let bytes: u32 = group.iter().map(|entry| entry.size).sum();
            if downloaded_bytes > 0 && downloaded_bytes + bytes > BODY_BUDGET {
                // Include the unprocessed UIDs when the next page resumes.
                let stopped = group[0].uid;
                page.next_before = stopped
                    .get()
                    .checked_add(1)
                    .and_then(NonZeroU32::new)
                    .map(|before| position(request, folder.id, validity, before));
                page.reviewed =
                    u32::try_from(descending.iter().take_while(|uid| **uid > stopped).count())
                        .unwrap_or(u32::MAX);
                return Ok(page);
            }
            downloaded_bytes += bytes;
            cache_originals(
                store, connection, request, folder.id, validity, &group, &mut page, cancel,
            )
            .await?;
        }
    }
    page.reviewed = u32::try_from(descending.len()).unwrap_or(u32::MAX);
    Ok(page)
}

/// What the server says about these messages. If it refuses that for all of them together, each
/// is asked for alone, so that only the one at fault is left behind.
async fn describe(
    connection: &mut Connection,
    batch: &[NonZeroU32],
    cancel: &CancellationToken,
) -> Result<Vec<Metadata>, Error> {
    if batch.is_empty() {
        return Ok(Vec::new());
    }
    match connection.metadata(batch, cancel).await {
        Err(imap::Error::Refused) => {}
        answer => return Ok(answer?),
    }
    let mut described = Vec::new();
    for uid in batch {
        let answer = connection.metadata(&[*uid], cancel).await;
        described.extend(answer.map_err(|error| while_reading(*uid, error))?);
    }
    Ok(described)
}

const fn count(page: &mut Page, kept: bool) {
    if kept {
        page.downloaded += 1;
    } else {
        page.skipped += 1;
    }
}

/// Originals to ask for together, newest first, with a suspect always on its own.
fn groups(wanted: Vec<Metadata>, suspect: Option<NonZeroU32>) -> Vec<Vec<Metadata>> {
    let mut groups: Vec<Vec<Metadata>> = Vec::new();
    let mut bytes = 0_u32;
    for entry in wanted {
        let alone = suspect == Some(entry.uid);
        let joins = !alone
            && groups.last().is_some_and(|group| {
                group.len() < FETCH_MESSAGES
                    && bytes.saturating_add(entry.size) <= FETCH_BYTES
                    && suspect != Some(group[0].uid)
            });
        if joins {
            bytes += entry.size;
        } else {
            groups.push(Vec::new());
            bytes = entry.size;
        }
        if let Some(group) = groups.last_mut() {
            group.push(entry);
        }
    }
    groups
}

fn position(
    request: &Request<'_>,
    folder: i64,
    uid_validity: NonZeroU32,
    before: NonZeroU32,
) -> Position {
    Position {
        context: digest(request.context),
        folder,
        uid_validity,
        before,
        top: before,
    }
}

/// The fingerprint of a mailbox context, as positions and stored passes record it.
fn digest(context: &str) -> [u8; 32] {
    Sha256::digest(context.as_bytes()).into()
}

/// Fetch and commit one group. An expunged or unparseable original is not stored.
#[expect(
    clippy::too_many_arguments,
    reason = "One window's fixed inputs are passed on together and used nowhere else."
)]
async fn cache_originals(
    store: &worker::Handle,
    connection: &mut Connection,
    request: &Request<'_>,
    folder: i64,
    validity: NonZeroU32,
    group: &[Metadata],
    page: &mut Page,
    cancel: &CancellationToken,
) -> Result<(), Error> {
    let (messages, result) = connection.originals(group, cancel).await;
    // Servers answer in ascending order, so the first one missing is where reading stopped.
    let stopped = group
        .iter()
        .map(|entry| entry.uid)
        .filter(|uid| messages.iter().all(|message| message.metadata.uid != *uid))
        .min();
    let (kept, delivered) = (page.downloaded, messages.len());
    for message in messages {
        let stored = store
            .cache_message(
                request.account.into(),
                membership(folder, validity, &message.metadata),
                message.metadata.received_at,
                message.metadata.gmail_id.map(GmailId),
                message.original,
            )
            .await;
        match stored {
            Ok(_) => page.downloaded += 1,
            Err(worker::Error::UnsupportedMessage) => page.skipped += 1,
            Err(error) => return Err(error.into()),
        }
    }
    if page.downloaded > kept {
        sort(store, request, page).await?;
        (request.arrived)();
    }
    match (result, stopped) {
        (Ok(()), Some(uid)) if !connection.search(uid, uid, None, cancel).await?.is_empty() => {
            Err(while_reading(uid, imap::Error::Refused))
        }
        (Ok(()), _) => {
            // Whatever is missing was expunged meanwhile.
            page.skipped += u32::try_from(group.len() - delivered).unwrap_or(u32::MAX);
            Ok(())
        }
        (Err(error), Some(uid)) => Err(while_reading(uid, error)),
        (Err(error), None) => Err(error.into()),
    }
}

/// Sort what just arrived in the inbox, before anybody sees it there.
async fn sort(store: &worker::Handle, request: &Request<'_>, page: &mut Page) -> Result<(), Error> {
    if request.inbox {
        let (account, context) = (request.account.into(), request.context.into());
        page.sorted += store.sort(account, request.sorter.clone(), context).await?;
    }
    Ok(())
}

/// Returns whether a reduced copy was stored. An expunged message or one whose headers
/// the parser refuses is simply not cached, like any other unsupported message.
async fn cache_reduced(
    store: &worker::Handle,
    connection: &mut Connection,
    request: &Request<'_>,
    folder: i64,
    validity: NonZeroU32,
    observed: &Metadata,
    cancel: &CancellationToken,
) -> Result<bool, Error> {
    let outline = connection
        .outline(observed, cancel)
        .await
        .map_err(|error| while_reading(observed.uid, error))?;
    let Some(outline) = outline else {
        return Ok(false);
    };
    let Some((reduced, omitted)) = crate::outline::reduce(&outline) else {
        return Ok(false);
    };
    match store
        .cache_reduced(
            request.account.into(),
            membership(folder, validity, &outline.metadata),
            outline.metadata.received_at,
            outline.metadata.gmail_id.map(GmailId),
            reduced,
            omitted,
        )
        .await
    {
        Ok(_) => Ok(true),
        Err(worker::Error::UnsupportedMessage) => Ok(false),
        Err(error) => Err(error.into()),
    }
}

/// The folder as SELECT left it, after its UID namespace has been recorded.
struct Selected {
    folder: Folder,
    validity: NonZeroU32,
    /// UIDNEXT when the folder was selected: the namespace's exclusive upper bound.
    next: u32,
    /// EXISTS when the folder was selected.
    exists: u32,
    /// The mailbox context differs from the one the store last recorded.
    changed: bool,
}

async fn select_folder(
    store: &worker::Handle,
    connection: &mut Connection,
    request: &Request<'_>,
    cancel: &CancellationToken,
) -> Result<Selected, Error> {
    let mailbox = connection.select(request.folder, cancel).await?;
    let validity = mailbox
        .uid_validity
        .and_then(NonZeroU32::new)
        .ok_or(imap::Error::Protocol)?;
    let next = mailbox
        .uid_next
        .and_then(NonZeroU32::new)
        .ok_or(imap::Error::Protocol)?;
    store.ensure_account(request.account.into()).await?;
    let changed = store
        .bind_mailbox_context(request.account.into(), request.context.into())
        .await?;
    let folder = store
        .ensure_folder(request.account.into(), request.folder.into(), request.inbox)
        .await?;
    store
        .select_folder(request.account.into(), folder.id, validity)
        .await?;
    if request.inbox {
        store.sort_from(folder.id, next).await?;
    }
    Ok(Selected {
        folder,
        validity,
        next: next.get(),
        exists: mailbox.exists,
        changed,
    })
}

/// Where to go on. A continuation is honoured only inside the exact namespace and mailbox
/// context that produced it.
fn continued(request: &Request<'_>, selected: &Selected) -> Option<Position> {
    request.before.filter(|position| {
        !selected.changed
            && position.context == digest(request.context)
            && position.folder == selected.folder.id
            && position.uid_validity == selected.validity
    })
}

const fn membership(folder: i64, validity: NonZeroU32, metadata: &Metadata) -> Membership {
    Membership {
        folder,
        uid_validity: validity,
        uid: metadata.uid,
        flags: Flags {
            seen: metadata.seen,
            starred: metadata.starred,
        },
    }
}

#[cfg(test)]
mod tests;
