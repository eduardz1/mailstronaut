//! What Mailstronaut's configuration can say. It never holds a password or token.

mod account;
pub mod helper;
pub mod keymap;
pub mod native;
pub mod persistence;
pub mod process;
mod rule;
pub mod source;
pub mod theme;
mod validate;

pub use account::{
    Account, Auth, ClientSecret, Endpoint, Folders, OAuthProvider, Provider, Sasl, Security, Tls,
};
pub use rule::{Attention, Condition, Rule, Test};
pub use validate::ValidationError;

use serde::{Deserialize, Deserializer, Serialize};

/// Configuration format supported by this crate.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[non_exhaustive]
pub struct Config {
    /// Format version, currently 1.
    pub schema_version: u32,
    /// Whether the source is externally managed.
    #[serde(default)]
    pub managed: bool,
    /// Time zone identifier.
    pub time_zone: Option<String>,
    /// Light or dark.
    #[serde(default)]
    pub appearance: Appearance,
    /// Whether things move on their way.
    #[serde(default)]
    pub animations: Animations,
    /// Colours of one's own.
    #[serde(default)]
    pub theme: Theme,
    /// Background operation settings.
    #[serde(default)]
    pub background: Background,
    /// Notification settings.
    #[serde(default)]
    pub notifications: Notifications,
    /// Synchronization limits.
    #[serde(default)]
    pub sync: Sync,
    /// Search needs no configuration any more. Files written before then stay valid.
    #[serde(default, rename = "search", skip_serializing)]
    _search: Option<serde::de::IgnoredAny>,
    /// Checking the spelling of what is written.
    #[serde(default)]
    pub spelling: Spelling,
    /// Reading mail in another language.
    #[serde(default)]
    pub translation: Translation,
    /// Pictures beside the people in the list.
    #[serde(default)]
    pub pictures: Pictures,
    /// Programs that may read the mail for the user.
    #[serde(default)]
    pub assistants: Assistants,
    /// Local priority configuration.
    #[serde(default)]
    pub priority: Priority,
    /// Default reminder times.
    #[serde(default)]
    pub reminders: Reminders,
    /// Declarative account list.
    #[serde(default)]
    pub accounts: Vec<Account>,
}

/// Light or dark.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum Appearance {
    #[default]
    /// Follow the system theme.
    System,
    /// Use the light theme.
    Light,
    /// Use the dark theme.
    Dark,
}

/// Whether things move on their way, or are at once where they go.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum Animations {
    #[default]
    /// As the desktop has it.
    System,
    /// They move.
    On,
    /// Nothing moves.
    Off,
}

/// Colours. `NAME` as `light` or `dark` is the file `themes/NAME.nix` beside the configuration.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
#[non_exhaustive]
pub struct Theme {
    /// The colours in the light. Absent for the built-in ones.
    pub light: Option<String>,
    /// The colours in the dark.
    pub dark: Option<String>,
    /// How opaque the window is, from 0 to 1. What is behind it shows through, blurred, on
    /// desktops that can do that.
    #[serde(deserialize_with = "number")]
    pub opacity: f64,
    /// Whether the window is opaque anyway while it is maximized or full screen.
    pub opaque_when_maximized: bool,
}

/// To Nix, `1` is of another kind than `0.5`.
fn number<'de, D: Deserializer<'de>>(source: D) -> Result<f64, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Number {
        Whole(i32),
        Part(f64),
    }
    Number::deserialize(source).map(|number| match number {
        Number::Whole(whole) => whole.into(),
        Number::Part(part) => part,
    })
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            light: None,
            dark: None,
            opacity: 1.,
            opaque_when_maximized: true,
        }
    }
}

/// Background operation settings.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
#[non_exhaustive]
pub struct Background {
    /// Keep running after the window closes.
    pub enabled: bool,
}

/// Notification settings.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
#[non_exhaustive]
pub struct Notifications {
    /// Enable notifications.
    pub enabled: bool,
    /// Include private message previews.
    pub show_preview: bool,
}

impl Default for Notifications {
    fn default() -> Self {
        Self {
            enabled: true,
            show_preview: false,
        }
    }
}

/// Synchronization limits.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
#[non_exhaustive]
pub struct Sync {
    /// Keep accounts up to date while the application runs. When false, mail is
    /// fetched only by an explicit request in Settings.
    pub automatic: bool,
    /// Oldest mail to fetch, in days before each sync. Absent or null fetches the complete
    /// history of every synchronized folder. Declaring or changing a limit never deletes
    /// cached mail.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub initial_days: Option<u32>,
    /// Polling interval in seconds.
    pub poll_seconds: u32,
}

impl Default for Sync {
    fn default() -> Self {
        Self {
            automatic: true,
            initial_days: None,
            poll_seconds: 300,
        }
    }
}

/// Local priority analysis settings.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
#[non_exhaustive]
pub struct Priority {
    /// Whether analysis is enabled.
    pub enabled: bool,
    /// How long mail without a deadline may stay in the priority group, in hours.
    pub max_ttl_hours: u32,
}

impl Default for Priority {
    fn default() -> Self {
        Self {
            enabled: true,
            max_ttl_hours: 168,
        }
    }
}

/// Checking the spelling of messages while they are written, with the Hunspell dictionaries
/// installed on this computer.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
#[non_exhaustive]
pub struct Spelling {
    /// Whether misspelled words are marked.
    pub enabled: bool,
    /// Names of the dictionaries to use, such as `en_GB`. Absent or null uses every one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dictionaries: Option<Vec<String>>,
}

impl Default for Spelling {
    fn default() -> Self {
        Self {
            enabled: true,
            dictionaries: None,
        }
    }
}

/// Translation with the models installed on this computer.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
#[non_exhaustive]
pub struct Translation {
    /// The language to read mail in, such as `en`. Absent or null follows the desktop.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub into: Option<String>,
}

/// Pictures that people chose for their address, from Libravatar and through it Gravatar, and
/// logos that companies publish.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
#[non_exhaustive]
pub struct Pictures {
    /// Whether to look them up. That tells the directory which known addresses write here.
    pub enabled: bool,
}

/// Assistants on this computer, which reach the mail with `mailstronaut mcp`.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
#[non_exhaustive]
pub struct Assistants {
    /// Whether they may search and read mail, and leave drafts.
    pub enabled: bool,
}

/// Default reminder times in local time.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
#[non_exhaustive]
pub struct Reminders {
    /// Morning time in HH:MM format.
    pub morning: String,
    /// Evening time in HH:MM format.
    pub evening: String,
}

impl Default for Reminders {
    fn default() -> Self {
        Self {
            morning: "09:00".into(),
            evening: "18:00".into(),
        }
    }
}

/// Maximum configuration source size in bytes.
pub const MAX_SOURCE_BYTES: usize = 256 * 1024;

/// Evaluate a configuration without the child process and its limits.
#[cfg(test)]
fn evaluate_unisolated(source: &str) -> Result<Config, &'static str> {
    if source.len() > MAX_SOURCE_BYTES {
        return Err("configuration exceeds the source size limit");
    }
    let config: Config =
        snix_serde::from_str(source).map_err(|_| "invalid configuration expression or schema")?;
    if !config.validate().is_empty() {
        return Err("configuration validation failed");
    }
    Ok(config)
}

#[cfg(test)]
#[expect(
    clippy::unwrap_used,
    reason = "Synthetic tests use direct assertions and fixture extraction."
)]
mod tests;
