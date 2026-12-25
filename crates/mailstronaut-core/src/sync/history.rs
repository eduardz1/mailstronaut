//! Working back through the mail that was there before.

use crate::{store::backfill::Pass, worker};
use mailstronaut_mail::imap::{self, Connection};
use tokio_util::sync::CancellationToken;

use super::{Error, RECENT_MESSAGES, Request, UID_WINDOW, digest, select_folder, window};

/// How far one folder's history pass has got, as reported while it runs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Progress {
    /// Messages reviewed by the current pass, whether or not their originals were kept.
    pub completed: u32,
    /// Messages present when the pass began; None when SELECT did not report them.
    pub total: Option<u32>,
}

/// The outcome of one window of a folder's history pass.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Step {
    /// Originals newly committed by this window.
    pub downloaded: u32,
    /// The pass has reached the beginning of the folder, now or in an earlier step.
    pub finished: bool,
    /// Where the pass stands after this step.
    pub progress: Progress,
}

/// What a stored pass must still match before its cursor may be used.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Fence {
    /// UIDVALIDITY of the namespace the cursor must belong to.
    pub uid_validity: u32,
    /// Fingerprint of the mailbox context the pass must have started under.
    pub context: [u8; 32],
    /// The age cap the pass must have been started with.
    pub cap_days: Option<u32>,
}

/// What a folder's pass does before its next window.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Plan {
    /// Finished recently enough that nothing of this folder needs another walk.
    Rest(Pass),
    /// Resume from the stored cursor.
    Continue(Pass),
    /// Begin again from the newest UID, since the stored cursor can no longer be trusted.
    Start(Pass),
}

/// A finished pass is walked again after this long. That is how flags on old mail and
/// gaps are reconciled without rescanning the whole history on every poll.
pub const REWALK_SECONDS: i64 = 6 * 60 * 60;

/// Decide what a folder's next window does, from its stored pass.
///
/// Only a pass started under the same namespace, context and age cap may continue. A UID
/// reset, a changed account or a changed limit starts from the top instead of trusting
/// old UIDs.
#[must_use]
pub fn plan(stored: Option<Pass>, fence: Fence, next: u32, exists: u32, now: i64) -> Plan {
    let fresh = Pass {
        uid_validity: fence.uid_validity,
        context: fence.context,
        cap_days: fence.cap_days,
        next_before: Some(next),
        total: Some(exists),
        reviewed: 0,
        finished_at: None,
        covered: next,
    };
    match stored {
        Some(pass)
            if pass.uid_validity == fence.uid_validity
                && pass.context == fence.context
                && pass.cap_days == fence.cap_days =>
        {
            match pass.finished_at {
                None => Plan::Continue(pass),
                Some(finished) if now.saturating_sub(finished) < REWALK_SECONDS => Plan::Rest(pass),
                Some(_) => Plan::Start(fresh),
            }
        }
        _ => Plan::Start(fresh),
    }
}

/// Advance one folder's history pass by one window, from its cursor.
///
/// Every window is reviewed to the bottom of the folder, and reviewing a window that
/// downloads nothing does not end the pass: cached messages and UID gaps are normal.
/// A cursor is saved only after its window's originals committed, so an interrupted step
/// repeats safely. Age caps decide what is downloaded, never what is deleted.
///
/// # Errors
/// Returns redacted connection or storage failures. The stored cursor then names the last
/// committed window.
pub async fn backfill_step(
    store: &worker::Handle,
    connection: &mut Connection,
    request: &Request<'_>,
    cap_days: Option<u32>,
    now: i64,
    cancel: &CancellationToken,
) -> Result<Step, Error> {
    if request.max_original == 0 || request.max_original > imap::MAX_ORIGINAL {
        return Err(imap::Error::Configuration.into());
    }
    let selected = select_folder(store, connection, request, cancel).await?;
    let fence = Fence {
        uid_validity: selected.validity.get(),
        context: digest(request.context),
        cap_days,
    };
    let account = request.account.to_owned();
    let stored = store
        .backfill_pass(account.clone(), selected.folder.id)
        .await?;
    let mut pass = match plan(stored, fence, selected.next, selected.exists, now) {
        Plan::Rest(pass) => {
            return Ok(Step {
                downloaded: 0,
                finished: true,
                progress: progress(&pass),
            });
        }
        Plan::Start(pass) => {
            store
                .save_backfill(account.clone(), selected.folder.id, pass)
                .await?;
            pass
        }
        Plan::Continue(pass) => pass,
    };
    // The cursor is exclusive. A namespace that grew since the pass began is walked from
    // its newest UID, which the recent sync also covers.
    let upper = pass
        .next_before
        .unwrap_or(0)
        .min(selected.next)
        .saturating_sub(1);
    if upper == 0 {
        pass.next_before = None;
        pass.finished_at = Some(now);
        store
            .save_backfill(account, selected.folder.id, pass)
            .await?;
        return Ok(Step {
            downloaded: 0,
            finished: true,
            progress: progress(&pass),
        });
    }
    // A small folder is looked at in one go, however far apart its UIDs are.
    let first = if selected.exists <= RECENT_MESSAGES {
        1
    } else {
        upper.saturating_sub(UID_WINDOW - 1).max(1)
    };
    let page = window(
        store,
        connection,
        request,
        &selected,
        (first, upper),
        cancel,
    )
    .await?;
    pass.reviewed = pass.reviewed.saturating_add(page.reviewed);
    pass.next_before = page.next_before.map(|position| position.before.get());
    pass.finished_at = pass.next_before.is_none().then_some(now);
    store
        .save_backfill(account, selected.folder.id, pass)
        .await?;
    Ok(Step {
        downloaded: page.downloaded,
        finished: pass.next_before.is_none(),
        progress: progress(&pass),
    })
}

const fn progress(pass: &Pass) -> Progress {
    Progress {
        completed: pass.reviewed,
        total: pass.total,
    }
}

#[cfg(test)]
mod tests;
