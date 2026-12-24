//! People the reader already exchanges mail with, offered while a recipient is typed.
//!
//! Nothing is stored: the list is read from mail that is already on this computer.

use core::ops::Range;

use mailstronaut_mail::compose;
use unicode_normalization::{UnicodeNormalization as _, char::is_combining_mark};

/// Somebody found in local mail. Debug omits both fields.
#[derive(Clone, Eq, PartialEq)]
pub struct Person {
    /// Name the reader last wrote, else the one they last used themselves.
    pub name: Option<String>,
    /// Address as last written, already checked by the composer's own address parser.
    pub address: String,
    /// Folded name and address, compared with what is typed.
    key: String,
}

impl core::fmt::Debug for Person {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Person(<private>)")
    }
}

impl Person {
    /// Keep an address the composer would accept, or nothing.
    pub(crate) fn new(name: Option<&str>, address: &str) -> Option<Self> {
        compose::sender(address, "").ok()?;
        let name = name
            .map(|name| name.trim().trim_matches(['"', '\'']).trim())
            .filter(|name| {
                !name.is_empty()
                    && !name.eq_ignore_ascii_case(address)
                    && compose::sender(address, name).is_ok()
            })
            .map(str::to_owned);
        let key = folded(&format!(
            "{} {address}",
            name.as_deref().unwrap_or_default()
        ));
        Some(Self {
            name,
            address: address.to_owned(),
            key,
        })
    }

    /// The recipient as the composer writes it, with the name quoted where it has to be.
    #[must_use]
    pub fn mailbox(&self) -> String {
        compose::sender(&self.address, self.name.as_deref().unwrap_or_default())
            .unwrap_or_else(|_| self.address.clone())
    }

    /// Whether every typed word begins a word of the name or address.
    fn matches(&self, words: &[String]) -> bool {
        words.iter().all(|word| {
            self.key.match_indices(word.as_str()).any(|(at, _)| {
                self.key[..at]
                    .chars()
                    .next_back()
                    .is_none_or(|before| !before.is_alphanumeric())
            })
        })
    }
}

/// Compare without case or accents, so that "elodie" finds "Élodie".
fn folded(text: &str) -> String {
    text.nfkd()
        .filter(|c| !is_combining_mark(*c))
        .flat_map(char::to_lowercase)
        .collect()
}

/// The recipient being typed: the text around the cursor between commas, as a trimmed range.
/// Commas inside a quoted name belong to the name.
#[must_use]
pub fn typed(text: &str, cursor: usize) -> Range<usize> {
    let (mut start, mut end) = (0, text.len());
    let (mut quoted, mut escaped) = (false, false);
    for (at, c) in text.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            ',' if !quoted => {
                if at < cursor {
                    start = at + 1;
                } else {
                    end = at;
                    break;
                }
            }
            _ => {}
        }
    }
    let part = &text[start..end];
    let from = start + part.len() - part.trim_start().len();
    from..(from + part.trim().len())
}

/// Every recipient in a field, as it is written there.
#[must_use]
pub fn listed(text: &str) -> Vec<&str> {
    let (mut found, mut cursor) = (Vec::new(), 0);
    loop {
        let range = typed(text, cursor);
        found.extend(Some(&text[range.clone()]).filter(|person| !person.is_empty()));
        let Some(comma) = text[range.end..].find(',') else {
            return found;
        };
        cursor = range.end + comma + 1;
    }
}

