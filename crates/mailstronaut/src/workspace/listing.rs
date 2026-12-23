//! The list of conversations: searching, paging and refreshing it.

use crate::mailbox::{Priority, Row, Rows};
use gpui::component::{IndexPath, list::ListState};
use gpui::{App, Context, Entity, Task, Window};
use mailstronaut_core::{
    store::browse::{Scope, SearchFilter},
    store::mailbox::{Cursor, Folder},
    worker::Handle,
};
use mailstronaut_search::excerpt::BodyExcerpt;
use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::Arc,
    time::Duration,
};
use tokio_util::sync::CancellationToken;

use super::{View, Workspace, priority::priority_rows};

/// The list as it is to be shown now, with what stands around it.
struct ListPage {
    folders: Vec<Folder>,
    unread: Vec<(i64, u32)>,
    /// Accounts with moves that failed, and which configuration of the account that was.
    warnings: Vec<(String, String)>,
    rows: Vec<mailstronaut_core::store::conversations::Summary>,
    priority: Priority,
    /// Where conversations that were on screen went when they were merged.
    aliases: HashMap<i64, i64>,
}

/// The most conversations the store reads in one page.
pub(super) const STORE_PAGE: u32 = 100;

/// Resolve only groups that vanished from the loaded prefix. Any displayed row can
/// become the selection or scroll anchor while the background refresh is running.
async fn merged_row_aliases(
    store: &Handle,
    accounts: &[String],
    mut previous: HashSet<i64>,
    rows: &[mailstronaut_core::store::conversations::Summary],
    group: &Priority,
    cancel: &CancellationToken,
) -> Result<HashMap<i64, i64>, String> {
    for id in rows
        .iter()
        .filter_map(|row| row.conversation)
        .chain(group.rows.iter().filter_map(|row| row.conversation))
    {
        previous.remove(&id);
    }
    let mut aliases = HashMap::new();
    let missing: Vec<_> = previous.into_iter().collect();
    for batch in missing.chunks(100) {
        let merged = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err("Local query cancelled.".into()),
            result = store.merged_conversations(accounts.to_vec(), batch.to_vec()) => result.map_err(|error| error.to_string())?,
        };
        aliases.extend(merged);
    }
    Ok(aliases)
}

/// Refresh the already-loaded metadata prefix in bounded store batches.
#[expect(
    clippy::too_many_arguments,
    reason = "Bounded prefix refresh shares scope, query, filters, and cancellation with the page reader."
)]
pub(super) async fn conversation_prefix(
    handle: &Handle,
    fuzzy: Option<&crate::mail_search::MailSearch>,
    accounts: Vec<String>,
    scope: Scope,
    query: String,
    boundary: Option<Cursor>,
    cancel: &CancellationToken,
    filter: SearchFilter,
) -> Result<Vec<mailstronaut_core::store::conversations::Summary>, String> {
    let mut rows = Vec::new();
    let mut after = None;
    loop {
        if cancel.is_cancelled() {
            return Err("Local query cancelled.".into());
        }
        let (batch, ranked) = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err("Local query cancelled.".into()),
            result = crate::indexes::conversation_rows(handle, fuzzy, accounts.clone(), scope.clone(), query.clone(), after, filter.clone()) => result?,
        };
        if batch.iter().any(|row| {
            rows.iter().any(
                |loaded: &mailstronaut_core::store::conversations::Summary| {
                    loaded.latest.id == row.latest.id
                },
            )
        }) {
            return Err("Local search results changed. Refresh to retry.".into());
        }
        after = batch.last().map(|row| Cursor {
            received_at: row.latest.received_at,
            message_id: row.latest.id,
        });
        let more = batch.len() == 100;
        rows.extend(batch);
        let reached = boundary.is_none_or(|old| {
            if ranked {
                // Word-match tiers are not chronological. Seek the actual original; a
                // vanished boundary is bounded by the existing lexical cap.
                rows.iter().any(|row| row.latest.id == old.message_id)
                    || rows.len() >= crate::mail_search::MAX_HITS
            } else {
                after.is_some_and(|next| {
                    (next.received_at, next.message_id) <= (old.received_at, old.message_id)
                })
            }
        });
        if !more || reached {
            break;
        }
    }
    Ok(rows)
}

