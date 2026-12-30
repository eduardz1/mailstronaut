//! Whether mail that a list or a website passes on is meant for the reader.

use rusqlite::{OptionalExtension as _, params};

use super::{Error, Store};
use crate::mime::notice::{Notice, Personal, mentions};

/// So many messages of a conversation are read again to see whose it is.
const EARLIER: u32 = 20;

/// Who reads the mail of an account.
#[derive(Clone, Debug, Default)]
pub struct Reader {
    /// Everything they are written to at, in small letters.
    pub addresses: Vec<String>,
    /// Their name, as it is in their own mail.
    pub name: String,
}

impl Reader {
    /// Whoever this account is configured for.
    #[must_use]
    pub fn of(account: &mailstronaut_config::Account) -> Self {
        let addresses = core::iter::once(&account.address).chain(&account.aliases);
        Self {
            addresses: addresses.map(|address| address.to_lowercase()).collect(),
            name: account.display_name.to_lowercase(),
        }
    }

    /// Whether this is one of their addresses.
    #[must_use]
    pub fn is(&self, address: Option<&str>) -> bool {
        address.is_some_and(|address| self.addresses.contains(&address.to_lowercase()))
    }

    /// One word may be a label for the account, or the name of somebody else as well.
    fn is_named(&self, text: &str) -> bool {
        self.name.split_whitespace().count() > 1 && text.to_lowercase().contains(&self.name)
    }
}

/// A message in a conversation of several people.
pub(super) struct Letter<'a> {
    pub id: i64,
    pub notice: &'a Notice,
    /// Its readable text.
    pub text: &'a str,
    /// The addresses in To and Cc.
    pub to: Vec<&'a str>,
}

impl Store {
    /// Why this message is for the reader themselves, if it is. Mail that nobody passed on is
    /// not asked about here, as it always is.
    pub(super) fn personal(
        &self,
        account: &str,
        reader: &Reader,
        letter: &Letter<'_>,
    ) -> Result<Option<Personal>, Error> {
        let notice = letter.notice;
        if !notice.conversation || notice.robot {
            return Ok(None);
        }
        let written = mailstronaut_mail::page::written(letter.text);
        let called = mentions(&written, &notice.handles);
        match notice.reason {
            // It stays on all that follows, so what is written has to say it again.
            Some(Personal::Mentioned) if !notice.handles.is_empty() && !called => {}
            Some(reason) => return Ok(Some(reason)),
            None => {}
        }
        if called || reader.is_named(&written) {
            return Ok(Some(Personal::Mentioned));
        }
        let direct = letter.to.iter().any(|address| reader.is(Some(address)));
        let listed = notice.list.as_ref().is_some_and(|list| {
            (letter.to.iter()).any(|address| address.eq_ignore_ascii_case(list))
        });
        if direct && listed {
            return Ok(Some(Personal::Addressed));
        }
        let Some(parent) = self.parent(letter.id)? else {
            return Ok(None);
        };
        let answered =
            self.is_own(account, &parent)? || self.was_given(account, letter.id, &parent)?;
        Ok(answered.then_some(Personal::Answered))
    }

    /// The Message-ID of what a message answers.
    pub(super) fn parent(&self, message: i64) -> Result<Option<String>, Error> {
        let parent = self
            .connection
            .prepare_cached("SELECT thread_parent FROM messages WHERE id=?1")?
            .query_row([message], |row| row.get(0))
            .optional()?;
        Ok(parent.flatten())
    }

    /// Whether the reader sent the message with this Message-ID.
    pub(super) fn is_own(&self, account: &str, message: &str) -> Result<bool, Error> {
        Ok(self
            .connection
            .prepare_cached(
                "SELECT EXISTS(SELECT 1 FROM messages m JOIN memberships s ON s.message_id=m.id AND s.account_id=m.account_id
                  JOIN folders f ON f.id=s.folder_id AND f.role='sent' WHERE m.account_id=?1 AND m.message_id=?2)",
            )?
            .query_row(params![account, message], |row| row.get(0))?)
    }

    /// Whether an earlier message in the same place gave the reader something to do.
    fn was_given(&self, account: &str, message: i64, parent: &str) -> Result<bool, Error> {
        let mut query = self.connection.prepare_cached(
            "SELECT blob_hash FROM messages WHERE account_id=?1 AND id<?2 AND (thread_parent=?3 OR message_id=?3)
             ORDER BY id DESC LIMIT ?4",
        )?;
        let earlier = query
            .query_map(params![account, message, parent, EARLIER], |row| row.get(0))?
            .collect::<Result<Vec<String>, _>>()?;
        Ok(earlier.iter().any(|hash| {
            let start = super::blob_start(&self.blobs, hash).unwrap_or_default();
            matches!(
                Notice::of(&start).reason,
                Some(Personal::Assigned | Personal::ReviewAsked)
            )
        }))
    }
}
