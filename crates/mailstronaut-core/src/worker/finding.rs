//! Search, and the texts and meanings it works from.

use crate::store::{self, Store};

use super::{Error, Handle};

impl Handle {
    /// Current IDs in an enabled search scope, before text collection.
    /// # Errors
    /// Rejects disabled/invalid scopes and storage failures.
    pub async fn search_scope(
        &self,
        accounts: Vec<String>,
        scope: store::browse::Scope,
    ) -> Result<std::collections::BTreeSet<i64>, Error> {
        self.ask(move |store| store.search_scope(&accounts, &scope))
            .await
    }

    /// Read excerpts for the exact originals this search page opens.
    /// # Errors
    /// Rejects oversized pages/terms and reports storage failures.
    pub async fn body_excerpts(
        &self,
        originals: Vec<i64>,
        words: Vec<String>,
    ) -> Result<std::collections::BTreeMap<i64, String>, Error> {
        self.ask(move |store| store.body_excerpts(&originals, &words))
            .await
    }

    /// Find out which older mail has files, a few messages at a time. False when all is known.
    /// # Errors
    /// Reports storage failures.
    pub async fn look_for_files(&self, limit: u32) -> Result<bool, Error> {
        self.ask(move |store| store.look_for_files(limit)).await
    }

    /// Read the oldest changes waiting for the search index.
    /// # Errors
    /// Reports storage failures.
    pub async fn search_pending(&self, limit: u32) -> Result<store::search::SearchBatch, Error> {
        self.ask(move |store| store.search_pending(limit)).await
    }

    /// Forget changes the search index has committed.
    /// # Errors
    /// Reports storage failures.
    pub async fn search_indexed(&self, through: i64) -> Result<(), Error> {
        self.commit(move |store| store.search_indexed(through))
            .await
    }

    /// Queue every message again, for a search index that had to be recreated.
    /// # Errors
    /// Reports storage failures.
    pub async fn requeue_search(&self) -> Result<(), Error> {
        self.commit(Store::requeue_search).await
    }

    /// Read changes for the independent semantic consumer.
    /// # Errors
    /// Rejects invalid limits and reports storage failures.
    pub async fn semantic_pending(
        &self,
        limit: u32,
        recent: i64,
    ) -> Result<store::semantic::Batch, Error> {
        self.ask(move |store| store.semantic_pending(limit, recent))
            .await
    }

    /// Whether the model may read all older mail.
    /// # Errors
    /// Reports storage failures.
    pub async fn want_older(&self, yes: bool) -> Result<(), Error> {
        self.commit(move |store| store.want_older(yes)).await
    }

    /// Acknowledge a durably persisted embedding batch without consuming lexical work.
    /// # Errors
    /// Reports storage failures.
    pub async fn semantic_indexed(&self, changes: Vec<i64>) -> Result<(), Error> {
        self.commit(move |store| store.semantic_indexed(&changes))
            .await
    }

    /// Requeue originals after a model/index policy change.
    /// # Errors
    /// Reports storage failures without touching drafts or reminders.
    pub async fn requeue_semantic(&self) -> Result<(), Error> {
        self.commit(Store::requeue_semantic).await
    }

    /// Allowed original revisions, scoped before any vector result limit.
    /// # Errors
    /// Rejects invalid scope/filters and reports storage failures.
    pub async fn semantic_candidates(
        &self,
        accounts: Vec<String>,
        scope: store::browse::Scope,
        filter: store::browse::SearchFilter,
    ) -> Result<std::collections::BTreeMap<i64, String>, Error> {
        self.ask(move |store| store.semantic_candidates(&accounts, &scope, &filter))
            .await
    }
}
