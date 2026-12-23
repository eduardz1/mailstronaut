//! Logos that companies publish for their own mail, as the BIMI standard has it: a record in the
//! domain name system says where the logo is.
//!
//! As the standard asks, a logo only counts if the domain also has mail refused which others send
//! in its name. Whether the company owns the logo is not checked: anybody can publish any picture
//! for a domain of their own, just as they can choose any name to write under.

use hickory_resolver::{TokioResolver, proto::rr::RData};
use reqwest::{Client, StatusCode};

use crate::{faces::Unavailable, web_images};

const BYTES: usize = 128 * 1024;

/// Looks logos up.
#[derive(Clone)]
pub struct Logos {
    names: TokioResolver,
    web: Client,
}

impl Logos {
    /// # Errors
    /// If this computer has no usable TLS or does not say how it looks names up.
    pub fn new() -> Result<Self, Unavailable> {
        Ok(Self {
            names: TokioResolver::builder_tokio()
                .and_then(hickory_resolver::ResolverBuilder::build)
                .map_err(|_| Unavailable)?,
            web: web_images::public_client().map_err(|_| Unavailable)?,
        })
    }

    /// The logo of a [`domain`] as an SVG document, or `None` if there is none to show.
    ///
    /// # Errors
    /// If the answer may be different another time.
    pub async fn logo(&self, domain: &str) -> Result<Option<Vec<u8>>, Unavailable> {
        for name in above(domain) {
            let Some(place) = self
                .record(&format!("default._bimi.{name}"), "BIMI1")
                .await?
            else {
                continue;
            };
            // An empty place is how a domain says that it wants no logo.
            let Some(place) = tag(&place, "l").and_then(web_images::public) else {
                return Ok(None);
            };
            if !self.guarded(domain).await? {
                return Ok(None);
            }
            let answer = self.web.get(place).send().await.map_err(|_| Unavailable)?;
            return match answer.status() {
                StatusCode::NOT_FOUND | StatusCode::GONE => Ok(None),
                status if status.is_success() => Ok(web_images::body(answer, BYTES).await),
                _ => Err(Unavailable),
            };
        }
        Ok(None)
    }

    /// Whether mail that others send in the name of the domain is to be refused.
    async fn guarded(&self, domain: &str) -> Result<bool, Unavailable> {
        for name in above(domain) {
            if let Some(policy) = self.record(&format!("_dmarc.{name}"), "DMARC1").await? {
                return Ok(refuses(&policy, name != domain));
            }
        }
        Ok(false)
    }

    async fn record(&self, name: &str, version: &str) -> Result<Option<String>, Unavailable> {
        // The final dot keeps the search domains of this computer out of it.
        let found = match self.names.txt_lookup(format!("{name}.")).await {
            Ok(found) => found,
            Err(error) if error.is_no_records_found() || error.is_nx_domain() => return Ok(None),
            Err(_) => return Err(Unavailable),
        };
        let texts = found.answers().iter().filter_map(|record| {
            let RData::TXT(text) = &record.data else {
                return None;
            };
            String::from_utf8(text.txt_data.concat()).ok()
        });
        Ok({ texts }.find(|text| tag(text, "v") == Some(version)))
    }
}

/// The part of an address that can have a logo.
#[must_use]
pub fn domain(address: &str) -> Option<String> {
    let domain = address.trim().rsplit_once('@')?.1.to_ascii_lowercase();
    let plain = domain.len() <= 200
        && domain.contains('.')
        && domain.split('.').all(|label| {
            !label.is_empty()
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        });
    plain.then_some(domain)
}

/// The domain and then the ones it belongs to, but not those that are for everybody, like `com`.
fn above(domain: &str) -> impl Iterator<Item = &str> {
    std::iter::successors(Some(domain), |name| {
        name.split_once('.')
            .map(|(_, rest)| rest)
            .filter(|rest| rest.contains('.'))
    })
    .take(4)
}

/// One value of a record such as `v=BIMI1; l=https://example.com/logo.svg`.
fn tag<'a>(record: &'a str, name: &str) -> Option<&'a str> {
    record.split(';').find_map(|part| {
        let (key, value) = part.split_once('=')?;
        (key.trim() == name).then(|| value.trim())
    })
}

fn refuses(policy: &str, below: bool) -> bool {
    let wanted = tag(policy, "sp")
        .filter(|_| below)
        .or_else(|| tag(policy, "p"));
    wanted.is_some_and(|wanted| ["quarantine", "reject"].contains(&&*wanted.to_ascii_lowercase()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_domain_is_asked_about_and_those_above_it_but_nothing_shared_by_all() {
        let name = domain("Shop <no-reply@News.Shop.Example>".trim_end_matches('>')).expect("name");
        assert_eq!(
            above(&name).collect::<Vec<_>>(),
            ["news.shop.example", "shop.example"]
        );
        for refused in [
            "nobody",
            "a@localhost",
            "a@b..example",
            "a@bücher.example",
            "a@b example",
        ] {
            assert_eq!(domain(refused), None, "{refused}");
        }
    }

    #[test]
    fn records_are_read_as_companies_write_them() {
        let record = "v=BIMI1; l=https://example.com/a.svg?x=1; a=;";
        assert_eq!(tag(record, "v"), Some("BIMI1"));
        assert_eq!(tag(record, "l"), Some("https://example.com/a.svg?x=1"));
        assert_eq!(tag(record, "a"), Some(""));
        assert_eq!(tag("text", "l"), None);
    }

    #[test]
    fn only_a_domain_that_nobody_else_can_write_for_has_a_logo() {
        assert!(refuses("v=DMARC1; p=Reject", false));
        assert!(refuses("v=DMARC1;p=quarantine;sp=none", false));
        assert!(!refuses("v=DMARC1;p=quarantine;sp=none", true));
        assert!(refuses("v=DMARC1; p=reject", true));
        assert!(!refuses("v=DMARC1; p=none", false));
        assert!(!refuses("v=DMARC1", false));
    }

    #[tokio::test]
    #[ignore = "asks the domain name system and the web"]
    async fn a_company_has_a_logo() {
        let logos = Logos::new().expect("logos");
        let logo = logos.logo("amazon.it").await.expect("an answer");
        assert!(logo.is_some_and(|logo| String::from_utf8_lossy(&logo).contains("<svg")));
        assert_eq!(logos.logo("nobody.example").await, Ok(None));
    }
}
