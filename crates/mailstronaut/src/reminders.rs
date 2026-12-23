//! Remind me: scheduling, desktop delivery and the in-app list of reminders.
//!
//! The store owns durable state and every transition. This loop only wakes at the
//! earliest due instant. A muted or missing notification service leaves the reminder
//! visible here, so a reminder is never silently lost to the desktop.

mod service;

pub mod desktop;

use std::sync::Arc;

use gpui::base::StyledExt as _;
use gpui::component::{
    ActiveTheme as _, Disableable as _, WindowExt as _,
    alert::Alert,
    button::{Button, ButtonVariants as _},
    date_picker::{DatePicker, DatePickerState, DateTime},
    description_list::DescriptionList,
    empty::{Empty, EmptyDescription, EmptyHeader, EmptyTitle},
    label::Label,
    notification::{Notification, NotificationDelivery},
    time_field::TimePrecision,
};
use gpui::{
    AppContext as _, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window, div, prelude::FluentBuilder as _,
};
use mailstronaut_config::Config;
use mailstronaut_core::{
    reminders::{self, When},
    store::reminders::{Reminder, Schedule, State},
    worker::Handle,
};
use tokio::{runtime::Runtime, sync::Notify};
use tokio_util::sync::CancellationToken;

use service::{Service, Snapshot, Update, now};

pub enum Event {
    Open(Reminder),
    Changed,
}

/// Application-owned reminder state. Unlike the picker, this entity is not tied
/// to a native window and can retain the scheduler across view replacement.
pub struct Session {
    runtime: Arc<Runtime>,
    lifetime: CancellationToken,
    service: Option<Service>,
    generation: u64,
    wake: Arc<Notify>,
    records: Vec<Reminder>,
    status: SharedString,
    error: Option<SharedString>,
}

