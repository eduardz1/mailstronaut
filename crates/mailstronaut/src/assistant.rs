//! What an assistant on this computer, such as Claude Code, may do with the mail: find it, read it
//! and leave a draft. There is nothing here that sends, moves, deletes or marks as read.
//!
//! The assistant starts `mailstronaut mcp`, which speaks the Model Context Protocol and passes
//! each question on to the running application, because only that has the mail open.

mod server;

use std::{
    fmt::Write as _,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use chrono::{Days, NaiveDate, TimeZone as _};
use chrono_tz::Tz;
use mailstronaut_config::{Account, Config};
use mailstronaut_core::{
    mime::{Mailbox, Projection},
    reply,
    store::{
        browse::{Scope, SearchFilter},
        conversations::Summary,
        outbox::Draft,
    },
    worker::Handle,
};
use mailstronaut_mail::{compose, page};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tokio::runtime::Runtime;

use crate::indexes::{self, Indexes};
pub use server::run;

/// The most characters of mail in one answer, which has to fit what an assistant can take in.
const MOST_TEXT: usize = 60_000;
/// How long a search waits for mail that has arrived but is not in the index of words yet.
const INDEXING: Duration = Duration::from_secs(3);

/// One question, on its way to the running application.
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Request {
    Search(Search),
    Attention,
    Read(Read),
    Drafts,
    Draft(Write),
}

/// Which mail to look for.
#[derive(Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct Search {
    /// A few words to look for, rather than a whole question. Mail that is about it in other
    /// words or another language is found as well, and marked `related`. "Quotes" ask for exact
    /// words. Leave it out to list the newest mail.
    query: String,
    /// Part of the sender's name or address.
    sender: Option<String>,
    /// The first day, such as 2026-12-01.
    since: Option<String>,
    /// The last day, such as 2026-12-31.
    until: Option<String>,
    /// Only this account, as named in the results.
    account: Option<String>,
    /// How many conversations at most: 20 unless given, up to 100.
    limit: Option<u32>,
}

/// Which conversation to read.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
struct Read {
    /// `message` of a search result.
    message: String,
}

/// A message to prepare, or a change to one that is being written.
#[derive(Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct Write {
    /// The whole text, without signature or quotation: those are added. Plain text; a line
    /// that starts with "- " is a list item.
    text: String,
    /// `draft` of a message being written, to put this text in place of what it says. Fields
    /// left out stay as they are.
    draft: Option<String>,
    /// `message` of the mail to answer. Recipients and subject then follow from it.
    reply_to: Option<String>,
    /// Answer everybody the mail went to, not only the sender.
    reply_all: bool,
    /// The recipients of a new message, separated by commas.
    to: Option<String>,
    /// Who gets a copy, separated by commas.
    cc: Option<String>,
    /// The subject of a new message.
    subject: Option<String>,
    /// The account to write a new message from, as named in search results.
    account: Option<String>,
}

/// A conversation in a list.
#[derive(Serialize)]
struct Found {
    message: String,
    account: String,
    from: String,
    subject: String,
    date: String,
    preview: String,
    messages: u32,
    unread: u32,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    files: bool,
    /// Found by what it is about rather than by its words.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    related: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    deadline: Option<String>,
}

/// One message of a conversation being read.
#[derive(Serialize)]
struct Letter {
    message: String,
    from: String,
    to: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    cc: String,
    subject: String,
    date: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    files: Vec<String>,
    text: String,
}

/// A message the user is writing.
#[derive(Serialize)]
struct Unsent {
    draft: String,
    to: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    cc: String,
    subject: String,
    text: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    answers: String,
}

impl Change {
    fn fields(&self, draft: &mut Draft) {
        let content = &mut draft.content;
        for (field, given) in [
            (&mut content.to, &self.to),
            (&mut content.cc, &self.cc),
            (&mut content.subject, &self.subject),
        ] {
            if let Some(given) = given {
                field.clone_from(given);
            }
        }
    }
}

struct Access {
    config: Arc<Config>,
    store: Handle,
}

