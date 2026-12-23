//! Checks with small dictionaries of their own, and with the installed ones when asked to.

use std::fs;

use super::{installed::installed_in, *};

const NONE: [&str; 0] = [];
const ENGLISH: &str =
    "hello\nthe\nmeeting\nis\non\nMonday\nthanks\nfor\nyour\nanswer\nsee\nyou\nor\nto\n";
const FRENCH: &str = "bonjour\nla\nréunion\nest\nlundi\nmerci\npour\nvotre\nréponse\nréunion\nl'inscription\npeut\nêtre\n";

fn speller() -> (tempfile::TempDir, Speller) {
    let root = tempfile::tempdir().expect("directory");
    for (name, words) in [("en_GB", ENGLISH), ("en_US", "color\n"), ("fr", FRENCH)] {
        fs::write(root.path().join(format!("{name}.aff")), "SET UTF-8\n").expect("rules");
        let count = words.lines().count();
        fs::write(
            root.path().join(format!("{name}.dic")),
            format!("{count}\n{words}"),
        )
        .expect("words");
    }
    let found = installed_in(&[root.path().to_owned()]);
    assert_eq!(found.len(), 3);
    let speller = Speller::load(&found, Some(root.path().join("own/words.txt")));
    (root, speller)
}

fn marked<'a>(speller: &mut Speller, text: &'a str) -> Vec<&'a str> {
    speller
        .misspelled(text)
        .into_iter()
        .map(|range| &text[range])
        .collect()
}

#[test]
fn each_paragraph_is_read_in_its_own_language() {
    let (_root, mut speller) = speller();
    let text = "Bonjour, la réunion est lundi. Merci pour votre réponce\n\nThe meetting is on Monday, thanks for your answer";
    assert_eq!(marked(&mut speller, text), ["réponce", "meetting"]);
    assert_eq!(speller.guesses("meetting"), ["meeting"]);
    assert_eq!(speller.guesses("réponce"), ["réponse"]);
}

#[test]
fn either_variant_of_a_language_is_right() {
    let (_root, mut speller) = speller();
    assert_eq!(marked(&mut speller, "Hello, the color is on"), NONE);
}

#[test]
fn a_language_without_a_dictionary_is_left_alone() {
    let (_root, mut speller) = speller();
    assert_eq!(
        marked(
            &mut speller,
            "Muchas gracias por su respuesta, hasta mañana"
        ),
        NONE
    );
}

#[test]
fn a_short_line_follows_the_message() {
    let (_root, mut speller) = speller();
    let text = "Bonjour, la réunion est lundi\nMerçi";
    assert_eq!(marked(&mut speller, text), ["Merçi"]);
    assert_eq!(speller.guesses("Merçi"), ["Merci"]);
}

#[test]
fn addresses_names_quotations_and_the_signature_are_not_words() {
    let (_root, mut speller) = speller();
    let text = "Hello, see https://exmple.org or bob@exmple.org, reprot.pdf and the PDFX\n\
        Thanks for your answer to Zbigniew\n> quotted wrds\n-- \nSignatture";
    assert_eq!(marked(&mut speller, text), ["and"]);
}

#[test]
fn both_apostrophes_and_hyphens_belong_to_the_word() {
    let (_root, mut speller) = speller();
    assert_eq!(
        marked(
            &mut speller,
            "la réunion pour l’inscription est peut-être lundi"
        ),
        NONE
    );
    let text = "la réunion pour l’inscriptoin est lundi";
    assert_eq!(marked(&mut speller, text), ["l’inscriptoin"]);
    assert_eq!(speller.guesses("l’inscriptoin"), ["l’inscription"]);
}

#[test]
fn learned_words_survive_a_restart_and_people_are_known() {
    let (root, mut speller) = speller();
    let text = "Hello, the gpui meeting is on Monday\nZaphod";
    assert_eq!(marked(&mut speller, text), ["gpui", "Zaphod"]);
    speller.learn("gpui").expect("written");
    assert!(speller.set_names(["Zaphod Beeblebrox"]));
    assert!(!speller.set_names(["Zaphod Beeblebrox"]));
    assert_eq!(marked(&mut speller, text), NONE);
    let found = installed_in(&[root.path().to_owned()]);
    let mut again = Speller::load(&found, Some(root.path().join("own/words.txt")));
    assert_eq!(marked(&mut again, text), ["Zaphod"]);
}

#[test]
fn an_old_encoding_is_read_and_a_second_name_counts_once() {
    let root = tempfile::tempdir().expect("directory");
    fs::write(root.path().join("it.aff"), "SET ISO8859-1\n").expect("rules");
    fs::write(root.path().join("it.dic"), b"1\nperch\xe9\n").expect("words");
    for (name, ending) in [
        ("ab", "aff"),
        ("ab", "dic"),
        ("it_IT", "aff"),
        ("it_IT", "dic"),
    ] {
        std::os::unix::fs::symlink(
            format!("it.{ending}"),
            root.path().join(format!("{name}.{ending}")),
        )
        .expect("link");
    }
    let found = installed_in(&[root.path().to_owned(), root.path().join("absent")]);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].name, "it");
    let mut speller = Speller::load(&found, None);
    assert_eq!(marked(&mut speller, "perché perche"), ["perche"]);
}

#[test]
#[ignore = "reads the dictionaries installed on this computer"]
fn installed_dictionaries_read_real_sentences() {
    let started = std::time::Instant::now();
    let mut speller = Speller::load(installed(), None);
    println!("loaded in {:?}", started.elapsed());
    let text = "Bonjour à tous,\nJe me permets de vous relancer au sujet du dossié d’inscription : peux-tu m'envoyer l'attestation aujourd'hui ? Y a-t-il quelqu'un ?\nCordialment,\n\nCiao, perchè non ci vediamo domani all'università? Gliel'ho già detto.\n\nI'm sorry, I didn't recieve your well-known colour chart.";
    let started = std::time::Instant::now();
    let found = speller.misspelled(text);
    println!("checked in {:?}", started.elapsed());
    for range in &found {
        let started = std::time::Instant::now();
        let guesses = speller.guesses(&text[range.clone()]);
        println!(
            "{} {guesses:?} {:?}",
            &text[range.clone()],
            started.elapsed()
        );
    }
    speller.misspelled("Merci pour votre réponce, la réunion est lundi");
    assert_eq!(speller.guesses("réponce")[..2], ["réponde", "réponse"]);
    let found: Vec<&str> = found.into_iter().map(|range| &text[range]).collect();
    assert_eq!(found, ["dossié", "Cordialment", "perchè", "recieve"]);
}
