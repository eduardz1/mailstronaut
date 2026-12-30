//! New mail in the inbox, sorted once by the rules of its account.

use core::num::NonZeroU32;
use std::collections::BTreeMap;

use mailstronaut_config::{Attention, Rule};
use rusqlite::{OptionalExtension as _, Transaction, TransactionBehavior, params};

use super::{Error, Store, folders, moves::NEW_ARCHIVE, now};
use crate::{
    mime::{
        Headers,
        alike::Alike,
        notice::{Notice, Personal},
        said::Said,
    },
    store::personal::{self, Reader},
};

/// So many messages are read again in one step, so that nobody waits long for the database.
const STEP: usize = 50;

/// When a message was written, and its subject.
pub type Dated = (i64, String);

/// Whose mail is sorted, and how.
#[derive(Clone, Debug, Default)]
pub struct Sorter {
    /// Nothing that is meant for them is marked as read.
    pub reader: Reader,
    /// In the order in which they are looked at.
    pub rules: Vec<Rule>,
}

/// What a rule has done so far.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Used {
    /// How many messages it fitted.
    pub messages: u32,
    /// When it last fitted, in UTC seconds.
    pub last: i64,
}

/// What sorting changed.
#[derive(Debug, Default, Eq, PartialEq)]
pub struct Sorted {
    /// The messages that go to another folder.
    pub moved: Vec<i64>,
    /// How many others got a mark.
    pub marked: u32,
}

impl Sorted {
    /// Add what another step changed.
    pub fn add(&mut self, other: Self) {
        self.moved.extend(other.moved);
        self.marked += other.marked;
    }
}

/// What the rules want for a message.
#[derive(Debug, Default, Eq, PartialEq)]
struct Wish<'a> {
    folder: Option<&'a str>,
    read: bool,
    star: bool,
    attention: Option<bool>,
    fitted: Vec<&'a Rule>,
}

/// Marks add up, and the first rule with a folder is the last that is looked at.
fn wish<'a>(rules: &'a [Rule], said: &Said<'_>) -> Wish<'a> {
    let mut wish = Wish::default();
    for rule in rules {
        if !rule.fits(|field| said.field(field)) {
            continue;
        }
        wish.read |= rule.mark_read;
        wish.star |= rule.star;
        let attention = rule
            .attention
            .map(|attention| attention == Attention::Always);
        wish.attention = wish.attention.or(attention);
        wish.fitted.push(rule);
        wish.folder = rule.move_to.as_deref();
        if wish.folder.is_some() {
            break;
        }
    }
    wish
}

/// How a rule is known where its use is counted. A changed rule is another one.
fn key(rule: &Rule) -> Result<String, Error> {
    Ok(serde_json::to_string(&(
        &rule.conditions,
        rule.any,
        &rule.move_to,
    ))?)
}

/// The name on the server of the folder that a rule means. None if there is no such folder.
fn target(tx: &Transaction<'_>, account: &str, wanted: &str) -> Result<Option<String>, Error> {
    let folders = tx
        .prepare_cached(
            "SELECT id,account_id,name,uidvalidity,is_inbox,role FROM folders WHERE account_id=?1",
        )?
        .query_map([account], folders::read_folder)?
        .collect::<Result<Vec<_>, _>>()?;
    let missing = || {
        let archive = wanted.eq_ignore_ascii_case("archive");
        archive.then(|| NEW_ARCHIVE.to_owned())
    };
    let found = folders::meant(folders.iter(), wanted).map(|folder| folder.name.clone());
    Ok(found.or_else(missing))
}

/// A message in the inbox.
#[derive(Default)]
struct Waiting {
    message: i64,
    folder: i64,
    validity: u32,
    uid: u32,
    hash: String,
    seen: bool,
    starred: bool,
}

/// What rules look at.
struct Letter {
    message: i64,
    headers: Headers,
    start: Vec<u8>,
}

impl Letter {
    fn said<'a>(&'a self, store: &'a Store) -> Said<'a> {
        Said::new(&self.headers, &self.start, || store.text(self.message))
    }
}

impl Sorter {
    /// The rules of an account.
    #[must_use]
    pub fn of(account: &mailstronaut_config::Account) -> Self {
        Self {
            reader: Reader::of(account),
            rules: account.rules.clone(),
        }
    }
}