/// Changes and explicit opens emitted by the retained reminder session.
pub enum SessionEvent {
    /// The displayed reminder state changed.
    Changed,
    /// The user explicitly opened a reminder.
    Open(Reminder),
    /// The scheduler encountered a redacted error.
    Error(String),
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
            records: Vec::new(),
            status: "".into(),
            error: None,
        }
    }

    pub(crate) fn configure(
        &mut self,
        config: &Arc<Config>,
        store: Option<Handle>,
        cx: &mut Context<Self>,
    ) {
        self.service = None;
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        self.records.clear();
        self.status = "".into();
        self.error = None;
        cx.emit(SessionEvent::Changed);
        cx.notify();
        let Some(store) = store else {
            return;
        };
        let service = Service::start(
            self.runtime.handle(),
            store,
            config.clone(),
            self.wake.clone(),
            &self.lifetime,
        );
        let mut state = service.state.clone();
        let events = service.events.clone();
        self.service = Some(service);
        cx.spawn(async move |this, cx| {
            let mut watching_state = true;
            loop {
                let update = tokio::select! {
                    changed = state.changed(), if watching_state => {
                        if changed.is_err() { watching_state = false; continue; }
                        let snapshot = state.borrow_and_update().clone();
                        match snapshot {
                            Some(Snapshot(records, status)) => Update::Snapshot(records, status),
                            None => continue,
                        }
                    }
                    event = events.recv() => match event {
                        Ok(event) => event,
                        Err(_) => break,
                    }
                };
                let applied = this.update(cx, |this, cx| {
                    if generation != this.generation {
                        return;
                    }
                    match update {
                        Update::Snapshot(records, status) => {
                            this.records = records;
                            this.status = status.into();
                            cx.emit(SessionEvent::Changed);
                            cx.notify();
                        }
                        Update::Open(record) => cx.emit(SessionEvent::Open(record)),
                        Update::Error(error) => {
                            this.error = Some(error.clone().into());
                            cx.emit(SessionEvent::Error(error));
                            cx.notify();
                        }
                    }
                });
                if applied.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    #[cfg(test)]
    pub(crate) fn wake(&self) {
        self.wake.notify_one();
    }

    #[cfg(test)]
    pub(crate) fn has_message(&self, message: i64) -> bool {
        self.records.iter().any(|record| record.message == message)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.lifetime.cancel();
    }
}

pub struct Reminders {
    runtime: Arc<Runtime>,
    lifetime: CancellationToken,
    session: Entity<Session>,
    _session_events: Subscription,
    config: Option<Arc<Config>>,
    store: Option<Handle>,
    zone: String,
    records: Vec<Reminder>,
    status: SharedString,
    error: Option<SharedString>,
    picker: Entity<DatePickerState>,
}

impl EventEmitter<Event> for Reminders {}

impl Drop for Reminders {
    fn drop(&mut self) {
        self.lifetime.cancel();
    }
}

impl Reminders {
    pub fn new(
        runtime: Arc<Runtime>,
        lifetime: CancellationToken,
        session: Entity<Session>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let picker = cx.new(|cx| {
            DatePickerState::new(window, cx)
                .time_precision(TimePrecision::Minute)
                .date_format("%Y-%m-%d %H:%M")
        });
        let session_events = cx.subscribe(&session, |this, session, event, cx| match event {
            SessionEvent::Changed => {
                let session = session.read(cx);
                this.records.clone_from(&session.records);
                this.status.clone_from(&session.status);
                cx.emit(Event::Changed);
                cx.notify();
            }
            SessionEvent::Open(record) => cx.emit(Event::Open(record.clone())),
            SessionEvent::Error(error) => {
                this.error = Some(error.clone().into());
                cx.emit(Event::Changed);
                cx.notify();
            }
        });
        let records = session.read(cx).records.clone();
        let status = session.read(cx).status.clone();
        let error = session.read(cx).error.clone();
        Self {
            runtime,
            session,
            _session_events: session_events,
            lifetime,
            config: None,
            store: None,
            zone: "UTC".into(),
            records,
            status,
            error,
            picker,
        }
    }

    pub fn configure(
        &mut self,
        config: &Arc<Config>,
        store: Option<Handle>,
        zone: String,
        cx: &mut Context<Self>,
    ) {
        self.config = Some(config.clone());
        self.store.clone_from(&store);
        self.zone = zone;
        self.session
            .update(cx, |session, cx| session.configure(config, store, cx));
    }

    /// Reminders the user has not dealt with yet, for the sidebar badge.
    pub fn overdue(&self) -> usize {
        let now = now();
        self.records
            .iter()
            .filter(|record| {
                record.due_at <= now && matches!(record.state, State::Pending | State::Delivered)
            })
            .count()
    }

    pub fn is_scheduled(&self, account: &str, message: i64) -> bool {
        self.records.iter().any(|record| {
            record.account == account
                && record.message == message
                && matches!(record.state, State::Pending | State::Delivering)
        })
    }

    /// Schedule or reschedule one exact original, from a preset the user chose.
    pub fn schedule(
        &mut self,
        account: String,
        message: i64,
        when: &When,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let (Some(store), Some(config)) = (self.store.clone(), self.config.clone()) else {
            return false;
        };
        let zone = self.zone.clone();
        let at = reminders::resolve(
            now(),
            &zone,
            when,
            &config.reminders.morning,
            &config.reminders.evening,
        );
        let due_at = match at {
            Ok(at) => at,
            Err(error) => {
                let error = SharedString::from(error.to_string());
                self.error = Some(error.clone());
                window.push_notification(
                    Notification::error(error).delivery(NotificationDelivery::InApp),
                    cx,
                );
                cx.emit(Event::Changed);
                cx.notify();
                return false;
            }
        };
        let job = self.runtime.spawn(async move {
            let expected = store
                .reminder_for(account.clone(), message)
                .await?
                .map(|record| record.generation);
            store
                .schedule_reminder(Schedule {
                    account,
                    message,
                    due_at,
                    time_zone: zone,
                    now: now(),
                    expected,
                })
                .await
        });
        let wake = self.session.read(cx).wake.clone();
        let label = reminders::display(due_at, &self.zone).unwrap_or_default();
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            _ = this.update_in(cx, |this, _, cx| {
                match result {
                    Ok(Ok(_)) => {
                        this.error = None;
                        this.session.update(cx, |session, _| session.error = None);
                        this.status = format!("Reminder set for {label}.").into();
                        wake.notify_one();
                    }
                    Ok(Err(error)) => this.error = Some(error.to_string().into()),
                    Err(_) => this.error = Some("Setting the reminder was interrupted.".into()),
                }
                cx.emit(Event::Changed);
                cx.notify();
            });
        })
        .detach();
        true
    }

    /// Ask for an exact local time; the persistent picker survives dialog rebuilds.
    pub fn ask_custom(
        &self,
        account: String,
        message: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (this, picker) = (cx.entity().downgrade(), self.picker.clone());
        let zone = self.zone.clone();
        // Each opening starts with this original's future reminder, or tomorrow's
        // configured morning. Never reuse a previous original's picker value.
        if let Some(config) = &self.config {
            let now = now();
            let at = self
                .records
                .iter()
                .find(|record| record.account == account && record.message == message)
                .filter(|record| record.due_at > now)
                .map(|record| record.due_at)
                .or_else(|| {
                    reminders::resolve(
                        now,
                        &zone,
                        &When::Tomorrow,
                        &config.reminders.morning,
                        &config.reminders.evening,
                    )
                    .ok()
                });
            if let (Some(at), Ok(zone)) = (
                at.and_then(|at| chrono::DateTime::from_timestamp(at, 0)),
                zone.parse::<chrono_tz::Tz>(),
            ) && let Some(local) = crate::civil::date_time(at.with_timezone(&zone).naive_local())
            {
                picker.update(cx, |picker, cx| {
                    picker.set_date_time(local, window, cx);
                });
            }
        }
        window.open_alert_dialog(cx, move |alert, _, _| {
            let (this, picker2, account) = (this.clone(), picker.clone(), account.clone());
            alert
                .confirm()
                .title("Remind me at")
                .description(format!("Times are in {zone}."))
                .child(DatePicker::new(&picker).placeholder("Choose a date and time"))
                .ok_text("Set reminder")
                .on_ok(move |_, window, cx| {
                    let value = picker2.read(cx).date_time();
                    let DateTime::Single(Some(local)) = value else {
                        return false;
                    };
                    let Some(local) = crate::civil::naive(local) else {
                        return false;
                    };
                    this.update(cx, |this, cx| {
                        this.schedule(account.clone(), message, &When::Custom(local), window, cx)
                    })
                    .unwrap_or(false)
                })
        });
    }

    fn change(&self, record: &Reminder, retry: bool, window: &Window, cx: &Context<Self>) {
        let Some(store) = self.store.clone() else {
            return;
        };
        let (account, id, generation) =
            (record.account.clone(), record.id.clone(), record.generation);
        let job = self
            .runtime
            .spawn(async move { store.edit_reminder(account, id, generation, retry).await });
        let wake = self.session.read(cx).wake.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            _ = this.update(cx, |this, cx| {
                if !matches!(result, Ok(Ok(()))) {
                    this.error = Some("This reminder changed. Try again.".into());
                }
                wake.notify_one();
                cx.notify();
            });
        })
        .detach();
    }

    /// The list may be a moment behind the store: only open what is still current.
    fn open_current(&self, record: Reminder, window: &Window, cx: &Context<Self>) {
        let (Some(store), Some(config)) = (self.store.clone(), self.config.clone()) else {
            return;
        };
        let accounts: Vec<_> = config.accounts.iter().map(|item| item.id.clone()).collect();
        let job = self
            .runtime
            .spawn(async move { resolve_original(store, accounts, record).await });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            _ = this.update(cx, |this, cx| {
                if let Ok(Ok(Some(record))) = result {
                    cx.emit(Event::Open(record));
                } else {
                    this.error = Some("This reminder changed. Try again.".into());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn row(
        index: usize,
        record: &Reminder,
        columns: usize,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let state = match record.state {
            State::Pending if record.due_at <= now() => "Overdue",
            State::Pending | State::Delivering => "Scheduled",
            State::Delivered => "Notified",
            State::Failed => "Notification failed",
            State::Cancelled => "Cancelled",
            State::Unavailable => "Original unavailable",
        };
        let (open, cancel, retry) = (record.clone(), record.clone(), record.clone());
        let reschedule = record.clone();
        div()
            .flex()
            .flex_col()
            .gap_1()
            .p_3()
            .rounded_md()
            .border_1()
            .border_color(cx.theme().border)
            .child(Label::new(record.title.clone()).truncate())
            .child(
                Label::new(format!("{state} · {}", record.account))
                    .text_xs()
                    .text_color(muted),
            )
            .child(Self::details(record, columns))
            .when(!record.available, |view| {
                view.child(
                    Label::new("The original message is no longer available.")
                        .text_xs()
                        .text_color(muted),
                )
            })
            .child(
                div()
                    .flex()
                    .gap_1()
                    .child(
                        Button::new(("open-reminder", index))
                            .ghost()
                            .label("Open")
                            .disabled(!record.available)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_current(open.clone(), window, cx);
                            })),
                    )
                    .child(
                        Button::new(("reschedule-reminder", index))
                            .ghost()
                            .label("Reschedule")
                            .disabled(!record.available)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.ask_custom(
                                    reschedule.account.clone(),
                                    reschedule.message,
                                    window,
                                    cx,
                                );
                            })),
                    )
                    .when(record.state == State::Failed, |view| {
                        view.child(
                            Button::new(("retry-reminder", index))
                                .ghost()
                                .label("Retry")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.change(&retry, true, window, cx);
                                })),
                        )
                    })
                    .child(
                        Button::new(("cancel-reminder", index))
                            .ghost()
                            .label(if record.state == State::Delivered {
                                "Dismiss"
                            } else {
                                "Cancel"
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.change(&cancel, false, window, cx);
                            })),
                    ),
            )
    }

    fn details(record: &Reminder, columns: usize) -> DescriptionList {
        let utc = chrono::DateTime::from_timestamp(record.due_at, 0).map_or_else(
            || "Unavailable".into(),
            |at| at.format("%Y-%m-%d %H:%M UTC").to_string(),
        );
        DescriptionList::vertical()
            .columns(columns)
            .item(
                "Local time",
                reminders::display(record.due_at, &record.time_zone)
                    .unwrap_or_else(|_| "Unavailable".into()),
                1,
            )
            .item("Time zone", record.time_zone.clone(), 1)
            .item("UTC", utc, 1)
    }
}

