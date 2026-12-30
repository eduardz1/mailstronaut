//! Tells the server what was done here: marks, moves and copies of sent mail.

use core::{num::NonZeroU32, time::Duration};
use std::time::Instant;

use mailstronaut_mail::imap::{self, Connection};
use tokio_util::sync::CancellationToken;

use crate::{
    store::{flags::Attempt, moves::MoveAttempt},
    sync::Error,
    worker,
};

/// One explicit account-local action batch; SMTP is never included.
pub struct Request<'a> {
    /// Stable account ID from the active configuration.
    pub account: &'a str,
    /// Fingerprint of the same authenticated configuration used by Connection.
    pub context: &'a str,
}

/// How long one pass sends changes of a kind before it looks for new mail.
const PATIENCE: Duration = Duration::from_secs(15);

/// What a batch did. A change that failed is reported here rather than as an error, because it
/// must not stop the account's mail from arriving. The connection may be gone then.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Applied {
    /// Changes the server confirmed.
    pub done: u32,
    /// There was no time left and more changes wait.
    pub more: bool,
    /// Why a change was not made.
    pub failure: Option<imap::Error>,
}

/// Send read and star marks, many messages at once. Every folder is selected again and its
/// UIDVALIDITY checked before STORE.
///
/// A mark whose message is gone, or which this server cannot keep, is given up. One that was
/// refused is tried again by a later pass, after those that were not tried yet.
///
/// # Errors
/// Returns storage failures and cancellation.
pub async fn apply(
    store: &worker::Handle,
    connection: &mut Connection,
    request: &Request<'_>,
    cancel: &CancellationToken,
) -> Result<Applied, Error> {
    store
        .retry_flags(request.account.into(), request.context.into())
        .await?;
    let mut applied = Applied::default();
    let begun = Instant::now();
    while begun.elapsed() < PATIENCE {
        if cancel.is_cancelled() {
            return Err(imap::Error::Cancelled.into());
        }
        let Some(attempt) = store
            .begin_flags(request.account.into(), request.context.into())
            .await?
        else {
            return Ok(applied);
        };
        match perform(connection, &attempt, cancel).await {
            Ok(Some(observed)) => {
                let confirmed = store.confirm_flags(attempt, observed).await?;
                applied.done += confirmed.done;
                if confirmed.refused > 0 {
                    applied.failure = Some(imap::Error::Refused);
                }
            }
            Ok(None) | Err(imap::Error::FlagUnavailable) => {
                store.fail_flags(attempt, true).await?;
            }
            Err(error) => {
                store.fail_flags(attempt, false).await?;
                if error == imap::Error::Cancelled {
                    return Err(error.into());
                }
                applied.failure = Some(error);
                if !connection.is_open() {
                    return Ok(applied);
                }
            }
        }
    }
    applied.more = applied.done > 0;
    Ok(applied)
}

/// Move messages, one after another.
///
/// A move that failed leaves its message visible in its folder and is tried again by a later
/// pass, after those that were not tried yet. It is given up if this server can never do it,
/// or if the message is no longer known by the number it had.
///
/// # Errors
/// Returns storage failures and cancellation.
pub async fn apply_moves(
    store: &worker::Handle,
    connection: &mut Connection,
    request: &Request<'_>,
    cancel: &CancellationToken,
) -> Result<Applied, Error> {
    store.retry_moves(request.account.into()).await?;
    let mut applied = Applied::default();
    let begun = Instant::now();
    while begun.elapsed() < PATIENCE {
        if cancel.is_cancelled() {
            return Err(imap::Error::Cancelled.into());
        }
        let Some(attempt) = store
            .begin_move(request.account.into(), request.context.into())
            .await?
        else {
            return Ok(applied);
        };
        match transfer(connection, &attempt, cancel).await {
            Ok(true) => {
                store.finish_move(attempt, true).await?;
                applied.done += 1;
            }
            Ok(false) => store.abandon_move(attempt, false).await?,
            Err(imap::Error::MoveUnavailable) => {
                store.abandon_move(attempt, true).await?;
                applied.failure = Some(imap::Error::MoveUnavailable);
                return Ok(applied);
            }
            Err(error) => {
                store.finish_move(attempt, false).await?;
                if error == imap::Error::Cancelled {
                    return Err(error.into());
                }
                applied.failure = Some(error);
                if !connection.is_open() {
                    return Ok(applied);
                }
            }
        }
    }
    applied.more = applied.done > 0;
    Ok(applied)
}

/// False means that the folder numbers its messages anew, so that the move is about another one.
async fn transfer(
    connection: &mut Connection,
    attempt: &MoveAttempt,
    cancel: &CancellationToken,
) -> Result<bool, imap::Error> {
    if !select(connection, &attempt.folder, attempt.validity, cancel).await? {
        return Ok(false);
    }
    // An interrupted earlier attempt may have moved it. A vanished UID is complete.
    if connection
        .search(attempt.uid, attempt.uid, None, cancel)
        .await?
        .is_empty()
    {
        return Ok(true);
    }
    // Without MOVE it is copied and then removed, and may have been copied before.
    if let Some(id) = &attempt.tried
        && !connection.supports("MOVE")
    {
        connection.select(&attempt.destination, cancel).await?;
        let copied = connection.has_message_id(id, cancel).await?;
        if !select(connection, &attempt.folder, attempt.validity, cancel).await? {
            return Ok(false);
        }
        if copied {
            connection.remove_message(attempt.uid, cancel).await?;
            return Ok(true);
        }
    }
    connection
        .move_message(attempt.uid, &attempt.destination, cancel)
        .await?;
    Ok(true)
}

/// Copy at most 20 accepted messages to the Sent folder. Never resubmits anything.
///
/// # Errors
/// Returns static transport/storage failures; the copy stays pending for a later cycle.
pub async fn append_sent(
    store: &worker::Handle,
    connection: &mut Connection,
    account: &str,
    sent_folder: &str,
    cancel: &CancellationToken,
) -> Result<u32, Error> {
    let mut copied = 0;
    for _ in 0..20 {
        let Some(copy) = store.pending_sent_copy(account.into()).await? else {
            break;
        };
        // A crash after APPEND must not leave a second copy on the next run.
        connection.select(sent_folder, cancel).await?;
        if !connection.has_message_id(&copy.message_id, cancel).await? {
            connection
                .append(sent_folder, &copy.original, cancel)
                .await?;
        }
        store.finish_sent_copy(account.into(), copy.id).await?;
        copied += 1;
    }
    Ok(copied)
}

async fn perform(
    connection: &mut Connection,
    attempt: &Attempt,
    cancel: &CancellationToken,
) -> Result<Option<Vec<imap::Metadata>>, imap::Error> {
    if !select(connection, &attempt.folder, attempt.validity, cancel).await? {
        return Ok(None);
    }
    let uids = attempt.uids();
    let marked = connection.set_flags(&uids, attempt.flag, attempt.desired, cancel);
    marked.await.map(Some)
}

/// Select a folder, and say whether it still numbers its messages as it did.
async fn select(
    connection: &mut Connection,
    folder: &str,
    validity: NonZeroU32,
    cancel: &CancellationToken,
) -> Result<bool, imap::Error> {
    let selected = connection.select(folder, cancel).await?;
    Ok(selected.uid_validity == Some(validity.get()))
}
