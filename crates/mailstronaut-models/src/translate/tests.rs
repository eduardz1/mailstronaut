//! Checks without a model, and one with the models installed on this computer.

use super::*;

fn model(from: &str, to: &str) -> Installed {
    Installed {
        from: from.into(),
        to: to.into(),
        directory: PathBuf::new(),
    }
}

#[test]
fn english_joins_languages_without_a_model_between_them() {
    let models = [model("en", "it"), model("en", "fr"), model("fr", "en")];
    let steps = |from, to| route(&models, from, to).map(|route| route.len());
    assert_eq!(steps("fr", "en"), Some(1));
    assert_eq!(steps("fr", "it"), Some(2));
    assert_eq!(steps("it", "fr"), None);
    assert_eq!(steps("en", "en"), None);
    assert_eq!(targets(&models, "fr"), ["en", "it"]);
    assert_eq!(targets(&models, "de").len(), 0);
}

#[test]
fn only_complete_models_are_offered() {
    let root = tempfile::tempdir().expect("directory");
    for (name, complete) in [("fr-en", true), ("en-fr", false), ("notes", true)] {
        let folder = root.path().join(name);
        fs::create_dir(&folder).expect("folder");
        if complete {
            fs::write(folder.join("model.json"), "{}").expect("file");
        }
    }
    let found = installed(&[root.path().into(), root.path().join("absent")]);
    assert_eq!(found.len(), 1);
    assert_eq!((found[0].from.as_str(), found[0].to.as_str()), ("fr", "en"));
    assert!(Translator::load(&found[0]).is_err());
}

#[test]
fn the_language_of_a_message_is_recognised() {
    for (text, expected) in [
        (
            "Merci de nous faire parvenir votre dossier avant vendredi",
            Some("fr"),
        ),
        (
            "La riunione è stata spostata a giovedì mattina alle dieci",
            Some("it"),
        ),
        (
            "The meeting has been moved to Thursday morning at ten",
            Some("en"),
        ),
        ("ok", None),
        ("https://example.test/merci-de-votre-visite-a-tous", None),
    ] {
        assert_eq!(language(text), expected, "{text}");
    }
}

/// `MAILSTRONAUT_TRANSLATION_DIR=... cargo test --release -p mailstronaut-models translate
///  -- --ignored --nocapture`
#[test]
#[ignore = "needs installed translation models"]
fn installed_models_translate_mail() {
    const MAIL: &str = include_str!("french.txt");
    let directory = std::env::var_os("MAILSTRONAUT_TRANSLATION_DIR").expect("directory");
    let models = installed(&[directory.into()]);
    let route = route(&models, "fr", "en").expect("model");
    let started = std::time::Instant::now();
    let translator = Translator::load(&route[0]).expect("loaded");
    println!("loaded in {:?}", started.elapsed());
    let running = AtomicBool::new(false);
    let started = std::time::Instant::now();
    let english = translator
        .translate(&[MAIL.into()], &running)
        .expect("translated");
    println!("{}\ntranslated in {:?}", english[0], started.elapsed());
    for kept in [
        "16 January",
        "B204",
        "24 December",
        "4 January",
        "https://example.test/dossier?id=42",
        "secretariat@example.test",
        "\n- ",
        "\n2. ",
    ] {
        assert!(english[0].contains(kept), "{kept}");
    }
    let link = |text: &str, link| Piece {
        text: text.into(),
        link,
    };
    let passages = translator
        .passages(
            &[vec![
                link("Pour confirmer votre inscription, ", false),
                link("cliquez ici", true),
                link(" avant vendredi.", false),
            ]],
            &running,
        )
        .expect("translated");
    println!("{passages:?}");
    assert!(passages[0][1].to_lowercase().contains("click here"));
    let stopped = AtomicBool::new(true);
    assert_eq!(
        translator.translate(&[MAIL.into()], &stopped),
        Err(Error::Cancelled)
    );
}
