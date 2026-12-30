//! What the fields of a message say, for the rules that sort mail.

use std::cell::OnceCell;

use mail_parser::MessageParser;

use super::Headers;

/// A message that rules can be compared with.
pub struct Said<'a> {
    headers: &'a Headers,
    /// Every header with its value, in small letters.
    all: Vec<(String, String)>,
    text: OnceCell<String>,
    read: Box<dyn Fn() -> String + 'a>,
}

impl<'a> Said<'a> {
    /// `start` is the beginning of the original, which has all headers. The text is only read if a
    /// rule asks for it.
    #[must_use]
    pub fn new(headers: &'a Headers, start: &[u8], read: impl Fn() -> String + 'a) -> Self {
        let message = MessageParser::new().parse_headers(start);
        let all = message.iter().flat_map(|message| message.headers());
        let all = all.map(|header| {
            let value = header.value().as_text().map_or_else(
                || String::from_utf8_lossy(header.raw_value()).into_owned(),
                str::to_owned,
            );
            // Long ones are folded over several lines.
            let words: Vec<_> = value.split_whitespace().collect();
            let name = header.name().as_str().to_ascii_lowercase();
            (name, words.join(" ").to_lowercase())
        });
        Self {
            headers,
            all: all.collect(),
            text: OnceCell::new(),
            read: Box::new(read),
        }
    }

    /// Everything that a field says, in small letters. It can be there several times.
    #[must_use]
    pub fn field(&self, name: &str) -> Vec<String> {
        let headers = self.headers;
        let people = |people: &[super::Mailbox]| {
            let both = people.iter().flat_map(|one| [&one.name, &one.address]);
            both.flatten().map(|said| said.to_lowercase()).collect()
        };
        match name.to_ascii_lowercase().as_str() {
            "from" => people(&headers.from),
            "to" => people(&[headers.to.as_slice(), &headers.cc].concat()),
            "subject" => (headers.subject.iter())
                .map(|subject| subject.to_lowercase())
                .collect(),
            "text" => vec![self.text().to_owned()],
            // Its name for people, and the one it is known by.
            "list" => {
                let id = self.list().map(|(_, id)| id);
                self.header("list-id").into_iter().chain(id).collect()
            }
            other => self.header(other),
        }
    }

    /// The list it came through: its name for people, which can be empty, and what it is known by.
    pub(super) fn list(&self) -> Option<(String, String)> {
        let list = self.header("list-id").into_iter().next()?;
        let (name, id) = list.rsplit_once('<').unwrap_or(("", &list));
        // Where a long one was folded there is a space.
        let id: String = id.chars().filter(|one| !one.is_whitespace()).collect();
        let id = id.trim_end_matches('>').to_owned();
        let name = name.trim().trim_matches('"').to_owned();
        (!id.is_empty()).then_some((name, id))
    }

    /// The names of all headers.
    pub(super) fn names(&self) -> impl Iterator<Item = &str> {
        self.all.iter().map(|(name, _)| name.as_str())
    }

    fn text(&self) -> &str {
        self.text.get_or_init(|| (self.read)().to_lowercase())
    }

    fn header(&self, name: &str) -> Vec<String> {
        let found = self.all.iter().filter(|(known, _)| known == name);
        found.map(|(_, value)| value.clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_field_can_be_asked_for() {
        let raw = b"From: Ada Rossi <Ada@Forge.example>\r\nTo: me@example.test\r\nCc: Team <team@example.test>\r\nSubject: Pipeline FAILED\r\nList-Id: acme/api <api.acme.\r\n forge.example>\r\nX-Kind: One\r\nX-Kind: Two\r\n\r\nSome Words.\r\n";
        let projection = super::super::project(raw).expect("a message");
        let said = Said::new(&projection.headers, raw, || "Some Words.".into());
        assert_eq!(said.field("from"), ["ada rossi", "ada@forge.example"]);
        assert_eq!(
            said.field("To"),
            ["me@example.test", "team", "team@example.test"]
        );
        assert_eq!(said.field("subject"), ["pipeline failed"]);
        assert_eq!(said.field("list")[1], "api.acme.forge.example");
        assert_eq!(said.field("x-kind"), ["one", "two"]);
        assert_eq!(said.field("text"), ["some words."]);
        assert_eq!(said.field("x-other"), [""; 0]);
    }
}
