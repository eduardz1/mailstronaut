//! One bounded sync loop per account. Automatic sync also maintains an IDLE
//! connection that wakes it as soon as the inbox changes.
//!
//! IDLE only says "look now": every change still goes through the ordinary cycle, and
//! polling still covers the other folders and any server that does not offer IDLE.
//!
//! Failures stay per account and cached mail stays readable. Refused credentials stop
//! that account's retries, so a wrong password cannot lock it at the server.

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

use crate::account_actions::{Access, Cycle, Report, SyncFailure};
use gpui::{Context, EventEmitter};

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
const NEW_MAIL_WITHIN_SECONDS: i64 = 3 * 24 * 3600;

/// Progress of one folder's history pass: `completed` of `total` messages reviewed.
/// `total` is None until the server reports how many messages the folder holds.
#[derive(Clone)]
pub struct Fetch {
    pub folder: String,
    pub completed: u32,
    pub total: Option<u32>,
    /// Cancels this exact cycle. Exposed only after queued server actions settle.
    pub cancel: CancellationToken,
}

#[derive(Clone)]
pub struct Failure {
    pub message: String,
    pub retry_after: Option<Duration>,
}

#[derive(Clone)]
pub enum Update {
    Started(String),
    Finished(String, Result<Cycle, Failure>),
    Cancelled(String),
    /// New mail was saved while the cycle continues.
    Arrived,
    /// Fetch progress for one folder of an account, while its cycle runs.
    Progress(String, Fetch),
}

/// Application-owned polling lifetime. Window views subscribe to updates, but
/// their destruction does not by itself stop the account loops.
pub struct Session {
    runtime: Arc<Runtime>,
    access: Access,
    lifetime: CancellationToken,
    engine: Option<Engine>,
    generation: u64,
    announcer: Option<Arc<crate::mail_notify::Announcer>>,
    announced_through: HashMap<String, i64>,
    announced_count: HashMap<String, u32>,
    config: Option<Arc<Config>>,
    store: Option<Handle>,
    window_active: bool,
    #[cfg(test)]
    observed_failure: bool,
}

/// A sync update delivered to a currently attached window.
pub enum Event {
    /// A change in sync progress or outcome.
    Sync(Update),
    /// The user explicitly activated a new-mail notification.
    Open(crate::mail_notify::Opened),
}
impl EventEmitter<Event> for Session {}

impl Session {
    /// Construct a retained sync owner without starting network activity.
    pub fn new(runtime: Arc<Runtime>) -> Self {
        Self {
            runtime,
            access: Access::default(),
            lifetime: CancellationToken::new(),
            engine: None,
            generation: 0,
            announcer: None,
            announced_through: HashMap::new(),
            announced_count: HashMap::new(),
            config: None,
            store: None,
            window_active: false,
            #[cfg(test)]
            observed_failure: false,
        }
    }

    /// Share the same credential access state with foreground account actions.
    pub fn access(&self) -> Access {
        self.access.clone()
    }

    /// Whether the active declaration asks the native app to continue after close.
    pub fn background_enabled(&self) -> bool {
        self.config
            .as_ref()
            .is_some_and(|config| config.background.enabled)
    }

