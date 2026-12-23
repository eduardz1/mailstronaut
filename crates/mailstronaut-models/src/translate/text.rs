//! Which parts of a message are sentences to translate, and which stay as they are.

use std::sync::LazyLock;

use regex::Regex;

/// A part of a text, in order. Together they are the whole of it.
#[derive(Debug, Eq, PartialEq)]
pub enum Part<'a> {
    /// Space, addresses, numbers and the marks of lists.
    Kept(&'a str),
    /// One sentence, or a piece of one between two addresses.
    Sentence(String),
}

/// Web and mail addresses, which a model would only damage.
static ADDRESS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:https?://|www\.)\S+|<?[\w.+-]+@[\w-]+(?:\.[\w-]+)+>?").expect("fixed pattern")
});
/// What begins an item of a list, or a quoted line.
static MARK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:[-–—•·*>◦▪]+|\(?\d{1,2}[.)])\s+").expect("fixed pattern"));

/// Lines at least this long were broken to fit a page, not because they ended.
const WRAPPED: usize = 55;

/// Cut `text` into what is translated and what is kept.
pub fn parts(text: &str) -> Vec<Part<'_>> {
    let mut parts = Vec::new();
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        let content = line.trim();
        let lead = line.len() - line.trim_start().len();
        kept(&mut parts, &line[..lead]);
        let mark = MARK.find(content).map_or(0, |mark| mark.end());
        kept(&mut parts, &content[..mark]);
        let mut paragraph = content[mark..].to_owned();
        // The line this paragraph ends with, whose own ending is kept.
        let mut last = line;
        while last.trim().chars().count() >= WRAPPED
            && last.ends_with('\n')
            && let Some(next) = lines.get(index + 1)
            && !next.trim().is_empty()
            && !MARK.is_match(next.trim())
        {
            paragraph.push(' ');
            paragraph.push_str(next.trim());
            last = next;
            index += 1;
        }
        sentences(&mut parts, &paragraph);
        // A line of nothing but space was kept whole above.
        if !last.trim().is_empty() {
            kept(&mut parts, &last[last.trim_end().len()..]);
        }
        index += 1;
    }
    parts
}

fn kept<'a>(parts: &mut Vec<Part<'a>>, text: &'a str) {
    if !text.is_empty() {
        parts.push(Part::Kept(text));
    }
}

/// Text that holds no words, as a part of its own.
fn owned(parts: &mut Vec<Part<'_>>, text: &str) {
    if !text.is_empty() {
        parts.push(Part::Sentence(text.to_owned()));
    }
}

fn sentences(parts: &mut Vec<Part<'_>>, paragraph: &str) {
    let mut from = 0;
    for address in ADDRESS.find_iter(paragraph) {
        split(parts, &paragraph[from..address.start()]);
        owned(parts, address.as_str());
        from = address.end();
    }
    split(parts, &paragraph[from..]);
}

fn split(parts: &mut Vec<Part<'_>>, text: &str) {
    let mut from = 0;
    let mut letters = text.char_indices().peekable();
    while let Some((at, letter)) = letters.next() {
        if !matches!(letter, '.' | '!' | '?' | '…' | '。' | '！' | '？') {
            continue;
        }
        let end = at + letter.len_utf8();
        let ends = match letters.peek() {
            Some((_, next)) => {
                next.is_whitespace()
                    && (letter != '.' || !is_abbreviation(&text[from..at]))
                    && text[end..]
                        .trim_start()
                        .chars()
                        .next()
                        .is_some_and(|next| !next.is_lowercase())
                    || matches!(letter, '。' | '！' | '？')
            }
            None => false,
        };
        if ends {
            owned(parts, &text[from..end]);
            from = end;
        }
    }
    owned(parts, &text[from..]);
}

/// M. Dupont, Dr. Rossi, p. 4: a full stop that ends no sentence.
fn is_abbreviation(before: &str) -> bool {
    let word = before
        .rsplit(|letter: char| !letter.is_alphanumeric())
        .next()
        .unwrap_or_default();
    let known = [
        "mr", "mrs", "ms", "mme", "mlle", "dr", "prof", "sig", "dott", "ing", "avv", "st", "art",
        "no", "vs", "tel", "tél", "fig", "sr", "sra", "hr", "fr", "bzw",
    ];
    (word.chars().count() == 1 && word.chars().all(char::is_alphabetic))
        || known.contains(&word.to_lowercase().as_str())
}

/// Whether a model has anything to say about `text`.
pub fn has_words(text: &str) -> bool {
    text.chars().filter(|letter| letter.is_alphabetic()).count() >= 2 && !is_address(text)
}

fn is_address(text: &str) -> bool {
    ADDRESS
        .find(text)
        .is_some_and(|address| address.as_str() == text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(text: &str) -> Vec<String> {
        parts(text)
            .into_iter()
            .map(|part| match part {
                Part::Kept(text) => format!("={text}"),
                Part::Sentence(text) => text,
            })
            .collect()
    }

    #[test]
    fn a_paragraph_is_cut_into_sentences() {
        assert_eq!(
            shown("Bonjour M. Dupont. Le Dr. Martin arrive à 14h30 ! Ça va ? oui."),
            [
                "Bonjour M. Dupont.",
                " Le Dr. Martin arrive à 14h30 !",
                " Ça va ? oui."
            ]
        );
    }

    #[test]
    fn addresses_marks_and_lines_are_kept() {
        assert_eq!(
            shown("- Voir https://a.test/x?y=1 ou écrire à a@b.test\n\n1. Fin\n"),
            [
                "=- ",
                "Voir ",
                "https://a.test/x?y=1",
                " ou écrire à ",
                "a@b.test",
                "=\n",
                "=\n",
                "=1. ",
                "Fin",
                "=\n"
            ]
        );
        assert!(!has_words("https://a.test/x?y=1"));
        assert!(!has_words("16/01/2026"));
        assert!(has_words("Fin"));
    }

    #[test]
    fn broken_lines_are_joined_and_short_ones_are_not() {
        let text = "Je me permets de vous relancer au sujet du dossier d'inscription qui\nn'est pas complet.\nMerci\nAlice";
        assert_eq!(
            shown(text),
            [
                "Je me permets de vous relancer au sujet du dossier d'inscription qui n'est pas complet.",
                "=\n",
                "Merci",
                "=\n",
                "Alice"
            ]
        );
    }
}
