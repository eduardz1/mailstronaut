//! Reading all older mail with the model, so that search finds it by what it is about. That can take
//! hours, so it is asked for, shown and can be stopped.

use gpui::component::{
    ActiveTheme as _, Sizable as _,
    alert::Alert,
    button::{Button, ButtonVariants as _},
    label::Label,
    progress::Progress as Bar,
    setting::SettingItem,
};
use gpui::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _, div,
    prelude::FluentBuilder as _, px,
};
use mailstronaut_core::store::semantic::Older;

use super::Workspace;
use crate::{
    mail_semantic::{Meaning, Progress, State},
    numbers::grouped,
};

impl Workspace {
    fn reading(&self) -> Option<Progress> {
        match self.meaning.as_ref().map(Meaning::state) {
            Some(State::Ready(progress)) => Some(progress),
            _ => None,
        }
    }

    fn want_older(&self, yes: bool, cx: &mut Context<Self>) {
        let (Some(meaning), Some(store)) = (self.meaning.clone(), self.handle()) else {
            return;
        };
        self.runtime.spawn(meaning.want_older(store, yes));
        cx.notify();
    }

    /// What of it is on the screen besides Settings. It is drawn again only when this changes.
    pub(super) fn reading_shown(&self) -> (bool, Option<u64>) {
        let reading = self.reading().unwrap_or_default();
        (reading.older == Older::Ask, reading.percent())
    }

    pub(super) fn older_mail_question(&self, cx: &Context<Self>) -> impl IntoElement {
        let asked = self.reading().filter(|reading| reading.older == Older::Ask);
        div().when_some(asked, |view, reading| {
            let waiting = reading.waiting;
            let takes = reading.takes(waiting);
            view.p_2()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_end()
                .gap_2()
                .child(
                    Alert::info(
                        "read-older-mail",
                        format!(
                            "Mailstronaut would have to read your {} older messages once. That takes {takes} in the background, on up to two cores of the processor, and nothing leaves this computer. Search by words works either way. You can start this later in Settings.",
                            grouped(waiting)
                        ),
                    )
                    .title("Search can also find mail by what it is about")
                    .text_color(cx.theme().foreground)
                    .w_0()
                    .min_w(px(260.))
                    .flex_1(),
                )
                .child(
                    Button::new("read-older")
                        .outline()
                        .label("Read older mail")
                        .on_click(cx.listener(|this, _, _, cx| this.want_older(true, cx))),
                )
                .child(
                    Button::new("leave-older")
                        .ghost()
                        .label("Not now")
                        .on_click(cx.listener(|this, _, _, cx| this.want_older(false, cx))),
                )
        })
    }

    /// How far it is, below everything.
    pub(super) fn reading_line(&self, cx: &Context<Self>) -> Option<gpui::Div> {
        let reading = self.reading()?;
        let percent = reading.percent()?;
        let left = reading.takes(reading.queued);
        let label = format!("Reading older mail for search · {percent}% · {left} left");
        #[expect(
            clippy::cast_precision_loss,
            reason = "It is a whole number up to 100."
        )]
        let value = percent as f32;
        Some(
            div()
                .flex()
                .items_center()
                .gap_2()
                .min_w_0()
                .child(Label::new(label.clone()).min_w_0().truncate())
                .child(
                    Bar::new("reading-progress")
                        .w(px(120.))
                        .accessibility_label(label)
                        .value(value),
                )
                .child(
                    Button::new("pause-reading")
                        .ghost()
                        .xsmall()
                        .icon(gpui::component::IconName::Pause)
                        .accessibility_label("Pause reading older mail")
                        .tooltip("Pause reading older mail. You can go on in Settings.")
                        .on_click(cx.listener(|this, _, _, cx| this.want_older(false, cx))),
                ),
        )
    }

    /// The same choice in Settings, as long as there is something to choose.
    pub(super) fn older_mail_setting(&self, cx: &Context<Self>) -> Option<SettingItem> {
        let reading = self.reading()?;
        let (label, yes) = match reading.waiting {
            0 => (reading.percent()).map(|_| ("Pause reading older mail".to_owned(), false))?,
            waiting => (
                format!("Read older mail ({})", reading.takes(waiting)),
                true,
            ),
        };
        let workspace = cx.entity().downgrade();
        let item = SettingItem::render(move |_, _, _| {
            let workspace = workspace.clone();
            div().id("older-mail").child(
                Button::new("older-mail-choice")
                    .outline()
                    .small()
                    .label(label.clone())
                    .on_click(move |_, _, cx| {
                        _ = workspace.update(cx, |this, cx| this.want_older(yes, cx));
                    }),
            )
        });
        Some(item.keywords(["related", "search", "model", "older", "pause"]))
    }
}
