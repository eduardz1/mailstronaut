//! Turns what was filled in into an account.

use mailstronaut_config::Account;
use serde_json::{Value, json};

#[derive(Default)]
pub struct Draft {
    pub provider: &'static str,
    pub auth: &'static str,
    pub id: String,
    pub incoming_reference: String,
    pub outgoing_reference: String,
    pub name: String,
    pub address: String,
    pub login: String,
    pub smtp_login: String,
    pub imap_host: String,
    pub imap_port: String,
    pub imap_security: &'static str,
    pub smtp_host: String,
    pub smtp_port: String,
    pub smtp_security: &'static str,
    pub client_id: String,
    pub client_secret: String,
    pub authorization_url: String,
    pub token_url: String,
    pub scopes: String,
    pub sasl: &'static str,
    pub separate_password: bool,
    pub aliases: String,
    pub ca_files: Vec<String>,
    pub sent: String,
    pub archive: String,
    pub trash: String,
}

impl Draft {
    pub fn account(&self) -> Result<Account, &'static str> {
        let id = self.id.trim();
        let name = self.name.trim();
        let address = self.address.trim();
        mailstronaut_mail::compose::sender(address, name)
            .map_err(|_| "Email address: enter a valid sender address and name.")?;
        let aliases: Vec<_> = self
            .aliases
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        for address in &aliases {
            mailstronaut_mail::compose::sender(address, name)
                .map_err(|_| "Aliases: enter one valid email address per line.")?;
        }
        let login = if self.login.trim().is_empty() {
            address
        } else {
            self.login.trim()
        };
        let auth = match self.provider {
            "google" => self.oauth("google", &self.incoming_reference),
            "icloud" => json!({"kind": "password", "secretRef": self.incoming_reference}),
            "manual" if self.auth == "password" => {
                json!({"kind": "password", "secretRef": self.incoming_reference})
            }
            "manual" if matches!(self.auth, "microsoft" | "custom") => {
                self.oauth(self.auth, &self.incoming_reference)
            }
            _ => return Err("Choose a supported provider and authentication method."),
        };
        let mut account = json!({
            "id": id, "provider": self.provider, "displayName": name,
            "address": address, "userName": login, "aliases": aliases,
            "smtpUserName": nonempty(&self.smtp_login), "auth": auth,
            "tls": {"caFiles": self.ca_files},
            "folders": {"sent": nonempty(&self.sent), "archive": nonempty(&self.archive), "trash": nonempty(&self.trash)}
        });
        if self.provider == "manual" {
            account["imap"] = endpoint(&self.imap_host, &self.imap_port, self.imap_security)
                .ok_or("Incoming server: enter a host and whole port between 1 and 65535.")?;
            account["smtp"] = endpoint(&self.smtp_host, &self.smtp_port, self.smtp_security)
                .ok_or("Outgoing server: enter a host and whole port between 1 and 65535.")?;
            if self.separate_password && self.auth == "password" {
                account["smtpAuth"] =
                    json!({"kind": "password", "secretRef": self.outgoing_reference});
            }
        }
        serde_json::from_value(account).map_err(|_| "An account field has an unsupported value.")
    }

    fn oauth(&self, provider: &str, reference: &str) -> Value {
        let mut auth = json!({"kind": "oauth2", "provider": provider,
            "clientId": self.client_id.trim(), "clientSecret": nonempty(&self.client_secret),
            "secretRef": reference});
        if provider == "custom" {
            auth["authorizationUrl"] = json!(self.authorization_url.trim());
            auth["tokenUrl"] = json!(self.token_url.trim());
            auth["scopes"] = json!(self.scopes.split_whitespace().collect::<Vec<_>>());
            auth["sasl"] = json!(self.sasl);
        }
        auth
    }
}

/// The identifier and secret in the file Google offers for download with a desktop client.
pub fn google_registration(file: &[u8]) -> Option<(String, String)> {
    let file: Value = serde_json::from_slice(file).ok()?;
    let text = |name: &str| {
        let value = file["installed"][name].as_str()?;
        let usable = !value.is_empty() && value.len() <= 4096 && !value.contains(char::is_control);
        usable.then(|| value.to_owned())
    };
    Some((text("client_id")?, text("client_secret")?))
}

fn nonempty(value: &str) -> Option<&str> {
    let value = value.trim();
    (!value.is_empty()).then_some(value)
}

fn endpoint(host: &str, port: &str, security: &str) -> Option<Value> {
    let port = port.trim().parse::<u16>().ok().filter(|port| *port != 0)?;
    Some(json!({"host": host.trim(), "port": port, "security": security}))
}

#[cfg(test)]
mod tests;
