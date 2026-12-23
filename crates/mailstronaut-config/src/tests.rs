use super::validate::{valid_https, valid_time};
use super::*;

#[test]
fn pure_expression_and_defaults() {
    let result = evaluate_unisolated(
        "let n = 1; in { schemaVersion = if n == 1 then n else 2; accounts = []; }",
    );
    let Ok(config) = result else {
        panic!("valid expression rejected")
    };
    assert_eq!(config.schema_version, 1);
    assert!(config.priority.enabled);
    assert!(config.notifications.enabled);
    assert_eq!(config.sync.poll_seconds, 300);
}

#[test]
fn a_retired_search_section_is_ignored() {
    let config = evaluate_unisolated(
        r#"{ schemaVersion = 1; search = { semantic = false; modelDirectory = "/old"; }; }"#,
    )
    .expect("an existing file stays valid");
    let written = serde_json::to_value(config).expect("configuration");
    assert_eq!(written.get("search"), None);
}

#[test]
fn a_signature_may_span_lines_but_not_carry_other_control_characters() {
    let config = |signature: &str| {
        let signature = signature
            .replace('\\', "\\\\")
            .replace('\n', "\\n")
            .replace('\r', "\\r");
        evaluate_unisolated(&format!(
            r#"{{ schemaVersion = 1; accounts = [{{
                  id = "work"; provider = "manual"; address = "person@example.test";
                  displayName = "Work"; userName = "person"; signature = "{signature}";
                  imap = {{ host = "imap.example.test"; port = 993; security = "tls"; }};
                  smtp = {{ host = "smtp.example.test"; port = 587; security = "starttls"; }};
                  auth = {{ kind = "password"; secretRef = "work-password"; }};
                }}]; }}"#
        ))
    };
    let accepted = config("Person Example\nLaboratoire · Università").expect("multiline");
    assert_eq!(
        accepted.accounts[0].signature.as_deref(),
        Some("Person Example\nLaboratoire · Università")
    );
    for rejected in ["  \n ", "carriage\rreturn", &"x".repeat(4097)] {
        assert!(config(rejected).is_err(), "{rejected:?}");
    }
}

#[test]
fn rejects_unknown_and_impure_inputs_without_echoing_them() {
    for source in [
        "{ schemaVersion = 1; password = \"synthetic-secret\"; }",
        "{ schemaVersion = builtins.readFile /etc/passwd; }",
    ] {
        let error = evaluate_unisolated(source).err();
        assert_eq!(error, Some("invalid configuration expression or schema"));
    }
}

#[test]
fn native_accounts_and_auth_fields() {
    let example = include_str!("../../../examples/config.nix");
    assert!(evaluate_unisolated(example).is_ok());
    let documented = include_str!("../../../docs/CONFIGURATION.md");
    let example = documented
        .split("```nix\n")
        .nth(1)
        .unwrap()
        .split("```")
        .next()
        .unwrap();
    assert!(evaluate_unisolated(example).is_ok());
    let custom = r#"{ kind = "oauth2"; provider = "custom"; clientId = "client";
            secretRef = "oauth"; authorizationUrl = "https://identity.example.edu/authorize";
            tokenUrl = "https://identity.example.edu/token"; scopes = [ "imap" ]; sasl = "xoauth2"; }"#;
    assert!(snix_serde::from_str::<Auth>(custom).is_ok());
    for source in [
        r#"{ kind = "password"; secretRef = "test"; clientId = "hybrid"; }"#,
        r#"{ kind = "password"; secretRef = "test"; clientSecret = "hybrid"; }"#,
        r#"{ kind = "oauth2"; secretRef = "test"; provider = "google"; }"#,
        r#"{ kind = "password"; secretRef = "test"; unknown = true; }"#,
    ] {
        assert!(snix_serde::from_str::<Auth>(source).is_err());
    }
}

#[test]
fn url_and_time_validation_rejects_malformed_values() {
    assert!(valid_https("https://identity.example.test/token"));
    for url in [
        "http://example.test",
        "https://user:synthetic-secret@example.test",
        "https://example.test/#fragment",
        "https://",
        "https://example.test\\path",
    ] {
        assert!(!valid_https(url));
    }
    assert!(valid_time("09:00"));
    assert!(!valid_time("24:60"));
}

#[test]
fn incoming_provider_presets_preserve_explicit_institutional_endpoints() {
    for (provider, host) in [
        ("google", Some("imap.gmail.com")),
        ("icloud", Some("imap.mail.me.com")),
        ("manual", None),
    ] {
        let mut account: Account = serde_json::from_value(serde_json::json!({
            "id":"synthetic", "provider":provider,"address":"reader@example.test",
            "displayName":"Synthetic", "userName":"synthetic",
            "auth":{"kind":"password","secretRef":"fixture"}
        }))
        .expect("account fixture");
        assert_eq!(
            account
                .incoming_endpoint()
                .as_ref()
                .map(|endpoint| endpoint.host.as_str()),
            host
        );
        account.imap = Some(Endpoint {
            host: "imap.example.test".into(),
            port: 143,
            security: Security::Starttls,
        });
        let endpoint = account.incoming_endpoint().expect("explicit endpoint");
        assert_eq!(endpoint.host, "imap.example.test");
        assert_eq!(endpoint.port, 143);
        assert!(matches!(endpoint.security, Security::Starttls));
    }
}

#[test]
fn rejects_unsupported_version_and_oversize_source() {
    assert!(evaluate_unisolated("{ schemaVersion = 2; }").is_err());
    assert!(evaluate_unisolated(&" ".repeat(MAX_SOURCE_BYTES + 1)).is_err());
}

#[test]
fn history_is_complete_unless_an_age_limit_is_declared() {
    assert_eq!(Sync::default().initial_days, None);
    let absent: Sync = serde_json::from_str("{}").expect("absent limit");
    assert_eq!(absent.initial_days, None);
    let cleared: Sync = serde_json::from_str(r#"{"initialDays":null}"#).expect("null limit");
    assert_eq!(cleared.initial_days, None);
    // A configuration that declared the earlier 30-day cap keeps it exactly.
    let explicit: Sync = serde_json::from_str(r#"{"initialDays":30}"#).expect("explicit limit");
    assert_eq!(explicit.initial_days, Some(30));
}

#[test]
fn only_a_declared_age_limit_is_written_out() {
    let written = serde_json::to_value(Sync::default()).expect("serialized sync");
    assert!(written.get("initialDays").is_none());
    let limited = Sync {
        initial_days: Some(7),
        ..Sync::default()
    };
    let written = serde_json::to_value(limited).expect("serialized sync");
    assert_eq!(written["initialDays"], 7);
}
