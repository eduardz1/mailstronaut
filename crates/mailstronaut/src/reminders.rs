//! Remind me: scheduling, desktop delivery and the in-app list of reminders.
//!
//! The store owns state and every transition. This loop only wakes at the
//! earliest due instant. A muted or missing notification service leaves the reminder
//! visible here, so a reminder is never silently lost to the desktop.

mod service;
mod session;

pub mod desktop;

use std::sync::Arc;

use gpui::assets::IconName as AssetIcon;
use gpui::base::StyledExt as _;
use gpui::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, WindowExt as _,
    alert::Alert,
    button::{Button, ButtonVariants as _},
    date_picker::{DatePicker, DatePickerState, DateTime},
    empty::{Empty, EmptyDescription, EmptyHeader, EmptyMedia, EmptyMediaVariant, EmptyTitle},
    label::Label,
    tag::Tag,
    time_field::TimePrecision,
};
use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, Subscription, Window,
    div, prelude::FluentBuilder as _, px,
};
use mailstronaut_config::Config;
use mailstronaut_core::{
    reminders::{self, When},
    store::reminders::{Reminder, Schedule, State},
    worker::Handle,
};
use tokio::runtime::Runtime;

pub use session::{Session, SessionEvent};

pub enum Event {
    Open(Reminder),
    Changed,
}

/// The list of reminders, and setting one.
pub struct Reminders {
    runtime: Arc<Runtime>,
    session: Entity<Session>,
    _session_events: Subscription,
    config: Option<Arc<Config>>,
    store: Option<Handle>,
    zone: String,
    picker: Entity<DatePickerState>,
}

impl EventEmitter<Event> for Reminders {}

