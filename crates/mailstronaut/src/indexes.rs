//! What finds mail, for the window and for an assistant.

use std::{
    path::PathBuf,
    sync::{Arc, OnceLock},
};

use mailstronaut_core::{
    store::{
        browse::{FilteredPage, Scope, SearchFilter},
        conversations::Summary,
        mailbox::Cursor,
    },
    worker::Handle,
};
use mailstronaut_search::excerpt::BodyExcerpt;
use tokio::runtime::Runtime;
use tokio_util::sync::CancellationToken;

use crate::{
    local_model::LocalModel,
    mail_search::{MailSearch, attach_body_excerpts},
    mail_semantic::Meaning,
};

/// The most conversations the store reads at a time.
const PAGE: u32 = 100;

/// One index of words and one of what mail is about, for every account. Each is opened when it
/// is first needed and then kept, because it can only be open once.
#[derive(Clone)]
pub struct Indexes(Arc<Inner>);

struct Inner {
    runtime: Arc<Runtime>,
    root: Option<PathBuf>,
    words: OnceLock<MailSearch>,
    meaning: OnceLock<Meaning>,
    cancel: CancellationToken,
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl Indexes {
    /// Nothing is opened yet. `root` is the folder of the mail, which is the only source of what
    /// is in it.
    pub fn new(runtime: Arc<Runtime>, root: Option<PathBuf>) -> Self {
        Self(Arc::new(Inner {
            runtime,
            root,
            words: OnceLock::new(),
            meaning: OnceLock::new(),
            cancel: CancellationToken::new(),
        }))
    }

    /// The index of words.
    pub fn words(&self, store: &Handle) -> Option<MailSearch> {
        let directory = self.0.root.as_ref()?.join("search");
        let words = self.0.words.get_or_init(|| {
            MailSearch::start(
                &self.0.runtime,
                directory,
                store.clone(),
                self.0.cancel.child_token(),
            )
        });
        Some(words.clone())
    }

    /// The index of what mail is about, if this installation has the model for it.
    pub fn meaning(&self, store: &Handle) -> Option<Meaning> {
        let directory = self.0.root.as_ref()?.join("meaning");
        let model = LocalModel::installed(self.0.runtime.handle())?;
        let meaning = self.0.meaning.get_or_init(|| {
            Meaning::start(
                self.0.runtime.handle(),
                directory,
                model,
                store.clone(),
                self.0.cancel.child_token(),
            )
        });
        Some(meaning.clone())
    }

    /// New mail may have been cached.
    pub fn wake(&self) {
        if let Some(words) = self.0.words.get() {
            words.wake();
        }
        if let Some(meaning) = self.0.meaning.get() {
            meaning.wake();
        }
    }
}

/// Whether related mail is wanted as well: not when the query asks for exact words.
pub fn related_intent(query: &str) -> bool {
    !query.trim().is_empty()
        && !query.contains('"')
        && !query.split_whitespace().any(|word| {
            let word = word.to_ascii_lowercase();
            word.starts_with("from:") || word.starts_with("subject:")
        })
}

/// A page of conversations: through the search index when there is a query and it can
/// answer, and otherwise through the store's own literal search.
pub async fn conversation_rows(
    store: &Handle,
    fuzzy: Option<&MailSearch>,
    accounts: Vec<String>,
    scope: Scope,
    query: String,
    after: Option<Cursor>,
    filter: SearchFilter,
) -> Result<(Vec<Summary>, bool), String> {
    let hits = match fuzzy {
        Some(search) if !query.trim().is_empty() => {
            // The number of hits is bounded, so other accounts must not use them up.
            let searched = match &scope {
                Scope::Inbox | Scope::Kept => accounts.clone(),
                Scope::Account(account) | Scope::Folder { account, .. } => vec![account.clone()],
            };
            search
                .filtered_hits(
                    query.clone(),
                    searched,
                    mailstronaut_search::Filter {
                        received_from: filter.received_from,
                        received_before: filter.received_before,
                        sender: filter.sender.clone(),
                        originals: Some(Arc::new(
                            store
                                .search_scope(accounts.clone(), scope.clone())
                                .await
                                .map_err(|error| error.to_string())?,
                        )),
                    },
                )
                .await
        }
        _ => None,
    };
    let ranked = hits.is_some();
    let excerpt = BodyExcerpt::for_words(&query);
    let mut rows = if !filter.is_empty() {
        store
            .filtered_conversation_page(FilteredPage {
                accounts,
                scope,
                query,
                hits,
                filter,
                after,
                limit: PAGE,
            })
            .await
    } else if let Some(hits) = hits {
        store
            .ranked_conversation_page(accounts, scope, hits, after, PAGE)
            .await
    } else {
        store
            .conversation_page(accounts, scope, query, after, PAGE)
            .await
    }
    .map_err(|error| error.to_string())?;
    if let Some(excerpt) = excerpt {
        attach_body_excerpts(store, &mut rows, excerpt.words()).await;
    }
    Ok((rows, ranked))
}

/// Conversations about what the query says, in whatever words or language, best first.
pub async fn related(
    store: &Handle,
    meaning: &Meaning,
    accounts: Vec<String>,
    scope: Scope,
    query: String,
    filter: SearchFilter,
) -> Option<Vec<Summary>> {
    let found = meaning
        .hits(
            query.clone(),
            store.clone(),
            accounts.clone(),
            scope.clone(),
            filter.clone(),
        )
        .await?;
    let page = FilteredPage {
        accounts,
        scope,
        query,
        hits: Some(found.ids),
        filter,
        after: None,
        limit: PAGE,
    };
    store
        .revisioned_conversation_page(page, found.sources)
        .await
        .ok()
}