struct Inner {
    access: Mutex<Option<Access>>,
    indexes: Indexes,
    runtime: Arc<Runtime>,
    drafts: async_channel::Sender<Prepared>,
}

/// A draft an assistant left or changed, to be shown.
#[derive(Clone)]
pub struct Prepared {
    pub account: String,
    pub id: String,
    /// What the draft should say from now on. The editor does this, so that it can be undone.
    pub change: Option<Change>,
}

/// New content for a message being written. What is absent stays.
#[derive(Clone)]
pub struct Change {
    pub text: String,
    pub to: Option<String>,
    pub cc: Option<String>,
    pub subject: Option<String>,
}

/// Answers assistants, for as long as the configuration allows it.
#[derive(Clone)]
pub struct Desk(Arc<Inner>);

impl Desk {
    /// Every draft that is left arrives at the receiver.
    pub fn new(
        runtime: Arc<Runtime>,
        indexes: Indexes,
    ) -> (Self, async_channel::Receiver<Prepared>) {
        let (drafts, prepared) = async_channel::bounded(8);
        let desk = Self(Arc::new(Inner {
            access: Mutex::new(None),
            indexes,
            runtime,
            drafts,
        }));
        (desk, prepared)
    }

    /// Use this declaration from now on.
    pub fn configure(&self, config: &Arc<Config>, store: Option<Handle>) {
        let access = store.map(|store| Access {
            config: config.clone(),
            store,
        });
        *self.0.access.lock().unwrap_or_else(PoisonError::into_inner) = access;
    }

    /// Answer in JSON, or say in a sentence why not.
    pub async fn ask(&self, request: String) -> Result<String, String> {
        let desk = self.clone();
        // The session bus calls from its own threads, and the mail needs those of the runtime.
        self.0
            .runtime
            .spawn(async move { desk.answer(&request).await })
            .await
            .map_err(|_| "Mailstronaut could not answer.".to_owned())?
    }

    async fn answer(&self, request: &str) -> Result<String, String> {
        let request = serde_json::from_str(request)
            .map_err(|_| "This version of Mailstronaut does not know that question.")?;
        let (config, store) = self
            .0
            .access
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .map(|access| (access.config.clone(), access.store.clone()))
            .ok_or("Mailstronaut has not opened the mail yet. Try again in a moment.")?;
        if !config.assistants.enabled {
            return Err("Mailstronaut does not let assistants read mail. The user can allow it in Settings, under Assistants.".into());
        }
        let desk = Work {
            zone: crate::mailbox::dates::local_zone(config.time_zone.as_deref())
                .parse()
                .unwrap_or(Tz::UTC),
            config,
            store,
            indexes: &self.0.indexes,
        };
        match request {
            Request::Search(search) => json(&desk.search(search).await?),
            Request::Attention => json(&desk.attention().await?),
            Request::Read(read) => json(&desk.read(&read.message).await?),
            Request::Drafts => json(&desk.drafts().await?),
            Request::Draft(write) => {
                let (draft, change) = desk.write(write).await?;
                let left = serde_json::json!({
                    "draft": name(&draft),
                    "from": draft.content.from,
                    "to": draft.content.to,
                    "cc": draft.content.cc,
                    "subject": draft.content.subject,
                    "next": "It is open in Mailstronaut, where the user can change it and press Send.",
                });
                let prepared = Prepared {
                    account: draft.account,
                    id: draft.id,
                    change,
                };
                self.0
                    .drafts
                    .try_send(prepared)
                    .map_err(|_| "Mailstronaut is busy with other drafts. Try again.")?;
                json(&left)
            }
        }
    }
}

fn json(answer: &impl Serialize) -> Result<String, String> {
    serde_json::to_string(answer).map_err(|_| "Mailstronaut could not answer.".into())
}

/// How an assistant names a draft.
fn name(draft: &Draft) -> String {
    format!("{}/{}", draft.account, draft.id)
}

/// A field on one line, if it was given at all.
fn field(given: Option<String>) -> Option<String> {
    let given = given?.replace(char::is_control, " ").trim().to_owned();
    (!given.is_empty()).then_some(given)
}

