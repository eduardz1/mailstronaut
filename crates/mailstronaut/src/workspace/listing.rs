//! The list of conversations: searching, paging and refreshing it.

use crate::mailbox::{Row, Rows};
use gpui::component::{IndexPath, list::ListState};
use gpui::{App, Context, Entity, Task, Window};
use mailstronaut_core::store::{
    browse::{PAGE, PageRequest, Scope, SearchFilter},
    mailbox::Cursor,
};
use mailstronaut_search::excerpt::BodyExcerpt;
use std::{collections::HashMap, rc::Rc, sync::Arc, time::Duration};

use page::{ListPage, Request, Until};

use super::{View, Workspace, selection::all::grouped};
use crate::notices::say;

pub(super) mod page;

/// Conversations which fill the list of a high window.
const FULL: usize = 30;

impl Workspace {
    /// The conversations that were asked for, from the first.
    fn page_request(&self) -> PageRequest {
        PageRequest {
            query: self.query.clone(),
            filter: self.filter.clone(),
            // It would leave the list just because it was opened.
            reading: self
                .open
                .row
                .as_ref()
                .filter(|_| self.filter.unread)
                .map(|row| row.id),
            ..PageRequest::newest(self.accounts.clone(), self.scope.clone())
        }
    }

    /// Whether the list is what was looked for rather than what is in a place.
    pub(super) fn is_searching(&self) -> bool {
        !self.query.trim().is_empty() || self.is_filtered()
    }

