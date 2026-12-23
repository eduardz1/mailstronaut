//! What something outside the window asked to open.

use crate::mailbox::Row;
use gpui::{Context, Window};
use mailstronaut_core::{mailto::Mailto, store::browse::Scope};

use super::Workspace;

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
    /// Route a notification click after configuration and the store are ready.
    pub(crate) fn open_notification(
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
                    Some(mail) => self.open_new_mail(&click.account, &mail, window, cx),
                    None => self.go_to(Scope::Inbox, window, cx),
                }
            }
            PendingOpen::Reminder(record) => {
                let Some(handle) = self.handle() else {
                    return;
                };
                let revision = self.declaration.revision();
                let accounts = self.accounts.clone();
                let job = self.runtime.spawn(async move {
                    crate::reminders::resolve_original(handle, accounts, record).await
                });
                cx.spawn_in(window, async move |this, cx| {
                    let result = job.await;
                    _ = this.update_in(cx, |this, window, cx| {
                        if revision != this.declaration.revision() {
                            return;
                        }
                        if let Ok(Ok(Some(record))) = result {
                            this.open_reminder(&record, window, cx);
                        } else {
                            this.status = "This reminder changed or is unavailable.".into();
                            cx.notify();
                        }
                    });
                })
                .detach();
            }
        }
    }

    /// A click on a new-mail notification opens the message it announced, like any explicit open.
    fn open_new_mail(
        &mut self,
        account: &str,
        mail: &mailstronaut_core::store::analysis::NewMail,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.go_to(Scope::Inbox, window, cx);
        self.open(
            Row {
                account: account.to_owned(),
                id: mail.id,
                conversation: None,
                sender: mail.sender.clone(),
                address: None,
                recipients: None,
                subject: mail.subject.clone(),
                preview: String::new(),
                unread: 0,
                messages: 1,
                received_at: mail.received_at,
                seen: false,
                starred: false,
                files: false,
                expires_at: None,
            },
            window,
            cx,
        );
    }

    /// A reminder names one exact original; opening it is an explicit open like any other.
    fn open_reminder(
        &mut self,
        record: &mailstronaut_core::store::reminders::Reminder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.go_to(Scope::Inbox, window, cx);
        self.open(
            Row {
                account: record.account.clone(),
                id: record.message,
                conversation: None,
                sender: record.account.clone(),
                address: None,
                recipients: None,
                subject: record.title.clone(),
                preview: String::new(),
                unread: 0,
                messages: 1,
                received_at: record.due_at,
                seen: false,
                starred: false,
                files: false,
                expires_at: None,
            },
            window,
            cx,
        );
    }
}
