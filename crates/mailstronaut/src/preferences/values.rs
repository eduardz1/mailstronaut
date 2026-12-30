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
    /// Opaque anyway while it is maximized.
    pub(super) solid: bool,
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
            solid: config.theme.opaque_when_maximized,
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
        let filled = |text: &str| (!text.trim().is_empty()).then(|| text.trim().to_owned());
        let mut patch = json!({});
        let mut set = |changed: bool, value: Value| {
            if changed {
                native::merge(&mut patch, value);
            }
        };
        set(
            self.appearance != baseline.appearance,
            json!({"appearance": self.appearance}),
        );
        set(
            self.animations != baseline.animations,
            json!({"animations": self.animations}),
        );
        set(
            self.opacity != baseline.opacity,
            json!({"theme": {"opacity": self.opacity / 100.}}),
        );
        set(
            self.solid != baseline.solid,
            json!({"theme": {"opaqueWhenMaximized": self.solid}}),
        );
        set(
            self.automatic != baseline.automatic,
            json!({"sync": {"automatic": self.automatic}}),
        );
        set(
            self.background != baseline.background,
            json!({"background": {"enabled": self.background}}),
        );
        if self.poll_seconds != baseline.poll_seconds {
            // Kit supplies f64; standard parsing accepts only a whole, nonnegative
            // u32 without a lossy numeric cast. The schema sets bounds.
            let seconds = self
                .poll_seconds
                .to_string()
                .parse::<u32>()
                .map_err(|_| "sync.pollSeconds requires a whole number of seconds.")?;
            set(true, json!({"sync": {"pollSeconds": seconds}}));
        }
        if self.initial_days != baseline.initial_days {
            let days = self
                .initial_days
                .to_string()
                .parse::<u32>()
                .map_err(|_| "sync.initialDays requires a whole number of days.")?;
            let days = (days != 0).then_some(days);
            set(true, json!({"sync": {"initialDays": days}}));
        }
        set(
            self.notifications != baseline.notifications,
            json!({"notifications": {"enabled": self.notifications}}),
        );
        set(
            self.previews != baseline.previews,
            json!({"notifications": {"showPreview": self.previews}}),
        );
        set(
            self.zone != baseline.zone,
            json!({"timeZone": filled(&self.zone)}),
        );
        set(
            self.morning != baseline.morning,
            json!({"reminders": {"morning": self.morning.trim()}}),
        );
        set(
            self.evening != baseline.evening,
            json!({"reminders": {"evening": self.evening.trim()}}),
        );
        set(
            self.priority != baseline.priority,
            json!({"priority": {"enabled": self.priority}}),
        );
        set(
            self.pictures != baseline.pictures,
            json!({"pictures": {"enabled": self.pictures}}),
        );
        set(
            self.assistants != baseline.assistants,
            json!({"assistants": {"enabled": self.assistants}}),
        );
        set(
            self.spelling != baseline.spelling,
            json!({"spelling": {"enabled": self.spelling}}),
        );
        set(
            self.into != baseline.into,
            json!({"translation": {"into": filled(&self.into)}}),
        );
        set(
            self.dictionaries != baseline.dictionaries,
            json!({"spelling": {"dictionaries": self.dictionaries}}),
        );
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
