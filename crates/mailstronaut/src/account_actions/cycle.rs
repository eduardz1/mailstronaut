//! One automatic pass over an account: folders, queued changes, new mail, then history.

use std::{
    num::NonZeroU32,
    sync::PoisonError,
    time::{Duration, Instant},
};

use mailstronaut_config::{Account, Config};
use mailstronaut_core::{
    actions,
    store::{flags, folders::FolderRole},
    sync,
    worker::Handle,
};
use mailstronaut_mail::imap;
use tokio_util::sync::CancellationToken;

use super::{Access, Open, SyncFailure, history_floor};

/// A cycle fetches at most this many pages of new mail per folder before it joins what was
/// there. The walk through history brings the rest, so that no folder keeps the others waiting.
const CYCLE_PAGES: u32 = 8;

/// How long one cycle spends on history. New mail is only looked for between cycles, so this
/// is also how long an arrival can wait during a first download. The rest of the history
/// continues in the next cycle from its cursor.
const HISTORY_BUDGET: Duration = Duration::from_secs(15);

/// A dropped connection is retried on a new connection this many times in one folder's
/// cycle, before the cycle itself fails and waits.
const DROP_RETRIES: u32 = 4;

/// At most this many undeliverable messages are passed over in one folder.
const MAX_UNREADABLE: usize = 64;

/// Undeliverable messages are asked for again after this long: it may have been the network.
const PASS_OVER: Duration = Duration::from_mins(15);

/// What a running cycle has to say.
pub enum Report<'a> {
    /// New mail was saved and can be shown.
    Arrived,
    /// One window of this folder's history brought older mail.
    History(&'a str, sync::Progress),
}

