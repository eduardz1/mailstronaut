//! The meeting an open message is about, and the reader's answer to it.

use chrono::Utc;
use gpui::assets::IconName as AssetIcon;
use gpui::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Selectable as _, Sizable as _,
    StyledExt as _,
    button::{Button, ButtonGroup},
    group_box::{GroupBox, GroupBoxVariants as _},
    label::Label,
};
use gpui::{
    Context, IntoElement, ParentElement as _, Styled as _, Window, div, prelude::FluentBuilder as _,
};
use mailstronaut_config::Account;
use mailstronaut_core::{
    invitation::{Invitation, Purpose},
    mime::Projection,
    store::events::Later,
    worker::{Error, Handle},
};
use mailstronaut_mail::{
    compose::{Answer, Choice},
    smtp::Outcome,
};

use tokio_util::sync::CancellationToken;

use super::Workspace;
use crate::account_actions::Sent;
use crate::mailbox::Row;
use crate::notices::say;

const CHOICES: [(Choice, &str); 3] = [
    (Choice::Accepted, "Accept"),
    (Choice::Tentative, "Maybe"),
    (Choice::Declined, "Decline"),
];

/// An invitation in the open message.
pub(super) struct Meeting {
    /// Its place among the attachments.
    pub(super) attachment: usize,
    invitation: Invitation,
    /// The organiser, with the address if the message is from another one. The answer goes there.
    asks: Option<String>,
    /// What a later message says about it.
    later: Option<Later>,
    /// What was answered from here.
    answered: Option<Answer>,
    /// An answer on its way.
    sending: Option<Choice>,
}

impl Meeting {
    /// Look for one in a message, on a worker.
    pub(super) async fn of(
        store: &Handle,
        row: &Row,
        message: &Projection,
    ) -> Result<Option<Self>, Error> {
        let Some((attachment, invitation)) = Invitation::of(message) else {
            return Ok(None);
        };
        let account = row.account.clone();
        let later = store.later(account.clone(), row.id, invitation.clone());
        let later = later.await?;
        let answered = store.answered(account, invitation.event.clone()).await?;
        let asks = invitation.asker(message);
        Ok(Some(Self {
            attachment,
            invitation,
            asks,
            later,
            answered,
            sending: None,
        }))
    }

    /// What the reader has said, as far as known.
    fn choice(&self, account: &Account) -> Option<Choice> {
        self.sending
            .or_else(|| {
                let answer = self.answered.as_ref()?;
                (answer.sequence >= self.invitation.sequence).then_some(answer.choice)
            })
            .or_else(|| self.invitation.known(account))
    }

    /// Who asks whom, or what became of it.
    fn people(&self, own: bool) -> Option<String> {
        let asks = self.asks.as_deref();
        match self.invitation.purpose {
            Purpose::Answered => {
                let who = self.invitation.guests.first()?;
                Some(match who.choice {
                    Some(Choice::Accepted) => format!("{} will come", who.shown()),
                    Some(Choice::Tentative) => format!("{} may come", who.shown()),
                    Some(Choice::Declined) => format!("{} cannot come", who.shown()),
                    None => format!("{} has not decided", who.shown()),
                })
            }
            Purpose::Cancelled => Some(match asks {
                Some(asks) if !own => format!("Cancelled by {asks}"),
                _ => "Cancelled".into(),
            }),
            Purpose::Question | Purpose::Notice => {
                let organizer = self.invitation.organizer.as_ref();
                let others = self.invitation.guests.iter().filter(|guest| {
                    organizer.is_none_or(|organizer| organizer.address != guest.address)
                });
                let guests = match others.count() {
                    0 | 1 => String::new(),
                    guests => format!(", {guests} guests"),
                };
                Some(if own {
                    format!("From you{guests}")
                } else {
                    format!("From {}{guests}", asks?)
                })
            }
        }
    }
}