impl Store {
    /// All that arrives in this inbox from now on is new. What is there already is not, also after the server
    /// numbered it anew.
    ///
    /// # Errors
    /// Reports storage failures.
    pub fn sort_from(&self, folder: i64, next: NonZeroU32) -> Result<(), Error> {
        self.connection.execute(
            "UPDATE folders SET sorted_from=?2 WHERE id=?1 AND is_inbox=1 AND sorted_from IS NULL",
            params![folder, next.get()],
        )?;
        Ok(())
    }

    /// Sort the new mail of an account. Each message is looked at once, whether or not a rule fits, so
    /// one that is put back stays where it is. Returns how many go to another folder.
    ///
    /// Mail whose folder is not there stays in the inbox.
    ///
    /// # Errors
    /// Reports storage failures.
    pub fn sort(&mut self, account: &str, sorter: &Sorter, context: &str) -> Result<u32, Error> {
        let mut moved = 0;
        loop {
            let waiting = self.waiting(account, "m.unsorted=1 AND ?2>=0", 0)?;
            if waiting.is_empty() {
                return Ok(moved);
            }
            let done = self.sort_these(account, sorter, context, &waiting, 0)?;
            moved += u32::try_from(done.moved.len()).unwrap_or(u32::MAX);
        }
    }

    /// Sort some of the mail in the inbox because the user asked for it, however old it is: the
    /// newest below a message, and then below the last of those. Returns where to go on, if there
    /// is more, and what was changed. The server is not told before `not_before`.
    ///
    /// # Errors
    /// Reports storage failures.
    pub fn sort_below(
        &mut self,
        account: &str,
        sorter: &Sorter,
        context: &str,
        below: i64,
        not_before: i64,
    ) -> Result<(Option<i64>, Sorted), Error> {
        let some = self.waiting(account, "m.id<?2", below)?;
        let done = self.sort_these(account, sorter, context, &some, not_before)?;
        Ok((some.last().map(|last| last.message), done))
    }

    /// Let the server know of these moves from this moment on.
    ///
    /// # Errors
    /// Reports storage failures.
    pub fn hold_moves(&mut self, account: &str, moved: &[i64], until: i64) -> Result<(), Error> {
        let tx = self.connection.transaction()?;
        for message in moved {
            tx.prepare_cached(
                "UPDATE pending_moves SET not_before=?3
                 WHERE account_id=?1 AND message_id=?2 AND state='pending' AND attempted=0",
            )?
            .execute(params![account, message, until])?;
        }
        Ok(tx.commit()?)
    }

    /// Take back what sorting moved, but no marks. Returns whether it was early enough for all.
    ///
    /// # Errors
    /// Reports storage failures.
    pub fn undo_sorting(&mut self, account: &str, moved: &[i64]) -> Result<bool, Error> {
        let tx = self.connection.transaction()?;
        let mut all = true;
        for message in moved {
            let undone = tx
                .prepare_cached(
                    "DELETE FROM pending_moves
                     WHERE account_id=?1 AND message_id=?2 AND state='pending' AND attempted=0",
                )?
                .execute(params![account, message])?;
            all &= undone > 0;
        }
        tx.commit()?;
        Ok(all)
    }

    /// The dates and subjects that each of these rules fits among some of the mail in the inbox. It
    /// goes on like [`Self::sort_below`].
    ///
    /// # Errors
    /// Reports storage failures.
    pub fn fitting_below(
        &self,
        account: &str,
        rules: &[Rule],
        below: i64,
    ) -> Result<(Option<i64>, Vec<Vec<Dated>>), Error> {
        let some = self.waiting(account, "m.id<?2", below)?;
        let mut found = vec![Vec::new(); rules.len()];
        for waiting in &some {
            let Ok(letter) = self.letter(waiting) else {
                continue;
            };
            let said = letter.said(self);
            for (rule, found) in rules.iter().zip(&mut found) {
                if rule.fits(|field| said.field(field)) {
                    let headers = &letter.headers;
                    let subject = headers.subject.clone().unwrap_or_default();
                    found.push((headers.date.unwrap_or_default(), subject));
                }
            }
        }
        Ok((some.last().map(|last| last.message), found))
    }

