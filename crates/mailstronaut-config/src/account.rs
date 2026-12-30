//! A mail account: its addresses, its servers and how to sign in to it.

use serde::{Deserialize, Serialize};

use crate::Rule;

/// A configured mailbox; credentials are referenced, never embedded.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[non_exhaustive]
pub struct Account {
    /// Stable account identifier.
    pub id: String,
    /// Provider preset.
    pub provider: Provider,
    /// Address presented to recipients.
    pub address: String,
    /// Display name.
    pub display_name: String,
    /// Incoming login.
    pub user_name: String,
    /// Optional outgoing login (otherwise incoming login).
    pub smtp_user_name: Option<String>,
    /// Additional sender identities.
    #[serde(default)]
    pub aliases: Vec<String>,
    /// Plain text added to new messages, without the `-- ` delimiter.
    pub signature: Option<String>,
    /// Incoming endpoint (required for manual accounts).
    pub imap: Option<Endpoint>,
    /// Outgoing endpoint (required for manual accounts).
    pub smtp: Option<Endpoint>,
    /// Incoming authentication.
    pub auth: Auth,
    /// Optional distinct outgoing authentication.
    pub smtp_auth: Option<Auth>,
    /// Certificate authority files.
    #[serde(default)]
    pub tls: Tls,
    /// Optional mailbox overrides.
    #[serde(default)]
    pub folders: Folders,
    /// What sorts new mail, in this order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<Rule>,
}

impl Account {
    /// How to sign in: outgoing mail has its own way only if one is given.
    #[must_use]
    pub fn auth_for(&self, outgoing: bool) -> &Auth {
        self.smtp_auth
            .as_ref()
            .filter(|_| outgoing)
            .unwrap_or(&self.auth)
    }
    /// Effective submission endpoint, always requiring implicit TLS or STARTTLS.
    #[must_use]
    pub fn outgoing_endpoint(&self) -> Option<Endpoint> {
        self.smtp.clone().or_else(|| {
            let host = match self.provider {
                Provider::Google => "smtp.gmail.com",
                Provider::Icloud => "smtp.mail.me.com",
                Provider::Manual => return None,
            };
            Some(Endpoint {
                host: host.into(),
                port: 587,
                security: Security::Starttls,
            })
        })
    }
    /// Explicit outgoing login wins; iCloud otherwise requires the full address.
    #[must_use]
    pub fn outgoing_user_name(&self) -> &str {
        self.smtp_user_name.as_deref().unwrap_or({
            if matches!(self.provider, Provider::Icloud) {
                self.address.as_str()
            } else {
                self.user_name.as_str()
            }
        })
    }
    /// The name of the inbox on the server.
    #[must_use]
    pub fn inbox(&self) -> &str {
        self.folders.inbox.as_deref().unwrap_or("INBOX")
    }

    /// Effective incoming endpoint: explicit configuration overrides the provider
    /// preset. Institutional/manual accounts always require an explicit endpoint.
    #[must_use]
    pub fn incoming_endpoint(&self) -> Option<Endpoint> {
        self.imap.clone().or_else(|| {
            let host = match self.provider {
                Provider::Google => "imap.gmail.com",
                Provider::Icloud => "imap.mail.me.com",
                Provider::Manual => return None,
            };
            Some(Endpoint {
                host: host.into(),
                port: 993,
                security: Security::Tls,
            })
        })
    }
}

/// Supported endpoint presets.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum Provider {
    /// Google preset.
    Google,
    /// iCloud preset.
    Icloud,
    /// Manually configured servers.
    Manual,
}

/// Mail server endpoint.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[non_exhaustive]
pub struct Endpoint {
    /// Server hostname.
    pub host: String,
    /// TCP port.
    pub port: u16,
    /// Required transport encryption.
    pub security: Security,
}

/// Required transport encryption.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum Security {
    /// Implicit TLS.
    Tls,
    /// Required STARTTLS.
    Starttls,
}

/// The part of a desktop registration that Google calls a client secret. It is part of the
/// application, not of an account, and grants no access to mail. Debug omits it all the same.
#[derive(Clone, Deserialize, Eq, PartialEq, Serialize)]
#[serde(transparent)]
pub struct ClientSecret(String);

