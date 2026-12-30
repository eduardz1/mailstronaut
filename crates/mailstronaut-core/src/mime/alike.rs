//! What a message has in common with others, for a rule that sorts them together.

use mailstronaut_config::{Condition, Test};

use super::{
    Headers,
    notice::{is_forge, maker},
    said::Said,
};

/// Mail that belongs together.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Alike {
    /// All that a website sends, by its host.
    Website(String),
    /// All of one list, by what it is known by and by its name for people.
    List {
        /// What stands in every message of it.
        id: String,
        /// How it calls itself, or the same as `id`.
        name: String,
    },
    /// All from one address.
    Sender(String),
    /// All from addresses at one domain.
    Domain(String),
}

/// Everybody can have an address there, so they have nothing in common.
const PUBLIC: [&str; 14] = [
    "gmail.com",
    "googlemail.com",
    "icloud.com",
    "me.com",
    "mac.com",
    "outlook.com",
    "hotmail.com",
    "live.com",
    "yahoo.com",
    "proton.me",
    "protonmail.com",
    "gmx.net",
    "aol.com",
    "libero.it",
];

impl Alike {
    /// What can be said of a message, the best way to sort it first.
    #[must_use]
    pub fn of(headers: &Headers, said: &Said<'_>) -> Vec<Self> {
        let mut found = Vec::new();
        if let Some((name, id)) = said.list() {
            found.extend(website(headers, said, &id).map(Self::Website));
            let name = if name.is_empty() { id.clone() } else { name };
            found.push(Self::List { id, name });
        }
        let sender = headers.from.first().and_then(|one| one.address.as_ref());
        if let Some(address) = sender.map(|address| address.to_lowercase()) {
            let domain = address.rsplit_once('@').map(|(_, domain)| domain);
            let domain = domain.filter(|domain| found.is_empty() && !PUBLIC.contains(domain));
            let domain = domain.map(|domain| Self::Domain(domain.to_owned()));
            found.push(Self::Sender(address));
            found.extend(domain);
        }
        found
    }

    /// The conditions of a rule for it, and whether one of them is enough.
    #[must_use]
    pub fn conditions(&self) -> (Vec<Condition>, bool) {
        let one = |field: &str, test, value: String| Condition {
            field: field.into(),
            test,
            values: vec![value],
            not: false,
        };
        match self {
            // What it says of an account, such as a new key, is on no list.
            Self::Website(host) => (
                vec![
                    one("list", Test::EndsWith, format!(".{host}")),
                    one("from", Test::EndsWith, format!("@{host}")),
                ],
                true,
            ),
            Self::List { id, .. } => (vec![one("list", Test::Is, id.clone())], false),
            Self::Sender(address) => (vec![one("from", Test::Is, address.clone())], false),
            Self::Domain(domain) => (
                vec![one("from", Test::EndsWith, format!("@{domain}"))],
                false,
            ),
        }
    }
}

/// The host of the website that sent this. Websites name each project as a list below their host, and
/// have headers of their own. The members of an ordinary list often share its domain, and
/// their other mail does not belong to it.
fn website(headers: &Headers, said: &Said<'_>, list: &str) -> Option<String> {
    let known = headers.message_id.iter().chain(&headers.references);
    let host = known
        .filter_map(|id| Some(id.rsplit_once('@')?.1.to_lowercase()))
        .find(|host| {
            let above = list.strip_suffix(host.as_str());
            host.contains('.') && above.is_some_and(|above| above.ends_with('.'))
        })?;
    // The name of the website need not be part of its host.
    let named = |maker: &str| is_forge(maker) || host.split('.').any(|part| part == maker);
    let own = said.names().any(|name| maker(name).is_some_and(named));
    own.then_some(host)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alike(raw: &str) -> Vec<Alike> {
        let headers = super::super::project(raw.as_bytes())
            .expect("a message")
            .headers;
        let said = Said::new(&headers, raw.as_bytes(), String::new);
        let found = Alike::of(&headers, &said);
        for one in &found {
            let (conditions, any) = one.conditions();
            let mut holds = conditions
                .iter()
                .map(|condition| condition.holds(&said.field(&condition.field)));
            let fits = if any {
                holds.any(|yes| yes)
            } else {
                holds.all(|yes| yes)
            };
            assert!(fits, "{one:?} does not fit where it came from");
        }
        found
    }

    #[test]
    fn mail_of_a_website_belongs_together_and_so_does_that_of_a_project() {
        let found = alike(
            "From: Ada <git@example.test>\r\nMessage-ID: <note_7@gitlab.example.test>\r\nList-Id: acme/api <12.api.acme.gitlab.example.test>\r\nX-GitLab-Project: api\r\n\r\nHi",
        );
        assert_eq!(
            found,
            [
                Alike::Website("gitlab.example.test".into()),
                Alike::List {
                    id: "12.api.acme.gitlab.example.test".into(),
                    name: "acme/api".into()
                },
                Alike::Sender("git@example.test".into()),
            ]
        );
    }

    #[test]
    fn a_list_does_not_take_the_other_mail_of_its_members() {
        let found = alike(
            "From: Ada <ada@example.test>\r\nMessage-ID: <7@example.test>\r\nList-Id: <team.example.test>\r\nX-Mailer: One\r\n\r\nHi",
        );
        assert_eq!(
            found,
            [
                Alike::List {
                    id: "team.example.test".into(),
                    name: "team.example.test".into()
                },
                Alike::Sender("ada@example.test".into()),
            ]
        );
    }

    #[test]
    fn people_share_a_domain_unless_everybody_can_have_an_address_there() {
        let sender = |address: &str| alike(&format!("From: {address}\r\n\r\nHi"));
        assert_eq!(
            sender("News@Shop.example"),
            [
                Alike::Sender("news@shop.example".into()),
                Alike::Domain("shop.example".into())
            ]
        );
        assert_eq!(
            sender("ada@gmail.com"),
            [Alike::Sender("ada@gmail.com".into())]
        );
    }
}
