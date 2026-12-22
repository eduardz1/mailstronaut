//! What a message says, without the furniture that senders and converters put around it.

use std::sync::LazyLock;

use regex::Regex;

/// Links, image placeholders and invisible padding.
static FURNITURE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)[\(<\[]?\s*(?:https?://|www\.|mailto:)[^\s\)>\]]+[\)>\]]*",
        r"|\[(?:image|cid|logo|icon)[^\]]*\]",
        r"|&(?:nbsp|zwnj|shy|#\d{1,6});",
        r"|[\u{ad}\u{34f}\u{61c}\u{200b}-\u{200f}\u{2007}\u{2060}\u{2800}\u{feff}]",
    ))
    .expect("static pattern")
});
/// Style sheets that ended up in the text.
static STYLES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:@media[^{}]*\{)?[^{}\n]*\{[^{}]*:[^{}]*\}").expect("static pattern")
});
/// The line above many mailings that offers to read them somewhere else.
static ELSEWHERE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)\b(?:view|read|open|see|voir|lire|afficher|consulte[rz]|visualizza|apri|leggi|vedi)\b.*",
        r"\b(?:browser|navigateur|web\s+(?:version|page)|version\s+(?:web|en\s+ligne)|versione\s+(?:web|online))\b",
        r"|\bview\s+(?:it\s+|this\s+)?(?:e-?mail\s+)?online\b",
        r"|\b(?:trouble|problems?)\s+(?:viewing|reading|displaying)\b",
        r"|\bprobl[èe]me\s+d.affichage|\bs.affiche\s+(?:pas|mal)\b",
        r"|^\s*(?:web\s+version|version\s+(?:web|en\s+ligne)|versione\s+(?:web|online))\W*$",
        r"|\b(?:visualizzi|visualizzare)\s+(?:correttamente|bene|male)\b",
    ))
    .expect("static pattern")
});

/// The words of a text on one line, at most this many bytes of them.
#[must_use]
pub fn prose(text: &str, limit: usize) -> String {
    let mut words = String::new();
    // Furniture makes up more than half of some mail, but looking for prose has to end.
    let text = &text[..text.floor_char_boundary(limit.saturating_mul(16).min(text.len()))];
    let text = if text.contains('{') {
        STYLES.replace_all(text, " ")
    } else {
        text.into()
    };
    // Some mail is one long line, in which only the links tell its parts from each other.
    let text = FURNITURE.replace_all(
        &text,
        |found: &regex::Captures<'_>| {
            if found[0].contains("://") { "\n" } else { " " }
        },
    );
    for line in text.lines() {
        if words.len() < 200 && line.len() < 160 && ELSEWHERE.is_match(line) {
            continue;
        }
        for word in line.split_whitespace() {
            let word = word.trim_matches('*');
            // Rules drawn with symbols, and brackets whose content is gone.
            let drawn = word.len() != 1
                && word.is_ascii()
                && !word.bytes().any(|byte| byte.is_ascii_alphanumeric());
            if word.is_empty() || drawn || ["|", ">", "<", "(", ")"].contains(&word) {
                continue;
            }
            if words.len() + word.len() >= limit {
                words.push_str(&word[..word.floor_char_boundary(limit - words.len())]);
                return words;
            }
            if !words.is_empty() {
                words.push(' ');
            }
            words.push_str(word);
        }
    }
    words
}

#[cfg(test)]
mod tests {
    use super::prose;

    #[test]
    fn furniture_goes_and_every_sentence_stays() {
        for (text, expected) in [
            (
                "View this email in your browser (https://news.example.test/a?b=c)\n\nHello Ada,\nyour parcel is here.",
                "Hello Ada, your parcel is here.",
            ),
            (
                "Cliquez ici si cet e-mail ne s’affiche pas correctement\nVotre document est arrivé.",
                "Votre document est arrivé.",
            ),
            (
                "[image: Logo] [https://example.test/x.png]\nVotre facture <https://example.test/f> est prête.",
                "Votre facture est prête.",
            ),
            (
                "* {box-sizing: border-box;}body {margin: 0;}\nCiao \u{200c}\u{34f} Ada &nbsp; ------\n*Importante*",
                "Ciao Ada Importante",
            ),
            (
                "&nbsp;Problème d'affichage ? Cliquez ici(https://example.test/a?b=c)&zwnj;Vos nouvelles de décembre, et tout ce qui change en janvier pour vous et votre famille. (https://example.test/d)Bonjour Ada",
                "Vos nouvelles de décembre, et tout ce qui change en janvier pour vous et votre famille. Bonjour Ada",
            ),
            (
                "To view this email as a web page, go to the link below.\nhttps://example.test/v\nWeb Version: https://example.test/w\nDoors open at nine.",
                "Doors open at nine.",
            ),
            ("A - B, 3 > 2 \u{1f389}", "A - B, 3 2 \u{1f389}"),
            (
                "Read the notes before Monday.",
                "Read the notes before Monday.",
            ),
        ] {
            assert_eq!(prose(text, 320), expected);
        }
        // Something a person might really write.
        let written = "I did not see you online. Could you read this again?";
        assert_eq!(prose(written, 320), written);
        assert_eq!(prose("déjà vu", 3), "d\u{e9}");
        assert_eq!(prose("https://example.test/only", 320), "");
    }
}
