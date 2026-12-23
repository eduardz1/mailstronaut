//! The deadline of the open message, and correcting it.
use super::Workspace;
use gpui::assets::IconName as AssetIcon;
use gpui::component::{
    ActiveTheme as _, Icon, IconName, Sizable as _, StyledExt as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    date_picker::{DatePicker, DatePickerState, DateTime},
    label::Label,
    notification::{Notification, NotificationDelivery},
    time_field::TimePrecision,
    tooltip::Tooltip,
};
use gpui::{
    AppContext as _, Context, InteractiveElement as _, IntoElement, ParentElement as _, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _,
};
use mailstronaut_core::store::analysis::CorrectDeadline;

impl Workspace {
    /// What the message wants, in one line, with what can be done about it beside it. The
    /// reasons quote untrusted mail, so they are plain text and only ever a quotation.
    pub(super) fn attention(&self, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let row = self.selected.as_ref()?;
        let rows = self.list.read(cx).delegate();
        let note = crate::mail_priority::note(
            self.opened_analysis.as_ref(),
            self.corrected_deadline.as_ref(),
            crate::mailbox::dates::mailbox_today(&rows.time_zone),
        )?;
        let dated = self.corrected_deadline.is_some()
            || self
                .opened_analysis
                .as_ref()
                .is_some_and(|analysis| !analysis.deadlines.is_empty());
        let message = row.id;
        let reasons = SharedString::from(note.reasons.join("\n"));
        Some(
            div()
                .flex_none()
                .mx_6()
                .mt_3()
                .pl_3()
                .pr_1()
                .py_1()
                .flex()
                .items_center()
                .gap_2()
                .rounded(cx.theme().radius)
                .bg(cx.theme().muted)
                .child(
                    Icon::new(if dated {
                        AssetIcon::AlarmClock
                    } else {
                        AssetIcon::CircleAlert
                    })
                    .small()
                    .flex_none()
                    .text_color(cx.theme().warning),
                )
                .child(
                    div()
                        .id("attention")
                        .role(Role::Note)
                        .aria_label(format!("{}. {reasons}", note.headline))
                        .flex_1()
                        .min_w_0()
                        .child(Label::new(note.headline).truncate().text_sm().font_medium())
                        .tooltip(move |window, cx| Tooltip::new(reasons.clone()).build(window, cx)),
                )
                .child(
                    self.remind_menu(
                        Button::new("attention-remind")
                            .ghost()
                            .small()
                            .label("Remind me"),
                        cx,
                    ),
                )
                .when(dated, |view| {
                    view.child(
                        Button::new("correct-deadline")
                            .ghost()
                            .small()
                            .label("Change date")
                            .accessibility_label("Correct deadline")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.correct_deadline(window, cx);
                            })),
                    )
                })
                .child(
                    Button::new("dismiss-attention")
                        .ghost()
                        .small()
                        .icon(IconName::Close)
                        .accessibility_label("Does not need attention")
                        .tooltip("Does not need attention")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.dismiss_priority(message, window, cx);
                        })),
                ),
        )
    }

    fn correct_deadline(&self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(row), Some(store)) = (&self.selected, self.handle()) else {
            return;
        };
        let value = self
            .corrected_deadline
            .as_ref()
            .map(|saved| (saved.date, saved.time))
            .or_else(|| {
                let analysis = self.opened_analysis.as_ref()?;
                crate::mail_priority::shown_deadline(analysis).map(|shown| (shown.date, shown.time))
            });
        let Some((date, time)) = value else {
            return;
        };
        let zone = self.corrected_deadline.as_ref().map_or_else(
            || self.list.read(cx).delegate().time_zone.clone(),
            |saved| saved.zone.clone(),
        );
        let Ok(zone) = zone.parse::<chrono_tz::Tz>() else {
            return;
        };
        let picker = cx.new(|cx| {
            let picker = DatePickerState::new(window, cx);
            if time.is_some() {
                picker
                    .time_precision(TimePrecision::Minute)
                    .date_format("%Y-%m-%d %H:%M")
            } else {
                picker.date_format("%Y-%m-%d")
            }
        });
        if let Some(local) =
            crate::civil::date_time(date.and_time(time.unwrap_or(chrono::NaiveTime::MIN)))
        {
            picker.update(cx, |picker, cx| picker.set_date_time(local, window, cx));
        }

        let (generation, revision) = (self.reading_generation, self.declaration.revision());
        let (account, message) = (row.account.clone(), row.id);
        let workspace = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let (picker, workspace, store, account) = (
                picker.clone(),
                workspace.clone(),
                store.clone(),
                account.clone(),
            );
            let description = if time.is_some() {
                format!("Choose the due date and time in {zone}.")
            } else {
                format!("The deadline includes the whole selected day in {zone}.")
            };
            dialog
                .confirm()
                .title("Correct deadline")
                .description(description)
                .child(
                    DatePicker::new(&picker)
                        .placeholder("Choose a date")
                        .accessibility_label("Date"),
                )
                .ok_text("Save deadline")
                .on_ok(move |_, window, cx| {
                    let DateTime::Single(Some(local)) = picker.read(cx).date_time() else {
                        return false;
                    };
                    let Some(local) = crate::civil::naive(local) else {
                        return false;
                    };
                    let edit = CorrectDeadline {
                        account: account.clone(),
                        message,
                        date: local.date(),
                        time: time.map(|_| local.time()),
                        zone,
                    };
                    if edit.resolve().is_none() {
                        window.push_notification(
                            Notification::error(
                                "Choose an unambiguous date and time in this timezone.",
                            )
                            .delivery(NotificationDelivery::InApp),
                            cx,
                        );
                        return false;
                    }
                    _ = workspace.update(cx, |workspace, cx| {
                        if generation == workspace.reading_generation
                            && revision == workspace.declaration.revision()
                        {
                            workspace.save_deadline(store.clone(), edit, window, cx);
                        }
                    });
                    true
                })
        });
    }

    fn save_deadline(
        &self,
        store: mailstronaut_core::worker::Handle,
        edit: CorrectDeadline,
        window: &Window,
        cx: &Context<Self>,
    ) {
        let (generation, revision) = (self.reading_generation, self.declaration.revision());
        let job = self
            .runtime
            .spawn(async move { store.correct_deadline(edit).await });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            _ = this.update_in(cx, |this, window, cx| {
                match result {
                    Ok(Ok(corrected)) => {
                        if generation == this.reading_generation
                            && revision == this.declaration.revision()
                        {
                            this.corrected_deadline = Some(corrected);
                        }
                        this.refresh_rows(window, cx);
                    }
                    _ => window.push_notification(
                        Notification::error("Unable to save the deadline.")
                            .delivery(NotificationDelivery::InApp),
                        cx,
                    ),
                }
                cx.notify();
            });
        })
        .detach();
    }
}
