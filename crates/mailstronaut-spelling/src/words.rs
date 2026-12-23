//! What is a word in a message, and what is an address, a quotation or a name.

use std::ops::Range;

#[derive(Debug)]
pub struct Word {
    /// Where it is in the message.
    pub range: Range<usize>,
    /// With the plain apostrophe that dictionaries use.
    pub text: String,
    /// Written with a capital inside a sentence, as names are.
    pub name: bool,
}

const fn is_apostrophe(letter: char) -> bool {
    matches!(letter, '\'' | '’')
}

/// `word` as dictionaries write it.
pub fn plain(word: &str) -> String {
    word.replace('’', "'")
}

/// The runs of letters in `text`.
pub fn parts(text: &str) -> impl Iterator<Item = &str> {
    text.split(|letter: char| !letter.is_alphabetic())
        .filter(|part| !part.is_empty())
}

/// The words the user wrote, by paragraph. Quoted lines and the signature are left out.
pub fn paragraphs(text: &str) -> Vec<Vec<Word>> {
    let mut start = 0;
    let mut paragraphs = Vec::new();
    for line in text.split_inclusive('\n') {
        let at = start;
        start += line.len();
        let line = line.trim_end_matches(['\n', '\r']);
        if line == "-- " {
            break;
        }
        if line.starts_with('>') {
            continue;
        }
        let words = words(line, at);
        if !words.is_empty() {
            paragraphs.push(words);
        }
    }
    paragraphs
}

fn words(line: &str, at: usize) -> Vec<Word> {
    let mut words = Vec::new();
    let mut opening = true;
    let mut position = 0;
    for piece in line.split(char::is_whitespace) {
        let start = position;
        // Every kind of space ends a piece, and they differ in length.
        position += piece.len();
        position += line[position..].chars().next().map_or(0, char::len_utf8);
        if !piece.chars().any(char::is_alphabetic) {
            // The mark of a list, or a number: what follows can still begin a sentence.
            continue;
        }
        if !is_address(piece) {
            for range in letters(piece) {
                let word = &piece[range.clone()];
                let capital = word.chars().next().is_some_and(char::is_uppercase);
                // PDF, INRIA and GitHub are nobody's spelling mistakes.
                let inner = word.chars().skip(1).any(char::is_uppercase);
                if !inner && word.chars().nth(1).is_some() {
                    words.push(Word {
                        range: at + start + range.start..at + start + range.end,
                        text: plain(word),
                        name: capital && !opening,
                    });
                }
                opening = false;
            }
        }
        opening = piece
            .trim_end_matches(['"', '»', '”', ')'])
            .ends_with(['.', '!', '?', ':', '…']);
    }
    words
}

/// Whether `piece` is an address, a file name or code rather than words.
fn is_address(piece: &str) -> bool {
    piece.contains(['@', '_', '\\', '=', '#'])
        || piece.contains("//")
        || piece.chars().any(|letter| letter.is_ascii_digit())
        || piece.split('.').collect::<Vec<_>>().windows(2).any(|pair| {
            pair[0].ends_with(char::is_alphanumeric) && pair[1].starts_with(char::is_alphanumeric)
        })
}

/// The words of `piece`, each with the apostrophes and hyphens inside it.
fn letters(piece: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut current: Option<Range<usize>> = None;
    let mut joined = false;
    for (at, letter) in piece.char_indices() {
        let end = at + letter.len_utf8();
        if letter.is_alphabetic() || is_mark(letter) {
            match &mut current {
                Some(range) => range.end = end,
                None => current = Some(at..end),
            }
            joined = false;
        } else if (is_apostrophe(letter) || letter == '-') && current.is_some() && !joined {
            // Inside a word only if letters follow, which extends the range over it.
            joined = true;
        } else {
            found.extend(current.take());
            joined = false;
        }
    }
    found.extend(current);
    found
}

/// An accent written as its own character.
const fn is_mark(letter: char) -> bool {
    matches!(letter, '\u{300}'..='\u{36f}')
}

/// Whether a dictionary accepts `word`, or each of the words it was joined from.
pub fn accepted(word: &str, check: impl Fn(&str) -> bool) -> bool {
    check(word) || (word.contains('-') && word.split('-').all(check))
}