/// The best matches for the recipient being typed, leaving out people the field already names.
/// `people` is expected in order of preference, which is kept.
#[must_use]
pub fn matching(people: &[Person], text: &str, cursor: usize, limit: usize) -> Vec<Person> {
    let range = typed(text, cursor);
    let words: Vec<_> = folded(&text[range.clone()])
        .split(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"'))
        .filter(|word| !word.is_empty())
        .map(str::to_owned)
        .collect();
    if words.is_empty() {
        return Vec::new();
    }
    let others = format!("{},{}", &text[..range.start], &text[range.end..]).to_lowercase();
    let present: Vec<_> = others
        .split([',', ' ', '<', '>'])
        .filter(|word| word.contains('@'))
        .collect();
    people
        .iter()
        .filter(|person| {
            person.matches(&words) && !present.contains(&person.address.to_lowercase().as_str())
        })
        .take(limit)
        .cloned()
        .collect()
}

/// Whether the recipient being typed is already complete, so that nothing should replace it
/// unless the reader asks.
#[must_use]
pub fn complete(text: &str, cursor: usize) -> bool {
    let address = &text[typed(text, cursor)];
    compose::sender(address, "").is_ok()
}

/// The field after choosing `person` for the recipient being typed, and where typing continues.
#[must_use]
pub fn choose(text: &str, cursor: usize, person: &Person) -> (String, usize) {
    let range = typed(text, cursor);
    let mut result = String::with_capacity(text.len() + 64);
    let before = text[..range.start].trim_end();
    result.push_str(before);
    if !before.is_empty() {
        result.push(' ');
    }
    result.push_str(&person.mailbox());
    result.push_str(", ");
    let cursor = result.len();
    result.push_str(text[range.end..].trim_start_matches([',', ' ']));
    (result, cursor)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn person(name: &str, address: &str) -> Person {
        Person::new(Some(name), address).expect("valid synthetic person")
    }

    #[test]
    fn a_field_is_read_as_the_people_in_it() {
        assert_eq!(
            listed(r#""Lovelace, Ada" <ada@example.test>, bob@example.test ,, Cy, "#),
            [
                r#""Lovelace, Ada" <ada@example.test>"#,
                "bob@example.test",
                "Cy"
            ]
        );
        assert_eq!(listed(" "), [""; 0]);
    }

    #[test]
    fn typing_finds_people_by_any_word_without_case_or_accents() {
        let people = [
            person("Élodie Martin", "e.martin@example.test"),
            person("Marta Bianchi", "marta@example.org"),
        ];
        let find = |text: &str| -> Vec<String> {
            matching(&people, text, text.len(), 8)
                .into_iter()
                .map(|person| person.address)
                .collect()
        };
        assert_eq!(find("elo"), ["e.martin@example.test"]);
        assert_eq!(find("mart"), ["e.martin@example.test", "marta@example.org"]);
        assert_eq!(find("mart elo"), ["e.martin@example.test"]);
        assert_eq!(find("example.org"), ["marta@example.org"]);
        assert!(find("artin").is_empty(), "only the start of a word counts");
        assert_eq!(find("").len(), 0);
        assert_eq!(find("marta@example.org, ").len(), 0);
        assert_eq!(
            find("Marta <marta@example.org>, mart"),
            ["e.martin@example.test"],
            "nobody is offered twice"
        );
    }

    #[test]
    fn a_choice_replaces_only_the_recipient_being_typed() {
        let ada = person("Rossi, Ada", "ada@example.test");
        let (text, cursor) = choose("bob@example.test, ad", 20, &ada);
        assert_eq!(
            text,
            "bob@example.test, \"Rossi, Ada\" <ada@example.test>, "
        );
        assert_eq!(cursor, text.len());
        // The comma inside the quoted name does not end a recipient.
        assert_eq!(&text[typed(&text, cursor)], "");
        assert_eq!(&text[typed(&text, 25)], "\"Rossi, Ada\" <ada@example.test>");
        let (text, cursor) = choose("ad, bob@example.test", 2, &ada);
        assert_eq!(text, "\"Rossi, Ada\" <ada@example.test>, bob@example.test");
        assert_eq!(&text[cursor..], "bob@example.test");
    }

    #[test]
    fn only_a_whole_address_counts_as_complete() {
        assert!(complete("bob@example.test", 16));
        assert!(!complete("bob@", 4));
        assert!(!complete("bob", 3));
        assert!(Person::new(Some("x"), "not an address").is_none());
        let spoofed = Person::new(Some("Bank\r\nBcc: x@y.z"), "a@example.test").expect("address");
        assert!(spoofed.name.is_none(), "an unusable name is dropped");
    }
}
