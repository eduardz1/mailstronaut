//! Checks a configuration before anything uses it.

use core::iter::once;
use std::{collections::HashSet, path::Path};

use super::{
    Config,
    account::{Account, Auth, OAuthProvider, Provider},
};

/// A diagnostic containing only a field name and a static message.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ValidationError {
    /// Field path, without user data.
    pub field: &'static str,
    /// Redacted explanation.
    pub message: &'static str,
}

impl core::fmt::Display for ValidationError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{}: {}", self.field, self.message)
    }
}

/// Validate account-level settings and authentication metadata.
fn validate_accounts(
    accounts: &[Account],
    check: &mut impl FnMut(bool, &'static str, &'static str),
) {
    let mut ids = HashSet::new();
    for account in accounts {
        check(
            valid_id(&account.id) && ids.insert(&account.id),
            "accounts.id",
            "invalid or duplicate account ID",
        );
        check(
            valid_text(&account.address),
            "accounts.address",
            "address required",
        );
        check(
            valid_text(&account.display_name),
            "accounts.displayName",
            "display name required",
        );
        check(
            valid_text(&account.user_name),
            "accounts.userName",
            "username required",
        );
        check(
            account
                .smtp_user_name
                .as_ref()
                .is_none_or(|value| valid_text(value)),
            "accounts.smtpUserName",
            "invalid username",
        );
        check(
            account.aliases.iter().all(|value| valid_text(value)),
            "accounts.aliases",
            "invalid alias",
        );
        check(
            account.signature.as_deref().is_none_or(valid_signature),
            "accounts.signature",
            "invalid signature",
        );
        if matches!(account.provider, Provider::Manual) {
            check(
                account.imap.is_some() && account.smtp.is_some(),
                "accounts",
                "manual accounts require endpoints",
            );
        }
        check(
            account.rules.iter().all(super::Rule::is_valid),
            "accounts.rules",
            "every rule needs conditions with values, and something to do",
        );
        for endpoint in [&account.imap, &account.smtp].into_iter().flatten() {
            check(
                valid_host(&endpoint.host) && endpoint.port != 0,
                "accounts.endpoint",
                "invalid host or port",
            );
        }
        validate_auth(account, check);
        check(
            !matches!(account.provider, Provider::Google)
                || matches!(
                    account.auth,
                    Auth::Oauth2 {
                        provider: OAuthProvider::Google,
                        ..
                    }
                ),
            "accounts.auth",
            "Google requires Google OAuth",
        );
        check(
            !matches!(account.provider, Provider::Icloud)
                || matches!(account.auth, Auth::Password { secret_ref: _ }),
            "accounts.auth",
            "iCloud requires app password authentication",
        );
        check(
            account.tls.ca_files.iter().all(|value| valid_path(value)),
            "accounts.tls.caFiles",
            "absolute paths required",
        );
        for folder in [
            &account.folders.inbox,
            &account.folders.sent,
            &account.folders.drafts,
            &account.folders.trash,
            &account.folders.archive,
        ]
        .into_iter()
        .flatten()
        {
            check(
                valid_text(folder),
                "accounts.folders",
                "invalid mailbox name",
            );
        }
    }
}

/// Validate both incoming and optional outgoing authentication.
fn validate_auth(account: &Account, check: &mut impl FnMut(bool, &'static str, &'static str)) {
    for auth in once(&account.auth).chain(account.smtp_auth.iter()) {
        match auth {
            Auth::Password { secret_ref } => check(
                valid_id(secret_ref),
                "accounts.auth.secretRef",
                "invalid credential reference",
            ),
            Auth::Oauth2 {
                provider,
                client_id,
                client_secret,
                secret_ref,
                authorization_url,
                token_url,
                scopes,
                sasl,
            } => {
                check(
                    valid_text(client_id),
                    "accounts.auth.clientId",
                    "invalid client ID",
                );
                check(
                    client_secret
                        .as_ref()
                        .is_none_or(|secret| valid_text(secret.as_str())),
                    "accounts.auth.clientSecret",
                    "invalid client secret",
                );
                check(
                    valid_id(secret_ref),
                    "accounts.auth.secretRef",
                    "invalid credential reference",
                );
                check(
                    scopes
                        .iter()
                        .all(|scope| valid_text(scope) && !scope.chars().any(char::is_whitespace)),
                    "accounts.auth.scopes",
                    "invalid scopes",
                );
                if matches!(provider, OAuthProvider::Custom) {
                    check(
                        authorization_url.as_deref().is_some_and(valid_https),
                        "accounts.auth.authorizationUrl",
                        "invalid HTTPS endpoint",
                    );
                    check(
                        token_url.as_deref().is_some_and(valid_https),
                        "accounts.auth.tokenUrl",
                        "invalid HTTPS endpoint",
                    );
                    check(
                        !scopes.is_empty(),
                        "accounts.auth.scopes",
                        "scopes required",
                    );
                    check(
                        sasl.is_some(),
                        "accounts.auth.sasl",
                        "SASL mechanism required",
                    );
                } else {
                    check(
                        authorization_url.is_none() && token_url.is_none(),
                        "accounts.auth",
                        "preset endpoints cannot be overridden",
                    );
                }
            }
        }
    }
}

