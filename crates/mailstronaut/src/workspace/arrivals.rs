//! What something outside the window asked to open.

use gpui::{Context, Window};
use mailstronaut_core::{
    mailto::Mailto,
    store::browse::{PageRequest, Scope},
};

use super::Workspace;
use crate::{mailbox::Row, notices::say};

/// Something explicitly opened from outside the window, waiting until it can be shown.
#[derive(Clone)]
pub enum PendingOpen {
    /// A new-mail notification was activated.
    Mail(crate::mail_notify::Opened),
    /// A reminder notification was activated.
    Reminder(mailstronaut_core::store::reminders::Reminder),
    /// Another application, such as a browser, opened a mail link.
    Compose(Mailto),
    /// An assistant left a draft.
    Draft(crate::assistant::Prepared),
}

impl Workspace {
    /// Show what was asked for, once the configuration and the store are ready.
    pub(crate) fn open_pending(
        &mut self,
        target: PendingOpen,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.loading_config || self.declaration.active().is_none() || self.handle().is_none() {
            self.pending_open = Some(target);
            return;
        }
        window.activate_window();
        match target {
            PendingOpen::Compose(link) => self.compose_link(link, None, window, cx),
            PendingOpen::Draft(draft) => self.show_prepared(draft, window, cx),
            PendingOpen::Mail(click) => {
                if !self.accounts.contains(&click.account) {
                    return;
                }
                match click.message {
                    Some(mail) => {
                        let message = (click.account, mail.id);
                        self.open_original(async move { Some(message) }, window, cx);
                    }
                    None => self.go_to(Scope::Inbox, window, cx),
                }
            }
            PendingOpen::Reminder(record) => {
                let Some(handle) = self.handle() else {
                    return;
                };
                let accounts = self.accounts.clone();
                let current = async move {
                    let current = crate::reminders::resolve_original(handle, accounts, record);
                    let record = current.await.ok()??;
                    Some((record.account, record.message))
                };
                self.open_original(current, window, cx);
            }
        }
    }

    /// Open a message, given by its account and number, that need not be in the list. This is
    /// an explicit open like any other.
    fn open_original(
        &self,
        message: impl Future<Output = Option<(String, i64)>> + Send + 'static,
        window: &Window,
        cx: &Context<Self>,
    ) {
        let Some(handle) = self.handle() else {
            return;
        };
        let revision = self.declaration.revision();
        let job = self.runtime.spawn(async move {
            let (account, id) = message.await?;
            for scope in [Scope::Inbox, Scope::Account(account.clone())] {
                let page = PageRequest {
                    hits: Some(vec![id]),
                    ..PageRequest::newest(vec![account.clone()], scope.clone())
                };
                if let Some(found) = handle.conversation_page(page).await.ok()?.pop() {
                    return Some((Row::from(found), Some(scope)));
                }
            }
            // On its way to another folder, or in one that is not kept in step. It is still here.
            let message = handle.message(account.clone(), id).await.ok()?;
            Some((Row::alone(account, id, &message.headers), None))
        });
        cx.spawn_in(window, async move |this, cx| {
            let found = job.await.ok().flatten();
            _ = this.update_in(cx, |this, window, cx| {
                if revision != this.declaration.revision() {
                    return;
                }
                let place = found.as_ref().and_then(|(_, place)| place.clone());
                let listed = place.is_some();
                this.go_to(place.unwrap_or_default(), window, cx);
                if let Some((row, _)) = found {
                    this.open(row.clone(), window, cx);
                    if listed && this.list.read(cx).delegate().place(&row).is_none() {
                        this.reach(row, window, cx);
                    }
                } else {
                    say("This message is no longer available.", window, cx);
                }
            });
        })
        .detach();
    }
}
