use super::*;

fn passage(pieces: &[(&str, bool)]) -> Vec<Piece> {
    pieces
        .iter()
        .map(|(text, link)| Piece {
            text: (*text).into(),
            link: *link,
        })
        .collect()
}

/// Look every text up, or mark it as asked for.
fn with(known: &[(&str, &str)], pieces: &[(&str, bool)]) -> Vec<String> {
    translate(&[passage(pieces)], |texts| {
        Ok(texts
            .iter()
            .map(|text| {
                known
                    .iter()
                    .find(|(from, _)| from == text)
                    .map_or_else(|| format!("[{text}]"), |(_, to)| (*to).to_owned())
            })
            .collect())
    })
    .expect("translated")
    .remove(0)
}

#[test]
fn a_link_keeps_its_words_wherever_they_went() {
    let known = [
        ("Cliquez ici pour payer.", "To pay, click here."),
        ("ici", "Here"),
    ];
    let pieces = [("Cliquez ", false), ("ici", true), (" pour payer.", false)];
    let long = [
        (
            "Pour finir, cliquez ici avant vendredi.",
            "To finish, click here before Friday.",
        ),
        ("cliquez ici", "click here"),
        ("avant vendredi.", "before Friday."),
    ];
    let three = [
        ("Pour finir, ", false),
        ("cliquez ici", true),
        (" avant vendredi.", false),
    ];
    assert_eq!(
        with(&long, &three),
        ["To finish, ", "click here", " before Friday."]
    );
    let three = [
        ("Pour finir, ", false),
        ("cliquez ici", true),
        (" avant", false),
    ];
    let long = [
        (
            "Pour finir, cliquez ici avant",
            "To finish, click here before",
        ),
        ("cliquez ici", "click here"),
        ("avant", "before"),
    ];
    assert_eq!(
        with(&long, &three),
        ["To finish, ", "click here", " before"]
    );
    assert_eq!(with(&known, &pieces), ["To pay, click ", "here", "."]);
}

#[test]
fn emphasis_that_is_not_found_is_dropped_and_no_word_is_lost() {
    let known = [
        ("Date limite : vendredi", "Deadline: Friday"),
        ("Date limite :", "Deadline:"),
        ("vendredi", "Friday"),
    ];
    let pieces = [("Date limite :", false), (" vendredi", false)];
    assert_eq!(with(&known, &pieces), ["Deadline: ", "Friday"]);
    let known = [
        ("Nous vous remercions", "Thank you"),
        ("Nous vous re", "We you"),
    ];
    let pieces = [("Nous vous re", false), ("mercions", false)];
    assert_eq!(with(&known, &pieces), ["Thank you", ""]);
}

#[test]
fn emphasis_does_not_spread_to_words_around_it_that_were_put_differently() {
    let known = [
        (
            "I will send you the two missing documents next week.",
            "Je vous enverrai les deux documents manquants la semaine prochaine.",
        ),
        ("I will send you", "Je vais vous envoyer"),
        ("the two missing documents", "les deux documents manquants"),
        ("next week.", "la semaine prochaine."),
    ];
    let pieces = [
        ("I will send you ", false),
        ("the two missing documents", false),
        (" next week.", false),
    ];
    assert_eq!(
        with(&known, &pieces),
        [
            "Je vous enverrai ",
            "les deux documents manquants ",
            "la semaine prochaine."
        ]
    );
}

#[test]
fn a_lost_link_is_translated_in_place() {
    let known = [
        ("Voir le site", "Visit us"),
        ("le site", "the website"),
        ("Voir ", "See "),
    ];
    let pieces = [("Voir ", false), ("le site", true)];
    assert_eq!(with(&known, &pieces), ["See ", "the website"]);
}

#[test]
fn neighbouring_links_keep_what_is_between_them() {
    let known = [
        ("Aide | Compte", "Help | Account"),
        ("Aide", "Help"),
        ("Compte", "Account"),
    ];
    let pieces = [("Aide", true), (" | ", false), ("Compte", true)];
    assert_eq!(with(&known, &pieces), ["Help", " | ", "Account"]);
}

#[test]
fn words_are_found_whole() {
    assert_eq!(find("There, here", 0, "here"), Some(7..11));
    assert_eq!(find("hereby", 0, "here"), None);
    assert_eq!(find("À Élan", 0, "élan"), Some(3..8));
}