/// What the list is to show, as it was when this was asked.
struct PageRequest {
    handle: Handle,
    fuzzy: Option<crate::mail_search::MailSearch>,
    accounts: Vec<String>,
    scope: Scope,
    query: String,
    filter: SearchFilter,
    boundary: Option<Cursor>,
    /// Whether the priority group is showing, where priority is enabled at all.
    priority: Option<bool>,
    show_all: bool,
    /// The conversations on screen, which may have been merged since.
    previous: HashSet<i64>,
    cancel: CancellationToken,
}

impl PageRequest {
    async fn answer(self) -> Result<ListPage, String> {
        self.group_new_mail().await?;
        let Self {
            handle,
            fuzzy,
            accounts,
            scope,
            query,
            filter,
            boundary,
            priority,
            show_all,
            previous,
            cancel,
        } = self;
        let folders = handle.folders(accounts.clone()).await.map_err(text)?;
        let unread = handle.unread_counts(accounts.clone()).await.map_err(text)?;
        let warnings = handle.move_warnings(accounts.clone()).await.map_err(text)?;
        let group = if let Some(shown) = priority {
            priority_rows(&handle, accounts.clone(), shown, show_all)
                .await
                .map_err(text)?
        } else {
            Priority::default()
        };
        let rows = conversation_prefix(
            &handle,
            fuzzy.as_ref(),
            accounts.clone(),
            scope,
            query,
            boundary,
            &cancel,
            filter,
        )
        .await?;
        let aliases =
            merged_row_aliases(&handle, &accounts, previous, &rows, &group, &cancel).await?;
        Ok(ListPage {
            folders,
            unread,
            warnings,
            rows,
            priority: group,
            aliases,
        })
    }

    /// Put messages that arrived since the last time into their conversations.
    async fn group_new_mail(&self) -> Result<(), String> {
        let executable = std::env::current_exe()
            .map_err(|_| "Unable to locate the conversation helper.".to_owned())?;
        for account in &self.accounts {
            let Some(snapshot) = self
                .handle
                .conversation_snapshot(account.clone())
                .await
                .map_err(text)?
            else {
                continue;
            };
            let groups = mailstronaut_core::threads::process::project(
                &executable,
                &snapshot.messages,
                &self.cancel,
            )
            .await
            .map_err(text)?;
            match self.handle.commit_conversations(snapshot, groups).await {
                // Another window grouped newer mail first, which is just as good.
                Ok(()) | Err(mailstronaut_core::worker::Error::Conflict) => {}
                Err(error) => return Err(text(error)),
            }
        }
        if self.cancel.is_cancelled() {
            return Err("Local query cancelled.".into());
        }
        Ok(())
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Used to map the errors of results."
)]
fn text(error: impl ToString) -> String {
    error.to_string()
}

