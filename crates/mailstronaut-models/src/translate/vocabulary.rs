//! The words of a Marian model: `source.spm` says how to cut a sentence into pieces, and
//! `vocab.json` which number the model knows each piece by.

use std::collections::HashMap;

use base64::{Engine as _, prelude::BASE64_STANDARD};
use serde_json::json;
use tokenizers::{EncodeOptions, Tokenizer};

use crate::Error;

const SPACE: char = '\u{2581}';
const END: &str = "</s>";
const UNKNOWN: &str = "<unk>";
/// Stands in the text for a piece the model has no number for.
const MISSING: &str = "\u{fffd}";

pub struct Vocabulary {
    cutter: Tokenizer,
    /// The model's number of each piece the cutter gives.
    numbers: Vec<u32>,
    pieces: Vec<String>,
    end: u32,
}

/// One field of a protocol buffer message.
enum Field<'a> {
    Number(u64),
    Fixed([u8; 4]),
    Bytes(&'a [u8]),
}

/// The fields of a protocol buffer message. `SentencePiece` files need nothing more.
struct Fields<'a>(&'a [u8]);

impl<'a> Fields<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(taken)
    }

    fn number(&mut self) -> Option<u64> {
        let mut value = 0;
        for shift in (0..64).step_by(7) {
            let byte = self.take(1)?[0];
            value |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Some(value);
            }
        }
        None
    }

    fn field(&mut self) -> Option<(u64, Field<'a>)> {
        let key = self.number()?;
        let field = match key & 7 {
            0 => Field::Number(self.number()?),
            1 => Field::Bytes(self.take(8)?),
            2 => {
                let length = usize::try_from(self.number()?).ok()?;
                Field::Bytes(self.take(length)?)
            }
            5 => Field::Fixed(self.take(4)?.try_into().ok()?),
            _ => return None,
        };
        Some((key >> 3, field))
    }

    fn all(mut self) -> Option<Vec<(u64, Field<'a>)>> {
        let mut fields = Vec::new();
        while !self.0.is_empty() {
            fields.push(self.field()?);
        }
        Some(fields)
    }
}

/// The pieces of a `SentencePiece` model with their scores, and its character map.
struct Pieces {
    scored: Vec<(String, f32)>,
    unknown: usize,
    map: Vec<u8>,
}

fn pieces(file: &[u8]) -> Option<Pieces> {
    let mut found = Pieces {
        scored: Vec::new(),
        unknown: 0,
        map: Vec::new(),
    };
    for (id, field) in Fields(file).all()? {
        let Field::Bytes(bytes) = field else { continue };
        match id {
            // pieces: { piece = 1, score = 2, type = 3 }
            1 => {
                let (mut piece, mut score, mut kind) = (None, 0., 1);
                for (id, field) in Fields(bytes).all()? {
                    match (id, field) {
                        (1, Field::Bytes(text)) => piece = std::str::from_utf8(text).ok(),
                        (2, Field::Fixed(value)) => score = f32::from_le_bytes(value),
                        (3, Field::Number(value)) => kind = value,
                        _ => {}
                    }
                }
                if kind == 2 {
                    found.unknown = found.scored.len();
                }
                found.scored.push((piece?.to_owned(), score));
            }
            // normalizer_spec: { precompiled_charsmap = 2 }
            3 => {
                for (id, field) in Fields(bytes).all()? {
                    if let (2, Field::Bytes(map)) = (id, field) {
                        found.map = map.to_vec();
                    }
                }
            }
            _ => {}
        }
    }
    (!found.scored.is_empty()).then_some(found)
}

