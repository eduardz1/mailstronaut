//! Waking when a reminder is due, with or without a window.

use super::{desktop, now};

use mailstronaut_config::Config;
use mailstronaut_core::{
    reminders::{self, When},
    store::reminders::{Reminder, Schedule, State},
    worker::Handle,
};
use std::{sync::Arc, time::Duration};
use tokio::sync::{Mutex, Notify, mpsc};
use tokio_util::sync::CancellationToken;

/// A sleeping loop still rechecks this often, in case the clock or timezone moved.
pub(super) const MAX_SLEEP: Duration = Duration::from_secs(600);
/// With a reminder to come it does so sooner, because a timer does not count the time that the
/// computer sleeps. This is also the pause after the desktop refused one.
pub(super) const PAUSE: Duration = Duration::from_secs(30);

pub(super) enum Update {
    /// Every reminder as it is now, and why the desktop did not show one.
    Current(Vec<Reminder>, String),
    /// The user opened a notification.
    Open(Reminder),
    Error(&'static str),
}

/// The connection that the desktop answers when somebody clicks a notification. It outlasts the
/// configuration that it was made for, as the notifications do.
pub(super) type Desktop = Arc<Mutex<Option<Arc<desktop::Client>>>>;

/// Reminders of one configuration, until this is dropped. The receiver must be read even
/// while there is no window: opening a notification is what makes one.
pub(super) struct Service(CancellationToken);

impl Drop for Service {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

impl Service {
    pub(super) fn start(
        runtime: &tokio::runtime::Handle,
        store: Handle,
        config: Arc<Config>,
        wake: Arc<Notify>,
        desktop: Desktop,
        parent: &CancellationToken,
    ) -> (Self, mpsc::Receiver<Update>) {
        let cancel = parent.child_token();
        let (updates, receiver) = mpsc::channel(8);
        runtime.spawn(engine(
            store,
            config,
            wake,
            desktop,
            updates,
            cancel.clone(),
        ));
        (Self(cancel), receiver)
    }
}

/// How long to sleep before the next due reminder.
pub(super) fn sleep_for(next: Option<i64>, now: i64) -> Duration {
    next.map_or(MAX_SLEEP, |due| {
        Duration::from_secs(u64::try_from(due.saturating_sub(now)).unwrap_or(0).max(1)).min(PAUSE)
    })
}

/// Resolve and apply notification actions without requiring a window. Every
/// mutation uses the generation that the notification actually identified.
pub(super) async fn handle_action(
    store: &Handle,
    config: &Config,
    action: desktop::Action,
) -> Result<Option<Reminder>, &'static str> {
    let accounts = config.account_ids();
    let Some(record) = store
        .reminder_action(accounts, action.notification, action.generation)
        .await
        .map_err(|_| "Unable to resolve the reminder action.")?
    else {
        return Ok(None);
    };
    match action.kind {
        desktop::Kind::Open => Ok(Some(record)),
        desktop::Kind::Dismiss => {
            store
                .cancel_reminder(record.account, record.id, record.generation)
                .await
                .map_err(|_| "This reminder changed. Try again.")?;
            Ok(None)
        }
        desktop::Kind::Again => {
            let current = now();
            let zone = crate::mailbox::dates::local_zone(config.time_zone.as_deref());
            let due_at = reminders::resolve(
                current,
                &zone,
                &When::Hour,
                &config.reminders.morning,
                &config.reminders.evening,
            )
            .map_err(|_| "Unable to reschedule the reminder.")?;
            store
                .schedule_reminder(Schedule {
                    account: record.account,
                    message: record.message,
                    due_at,
                    time_zone: zone,
                    now: current,
                    expected: Some(record.generation),
                })
                .await
                .map_err(|_| "This reminder changed. Try again.")?;
            Ok(None)
        }
    }
}

pub(super) async fn engine(
    store: Handle,
    config: Arc<Config>,
    wake: Arc<Notify>,
    desktop: Desktop,
    updates: mpsc::Sender<Update>,
    cancel: CancellationToken,
) {
    // The engine of the configuration before lets go of it when it ends.
    let mut client = desktop.lock().await;
    follow(&store, &config, &wake, &mut client, &updates, &cancel).await;
    drop(client);
}

async fn follow(
    store: &Handle,
    config: &Config,
    wake: &Notify,
    client: &mut Option<Arc<desktop::Client>>,
    updates: &mpsc::Sender<Update>,
    cancel: &CancellationToken,
) {
    loop {
        let (records, status, next) = step(store, config, client, cancel).await;
        // One that is due and may not be shown is not waited for.
        let hidden = !config.notifications.enabled && next.is_some_and(|at| at <= now());
        let pause = if status.is_empty() && !hidden {
            sleep_for(next, now())
        } else {
            PAUSE
        };
        if !crate::cancellable_send::send(updates, Update::Current(records, status), cancel).await {
            return;
        }
        let events = client
            .as_ref()
            .map(|client: &Arc<desktop::Client>| client.events.clone());
        let action = async {
            match events {
                Some(events) => events.recv().await.ok(),
                None => core::future::pending().await,
            }
        };
        tokio::select! {
            () = cancel.cancelled() => return,
            () = wake.notified() => {}
            () = tokio::time::sleep(pause) => {}
            action = action => {
                if let Some(action) = action {
                    let update = match handle_action(store, config, action).await {
                        Ok(Some(record)) => Some(Update::Open(record)),
                        Ok(None) => None,
                        Err(error) => Some(Update::Error(error)),
                    };
                    if let Some(update) = update && !crate::cancellable_send::send(updates, update, cancel).await { return; }
                }
            }
        }
    }
}

pub(super) async fn step(
    store: &Handle,
    config: &Config,
    client: &mut Option<Arc<desktop::Client>>,
    cancel: &CancellationToken,
) -> (Vec<Reminder>, String, Option<i64>) {
    if client.as_ref().is_some_and(|client| !client.healthy()) {
        *client = None;
    }
    let accounts: Vec<_> = config.account_ids();
    let mut status = String::new();
    let withdrawals = store
        .reminder_withdrawals(accounts.clone())
        .await
        .unwrap_or_default();
    let next = store.next_reminder(accounts.clone()).await.ok().flatten();
    let due = config.notifications.enabled && next.is_some_and(|at| at <= now());
    // One that is on the screen since the last start still has its buttons.
    let shown = config.notifications.enabled && client.is_none() && {
        let records = store.reminders(accounts.clone()).await.unwrap_or_default();
        records
            .iter()
            .any(|record| record.state == State::Delivered)
    };
    if (!withdrawals.is_empty() || due || shown) && client.is_none() {
        match desktop::bounded(desktop::Client::connect()).await {
            Ok(connected) => *client = Some(connected),
            Err(error) => error.clone_into(&mut status),
        }
    }
    if let Some(desktop) = client.as_ref() {
        for record in withdrawals {
            if cancel.is_cancelled() {
                break;
            }
            match desktop::bounded(desktop.withdraw(&record)).await {
                Ok(()) => {
                    _ = store.withdrew_reminder(record).await;
                }
                Err(error) => {
                    error.clone_into(&mut status);
                    break;
                }
            }
        }
        for _ in 0..if config.notifications.enabled { 4 } else { 0 } {
            if cancel.is_cancelled() {
                break;
            }
            let Ok(Some(attempt)) = store.claim_reminder(accounts.clone(), now()).await else {
                break;
            };
            let delivered = desktop::bounded(desktop.deliver(
                &attempt.reminder,
                store,
                config.notifications.show_preview,
            ))
            .await;
            let accepted = delivered.is_ok();
            if let Err(error) = delivered {
                error.clone_into(&mut status);
            }
            _ = store.finish_reminder(attempt, accepted, now()).await;
            if !accepted {
                break;
            }
        }
    }
    let records = store.reminders(accounts.clone()).await.unwrap_or_default();
    let next = store.next_reminder(accounts).await.ok().flatten();
    (records, status, next)
}
