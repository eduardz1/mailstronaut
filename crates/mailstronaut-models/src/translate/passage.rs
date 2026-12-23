//! A paragraph with links and emphasis in it is translated as a whole, and then the words of
//! each link are looked for in the result, because a sentence in pieces makes no sense.

use super::text::has_words;
use crate::Error;

/// A run of text in a paragraph, in one style.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Piece {
    /// What it says.
    pub text: String,
    /// Whether losing its place would lose something: a link, not only emphasis.
    pub link: bool,
}

/// Where everything of a passage is among the texts to translate.
struct Asked {
    whole: usize,
    pieces: Vec<Option<usize>>,
}

/// Translate `passages`, giving every piece its part. An error of `translate` is passed on.
pub fn translate(
    passages: &[Vec<Piece>],
    translate: impl Fn(&[String]) -> Result<Vec<String>, Error>,
) -> Result<Vec<Vec<String>>, Error> {
    let mut texts = Vec::new();
    let mut ask = |text: String| {
        texts.push(text);
        texts.len() - 1
    };
    let asked: Vec<Asked> = passages
        .iter()
        .map(|passage| {
            let whole = ask(passage.iter().map(|piece| piece.text.as_str()).collect());
            let several = passage
                .iter()
                .filter(|piece| has_words(&piece.text))
                .count()
                > 1;
            let main = main(passage);
            let length: usize = passage.iter().map(|piece| piece.text.len()).sum();
            // What is not found is the main piece's, so that one is worth asking only if short.
            let clear = passage
                .get(main)
                .is_some_and(|piece| piece.text.len() * 3 > length * 2);
            let pieces = passage
                .iter()
                .enumerate()
                .map(|(index, piece)| {
                    (several && !(clear && index == main) && !piece.text.trim().is_empty())
                        .then(|| ask(piece.text.trim().to_owned()))
                })
                .collect();
            Asked { whole, pieces }
        })
        .collect();
    let texts = translate(&texts)?;
    // Passages whose links were not found again, and the texts of their pieces.
    let mut apart = Vec::new();
    let mut written: Vec<Vec<String>> = passages
        .iter()
        .zip(&asked)
        .enumerate()
        .map(|(index, (passage, asked))| {
            let alone: Vec<Option<&str>> = asked
                .pieces
                .iter()
                .map(|place| place.map(|place| texts[place].as_str()))
                .collect();
            place(passage, &texts[asked.whole], &alone).unwrap_or_else(|| {
                apart.push(index);
                Vec::new()
            })
        })
        .collect();
    let pieces: Vec<String> = apart
        .iter()
        .flat_map(|index| passages[*index].iter().map(|piece| piece.text.clone()))
        .collect();
    if !pieces.is_empty() {
        let mut pieces = translate(&pieces)?.into_iter();
        for index in apart {
            written[index] = pieces.by_ref().take(passages[index].len()).collect();
        }
    }
    Ok(written)
}

/// The piece that holds most of the sentence. A link only if there is nothing else.
fn main(passage: &[Piece]) -> usize {
    let mut main = 0;
    for (index, piece) in passage.iter().enumerate() {
        let better =
            (!piece.link, piece.text.len()) > (!passage[main].link, passage[main].text.len());
        if better {
            main = index;
        }
    }
    main
}

/// Give each piece its part of `whole`. `None` if a link cannot be found again.
fn place(passage: &[Piece], whole: &str, alone: &[Option<&str>]) -> Option<Vec<String>> {
    let mut written = vec![String::new(); passage.len()];
    let main = main(passage);
    let mut from = 0;
    // The last piece placed, which text after it can join, unless a plain piece follows.
    let mut previous: Option<usize> = None;
    for (index, piece) in passage.iter().enumerate() {
        let Some(alone) = alone[index] else { continue };
        let found = find(whole, from, alone);
        let Some(range) = found else {
            if piece.link && has_words(&piece.text) {
                return None;
            }
            // Its words are somewhere in the whole, without the emphasis.
            continue;
        };
        let gap = &whole[from..range.start];
        if !gap.is_empty() {
            let owner = between(passage, previous, index, main);
            written[owner].push_str(gap);
        }
        written[index].push_str(&whole[range.clone()]);
        from = range.end;
        previous = Some(index);
    }
    let rest = &whole[from..];
    if !rest.is_empty() {
        let owner = between(passage, previous, passage.len(), main);
        written[owner].push_str(rest);
    }
    Some(written)
}

/// Which piece shows text that lies between two placed ones: the longest there, else the one
/// before or after it, and a link only if there is nothing else.
fn between(passage: &[Piece], previous: Option<usize>, next: usize, main: usize) -> usize {
    let start = previous.map_or(0, |previous| previous + 1);
    if (start..next).contains(&main) {
        return main;
    }
    (start..next)
        .filter(|index| !passage[*index].link)
        .max_by_key(|index| passage[*index].text.len())
        .or_else(|| {
            // Space beside a link is not a part of it.
            let plain = |index: &usize| passage.get(*index).is_some_and(|piece| !piece.link);
            previous.filter(plain).or_else(|| Some(next).filter(plain))
        })
        .or(previous)
        .unwrap_or(next)
}

/// `words` in `whole` from `from` on, as whole words, whatever their capitals.
fn find(whole: &str, from: usize, words: &str) -> Option<std::ops::Range<usize>> {
    // A full stop belongs to the sentence, not to the link at its end.
    let words = words.trim_end_matches('.').trim();
    if words.is_empty() {
        return None;
    }
    let matches = |start: usize| {
        let mut rest = whole[start..].char_indices();
        for wanted in words.chars() {
            let (_, letter) = rest.next()?;
            if letter != wanted && !letter.to_lowercase().eq(wanted.to_lowercase()) {
                return None;
            }
        }
        let end = rest.next().map_or(whole.len(), |(at, _)| start + at);
        let open = whole[end..]
            .chars()
            .next()
            .is_some_and(char::is_alphanumeric)
            && words.ends_with(char::is_alphanumeric);
        (!open).then_some(start..end)
    };
    let mut before: Option<char> = whole[..from].chars().next_back();
    for (at, letter) in whole[from..].char_indices() {
        let inside = before.is_some_and(char::is_alphanumeric) && letter.is_alphanumeric();
        if !inside && let Some(range) = matches(from + at) {
            return Some(range);
        }
        before = Some(letter);
    }
    None
}

#[cfg(test)]
mod tests {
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
}
