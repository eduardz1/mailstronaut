//! What finds mail, for the window and for an assistant.

use std::{
    path::PathBuf,
    sync::{Arc, OnceLock},
};

use mailstronaut_core::{
    store::{
        browse::{PageRequest, Scope},
        conversations::Summary,
    },
    worker::{self, Handle},
};
use mailstronaut_search::excerpt::BodyExcerpt;
use tokio::runtime::Runtime;
use tokio_util::sync::CancellationToken;

use crate::{
    local_model::LocalModel,
    mail_search::{MailSearch, attach_body_excerpts},
    mail_semantic::Meaning,
};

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

/// A page of conversations, and whether it is in the order of the search index rather than of
/// time. A query goes through the index if that can answer, and otherwise through the store's
/// own literal search.
pub async fn conversation_rows(
    store: &Handle,
    words: Option<&MailSearch>,
    mut page: PageRequest,
) -> Result<(Vec<Summary>, bool), String> {
    let text = |error: worker::Error| error.to_string();
    if let Some(words) = words
        && !page.query.trim().is_empty()
    {
        // The number of hits is bounded, so other accounts must not use them up.
        let searched = match &page.scope {
            Scope::Inbox | Scope::Kept | Scope::Junk => page.accounts.clone(),
            Scope::Account(account) | Scope::Folder { account, .. } => vec![account.clone()],
        };
        let originals = store
            .search_scope(page.accounts.clone(), page.scope.clone())
            .await
            .map_err(text)?;
        let filter = mailstronaut_search::Filter {
            received_from: page.filter.received_from,
            received_before: page.filter.received_before,
            sender: page.filter.sender.clone(),
            originals: Some(Arc::new(originals)),
        };
        page.hits = words
            .filtered_hits(page.query.clone(), searched, filter)
            .await;
    }
    let ranked = page.hits.is_some();
    let excerpt = BodyExcerpt::for_words(&page.query);
    let mut rows = store.conversation_page(page).await.map_err(text)?;
    if let Some(excerpt) = excerpt {
        attach_body_excerpts(store, &mut rows, excerpt.words()).await;
    }
    Ok((rows, ranked))
}

/// Conversations about what the query says, in whatever words or language, best first.
pub async fn related(store: &Handle, meaning: &Meaning, page: PageRequest) -> Option<Vec<Summary>> {
    let found = meaning
        .hits(
            page.query.clone(),
            store.clone(),
            page.accounts.clone(),
            page.scope.clone(),
            page.filter.clone(),
        )
        .await?;
    store
        .conversation_page(PageRequest {
            hits: Some(found.ids),
            sources: Some(found.sources),
            ..page
        })
        .await
        .ok()
}
