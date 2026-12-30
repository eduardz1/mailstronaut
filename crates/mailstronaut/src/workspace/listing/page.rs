//! Reading what the list shows, away from the window.

use std::collections::{HashMap, HashSet};

use mailstronaut_core::{
    store::{
        browse::{PAGE, PageRequest},
        conversations::Summary,
        folders::Folder,
        mailbox::Cursor,
    },
    worker::Handle,
};
use tokio_util::sync::CancellationToken;

use crate::{
    indexes, mail_search::MailSearch, mailbox::Priority, workspace::priority::priority_rows,
};

/// The list as it is to be shown now, with what stands around it.
pub(super) struct ListPage {
    pub folders: Vec<Folder>,
    pub unread: Vec<(i64, u32)>,
    /// Folders which were never fetched to their beginning.
    pub unfetched: Vec<i64>,
    /// Accounts with moves that failed, and which configuration of the account that was.
    pub warnings: Vec<(String, String)>,
    pub rows: Vec<Summary>,
    pub priority: Priority,
    /// Where conversations that were on screen went when they were merged.
    pub aliases: HashMap<i64, i64>,
}

/// Resolve only groups that vanished from the loaded prefix. Any displayed row can
/// become the selection or scroll anchor while the background refresh is running.
async fn merged_row_aliases(
    store: &Handle,
    accounts: &[String],
    mut previous: HashSet<i64>,
    rows: &[Summary],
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

/// The most conversations that are chosen at once. Doing something with each of them takes a
/// moment.
pub(in crate::workspace) const ALL: usize = 1000;

/// How far a list is read.
#[derive(Clone, Copy, Default)]
pub(in crate::workspace) struct Until {
    /// The last conversation in the list, or only the first page.
    pub boundary: Option<Cursor>,
    /// All of it, or the first [`ALL`].
    pub all: bool,
}

/// Read again everything that is in the list: `page` after page, as far as this says.
pub(in crate::workspace) async fn conversation_prefix(
    handle: &Handle,
    words: Option<&MailSearch>,
    mut page: PageRequest,
    until: Until,
    cancel: &CancellationToken,
) -> Result<Vec<Summary>, String> {
    let mut rows: Vec<Summary> = Vec::new();
    let mut loaded = HashSet::new();
    loop {
        if cancel.is_cancelled() {
            return Err("Local query cancelled.".into());
        }
        let (batch, ranked) = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err("Local query cancelled.".into()),
            result = indexes::conversation_rows(handle, words, page.clone()) => result?,
        };
        if !batch.iter().all(|row| loaded.insert(row.latest.id)) {
            return Err("Local search results changed. Refresh to retry.".into());
        }
        page.after = batch.last().map(|row| row.latest.cursor());
        let more = batch.len() == PAGE as usize;
        rows.extend(batch);
        let reached = until.boundary.is_none_or(|old| {
            if ranked {
                // Word-match tiers are not chronological. Seek the actual original; a
                // vanished boundary is bounded by the existing lexical cap.
                rows.iter().any(|row| row.latest.id == old.message_id)
                    || rows.len() >= crate::mail_search::MAX_HITS
            } else {
                page.after.is_some_and(|next| {
                    (next.received_at, next.message_id) <= (old.received_at, old.message_id)
                })
            }
        });
        if !more || reached && (!until.all || rows.len() >= ALL) {
            break;
        }
    }
    Ok(rows)
}

/// What the list is to show, as it was when this was asked.
pub(super) struct Request {
    pub handle: Handle,
    pub words: Option<MailSearch>,
    pub page: PageRequest,
    pub until: Until,
    /// Whether the priority group is showing, where priority is enabled at all.
    pub priority: Option<bool>,
    pub show_all: bool,
    /// The conversations on screen, which may have been merged since.
    pub previous: HashSet<i64>,
    pub cancel: CancellationToken,
}

impl Request {
    pub async fn answer(self) -> Result<ListPage, String> {
        self.group_new_mail().await?;
        let Self {
            handle,
            words,
            page,
            until,
            priority,
            show_all,
            previous,
            cancel,
        } = self;
        let accounts = page.accounts.clone();
        let folders = handle.folders(accounts.clone()).await.map_err(text)?;
        let unread = handle.unread_counts(accounts.clone()).await.map_err(text)?;
        let unfetched = handle.unfetched(accounts.clone()).await.map_err(text)?;
        let warnings = handle.move_warnings(accounts.clone()).await.map_err(text)?;
        let group = if let Some(shown) = priority {
            priority_rows(&handle, accounts.clone(), shown, show_all)
                .await
                .map_err(text)?
        } else {
            Priority::default()
        };
        let rows = conversation_prefix(&handle, words.as_ref(), page, until, &cancel).await?;
        let aliases =
            merged_row_aliases(&handle, &accounts, previous, &rows, &group, &cancel).await?;
        Ok(ListPage {
            folders,
            unread,
            unfetched,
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
        for account in &self.page.accounts {
            let Some(snapshot) = self
                .handle
                .conversation_snapshot(account.clone())
                .await
                .map_err(text)?
            else {
                continue;
            };
            let grouped = mailstronaut_core::threads::process::project(
                &executable,
                &snapshot.messages,
                &self.cancel,
            )
            .await;
            // The list is as useful with every message on its own.
            let Ok(groups) = grouped else {
                continue;
            };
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