type Reporter<'a> = &'a (dyn Fn(Report<'_>) + Sync);

/// What one automatic pass over an account did.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Cycle {
    pub downloaded: u32,
    pub refreshed: u32,
    pub actions: u32,
    /// Why a queued move could not be done, with the message back in its folder.
    pub move_failure: Option<imap::Error>,
    /// The server does not take a message as read or starred, which is tried again.
    pub mark_failure: Option<imap::Error>,
    /// There is more history to fetch or more changes to send, and the next cycle should go
    /// on with it soon.
    pub unfinished: bool,
    /// The server did not deliver some message, which is passed over for a while.
    pub withheld: bool,
    /// A sent message's copy could not be appended to the Sent folder. It stays queued and is
    /// tried again by a later cycle.
    pub sent_copy_pending: bool,
    /// Why some folder could not be read this time. The others were.
    pub folder_failure: Option<imap::Error>,
}

impl Access {
    /// Discover folders, send queued flag changes, then fetch recent mail and continue
    /// each folder's history: the inbox, the standard role folders and the folder that
    /// is open. `report` hears about mail as it is saved.
    pub async fn sync_account(
        &self,
        store: &Handle,
        config: &Config,
        account: &Account,
        open: Option<&str>,
        report: Reporter<'_>,
        cancel: &CancellationToken,
    ) -> Result<Cycle, SyncFailure> {
        let opened = self.background(cancel).await?;
        let _permit = cancel
            .run_until_cancelled(self.connections.acquire())
            .await
            .ok_or(SyncFailure::Cancelled)?
            .map_err(|_| SyncFailure::Retry("Mail connection queue is unavailable.".into()))?;
        let context =
            flags::context(account).map_err(|error| SyncFailure::Stop(error.to_string()))?;
        let inbox = account.inbox();
        let mut connection = Self::connect(&opened, account, cancel).await?;
        let sync::Discovered {
            roles,
            archive_refused,
            destination_gone,
        } = sync::discover(
            store,
            &mut connection,
            &account.id,
            &context,
            inbox,
            &account.folders,
            cancel,
        )
        .await
        .map_err(SyncFailure::from_sync)?;
        let request = actions::Request {
            account: &account.id,
            context: &context,
        };
        let marks = actions::apply(store, &mut connection, &request, cancel)
            .await
            .map_err(SyncFailure::from_sync)?;
        // Whatever happened to the changes, mail still has to be fetched.
        if !connection.is_open() {
            connection = Self::connect(&opened, account, cancel).await?;
        }
        let moves = actions::apply_moves(store, &mut connection, &request, cancel)
            .await
            .map_err(SyncFailure::from_sync)?;
        if !connection.is_open() {
            connection = Self::connect(&opened, account, cancel).await?;
        }
        let mut cycle = Cycle {
            actions: marks.done + moves.done,
            move_failure: moves
                .failure
                .or_else(|| archive_refused.then_some(imap::Error::ArchiveUnavailable))
                .or_else(|| destination_gone.then_some(imap::Error::FolderGone)),
            mark_failure: marks.failure.filter(|error| *error == imap::Error::Refused),
            unfinished: marks.more || moves.more,
            ..Cycle::default()
        };
        if let Some((sent, _)) = roles.iter().find(|(_, role)| *role == FolderRole::Sent) {
            connection = Self::append_sent_copy(
                &opened, account, store, connection, sent, &mut cycle, cancel,
            )
            .await?;
        }
        let work = Work {
            opened: &opened,
            account,
            store,
            cancel,
        };
        self.read_folders(
            work,
            connection,
            config,
            &context,
            (&roles, open),
            report,
            &mut cycle,
        )
        .await?;
        Ok(cycle)
    }

    /// Arrivals and flags of every folder come before any history, so a long backfill never
    /// delays new mail.
    #[expect(
        clippy::too_many_arguments,
        reason = "One cycle's inputs are passed on together and used nowhere else."
    )]
    async fn read_folders(
        &self,
        work: Work<'_>,
        mut connection: imap::Connection,
        config: &Config,
        context: &str,
        (roles, open): (&[(String, FolderRole)], Option<&str>),
        report: Reporter<'_>,
        cycle: &mut Cycle,
    ) -> Result<(), SyncFailure> {
        let account = work.account;
        let inbox = account.inbox();
        let now = chrono::Utc::now().timestamp();
        let earliest = history_floor(config, now);
        let others = roles
            .iter()
            .filter(|(_, role)| {
                matches!(
                    role,
                    FolderRole::Sent | FolderRole::Archive | FolderRole::Drafts
                )
            })
            .map(|(name, _)| name.as_str())
            .filter(|name| *name != inbox && Some(*name) != open)
            .chain(open.filter(|name| *name != inbox));
        let folders: Vec<(&str, bool)> = core::iter::once((inbox, true))
            .chain(others.map(|name| (name, false)))
            .collect();
        let arrived = || report(Report::Arrived);
        let mut history_until = Instant::now();
        for history in [false, true] {
            if history {
                history_until = Instant::now() + HISTORY_BUDGET;
            }
            for &(folder, is_inbox) in &folders {
                let key = (account.id.clone(), folder.to_owned());
                let mut request = folder_request(&account.id, context, folder, is_inbox, earliest);
                request.unreadable = self.unreadable(&key);
                if !history {
                    request.arrived = &arrived;
                }
                let mut pass = FolderPass {
                    request,
                    cap_days: config.sync.initial_days,
                    now,
                    until: history_until,
                    report,
                };
                let result = if history {
                    work.backfill_folder(connection, &mut pass, cycle).await
                } else {
                    work.recent_pages(connection, &mut pass.request, cycle)
                        .await
                };
                cycle.withheld |= !pass.request.unreadable.is_empty();
                self.remember_unreadable(key, pass.request.unreadable);
                connection = match result {
                    Ok(connection) => connection,
                    // One folder the server will not give up must not keep the others from
                    // arriving. If the account itself is unreachable, this connect fails.
                    Err(sync::Error::Transport(error) | sync::Error::Message(_, error))
                        if matches!(SyncFailure::from_imap(error), SyncFailure::Retry(_)) =>
                    {
                        cycle.folder_failure = Some(error);
                        Self::connect(work.opened, account, work.cancel).await?
                    }
                    Err(error) => return Err(SyncFailure::from_sync(error)),
                };
            }
        }
        Ok(())
    }

    fn unreadable(&self, key: &(String, String)) -> Vec<NonZeroU32> {
        let mut all = self
            .unreadable
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        all.retain(|_, (since, _)| since.elapsed() < PASS_OVER);
        all.get(key).map_or_default(|(_, uids)| uids.clone())
    }

    fn remember_unreadable(&self, key: (String, String), uids: Vec<NonZeroU32>) {
        if !uids.is_empty() {
            self.unreadable
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(key)
                .or_insert_with(|| (Instant::now(), Vec::new()))
                .1 = uids;
        }
    }
}

/// What every folder of one automatic cycle shares.
#[derive(Clone, Copy)]
struct Work<'a> {
    opened: &'a Open,
    account: &'a Account,
    store: &'a Handle,
    cancel: &'a CancellationToken,
}

/// Decides whether a failed window is worth repeating on a new connection.
#[derive(Default)]
struct Recovery {
    drops: u32,
}

impl Recovery {
    /// A lost connection is repeated a few times. A message whose reading fails twice in a
    /// row is the likely cause, so it is passed over and the rest of the folder continues.
    fn allows(
        &mut self,
        error: sync::Error,
        request: &mut sync::Request<'_>,
        cancel: &CancellationToken,
    ) -> bool {
        if !dropped(error, cancel) {
            return false;
        }
        if let sync::Error::Message(uid, _) = error
            && request.unreadable.len() < MAX_UNREADABLE
        {
            if request.suspect == Some(uid) {
                request.unreadable.push(uid);
                request.suspect = None;
            } else {
                request.suspect = Some(uid);
            }
            return true;
        }
        self.drops += 1;
        self.drops <= DROP_RETRIES
    }
}

