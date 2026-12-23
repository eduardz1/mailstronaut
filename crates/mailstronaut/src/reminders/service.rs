//! Waking when a reminder is due, with or without a window.

use super::desktop;

use mailstronaut_config::Config;
use mailstronaut_core::{
    reminders::{self, When},
    store::reminders::{Reminder, Schedule},
    worker::Handle,
};
use std::{
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::sync::{Notify, mpsc, watch};
use tokio_util::sync::CancellationToken;

/// A sleeping loop still rechecks this often, in case the clock or timezone moved.
pub(super) const MAX_SLEEP: Duration = Duration::from_secs(600);

pub(super) enum Update {
    Snapshot(Vec<Reminder>, String),
    Open(Reminder),
    Error(String),
}

/// The scheduler and its event relay do not depend on a GPUI window. The owner
/// must keep consuming open requests, including while no window is present.
pub(super) struct Service {
    cancel: CancellationToken,
    pub(super) state: watch::Receiver<Option<Snapshot>>,
    pub(super) events: async_channel::Receiver<Update>,
}

#[derive(Clone)]
pub(super) struct Snapshot(pub(super) Vec<Reminder>, pub(super) String);

impl Drop for Service {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl Service {
    pub(super) fn start(
        runtime: &tokio::runtime::Handle,
        store: Handle,
        config: Arc<Config>,
        wake: Arc<Notify>,
        parent: &CancellationToken,
    ) -> Self {
        let cancel = parent.child_token();
        let (updates, mut receiver) = mpsc::channel(8);
        let (state, state_receiver) = watch::channel(None);
        let (events, event_receiver) = async_channel::bounded(8);
        runtime.spawn(engine(store, config, wake, updates, cancel.clone()));
        let relay_cancel = cancel.clone();
        runtime.spawn(async move {
            loop {
                let update = tokio::select! {
                    () = relay_cancel.cancelled() => break,
                    update = receiver.recv() => match update {
                        Some(update) => update,
                        None => break,
                    },
                };
                match update {
                    Update::Snapshot(records, status) => {
                        state.send_replace(Some(Snapshot(records, status)));
                    }
                    event @ (Update::Error(_) | Update::Open(_)) => {
                        tokio::select! {
                            () = relay_cancel.cancelled() => break,
                            result = events.send(event) => if result.is_err() { break; },
                        }
                    }
                }
            }
        });
        Self {
            cancel,
            state: state_receiver,
            events: event_receiver,
        }
    }
}

pub(super) fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_secs()).ok())
        .unwrap_or_default()
}

/// How long to sleep before the next due reminder.
pub(super) fn sleep_for(next: Option<i64>, now: i64) -> Duration {
    next.map_or(MAX_SLEEP, |due| {
        Duration::from_secs(u64::try_from(due.saturating_sub(now)).unwrap_or(0).max(1))
            .min(MAX_SLEEP)
    })
}

/// Resolve and apply notification actions without requiring a window. Every
/// mutation uses the generation that the notification actually identified.
pub(super) async fn handle_action(
    store: &Handle,
    config: &Config,
    action: desktop::Action,
) -> Result<Option<Reminder>, &'static str> {
    let accounts = config
        .accounts
        .iter()
        .map(|account| account.id.clone())
        .collect();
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
                .edit_reminder(record.account, record.id, record.generation, false)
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
    updates: mpsc::Sender<Update>,
    cancel: CancellationToken,
) {
    let mut client = None;
    loop {
        let (records, status, next) = step(&store, &config, &mut client, &cancel).await;
        if !crate::cancellable_send::send(&updates, Update::Snapshot(records, status), &cancel)
            .await
        {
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
            () = tokio::time::sleep(sleep_for(next, now())) => {}
            action = action => {
                if let Some(action) = action {
                    let update = match handle_action(&store, &config, action).await {
                        Ok(Some(record)) => Some(Update::Open(record)),
                        Ok(None) => None,
                        Err(error) => Some(Update::Error(error.into())),
                    };
                    if let Some(update) = update && !crate::cancellable_send::send(&updates, update, &cancel).await { return; }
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
    let accounts: Vec<_> = config.accounts.iter().map(|item| item.id.clone()).collect();
    let mut status = String::new();
    let withdrawals = store
        .reminder_withdrawals(accounts.clone())
        .await
        .unwrap_or_default();
    let next = store.next_reminder(accounts.clone()).await.ok().flatten();
    let due = config.notifications.enabled && next.is_some_and(|at| at <= now());
    if (!withdrawals.is_empty() || due) && client.is_none() {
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
