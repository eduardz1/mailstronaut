//! Reads mail addresses.
//!
//! The library refuses more than 64 characters before the `@`, which is what the standard says.
//! Invitations from iCloud, shared calendars of Google and replies to GitHub have more, and their
//! servers take them.

use lettre::message::{Mailbox, Mailboxes};

pub use lettre::Address;

/// What the library accepts before the `@`.
const ORDINARY: usize = 64;
/// With this much, the whole address still fits into one line for the server.
const LONGEST: usize = 254;
/// Stands for a long name while the library reads the rest.
const STAND_IN: &str = "mailstronaut.long.name.";

/// One address without a name, such as `ada@example.test`.
#[must_use]
pub fn parse(address: &str) -> Option<Address> {
    let known = address.parse().ok();
    known.or_else(|| {
        let (user, domain) = address.rsplit_once('@')?;
        is_long(user).then(|| restore(user, domain))?
    })
}

/// All mailboxes of a header, each with or without a name.
pub(crate) fn list(header: &str) -> Option<Vec<Mailbox>> {
    let (header, long) = shorten(header)?;
    let mut mailboxes: Vec<Mailbox> = header.parse::<Mailboxes>().ok()?.into();
    for mailbox in &mut mailboxes {
        if let Some(name) = &mut mailbox.name {
            for (index, user) in long.iter().enumerate().rev() {
                *name = name.replace(&stand_in(index), user);
            }
        }
        let user = mailbox.email.user().strip_prefix(STAND_IN);
        if let Some(index) = user.and_then(|index| index.parse::<usize>().ok()) {
            mailbox.email = restore(long.get(index)?, mailbox.email.domain())?;
        }
    }
    Some(mailboxes)
}

/// The header with a short name in place of each long one, and those.
fn shorten(header: &str) -> Option<(String, Vec<&str>)> {
    if header.contains(STAND_IN) {
        return None;
    }
    let mut short = String::with_capacity(header.len());
    let mut long = Vec::new();
    for piece in header.split_inclusive('@') {
        let before = piece.strip_suffix('@').unwrap_or_default();
        let user = before.rsplit(|c| !is_plain(c)).next().unwrap_or_default();
        if is_long(user) {
            short.push_str(&before[..before.len() - user.len()]);
            short.push_str(&stand_in(long.len()));
            short.push('@');
            long.push(user);
        } else {
            short.push_str(piece);
        }
    }
    Some((short, long))
}

fn stand_in(index: usize) -> String {
    format!("{STAND_IN}{index}")
}

fn restore(user: &str, domain: &str) -> Option<Address> {
    // The library looks at the domain as it does for any address.
    let checked = Address::new("a", domain).ok()?;
    Some(Address::new_dangerous(user, checked.domain()))
}

/// Whether only its length keeps the library from taking this name.
fn is_long(user: &str) -> bool {
    (ORDINARY + 1..=LONGEST).contains(&user.len())
        && user.chars().all(is_plain)
        && user.split('.').all(|part| !part.is_empty())
}

/// What may stand before the `@` without quotes.
fn is_plain(character: char) -> bool {
    character.is_ascii_alphanumeric() || "!#$%&'*+-/=?^_`{|}~.".contains(character)
}

#[cfg(test)]
mod tests {
    use super::{list, parse};

    fn long() -> String {
        format!("2_{}", "GEYDGNBV".repeat(10))
    }

    #[test]
    fn a_long_name_is_an_address_like_any_other() {
        let address = format!("{}@imip.example.test", long());
        assert_eq!(parse(&address).expect("address").to_string(), address);
        assert!(parse("ada@example.test").is_some());
        for wrong in [
            format!("{} {address}", "a".repeat(70)),
            format!("{}\r\nRCPT TO:<x>@example.test", "a".repeat(70)),
            format!("{}@", long()),
            format!("{}@not a domain", long()),
            format!("{}..a@example.test", long()),
            format!("{}@example.test", "a".repeat(255)),
        ] {
            assert!(parse(&wrong).is_none(), "{wrong}");
        }
    }

    #[test]
    fn long_names_stand_between_others() {
        let long = format!("{}@imip.example.test", long());
        let header = format!("Ada <ada@example.test>, \"Rossi, {long}\" <{long}>, {long}");
        let read = list(&header).expect("mailboxes");
        let addresses: Vec<_> = read.iter().map(|one| one.email.to_string()).collect();
        assert_eq!(addresses, ["ada@example.test", &long, &long]);
        assert_eq!(read[1].name, Some(format!("Rossi, {long}")));
        assert!(list("mailstronaut.long.name.0@example.test").is_none());
    }
}