impl Work<'_> {
    async fn reconnect(&self) -> Result<imap::Connection, sync::Error> {
        Access::connect(self.opened, self.account, self.cancel)
            .await
            .map_err(|failure| {
                sync::Error::Transport(match failure {
                    SyncFailure::Cancelled => imap::Error::Cancelled,
                    SyncFailure::SignIn(_) | SyncFailure::Stop(_) => imap::Error::Authentication,
                    SyncFailure::Retry(_) | SyncFailure::Locked(_) => imap::Error::Disconnected,
                })
            })
    }

    /// Look at the newest messages of a folder, and then further down until this joins what was
    /// there before. If that is too far, the walk through history begins again at the newest.
    async fn recent_pages(
        &self,
        mut connection: imap::Connection,
        request: &mut sync::Request<'_>,
        cycle: &mut Cycle,
    ) -> Result<imap::Connection, sync::Error> {
        let mut recovery = Recovery::default();
        let mut pages = 0;
        loop {
            let page = match sync::page(self.store, &mut connection, request, self.cancel).await {
                Ok(page) => page,
                Err(error) if recovery.allows(error, request, self.cancel) => {
                    connection = self.reconnect().await?;
                    continue;
                }
                Err(error) => return Err(error),
            };
            pages += 1;
            cycle.downloaded += page.downloaded;
            cycle.refreshed += page.refreshed;
            request.before = page.next_before;
            match page.next_before {
                Some(position) if !page.joined => {
                    if pages == CYCLE_PAGES {
                        sync::leave_gap(self.store, request.account, position).await?;
                        return Ok(connection);
                    }
                }
                _ => return Ok(connection),
            }
        }
    }

    /// Advance one folder's history pass until this cycle's time for it is over. A window that
    /// downloaded nothing does not end the pass: cached mail and UID gaps are normal, and
    /// the cursor carries the pass into the next cycle when this one runs out.
    async fn backfill_folder(
        &self,
        mut connection: imap::Connection,
        pass: &mut FolderPass<'_>,
        cycle: &mut Cycle,
    ) -> Result<imap::Connection, sync::Error> {
        let mut recovery = Recovery::default();
        while Instant::now() < pass.until {
            let step = match sync::backfill_step(
                self.store,
                &mut connection,
                &pass.request,
                pass.cap_days,
                pass.now,
                self.cancel,
            )
            .await
            {
                Ok(step) => step,
                Err(error) if recovery.allows(error, &mut pass.request, self.cancel) => {
                    connection = self.reconnect().await?;
                    continue;
                }
                Err(error) => return Err(error),
            };
            cycle.downloaded += step.downloaded;
            // Only history that is really arriving is worth showing. Walking over cached
            // mail to compare flags is routine, and a bar for it would never seem to end.
            if step.downloaded > 0 {
                (pass.report)(Report::History(pass.request.folder, step.progress));
            }
            if step.finished {
                return Ok(connection);
            }
        }
        cycle.unfinished = true;
        Ok(connection)
    }
}

/// One folder's place in an automatic cycle: its request, its history cap and the clock.
struct FolderPass<'a> {
    request: sync::Request<'a>,
    cap_days: Option<u32>,
    now: i64,
    /// When this cycle stops walking through history.
    until: Instant,
    report: Reporter<'a>,
}

const fn folder_request<'a>(
    account: &'a str,
    context: &'a str,
    folder: &'a str,
    inbox: bool,
    earliest: i64,
) -> sync::Request<'a> {
    sync::Request {
        account,
        context,
        folder,
        inbox,
        before: None,
        earliest,
        max_original: imap::MAX_ORIGINAL,
        unreadable: Vec::new(),
        suspect: None,
        arrived: &|| {},
    }
}

/// Whether a failed step only lost its connection, so that it can be repeated on a new one.
/// Each window's cursor is saved only after it committed, so repeating loses and duplicates
/// nothing. Cancellation is never retried.
fn dropped(error: sync::Error, cancel: &CancellationToken) -> bool {
    !cancel.is_cancelled()
        && match error {
            // The same question would only be refused again.
            sync::Error::Transport(imap::Error::Refused) | sync::Error::Storage(_) => false,
            sync::Error::Transport(error) | sync::Error::Message(_, error) => {
                matches!(SyncFailure::from_imap(error), SyncFailure::Retry(_))
            }
        }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_lost_connection_is_repeated_and_cancellation_never_is() {
        let open = CancellationToken::new();
        assert!(dropped(
            sync::Error::Transport(imap::Error::Disconnected),
            &open
        ));
        assert!(dropped(sync::Error::Transport(imap::Error::Network), &open));
        assert!(!dropped(
            sync::Error::Transport(imap::Error::Authentication),
            &open
        ));
        assert!(dropped(sync::Error::Transport(imap::Error::Tls), &open));
        assert!(!dropped(
            sync::Error::Transport(imap::Error::Refused),
            &open
        ));
        let cancelled = CancellationToken::new();
        cancelled.cancel();
        assert!(!dropped(
            sync::Error::Transport(imap::Error::Disconnected),
            &cancelled
        ));
    }
}
