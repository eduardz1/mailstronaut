//! Writing: new messages, answers below a conversation, and links to write to someone.

use crate::mailbox::Row;
use gpui::component::{
    WindowExt as _,
    button::Button,
    notification::{Notification, NotificationDelivery},
};
use gpui::{App, Context, Window};
use mailstronaut_core::{mailto::Mailto, reply::Kind};

use super::{View, Workspace, say};

/// A message being answered below its conversation.
pub(super) struct Replying {
    row: Row,
    draft: String,
}

impl Workspace {
    /// A reply written below its conversation has left the screen, so its failure must not.
    pub(super) fn warn_not_sent(
        reason: gpui::SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let workspace = cx.entity().downgrade();
        window.push_notification(
            Notification::error(reason)
                .delivery(NotificationDelivery::InApp)
                .action(move |_, _, cx| {
                    let workspace = workspace.clone();
                    Button::new("open-outbox")
                        .label("Open outbox")
                        .on_click(cx.listener(move |notification, _, window, cx| {
                            _ = workspace.update(cx, Self::show_compose);
                            notification.dismiss(window, cx);
                        }))
                }),
            cx,
        );
    }

    pub(super) fn show_compose(&mut self, cx: &mut Context<Self>) {
        self.cancel_reader_requests();
        self.view = View::Compose;
        self.replying = None;
        self.composer
            .update(cx, |composer, cx| composer.set_inline(false, cx));
        self.read_gate.visibility(false);
        self.html_reader
            .update(cx, crate::html_reader::HtmlReader::hide);
        self.composer
            .update(cx, |composer, cx| composer.refresh_lists(cx));
        cx.notify();
    }

    pub(super) fn compose(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.accounts.is_empty() || !self.composer.read(cx).has_store() {
            self.status = "Add an account before composing a message.".into();
            cx.notify();
            return;
        }
        self.show_compose(cx);
        self.composer
            .update(cx, |composer, cx| composer.compose_new(window, cx));
    }

    /// Show a `mailto:` link as a new message. Nothing is sent until the reader does.
    pub(super) fn compose_link(
        &mut self,
        link: Mailto,
        account: Option<&str>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.accounts.is_empty() || !self.composer.read(cx).has_store() {
            self.status = "Add an account before composing a message.".into();
            cx.notify();
            return;
        }
        self.show_compose(cx);
        self.composer.update(cx, |composer, cx| {
            composer.compose_link(link, account, window, cx);
        });
    }

    /// Show what an assistant wrote, but not in the place of what the user is writing.
    pub(super) fn show_prepared(
        &mut self,
        draft: crate::assistant::Prepared,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.accounts.contains(&draft.account) {
            return;
        }
        let composer = self.composer.read(cx);
        if composer.busy() && draft.change.is_some() {
            say(
                "A message is being sent, so your assistant's change was not made.",
                window,
                cx,
            );
            return;
        }
        let writing = composer.is_writing(window, cx);
        // A change was asked for, so it is no surprise.
        if composer.busy() || writing && draft.change.is_none() {
            self.composer
                .update(cx, |composer, cx| composer.refresh_lists(cx));
            window.push_notification(
                Notification::info("Your assistant left a draft in Drafts & outbox."),
                cx,
            );
            return;
        }
        // An answer being written below its conversation stays there.
        if !self.answering(cx) || !self.composer.read(cx).holds(&draft.id) {
            self.show_compose(cx);
        }
        self.composer.update(cx, |composer, cx| {
            composer.open_changed(draft, window, cx);
        });
    }

    /// The message being answered here, while its conversation is open.
    pub(super) fn answering(&self, cx: &App) -> bool {
        self.replying.as_ref().is_some_and(|reply| {
            self.composer.read(cx).holds(&reply.draft)
                && self
                    .selected
                    .as_ref()
                    .is_some_and(|open| open.same_group(&reply.row))
        })
    }

    /// Put an answer aside. What was written stays a draft.
    pub(super) fn leave_reply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.replying = None;
        self.composer.update(cx, |composer, cx| {
            composer.flush(cx);
        });
        self.list.update(cx, |list, cx| list.focus(window, cx));
        cx.notify();
    }

    pub(super) fn continue_reply(
        &mut self,
        draft: String,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(row) = self.selected.clone() else {
            return;
        };
        let account = row.account.clone();
        self.replying = Some(Replying {
            row,
            draft: draft.clone(),
        });
        self.composer.update(cx, |composer, cx| {
            composer.set_inline(true, cx);
            composer.open_saved(account, draft, window, cx);
        });
        cx.notify();
    }

    pub(super) fn respond(&mut self, kind: Kind, window: &mut Window, cx: &mut Context<Self>) {
        if self.composer.read(cx).busy() {
            say(
                "Another message is still being sent. Answer after that.",
                window,
                cx,
            );
            return;
        }
        let (Some(row), Some(message), Some(config)) = (
            self.selected.as_ref(),
            self.opened_message.as_ref(),
            self.declaration.active(),
        ) else {
            return;
        };
        let Some(account) = config.accounts.iter().find(|item| item.id == row.account) else {
            return;
        };
        match mailstronaut_core::reply::prepare(account, &config.accounts, message, kind) {
            Ok(draft) => {
                let message = (kind == Kind::Forward).then(|| message.clone());
                let on_server = self
                    .opened_omitted
                    .as_ref()
                    .map_or(0, |omitted| omitted.attachments.len());
                self.replying = Some(Replying {
                    row: row.clone(),
                    draft: draft.id.clone(),
                });
                self.composer.update(cx, |composer, cx| {
                    composer.set_inline(true, cx);
                    match message {
                        Some(message) => {
                            composer.open_forward(draft, message, on_server, window, cx);
                        }
                        None => composer.open_prepared(draft, window, cx),
                    }
                });
                cx.notify();
            }
            Err(error) => {
                say(error.to_string(), window, cx);
            }
        }
    }
}
