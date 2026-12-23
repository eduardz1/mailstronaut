//! What needs attention first, at the top of the inbox.

use crate::mailbox::{Priority, Row};
use gpui::{Context, Task, Window};
use mailstronaut_config::Config;
use mailstronaut_core::{store::analysis::PriorityItem, store::browse::Scope, worker::Handle};
use std::time::Duration;

use super::{Workspace, listing::STORE_PAGE};

/// More than this much needing attention at once is not a useful group until Show all.
const MAX_PRIORITY_ROWS: usize = 20;

/// Everything that needs attention, soonest to expire first, with the top of it as list rows
/// where the priority group is shown.
pub(super) async fn priority_rows(
    store: &Handle,
    accounts: Vec<String>,
    grouped: bool,
    show_all: bool,
) -> Result<Priority, mailstronaut_core::worker::Error> {
    let now = chrono::Utc::now().timestamp();
    let all = store
        .priority_items(accounts.clone(), now, u32::MAX)
        .await?;
    if !grouped {
        return Ok(Priority {
            items: all,
            ..Priority::default()
        });
    }
    let mut items = all.clone();
    let more = crate::mailbox::cut_group(&mut items, MAX_PRIORITY_ROWS, show_all);
    // The store reads conversations at most one page at a time, so Show all reads in pages.
    let page_rows = usize::try_from(STORE_PAGE).unwrap_or(usize::MAX);
    let mut rows = Vec::with_capacity(items.len());
    for page in items.chunks(page_rows) {
        let ids = page.iter().map(|item| item.id).collect();
        let summaries = store
            .ranked_conversation_page(accounts.clone(), Scope::Inbox, ids, None, STORE_PAGE)
            .await?;
        rows.extend(summaries.into_iter().map(|row| {
            let mut row = Row::from(row);
            if let Some(item) = items.iter().find(|item| item.id == row.id) {
                row.expires_at = Some(item.expires_at);
            }
            row
        }));
    }
    Ok(Priority {
        rows,
        items: all,
        more,
    })
}

impl Workspace {
    /// Nothing else happens when a priority's time runs out, so the list must look again.
    pub(super) fn watch_priority_expiry(
        &mut self,
        items: &[PriorityItem],
        window: &Window,
        cx: &Context<Self>,
    ) {
        let now = chrono::Utc::now().timestamp();
        self.priority_expiry = items.iter().map(|item| item.expires_at).min().map_or_else(
            || Task::ready(()),
            |expires_at| {
                let wait = u64::try_from(expires_at - now).unwrap_or_default() + 1;
                cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor()
                        .timer(Duration::from_secs(wait))
                        .await;
                    _ = this.update_in(cx, |this, window, cx| this.refresh_rows(window, cx));
                })
            },
        );
    }

    /// Asks for every conversation that needs attention, rather than the first few.
    pub(super) fn show_all_priority(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.list.update(cx, |list, _| {
            list.delegate_mut().show_all_priority = true;
        });
        self.refresh_rows(window, cx);
    }

    /// The group belongs at the top of the unified view, never in searches.
    pub(super) fn shows_priority(&self) -> bool {
        self.priority.is_some()
            && self.scope == Scope::Inbox
            && self.query.trim().is_empty()
            && self.filter.is_empty()
    }

    pub(super) fn dismiss_priority(&self, message: i64, window: &Window, cx: &Context<Self>) {
        let Some(store) = self.handle() else {
            return;
        };
        let job = self
            .runtime
            .spawn(async move { store.dismiss_priority(message).await });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            _ = this.update_in(cx, |this, window, cx| {
                if matches!(result, Ok(Ok(()))) {
                    // Not kept for being open: it was dismissed, not just read.
                    this.list.update(cx, |list, _| {
                        for row in &mut list.delegate_mut().priority.rows {
                            if row.id == message {
                                row.expires_at = Some(0);
                            }
                        }
                    });
                    if this
                        .selected
                        .as_ref()
                        .is_some_and(|open| open.id == message)
                    {
                        this.opened_analysis = None;
                        this.corrected_deadline = None;
                    }
                    this.refresh_rows(window, cx);
                } else {
                    this.status = "Unable to dismiss this message.".into();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn start_priority(&mut self, config: &Config, window: &Window, cx: &Context<Self>) {
        self.priority = None;
        let Some(store) = self.handle().filter(|_| config.priority.enabled) else {
            return;
        };
        let (engine, mut changed) = crate::mail_priority::PriorityEngine::start(
            &self.runtime,
            store,
            config,
            self.local_model(),
            self.account_lifetime.child_token(),
        );
        self.priority = Some(engine);
        let revision = self.declaration.revision();
        cx.spawn_in(window, async move |this, cx| {
            while changed.recv().await.is_some() {
                let applied = this.update_in(cx, |this, window, cx| {
                    if revision == this.declaration.revision() {
                        this.refresh_rows(window, cx);
                    }
                });
                if applied.is_err() {
                    return;
                }
            }
        })
        .detach();
    }
}
