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

/// A cycle examines at most this many newest UID windows per folder, while new mail keeps
/// arriving in them.
const CYCLE_PAGES: u32 = 8;

/// The newest windows every cycle examines per folder, even when nothing new is found: they
/// carry arrivals and flag changes.
const RECENT_WINDOWS: u32 = 2;

/// How long one cycle spends on history. New mail is only looked for between cycles, so this
/// is also how long an arrival can wait during a first download. The rest of the history
/// continues in the next cycle from its cursor.
const HISTORY_BUDGET: Duration = Duration::from_secs(15);

/// A dropped connection is retried on a new connection this many times in one folder's
/// cycle, before the cycle itself fails and waits.
const DROP_RETRIES: u32 = 4;

/// At most this many undeliverable messages are passed over in one folder.
const MAX_UNREADABLE: usize = 64;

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
    /// Some folder still has history to fetch, and the next cycle should continue it soon.
    pub backfill_pending: bool,
    /// A sent message's copy could not be appended to the Sent folder. It stays queued and is
    /// tried again by a later cycle.
    pub sent_copy_pending: bool,
    /// Why some folder could not be read this time. The others were.
    pub folder_failure: Option<imap::Error>,
}

impl Access {
    /// Discover folders, send queued flag changes, then fetch recent mail and continue
    /// each folder's history: the inbox, the standard role folders and any folder the user
    /// just opened. `report` hears about mail as it is saved.
    pub async fn sync_account(
        &self,
        store: &Handle,
        config: &Config,
        account: &Account,
        extra: &[String],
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
        let mut cycle = Cycle {
            actions: actions::apply(
                store,
                &mut connection,
                &actions::Request {
                    account: &account.id,
                    context: &context,
                },
                cancel,
            )
            .await
            .map_err(SyncFailure::from_sync)?,
            ..Cycle::default()
        };
        let moves = actions::apply_moves(
            store,
            &mut connection,
            &actions::Request {
                account: &account.id,
                context: &context,
            },
            cancel,
        )
        .await
        .map_err(SyncFailure::from_sync)?;
        cycle.actions += moves.moved;
        cycle.move_failure = moves
            .failure
            .or_else(|| archive_refused.then_some(imap::Error::ArchiveUnavailable));
        // A failed operation drops its connection, and mail still has to be fetched.
        if moves.failure.is_some() {
            connection = Self::connect(&opened, account, cancel).await?;
        }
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
            (&roles, extra),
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
        (roles, extra): (&[(String, FolderRole)], &[String]),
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
            .chain(extra.iter().map(String::as_str))
            .filter(|name| *name != inbox);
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
        self.unreadable
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(key)
            .cloned()
            .unwrap_or_default()
    }

    /// For the life of the process: a restart gives such a message another chance.
    fn remember_unreadable(&self, key: (String, String), uids: Vec<NonZeroU32>) {
        if !uids.is_empty() {
            self.unreadable
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(key, uids);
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

    /// Fetch the newest windows of a folder. The first `RECENT_WINDOWS` are always examined;
    /// older ones only while they still bring new mail.
    async fn recent_pages(
        &self,
        mut connection: imap::Connection,
        request: &mut sync::Request<'_>,
        cycle: &mut Cycle,
    ) -> Result<imap::Connection, sync::Error> {
        let mut recovery = Recovery::default();
        let mut windows = 0;
        while windows < CYCLE_PAGES {
            let page = match sync::page(self.store, &mut connection, request, self.cancel).await {
                Ok(page) => page,
                Err(error) if recovery.allows(error, request, self.cancel) => {
                    connection = self.reconnect().await?;
                    continue;
                }
                Err(error) => return Err(error),
            };
            windows += 1;
            cycle.downloaded += page.downloaded;
            cycle.refreshed += page.refreshed;
            request.before = page.next_before;
            let settled = windows >= RECENT_WINDOWS && page.downloaded == 0;
            if page.next_before.is_none() || settled {
                break;
            }
        }
        Ok(connection)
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
        cycle.backfill_pending = true;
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
        && matches!(
            error,
            sync::Error::Transport(error) | sync::Error::Message(_, error)
                if matches!(SyncFailure::from_imap(error), SyncFailure::Retry(_))
        )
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
        let cancelled = CancellationToken::new();
        cancelled.cancel();
        assert!(!dropped(
            sync::Error::Transport(imap::Error::Disconnected),
            &cancelled
        ));
    }
}