impl Vocabulary {
    /// Read `source.spm` and `vocab.json`.
    pub fn read(source: &[u8], numbers: &[u8]) -> Result<Self, Error> {
        let numbers: HashMap<String, u32> =
            serde_json::from_slice(numbers).map_err(|_| Error::Installation)?;
        let source = pieces(source).ok_or(Error::Installation)?;
        let (Some(&end), Some(&unknown)) = (numbers.get(END), numbers.get(UNKNOWN)) else {
            return Err(Error::Installation);
        };
        let normalizer = if source.map.is_empty() {
            json!({"type": "NFKC"})
        } else {
            json!({"type": "Precompiled", "precompiled_charsmap": BASE64_STANDARD.encode(&source.map)})
        };
        let cutter = json!({
            "version": "1.0",
            "added_tokens": [],
            "normalizer": normalizer,
            "pre_tokenizer": {
                "type": "Metaspace", "replacement": SPACE, "prepend_scheme": "always", "split": false,
            },
            "decoder": null,
            "post_processor": null,
            "model": {"type": "Unigram", "unk_id": source.unknown, "vocab": source.scored},
        });
        let cutter = tokenizers::from_str(&cutter.to_string()).map_err(|_| Error::Installation)?;
        let size = numbers.values().max().map_or(0, |last| *last as usize + 1);
        // Far more than any of these models has.
        if size > 1 << 20 {
            return Err(Error::Installation);
        }
        let mut pieces = vec![String::new(); size];
        for (piece, number) in &numbers {
            pieces[*number as usize].clone_from(piece);
        }
        Ok(Self {
            cutter,
            numbers: source
                .scored
                .iter()
                .map(|(piece, _)| numbers.get(piece).copied().unwrap_or(unknown))
                .collect(),
            pieces,
            end,
        })
    }

    /// The number of a piece that is not cut from text, such as the mark of a target language.
    pub fn number(&self, piece: &str) -> Option<u32> {
        let found = self.pieces.iter().position(|known| known == piece)?;
        u32::try_from(found).ok()
    }

    /// The pieces of `sentence`, without the mark of its end.
    pub fn cut(&self, sentence: &str) -> Result<Vec<u32>, Error> {
        // The models never saw two spaces in a row, or a line break.
        let sentence = sentence.split_whitespace().collect::<Vec<_>>().join(" ");
        let options = EncodeOptions::no_specials()
            .without_truncation()
            .without_padding();
        let cut = self
            .cutter
            .encode(sentence.as_str(), &options)
            .wait()
            .map_err(|_| Error::Input)?;
        let ids = cut.first().ok_or(Error::Input)?.ids();
        ids.iter()
            .map(|id| self.numbers.get(*id as usize).copied().ok_or(Error::Input))
            .collect()
    }

    pub const fn end(&self) -> u32 {
        self.end
    }

    /// The text that pieces stand for.
    pub fn text(&self, numbers: &[u32]) -> String {
        let mut text = String::new();
        for number in numbers {
            match self.pieces.get(*number as usize).map(String::as_str) {
                None | Some(UNKNOWN) => text.push_str(MISSING),
                Some(piece) if piece == END || piece == "<pad>" => {}
                Some(piece) => text.extend(piece.chars().map(|letter| match letter {
                    SPACE => ' ',
                    letter => letter,
                })),
            }
        }
        text.trim().to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `SentencePiece` file with these pieces.
    fn file(pieces: &[(&str, f32, u8)]) -> Vec<u8> {
        let mut file = Vec::new();
        for (piece, score, kind) in pieces {
            let mut message = vec![0x0a, u8::try_from(piece.len()).expect("short")];
            message.extend(piece.as_bytes());
            message.push(0x15);
            message.extend(score.to_le_bytes());
            message.extend([0x18, *kind]);
            file.extend([0x0a, u8::try_from(message.len()).expect("short")]);
            file.extend(message);
        }
        file
    }

    #[test]
    fn pieces_get_the_numbers_of_the_model() {
        let source = file(&[
            ("<unk>", 0., 2),
            ("▁bon", -1., 1),
            ("jour", -1., 1),
            ("▁", -3., 1),
            ("b", -4., 1),
        ]);
        let numbers = br#"{"</s>":0,"<unk>":1,"jour":2,"\u2581bon":3,">>por<<":4,"<pad>":5}"#;
        let vocabulary = Vocabulary::read(&source, numbers).expect("vocabulary");
        assert_eq!(vocabulary.cut("bonjour").expect("cut"), [3, 2]);
        assert_eq!(vocabulary.cut("bon b").expect("cut"), [3, 1, 1]);
        assert_eq!(vocabulary.number(">>por<<"), Some(4));
        assert_eq!(vocabulary.text(&[3, 2, 0, 5]), "bonjour");
        assert_eq!(vocabulary.end(), 0);
    }

    #[test]
    fn a_damaged_file_is_refused() {
        assert!(Vocabulary::read(&[0x0a, 0xff], b"{}").is_err());
        assert!(Vocabulary::read(&[], br#"{"</s>":0,"<unk>":1}"#).is_err());
    }
}
