//! Pages of conversations in an inbox, account or folder, and those that match a search.

use super::{Error, Store, folders::Folder, mailbox::Cursor};
use rusqlite::params;
use std::collections::{BTreeMap, HashMap};

/// One explicit local scope. All reads remain restricted to enabled accounts.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub enum Scope {
    /// Configured inbox memberships across enabled accounts.
    #[default]
    Inbox,
    /// Every folder of this account, without Junk and Trash.
    Account(String),
    /// One account-bound opaque server mailbox identity.
    Folder {
        /// Enabled configuration account identity.
        account: String,
        /// Local folder identity belonging to that account.
        folder: i64,
    },
    /// Every folder of every enabled account, without Junk and Trash.
    Kept,
    /// The Junk folders of all enabled accounts.
    Junk,
}
impl Scope {
    /// The one account this is about.
    #[must_use]
    pub fn account(&self) -> Option<&str> {
        match self {
            Self::Account(account) | Self::Folder { account, .. } => Some(account),
            Self::Inbox | Self::Kept | Self::Junk => None,
        }
    }

    /// What a folder `f` must be, for the last of [`Scope::parts`] as this parameter.
    pub(super) fn wanted(parameter: &str) -> String {
        format!(
            "CASE {parameter} WHEN 0 THEN 1 WHEN 1 THEN f.is_inbox=1 WHEN 3 THEN COALESCE(f.role,'')='junk' ELSE COALESCE(f.role,'') NOT IN ('junk','trash') END"
        )
    }

    pub(super) fn parts<'a>(
        &'a self,
        accounts: &[String],
    ) -> Result<(Option<&'a str>, Option<i64>, u8), Error> {
        let (account, folder, wanted) = match self {
            Self::Inbox => (None, None, 1),
            Self::Account(account) => (Some(account.as_str()), None, 2),
            Self::Folder { account, folder } if *folder > 0 => {
                (Some(account.as_str()), Some(*folder), 0)
            }
            Self::Folder { .. } => return Err(Error::InvalidInput),
            Self::Kept => (None, None, 2),
            Self::Junk => (None, None, 3),
        };
        if account.is_some_and(|account| !accounts.iter().any(|enabled| enabled == account)) {
            return Err(Error::InvalidInput);
        }
        Ok((account, folder, wanted))
    }
}

/// Explicit metadata filters, applied to the same original as the text query.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SearchFilter {
    /// Inclusive arrival instant, in UTC seconds.
    pub received_from: Option<i64>,
    /// Exclusive arrival instant, in UTC seconds.
    pub received_before: Option<i64>,
    /// Literal substring of parsed From names/addresses; ASCII case-insensitive.
    pub sender: String,
    /// Only conversations with unread mail in the scope.
    pub unread: bool,
}

impl SearchFilter {
    /// Whether no metadata restriction was requested.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    pub(super) fn validate(&self) -> Result<(), Error> {
        if self.sender.len() > 256
            || self.sender.chars().any(char::is_control)
            || matches!((self.received_from, self.received_before), (Some(from), Some(before)) if from >= before)
        {
            return Err(Error::InvalidInput);
        }
        Ok(())
    }
}

/// The most conversations in one page.
pub const PAGE: u32 = 100;

/// One page of conversations to read.
#[derive(Clone)]
pub struct PageRequest {
    /// Enabled configuration account identities.
    pub accounts: Vec<String>,
    /// Selected account/folder/inbox scope.
    pub scope: Scope,
    /// Words to look for, used only without `hits`.
    pub query: String,
    /// The messages an index has matched. They keep this order, and the page after a cursor
    /// continues from its place in it.
    pub hits: Option<Vec<i64>>,
    /// The content that each of `hits` had in the index. A message that has changed since
    /// keeps its place, but does not match.
    pub sources: Option<BTreeMap<i64, String>>,
    /// Original-level metadata restrictions.
    pub filter: SearchFilter,
    /// A message whose conversation counts as unread, because the reader is just reading it.
    pub reading: Option<i64>,
    /// Last returned original from the previous batch.
    pub after: Option<Cursor>,
    /// How many, at most [`PAGE`].
    pub limit: u32,
}

