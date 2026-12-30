//! What an assistant can ask, and what it gets back. The comments on the questions are what
//! the assistant is told about them.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// One question, on its way to the running application.
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Request {
    Search(Search),
    Attention,
    Read(Read),
    Drafts,
    Draft(Write),
}

/// Which mail to look for.
#[derive(Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
pub(super) struct Search {
    /// A few words to look for, rather than a whole question. Mail that is about it in other
    /// words or another language is found as well, and marked `related`. "Quotes" ask for exact
    /// words. Leave it out to list the newest mail.
    pub(super) query: String,
    /// Part of the sender's name or address.
    pub(super) sender: Option<String>,
    /// The first day, such as 2026-12-01.
    pub(super) since: Option<String>,
    /// The last day, such as 2026-12-31.
    pub(super) until: Option<String>,
    /// Only this account, as named in the results.
    pub(super) account: Option<String>,
    /// How many conversations at most: 20 unless given, up to 100.
    pub(super) limit: Option<u32>,
}

/// Which conversation to read.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub(super) struct Read {
    /// `message` of a search result.
    pub(super) message: String,
}

/// A message to prepare, or a change to one that is being written.
#[derive(Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
pub(super) struct Write {
    /// The whole text, without signature or quotation: those are added. Plain text; a line
    /// that starts with "- " is a list item.
    pub(super) text: String,
    /// `draft` of a message being written, to put this text in place of what it says. Fields
    /// left out stay as they are. `reply_to`, `reply_all` and `account` do nothing then.
    pub(super) draft: Option<String>,
    /// `message` of the mail to answer. Recipients, subject and account then follow from it.
    pub(super) reply_to: Option<String>,
    /// Answer everybody the mail went to, not only the sender.
    pub(super) reply_all: bool,
    /// The recipients, separated by commas. In an answer or a draft they replace those it
    /// has, so leave this out to keep them.
    pub(super) to: Option<String>,
    /// Who gets a copy, separated by commas. Replaces those of an answer or a draft as well.
    pub(super) cc: Option<String>,
    /// The subject. Replaces that of an answer or a draft as well.
    pub(super) subject: Option<String>,
    /// The account to write a new message from, as named in search results. The first one is
    /// used unless given, so say which when the user has several.
    pub(super) account: Option<String>,
}

/// A conversation in a list.
#[derive(Serialize)]
pub(super) struct Found {
    pub(super) message: String,
    pub(super) account: String,
    pub(super) from: String,
    pub(super) subject: String,
    pub(super) date: String,
    pub(super) preview: String,
    pub(super) messages: u32,
    pub(super) unread: u32,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(super) files: bool,
    /// Found by what it is about rather than by its words.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(super) related: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) deadline: Option<String>,
}

/// One message of a conversation being read.
#[derive(Serialize)]
pub(super) struct Letter {
    pub(super) message: String,
    pub(super) from: String,
    pub(super) to: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(super) cc: String,
    pub(super) subject: String,
    pub(super) date: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) files: Vec<String>,
    pub(super) text: String,
}

/// A message the user is writing.
#[derive(Serialize)]
pub(super) struct Unsent {
    pub(super) draft: String,
    pub(super) to: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(super) cc: String,
    pub(super) subject: String,
    pub(super) text: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(super) answers: String,
}
