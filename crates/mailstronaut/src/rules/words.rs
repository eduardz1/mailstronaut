//! A rule in words.

use mailstronaut_config::{Attention, Condition, Rule, Test};
use mailstronaut_core::store::folders::folder_title;

/// What a condition looks at, by the name it has in the configuration.
pub const FIELDS: [(&str, &str); 5] = [
    ("from", "Sender"),
    ("to", "Recipient"),
    ("subject", "Subject"),
    ("list", "List"),
    ("text", "Text"),
];

/// How a value is compared, and whether none of them may be there.
pub const TESTS: [((Test, bool), &str); 8] = [
    ((Test::Contains, false), "contains"),
    ((Test::Contains, true), "does not contain"),
    ((Test::Is, false), "is"),
    ((Test::Is, true), "is not"),
    ((Test::StartsWith, false), "starts with"),
    ((Test::StartsWith, true), "does not start with"),
    ((Test::EndsWith, false), "ends with"),
    ((Test::EndsWith, true), "does not end with"),
];

/// A field by its name for people, which begins a sentence or stands in it.
fn field(name: &str, first: bool) -> String {
    let known = FIELDS
        .iter()
        .find(|(known, _)| known.eq_ignore_ascii_case(name));
    known.map_or_else(
        || name.to_owned(),
        |(_, title)| {
            if first {
                (*title).to_owned()
            } else {
                title.to_lowercase()
            }
        },
    )
}

fn condition(condition: &Condition, first: bool) -> String {
    let wanted = (condition.test, condition.not);
    let test = TESTS.iter().find(|(test, _)| *test == wanted);
    let values: Vec<_> = (condition.values.iter())
        .map(|value| format!("“{value}”"))
        .collect();
    let or = if condition.not { " nor " } else { " or " };
    format!(
        "{} {} {}",
        field(&condition.field, first),
        test.map_or("", |(_, words)| words),
        values.join(or)
    )
}

/// What a message has to be like.
pub fn conditions(rule: &Rule) -> String {
    let all = rule.conditions.iter().enumerate();
    let all: Vec<_> = all.map(|(place, one)| condition(one, place == 0)).collect();
    all.join(if rule.any { ", or " } else { ", and " })
}

/// The folder that a rule names, as it is shown.
pub fn folder(wanted: &str) -> String {
    let role = ["Archive", "Trash", "Junk"];
    let role = role.iter().find(|role| role.eq_ignore_ascii_case(wanted));
    role.map_or_else(|| folder_title(wanted), |role| (*role).to_owned())
}

/// What happens to it.
pub fn effects(rule: &Rule) -> String {
    let mut all: Vec<String> = Vec::new();
    all.extend(
        rule.move_to
            .as_deref()
            .map(|to| format!("Moves to {}", folder(to))),
    );
    if rule.mark_read {
        all.push("Marks as read".into());
    }
    if rule.star {
        all.push("Adds a star".into());
    }
    all.extend(rule.attention.map(|attention| {
        match attention {
            Attention::Always => "Always needs attention",
            Attention::Never => "Never needs attention",
        }
        .into()
    }));
    all.join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rule_reads_like_a_sentence() {
        let rule: Rule = serde_json::from_value(serde_json::json!({
            "conditions": [
                { "field": "list", "test": "endsWith", "values": [".forge.example"] },
                { "field": "from", "test": "is", "values": ["ada"] },
                { "field": "X-Kind", "values": ["one", "two"], "not": true },
            ],
            "moveTo": "junk",
            "markRead": true,
            "attention": "never",
        }))
        .expect("a rule");
        assert_eq!(
            conditions(&rule),
            "List ends with “.forge.example”, and sender is “ada”, and X-Kind does not contain “one” nor “two”"
        );
        assert_eq!(
            effects(&rule),
            "Moves to Junk · Marks as read · Never needs attention"
        );
    }
}