impl PageRequest {
    /// The newest conversations in `scope`, as many as a page holds.
    #[must_use]
    pub fn newest(accounts: Vec<String>, scope: Scope) -> Self {
        Self {
            accounts,
            scope,
            query: String::new(),
            hits: None,
            sources: None,
            filter: SearchFilter::default(),
            reading: None,
            after: None,
            limit: PAGE,
        }
    }

    /// The hits as `RANKED_PAGE` reads them.
    fn ranked(&self, hits: &[i64]) -> Result<String, Error> {
        #[derive(serde::Serialize)]
        struct Hit<'a> {
            id: i64,
            source: &'a str,
        }
        let Some(sources) = &self.sources else {
            return Ok(serde_json::to_string(hits)?);
        };
        if hits.len() > 1000 || sources.len() > 1000 {
            return Err(Error::InvalidInput);
        }
        let hits = hits
            .iter()
            .map(|id| {
                let source = sources.get(id).ok_or(Error::InvalidInput)?;
                if *id <= 0
                    || source.len() != 64
                    || !source.bytes().all(|byte| byte.is_ascii_hexdigit())
                {
                    return Err(Error::InvalidInput);
                }
                Ok(Hit { id: *id, source })
            })
            .collect::<Result<Vec<_>, Error>>()?;
        Ok(serde_json::to_string(&hits)?)
    }
}

/// Plain whitespace-separated terms, each quoted as an FTS5 phrase. Users do not
/// supply MATCH operators/column selectors. SQLite owns Unicode tokenization.
fn search_expression(input: &str) -> Result<Option<String>, Error> {
    if input.len() > 1024 || input.contains(['\0', '\r', '\n']) {
        return Err(Error::InvalidInput);
    }
    let terms = input.split_whitespace().collect::<Vec<_>>();
    if terms.len() > 32 {
        return Err(Error::InvalidInput);
    }
    Ok((!terms.is_empty()).then(|| {
        terms
            .iter()
            .map(|term| format!("\"{}\"", term.replace('"', "\"\"")))
            .collect::<Vec<_>>()
            .join(" AND ")
    }))
}

/// A message's copies within the requested scope, for a query over `{m}`.
fn scoped_copies(message: &str, account: &str) -> String {
    format!(
        "effective_memberships s JOIN folders f ON f.id=s.folder_id AND f.account_id=s.account_id AND f.uidvalidity=s.uidvalidity
         WHERE s.message_id={message} AND s.account_id={account} AND (?6 IS NULL OR f.id=?6) AND {}",
        Scope::wanted("?8")
    )
}

