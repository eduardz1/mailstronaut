//! Conversations and messages.

use crate::store::flags::Counts;
use crate::{
    mime::Projection,
    store::{
        self,
        mailbox::{Cursor, Summary},
    },
};

use super::{Error, Handle};

impl Handle {
    /// Read stale account metadata for an isolated RFC projection, without bodies.
    /// # Errors
    /// Rejects metadata budgets, corrupt indexes or unavailable storage.
    pub async fn conversation_snapshot(
        &self,
        account: String,
    ) -> Result<Option<store::conversations::Snapshot>, Error> {
        self.ask(move |store| store.conversation_snapshot(&account))
            .await
    }

    /// Commit exact complete helper output only if its account revision still matches.
    /// # Errors
    /// Rejects stale/mixed/incomplete output and storage failures.
    pub async fn commit_conversations(
        &self,
        snapshot: store::conversations::Snapshot,
        groups: crate::threads::Groups,
    ) -> Result<(), Error> {
        self.commit(move |store| store.commit_conversations(&snapshot, &groups))
            .await
    }

    /// Resolve merged groups among at most 100 previous row identities.
    /// # Errors
    /// Rejects excessive batch sizes and unavailable storage.
    pub async fn merged_conversations(
        &self,
        accounts: Vec<String>,
        ids: Vec<i64>,
    ) -> Result<Vec<(i64, i64)>, Error> {
        self.ask(move |store| store.merged_conversations(&accounts, &ids))
            .await
    }

    /// Read at most 100 account-local conversation rows with unread/star aggregates.
    /// # Errors
    /// Rejects excessive account/page selections and storage failures.
    pub async fn conversation_inbox(
        &self,
        accounts: Vec<String>,
        after: Option<Cursor>,
        limit: u32,
    ) -> Result<Vec<store::conversations::Summary>, Error> {
        self.conversation_page(
            accounts,
            store::browse::Scope::Inbox,
            String::new(),
            after,
            limit,
        )
        .await
    }

    /// Read a bounded local conversation page in an enabled account/folder scope.
    /// # Errors
    /// Rejects scope/query/page limits and storage failures.
    pub async fn conversation_page(
        &self,
        accounts: Vec<String>,
        scope: store::browse::Scope,
        query: String,
        after: Option<Cursor>,
        limit: u32,
    ) -> Result<Vec<store::conversations::Summary>, Error> {
        self.ask(move |store| store.conversation_page(&accounts, &scope, &query, after, limit))
            .await
    }

    /// Read a conversation page of messages an index has matched, in the given order.
    /// # Errors
    /// Rejects scope and page limits and storage failures.
    pub async fn ranked_conversation_page(
        &self,
        accounts: Vec<String>,
        scope: store::browse::Scope,
        hits: Vec<i64>,
        after: Option<Cursor>,
        limit: u32,
    ) -> Result<Vec<store::conversations::Summary>, Error> {
        self.ask(move |store| {
            store.ranked_conversation_page(&accounts, &scope, &hits, after, limit)
        })
        .await
    }

    /// Read originals matching explicit metadata restrictions and optional index hits.
    /// # Errors
    /// Rejects invalid filters, scopes, limits and storage failures.
    pub async fn filtered_conversation_page(
        &self,
        request: store::browse::FilteredPage,
    ) -> Result<Vec<store::conversations::Summary>, Error> {
        self.ask(move |store| store.filtered_conversation_page(&request))
            .await
    }

    /// Project semantic results only while their indexed source hashes remain current.
    /// # Errors
    /// Reports invalid requests/storage failures without opening or setting Seen.
    pub async fn revisioned_conversation_page(
        &self,
        page: store::browse::FilteredPage,
        sources: std::collections::BTreeMap<i64, String>,
    ) -> Result<Vec<store::conversations::Summary>, Error> {
        self.ask(move |store| store.revisioned_conversation_page(&page, &sources))
            .await
    }

    /// Everyone the reader has written to, in lower case.
    /// # Errors
    /// Rejects too many accounts and reports storage failures.
    pub async fn correspondents(
        &self,
        accounts: Vec<String>,
    ) -> Result<std::collections::HashSet<String>, Error> {
        self.ask(move |store| store.correspondents(&accounts)).await
    }

    /// People to suggest as recipients, the likeliest first.
    /// # Errors
    /// Rejects too many accounts and reports storage failures.
    pub async fn people(
        &self,
        accounts: Vec<String>,
        now: i64,
    ) -> Result<Vec<crate::people::Person>, Error> {
        self.ask(move |store| store.people(&accounts, now)).await
    }

    /// The account's newest message, and unread inbox mail after a given one.
    /// # Errors
    /// Rejects an empty limit and reports storage failures.
    pub async fn new_inbox_mail(
        &self,
        account: String,
        after: Option<i64>,
        since: i64,
        limit: u32,
    ) -> Result<(i64, Vec<store::analysis::NewMail>), Error> {
        self.ask(move |store| store.new_inbox_mail(&account, after, since, limit))
            .await
    }

    /// Unread messages per folder, by folder ID.
    /// # Errors
    /// Rejects excessive account lists and storage failures.
    pub async fn unread_counts(&self, accounts: Vec<String>) -> Result<Vec<(i64, u32)>, Error> {
        self.ask(move |store| store.unread_counts(&accounts)).await
    }

    /// Read bounded cached conversation members, including Sent/Archive ancestry.
    /// # Errors
    /// Rejects unknown/cross-account messages and unavailable storage.
    pub async fn conversation_messages(
        &self,
        account: String,
        message: i64,
    ) -> Result<Vec<Summary>, Error> {
        self.ask(move |store| store.conversation_messages(&account, message))
            .await
    }

    /// Read a bounded keyset page of cached originals, without opening any body.
    /// # Errors
    /// Rejects invalid/foreign identities, excessive pages and storage failures.
    pub async fn conversation_member_page(
        &self,
        account: String,
        message: i64,
        after: Option<Cursor>,
        limit: u32,
    ) -> Result<Vec<Summary>, Error> {
        self.ask(move |store| store.conversation_member_page(&account, message, after, limit))
            .await
    }

    /// Read enabled accounts' pending/failed/retired flag counts.
    /// # Errors
    /// Rejects oversized selections and storage failures.
    pub async fn flag_counts(&self, accounts: Vec<String>) -> Result<Counts, Error> {
        self.ask(move |store| store.flag_counts(&accounts)).await
    }

    /// Obtain an immutable, bounded page for currently enabled accounts.
    ///
    /// # Errors
    /// Returns a redacted request, storage or worker error.
    pub async fn inbox(
        &self,
        accounts: Vec<String>,
        after: Option<Cursor>,
        limit: u32,
    ) -> Result<Vec<Summary>, Error> {
        self.ask(move |store| store.inbox(&accounts, after, limit))
            .await
    }

    /// Read a verified original for exactly this account/message identity.
    ///
    /// # Errors
    /// Returns a redacted integrity, storage or worker error.
    pub async fn message(&self, account: String, id: i64) -> Result<Projection, Error> {
        self.ask(move |store| store.message(&account, id)).await
    }
}
