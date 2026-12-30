//! The loop of each account: when it looks at the server, and how it is woken.

use std::{
    collections::HashMap,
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
use crate::account_actions::{Access, Report, Rounds, SyncFailure};

const FIRST_RETRY: Duration = Duration::from_secs(15);
const MAX_RETRY: Duration = Duration::from_secs(300);
/// RFC 2177 allows 29 minutes. Common NAT timeouts are shorter, and renewing is how a
/// connection that died without closing, such as across a suspend, gets noticed.
const IDLE_RENEW: Duration = Duration::from_mins(9);
/// One delivery usually produces several notifications; one cycle covers them all.
const COALESCE: Duration = Duration::from_secs(1);
/// While there is history to fetch or are changes to send, an account comes back this often
/// instead of at the polling interval, so that it moves on steadily.
const BACKFILL_PAUSE: Duration = Duration::from_secs(1);

/// How long until the next cycle: what is unfinished continues quickly, the rest at the poll.
fn next_wait(poll: Duration, unfinished: bool, automatic: bool) -> Option<Duration> {
    if unfinished {
        Some(poll.min(BACKFILL_PAUSE))
    } else {
        automatic.then_some(poll)
    }
}

/// How to reach one account's loop.
pub struct Entry {
    pub wake: Arc<Notify>,
    /// The folder that is on the screen. Every pass looks at it, like at the inbox.
    open: Open,
}

type Open = Arc<Mutex<Option<String>>>;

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
                open: Arc::default(),
            };
            runtime.spawn(run(
                Loop {
                    access: access.clone(),
                    store: store.clone(),
                    config: config.clone(),
                    account: account.clone(),
                    wake: entry.wake.clone(),
                    open: entry.open.clone(),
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

    /// Keep this folder up to date from now on, and no other. It is looked at now if `wake`.
    pub fn open_folder(&self, folder: Option<&(String, String)>, wake: bool) {
        for (id, entry) in &self.accounts {
            let name = folder.filter(|(account, _)| account == id);
            *entry.open.lock().unwrap_or_else(PoisonError::into_inner) =
                name.map(|(_, name)| name.clone());
            if wake && name.is_some() {
                entry.wake.notify_one();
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
    open: Open,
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
    let mut rounds = Rounds::default();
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
        rounds
            .open
            .clone_from(&work.open.lock().unwrap_or_else(PoisonError::into_inner));
        let cycle = cancel.child_token();
        let emit = reporter(&work, &cycle);
        let result = work
            .access
            .sync_account(
                &work.store,
                &work.config,
                &work.account,
                &mut rounds,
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
                    wait = next_wait(poll, cycle.unfinished, automatic);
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

/// Keep an IDLE connection open on the inbox, and reconnect it when it fails.
async fn watch(access: Access, account: Account, wake: Arc<Notify>, cancel: CancellationToken) {
    let mut retry = FIRST_RETRY;
    loop {
        let began = Instant::now();
        match watch_connection(&access, &account, &wake, &cancel).await {
            Ok(()) => {
                // No IDLE on this server: polling is the whole story, and this task
                // stays parked so that the account loop does not start another.
                cancel.cancelled().await;
                return;
            }
            // The account's loop starts another one after its next good cycle. It also tells of
            // a password that is not taken any more, and has to do so now.
            Err(SyncFailure::SignIn(_)) => {
                wake.notify_one();
                return;
            }
            Err(SyncFailure::Locked(_) | SyncFailure::Stop(_) | SyncFailure::Cancelled) => return,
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
    }
}

/// Returns `Ok` only when the server does not offer IDLE.
async fn watch_connection(
    access: &Access,
    account: &Account,
    wake: &Notify,
    cancel: &CancellationToken,
) -> Result<(), SyncFailure> {
    let inbox = account.inbox();
    let mut connection = access.connect_watcher(account, cancel).await?;
    if !connection.supports("IDLE") {
        return Ok(());
    }
    let mut last = None;
    loop {
        let position = connection
            .examine(inbox, cancel)
            .await
            .map_err(SyncFailure::from_imap)?;
        // The server tells of what happens after this look, and a cycle fetches what came
        // before it. Only a folder which is as it was at the last look needs none.
        if last != Some(position) {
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
                // A change of a flag does not show in the position.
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
