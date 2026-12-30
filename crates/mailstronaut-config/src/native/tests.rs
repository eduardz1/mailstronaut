use serde_json::{Value, json};

use super::{export, merge, set_managed, to_nix};
use crate::Config;

fn evaluate(text: &str) -> Value {
    super::raw_data(text).expect("raw evaluated data")
}

#[test]
fn hostile_strings_and_keys_survive_a_round_trip_as_inert_data() {
    let value = json!({
        "plain": "ordinary",
        "with space": "not an identifier",
        "in": "reserved word",
        "quote": "a \"quoted\" \\ back\\slash",
        "interpolation": "${builtins.readFile /etc/passwd} and $HOME and $${x}",
        "lines": "first\nsecond\r\n\ttabbed",
        "unicode": "Réinscription · 世界",
        "list": [1, true, null, "x", [], {}],
        "nested": {"empty": {}, "number": 42},
    });
    assert_eq!(
        evaluate(&to_nix(&value).expect("native serialization")),
        value
    );
}

#[test]
fn a_null_age_limit_is_the_complete_history_and_a_number_still_caps_it() {
    let complete = crate::evaluate_unisolated("{ schemaVersion = 1; sync.initialDays = null; }")
        .expect("null limit");
    assert_eq!(complete.sync.initial_days, None);
    let capped = crate::evaluate_unisolated("{ schemaVersion = 1; sync.initialDays = 30; }")
        .expect("explicit limit");
    assert_eq!(capped.sync.initial_days, Some(30));
    let unbounded = crate::evaluate_unisolated("{ schemaVersion = 1; sync.initialDays = 0; }");
    assert!(unbounded.is_err());
}

#[test]
fn how_opaque_the_window_is_survives_writing_and_stays_within_bounds() {
    let read = |theme: &str| {
        let source = format!("{{ schemaVersion = 1; animations = \"off\"; {theme} }}");
        crate::evaluate_unisolated(&source)
    };
    assert_eq!(read("").expect("no theme").theme.opacity.to_string(), "1");
    let theme = "theme = { opacity = 0.43; opaqueWhenMaximized = false; };";
    let config = read(theme).expect("an opacity");
    let written = export(&config).expect("Nix");
    let again = crate::evaluate_unisolated(&written).expect("what was written");
    assert_eq!(again.theme.opacity.to_string(), "0.43");
    assert!(!again.theme.opaque_when_maximized);
    assert_eq!(again.animations, crate::Animations::Off);
    assert!(read("theme.opacity = 1;").is_ok());
    for outside in ["1.1", "-0.1", "43"] {
        assert!(read(&format!("theme.opacity = {outside};")).is_err());
    }
}

#[test]
fn declared_values_win_while_undeclared_ones_and_whole_lists_follow_the_contract() {
    let mut current = json!({
        "appearance": "dark",
        "sync": {"pollSeconds": 60, "initialDays": 7},
        "accounts": [{"id": "ui-added"}],
        "notifications": {"showPreview": true},
    });
    merge(
        &mut current,
        json!({
            "appearance": "light",
            "sync": {"pollSeconds": 300},
            "accounts": [{"id": "declared"}],
        }),
    );
    assert_eq!(
        current,
        json!({
            "appearance": "light",
            "sync": {"pollSeconds": 300, "initialDays": 7},
            "accounts": [{"id": "declared"}],
            "notifications": {"showPreview": true},
        })
    );
    // An explicit empty list disables accounts; a missing one would have kept them.
    merge(&mut current, json!({"accounts": []}));
    assert_eq!(current["accounts"], json!([]));
}

#[test]
fn export_round_trips_the_typed_configuration_and_drops_ownership_and_unset_values() {
    let source = r#"{
          schemaVersion = 1;
          managed = true;
          appearance = "dark";
          sync.pollSeconds = 120;
          accounts = [{
            id = "work";
            provider = "manual";
            address = "person@example.test";
            displayName = "Work ${"$"}{not interpolated}";
            userName = "person";
            imap = { host = "imap.example.test"; port = 993; security = "tls"; };
            smtp = { host = "smtp.example.test"; port = 587; security = "starttls"; };
            auth = { kind = "password"; secretRef = "work-password"; };
          }];
        }"#;
    let config: Config = snix_serde::from_str(source).unwrap();
    assert_eq!(config.validate(), []);
    let exported = export(&config).unwrap();
    assert!(!exported.contains("managed"));
    assert!(!exported.contains("null"));
    let reparsed: Config = snix_serde::from_str(&exported).unwrap();
    assert_eq!(reparsed.validate(), []);
    let mut expected = serde_json::to_value(&config).unwrap();
    expected["managed"] = Value::Bool(false);
    assert_eq!(serde_json::to_value(&reparsed).unwrap(), expected);
}

#[test]
fn ownership_is_set_by_the_deployment_mode() {
    let mut value = json!({"schemaVersion": 1});
    assert!(set_managed(&mut value, false));
    assert_eq!(value["managed"], json!(false));
    for mut invalid in [json!([]), json!(null), json!(false), json!(42)] {
        let before = invalid.clone();
        assert!(!set_managed(&mut invalid, false));
        assert_eq!(invalid, before);
    }
}

#[test]
fn expanded_configuration_cannot_export_an_unimportable_oversized_source() {
    let mut config: Config = snix_serde::from_str("{ schemaVersion = 1; }").expect("config");
    config.spelling.dictionaries = Some(vec!["x".repeat(crate::MAX_SOURCE_BYTES)]);
    assert!(
        config.validate().is_empty(),
        "the evaluator permits bounded expansion beyond the source limit"
    );
    assert!(export(&config).is_err());
    // Escapes expand, so the limit applies after serialization, not to data length.
    assert!(to_nix(&json!({ "text": "\n".repeat(crate::MAX_SOURCE_BYTES / 2) })).is_err());
}
