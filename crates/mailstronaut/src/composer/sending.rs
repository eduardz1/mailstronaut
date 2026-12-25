//! Sending, and what became of a message sent.

use crate::account_actions::Sent;
use gpui::{Context, SharedString, Window};
use mailstronaut_core::{
    store::outbox::Summary,
    worker::{self},
};
use mailstronaut_mail::{compose, smtp::Outcome};
use tokio_util::sync::CancellationToken;

use super::{Activity, Composer, Event, draft::joined};

const INTERRUPTED: &str = "Sending was interrupted. Check the outbox.";

pub fn outcome_text(result: &Result<Outcome, String>) -> String {
    match result {
        Ok(Outcome::Accepted) => "Message sent.".into(),
        Ok(Outcome::DeliveryUnknown) => {
            "Delivery unknown. Check Sent before deciding whether to send again.".into()
        }
        Ok(Outcome::AuthenticationRequired) => {
            "The server refused the sign-in. Update the account's credentials in Settings, then retry from the outbox.".into()
        }
        Ok(Outcome::TlsFailed) => {
            "The server's certificate could not be verified, so nothing was sent.".into()
        }
        Ok(Outcome::CapabilityUnavailable) => {
            "The server lacks a required security or message capability, so nothing was sent.".into()
        }
        Ok(Outcome::CancelledBeforeSubmission) => {
            "Cancelled before anything was sent. The draft was restored.".into()
        }
        Ok(Outcome::Unreachable) => {
            "Could not reach the mail server, so nothing was sent. Retry it from the outbox.".into()
        }
        Ok(Outcome::Rejected { temporary: true }) => {
            "The server temporarily rejected this message. Retry it from the outbox.".into()
        }
        Ok(Outcome::Rejected { temporary: false }) => {
            "The server rejected this message. Edit it as a new draft from the outbox.".into()
        }
        Err(error) => error.clone(),
    }
}

/// Says that a message was sent, and to whom.
fn sent_to(recipients: &str) -> String {
    let people = mailstronaut_core::people::listed(recipients);
    let Some(first) = people.first() else {
        return "Message sent.".into();
    };
    let name = first
        .split('<')
        .next()
        .unwrap_or(first)
        .trim()
        .trim_matches('"');
    let name = if name.is_empty() {
        first.trim_matches(['<', '>', ' '])
    } else {
        name
    };
    match people.len() - 1 {
        0 => format!("Sent to {name}."),
        1 => format!("Sent to {name} and one other."),
        others => format!("Sent to {name} and {others} others."),
    }
}

