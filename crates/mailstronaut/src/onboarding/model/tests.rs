use super::*;
use mailstronaut_config::{Auth, OAuthProvider, Provider, Security};

fn example() -> Draft {
    Draft {
        provider: "manual",
        auth: "password",
        id: "university".into(),
        incoming_reference: "synthetic-incoming".into(),
        outgoing_reference: "synthetic-outgoing".into(),
        name: "Éduard Example".into(),
        address: "reader@example.test".into(),
        imap_host: "imap.example.test".into(),
        imap_port: "993".into(),
        imap_security: "tls",
        smtp_host: "smtp.example.test".into(),
        smtp_port: "587".into(),
        smtp_security: "starttls",
        ..Draft::default()
    }
}

#[test]
fn provider_presets_use_the_existing_secure_endpoints_and_authentication() {
    let mut form = example();
    form.provider = "google";
    form.client_id = "registered-public-client".into();
    let google = form.account().expect("Google declaration");
    assert!(matches!(
        google.auth,
        Auth::Oauth2 {
            provider: OAuthProvider::Google,
            ..
        }
    ));
    assert_eq!(
        google.incoming_endpoint().expect("IMAP").host,
        "imap.gmail.com"
    );
    assert!(matches!(
        google.outgoing_endpoint().expect("SMTP").security,
        Security::Starttls
    ));
    form.provider = "icloud";
    form.login = "reader".into();
    let cloud = form.account().expect("iCloud declaration");
    assert!(matches!(cloud.provider, Provider::Icloud));
    assert!(matches!(cloud.auth, Auth::Password { .. }));
    assert_eq!(cloud.user_name, "reader");
    assert_eq!(cloud.outgoing_user_name(), "reader@example.test");
    assert_eq!(cloud.incoming_endpoint().expect("IMAP").port, 993);
}

#[test]
fn only_a_desktop_registration_file_is_imported() {
    let file = br#"{"installed":{"client_id":"id.apps.example.test","project_id":"p","client_secret":"SYNTHETIC","redirect_uris":["http://localhost"]}}"#;
    assert_eq!(
        google_registration(file),
        Some(("id.apps.example.test".into(), "SYNTHETIC".into()))
    );
    let mut form = example();
    form.provider = "google";
    form.client_id = "id.apps.example.test".into();
    form.client_secret = "SYNTHETIC".into();
    let account = form.account().expect("Google declaration");
    assert!(!format!("{account:?}").contains("SYNTHETIC"));
    let Auth::Oauth2 { client_secret, .. } = account.auth else {
        panic!("OAuth declaration");
    };
    assert_eq!(client_secret.expect("secret").as_str(), "SYNTHETIC");
    for other in [
        &br#"{"web":{"client_id":"id","client_secret":"s"}}"#[..],
        br#"{"installed":{"client_id":"id"}}"#,
        b"not json",
    ] {
        assert_eq!(google_registration(other), None);
    }
}

#[test]
fn manual_connections_keep_distinct_logins_references_and_native_advanced_data() {
    let mut form = example();
    form.login = "incoming-login".into();
    form.smtp_login = "outgoing-login".into();
    form.separate_password = true;
    form.aliases = "alias@example.test\nother@example.test".into();
    form.ca_files = vec!["/certificates/institution root.pem".into()];
    form.sent = "Sent items".into();
    let account = form.account().expect("manual account");
    assert_eq!(account.user_name, "incoming-login");
    assert_eq!(account.outgoing_user_name(), "outgoing-login");
    assert!(
        matches!(account.auth, Auth::Password { secret_ref } if secret_ref == "synthetic-incoming")
    );
    assert!(
        matches!(account.smtp_auth, Some(Auth::Password { secret_ref }) if secret_ref == "synthetic-outgoing")
    );
    assert_eq!(account.aliases.len(), 2);
    assert_eq!(account.tls.ca_files, form.ca_files);
    assert_eq!(account.folders.sent.as_deref(), Some("Sent items"));
}

#[test]
fn malformed_sender_and_ports_are_refused_before_a_source_write() {
    let mut form = example();
    form.address = "not an email".into();
    assert!(form.account().is_err());
    form.address = "reader@example.test".into();
    for port in ["0", "65536", "-1", "993.5", ""] {
        form.imap_port = port.into();
        assert!(form.account().is_err());
    }
}