/// A page with no search: the conversations whose newest in-scope message comes next.
/// Walking messages newest first stops as soon as the page is full, where the complete
/// query has to rank a whole mailbox first. `page_without_a_search_agrees_with_the_complete_query`
/// holds the two together.
///
/// With `unread`, it passes over the conversations without unread mail. Those that have some are
/// looked up at once, as there may be a long way between two of them.
fn browse_page(unread: bool) -> String {
    let scoped = scoped_copies("m.id", "m.account_id");
    let newer = scoped_copies("newer.id", "newer.account_id");
    let own = scoped_copies("p.id", "p.account_id");
    let member = scoped_copies("g.id", "p.account_id");
    let members = "(SELECT other.message_id AS id FROM conversation_members other WHERE other.account_id=p.account_id AND other.conversation_id=p.conversation UNION ALL SELECT p.id WHERE p.conversation IS NULL) g";
    let (waiting, only) = if unread {
        let wanted = Scope::wanted("?8");
        (
            format!("waiting(account_id,id) AS MATERIALIZED (
 SELECT DISTINCT s.account_id,s.message_id FROM effective_memberships s
 JOIN folders f ON f.id=s.folder_id AND f.account_id=s.account_id AND f.uidvalidity=s.uidvalidity
 WHERE s.seen=0 AND s.account_id IN (SELECT value FROM json_each(?1)) AND (?5 IS NULL OR s.account_id=?5) AND (?6 IS NULL OR f.id=?6) AND {wanted}
 UNION SELECT account_id,id FROM messages WHERE id=?13
),
together(id) AS MATERIALIZED (
 SELECT DISTINCT cm.conversation_id FROM waiting w CROSS JOIN conversation_members cm ON cm.account_id=w.account_id AND cm.message_id=w.id
),
"),
            "?12=1 AND CASE WHEN cm.conversation_id IS NULL THEN m.id IN (SELECT id FROM waiting) ELSE cm.conversation_id IN (SELECT id FROM together) END",
        )
    } else {
        (String::new(), "?12=0 AND ?13 IS NULL")
    };
    format!("
WITH {waiting}page AS (
 SELECT m.id,m.account_id,m.subject,m.sender,m.preview,m.received_at,
 cm.conversation_id AS conversation
 FROM messages m INDEXED BY inbox_order
 LEFT JOIN conversation_members cm ON cm.account_id=m.account_id AND cm.message_id=m.id
 WHERE m.account_id IN (SELECT value FROM json_each(?1)) AND (?5 IS NULL OR m.account_id=?5)
 AND ?9 IS NULL AND ?10 IS NULL AND ?11='' AND {only}
 AND (?2 IS NULL OR m.received_at<?2 OR (m.received_at=?2 AND m.id<?3))
 AND EXISTS(SELECT 1 FROM {scoped})
 AND NOT EXISTS(
  SELECT 1 FROM conversation_members other JOIN messages newer ON newer.id=other.message_id
  WHERE other.account_id=cm.account_id AND other.conversation_id=cm.conversation_id
  AND (newer.received_at>m.received_at OR (newer.received_at=m.received_at AND newer.id>m.id))
  AND EXISTS(SELECT 1 FROM {newer}))
 ORDER BY m.received_at DESC,m.id DESC LIMIT ?4
)
SELECT p.id,p.account_id,p.subject,p.sender,p.preview,p.received_at,
 (SELECT MIN(s.seen) FROM {own}),(SELECT MAX(s.starred) FROM {own}),p.conversation,
 CASE WHEN p.conversation IS NULL THEN 1 ELSE (
 SELECT COUNT(*) FROM conversation_members cm WHERE cm.account_id=p.account_id AND cm.conversation_id=p.conversation
 AND EXISTS(SELECT 1 FROM memberships s JOIN folders f ON f.id=s.folder_id AND f.account_id=s.account_id AND f.uidvalidity=s.uidvalidity WHERE s.account_id=cm.account_id AND s.message_id=cm.message_id)) END,
 (SELECT COUNT(*) FROM {members} WHERE EXISTS(SELECT 1 FROM {member} AND s.seen=0)),
 (SELECT COALESCE(MAX(EXISTS(SELECT 1 FROM {member} AND s.starred=1)),0) FROM {members}),
 (SELECT MAX(f.is_inbox) FROM {own}),
 (SELECT COALESCE(MAX(EXISTS(SELECT 1 FROM {member}) AND (SELECT files FROM messages WHERE id=g.id)),0) FROM {members})
FROM page p ORDER BY p.received_at DESC,p.id DESC")
}

/// One conversation page, by how it selects and orders the matching messages.
struct PageQuery {
    hits: &'static str,
    source: &'static str,
    matches: &'static str,
    join: &'static str,
    member_order: &'static str,
    after: &'static str,
    order: &'static str,
}
const LITERAL_PAGE: PageQuery = PageQuery {
    hits: "",
    source: "messages m",
    matches: "CASE WHEN ?7 IS NULL THEN 1 ELSE m.id IN (SELECT rowid FROM message_search WHERE message_search MATCH ?7) END AS matches,0 AS hit_rank",
    join: "",
    member_order: "",
    after: "(?2 IS NULL OR received_at<?2 OR (received_at=?2 AND id<?3))",
    order: "received_at DESC,id DESC",
};
const RANKED_PAGE: PageQuery = PageQuery {
    // Only the hits and their conversations, rather than ranking a whole mailbox.
    hits: "hits(id,hit_rank,expected) AS MATERIALIZED (SELECT COALESCE(json_extract(value,'$.id'),value),key,json_extract(value,'$.source') FROM json_each(?7)),
 wanted(id) AS MATERIALIZED (
  SELECT id FROM hits UNION
  SELECT others.message_id FROM hits h CROSS JOIN messages hit ON hit.id=h.id
  CROSS JOIN conversation_members mine ON mine.account_id=hit.account_id AND mine.message_id=hit.id
  CROSS JOIN conversation_members others ON others.account_id=mine.account_id AND others.conversation_id=mine.conversation_id
 ),",
    source: "wanted w CROSS JOIN messages m ON m.id=w.id",
    matches: "(h.id IS NOT NULL AND (h.expected IS NULL OR h.expected=m.blob_hash)) AS matches,h.hit_rank AS hit_rank",
    join: "LEFT JOIN hits h ON h.id=m.id",
    member_order: "hit_rank ASC,",
    after: "(?2 IS NULL OR hit_rank>COALESCE((SELECT hit_rank FROM hits WHERE id=?3),-1))",
    order: "hit_rank ASC",
};
impl PageQuery {
    fn sql(&self) -> String {
        let wanted = Scope::wanted("?8");
        format!("
WITH {hits}inbox AS (
 SELECT m.id,m.account_id,m.subject,m.sender,m.preview,m.received_at,m.files,MIN(s.seen) AS seen,MAX(s.starred) AS starred,MAX(f.is_inbox) AS inbox,
 ((?9 IS NULL OR m.received_at>=?9) AND (?10 IS NULL OR m.received_at<?10)
 AND CASE WHEN ?11='' THEN 1 ELSE instr(lower({sender_text}),lower(?11))>0 END) AND {matches}
 FROM {source} JOIN effective_memberships s ON s.message_id=m.id AND s.account_id=m.account_id
 JOIN folders f ON f.id=s.folder_id AND f.account_id=s.account_id AND f.uidvalidity=s.uidvalidity
 {join}
 WHERE m.account_id IN (SELECT value FROM json_each(?1))
 AND (?5 IS NULL OR m.account_id=?5) AND (?6 IS NULL OR f.id=?6)
 AND {wanted} GROUP BY m.id
), tagged AS (
 SELECT i.*,cm.conversation_id AS conversation,COALESCE(cm.conversation_id,-i.id) AS group_key
 FROM inbox i LEFT JOIN conversation_members cm ON cm.account_id=i.account_id AND cm.message_id=i.id
), ranked AS (
 SELECT *,SUM(NOT seen) OVER(PARTITION BY account_id,group_key) AS unread_count,
 MAX(starred) OVER(PARTITION BY account_id,group_key) AS thread_starred,
 COALESCE(MAX(files) OVER(PARTITION BY account_id,group_key),0) AS thread_files,
 MAX(matches) OVER(PARTITION BY account_id,group_key) AS any_match,
 MAX(id IS ?13) OVER(PARTITION BY account_id,group_key) AS reading,
 ROW_NUMBER() OVER(PARTITION BY account_id,group_key ORDER BY matches DESC,{member_order}received_at DESC,id DESC) AS position FROM tagged
)
SELECT id,account_id,subject,sender,preview,received_at,seen,starred,conversation,
 CASE WHEN conversation IS NULL THEN 1 ELSE (
 SELECT COUNT(*) FROM conversation_members cm WHERE cm.account_id=r.account_id AND cm.conversation_id=r.conversation
 AND EXISTS(SELECT 1 FROM memberships s JOIN folders f ON f.id=s.folder_id AND f.account_id=s.account_id AND f.uidvalidity=s.uidvalidity WHERE s.account_id=cm.account_id AND s.message_id=cm.message_id)) END,
 unread_count,thread_starred,inbox,thread_files FROM ranked r
WHERE position=1 AND any_match=1 AND (?12=0 OR unread_count>0 OR reading) AND {after}
ORDER BY {order} LIMIT ?4",
            hits = self.hits,
            source = self.source,
            matches = self.matches,
            join = self.join,
            member_order = self.member_order,
            after = self.after,
            order = self.order,
            sender_text = super::search::SENDER_TEXT,
        )
    }
}

/// Forget the folders that are not in this list, and count the moves that lead to one.
fn forget_unlisted(
    tx: &rusqlite::Transaction<'_>,
    account: &str,
    listed: &str,
) -> rusqlite::Result<usize> {
    for (table, folder) in [
        ("pending_moves", "folder_id"),
        ("pending_operations", "folder_id"),
        ("memberships", "folder_id"),
        ("folders", "id"),
    ] {
        tx.execute(
            &format!(
                "DELETE FROM {table} WHERE account_id=?1 AND {folder} IN (
                   SELECT id FROM folders WHERE account_id=?1 AND name NOT IN (SELECT value FROM json_each(?2)))"
            ),
            params![account, listed],
        )?;
    }
    tx.execute(
        "DELETE FROM pending_moves WHERE account_id=?1 AND destination<>'' AND destination NOT IN (SELECT value FROM json_each(?2))",
        params![account, listed],
    )
}

fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 4096 && !name.contains(['\0', '\r', '\n'])
}

impl Store {
    /// Remember selectable mailboxes from a successful authenticated LIST. Only the configured
    /// inbox participates in the unified inbox after discovery. A folder which is no longer
    /// listed is forgotten with the places of its messages, like a message that is gone from
    /// a folder. The originals stay. A list without the inbox is not trusted that far.
    ///
    /// Returns how many moves were given up because the folder they lead to is gone.
    /// # Errors
    /// Rejects invalid/excessive names and storage failures. Caller binds the
    /// authenticated mailbox context first; this API never authenticates itself.
    pub fn remember_folders(
        &mut self,
        account: &str,
        names: &[String],
        inbox: &str,
    ) -> Result<usize, Error> {
        if names.len() > 4096
            || names.iter().map(String::len).sum::<usize>() > 4 * 1024 * 1024
            || !valid_name(inbox)
            || names.iter().any(|name| !valid_name(name))
        {
            return Err(Error::InvalidInput);
        }
        let tx = self.connection.transaction()?;
        tx.execute(
            "UPDATE folders SET is_inbox=0 WHERE account_id=?1",
            [account],
        )?;
        for name in names {
            let is_inbox = name == inbox
                || (inbox.eq_ignore_ascii_case("INBOX") && name.eq_ignore_ascii_case("INBOX"));
            tx.execute("INSERT INTO folders(account_id,name,is_inbox) VALUES(?1,?2,?3) ON CONFLICT(account_id,name) DO UPDATE SET is_inbox=excluded.is_inbox",params![account,name,is_inbox])?;
        }
        let whole: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM folders WHERE account_id=?1 AND is_inbox=1)",
            [account],
            |row| row.get(0),
        )?;
        let given_up = if whole {
            forget_unlisted(&tx, account, &serde_json::to_string(names)?)?
        } else {
            0
        };
        tx.commit()?;
        Ok(given_up)
    }
    /// Enumerate at most 4096 known folders, including discovered uncached ones.
    /// Wire names are display text only and never filesystem paths.
    /// # Errors
    /// Rejects excessive selection/results and storage failures.
    pub fn folders(&self, accounts: &[String]) -> Result<Vec<Folder>, Error> {
        if accounts.len() > 256 {
            return Err(Error::InvalidInput);
        }
        let mut query=self.connection.prepare_cached("SELECT id,account_id,name,uidvalidity,is_inbox,role FROM folders WHERE account_id IN (SELECT value FROM json_each(?1)) ORDER BY account_id,is_inbox DESC,CASE role WHEN 'sent' THEN 0 WHEN 'drafts' THEN 1 WHEN 'archive' THEN 2 WHEN 'junk' THEN 3 WHEN 'trash' THEN 4 ELSE 5 END,name LIMIT 4097")?;
        let rows = query
            .query_map(
                [serde_json::to_string(accounts)?],
                super::folders::read_folder,
            )?
            .collect::<Result<Vec<_>, _>>()?;
        if rows.len() > 4096 {
            return Err(Error::InvalidInput);
        }
        Ok(rows)
    }

    /// Unread messages per folder as the user currently sees them: a pending read
    /// counts as read, and a message being moved away no longer counts.
    /// # Errors
    /// Rejects excessive account lists and storage failures.
    pub fn unread_counts(&self, accounts: &[String]) -> Result<Vec<(i64, u32)>, Error> {
        if accounts.len() > 256 {
            return Err(Error::InvalidInput);
        }
        let mut query = self.connection.prepare_cached(
            "SELECT f.id,COUNT(*) FROM effective_memberships s
             JOIN folders f ON f.id=s.folder_id AND f.account_id=s.account_id AND f.uidvalidity=s.uidvalidity
             WHERE s.seen=0 AND s.account_id IN (SELECT value FROM json_each(?1))
             GROUP BY f.id",
        )?;
        query
            .query_map([serde_json::to_string(accounts)?], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()
            .map_err(Error::from)
    }

    /// Page local conversations in a configured inbox/account/folder scope. A search or
    /// filter opens the matching member, while counts describe the complete selected scope.
    /// Search never calls mail transports or accesses remote data.
    /// # Errors
    /// Rejects disabled accounts, foreign folders, invalid queries, filters, revisions and
    /// page limits, and storage errors.
    pub fn conversation_page(
        &self,
        request: &PageRequest,
    ) -> Result<Vec<super::conversations::Summary>, Error> {
        request.filter.validate()?;
        let (statement, search) = match &request.hits {
            Some(hits) if hits.is_empty() => return Ok(Vec::new()),
            Some(hits) => (RANKED_PAGE.sql(), Some(request.ranked(hits)?)),
            None => {
                let search = search_expression(&request.query)?;
                let unread = request.filter.unread;
                let others = SearchFilter {
                    unread: false,
                    ..request.filter.clone()
                };
                if search.is_none() && others.is_empty() {
                    (browse_page(unread), None)
                } else {
                    (LITERAL_PAGE.sql(), search)
                }
            }
        };
        self.page(request, &statement, search.as_deref())
    }

    fn page(
        &self,
        request: &PageRequest,
        statement: &str,
        search: Option<&str>,
    ) -> Result<Vec<super::conversations::Summary>, Error> {
        let PageRequest {
            accounts,
            scope,
            filter,
            reading,
            after,
            limit,
            ..
        } = request;
        if accounts.len() > 256 || !(1..=PAGE).contains(limit) {
            return Err(Error::InvalidInput);
        }
        let (account, folder, inbox_only) = scope.parts(accounts)?;
        if let Some(folder) = folder {
            let known: bool = self.connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM folders WHERE account_id=?1 AND id=?2)",
                params![account, folder],
                |row| row.get(0),
            )?;
            if !known {
                return Err(Error::InvalidInput);
            }
        }
        let selected = serde_json::to_string(accounts)?;
        let mut statement = self.connection.prepare_cached(statement)?;
        let mut rows = statement
            .query_map(
                params![
                    selected,
                    after.map(|cursor| cursor.received_at),
                    after.map(|cursor| cursor.message_id),
                    limit,
                    account,
                    folder,
                    search,
                    inbox_only,
                    filter.received_from,
                    filter.received_before,
                    filter.sender,
                    filter.unread,
                    reading.filter(|_| filter.unread)
                ],
                |row| {
                    Ok(super::conversations::Summary {
                        latest: {
                            let mut message = super::mailbox::read_summary(row)?;
                            message.inbox = row.get(12)?;
                            message
                        },
                        conversation: row.get(8)?,
                        cached_messages: row.get(9)?,
                        unread: row.get(10)?,
                        starred: row.get(11)?,
                        files: row.get(13)?,
                        recipients: None,
                    })
                },
            )?
            .collect::<Result<Vec<_>, _>>()?;
        self.name_recipients(folder, &mut rows)?;
        Ok(rows)
    }

    /// Add the addresses, and in a Sent or Drafts folder who the mail is for: all of it is from
    /// the reader.
    fn name_recipients(
        &self,
        folder: Option<i64>,
        rows: &mut [super::conversations::Summary],
    ) -> Result<(), Error> {
        let outgoing: bool = self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM folders WHERE id=?1 AND role IN ('sent','drafts'))",
            [folder],
            |row| row.get(0),
        )?;
        self.address(rows.iter_mut().map(|row| &mut row.latest), outgoing)?;
        if !outgoing {
            return Ok(());
        }
        let ids: Vec<_> = rows.iter().map(|row| row.latest.id).collect();
        let mut query = self.connection.prepare_cached(
            "SELECT m.id,(SELECT group_concat(name,', ') FROM (
               SELECT COALESCE(json_extract(person.value,'$.name'),json_extract(person.value,'$.address')) AS name
               FROM json_each(m.metadata,'$.headers.to') person ORDER BY person.key LIMIT 8))
             FROM messages m WHERE m.id IN (SELECT value FROM json_each(?1)) AND json_valid(m.metadata)",
        )?;
        let mut found = query
            .query_map([serde_json::to_string(&ids)?], |found| {
                Ok((found.get(0)?, found.get(1)?))
            })?
            .collect::<Result<HashMap<i64, Option<String>>, _>>()?;
        for row in rows {
            row.recipients = found.remove(&row.latest.id).flatten();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
