//! Fetching mail older than what is kept here.

use gpui::component::{
    WindowExt as _,
    notification::{Notification, NotificationDelivery},
};
use gpui::{Context, Window};
use mailstronaut_config::Account;
use mailstronaut_core::store::browse::Scope;

use super::{View, Workspace};

impl Workspace {
    /// Where older mail for the current view would come from, leaving out folders already
    /// fetched back to their beginning.
    fn older_targets(&self) -> Vec<(Account, String, bool)> {
        let Some(config) = self.declaration.active() else {
            return Vec::new();
        };
        let inbox_of = |account: &Account| {
            let folder = account
                .folders
                .inbox
                .clone()
                .unwrap_or_else(|| "INBOX".into());
            (account.clone(), folder, true)
        };
        let targets: Vec<_> = match &self.scope {
            Scope::Inbox | Scope::Kept => config.accounts.iter().map(inbox_of).collect(),
            Scope::Account(id) => config
                .accounts
                .iter()
                .filter(|account| &account.id == id)
                .map(inbox_of)
                .collect(),
            Scope::Folder { account, folder } => config
                .accounts
                .iter()
                .filter(|item| &item.id == account)
                .filter_map(|item| {
                    let found = self.folders.iter().find(|row| &row.id == folder)?;
                    Some((item.clone(), found.name.clone(), found.inbox))
                })
                .collect(),
        };
        targets
            .into_iter()
            .filter(|(account, folder, _)| {
                !matches!(
                    self.older_reached
                        .get(&(account.id.clone(), folder.clone())),
                    Some(None)
                )
            })
            .collect()
    }

    pub(super) fn can_fetch_older(&self) -> bool {
        self.view == View::Inbox
            && self.query.trim().is_empty()
            && self.filter.is_empty()
            && self.handle().is_some()
            // Without a limit on history, older mail is already on its way by itself.
            && self
                .declaration
                .active()
                .is_some_and(|config| config.sync.initial_days.is_some())
            && !self.older_targets().is_empty()
    }

    pub(super) fn fetch_older(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(store) = self.handle() else {
            return;
        };
        if self.older_fetch.is_some() {
            return;
        }
        let revision = self.declaration.revision();
        self.older_fetch = Some(revision);
        let cancel = self.account_lifetime.child_token();
        let targets = self.older_targets();
        let reached = self.older_reached.clone();
        let access = self.account_access.clone();
        let job = self.runtime.spawn(async move {
            let mut progress = Vec::new();
            let mut downloaded = 0;
            for (account, folder, inbox) in targets {
                let key = (account.id.clone(), folder.clone());
                let resume = reached.get(&key).copied().flatten();
                match access
                    .fetch_older(&store, &account, &folder, inbox, resume, &cancel)
                    .await
                {
                    Ok(older) => {
                        downloaded += older.downloaded;
                        progress.push((key, older.resume));
                    }
                    Err(error) => return (progress, downloaded, Some(error)),
                }
            }
            (progress, downloaded, None)
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            _ = this.update_in(cx, |this, window, cx| {
                if this.older_fetch != Some(revision) {
                    return;
                }
                this.older_fetch = None;
                let notice = match result {
                    Ok((progress, downloaded, failure)) => {
                        this.older_reached.extend(progress);
                        this.wake_cache_indexes();
                        failure.unwrap_or_else(|| match downloaded {
                            0 => "There is no older mail on the server.".to_owned(),
                            1 => "Fetched 1 older message.".to_owned(),
                            count => format!("Fetched {count} older messages."),
                        })
                    }
                    Err(_) => "Fetching older mail was interrupted.".to_owned(),
                };
                window.push_notification(
                    Notification::new()
                        .message(notice)
                        .delivery(NotificationDelivery::InApp),
                    cx,
                );
                this.refresh_rows(window, cx);
            });
        })
        .detach();
        cx.notify();
    }
}