impl Workspace {
    /// The meeting itself above the words about it, with the ways to answer.
    pub(super) fn invitation(&self, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let meeting = self.open.meeting.as_ref()?;
        let account = self.open_account()?;
        let invitation = &meeting.invitation;
        let zone = self.list.read(cx).delegate().time_zone.parse().ok()?;
        let cancelled = invitation.purpose == Purpose::Cancelled;
        let own = invitation
            .organizer
            .as_ref()
            .is_some_and(|who| who.is(&account));
        let calendar = matches!(invitation.purpose, Purpose::Question | Purpose::Notice)
            && meeting.later.is_none();
        let asks = meeting.later.is_none() && invitation.asks(&account, Utc::now());
        let choice = meeting.choice(&account);
        // What was said about an earlier version does not count for this one.
        let changed = asks
            && choice.is_none()
            && meeting
                .answered
                .as_ref()
                .is_some_and(|answer| answer.sequence < invitation.sequence);
        let remark = match meeting.later {
            _ if cancelled => None,
            Some(Later::Cancelled) => Some("A later message cancels this."),
            Some(Later::Changed) => Some("A later message changes this."),
            None => changed.then_some("This has changed since you answered."),
        };
        let off = cancelled || meeting.later == Some(Later::Cancelled);
        let muted = cx.theme().muted_foreground;
        let line = |id: &'static str, icon: AssetIcon, text: String| {
            div()
                .flex()
                .items_start()
                .gap_2()
                .text_color(muted)
                .child(Icon::new(icon).small().flex_none().mt_0p5())
                .child(Label::new(text).id(id).text_sm().flex_1().min_w_0())
        };
        let people = meeting.people(own);
        let others = match invitation.others {
            0 => None,
            1 => Some("One more event is in the file.".to_owned()),
            others => Some(format!("{others} more events are in the file.")),
        };
        Some(
            div().flex_none().child(
                GroupBox::new().id("invitation").outline().child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            Label::new(invitation.title.clone())
                                .font_semibold()
                                .when(off, |title| title.line_through().text_color(muted)),
                        )
                        .child(line(
                            "when",
                            AssetIcon::Calendar,
                            invitation.when.text(zone),
                        ))
                        .children(
                            invitation
                                .repeats
                                .clone()
                                .map(|text| line("repeats", AssetIcon::Repeat, text)),
                        )
                        .children(
                            invitation
                                .place
                                .clone()
                                .map(|place| line("place", AssetIcon::MapPin, place)),
                        )
                        .children(people.map(|text| {
                            line("people", AssetIcon::User, text)
                                .when(cancelled, |line| line.text_color(cx.theme().danger))
                        }))
                        .children(others.map(|text| line("others", AssetIcon::Plus, text)))
                        .children(
                            remark.map(|text| {
                                Label::new(text).text_sm().text_color(cx.theme().warning)
                            }),
                        )
                        .when(asks || calendar, |view| {
                            view.child(
                                div()
                                    .pt_2()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_3()
                                    .when(asks, |view| view.child(self.choices(choice, cx)))
                                    .when(calendar, |view| {
                                        view.child(self.calendar_button(meeting.attachment, cx))
                                    }),
                            )
                        }),
                ),
            ),
        )
    }

    fn choices(&self, choice: Option<Choice>, cx: &Context<Self>) -> impl IntoElement + use<> {
        let sending = self
            .open
            .meeting
            .as_ref()
            .and_then(|meeting| meeting.sending)
            .is_some();
        ButtonGroup::new("answer-invitation")
            .outline()
            .small()
            .disabled(sending)
            .children(CHOICES.into_iter().map(|(offered, label)| {
                Button::new(label)
                    .label(label)
                    .selected(choice == Some(offered))
                    .when(choice == Some(offered), |button| {
                        button.icon(IconName::Check)
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.answer_invitation(offered, window, cx);
                    }))
            }))
    }

    fn calendar_button(&self, attachment: usize, cx: &Context<Self>) -> impl IntoElement + use<> {
        Button::new("add-to-calendar")
            .outline()
            .small()
            .icon(AssetIcon::CalendarPlus)
            .label("Open in calendar")
            .tooltip("Hand this event to the calendar program of your desktop")
            .disabled(self.preview_cancel.is_some())
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_attachment(attachment, false, window, cx);
            }))
    }

    /// The account the open message came to.
    fn open_account(&self) -> Option<Account> {
        let row = self.open.row.as_ref()?;
        let config = self.declaration.active()?;
        config.account(&row.account).cloned()
    }

    fn answer_invitation(&mut self, choice: Choice, window: &mut Window, cx: &mut Context<Self>) {
        let zone = self.list.read(cx).delegate().time_zone.parse();
        let (Some(account), Some(store), Some(message), Ok(zone), Some(meeting)) = (
            self.open_account(),
            self.handle(),
            self.open.message.clone(),
            zone,
            self.open.meeting.as_mut(),
        ) else {
            return;
        };
        let known = meeting.choice(&account) == Some(choice);
        if known || meeting.sending.is_some() {
            return;
        }
        let invitation = meeting.invitation.clone();
        let draft = match invitation.answer(&account, &message, choice, zone, Utc::now()) {
            Ok(draft) => draft,
            Err(error) => return say(error.to_string(), window, cx),
        };
        meeting.sending = Some(choice);
        cx.notify();
        let told = meeting.asks.clone().unwrap_or_default();
        let access = self.account_access.clone();
        // Like any message on its way, it outlasts a new configuration and the window.
        let job = self.account_access.sends.track_future(async move {
            let id = draft.id.clone();
            let cancel = CancellationToken::new();
            let sent = access.send_draft(&store, &account, draft, &cancel).await;
            if matches!(sent, Sent::NotQueued(_)) {
                // There is nothing in it to go on writing.
                _ = store.discard_draft(account.id.clone(), id).await;
            }
            let answered = store.answered(account.id, invitation.event).await;
            (sent, answered.ok().flatten())
        });
        let job = self.runtime.spawn(job);
        let generation = self.open.generation;
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            _ = this.update_in(cx, |this, window, cx| {
                let (notice, answered) = match result {
                    Ok((Sent::Queued(Ok(Outcome::Accepted)), answered)) => {
                        (format!("Your answer was sent to {told}."), answered)
                    }
                    Ok((Sent::Queued(outcome), answered)) => {
                        (crate::composer::sending::outcome_text(&outcome), answered)
                    }
                    Ok((Sent::NotQueued(error), answered)) => {
                        (format!("Not answered. {error}"), answered)
                    }
                    Err(_) => ("Answering was interrupted. Check the outbox.".into(), None),
                };
                say(notice, window, cx);
                this.composer
                    .update(cx, |composer, cx| composer.refresh_lists(cx));
                if this.open.generation == generation
                    && let Some(meeting) = &mut this.open.meeting
                {
                    meeting.sending = None;
                    meeting.answered = answered;
                }
                cx.notify();
            });
        })
        .detach();
    }
}