impl Render for Reminders {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let columns = if window.viewport_size().width < gpui::px(1100.) {
            1
        } else {
            3
        };
        let visible: Vec<_> = self
            .records
            .iter()
            .filter(|record| record.state != State::Cancelled)
            .cloned()
            .collect();
        div()
            .id("reminder-list")
            .size_full()
            .overflow_y_scroll()
            .p_4()
            .flex()
            .flex_col()
            .gap_2()
            .child(div().text_lg().font_semibold().child("Reminders"))
            .when_some(self.error.clone(), |view, error| {
                view.child(Alert::error("reminder-error", error).on_close(cx.listener(
                    |this, _, _, cx| {
                        this.error = None;
                        cx.notify();
                    },
                )))
            })
            .when(!self.status.is_empty(), |view| {
                view.child(
                    Label::new(self.status.clone())
                        .text_sm()
                        .text_color(cx.theme().muted_foreground),
                )
            })
            .when(visible.is_empty(), |view| {
                view.child(
                    Empty::new().header(
                        EmptyHeader::new()
                            .title(EmptyTitle::new().child("No reminders"))
                            .description(
                                EmptyDescription::new()
                                    .child("Open a message and choose Remind me."),
                            ),
                    ),
                )
            })
            .children(
                visible
                    .iter()
                    .enumerate()
                    .map(|(index, record)| Self::row(index, record, columns, cx)),
            )
    }
}

/// Resolve a reminder against its current account and generation.
///
/// # Errors
/// Returns a redacted worker error if the store cannot be read.
pub async fn resolve_original(
    store: Handle,
    accounts: Vec<String>,
    record: Reminder,
) -> Result<Option<Reminder>, mailstronaut_core::worker::Error> {
    if !accounts.contains(&record.account) {
        return Ok(None);
    }
    let current = store.reminder_for(record.account, record.message).await?;
    Ok(
        current
            .filter(|current| current.id == record.id && current.generation == record.generation),
    )
}

#[cfg(test)]
mod portal_tests;

#[cfg(test)]
mod tests;