impl Composer {
    pub(super) fn send(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.busy() || self.activity == Activity::Leaving {
            return;
        }
        let Some(draft) = self.draft.clone() else {
            return;
        };
        if let Err(error) = draft.content.validate() {
            self.error = Some(match error {
                compose::Error::TooLarge => {
                    "Not sent: this text is too long. Send it as an attached file instead.".into()
                }
                compose::Error::Invalid => {
                    format!("Not sent: {error}. Check the recipients.").into()
                }
            });
            cx.notify();
            return;
        }
        let (Some(store), Some(account)) = (self.store.clone(), self.account(&draft.account))
        else {
            self.error = Some("This draft's account is not enabled.".into());
            cx.notify();
            return;
        };
        self.autosave.cancel();
        self.activity = Activity::SendingDraft;
        self.error = None;
        self.status = "Sending…".into();
        self.sender.clone_from(&account.id);
        self.send_cancel = CancellationToken::new();
        let declaration = self.declaration.clone();
        let (access, cancel) = (self.access.clone(), self.send_cancel.clone());
        let sends = access.sends.clone();
        let sent = SharedString::from(sent_to(&draft.content.to));
        let job = sends
            .track_future(async move { access.send_draft(&store, &account, draft, &cancel).await });
        let job = self.runtime.spawn(job);
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            _ = this.update_in(cx, |this, window, cx| {
                if declaration.is_cancelled() {
                    let outcome = match result {
                        Ok(Sent::Queued(outcome)) => outcome,
                        Ok(Sent::NotQueued(error)) => Err(error),
                        Err(_) => Err(INTERRUPTED.into()),
                    };
                    this.report_late(&outcome, sent, cx);
                    return;
                }
                this.activity = Activity::Idle;
                match result {
                    Ok(Sent::NotQueued(error)) => {
                        this.status = "Draft kept.".into();
                        this.error = Some(error.into());
                    }
                    Ok(Sent::Queued(outcome)) => {
                        this.saved_revision = this.draft.as_ref().map_or(0, |draft| draft.revision);
                        if matches!(outcome, Ok(Outcome::Accepted)) {
                            this.leave(sent.clone(), window, cx);
                            this.status = "".into();
                            cx.emit(Event::Closed(sent));
                        } else {
                            this.close_editor(window, cx);
                            this.report(&outcome, cx);
                        }
                    }
                    Err(_) => {
                        this.error = Some(INTERRUPTED.into());
                    }
                }
                this.refresh_lists(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Say how it ended after a new configuration took the place of the one it began with.
    fn report_late(
        &mut self,
        outcome: &Result<Outcome, String>,
        sent: SharedString,
        cx: &mut Context<Self>,
    ) {
        if matches!(outcome, Ok(Outcome::Accepted)) {
            cx.emit(Event::Sent(sent));
        } else {
            self.report(outcome, cx);
        }
        self.refresh_lists(cx);
        cx.notify();
    }

    fn report(&mut self, outcome: &Result<Outcome, String>, cx: &mut Context<Self>) {
        let text: SharedString = outcome_text(outcome).into();
        self.status = "".into();
        if matches!(outcome, Ok(Outcome::Accepted)) {
            cx.emit(Event::Closed(text));
        } else {
            self.error = Some(text.clone());
            cx.emit(Event::NotSent(text));
        }
    }

    pub(super) fn submit(&mut self, entry: &Summary, retry: Option<bool>, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        let (Some(store), Some(account)) = (self.store.clone(), self.account(&entry.account))
        else {
            self.error = Some("This message's account is not enabled.".into());
            cx.notify();
            return;
        };
        self.activity = Activity::SubmittingQueued;
        self.error = None;
        self.status = "Sending…".into();
        self.sender.clone_from(&account.id);
        self.send_cancel = CancellationToken::new();
        let declaration = self.declaration.clone();
        let (access, cancel, id) = (
            self.access.clone(),
            self.send_cancel.clone(),
            entry.id.clone(),
        );
        let sends = access.sends.clone();
        let job = sends.track_future(async move {
            access
                .submit_queued(&store, &account, id, retry, &cancel)
                .await
        });
        let job = self.runtime.spawn(job);
        cx.spawn(async move |this, cx| {
            let result = job.await;
            _ = this.update(cx, |this, cx| {
                let outcome = result.unwrap_or_else(|_| Err(INTERRUPTED.into()));
                if declaration.is_cancelled() {
                    this.report_late(&outcome, "Message sent.".into(), cx);
                    return;
                }
                this.activity = Activity::Idle;
                this.report(&outcome, cx);
                this.refresh_lists(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn cancel_queued(&self, entry: &Summary, cx: &Context<Self>) {
        let Some(store) = self.store.clone() else {
            return;
        };
        let (account, id) = (entry.account.clone(), entry.id.clone());
        let job = self
            .runtime
            .spawn(async move { store.cancel_submission(account, id).await });
        self.after_store_change(job, "Queued message cancelled. Its draft was restored.", cx);
    }

    pub(super) fn after_store_change(
        &self,
        job: tokio::task::JoinHandle<Result<(), worker::Error>>,
        success: &'static str,
        cx: &Context<Self>,
    ) {
        let declaration = self.declaration.clone();
        cx.spawn(async move |this, cx| {
            let result = job.await;
            _ = this.update(cx, |this, cx| {
                if declaration.is_cancelled() {
                    return;
                }
                match joined(result, "The change was interrupted.") {
                    Ok(()) => this.status = success.into(),
                    Err(error) => this.error = Some(error.into()),
                }
                this.refresh_lists(cx);
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{Outcome, outcome_text, sent_to};

    #[test]
    fn only_acceptance_claims_delivery_and_unknown_never_suggests_a_blind_retry() {
        assert_eq!(outcome_text(&Ok(Outcome::Accepted)), "Message sent.");
        let unknown = outcome_text(&Ok(Outcome::DeliveryUnknown));
        assert!(unknown.contains("Check Sent"));
        assert!(!unknown.to_lowercase().contains("retry"));
        for refused in [
            Outcome::TlsFailed,
            Outcome::CapabilityUnavailable,
            Outcome::CancelledBeforeSubmission,
            Outcome::Unreachable,
        ] {
            assert!(outcome_text(&Ok(refused)) != "Message sent.");
        }
        assert_eq!(outcome_text(&Err("static".into())), "static");
    }

    #[test]
    fn it_is_said_to_whom_a_message_went() {
        assert_eq!(
            sent_to("Ada Rossi <ada@example.test>"),
            "Sent to Ada Rossi."
        );
        assert_eq!(sent_to("ada@example.test"), "Sent to ada@example.test.");
        assert_eq!(
            sent_to("\"Rossi, Ada\" <ada@example.test>, b@example.test"),
            "Sent to Rossi, Ada and one other."
        );
        assert_eq!(
            sent_to("a@example.test, b@example.test, c@example.test"),
            "Sent to a@example.test and 2 others."
        );
        assert_eq!(sent_to(""), "Message sent.");
    }
}
