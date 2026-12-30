//! Rules that sort new mail of an account into folders.

use serde::{Deserialize, Serialize};

/// What happens to new mail in the inbox that fits.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Rule {
    /// What the user calls it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// What a message has to be like.
    pub conditions: Vec<Condition>,
    /// Whether one of the conditions is enough.
    #[serde(default, skip_serializing_if = "is_false")]
    pub any: bool,
    /// The folder it goes to, as Mailstronaut shows its name. `archive`, `trash` and `junk` stand for
    /// the folder with that purpose. No rule after this one is looked at. Without it, the
    /// next ones are.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub move_to: Option<String>,
    /// Whether it counts as read, unless it needs attention because it is for the user.
    #[serde(default, skip_serializing_if = "is_false")]
    pub mark_read: bool,
    /// Whether it gets a star.
    #[serde(default, skip_serializing_if = "is_false")]
    pub star: bool,
    /// Whether it needs attention, if Mailstronaut is not to find out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attention: Option<Attention>,
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "The shape that serde asks for."
)]
const fn is_false(value: &bool) -> bool {
    !*value
}

/// Decided once for all mail that fits.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Attention {
    /// All of it needs attention.
    Always,
    /// None of it does.
    Never,
}

/// One thing that is looked at.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Condition {
    /// `from`, `to` (also Cc), `subject`, `list` (its List-Id), `text`, or the name of any header.
    pub field: String,
    /// How it is compared. Capitals make no difference.
    #[serde(default)]
    pub test: Test,
    /// One of these is enough.
    pub values: Vec<String>,
    /// Whether none of them may be there instead.
    #[serde(default, skip_serializing_if = "is_false")]
    pub not: bool,
}

/// How a value is compared.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Test {
    /// It is somewhere in the field.
    #[default]
    Contains,
    /// It is all of the field, or for people the name or the address.
    Is,
    /// The field begins with it.
    StartsWith,
    /// The field ends with it.
    EndsWith,
}

impl Condition {
    /// Whether this holds for a field which says these things, in small letters.
    #[must_use]
    pub fn holds(&self, said: &[String]) -> bool {
        let found = self.values.iter().any(|value| {
            let value = value.trim().to_lowercase();
            said.iter().any(|said| match self.test {
                Test::Contains => said.contains(&value),
                Test::Is => *said == value,
                Test::StartsWith => said.starts_with(&value),
                Test::EndsWith => said.ends_with(&value),
            })
        });
        found != self.not
    }

    pub(crate) fn is_valid(&self) -> bool {
        !self.field.is_empty()
            && self.field.len() <= 128
            && (self.field.bytes()).all(|byte| byte.is_ascii_graphic() && byte != b':')
            && !self.values.is_empty()
            && self
                .values
                .iter()
                .all(|value| super::validate::valid_text(value))
    }
}

impl Rule {
    /// Whether all or one of the conditions holds, given what a field says.
    pub fn fits(&self, mut said: impl FnMut(&str) -> Vec<String>) -> bool {
        let mut holds = |condition: &Condition| condition.holds(&said(&condition.field));
        if self.any {
            self.conditions.iter().any(holds)
        } else {
            !self.conditions.is_empty() && self.conditions.iter().all(&mut holds)
        }
    }

    pub(crate) fn is_valid(&self) -> bool {
        let named = |name: &Option<String>| name.as_deref().is_none_or(super::validate::valid_text);
        !self.conditions.is_empty()
            && self.conditions.iter().all(Condition::is_valid)
            && named(&self.name)
            && named(&self.move_to)
            && (self.move_to.is_some() || self.mark_read || self.star || self.attention.is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn condition(field: &str, test: Test, values: &[&str]) -> Condition {
        Condition {
            field: field.into(),
            test,
            values: values.iter().copied().map(String::from).collect(),
            not: false,
        }
    }

    fn said(field: &str) -> Vec<String> {
        match field {
            "from" => vec!["ada rossi".into(), "ada@forge.example".into()],
            "subject" => vec!["pipeline failed".into()],
            _ => Vec::new(),
        }
    }

    #[test]
    fn a_condition_holds_for_one_of_its_values() {
        for (field, test, value, holds) in [
            ("from", Test::Contains, "Rossi", true),
            ("from", Test::Is, "Ada@Forge.example", true),
            ("from", Test::Is, "ada", false),
            ("from", Test::EndsWith, "@forge.example", true),
            ("subject", Test::StartsWith, "failed", false),
            ("x-other", Test::Contains, "a", false),
        ] {
            let condition = condition(field, test, &["nothing", value]);
            assert_eq!(condition.holds(&said(field)), holds, "{field} {value}");
        }
    }

    #[test]
    fn all_conditions_have_to_hold_or_one_of_them() {
        let from = condition("from", Test::Contains, &["forge"]);
        let mut fixed = condition("subject", Test::Contains, &["fixed"]);
        let rule = |conditions: &[&Condition], any| Rule {
            conditions: conditions.iter().copied().cloned().collect(),
            any,
            ..Rule::default()
        };
        assert!(!rule(&[&from, &fixed], false).fits(said));
        assert!(rule(&[&from, &fixed], true).fits(said));
        fixed.not = true;
        assert!(rule(&[&from, &fixed], false).fits(said));
        assert!(!rule(&[], false).fits(said));
    }
}
