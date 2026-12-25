//! What is known about reminders for as long as the application runs, with or without a window.

use std::sync::Arc;

use gpui::{Context, EventEmitter};
use mailstronaut_config::Config;
use mailstronaut_core::{store::reminders::Reminder, worker::Handle};
use tokio::{runtime::Runtime, sync::Notify};
use tokio_util::sync::CancellationToken;

use super::service::{Desktop, Service, Update};

pub struct Session {
    runtime: Arc<Runtime>,
    lifetime: CancellationToken,
    service: Option<Service>,
    generation: u64,
    wake: Arc<Notify>,
    desktop: Desktop,
    pub(super) records: Vec<Reminder>,
    /// Why the desktop did not show a notification.
    pub(super) status: String,
    pub(super) error: Option<String>,
}

pub enum SessionEvent {
    /// The displayed reminder state changed.
    Changed,
    /// The user explicitly opened a reminder.
    Open(Reminder),
}

impl EventEmitter<SessionEvent> for Session {}

impl Session {
    pub fn new(runtime: Arc<Runtime>) -> Self {
        Self {
            runtime,
            lifetime: CancellationToken::new(),
            service: None,
            generation: 0,
            wake: Arc::default(),
            desktop: Desktop::default(),
            records: Vec::new(),
            status: String::new(),
            error: None,
        }
    }

    pub fn configure(
        &mut self,
        config: &Arc<Config>,
        store: Option<Handle>,
        cx: &mut Context<Self>,
    ) {
        self.service = None;
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        self.records.clear();
        self.status.clear();
        self.fail(None, cx);
        let Some(store) = store else {
            return;
        };
        let (service, mut updates) = Service::start(
            self.runtime.handle(),
            store,
            config.clone(),
            self.wake.clone(),
            self.desktop.clone(),
            &self.lifetime,
        );
        self.service = Some(service);
        cx.spawn(async move |this, cx| {
            while let Some(update) = updates.recv().await {
                let applied = this.update(cx, |this, cx| {
                    if generation != this.generation {
                        return;
                    }
                    match update {
                        Update::Current(records, status) => {
                            this.records = records;
                            this.status = status;
                            cx.emit(SessionEvent::Changed);
                        }
                        Update::Open(record) => cx.emit(SessionEvent::Open(record)),
                        Update::Error(error) => this.fail(Some(error.into()), cx),
                    }
                });
                if applied.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Say what went wrong, or that nothing is wrong any more.
    pub(super) fn fail(&mut self, error: Option<String>, cx: &mut Context<Self>) {
        self.error = error;
        cx.emit(SessionEvent::Changed);
    }

    /// Look at the stored reminders again, after they were changed.
    pub fn wake(&self) {
        self.wake.notify_one();
    }

    #[cfg(test)]
    pub fn has_message(&self, message: i64) -> bool {
        self.records.iter().any(|record| record.message == message)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.lifetime.cancel();
    }
}