impl Reminders {
    pub fn new(
        runtime: Arc<Runtime>,
        session: Entity<Session>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let picker = cx.new(|cx| {
            DatePickerState::new(window, cx)
                .time_precision(TimePrecision::Minute)
                .date_format("%Y-%m-%d %H:%M")
        });
        let session_events = cx.subscribe(&session, |_, _, event, cx| {
            cx.emit(match event {
                SessionEvent::Changed => Event::Changed,
                SessionEvent::Open(record) => Event::Open(record.clone()),
            });
            cx.notify();
        });
        Self {
            runtime,
            session,
            _session_events: session_events,
            config: None,
            store: None,
            zone: "UTC".into(),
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
    pub fn overdue(&self, cx: &App) -> usize {
        let now = now();
        self.session
            .read(cx)
            .records
            .iter()
            .filter(|record| {
                record.due_at <= now && matches!(record.state, State::Pending | State::Delivered)
            })
            .count()
    }

    pub fn is_scheduled(&self, account: &str, message: i64, cx: &App) -> bool {
        self.session.read(cx).records.iter().any(|record| {
            record.account == account
                && record.message == message
                && matches!(record.state, State::Pending | State::Delivering)
        })
    }

    /// Schedule or reschedule one exact original, from a preset the user chose.
    pub fn schedule(
        &self,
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
                crate::notices::say(error.to_string(), window, cx);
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
        let session = self.session.clone();
        cx.spawn(async move |_, cx| {
            let error = match job.await {
                Ok(Ok(_)) => None,
                Ok(Err(error)) => Some(error.to_string()),
                Err(_) => Some("Setting the reminder was interrupted.".into()),
            };
            session.update(cx, |session, cx| {
                session.wake();
                session.fail(error, cx);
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
                .session
                .read(cx)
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
                .child(
                    DatePicker::new(&picker)
                        .placeholder("Choose a date and time")
                        .accessibility_label("Date and time"),
                )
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

    fn change(&self, record: &Reminder, retry: bool, cx: &Context<Self>) {
        let Some(store) = self.store.clone() else {
            return;
        };
        let (account, id, generation) =
            (record.account.clone(), record.id.clone(), record.generation);
        let job = self
            .runtime
            .spawn(async move { store.edit_reminder(account, id, generation, retry).await });
        let session = self.session.clone();
        cx.spawn(async move |_, cx| {
            let changed = matches!(job.await, Ok(Ok(())));
            session.update(cx, |session, cx| {
                session.wake();
                if !changed {
                    session.fail(Some("This reminder changed. Try again.".into()), cx);
                }
            });
        })
        .detach();
    }

    fn row(index: usize, record: &Reminder, cx: &Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let state = match record.state {
            State::Pending if record.due_at <= now() => Some("Overdue"),
            State::Pending | State::Delivering | State::Unavailable => None,
            State::Delivered => Some("Notified"),
            State::Failed => Some("Notification failed"),
            State::Cancelled => Some("Cancelled"),
        };
        let when = crate::mailbox::dates::date(record.due_at, &record.time_zone);
        div()
            .id(("reminder", index))
            .w_full()
            .max_w(px(760.))
            .mx_auto()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_3()
            .p_4()
            .rounded(cx.theme().radius_lg)
            .border_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .flex_1()
                    .min_w(px(220.))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(Label::new(record.title.clone()).font_medium().truncate())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .when_some(state, |view, state| {
                                view.child(
                                    Tag::custom(
                                        crate::look::attention(cx),
                                        cx.theme().foreground,
                                        gpui::transparent_black(),
                                    )
                                    .small()
                                    .rounded_full()
                                    .text_size(px(11.))
                                    .font_medium()
                                    .child(state),
                                )
                            })
                            .child(
                                Label::new(format!("{when} · {}", record.account))
                                    .min_w_0()
                                    .truncate()
                                    .text_sm()
                                    .text_color(muted),
                            ),
                    )
                    .when(!record.available, |view| {
                        view.child(
                            Label::new("The original message is no longer available.")
                                .text_sm()
                                .text_color(muted),
                        )
                    }),
            )
            .child(Self::commands(index, record, cx))
    }

    fn commands(index: usize, record: &Reminder, cx: &Context<Self>) -> impl IntoElement {
        let (open, cancel, retry) = (record.clone(), record.clone(), record.clone());
        let reschedule = record.clone();
        div()
            .flex()
            .gap_1()
            .child(
                Button::new(("open-reminder", index))
                    .outline()
                    .small()
                    .label("Open")
                    .disabled(!record.available)
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(Event::Open(open.clone()));
                    })),
            )
            .child(
                Button::new(("reschedule-reminder", index))
                    .ghost()
                    .small()
                    .label("Reschedule")
                    .disabled(!record.available)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.ask_custom(reschedule.account.clone(), reschedule.message, window, cx);
                    })),
            )
            .when(record.state == State::Failed, |view| {
                view.child(
                    Button::new(("retry-reminder", index))
                        .ghost()
                        .small()
                        .label("Retry")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.change(&retry, true, cx);
                        })),
                )
            })
            .child(
                Button::new(("cancel-reminder", index))
                    .ghost()
                    .small()
                    .label(if record.state == State::Delivered {
                        "Dismiss"
                    } else {
                        "Cancel"
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.change(&cancel, false, cx);
                    })),
            )
    }
}

impl Render for Reminders {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let session = self.session.read(cx);
        let (records, status) = (session.records.clone(), session.status.clone());
        div()
            .id("reminder-list")
            .size_full()
            .overflow_y_scroll()
            .p_6()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .w_full()
                    .max_w(px(760.))
                    .mx_auto()
                    .pb_1()
                    .text_size(px(22.))
                    .font_semibold()
                    .child("Reminders"),
            )
            .when_some(session.error.clone(), |view, error| {
                view.child(Alert::error("reminder-error", error).on_close(cx.listener(
                    |this, _, _, cx| {
                        this.session
                            .update(cx, |session, cx| session.fail(None, cx));
                    },
                )))
            })
            .when(!status.is_empty(), |view| {
                view.child(
                    Label::new(status)
                        .text_sm()
                        .text_color(cx.theme().muted_foreground),
                )
            })
            .when(records.is_empty(), |view| {
                view.child(
                    Empty::new().header(
                        EmptyHeader::new()
                            .media(
                                EmptyMedia::new()
                                    .with_variant(EmptyMediaVariant::Icon)
                                    .child(Icon::new(AssetIcon::AlarmClock)),
                            )
                            .title(EmptyTitle::new().child("No reminders"))
                            .description(
                                EmptyDescription::new()
                                    .child("Open a message and choose Remind me."),
                            ),
                    ),
                )
            })
            .children(
                records
                    .iter()
                    .enumerate()
                    .map(|(index, record)| Self::row(index, record, cx)),
            )
    }
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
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
