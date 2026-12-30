//! How a message says one can stop getting mail like it, by RFC 2369 and RFC 8058.

use mail_parser::Message;

use crate::mailto::Mailto;

/// Longest address of this kind that is used. They often name the reader in a long code.
const MOST: usize = 4096;

/// The ways out that a message offers. Nothing here was contacted.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Unsubscribe {
    /// Takes one request and asks nothing more.
    pub post: Option<String>,
    /// A link that starts a message to a program.
    pub mail: Option<String>,
    /// A page to look at.
    pub page: Option<String>,
}

impl Unsubscribe {
    pub(super) fn of(message: &Message<'_>) -> Option<Self> {
        let headers = message.headers();
        let value = |name| {
            let value = headers.get(name)?.raw_value();
            Some(String::from_utf8_lossy(value).into_owned())
        };
        let once = value("List-Unsubscribe-Post").is_some_and(|value| {
            value
                .trim()
                .eq_ignore_ascii_case("List-Unsubscribe=One-Click")
        });
        Self::parse(&value("List-Unsubscribe")?, once)
    }

    fn parse(value: &str, once: bool) -> Option<Self> {
        let mut ways = Self::default();
        for part in value.split('<').skip(1) {
            let Some((address, _)) = part.split_once('>') else {
                continue;
            };
            // Long ones are folded over several lines.
            let address: String = address.split_whitespace().collect();
            if address.len() > MOST || address.chars().any(char::is_control) {
                continue;
            }
            let Ok(url) = url::Url::parse(&address) else {
                continue;
            };
            let web =
                url.domain().is_some() && url.username().is_empty() && url.password().is_none();
            match url.scheme() {
                "mailto" if Mailto::parse(&address).is_some() => {
                    ways.mail.get_or_insert(address);
                }
                "https" if web && once && ways.post.is_none() => ways.post = Some(url.into()),
                "http" | "https" if web => {
                    ways.page.get_or_insert_with(|| url.into());
                }
                _ => {}
            }
        }
        // Where the request goes, a browser finds a page as well.
        ways.page = ways.page.or_else(|| ways.post.clone());
        (ways != Self::default()).then_some(ways)
    }
}

/// The name of the computer that an address of the web leads to.
#[must_use]
pub fn host(address: &str) -> Option<String> {
    Some(url::Url::parse(address).ok()?.domain()?.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(headers: &str) -> Option<Unsubscribe> {
        let raw = format!("From: a@example.test\r\n{headers}\r\nHello.\r\n");
        crate::mime::project(raw.as_bytes())
            .expect("a message")
            .unsubscribe
    }

    #[test]
    fn a_message_offers_what_its_headers_say() {
        let both = of(
            "List-Unsubscribe: <mailto:out@list.example.test?subject=leave>,\r\n <https://list.example.test/out?\r\n u=1>\r\n",
        );
        let both = both.expect("two ways");
        assert_eq!(both.post, None);
        assert_eq!(
            both.mail.as_deref(),
            Some("mailto:out@list.example.test?subject=leave")
        );
        assert_eq!(
            both.page.as_deref(),
            Some("https://list.example.test/out?u=1")
        );
        let once = of(
            "List-Unsubscribe: <https://list.example.test/out>\r\nList-Unsubscribe-Post: List-Unsubscribe=One-Click\r\n",
        );
        let once = once.expect("one way");
        assert_eq!(once.post.as_deref(), Some("https://list.example.test/out"));
        assert_eq!(once.page, once.post);
        assert_eq!(
            host("https://list.example.test/out").as_deref(),
            Some("list.example.test")
        );
    }

    #[test]
    fn what_cannot_be_trusted_is_not_offered() {
        for headers in [
            "",
            "List-Unsubscribe: https://list.example.test/out\r\n",
            "List-Unsubscribe: <https://10.0.0.1/out>\r\n",
            "List-Unsubscribe: <https://user:word@list.example.test/>\r\n",
            "List-Unsubscribe: <file:///etc/passwd>, <javascript:alert(1)>\r\n",
            "List-Unsubscribe: <https://list.example.test/out\r\n",
        ] {
            assert_eq!(of(headers), None, "{headers}");
        }
        // One request is only made over a line that nobody can read.
        let plain = of(
            "List-Unsubscribe: <http://list.example.test/out>\r\nList-Unsubscribe-Post: List-Unsubscribe=One-Click\r\n",
        );
        let plain = plain.expect("a page");
        assert_eq!((plain.post, plain.page.is_some()), (None, true));
    }
}
