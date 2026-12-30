//! Ends a subscription in the way the open message offers. Nobody is asked before the reader
//! agreed, and is told whom.

use gpui::component::{
    Disableable as _, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
};
use gpui::{Context, Styled as _, Window};
use mailstronaut_core::{mailto::Mailto, mime::unsubscribe::host};

use super::Workspace;
use crate::notices::{complain, say};

/// What was tried for the open message.
#[derive(Clone, Copy, Default, Eq, PartialEq)]
pub(super) enum Leaving {
    #[default]
    Not,
    Asking,
    Done,
    /// The one request failed. The other ways are left.
    Refused,
}

/// What pressing the button leads to.
#[derive(Clone, Debug, Eq, PartialEq)]
enum Way {
    Request(String),
    Message(String),
    Page(String),
}

impl Workspace {
    fn way_out(&self) -> Option<Way> {
        let ways = self.open.message.as_ref()?.unsubscribe.clone()?;
        let post = ways.post.filter(|_| self.open.leaving != Leaving::Refused);
        post.map(Way::Request)
            .or_else(|| ways.mail.map(Way::Message))
            .or_else(|| ways.page.map(Way::Page))
    }

    /// Not for spam: an answer tells its sender that somebody reads it.
    pub(super) fn unsubscribe_button(&self, cx: &Context<Self>) -> Option<Button> {
        if self.shows_junk() {
            return None;
        }
        self.way_out()?;
        let done = self.open.leaving == Leaving::Done;
        Some(
            Button::new("unsubscribe")
                .ghost()
                .xsmall()
                .flex_none()
                .label(if done { "Unsubscribed" } else { "Unsubscribe" })
                .tooltip("Get no more mail like this")
                .loading(self.open.leaving == Leaving::Asking)
                .disabled(done)
                .on_click(cx.listener(|this, _, window, cx| this.unsubscribe(window, cx))),
        )
    }

    fn unsubscribe(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = |address: &str| host(address).unwrap_or_default();
        let (title, about, agree, way) = match self.way_out() {
            Some(Way::Message(link)) => {
                let account = self.open.row.as_ref().map(|row| row.account.clone());
                if let Some(link) = Mailto::parse(&link) {
                    self.compose_link(link, account.as_deref(), window, cx);
                    say("Send this message to unsubscribe.", window, cx);
                }
                return;
            }
            // The title is also what a screen reader says first.
            Some(Way::Request(address)) => (
                format!("Unsubscribe at {}?", name(&address)),
                "It is told that you want no more mail like this.",
                "Unsubscribe",
                Way::Request(address),
            ),
            Some(Way::Page(address)) => (
                format!("Open {} to unsubscribe?", name(&address)),
                "The page opens in your browser.",
                "Open page",
                Way::Page(address),
            ),
            None => return,
        };
        let epoch = self.open.generation;
        let this = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let (this, way) = (this.clone(), way.clone());
            dialog
                .confirm()
                .title(title.clone())
                .description(about)
                .ok_text(agree)
                .on_ok(move |_, window, cx| {
                    _ = this.update(cx, |this, cx| match &way {
                        Way::Request(address) => this.ask_to_leave(epoch, address, window, cx),
                        Way::Page(address) => {
                            this.follow_link(epoch, address.clone(), window, cx);
                        }
                        Way::Message(_) => {}
                    });
                    true
                })
        });
    }

    fn ask_to_leave(&mut self, epoch: u64, address: &str, window: &Window, cx: &mut Context<Self>) {
        // The question can be answered after another message was opened.
        if epoch != self.open.generation || self.open.leaving == Leaving::Asking {
            return;
        }
        self.open.leaving = Leaving::Asking;
        let address = address.to_owned();
        let job = self
            .runtime
            .spawn(async move { mailstronaut_mail::unsubscribe::ask(&address).await });
        cx.spawn_in(window, async move |this, cx| {
            let agreed = job.await.unwrap_or(false);
            _ = this.update_in(cx, |this, window, cx| {
                let here = epoch == this.open.generation;
                if here {
                    this.open.leaving = if agreed {
                        Leaving::Done
                    } else {
                        Leaving::Refused
                    };
                }
                if agreed {
                    say("You are unsubscribed. It can take a few days.", window, cx);
                } else if here {
                    complain(
                        "That did not work. Press again to try another way.",
                        window,
                        cx,
                    );
                } else {
                    complain("Unable to unsubscribe.", window, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
