//! Which links of a message can be opened.

use core::fmt;

/// Maximum distinct external links retained for one email document.
pub const MAX_LINKS: usize = 128;
/// Maximum encoded length of an external web address.
pub const MAX_LINK_BYTES: usize = 4096;

/// An HTTP(S) or `mailto:` target from a sanitized email; not navigation authority.
///
/// Constructed only by the renderer. A host must still require an explicit user
/// action on the current document before giving this value to a browser portal.
#[derive(Clone, Eq, PartialEq)]
pub struct Link {
    address: String,
    claims: Option<String>,
}

impl Link {
    pub(crate) fn parse(raw: &str, document: &blitz_dom::BaseDocument) -> Option<Self> {
        if raw.len() > MAX_LINK_BYTES
            || raw.chars().any(|c| {
                c.is_control()
                    || c == '\\'
                    || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            })
        {
            return None;
        }
        // Use the public URL type already supplied by Blitz, not a URL parser
        // or scheme/authority splitter implemented in the application.
        let url = document.url().join(raw).ok()?;
        if url.scheme() == "mailto" && url.as_str().len() <= MAX_LINK_BYTES {
            return Some(Self::to(url.into()));
        }
        if !matches!(url.scheme(), "http" | "https")
            || url.host_str().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.as_str().len() > MAX_LINK_BYTES
        {
            return None;
        }
        Some(Self::to(url.into()))
    }

    const fn to(address: String) -> Self {
        Self {
            address,
            claims: None,
        }
    }

    /// Compare the address with the words of the link, which may be another one.
    pub(crate) fn said(mut self, words: &str, document: &blitz_dom::BaseDocument) -> Self {
        let words = words.trim();
        let start = words.get(..8).unwrap_or(words).to_ascii_lowercase();
        let written = if start.starts_with("www.") {
            format!("https://{words}")
        } else {
            words.to_owned()
        };
        let web = start.starts_with("http://") || start.starts_with("https://");
        if (!web && !start.starts_with("www.")) || self.is_mail() {
            return self;
        }
        let host = |address: &str| {
            let url = document.url().join(address).ok()?;
            let host = url.host_str()?;
            Some(host.strip_prefix("www.").unwrap_or(host).to_owned())
        };
        if let (Some(claimed), Some(actual)) = (host(&written), host(&self.address)) {
            // A part of the same site is no surprise.
            let within = |part: &str, whole: &str| {
                part.strip_suffix(whole)
                    .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
            };
            if !within(&claimed, &actual) && !within(&actual, &claimed) {
                self.claims = Some(claimed);
            }
        }
        self
    }

    /// The site that the words of the link name, if it leads to another one.
    #[must_use]
    pub fn claims(&self) -> Option<&str> {
        self.claims.as_deref()
    }

    /// Whether this starts a message, for the application itself rather than a browser.
    #[must_use]
    pub fn is_mail(&self) -> bool {
        self.address.starts_with("mailto:")
    }

    /// Address, including the ASCII host, for display/portal use.
    /// Never include it in application errors, logs or generic Debug output.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.address
    }
}

impl fmt::Debug for Link {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Link").finish_non_exhaustive()
    }
}
