//! `mailto:` links from a browser or a message, read as an unsent draft.
//!
//! Only recipients, subject and text are taken, as RFC 6068 recommends. Anything else in the
//! link, such as an attachment path, is ignored. The reader always sees the result before
//! sending, including blind copies.

use mailstronaut_config::Account;
use mailstronaut_mail::compose::{self, Content};

use crate::{reply::with_signature, store::drafts::Draft};

/// Longest link accepted from another application.
pub const MAX_BYTES: usize = 64 * 1024;

/// The usable part of one link. Debug omits it.
#[derive(Clone, Default, Eq, PartialEq)]
pub struct Mailto {
    to: String,
    cc: String,
    bcc: String,
    subject: String,
    body: String,
}

impl core::fmt::Debug for Mailto {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Mailto(<private>)")
    }
}

impl Mailto {
    /// Read a link, or refuse anything that is not one or would not fit a message.
    #[must_use]
    pub fn parse(link: &str) -> Option<Self> {
        if link.len() > MAX_BYTES {
            return None;
        }
        // In these links a plus sign is a plus sign, not a space as in web forms.
        let url = url::Url::parse(&link.replace('+', "%2B")).ok()?;
        if url.scheme() != "mailto" {
            return None;
        }
        let mut result = Self::default();
        // The path has no form decoding of its own; borrow the query's.
        let path = format!("mailto:?to={}", url.path().replace('&', "%26"));
        let path = url::Url::parse(&path).ok()?;
        for (name, value) in path.query_pairs().chain(url.query_pairs()) {
            match name.to_ascii_lowercase().as_str() {
                "to" => add_recipients(&mut result.to, &value),
                "cc" => add_recipients(&mut result.cc, &value),
                "bcc" => add_recipients(&mut result.bcc, &value),
                "subject" => result.subject = one_line(&value),
                "body" => {
                    if !result.body.is_empty() {
                        result.body.push('\n');
                    }
                    result.body.extend(
                        value
                            .replace("\r\n", "\n")
                            .replace('\r', "\n")
                            .chars()
                            .filter(|c| !c.is_control() || matches!(c, '\n' | '\t')),
                    );
                }
                _ => {}
            }
        }
        let fits = [&result.to, &result.cc, &result.bcc, &result.subject]
            .iter()
            .all(|field| field.len() <= 4096)
            && result.body.len() <= compose::MAX_BODY_BYTES;
        fits.then_some(result)
    }

    /// Start a draft from this account. Nothing is sent.
    #[must_use]
    pub fn draft(self, account: &Account) -> Option<Draft> {
        let from = compose::sender(&account.address, &account.display_name).ok()?;
        let mut draft = Draft::new(account.id.clone(), from.clone());
        draft.content = Content {
            from,
            to: self.to,
            cc: self.cc,
            bcc: self.bcc,
            subject: self.subject,
            // What the link says is written by whoever sends it, and stands above the signature.
            body: self.body.trim_end().to_owned()
                + &with_signature("", account.signature.as_deref()),
            ..Content::default()
        };
        Some(draft)
    }
}

/// Headers stay on one line, whatever the link encodes.
fn one_line(value: &str) -> String {
    value
        .split(char::is_control)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn add_recipients(field: &mut String, value: &str) {
    let value = one_line(value);
    let value = value.trim().trim_matches(',').trim();
    if value.is_empty() {
        return;
    }
    if !field.is_empty() {
        field.push_str(", ");
    }
    field.push_str(value);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_supported_part_of_a_link_is_read() {
        let link = Mailto::parse(
            "MAILTO:ada+list@example.test,b%C3%B6b@example.test?to=c@example.test&cc=d@example.test&bcc=e@example.test&Subject=Caf%C3%A9%20%26%20tea%20+1&body=One%0D%0ATwo&body=Three",
        )
        .expect("link");
        assert_eq!(
            link.to,
            "ada+list@example.test,böb@example.test, c@example.test"
        );
        assert_eq!(link.cc, "d@example.test");
        assert_eq!(link.bcc, "e@example.test");
        assert_eq!(link.subject, "Café & tea +1");
        assert_eq!(link.body, "One\nTwo\nThree");
    }

    #[test]
    fn a_link_cannot_add_headers_files_or_another_scheme() {
        let link = Mailto::parse(
            "mailto:a@example.test?subject=Hi%0D%0ABcc:%20x@example.test&attach=/etc/passwd&in-reply-to=%3Cid%3E&from=x@example.test",
        )
        .expect("link");
        assert_eq!(link.subject, "Hi Bcc: x@example.test");
        assert!(link.bcc.is_empty() && link.body.is_empty());
        assert_eq!(link.to, "a@example.test");
        for refused in [
            "https://example.test/",
            "a@example.test",
            "",
            "file:///etc/passwd",
        ] {
            assert!(Mailto::parse(refused).is_none());
        }
        assert!(Mailto::parse(&format!("mailto:?body={}", "x".repeat(MAX_BYTES))).is_none());
        assert!(Mailto::parse(&format!("mailto:?subject={}", "x".repeat(5000))).is_none());
    }

    #[test]
    fn an_empty_link_starts_an_empty_message() {
        assert_eq!(Mailto::parse("mailto:"), Some(Mailto::default()));
    }
}