    /// What a message has in common with others, and which of these rules is the first that fits it.
    ///
    /// # Errors
    /// Rejects an unknown message and reports storage failures.
    pub fn alike(
        &self,
        account: &str,
        message: i64,
        rules: &[Rule],
    ) -> Result<(Vec<Alike>, Option<usize>), Error> {
        let hash: String = self.connection.query_row(
            "SELECT blob_hash FROM messages WHERE account_id=?1 AND id=?2",
            params![account, message],
            |row| row.get(0),
        )?;
        let letter = self.letter(&Waiting {
            message,
            hash,
            ..Waiting::default()
        })?;
        let said = letter.said(self);
        let first = (rules.iter()).position(|rule| rule.fits(|field| said.field(field)));
        Ok((Alike::of(&letter.headers, &said), first))
    }

    /// What each of these rules has done.
    ///
    /// # Errors
    /// Reports storage failures.
    pub fn rules_used(&self, account: &str, rules: &[Rule]) -> Result<Vec<Used>, Error> {
        let mut query = self
            .connection
            .prepare_cached("SELECT rule,messages,last FROM rules_used WHERE account_id=?1")?;
        let used = query
            .query_map([account], |row| {
                let used = Used {
                    messages: row.get(1)?,
                    last: row.get(2)?,
                };
                Ok((row.get(0)?, used))
            })?
            .collect::<Result<BTreeMap<String, _>, _>>()?;
        (rules.iter())
            .map(|rule| Ok(used.get(&key(rule)?).copied().unwrap_or_default()))
            .collect()
    }

    fn letter(&self, waiting: &Waiting) -> Result<Letter, Error> {
        let metadata: Option<String> = self
            .connection
            .prepare_cached("SELECT metadata FROM messages WHERE id=?1")?
            .query_row([waiting.message], |row| row.get(0))?;
        let metadata: super::mailbox::Metadata =
            serde_json::from_str(&metadata.ok_or(Error::MissingMessage)?)?;
        Ok(Letter {
            message: waiting.message,
            headers: metadata.headers,
            start: super::blob_start(&self.blobs, &waiting.hash)?,
        })
    }

    fn text(&self, message: i64) -> String {
        self.connection
            .prepare_cached("SELECT body FROM message_search WHERE rowid=?1")
            .and_then(|mut query| query.query_row([message], |row| row.get(0)))
            .unwrap_or_default()
    }

    /// The next few messages in the inbox of which this is so, newest first.
    fn waiting(&self, account: &str, which: &str, than: i64) -> Result<Vec<Waiting>, Error> {
        let mut query = self.connection.prepare_cached(&format!(
            "SELECT m.id,s.folder_id,s.uidvalidity,s.uid,m.blob_hash,s.seen,s.starred FROM messages m
             JOIN effective_memberships s ON s.message_id=m.id AND s.account_id=m.account_id
             JOIN folders f ON f.id=s.folder_id AND f.uidvalidity=s.uidvalidity AND f.is_inbox=1
             WHERE m.account_id=?1 AND {which} ORDER BY m.id DESC LIMIT {STEP}"
        ))?;
        let waiting = query.query_map(params![account, than], |row| {
            Ok(Waiting {
                message: row.get(0)?,
                folder: row.get(1)?,
                validity: row.get(2)?,
                uid: row.get(3)?,
                hash: row.get(4)?,
                seen: row.get(5)?,
                starred: row.get(6)?,
            })
        })?;
        Ok(waiting.collect::<Result<_, _>>()?)
    }