    /// Replace the active account loops when the declaration changes.
    pub fn configure(&mut self, config: &Arc<Config>, store: Option<Handle>, cx: &Context<Self>) {
        self.engine = None;
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        self.config = Some(config.clone());
        self.store.clone_from(&store);
        if self.announcer.is_none() {
            let announcer = Arc::new(crate::mail_notify::Announcer::start(&self.runtime));
            announcer.set_window_active(self.window_active);
            let opened = announcer.opened.clone();
            self.announcer = Some(announcer);
            cx.spawn(async move |this, cx| {
                while let Ok(click) = opened.recv().await {
                    if this
                        .update(cx, |_, cx| cx.emit(Event::Open(click)))
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
        }
        let Some(store) = store else {
            return;
        };
        let (engine, mut updates) = Engine::start(
            &self.runtime,
            &self.access,
            &store,
            config,
            self.lifetime.child_token(),
        );
        self.engine = Some(engine);
        cx.spawn(async move |this, cx| {
            while let Some(update) = updates.recv().await {
                if this
                    .update(cx, |this, cx| {
                        if generation == this.generation {
                            #[cfg(test)]
                            {
                                this.observed_failure |=
                                    matches!(&update, Update::Finished(_, Err(_)));
                            }
                            if let Update::Finished(account, Ok(_)) = &update {
                                this.look_for_new_mail(account.clone(), cx);
                            }
                            cx.emit(Event::Sync(update));
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    fn automatic(&self) -> bool {
        self.config
            .as_ref()
            .is_some_and(|config| config.sync.automatic)
    }

    /// Wake automatic workers for application events.
    pub fn wake_all(&self) {
        if self.automatic() {
            self.sync_all();
        }
    }

    /// Explicitly request a pass even if automatic synchronization is off.
    pub fn sync_all(&self) {
        if let Some(engine) = &self.engine {
            engine.wake_all();
        }
    }

    /// Retry one account on explicit request without waking its siblings.
    pub fn retry(&self, id: &str) {
        if let Some(account) = self
            .engine
            .as_ref()
            .and_then(|engine| engine.accounts.get(id))
        {
            account.wake.notify_one();
        }
    }

    /// Include a requested folder in the next account pass.
    pub fn include_folder(&self, account: &str, folder: String) {
        if let Some(engine) = &self.engine {
            engine.include_folder(account, folder, self.automatic());
        }
    }

    /// Keep desktop notification visibility in sync with the active window.
    pub fn set_window_active(&mut self, active: bool) {
        self.window_active = active;
        if let Some(announcer) = &self.announcer {
            announcer.set_window_active(active);
        }
        if active && let Some(announcer) = &self.announcer {
            for (account, _) in self.announced_count.drain() {
                announcer.withdraw(&account);
            }
        }
    }

    /// The view can mark itself inactive when it is destroyed.
    pub fn announcer(&self) -> Option<Arc<crate::mail_notify::Announcer>> {
        self.announcer.clone()
    }

    fn look_for_new_mail(&self, account: String, cx: &Context<Self>) {
        let Some(store) = self.store.clone() else {
            return;
        };
        let after = self.announced_through.get(&account).copied();
        let since = chrono::Utc::now().timestamp() - NEW_MAIL_WITHIN_SECONDS;
        let asked = account.clone();
        let generation = self.generation;
        let job = self
            .runtime
            .spawn(async move { store.new_inbox_mail(asked, after, since, 100).await });
        cx.spawn(async move |this, cx| {
            let Ok(Ok((newest, mail))) = job.await else {
                return;
            };
            _ = this.update(cx, |this, _| {
                if generation != this.generation {
                    return;
                }
                this.announced_through.insert(account.clone(), newest);
                if this
                    .announcer
                    .as_ref()
                    .is_some_and(|item| !item.window_active())
                {
                    this.announce(&account, &mail);
                }
            });
        })
        .detach();
    }

    fn announce(&mut self, account: &str, mail: &[mailstronaut_core::store::analysis::NewMail]) {
        let (Some(config), Some(announcer)) = (&self.config, &self.announcer) else {
            return;
        };
        let Some(item) = config.accounts.iter().find(|item| item.id == account) else {
            return;
        };
        if mail.is_empty() || !config.notifications.enabled {
            return;
        }
        let count = self.announced_count.entry(account.to_owned()).or_default();
        *count = count.saturating_add(u32::try_from(mail.len()).unwrap_or(u32::MAX));
        let latest = config
            .notifications
            .show_preview
            .then(|| mail.first())
            .flatten();
        announcer.show(account, &item.display_name, *count, latest, mail.first());
    }

    #[cfg(test)]
    pub(crate) const fn observed_failure(&self) -> bool {
        self.observed_failure
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.lifetime.cancel();
    }
}

/// How long until the next cycle: history continues quickly, everything else at the poll.
fn next_wait(poll: Duration, backfill_pending: bool, automatic: bool) -> Option<Duration> {
    if backfill_pending {
        Some(poll.min(BACKFILL_PAUSE))
    } else {
        automatic.then_some(poll)
    }
}

struct Entry {
    wake: Arc<Notify>,
    extra: Arc<Mutex<BTreeSet<String>>>,
}

/// Dropping the engine stops every account loop.
pub struct Engine {
    accounts: HashMap<String, Entry>,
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
    fn include_folder(&self, account: &str, folder: String, automatic: bool) {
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
    let mut watcher: Option<JoinHandle<()>> = None;
    loop {
        tokio::select! {
            () = cancel.cancelled() => return,
            () = work.wake.notified() => {}
            () = tokio::time::sleep(wait.unwrap_or_default()), if wait.is_some() => {}
        }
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
                Update::Finished(
                    id,
                    Err(Failure {
                        message,
                        retry_after: wait,
                    }),
                )
            }
            Err(SyncFailure::Stop(message)) => {
                wait = None;
                Update::Finished(
                    id,
                    Err(Failure {
                        message,
                        retry_after: None,
                    }),
                )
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
            Err(SyncFailure::Stop(_) | SyncFailure::Cancelled) => return,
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
    let inbox = account.folders.inbox.as_deref().unwrap_or("INBOX");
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
