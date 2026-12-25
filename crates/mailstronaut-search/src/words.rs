//! What counts as a word, in mail and in a search.

use std::borrow::Cow;

use tantivy::tokenizer::{
    AsciiFoldingFilter, LowerCaser, RemoveLongFilter, TextAnalyzer, Token, TokenStream, Tokenizer,
};
use unicode_normalization::{UnicodeNormalization as _, is_nfc_quick};

/// Letters are searched in one piece with their accents, however a program wrote them.
pub fn composed(text: &str) -> Cow<'_, str> {
    if is_nfc_quick(text.chars()) == unicode_normalization::IsNormalized::Yes {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(text.nfc().collect())
    }
}

/// One analyzer for every language: lowercase and accent folding, with no stemming, so
/// that "Réinscription" and "reinscription" are the same term.
pub fn analyzer(kind: Words) -> TextAnalyzer {
    TextAnalyzer::builder(kind)
        .filter(RemoveLongFilter::limit(64))
        .filter(LowerCaser)
        .filter(AsciiFoldingFilter)
        .build()
}

/// The words of a search.
pub fn tokens(text: &str) -> Vec<String> {
    let mut analyzer = analyzer(Words::Search);
    let mut stream = analyzer.token_stream(text);
    let mut tokens = Vec::new();
    while let Some(token) = stream.next() {
        tokens.push(token.text.clone());
    }
    tokens
}

/// Letters and digits between anything else. Chinese, Japanese and Thai do not put spaces between
/// words, so there every pair of neighbours counts as one. Mail has the last character of such a
/// row as well, so that a single one is found wherever it stands: it begins a word.
#[derive(Clone, Copy)]
pub enum Words {
    Mail,
    Search,
}

impl Tokenizer for Words {
    type TokenStream<'a> = Stream<'a>;
    fn token_stream<'a>(&'a mut self, text: &'a str) -> Stream<'a> {
        Stream {
            text,
            at: 0,
            within: false,
            lasts: matches!(self, Self::Mail),
            token: Token::default(),
        }
    }
}

pub struct Stream<'a> {
    text: &'a str,
    at: usize,
    /// Whether the character before was the first of a pair.
    within: bool,
    lasts: bool,
    token: Token,
}

impl Stream<'_> {
    fn take(&mut self, end: usize, next: usize) -> bool {
        self.token.position = self.token.position.wrapping_add(1);
        self.token.offset_from = self.at;
        self.token.offset_to = end;
        self.token.text.clear();
        self.token.text.push_str(&self.text[self.at..end]);
        self.at = next;
        true
    }
}

impl TokenStream for Stream<'_> {
    fn advance(&mut self) -> bool {
        loop {
            let rest = &self.text[self.at..];
            let mut letters = rest.chars();
            let Some(first) = letters.next() else {
                return false;
            };
            let end = self.at + first.len_utf8();
            if unspaced(first) {
                let paired = letters.next().filter(|second| unspaced(*second));
                let within = core::mem::replace(&mut self.within, paired.is_some());
                if let Some(second) = paired {
                    return self.take(end + second.len_utf8(), end);
                }
                if self.lasts || !within {
                    return self.take(end, end);
                }
            } else if first.is_alphanumeric() {
                let length =
                    rest.find(|letter: char| !letter.is_alphanumeric() || unspaced(letter));
                let end = length.map_or(self.text.len(), |length| self.at + length);
                return self.take(end, end);
            }
            self.at = end;
        }
    }

    fn token(&self) -> &Token {
        &self.token
    }

    fn token_mut(&mut self) -> &mut Token {
        &mut self.token
    }
}

/// Whether this belongs to a writing without spaces between words.
const fn unspaced(letter: char) -> bool {
    matches!(letter,
        '\u{e01}'..='\u{eff}' | '\u{1000}'..='\u{109f}' | '\u{1780}'..='\u{17d3}'
        | '\u{3005}'..='\u{3007}' | '\u{3041}'..='\u{30ff}' | '\u{31f0}'..='\u{31ff}'
        | '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{f900}'..='\u{faff}'
        | '\u{ff66}'..='\u{ff9f}' | '\u{20000}'..='\u{3ffff}')
}