    /// What the rules want for each. One that cannot be read stays where it is, and nobody would
    /// look for what is meant for them among read mail.
    fn wishes<'a>(
        &self,
        account: &str,
        sorter: &'a Sorter,
        these: &'a [Waiting],
    ) -> Result<Vec<(&'a Waiting, Wish<'a>)>, Error> {
        let mut wishes = Vec::new();
        for waiting in these {
            let mut found = Wish::default();
            if !sorter.rules.is_empty()
                && let Ok(letter) = self.letter(waiting)
            {
                found = wish(&sorter.rules, &letter.said(self));
                found.read &= found.attention != Some(true)
                    && self.for_reader(account, sorter, &letter)?.is_none();
            }
            wishes.push((waiting, found));
        }
        Ok(wishes)
    }

    fn for_reader(
        &self,
        account: &str,
        sorter: &Sorter,
        letter: &Letter,
    ) -> Result<Option<Personal>, Error> {
        let headers = &letter.headers;
        let asked = personal::Letter {
            id: letter.message,
            notice: &Notice::of(&letter.start),
            text: &self.text(letter.message),
            to: (headers.to.iter().chain(&headers.cc))
                .filter_map(|one| one.address.as_deref())
                .collect(),
        };
        let personal = self.personal(account, &sorter.reader, &asked)?;
        if personal.is_some() || asked.notice.robot {
            return Ok(personal);
        }
        // An answer from one person to another as well.
        let parent = self.parent(letter.message)?;
        let own = parent.map(|parent| self.is_own(account, &parent));
        Ok(own
            .transpose()?
            .unwrap_or_default()
            .then_some(Personal::Answered))
    }

    fn sort_these(
        &mut self,
        account: &str,
        sorter: &Sorter,
        context: &str,
        these: &[Waiting],
        not_before: i64,
    ) -> Result<Sorted, Error> {
        let wishes = self.wishes(account, sorter, these)?;
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let bound: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM accounts WHERE id=?1 AND imap_context=?2)",
            params![account, context],
            |row| row.get(0),
        )?;
        if !bound {
            return Err(Error::StaleMailbox);
        }
        let mut done = Sorted::default();
        for (waiting, wish) in &wishes {
            tx.execute(
                "UPDATE messages SET unsorted=0 WHERE id=?1",
                [waiting.message],
            )?;
            let marked = mark(&tx, account, context, waiting, wish)?;
            if relocate(&tx, account, context, waiting, wish, not_before)? {
                done.moved.push(waiting.message);
            } else {
                done.marked += u32::from(marked);
            }
        }
        tx.commit()?;
        Ok(done)
    }
}

/// Returns whether the message is now another than before.
fn mark(
    tx: &Transaction<'_>,
    account: &str,
    context: &str,
    waiting: &Waiting,
    wish: &Wish<'_>,
) -> Result<bool, Error> {
    let Waiting {
        message,
        folder,
        validity,
        uid,
        ..
    } = *waiting;
    let mut changed = 0;
    for rule in &wish.fitted {
        tx.execute(
            "INSERT INTO rules_used(account_id,rule,messages,last) VALUES(?1,?2,1,?3)
             ON CONFLICT(account_id,rule) DO UPDATE SET messages=messages+1,last=excluded.last",
            params![account, key(rule)?, now()],
        )?;
    }
    if let Some(attention) = wish.attention {
        changed += tx.execute(
            "UPDATE messages SET attention=?2 WHERE id=?1 AND attention IS NOT ?2",
            params![message, attention],
        )?;
    }
    for (kind, wanted) in [
        ("seen", wish.read && !waiting.seen),
        ("starred", wish.star && !waiting.starred),
    ] {
        if wanted {
            changed += tx.execute(
                "INSERT INTO pending_operations(id,account_id,folder_id,uidvalidity,uid,state,message_id,kind,desired,context)
                 VALUES(?1,?2,?3,?4,?5,'pending',?6,?7,1,?8)
                 ON CONFLICT(account_id,folder_id,uidvalidity,uid,kind) DO NOTHING",
                params![uuid::Uuid::new_v4().to_string(), account, folder, validity, uid, message, kind, context],
            )?;
        }
    }
    if wish.read {
        tx.execute("UPDATE messages SET read_cleared=1 WHERE id=?1", [message])?;
    }
    Ok(changed > 0)
}

/// Returns whether the message goes to another folder.
fn relocate(
    tx: &Transaction<'_>,
    account: &str,
    context: &str,
    waiting: &Waiting,
    wish: &Wish<'_>,
    not_before: i64,
) -> Result<bool, Error> {
    let Waiting {
        message,
        folder,
        validity,
        uid,
        ..
    } = *waiting;
    let Some(wanted) = wish.folder else {
        return Ok(false);
    };
    let Some(destination) = target(tx, account, wanted)? else {
        return Ok(false);
    };
    tx.execute(
        "INSERT INTO pending_moves(id,account_id,message_id,folder_id,uidvalidity,uid,destination,context,state,not_before)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,'pending',?9)
         ON CONFLICT(account_id,folder_id,uidvalidity,uid) DO NOTHING",
        params![uuid::Uuid::new_v4().to_string(), account, message, folder, validity, uid, destination, context, not_before],
    )?;
    Ok(tx
        .query_row(
            "SELECT 1 FROM pending_moves WHERE account_id=?1 AND folder_id=?2 AND uidvalidity=?3 AND uid=?4",
            params![account, folder, validity, uid],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

#[cfg(test)]
mod tests;
