//! Conversations and messages.

use crate::{
    mime::Projection,
    store::{
        self,
        browse::PageRequest,
        mailbox::{Cursor, Summary},
    },
};

use super::{Error, Handle};

impl Handle {
    /// Read stale account metadata for grouping in the child process, without bodies.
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

    /// Read a page of conversations, without opening any body.
    /// # Errors
    /// Rejects scope, query, filter and page limits, and storage failures.
    pub async fn conversation_page(
        &self,
        request: PageRequest,
    ) -> Result<Vec<store::conversations::Summary>, Error> {
        self.ask(move |store| store.conversation_page(&request))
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
    pub async fn new_mail(
        &self,
        account: String,
        after: Option<i64>,
        since: i64,
        limit: u32,
    ) -> Result<(i64, Vec<store::analysis::NewMail>), Error> {
        self.ask(move |store| store.new_mail(&account, after, since, limit))
            .await
    }

    /// Unread messages per folder, by folder ID.
    /// # Errors
    /// Rejects excessive account lists and storage failures.
    pub async fn unread_counts(&self, accounts: Vec<String>) -> Result<Vec<(i64, u32)>, Error> {
        self.ask(move |store| store.unread_counts(&accounts)).await
    }

    /// How many messages are unread in a place.
    /// # Errors
    /// Rejects foreign places and storage failures.
    pub async fn unread_in(
        &self,
        accounts: Vec<String>,
        scope: store::browse::Scope,
    ) -> Result<u32, Error> {
        self.ask(move |store| store.unread_in(&accounts, &scope))
            .await
    }

    /// Read cached conversation members, including Sent/Archive ancestry.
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

    /// Read a keyset page of cached originals, without opening any body.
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

    /// Read a verified original for exactly this account/message identity.
    ///
    /// # Errors
    /// Returns a redacted integrity, storage or worker error.
    pub async fn message(&self, account: String, id: i64) -> Result<Projection, Error> {
        self.ask(move |store| store.message(&account, id)).await
    }

    /// The senders and websites whose images are loaded without asking.
    /// # Errors
    /// Reports storage failures.
    pub async fn image_sources(&self) -> Result<std::collections::BTreeSet<String>, Error> {
        self.ask(|store| store.image_sources()).await
    }

    /// Allow the images of a sender or a website, or no longer.
    /// # Errors
    /// Rejects what can be neither, and reports storage failures.
    pub async fn allow_images(&self, source: String, allowed: bool) -> Result<(), Error> {
        self.commit(move |store| store.allow_images(&source, allowed))
            .await
    }
}