impl ClientSecret {
    /// The value for the token endpoint.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl core::fmt::Debug for ClientSecret {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("ClientSecret([REDACTED])")
    }
}

/// Authentication metadata. Secret values are held in a credential service.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(
    try_from = "RawAuth",
    tag = "kind",
    rename_all = "lowercase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
#[non_exhaustive]
pub enum Auth {
    /// Password or app password stored by reference.
    Password {
        /// Credential identifier.
        secret_ref: String,
    },
    /// Public-client OAuth metadata.
    Oauth2 {
        /// OAuth provider.
        provider: OAuthProvider,
        /// Public client identifier.
        client_id: String,
        /// What Google issues along with a desktop client's identifier.
        client_secret: Option<ClientSecret>,
        /// Credential identifier.
        secret_ref: String,
        /// Custom authorization endpoint.
        authorization_url: Option<String>,
        /// Custom token endpoint.
        token_url: Option<String>,
        /// OAuth scopes.
        #[serde(default)]
        scopes: Vec<String>,
        /// SASL mechanism.
        sasl: Option<Sasl>,
    },
}

/// A typed map avoids Snix's `deserialize_any` string display conversion.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawAuth {
    /// Corresponding authentication field.
    kind: AuthKind,
    /// Corresponding authentication field.
    secret_ref: String,
    /// Corresponding authentication field.
    provider: Option<OAuthProvider>,
    /// Corresponding authentication field.
    client_id: Option<String>,
    /// Corresponding authentication field.
    client_secret: Option<ClientSecret>,
    /// Corresponding authentication field.
    authorization_url: Option<String>,
    /// Corresponding authentication field.
    token_url: Option<String>,
    /// Corresponding authentication field.
    scopes: Option<Vec<String>>,
    /// Corresponding authentication field.
    sasl: Option<Sasl>,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
/// Typed authentication discriminator.
enum AuthKind {
    /// Password authentication.
    Password,
    /// OAuth authentication.
    Oauth2,
}

impl TryFrom<RawAuth> for Auth {
    type Error = &'static str;
    fn try_from(raw: RawAuth) -> Result<Self, Self::Error> {
        match raw.kind {
            AuthKind::Password => {
                if raw.provider.is_some()
                    || raw.client_id.is_some()
                    || raw.client_secret.is_some()
                    || raw.authorization_url.is_some()
                    || raw.token_url.is_some()
                    || raw.scopes.is_some()
                    || raw.sasl.is_some()
                {
                    return Err("password authentication has OAuth fields");
                }
                Ok(Self::Password {
                    secret_ref: raw.secret_ref,
                })
            }
            AuthKind::Oauth2 => Ok(Self::Oauth2 {
                provider: raw.provider.ok_or("OAuth provider required")?,
                client_id: raw.client_id.ok_or("OAuth client ID required")?,
                client_secret: raw.client_secret,
                secret_ref: raw.secret_ref,
                authorization_url: raw.authorization_url,
                token_url: raw.token_url,
                scopes: raw.scopes.unwrap_or_default(),
                sasl: raw.sasl,
            }),
        }
    }
}

/// OAuth provider.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum OAuthProvider {
    /// Google preset.
    Google,
    /// Microsoft preset.
    Microsoft,
    /// Custom provider.
    Custom,
}

/// OAuth SASL mechanism.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum Sasl {
    /// XOAUTH2 mechanism.
    Xoauth2,
    /// OAUTHBEARER mechanism.
    Oauthbearer,
}

/// Additional trusted certificate files.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
#[non_exhaustive]
pub struct Tls {
    /// Absolute paths to CA files.
    pub ca_files: Vec<String>,
}

/// Explicit server mailbox mappings.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
#[non_exhaustive]
pub struct Folders {
    /// Inbox override.
    pub inbox: Option<String>,
    /// Sent override.
    pub sent: Option<String>,
    /// Drafts override.
    pub drafts: Option<String>,
    /// Trash override.
    pub trash: Option<String>,
    /// Archive override.
    pub archive: Option<String>,
}
