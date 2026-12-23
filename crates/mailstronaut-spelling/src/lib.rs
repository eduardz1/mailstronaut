//! Spelling in several languages at once, with whichever Hunspell dictionaries are installed.
//!
//! A message has no language setting. Each paragraph is read in the language that knows most

//! of its words, so a French reply with an English quotation is right in both.

mod installed;
mod words;

pub use installed::{Installed, data_directories, directories, installed};

use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{self, Write as _},
    ops::Range,
    path::PathBuf,
};

use spellbook::Dictionary;

/// Below this many words a paragraph says little about its language.
const TELLING: usize = 4;
/// Words looked up are remembered, up to this many.
const REMEMBERED: usize = 20_000;
const MAX_GUESSES: usize = 5;
/// Nobody spells a word this long, and suggesting for it is slow.
const MAX_WORD: usize = 64;

/// One language, with every variant of it that is in use. A word right in one of them is right.
struct Language {
    code: String,
    dictionaries: Vec<Dictionary>,
    known: HashMap<String, bool>,
}

impl Language {
    fn knows(&mut self, word: &str) -> bool {
        if let Some(known) = self.known.get(word) {
            return *known;
        }
        let known = self
            .dictionaries
            .iter()
            .any(|dictionary| words::accepted(word, |part| dictionary.check(part)));
        if self.known.len() >= REMEMBERED {
            self.known.clear();
        }
        self.known.insert(word.to_owned(), known);
        known
    }
}

/// The dictionaries in use and the words the user added.
pub struct Speller {
    languages: Vec<Language>,
    learned: HashSet<String>,
    /// Where the added words are kept, one a line.
    file: Option<PathBuf>,
    /// Names of the people a message is from and to.
    names: HashSet<String>,
    /// The language each misspelled word was found in, by its position in `languages`.
    found: HashMap<String, usize>,
}

impl Speller {
    /// Read `dictionaries`, and the words added earlier from `file`. A dictionary that cannot be
    /// read is left out.
    #[must_use]
    pub fn load(dictionaries: &[Installed], file: Option<PathBuf>) -> Self {
        let mut languages: Vec<Language> = Vec::new();
        for installed in dictionaries {
            let Some(dictionary) = installed.read() else {
                continue;
            };
            let code = installed.language();
            if let Some(language) = languages.iter_mut().find(|known| known.code == code) {
                language.dictionaries.push(dictionary);
            } else {
                languages.push(Language {
                    code: code.to_owned(),
                    dictionaries: vec![dictionary],
                    known: HashMap::new(),
                });
            }
        }
        let learned = file
            .as_ref()
            .and_then(|file| fs::read_to_string(file).ok())
            .map_or_else(HashSet::new, |text| {
                text.lines().map(str::to_owned).collect()
            });
        Self {
            languages,
            learned,
            file,
            names: HashSet::new(),
            found: HashMap::new(),
        }
    }

    /// Whether there is nothing to check with.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.languages.is_empty()
    }

    /// Never mark a word of these names. True if that changed anything.
    pub fn set_names<'a>(&mut self, names: impl IntoIterator<Item = &'a str>) -> bool {
        let names: HashSet<String> = names
            .into_iter()
            .flat_map(|name| words::parts(name).map(str::to_lowercase))
            .collect();
        let changed = names != self.names;
        self.names = names;
        changed
    }

    /// The byte ranges of the misspelled words in `text`, in order.
    pub fn misspelled(&mut self, text: &str) -> Vec<Range<usize>> {
        if self.found.len() >= REMEMBERED {
            self.found.clear();
        }
        if self.languages.is_empty() {
            return Vec::new();
        }
        let paragraphs: Vec<Vec<words::Word>> = words::paragraphs(text);
        let mut total = vec![0_usize; self.languages.len()];
        let scores: Vec<Vec<usize>> = paragraphs
            .iter()
            .map(|paragraph| {
                let score: Vec<usize> = self
                    .languages
                    .iter_mut()
                    .map(|language| {
                        paragraph
                            .iter()
                            .filter(|word| language.knows(&word.text))
                            .count()
                    })
                    .collect();
                for (total, score) in total.iter_mut().zip(&score) {
                    *total += score;
                }
                score
            })
            .collect();
        let mut misspelled = Vec::new();
        for (paragraph, score) in paragraphs.iter().zip(&scores) {
            let Some(chosen) = language_of(paragraph.len(), score, &total) else {
                continue;
            };
            for word in paragraph {
                if (word.name && self.languages[chosen].code != "de")
                    || self.accepted(&word.text)
                    || self.languages[chosen].knows(&word.text)
                {
                    continue;
                }
                self.found.insert(word.text.clone(), chosen);
                misspelled.push(word.range.clone());
            }
        }
        misspelled
    }

    fn accepted(&self, word: &str) -> bool {
        let lower = word.to_lowercase();
        self.learned.contains(word)
            || self.learned.contains(&lower)
            // Alice's, l'Alice, Jean-Pierre.
            || words::parts(&lower)
                .filter(|part| part.chars().nth(2).is_some())
                .any(|part| self.names.contains(part) || self.learned.contains(part))
    }

    /// What `word` may have been meant to be, best first.
    #[must_use]
    pub fn guesses(&self, word: &str) -> Vec<String> {
        let plain = words::plain(word);
        if plain.chars().count() > MAX_WORD {
            return Vec::new();
        }
        let Some(language) = self
            .languages
            .get(self.found.get(&plain).copied().unwrap_or(0))
        else {
            return Vec::new();
        };
        let mut guesses: Vec<String> = Vec::new();
        for dictionary in &language.dictionaries {
            let mut more = Vec::new();
            dictionary.suggest(&plain, &mut more);
            for guess in more {
                // Keep the apostrophe the user types.
                let guess = if word.contains('’') {
                    guess.replace('\'', "’")
                } else {
                    guess
                };
                // The same two words again, joined.
                let joined = guess.contains('-') && guesses.contains(&guess.replace('-', " "));
                if !joined && !guesses.contains(&guess) {
                    guesses.push(guess);
                }
            }
        }
        // The dictionary's order is kept among equals. A missing space is rarer than a slip.
        guesses.sort_by_key(|guess| {
            let apart = guess.contains(' ') && !word.contains(' ');
            (apart, strsim::osa_distance(word, guess))
        });
        guesses.truncate(MAX_GUESSES);
        guesses
    }

    /// Accept `word` from now on, and remember it for the next start.
    ///
    /// # Errors
    /// The word is accepted, but could not be written down.
    pub fn learn(&mut self, word: &str) -> io::Result<()> {
        let word = words::plain(word);
        if !self.learned.insert(word.clone()) {
            return Ok(());
        }
        let Some(file) = &self.file else {
            return Ok(());
        };
        if let Some(directory) = file.parent() {
            fs::create_dir_all(directory)?;
        }
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(file)?;
        writeln!(file, "{word}")
    }
}

/// Which language a paragraph is in, by how many of its words each knows. `None` when it is in a
/// language without a dictionary, where every word would be marked.
fn language_of(words: usize, known: &[usize], total: &[usize]) -> Option<usize> {
    let (best, _) = known
        .iter()
        .zip(total)
        .enumerate()
        // The first of equals, which `max_by_key` would not give.
        .rev()
        .max_by_key(|(_, score)| *score)?;
    (words < TELLING || known[best] * 2 >= words).then_some(best)
}

#[cfg(test)]
mod tests;
