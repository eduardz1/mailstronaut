//! The settings the page can change, and how they are written back.

use mailstronaut_config::{Animations, Appearance, Config, native, source::Ownership};
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc};

pub(super) const SYSTEM_ZONE: &str = "System time zone";

pub struct Snapshot {
    pub path: Option<PathBuf>,
    pub config: Option<Arc<Config>>,
    pub revision: u64,
    pub ownership: Ownership,
    pub error: Option<String>,
}

impl Snapshot {
    /// The accounts, by their short names.
    pub(super) fn names(&self) -> impl Iterator<Item = &str> {
        let accounts = self.config.iter().flat_map(|config| &config.accounts);
        accounts.map(|account| account.id.as_str())
    }
}

#[derive(Clone, PartialEq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "Independent preferences mirror boolean configuration fields, not a state machine"
)]
pub(super) struct Values {
    pub(super) appearance: String,
    pub(super) animations: String,
    /// Of the window, in percent.
    pub(super) opacity: f64,
    pub(super) automatic: bool,
    pub(super) background: bool,
    pub(super) poll_seconds: f64,
    pub(super) initial_days: f64,
    pub(super) notifications: bool,
    pub(super) previews: bool,
    pub(super) zone: String,
    pub(super) morning: String,
    pub(super) evening: String,
    pub(super) priority: bool,
    pub(super) spelling: bool,
    pub(super) assistants: bool,
    pub(super) pictures: bool,
    /// Names of the dictionaries in use, or every one.
    pub(super) dictionaries: Option<Vec<String>>,
    /// The language to read mail in, or none for that of the desktop.
    pub(super) into: String,
}

impl Values {
    pub(super) fn from_config(config: &Config) -> Self {
        Self {
            appearance: match config.appearance {
                Appearance::Dark => "dark",
                Appearance::Light => "light",
                _ => "system",
            }
            .into(),
            animations: match config.animations {
                Animations::On => "on",
                Animations::Off => "off",
                _ => "system",
            }
            .into(),
            opacity: (100. * config.theme.opacity).round(),
            automatic: config.sync.automatic,
            background: config.background.enabled,
            poll_seconds: f64::from(config.sync.poll_seconds),
            initial_days: f64::from(config.sync.initial_days.unwrap_or_default()),
            notifications: config.notifications.enabled,
            previews: config.notifications.show_preview,
            zone: config.time_zone.clone().unwrap_or_default(),
            morning: config.reminders.morning.clone(),
            evening: config.reminders.evening.clone(),
            priority: config.priority.enabled,
            spelling: config.spelling.enabled,
            assistants: config.assistants.enabled,
            pictures: config.pictures.enabled,
            dictionaries: config.spelling.dictionaries.clone(),
            into: config.translation.into.clone().unwrap_or_default(),
        }
    }

    #[expect(
        clippy::float_cmp,
        reason = "Compare staged widget values exactly; a tolerance could hide an unsaved edit"
    )]
    pub(super) fn patch(&self, baseline: &Self) -> Result<Value, &'static str> {
        let mut patch = json!({});
        if self.appearance != baseline.appearance {
            native::merge(&mut patch, json!({"appearance": self.appearance}));
        }
        if self.animations != baseline.animations {
            native::merge(&mut patch, json!({"animations": self.animations}));
        }
        if self.opacity != baseline.opacity {
            let opacity = self.opacity / 100.;
            native::merge(&mut patch, json!({"theme": {"opacity": opacity}}));
        }
        if self.automatic != baseline.automatic {
            native::merge(&mut patch, json!({"sync": {"automatic": self.automatic}}));
        }
        if self.background != baseline.background {
            native::merge(
                &mut patch,
                json!({"background": {"enabled": self.background}}),
            );
        }
        if self.poll_seconds != baseline.poll_seconds {
            // Kit supplies f64; standard parsing accepts only a whole, nonnegative
            // u32 without a lossy numeric cast. The schema sets bounds.
            let seconds = self
                .poll_seconds
                .to_string()
                .parse::<u32>()
                .map_err(|_| "sync.pollSeconds requires a whole number of seconds.")?;
            native::merge(&mut patch, json!({"sync": {"pollSeconds": seconds}}));
        }
        if self.initial_days != baseline.initial_days {
            let days = self
                .initial_days
                .to_string()
                .parse::<u32>()
                .map_err(|_| "sync.initialDays requires a whole number of days.")?;
            native::merge(
                &mut patch,
                json!({"sync": {"initialDays": if days == 0 { None } else { Some(days) }}}),
            );
        }
        if self.notifications != baseline.notifications {
            native::merge(
                &mut patch,
                json!({"notifications": {"enabled": self.notifications}}),
            );
        }
        if self.previews != baseline.previews {
            native::merge(
                &mut patch,
                json!({"notifications": {"showPreview": self.previews}}),
            );
        }
        if self.zone != baseline.zone {
            let zone = self.zone.trim();
            native::merge(
                &mut patch,
                json!({"timeZone": if zone.is_empty() { None } else { Some(zone) }}),
            );
        }
        if self.morning != baseline.morning {
            native::merge(
                &mut patch,
                json!({"reminders": {"morning": self.morning.trim()}}),
            );
        }
        if self.evening != baseline.evening {
            native::merge(
                &mut patch,
                json!({"reminders": {"evening": self.evening.trim()}}),
            );
        }
        if self.priority != baseline.priority {
            native::merge(&mut patch, json!({"priority": {"enabled": self.priority}}));
        }
        if self.pictures != baseline.pictures {
            native::merge(&mut patch, json!({"pictures": {"enabled": self.pictures}}));
        }
        if self.assistants != baseline.assistants {
            native::merge(
                &mut patch,
                json!({"assistants": {"enabled": self.assistants}}),
            );
        }
        if self.spelling != baseline.spelling {
            native::merge(&mut patch, json!({"spelling": {"enabled": self.spelling}}));
        }
        if self.into != baseline.into {
            let into = (!self.into.is_empty()).then_some(&self.into);
            native::merge(&mut patch, json!({"translation": {"into": into}}));
        }
        if self.dictionaries != baseline.dictionaries {
            native::merge(
                &mut patch,
                json!({"spelling": {"dictionaries": self.dictionaries}}),
            );
        }
        Ok(patch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn background_preference_patches_only_the_explicit_setting() {
        let config: Config =
            serde_json::from_value(json!({"schemaVersion": 1, "accounts": []})).expect("config");
        let baseline = Values::from_config(&config);
        let mut changed = baseline.clone();
        changed.background = true;
        assert_eq!(
            changed.patch(&baseline).expect("enable"),
            json!({"background": {"enabled": true}})
        );
        assert_eq!(
            baseline.patch(&changed).expect("disable"),
            json!({"background": {"enabled": false}})
        );
    }

    #[test]
    fn history_limit_can_be_set_and_cleared_without_changing_other_settings() {
        let config: Config =
            serde_json::from_value(json!({"schemaVersion": 1, "accounts": []})).expect("config");
        let baseline = Values::from_config(&config);
        let mut draft = baseline.clone();
        draft.initial_days = 30.;
        assert_eq!(
            draft.patch(&baseline).expect("limit"),
            json!({"sync": {"initialDays": 30}})
        );
        assert_eq!(
            baseline.patch(&draft).expect("clear"),
            json!({"sync": {"initialDays": null}})
        );
        draft.initial_days = 1.5;
        assert!(draft.patch(&baseline).is_err());
    }
}