/// One question being answered.
struct Work<'a> {
    config: Arc<Config>,
    store: Handle,
    zone: Tz,
    indexes: &'a Indexes,
}

impl Work<'_> {
    fn account(&self, name: &str) -> Result<&Account, String> {
        let known = |account: &&Account| account.id == name || account.address == name;
        self.config.accounts.iter().find(known).ok_or_else(|| {
            let names: Vec<&str> = self
                .config
                .accounts
                .iter()
                .map(|account| account.id.as_str())
                .collect();
            format!(
                "There is no account {name}. The accounts are {}.",
                names.join(", ")
            )
        })
    }

    /// The account and number behind the name a message has in results.
    fn message(&self, name: &str) -> Result<(&Account, i64), String> {
        let (account, id) = name
            .rsplit_once('/')
            .and_then(|(account, id)| Some((account, id.parse().ok()?)))
            .ok_or("That is not a message. Use `message` from a search result.")?;
        Ok((self.account(account)?, id))
    }

    fn accounts(&self) -> Vec<String> {
        let accounts = self.config.accounts.iter();
        accounts.map(|account| account.id.clone()).collect()
    }

    fn date(&self, timestamp: i64) -> String {
        chrono::DateTime::from_timestamp(timestamp, 0).map_or_else(String::new, |date| {
            date.with_timezone(&self.zone)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
    }

    /// Midnight at the start of a day, or of the day after it.
    fn day(&self, day: Option<&str>, after: u64) -> Result<Option<i64>, String> {
        let Some(day) = day.filter(|day| !day.is_empty()) else {
            return Ok(None);
        };
        let start = day
            .parse::<NaiveDate>()
            .ok()
            .and_then(|date| date.checked_add_days(Days::new(after)))
            .and_then(|date| {
                let midnight = date.and_hms_opt(0, 0, 0)?;
                self.zone.from_local_datetime(&midnight).earliest()
            })
            .ok_or_else(|| format!("{day} is not a day. Write it like 2026-12-31."))?;
        Ok(Some(start.timestamp()))
    }

    fn found(&self, row: Summary, related: bool) -> Found {
        Found {
            message: format!("{}/{}", row.latest.account, row.latest.id),
            from: match row.recipients {
                Some(recipients) => format!("the user, to {recipients}"),
                None => row.latest.sender,
            },
            subject: row.latest.subject,
            date: self.date(row.latest.received_at),
            preview: row.latest.preview,
            messages: row.cached_messages.max(1),
            unread: row.unread,
            files: row.files,
            account: row.latest.account,
            related,
            deadline: None,
        }
    }

    async fn search(&self, search: Search) -> Result<Vec<Found>, String> {
        let accounts = match search.account.as_deref().filter(|name| !name.is_empty()) {
            Some(name) => vec![self.account(name)?.id.clone()],
            None => self.accounts(),
        };
        let filter = SearchFilter {
            received_from: self.day(search.since.as_deref(), 0)?,
            received_before: self.day(search.until.as_deref(), 1)?,
            sender: search.sender.unwrap_or_default(),
        };
        let limit = usize::try_from(search.limit.unwrap_or(20).clamp(1, 100)).unwrap_or(20);
        let query = search.query.trim().replace(char::is_control, " ");
        let words = self.indexes.words(&self.store);
        if let Some(words) = &words
            && !query.is_empty()
        {
            let mut progress = words.progress();
            let ready = progress.wait_for(|queued| *queued == Some(0));
            _ = tokio::time::timeout(INDEXING, ready).await;
        }
        let (rows, _) = indexes::conversation_rows(
            &self.store,
            words.as_ref(),
            accounts.clone(),
            Scope::Kept,
            query.clone(),
            None,
            filter.clone(),
        )
        .await?;
        let mut found: Vec<Found> = rows
            .into_iter()
            .take(limit)
            .map(|row| self.found(row, false))
            .collect();
        if indexes::related_intent(&query)
            && let Some(meaning) = self.indexes.meaning(&self.store)
            && let Some(related) =
                indexes::related(&self.store, &meaning, accounts, Scope::Kept, query, filter).await
        {
            // Words that are common in one language crowd out what was meant, so some of the
            // list is always for mail that is about it.
            let known: Vec<String> = found.iter().map(|row| row.message.clone()).collect();
            let related: Vec<Found> = related
                .into_iter()
                .map(|row| self.found(row, true))
                .filter(|row| !known.contains(&row.message))
                .take(limit)
                .collect();
            found.truncate(limit - related.len().min(limit / 2));
            found.extend(related);
            found.truncate(limit);
        }
        Ok(found)
    }

    async fn attention(&self) -> Result<Vec<Found>, String> {
        let items = self
            .store
            .priority_items(self.accounts(), chrono::Utc::now().timestamp(), 100)
            .await
            .map_err(|error| error.to_string())?;
        if items.is_empty() {
            return Ok(Vec::new());
        }
        let ids = items.iter().map(|item| item.id).collect();
        let rows = self
            .store
            .ranked_conversation_page(self.accounts(), Scope::Inbox, ids, None, 100)
            .await
            .map_err(|error| error.to_string())?;
        Ok(rows
            .into_iter()
            .map(|row| {
                let item = items.iter().find(|item| item.id == row.latest.id);
                Found {
                    deadline: item.and_then(|item| item.due.clone()),
                    ..self.found(row, false)
                }
            })
            .collect())
    }

    async fn read(&self, name: &str) -> Result<Vec<Letter>, String> {
        let (account, id) = self.message(name)?;
        let members = self
            .store
            .conversation_messages(account.id.clone(), id)
            .await
            .map_err(|_| "That message is not on this computer any more.")?;
        let mut left = MOST_TEXT;
        let mut messages = Vec::new();
        // When there is not room for all, the one asked for goes first and then the newest.
        let mut order: Vec<usize> = (0..members.len()).rev().collect();
        order.sort_by_key(|index| members[*index].id != id);
        for index in order {
            let member = &members[index];
            let Ok(mail) = self.store.message(account.id.clone(), member.id).await else {
                continue;
            };
            let mut text = text(&mail, index == 0);
            if text.len() > left {
                text.truncate(text.floor_char_boundary(left));
                text.push_str(if text.is_empty() {
                    "[Left out for length. Ask for this message to read it.]"
                } else {
                    " [Cut here for length.]"
                });
            }
            left = left.saturating_sub(text.len());
            messages.push((
                index,
                Letter {
                    message: format!("{}/{}", account.id, member.id),
                    from: people(&mail.headers.from),
                    to: people(&mail.headers.to),
                    cc: people(&mail.headers.cc),
                    subject: mail.headers.subject.clone().unwrap_or_default(),
                    date: self.date(member.received_at),
                    files: mail
                        .listed_attachments()
                        .iter()
                        .map(|(_, file)| file.file_name())
                        .collect(),
                    text,
                },
            ));
        }
        messages.sort_by_key(|(index, _)| *index);
        Ok(messages.into_iter().map(|(_, message)| message).collect())
    }

    async fn drafts(&self) -> Result<Vec<Unsent>, String> {
        let drafts = self
            .store
            .drafts(self.accounts())
            .await
            .map_err(|error| error.to_string())?;
        let mut unsent = Vec::new();
        for draft in drafts.into_iter().take(20) {
            // It may be sent or discarded meanwhile.
            let Ok(draft) = self.store.draft(draft.account, draft.id).await else {
                continue;
            };
            let quote = draft.content.quote.chars().take(1000);
            unsent.push(Unsent {
                draft: name(&draft),
                answers: quote.collect(),
                text: reply::own_text(&draft.content.body).to_owned(),
                to: draft.content.to,
                cc: draft.content.cc,
                subject: draft.content.subject,
            });
        }
        Ok(unsent)
    }

    /// The draft as it will be, and what the editor has to change in it unless it is new.
    async fn write(&self, write: Write) -> Result<(Draft, Option<Change>), String> {
        let text: String = write
            .text
            .replace("\r\n", "\n")
            .chars()
            .filter(|letter| !letter.is_control() || matches!(letter, '\n' | '\t'))
            .collect();
        let text = text.trim();
        if text.is_empty() {
            return Err("The draft has no text.".into());
        }
        let (to, cc, subject) = (field(write.to), field(write.cc), field(write.subject));
        if let Some(name) = field(write.draft) {
            let (account, id) = name
                .rsplit_once('/')
                .ok_or("That is not a draft. Use `draft` from read_drafts or write_draft.")?;
            let account = self.account(account)?.id.clone();
            let mut draft = self
                .store
                .draft(account, id.to_owned())
                .await
                .map_err(|_| "That draft is gone. The user may have sent it.")?;
            let change = Change {
                text: list(text),
                to,
                cc,
                subject,
            };
            change.fields(&mut draft);
            return Ok((draft, Some(change)));
        }
        let (account, mut draft) = if let Some(name) = field(write.reply_to) {
            let (account, id) = self.message(&name)?;
            let mail = self
                .store
                .message(account.id.clone(), id)
                .await
                .map_err(|_| "That message is not on this computer any more.")?;
            let kind = if write.reply_all {
                reply::Kind::ReplyAll
            } else {
                reply::Kind::Reply
            };
            let draft = reply::prepare(account, &self.config.accounts, &mail, kind)
                .map_err(|error| error.to_string())?;
            (account, draft)
        } else {
            let account = match field(write.account) {
                Some(name) => self.account(&name)?,
                None => self.config.accounts.first().ok_or("There is no account.")?,
            };
            let from = compose::sender(&account.address, &account.display_name)
                .map_err(|_| "The account has no usable address.")?;
            (account, Draft::new(account.id.clone(), from))
        };
        let change = Change {
            text: list(text),
            to,
            cc,
            subject,
        };
        change.fields(&mut draft);
        draft.content.body = change.text;
        draft
            .content
            .body
            .push_str(&reply::with_signature("", account.signature.as_deref()));
        if draft.content.body.len() + draft.content.quote.len() > compose::MAX_BODY_BYTES {
            return Err("The draft is too long.".into());
        }
        self.store
            .save_draft(draft.clone())
            .await
            .map_err(|_| "The draft could not be saved.")?;
        Ok((draft, None))
    }
}

/// The text as the composer has it, where a list item starts with a bullet.
fn list(text: &str) -> String {
    let lines = text.split('\n').map(|line| {
        let words = line.trim_start();
        let indent = &line[..line.len() - words.len()];
        words
            .strip_prefix("- ")
            .or_else(|| words.strip_prefix("* "))
            .map_or_else(|| line.to_owned(), |item| format!("{indent}• {item}"))
    });
    lines.collect::<Vec<_>>().join("\n")
}

/// What a message says. All but the first of a conversation leave out what they quote.
fn text(mail: &Projection, first: bool) -> String {
    if mail.status.encrypted_unsupported {
        return "[This message is encrypted and cannot be read.]".into();
    }
    let text = mail.readable_text().unwrap_or_default();
    let text = if first {
        text
    } else {
        page::written(&text).into_owned().into()
    };
    // A page has lines of nothing but its layout.
    let mut result = String::new();
    let mut empty = 0;
    for line in text.lines().map(str::trim_end) {
        if line.trim().is_empty() {
            empty += 1;
            continue;
        }
        if !result.is_empty() {
            result.push_str(if empty > 0 { "\n\n" } else { "\n" });
        }
        empty = 0;
        result.push_str(line);
    }
    result
}

fn people(people: &[Mailbox]) -> String {
    let mut shown = String::new();
    for person in people {
        if !shown.is_empty() {
            shown.push_str(", ");
        }
        let address = person.address.as_deref().unwrap_or_default();
        _ = match person.name.as_deref().filter(|name| !name.is_empty()) {
            Some(name) => write!(shown, "{name} <{address}>"),
            None => write!(shown, "{address}"),
        };
    }
    shown
}

#[cfg(test)]
mod tests;
