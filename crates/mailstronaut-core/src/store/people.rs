//! Recipient suggestions read from cached mail.

use std::collections::HashMap;

use super::{Error, Store};
use crate::people::Person;

/// Newest messages considered in each direction.
const NEWEST: u32 = 20_000;
/// Most people offered from one read.
const MOST_PEOPLE: usize = 5000;
/// After this long a message counts half as much.
const HALF_LIFE_DAYS: f64 = 180.0;
/// Writing to somebody says more than receiving mail from them.
const WRITTEN_TO: f64 = 10.0;

#[derive(Default)]
struct Seen {
    name: Option<String>,
    address: String,
    score: f64,
}

/// Senders that only announce and never read an answer.
fn automatic(address: &str) -> bool {
    let local = address.split('@').next().unwrap_or_default();
    let local: String = local.chars().filter(char::is_ascii_alphanumeric).collect();
    let local = local.to_ascii_lowercase();
    [
        "noreply",
        "donotreply",
        "nepasrepondre",
        "mailerdaemon",
        "bounce",
    ]
    .iter()
    .any(|word| local.contains(word))
}

impl Store {
    /// People in these accounts' mail, the likeliest recipients first: those the reader writes
    /// to, then those who write to the reader, with recent mail counting most.
    /// # Errors
    /// Rejects too many accounts and reports storage failures.
    pub fn people(&self, accounts: &[String], now: i64) -> Result<Vec<Person>, Error> {
        if accounts.len() > 256 {
            return Err(Error::InvalidInput);
        }
        let accounts = serde_json::to_string(accounts)?;
        let mut people = HashMap::<String, Seen>::new();
        // Mail in Junk and Trash is nobody the reader chose to keep in touch with.
        for (folders, fields, weight) in [
            ("f.role='sent'", "'to','cc','bcc'", WRITTEN_TO),
            (
                "(f.role IS NULL OR f.role NOT IN ('sent','drafts','junk','trash'))",
                "'from'",
                1.0,
            ),
        ] {
            let mut query = self.connection.prepare_cached(&format!(
                "SELECT json_extract(person.value,'$.name'),json_extract(person.value,'$.address'),mail.received_at
                 FROM (
                   SELECT DISTINCT m.id,m.metadata,m.received_at FROM folders f
                   JOIN effective_memberships s ON s.folder_id=f.id AND s.account_id=f.account_id AND s.uidvalidity=f.uidvalidity
                   JOIN messages m ON m.id=s.message_id
                   WHERE {folders} AND f.account_id IN (SELECT value FROM json_each(?1))
                   ORDER BY m.received_at DESC LIMIT {NEWEST}
                 ) mail, json_each(mail.metadata,'$.headers') field, json_each(field.value) person
                 WHERE field.key IN ({fields}) AND json_extract(person.value,'$.address') IS NOT NULL
                 ORDER BY mail.received_at DESC"
            ))?;
            let mut rows = query.query([&accounts])?;
            while let Some(row) = rows.next()? {
                let address: String = row.get(1)?;
                if weight < WRITTEN_TO && automatic(&address) {
                    continue;
                }
                let name: Option<String> = row.get(0)?;
                #[expect(
                    clippy::cast_precision_loss,
                    reason = "An age in seconds only weights the order of suggestions."
                )]
                let days = now.saturating_sub(row.get(2)?).max(0) as f64 / 86_400.0;
                let seen = people.entry(address.to_lowercase()).or_default();
                seen.score = (-days / HALF_LIFE_DAYS).exp2().mul_add(weight, seen.score);
                if seen.address.is_empty() {
                    seen.address = address;
                }
                if seen.name.is_none() {
                    seen.name = name.filter(|name| !name.trim().is_empty());
                }
            }
        }
        let mut people: Vec<_> = people.into_values().collect();
        people.sort_by(|a, b| {
            b.score
                .total_cmp(&a.score)
                .then_with(|| a.address.cmp(&b.address))
        });
        Ok(people
            .into_iter()
            .filter_map(|seen| Person::new(seen.name.as_deref(), &seen.address))
            .take(MOST_PEOPLE)
            .collect())
    }
}

#[cfg(test)]
mod tests;