/// Check text for empty or control characters.
/// Several lines are the point of a signature, but other control characters are not.
fn valid_signature(value: &str) -> bool {
    !value.trim().is_empty()
        && value.len() <= 4096
        && value
            .chars()
            .all(|character| !character.is_control() || matches!(character, '\n' | '\t'))
}

pub fn valid_text(value: &str) -> bool {
    !value.trim().is_empty() && !value.chars().any(char::is_control)
}

/// Check a stable identifier.
fn valid_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 256
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

/// Check an absolute path.
fn valid_path(value: &str) -> bool {
    Path::new(value).is_absolute() && valid_text(value)
}

/// Check a local time.
#[expect(
    clippy::missing_const_for_fn,
    reason = "Digits are checked before bounded arithmetic on the byte pattern."
)]
pub fn valid_time(value: &str) -> bool {
    match value.as_bytes() {
        [hour_tens, hour_ones, b':', minute_tens, minute_ones] => {
            hour_tens.is_ascii_digit()
                && hour_ones.is_ascii_digit()
                && minute_tens.is_ascii_digit()
                && minute_ones.is_ascii_digit()
                && (*hour_tens - b'0') * 10 + (*hour_ones - b'0') < 24
                && (*minute_tens - b'0') * 10 + (*minute_ones - b'0') < 60
        }
        _ => false,
    }
}

/// Check an HTTPS endpoint.
pub fn valid_https(value: &str) -> bool {
    !value
        .chars()
        .any(|character| character.is_whitespace() || character.is_control() || character == '\\')
        && url::Url::parse(value).is_ok_and(|url| {
            url.scheme() == "https"
                && url.host().is_some()
                && url.username().is_empty()
                && url.password().is_none()
                && url.fragment().is_none()
        })
}

/// Check a server host.
fn valid_host(value: &str) -> bool {
    !value.is_empty() && !value.chars().any(char::is_whitespace) && url::Host::parse(value).is_ok()
}

impl Config {
    /// The account with this ID.
    #[must_use]
    pub fn account(&self, id: &str) -> Option<&Account> {
        self.accounts.iter().find(|account| account.id == id)
    }

    /// The IDs of all accounts, in the order of the file.
    #[must_use]
    pub fn account_ids(&self) -> Vec<String> {
        let accounts = self.accounts.iter();
        accounts.map(|account| account.id.clone()).collect()
    }

    /// Validate all configuration values without accessing the network or filesystem.
    #[must_use = "Reject invalid configuration before applying it."]
    pub fn validate(&self) -> Vec<ValidationError> {
        let mut errors = Vec::new();
        let mut check = |ok: bool, field: &'static str, message: &'static str| {
            if !ok {
                errors.push(ValidationError { field, message });
            }
        };
        check(
            self.schema_version == 1,
            "schemaVersion",
            "only version 1 is supported",
        );
        check(
            self.sync
                .initial_days
                .is_none_or(|days| (1..=3650).contains(&days)),
            "sync.initialDays",
            "outside supported range",
        );
        check(
            (30..=86400).contains(&self.sync.poll_seconds),
            "sync.pollSeconds",
            "outside supported range",
        );
        check(
            (1..=8760).contains(&self.priority.max_ttl_hours),
            "priority.maxTtlHours",
            "outside supported range",
        );
        for name in [&self.theme.light, &self.theme.dark].into_iter().flatten() {
            check(valid_id(name), "theme", "expected the name of a theme file");
        }
        check(
            (0. ..=1.).contains(&self.theme.opacity),
            "theme.opacity",
            "expected a number from 0 to 1",
        );
        if let Some(zone) = self.time_zone.as_ref() {
            check(
                zone.parse::<chrono_tz::Tz>().is_ok(),
                "timeZone",
                "unknown time zone",
            );
        }
        check(
            valid_time(&self.reminders.morning),
            "reminders.morning",
            "expected HH:MM",
        );
        check(
            valid_time(&self.reminders.evening),
            "reminders.evening",
            "expected HH:MM",
        );
        validate_accounts(&self.accounts, &mut check);
        errors
    }
}
