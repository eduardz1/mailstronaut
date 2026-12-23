//! The loop of each account: when it looks at the server, and how it is woken.

use std::{
    collections::{BTreeSet, HashMap},
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use mailstronaut_config::{Account, Config};
use mailstronaut_core::worker::Handle;
use mailstronaut_mail::imap::Wake;
use tokio::{
    runtime::Runtime,
    sync::{Notify, mpsc},
    task::JoinHandle,
};
use tokio_util::sync::CancellationToken;

use super::{Failure, Fetch, Help, Update};
use crate::account_actions::{Access, Report, SyncFailure};

const FIRST_RETRY: Duration = Duration::from_secs(15);
const MAX_RETRY: Duration = Duration::from_secs(300);
/// RFC 2177 allows 29 minutes. Common NAT timeouts are shorter, and renewing is how a
/// connection that died without closing, such as across a suspend, gets noticed.
const IDLE_RENEW: Duration = Duration::from_mins(9);
/// One delivery usually produces several notifications; one cycle covers them all.
const COALESCE: Duration = Duration::from_secs(1);
/// While a folder still has history to fetch, its account comes back this often instead of
/// at the polling interval, so the history moves steadily without waiting a whole poll.
const BACKFILL_PAUSE: Duration = Duration::from_secs(1);

/// How long until the next cycle: history continues quickly, everything else at the poll.
fn next_wait(poll: Duration, backfill_pending: bool, automatic: bool) -> Option<Duration> {
    if backfill_pending {
        Some(poll.min(BACKFILL_PAUSE))
    } else {
        automatic.then_some(poll)
    }
}

/// How to reach one account's loop.
pub struct Entry {
    pub wake: Arc<Notify>,
    extra: Arc<Mutex<BTreeSet<String>>>,
}

/// Dropping the engine stops every account loop.
pub struct Engine {
    pub accounts: HashMap<String, Entry>,
    cancel: CancellationToken,
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl Engine {
    pub fn start(
        runtime: &Runtime,
        access: &Access,
        store: &Handle,
        config: &Arc<Config>,
        cancel: CancellationToken,
    ) -> (Self, mpsc::Receiver<Update>) {
        let (updates, receiver) = mpsc::channel(16);
        let mut accounts = HashMap::new();
        for account in &config.accounts {
            let entry = Entry {
                wake: Arc::default(),
                extra: Arc::default(),
            };
            runtime.spawn(run(
                Loop {
                    access: access.clone(),
                    store: store.clone(),
                    config: config.clone(),
                    account: account.clone(),
                    wake: entry.wake.clone(),
                    extra: entry.extra.clone(),
                    updates: updates.clone(),
                },
                cancel.clone(),
            ));
            accounts.insert(account.id.clone(), entry);
        }
        (Self { accounts, cancel }, receiver)
    }

    /// Check every account now, including one stopped on refused credentials: a
    /// wake is an explicit request, normally after the user changed something.
    pub fn wake_all(&self) {
        for account in self.accounts.values() {
            account.wake.notify_one();
        }
    }

    /// Queue this folder and advance the next pass when automatic sync is active.
    pub fn include_folder(&self, account: &str, folder: String, automatic: bool) {
        if let Some(account) = self.accounts.get(account) {
            account
                .extra
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(folder);
            if automatic {
                account.wake.notify_one();
            }
        }
    }
}

struct Loop {
    access: Access,
    store: Handle,
    config: Arc<Config>,
    account: Account,
    wake: Arc<Notify>,
    extra: Arc<Mutex<BTreeSet<String>>>,
    updates: mpsc::Sender<Update>,
}

/// Tell the window about saved mail, and about history together with a way to stop fetching it.
fn reporter(work: &Loop, cycle: &CancellationToken) -> impl Fn(Report<'_>) + Sync {
    let (updates, account, cancel) = (work.updates.clone(), work.account.id.clone(), cycle.clone());
    move |report| {
        let update = match report {
            Report::Arrived => Update::Arrived,
            Report::History(folder, progress) => Update::Progress(
                account.clone(),
                Fetch {
                    folder: folder.to_owned(),
                    completed: progress.completed,
                    total: progress.total,
                    cancel: cancel.clone(),
                },
            ),
        };
        // A full channel drops this report; the end of the cycle covers it.
        _ = updates.try_send(update);
    }
}

async fn run(work: Loop, cancel: CancellationToken) {
    let poll = Duration::from_secs(u64::from(work.config.sync.poll_seconds));
    let automatic = work.config.sync.automatic;
    let mut wait = automatic.then_some(Duration::ZERO);
    let mut retry = FIRST_RETRY;
    let mut locked = false;
    let mut watcher: Option<JoinHandle<()>> = None;
    loop {
        tokio::select! {
            () = cancel.cancelled() => return,
            () = work.wake.notified() => {}
            () = tokio::time::sleep(wait.unwrap_or_default()), if wait.is_some() => {}
            () = work.access.keyring_opened(&cancel), if locked => {}
        }
        locked = false;
        let id = work.account.id.clone();
        if !crate::cancellable_send::send(&work.updates, Update::Started(id.clone()), &cancel).await
        {
            return;
        }
        let extra: Vec<_> =
            core::mem::take(&mut *work.extra.lock().unwrap_or_else(PoisonError::into_inner))
                .into_iter()
                .collect();
        let cycle = cancel.child_token();
        let emit = reporter(&work, &cycle);
        let result = work
            .access
            .sync_account(
                &work.store,
                &work.config,
                &work.account,
                &extra,
                &emit,
                &cycle,
            )
            .await;
        let report = match result {
            Ok(cycle) => {
                if cycle.folder_failure.is_some() {
                    wait = automatic.then_some(retry);
                    retry = next_retry(retry);
                } else {
                    retry = FIRST_RETRY;
                    wait = next_wait(poll, cycle.backfill_pending, automatic);
                }
                // Only after a good cycle: the credentials are known to work, and a
                // watcher stopped on refused ones comes back once they are fixed.
                if automatic && watcher.as_ref().is_none_or(JoinHandle::is_finished) {
                    watcher = Some(tokio::spawn(watch(
                        work.access.clone(),
                        work.account.clone(),
                        work.wake.clone(),
                        cancel.clone(),
                    )));
                }
                Update::Finished(id, Ok(cycle))
            }
            Err(SyncFailure::Retry(message)) => {
                wait = automatic.then_some(retry);
                retry = next_retry(retry);
                failed(id, message, wait, Help::Retry)
            }
            Err(SyncFailure::Locked(message)) => {
                wait = None;
                locked = automatic;
                failed(id, message, None, Help::Unlock)
            }
            Err(SyncFailure::SignIn(message)) => {
                wait = None;
                failed(id, message, None, Help::SignIn)
            }
            Err(SyncFailure::Stop(message)) => {
                wait = None;
                failed(id, message, None, Help::Retry)
            }
            Err(SyncFailure::Cancelled) => {
                // Avoid resuming on the fast backfill timer after cancellation.
                wait = automatic.then_some(poll);
                Update::Cancelled(id)
            }
        };
        if matches!(&report, Update::Cancelled(_) | Update::Finished(_, Err(_)))
            || matches!(&report, Update::Finished(_, Ok(cycle)) if cycle.backfill_pending)
        {
            work.extra
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .extend(extra);
        }
        if !crate::cancellable_send::send(&work.updates, report, &cancel).await {
            return;
        }
    }
}

const fn failed(
    account: String,
    message: String,
    retry_after: Option<Duration>,
    help: Help,
) -> Update {
    Update::Finished(
        account,
        Err(Failure {
            message,
            retry_after,
            help,
        }),
    )
}

/// Keep an IDLE connection open on the inbox, and reconnect it when it fails. A
/// reconnect may have missed anything, so it always asks for one cycle.
async fn watch(access: Access, account: Account, wake: Arc<Notify>, cancel: CancellationToken) {
    let mut retry = FIRST_RETRY;
    let mut reconnected = false;
    loop {
        let began = Instant::now();
        match watch_connection(&access, &account, &wake, reconnected, &cancel).await {
            Ok(()) => {
                // No IDLE on this server: polling is the whole story, and this task
                // stays parked so that the account loop does not start another.
                cancel.cancelled().await;
                return;
            }
            // The account's loop starts another one after its next good cycle.
            Err(
                SyncFailure::Locked(_)
                | SyncFailure::SignIn(_)
                | SyncFailure::Stop(_)
                | SyncFailure::Cancelled,
            ) => return,
            Err(SyncFailure::Retry(_)) => {}
        }
        if began.elapsed() >= MAX_RETRY {
            retry = FIRST_RETRY;
        }
        tokio::select! {
            () = cancel.cancelled() => return,
            () = tokio::time::sleep(retry) => {}
        }
        retry = next_retry(retry);
        reconnected = true;
    }
}

/// Returns `Ok` only when the server does not offer IDLE.
async fn watch_connection(
    access: &Access,
    account: &Account,
    wake: &Notify,
    reconnected: bool,
    cancel: &CancellationToken,
) -> Result<(), SyncFailure> {
    let inbox = account.inbox();
    let mut connection = access.connect_watcher(account, cancel).await?;
    if !connection.supports("IDLE") {
        return Ok(());
    }
    if reconnected {
        wake.notify_one();
    }
    let mut last = None;
    loop {
        let position = connection
            .examine(inbox, cancel)
            .await
            .map_err(SyncFailure::from_imap)?;
        // A change between two IDLE periods produces no notification, but it does
        // move the folder's position. The first look has nothing to compare with.
        if last.is_some_and(|last| last != position) {
            wake.notify_one();
        }
        last = Some(position);
        match connection
            .idle(IDLE_RENEW, cancel)
            .await
            .map_err(SyncFailure::from_imap)?
        {
            Wake::Renew => {}
            Wake::Changed => {
                cancel
                    .run_until_cancelled(tokio::time::sleep(COALESCE))
                    .await;
                wake.notify_one();
                // The folder is expected to differ now: this change has been reported.
                last = None;
            }
        }
    }
}

fn next_retry(current: Duration) -> Duration {
    (current * 2).min(MAX_RETRY)
}

#[cfg(test)]
mod tests {
    use super::{BACKFILL_PAUSE, FIRST_RETRY, MAX_RETRY, next_retry, next_wait};
    use core::time::Duration;

    #[test]
    fn history_continues_quickly_and_everything_else_waits_for_the_poll() {
        let poll = Duration::from_secs(300);
        assert_eq!(next_wait(poll, true, true), Some(BACKFILL_PAUSE));
        assert_eq!(next_wait(poll, false, true), Some(poll));
        // A poll shorter than the pause is never lengthened.
        assert_eq!(
            next_wait(Duration::from_millis(200), true, true),
            Some(Duration::from_millis(200))
        );
    }

    #[test]
    fn a_manual_pass_continues_its_history_without_scheduling_a_poll() {
        let poll = Duration::from_secs(300);
        assert_eq!(next_wait(poll, true, false), Some(BACKFILL_PAUSE));
        assert_eq!(next_wait(poll, false, false), None);
    }

    #[test]
    fn retries_back_off_to_the_five_minute_ceiling() {
        let mut delay = FIRST_RETRY;
        let mut steps = Vec::new();
        for _ in 0..6 {
            steps.push(delay.as_secs());
            delay = next_retry(delay);
        }
        assert_eq!(steps, [15, 30, 60, 120, 240, 300]);
        assert_eq!(next_retry(MAX_RETRY), MAX_RETRY);
    }
}