    /// Whether the search has more to go by than words. Unread mail has a sign of its own.
    pub(super) fn is_filtered(&self) -> bool {
        let filter = SearchFilter {
            unread: false,
            ..self.filter.clone()
        };
        !filter.is_empty()
    }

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
                    if this.view != View::Mail {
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
        if self.words.is_some() {
            return;
        }
        let Some(index) = self.handle().and_then(|store| self.indexes.words(&store)) else {
            return;
        };
        let mut progress = index.progress();
        self.words = Some(index);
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
                            && this.view == View::Mail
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

    /// What a search came to, which is shown beside it.
    fn count_found(&self, count: usize, cx: &App) -> String {
        let more = if self.browse.more { "+" } else { "" };
        let rows = self.list.read(cx).delegate();
        let related = rows.related.len();
        if !self.is_searching() {
            String::new()
        } else if count == 0 && related > 0 {
            format!("0 matches, {related} related")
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
            unfetched,
            warnings,
            mut rows,
            priority: mut group,
            aliases,
        } = page;
        self.move_warnings = warnings
            .into_iter()
            .filter(|(id, context)| {
                self.declaration
                    .active()
                    .and_then(|config| config.account(id))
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
            if self.folder_is_gone() {
                return self.show_inbox(window, cx);
            }
        }
        self.name_search(window, cx);
        self.sync.unfetched = unfetched;
        let (unfetched, fetching) = self.awaited(cx);
        // The first mail of a place comes a few messages at a time, and the list once it is full.
        let empty = self.browse.loaded == 0 && self.open.row.is_none();
        if fetching && empty && rows.len() < FULL {
            rows.clear();
        }
        self.unread = unread
            .into_iter()
            .map(|(folder, count)| (folder, count as usize))
            .collect();
        let count = rows.len();
        self.browse.more = count > 0 && count.is_multiple_of(PAGE as usize);
        self.browse.after = rows.last().map(|row| row.latest.cursor());
        self.browse.loaded = count;
        let rows = rows.into_iter().map(Row::from).collect::<Vec<_>>();
        if let Some(open) = self.open.row.as_ref().filter(|_| self.shows_priority()) {
            self.list
                .read(cx)
                .delegate()
                .keep_open(open, &mut group, &rows);
        }
        // Newer mail may belong to the conversation being read.
        self.open
            .conversation
            .update(cx, |conversation, cx| conversation.refresh(window, cx));
        self.watch_clock(&group.items, window, cx);
        let excerpt = BodyExcerpt::for_words(&self.query);
        let workspace = cx.entity().downgrade();
        let revision = self.declaration.revision();
        let scope = self.scope.clone();
        self.list.update(cx, |list, cx| {
            list.delegate_mut().on_row_action = Some(Rc::new(move |target, action, window, cx| {
                _ = workspace.update(cx, |this, cx| {
                    if this.view == View::Mail
                        && this.declaration.revision() == revision
                        && this.scope == scope
                    {
                        this.row_action(target, action, window, cx);
                    }
                });
            }));
            crate::mailbox::replace_with_priority(list, rows, group, &aliases, window, cx);
            list.delegate_mut().body_excerpt = excerpt;
            list.delegate_mut().fetching = fetching;
            list.delegate_mut().missing = unfetched && !fetching;
            list.delegate_mut().more = self.browse.more;
        });
        self.show_reached(window, cx);
        if std::mem::take(&mut self.browse.all) {
            self.list.update(cx, |list, cx| {
                let all = list.delegate().all();
                list.set_selected_indices(all, window, cx);
            });
            if self.browse.more {
                let first = grouped(count);
                let text = format!("Only the first {first} conversations are selected.");
                say(text, window, cx);
            }
        }
        // A refused configuration is told until it is right, also when mail arrives meanwhile.
        self.status = self.configuration_problem().unwrap_or_default();
        self.found = self.count_found(count, cx);
    }

    pub(super) fn refresh_rows(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(handle) = self.handle() else {
            return;
        };
        self.query_generation = self.query_generation.wrapping_add(1);
        self.browse.pending = false;
        let generation = self.query_generation;
        let revision = self.declaration.revision();
        self.query_cancel.cancel();
        self.query_cancel = self.lifetime.child_token();
        let cancel = self.query_cancel.clone();
        let show_all = self.list.read(cx).delegate().show_all_priority;
        let displayed = self.list.read(cx).delegate();
        let previous = displayed
            .items
            .iter()
            .chain(&displayed.priority.rows)
            .filter_map(|row| row.conversation)
            .collect();
        // Which account a message belongs to is only a question where several are mixed.
        let names = if matches!(self.scope, Scope::Inbox | Scope::Junk) && self.accounts.len() > 1 {
            self.declaration
                .active()
                .into_iter()
                .flat_map(|config| &config.accounts)
                .map(|account| (account.id.clone(), self.account_label(account)))
                .collect()
        } else {
            HashMap::new()
        };
        let (unfetched, fetching) = self.awaited(cx);
        self.list.update(cx, |list, cx| {
            let rows = list.delegate_mut();
            rows.loading = true;
            rows.searching = self.is_searching();
            rows.only_unread = self.filter.unread;
            rows.junk = self.shows_junk();
            rows.indexing_words = self.words.as_ref().is_some_and(|index| index.queued() > 0);
            rows.has_accounts = !self.accounts.is_empty();
            rows.fetching = fetching;
            rows.missing = unfetched && !fetching;
            rows.account_names = names;
            cx.notify();
        });
        if !self.query.trim().is_empty() {
            self.found = "Searching…".into();
        }
        let job = self.runtime.spawn(
            Request {
                handle,
                words: self.words.clone(),
                page: self.page_request(),
                until: Until {
                    boundary: self.browse.after,
                    all: self.browse.all,
                },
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
                    failed => {
                        this.found.clear();
                        this.status = match failed {
                            Ok(Err(error)) => error,
                            _ => "Local query interrupted.".into(),
                        };
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Read the list as far as to the row of the open message, however old that is.
    pub(super) fn reach(&mut self, row: Row, window: &Window, cx: &mut Context<Self>) {
        let there = Cursor {
            received_at: row.received_at,
            message_id: row.id,
        };
        let before = |after: Cursor| {
            (there.received_at, there.message_id) < (after.received_at, after.message_id)
        };
        if self.browse.after.is_none_or(before) {
            self.browse.after = Some(there);
        }
        self.browse.reach = Some(row);
        self.refresh_rows(window, cx);
    }

    fn show_reached(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.browse.reach.take() else {
            return;
        };
        if !self
            .open
            .row
            .as_ref()
            .is_some_and(|open| open.same_group(&row))
        {
            return;
        }
        self.list.update(cx, |list, cx| {
            let place = list.delegate().place(&row);
            crate::mailbox::choose(list, place, gpui::ScrollStrategy::Center, window, cx);
        });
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
        let page = self.page_request();
        let job = self
            .runtime
            .spawn(cancel.run_until_cancelled_owned(async move {
                crate::indexes::related(&handle, &meaning, page).await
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
                    this.found = this.count_found(this.browse.loaded, cx);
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
        let page = PageRequest {
            after: self.browse.after,
            ..self.page_request()
        };
        let words = self.words.clone();
        let cancel = self.query_cancel.clone();
        let job = self.runtime.spawn(async move {
            tokio::select! {
                () = cancel.cancelled() => Err("Local query cancelled.".to_owned()),
                result = crate::indexes::conversation_rows(&handle, words.as_ref(), page) => result,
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
                        this.browse.more = rows.len() == PAGE as usize;
                        if let Some(last) = rows.last() {
                            this.browse.after = Some(last.latest.cursor());
                        }
                        this.browse.loaded += rows.len();
                        let rows = rows.into_iter().map(Row::from).collect::<Vec<_>>();
                        this.list.update(cx, |list, cx| {
                            let delegate = list.delegate_mut();
                            delegate.append(rows);
                            delegate.more = this.browse.more;
                            cx.notify();
                        });
                        this.found = this.count_found(this.browse.loaded, cx);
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