impl Workspace {
    pub(super) fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.search.read(cx).value().to_string();
        if query != self.query {
            self.query = query;
            self.browse = crate::mailbox::Browse::default();
            self.clear_page(window, cx);
        }
        self.refresh_rows(window, cx);
    }

    /// One index of what mail is about serves every account and configuration.
    pub(super) fn start_meaning(&mut self, window: &Window, cx: &Context<Self>) {
        if self.meaning.is_some() {
            return;
        }
        let Some(engine) = self.handle().and_then(|store| self.indexes.meaning(&store)) else {
            return;
        };
        let mut changed = engine.changes();
        self.meaning = Some(engine);
        cx.spawn_in(window, async move |this, cx| {
            // Only Settings shows this, and a number that races upwards helps nobody.
            while changed.changed().await.is_ok() {
                let shown = this.update(cx, |this, cx| {
                    if this.view != View::Inbox {
                        cx.notify();
                    }
                });
                if shown.is_err() {
                    return;
                }
                cx.background_executor().timer(Duration::from_secs(2)).await;
            }
        })
        .detach();
    }

    pub(super) fn local_model(&self) -> Option<Arc<crate::local_model::LocalModel>> {
        crate::local_model::LocalModel::installed(self.runtime.handle())
    }

    pub(super) fn start_search(&mut self, window: &Window, cx: &Context<Self>) {
        if self.fuzzy.is_some() {
            return;
        }
        let Some(index) = self.handle().and_then(|store| self.indexes.words(&store)) else {
            return;
        };
        let mut progress = index.progress();
        self.fuzzy = Some(index);
        cx.spawn_in(window, async move |this, cx| {
            while progress.changed().await.is_ok() {
                // Coalesce small batches into occasional status updates during a long rebuild.
                cx.background_executor()
                    .timer(Duration::from_millis(150))
                    .await;
                let ready = *progress.borrow_and_update() == Some(0);
                if this
                    .update_in(cx, |this, window, cx| {
                        let partial = !ready;
                        this.list.update(cx, |list, cx| {
                            if list.delegate().indexing_words != partial {
                                list.delegate_mut().indexing_words = partial;
                                cx.notify();
                            }
                        });
                        if ready
                            && this.view == View::Inbox
                            && (!this.query.trim().is_empty() || !this.filter.is_empty())
                        {
                            this.refresh_rows(window, cx);
                        } else {
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    fn page_status(&self, count: usize, cx: &App) -> String {
        let more = if self.browse.more { "+" } else { "" };
        let rows = self.list.read(cx).delegate();
        let related = rows.related.len();
        if self.query.trim().is_empty() && self.filter.is_empty() {
            String::new()
        } else if count == 0 && related > 0 {
            format!("No mail with these words, {related} related")
        } else if count == 0 && rows.relating {
            "Searching…".into()
        } else {
            let matches = if count == 1 { "match" } else { "matches" };
            format!("{count}{more} {matches}")
        }
    }

    fn show_page(&mut self, page: ListPage, window: &mut Window, cx: &mut Context<Self>) {
        let ListPage {
            folders,
            unread,
            warnings,
            rows,
            priority: mut group,
            aliases,
        } = page;
        self.move_warnings = warnings
            .into_iter()
            .filter(|(id, context)| {
                self.declaration
                    .active()
                    .and_then(|config| config.accounts.iter().find(|account| &account.id == id))
                    .and_then(|account| mailstronaut_core::store::flags::context(account).ok())
                    .as_ref()
                    == Some(context)
            })
            .collect();
        if self.folders != folders {
            self.folders = folders;
            if self.move_picker.is_some() {
                self.reset_move_picker(window, cx);
            }
        }
        self.unread = unread
            .into_iter()
            .map(|(folder, count)| (folder, count as usize))
            .collect();
        let count = rows.len();
        self.browse.more = count > 0 && count.is_multiple_of(100);
        self.browse.after = rows.last().map(|row| Cursor {
            received_at: row.latest.received_at,
            message_id: row.latest.id,
        });
        self.browse.loaded = count;
        let rows = rows.into_iter().map(Row::from).collect::<Vec<_>>();
        if let Some(open) = self.selected.as_ref().filter(|_| self.shows_priority()) {
            self.list
                .read(cx)
                .delegate()
                .keep_open(open, &mut group, &rows);
        }
        // Newer mail may belong to the conversation being read.
        self.conversation
            .update(cx, |conversation, cx| conversation.refresh(window, cx));
        self.watch_priority_expiry(&group.items, window, cx);
        let excerpt = BodyExcerpt::for_words(&self.query);
        let workspace = cx.entity().downgrade();
        let revision = self.declaration.revision();
        let scope = self.scope.clone();
        self.list.update(cx, |list, cx| {
            list.delegate_mut().on_row_action = Some(Rc::new(move |target, action, window, cx| {
                _ = workspace.update(cx, |this, cx| {
                    if this.view == View::Inbox
                        && this.declaration.revision() == revision
                        && this.scope == scope
                    {
                        this.row_action(target, action, window, cx);
                    }
                });
            }));
            crate::mailbox::replace_with_priority(list, rows, group, &aliases, window, cx);
            list.delegate_mut().body_excerpt = excerpt;
            list.delegate_mut().more = self.browse.more;
        });
        self.status = if self.accounts.is_empty() {
            "Add an account in Settings or your native Nix configuration.".into()
        } else {
            self.page_status(count, cx)
        };
    }

    pub(super) fn refresh_rows(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(handle) = self.handle() else {
            return;
        };
        self.query_generation = self.query_generation.wrapping_add(1);
        self.browse.pending = false;
        let generation = self.query_generation;
        let revision = self.declaration.revision();
        let accounts = self.accounts.clone();
        self.query_cancel.cancel();
        self.query_cancel = self.lifetime.child_token();
        let cancel = self.query_cancel.clone();
        let query = self.query.clone();
        let filter = self.filter.clone();
        let show_all = self.list.read(cx).delegate().show_all_priority;
        let displayed = self.list.read(cx).delegate();
        let previous = displayed
            .items
            .iter()
            .chain(&displayed.priority.rows)
            .filter_map(|row| row.conversation)
            .collect();
        // Which account a message belongs to is only a question where several are mixed.
        let names = if self.scope == Scope::Inbox && accounts.len() > 1 {
            self.declaration
                .active()
                .into_iter()
                .flat_map(|config| &config.accounts)
                .map(|account| (account.id.clone(), self.account_label(account)))
                .collect()
        } else {
            HashMap::new()
        };
        self.list.update(cx, |list, cx| {
            let rows = list.delegate_mut();
            rows.loading = true;
            rows.searching = !query.is_empty() || !filter.is_empty();
            rows.indexing_words = self.fuzzy.as_ref().is_some_and(|index| index.queued() > 0);
            rows.has_accounts = !accounts.is_empty();
            rows.fetching = !self.sync.running.is_empty();
            rows.account_names = names;
            cx.notify();
        });
        if !self.query.trim().is_empty() {
            self.status = "Searching…".into();
        }
        let job = self.runtime.spawn(
            PageRequest {
                handle,
                fuzzy: self.fuzzy.clone(),
                accounts,
                scope: self.scope.clone(),
                query,
                filter,
                boundary: self.browse.after,
                priority: self.priority.as_ref().map(|_| self.shows_priority()),
                show_all,
                previous,
                cancel,
            }
            .answer(),
        );
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            _ = this.update_in(cx, |this, window, cx| {
                if generation != this.query_generation || revision != this.declaration.revision() {
                    return;
                }
                this.list.update(cx, |list, cx| {
                    list.delegate_mut().loading = false;
                    list.delegate_mut().relating &= matches!(result, Ok(Ok(_)));
                    cx.notify();
                });
                match result {
                    Ok(Ok(page)) => {
                        // This decides whether anything is left to look up, so it goes first.
                        this.find_related(window, cx);
                        this.show_page(page, window, cx);
                    }
                    Ok(Err(error)) => this.status = error,
                    Err(_) => this.status = "Local query interrupted.".into(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Add mail that is about the search below the mail that contains its words.
    fn find_related(&self, window: &Window, cx: &mut Context<Self>) {
        let (Some(handle), Some(meaning)) = (
            self.handle(),
            self.meaning
                .clone()
                .filter(|_| crate::indexes::related_intent(&self.query)),
        ) else {
            self.list.update(cx, |list, _| {
                list.delegate_mut().related.clear();
                list.delegate_mut().relating = false;
            });
            return;
        };
        let generation = self.query_generation;
        let cancel = self.query_cancel.clone();
        let (accounts, scope, query, filter) = (
            self.accounts.clone(),
            self.scope.clone(),
            self.query.clone(),
            self.filter.clone(),
        );
        let job = self
            .runtime
            .spawn(cancel.run_until_cancelled_owned(async move {
                crate::indexes::related(&handle, &meaning, accounts, scope, query, filter).await
            }));
        cx.spawn_in(window, async move |this, cx| {
            let rows = job.await.ok().flatten().flatten().unwrap_or_default();
            _ = this.update(cx, |this, cx| {
                if generation == this.query_generation {
                    this.list.update(cx, |list, cx| {
                        list.delegate_mut().relating = false;
                        list.delegate_mut()
                            .relate(rows.into_iter().map(Row::from).collect());
                        cx.notify();
                    });
                    this.status = this.page_status(this.browse.loaded, cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn follow_faces(
        faces: &crate::faces::Faces,
        list: &Entity<ListState<Rows>>,
        window: &Window,
        cx: &Context<Self>,
    ) -> Task<()> {
        let mut arrivals = faces.arrivals();
        let list = list.downgrade();
        cx.spawn_in(window, async move |this, cx| {
            while arrivals.changed().await.is_ok() {
                // Several usually arrive together.
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                arrivals.mark_unchanged();
                let shown = list.update(cx, |_, cx| cx.notify()).is_ok()
                    && this.update(cx, |_, cx| cx.notify()).is_ok();
                if !shown {
                    return;
                }
            }
        })
    }

    pub(super) fn wake_cache_indexes(&self) {
        self.indexes.wake();
        if let Some(priority) = &self.priority {
            priority.wake();
        }
    }

    /// Forget the search and its filters. The caller refreshes the list.
    pub(super) fn leave_search(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let searching = !self.search.read(cx).value().is_empty() || !self.query.is_empty();
        if !searching && self.filter.is_empty() {
            return false;
        }
        self.search_pause = Task::ready(());
        self.search
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.filters
            .update(cx, |filters, cx| filters.reset(window, cx));
        if !self.filter.is_empty() {
            self.filter = SearchFilter::default();
            self.browse = crate::mailbox::Browse::default();
            self.clear_page(window, cx);
        }
        true
    }

    pub(super) fn clear_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.retire_open(window, cx);
        self.list.update(cx, |list, cx| {
            list.delegate_mut().related.clear();
            list.delegate_mut().relating = true;
            crate::mailbox::replace(list, Vec::new(), window, cx);
            list.scroll_to_item(IndexPath::new(0), gpui::ScrollStrategy::Top, window, cx);
        });
    }

    pub(super) fn load_more_rows(&mut self, window: &Window, cx: &Context<Self>) {
        let Some(handle) = self.handle() else {
            return;
        };
        if !self.browse.more || self.browse.pending || self.list.read(cx).delegate().loading {
            return;
        }
        self.browse.pending = true;
        let (generation, revision) = (self.query_generation, self.declaration.revision());
        let after = self.browse.after;
        let (accounts, scope, query, fuzzy) = (
            self.accounts.clone(),
            self.scope.clone(),
            self.query.clone(),
            self.fuzzy.clone(),
        );
        let cancel = self.query_cancel.clone();
        let filter = self.filter.clone();
        let job = self.runtime.spawn(async move {
            tokio::select! {
                () = cancel.cancelled() => Err("Local query cancelled.".to_owned()),
                result = crate::indexes::conversation_rows(&handle, fuzzy.as_ref(), accounts, scope, query, after, filter) =>
                    result,
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            _ = this.update_in(cx, |this, _, cx| {
                if generation != this.query_generation || revision != this.declaration.revision() {
                    return;
                }
                this.browse.pending = false;
                match result {
                    Ok(Ok((rows, _))) => {
                        this.browse.more = rows.len() == 100;
                        if let Some(last) = rows.last() {
                            this.browse.after = Some(Cursor {
                                received_at: last.latest.received_at,
                                message_id: last.latest.id,
                            });
                        }
                        this.browse.loaded += rows.len();
                        let rows = rows.into_iter().map(Row::from).collect::<Vec<_>>();
                        this.list.update(cx, |list, cx| {
                            let delegate = list.delegate_mut();
                            delegate.append(rows);
                            delegate.more = this.browse.more;
                            cx.notify();
                        });
                        this.status = this.page_status(this.browse.loaded, cx);
                    }
                    error => {
                        this.list.update(cx, |list, cx| {
                            list.delegate_mut().more = false;
                            cx.notify();
                        });
                        this.status = match error {
                            Ok(Err(error)) => error,
                            _ => "Local query interrupted. Refresh to retry.".into(),
                        };
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests;
