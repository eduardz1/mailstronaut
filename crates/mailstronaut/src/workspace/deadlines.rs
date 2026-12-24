//! The deadline of the open message, and correcting it.
use super::Workspace;
use crate::countdown::Nearness;
use gpui::assets::IconName as AssetIcon;
use gpui::component::{
    ActiveTheme as _, Icon, IconName, Sizable as _, StyledExt as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    date_picker::{DatePicker, DatePickerState, DateTime},
    label::Label,
    time_field::TimePrecision,
    tooltip::Tooltip,
};
use gpui::{
    AppContext as _, Context, InteractiveElement as _, IntoElement, ParentElement as _, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use mailstronaut_core::store::analysis::CorrectDeadline;

impl Workspace {
    /// What the message wants, in one line, with what can be done about it beside it. The
    /// reasons quote untrusted mail, so they are plain text and only ever a quotation.
    pub(super) fn attention(&self, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let row = self.open.row.as_ref()?;
        let rows = self.list.read(cx).delegate();
        let today = crate::mailbox::dates::mailbox_today(&rows.time_zone);
        let note = crate::mail_priority::note(
            self.open.analysis.as_ref(),
            self.open.corrected.as_ref(),
            today,
        )?;
        let dated = self.open.corrected.is_some()
            || self
                .open
                .analysis
                .as_ref()
                .is_some_and(|analysis| !analysis.deadlines.is_empty());
        let day = self
            .open
            .corrected
            .as_ref()
            .map(|saved| saved.date)
            .or_else(|| {
                crate::mail_priority::shown_deadline(self.open.analysis.as_ref()?)
                    .filter(|shown| shown.ends_at.is_some())
                    .map(|shown| shown.date)
            });
        let warning = |icon| {
            let icon = Icon::new(icon).small();
            icon.text_color(cx.theme().warning).into_any_element()
        };
        let mark = match day {
            Some(day) => Nearness::of(day, today)
                .ring(px(14.), cx)
                .into_any_element(),
            None if dated => warning(AssetIcon::AlarmClock),
            None => warning(AssetIcon::CircleAlert),
        };
        let message = row.id;
        let reasons = SharedString::from(note.reasons.join("\n"));
        Some(super::reader::notice(
            mark,
            div()
                .id("attention")
                .role(Role::Note)
                .aria_label(format!("{}. {reasons}", note.headline))
                .child(Label::new(note.headline).text_sm().font_medium())
                .tooltip(move |window, cx| Tooltip::new(reasons.clone()).build(window, cx)),
            div()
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
                            .label("Edit date")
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
                        .icon(IconName::Check)
                        .label("Done")
                        .accessibility_label("Does not need attention")
                        .tooltip("Does not need attention")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.dismiss_priority(message, window, cx);
                        })),
                ),
            cx,
        ))
    }

    fn correct_deadline(&self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(row), Some(store)) = (&self.open.row, self.handle()) else {
            return;
        };
        let value = self
            .open
            .corrected
            .as_ref()
            .map(|saved| (saved.date, saved.time))
            .or_else(|| {
                let analysis = self.open.analysis.as_ref()?;
                crate::mail_priority::shown_deadline(analysis).map(|shown| (shown.date, shown.time))
            });
        let Some((date, time)) = value else {
            return;
        };
        let zone = self.open.corrected.as_ref().map_or_else(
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

        let (generation, revision) = (self.open.generation, self.declaration.revision());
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
                        crate::notices::complain(
                            "Choose an unambiguous date and time in this timezone.",
                            window,
                            cx,
                        );
                        return false;
                    }
                    _ = workspace.update(cx, |workspace, cx| {
                        if generation == workspace.open.generation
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
        let (generation, revision) = (self.open.generation, self.declaration.revision());
        let job = self
            .runtime
            .spawn(async move { store.correct_deadline(edit).await });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            _ = this.update_in(cx, |this, window, cx| {
                match result {
                    Ok(Ok(corrected)) => {
                        if generation == this.open.generation
                            && revision == this.declaration.revision()
                        {
                            this.open.corrected = Some(corrected);
                        }
                        this.refresh_rows(window, cx);
                    }
                    _ => crate::notices::complain("Unable to save the deadline.", window, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }
}
