//! Translation on this computer, with one Marian model for each direction.
//!
//! A model is a folder named after its languages, such as `fr-en`. Languages without a model
//! between them are joined through English. Adding a language needs a model and no code.

mod passage;
mod text;
mod vocabulary;

use std::{
    fs,
    os::unix::fs::FileExt as _,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

use candle_core::{DType, Device, Tensor, pickle::PthTensors};
use candle_nn::VarBuilder;
use candle_transformers::models::marian::{Config, MTModel};
use rayon::prelude::*;
use safetensors::tensor::{Dtype, Metadata};
use serde::Deserialize;

use crate::{Error, MAX_WEIGHTS_HEADER};
pub use passage::Piece;
use text::{Part, has_words, parts};
use vocabulary::Vocabulary;

/// The language that joins two others.
const BRIDGE: &str = "en";
/// Marian models read at most 512 pieces, and are at their best with a sentence.
const MAX_PIECES: usize = 200;
/// Enough of a text to know its language by.
const SAMPLE: usize = 2_000;
/// Fewer letters than this say too little about the language.
const MIN_LETTERS: usize = 24;
const CLOSED: usize = 8;

/// The language of `text`, if that is clear, as its two-letter code.
#[must_use]
pub fn language(text: &str) -> Option<&'static str> {
    let mut sample = String::new();
    // Addresses are in no language, and newsletters are full of them.
    for word in text
        .split_whitespace()
        .filter(|word| !word.contains(['/', '@', '=']))
        .take(SAMPLE / 5)
    {
        sample.push_str(word);
        sample.push(' ');
    }
    if sample
        .chars()
        .filter(|letter| letter.is_alphabetic())
        .count()
        < MIN_LETTERS
    {
        return None;
    }
    let found = whatlang::detect(&sample)?;
    (found.confidence() > 0.2).then(|| code(found.lang()))?
}

const fn code(language: whatlang::Lang) -> Option<&'static str> {
    use whatlang::Lang;
    Some(match language {
        Lang::Ara => "ar",
        Lang::Bul => "bg",
        Lang::Cat => "ca",
        Lang::Ces => "cs",
        Lang::Cmn => "zh",
        Lang::Dan => "da",
        Lang::Deu => "de",
        Lang::Ell => "el",
        Lang::Eng => "en",
        Lang::Est => "et",
        Lang::Fin => "fi",
        Lang::Fra => "fr",
        Lang::Heb => "he",
        Lang::Hrv => "hr",
        Lang::Hun => "hu",
        Lang::Ita => "it",
        Lang::Jpn => "ja",
        Lang::Kor => "ko",
        Lang::Lav => "lv",
        Lang::Lit => "lt",
        Lang::Nld => "nl",
        Lang::Nob => "nb",
        Lang::Pol => "pl",
        Lang::Por => "pt",
        Lang::Ron => "ro",
        Lang::Rus => "ru",
        Lang::Slk => "sk",
        Lang::Slv => "sl",
        Lang::Spa => "es",
        Lang::Swe => "sv",
        Lang::Tur => "tr",
        Lang::Ukr => "uk",
        _ => return None,
    })
}

/// A model on this computer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Installed {
    /// The language it reads.
    pub from: String,
    /// The language it writes.
    pub to: String,
    directory: PathBuf,
}

/// The models in `directories`, the first of each pair of languages.
#[must_use]
pub fn installed(directories: &[PathBuf]) -> Vec<Installed> {
    let mut found: Vec<Installed> = Vec::new();
    for directory in directories {
        let Ok(entries) = fs::read_dir(directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some((from, to)) = name.to_str().and_then(|name| name.split_once('-')) else {
                continue;
            };
            if entry.path().join("model.json").is_file()
                && !found
                    .iter()
                    .any(|known| known.from == from && known.to == to)
            {
                found.push(Installed {
                    from: from.into(),
                    to: to.into(),
                    directory: entry.path(),
                });
            }
        }
    }
    found.sort_by(|a, b| (&a.from, &a.to).cmp(&(&b.from, &b.to)));
    found
}

/// The models that lead from one language to another, in the order they are used.
#[must_use]
pub fn route(installed: &[Installed], from: &str, to: &str) -> Option<Vec<Installed>> {
    let direct = |from: &str, to: &str| {
        installed
            .iter()
            .find(|model| model.from == from && model.to == to)
            .cloned()
    };
    if from == to {
        return None;
    }
    direct(from, to)
        .map(|model| vec![model])
        .or_else(|| Some(vec![direct(from, BRIDGE)?, direct(BRIDGE, to)?]))
}

/// The languages that text in `from` can be translated to.
#[must_use]
pub fn targets(installed: &[Installed], from: &str) -> Vec<String> {
    let mut targets: Vec<String> = installed
        .iter()
        .map(|model| model.to.clone())
        .filter(|to| route(installed, from, to).is_some())
        .collect();
    targets.sort();
    targets.dedup();
    targets
}

/// What an installed model needs besides its own files.
#[derive(Deserialize)]
struct Description {
    /// For a model that writes several languages, the piece that asks for this one.
    #[serde(default)]
    target: Option<String>,
}

/// One loaded direction.
pub struct Translator {
    model: MTModel,
    config: Config,
    vocabulary: Vocabulary,
    target: Option<u32>,
    threads: rayon::ThreadPool,
}

/// Read each weight where it lies in the file. The whole file would double the memory.
fn weights(path: &Path) -> Option<std::collections::HashMap<String, Tensor>> {
    let file = fs::File::open(path).ok()?;
    let mut length = [0; 8];
    file.read_exact_at(&mut length, 0).ok()?;
    let length = u64::from_le_bytes(length);
    if length > MAX_WEIGHTS_HEADER {
        return None;
    }
    let mut header = vec![0; usize::try_from(length).ok()?];
    file.read_exact_at(&mut header, 8).ok()?;
    let metadata: Metadata = serde_json::from_slice(&header).ok()?;
    metadata
        .tensors()
        .into_iter()
        .map(|(name, info)| {
            let kind = match info.dtype {
                Dtype::F16 => DType::F16,
                Dtype::F32 => DType::F32,
                _ => return None,
            };
            let mut bytes = vec![0; info.data_offsets.1.checked_sub(info.data_offsets.0)?];
            file.read_exact_at(&mut bytes, length + 8 + info.data_offsets.0 as u64)
                .ok()?;
            let tensor = Tensor::from_raw_buffer(&bytes, kind, &info.shape, &Device::Cpu)
                .and_then(|tensor| tensor.to_dtype(DType::F32))
                .ok()?;
            Some((name, tensor))
        })
        .collect()
}

impl Translator {
    /// Load one model. This takes about a second, and up to one gigabyte while it is kept.
    ///
    /// # Errors
    /// Reports only redacted installation failures.
    pub fn load(installed: &Installed) -> Result<Self, Error> {
        let path = |name: &str| installed.directory.join(name);
        let read = |name: &str| fs::read(path(name)).map_err(|_| Error::Installation);
        let config: Config =
            serde_json::from_slice(&read("config.json")?).map_err(|_| Error::Installation)?;
        let description: Description =
            serde_json::from_slice(&read("model.json")?).map_err(|_| Error::Installation)?;
        let vocabulary = Vocabulary::read(&read("source.spm")?, &read("vocab.json")?)?;
        let target = description
            .target
            .map(|piece| vocabulary.number(&piece).ok_or(Error::Installation))
            .transpose()?;
        let builder = if path("model.safetensors").is_file() {
            let tensors = weights(&path("model.safetensors")).ok_or(Error::Installation)?;
            VarBuilder::from_tensors(tensors, DType::F32, &Device::Cpu)
        } else {
            // The older format. Candle reads the numbers and runs none of its instructions.
            let weights = PthTensors::new(path("pytorch_model.bin"), None)
                .map_err(|_| Error::Installation)?;
            VarBuilder::from_backend(Box::new(weights), DType::F32, Device::Cpu)
        };
        // Models converted later name the shared table after the decoder only.
        let shared = "model.shared.weight";
        let builder = if builder.contains_tensor(shared) {
            builder
        } else {
            builder.rename_f(move |name| {
                if name == shared {
                    "model.decoder.embed_tokens.weight".into()
                } else {
                    name.into()
                }
            })
        };
        let model = MTModel::new(&config, builder).map_err(|_| Error::Installation)?;
        let threads = std::thread::available_parallelism().map_or(1, |cores| cores.get() / 2);
        let threads = rayon::ThreadPoolBuilder::new()
            .num_threads(threads.clamp(1, 8))
            .thread_name(|index| format!("translate-{index}"))
            .start_handler(|_| {
                _ = rustix::process::setpriority_process(Some(rustix::thread::gettid()), 5);
            })
            .build()
            .map_err(|_| Error::Inference)?;
        Ok(Self {
            model,
            config,
            vocabulary,
            target,
            threads,
        })
    }

    /// Translate each of `texts`. Lines, addresses and the marks of lists stay.
    ///
    /// # Errors
    /// The model failed, or `cancelled` was set before the end.
    pub fn translate(
        &self,
        texts: &[String],
        cancelled: &AtomicBool,
    ) -> Result<Vec<String>, Error> {
        let texts: Vec<Vec<Part<'_>>> = texts.iter().map(|text| parts(text)).collect();
        let sentences: Vec<&String> = texts
            .iter()
            .flatten()
            .filter_map(|part| match part {
                Part::Sentence(sentence) => Some(sentence),
                Part::Kept(_) => None,
            })
            .collect();
        let translated: Vec<String> = self.threads.install(|| {
            sentences
                .par_iter()
                .with_max_len(1)
                .map(|sentence| self.sentence(sentence, cancelled))
                .collect::<Result<_, _>>()
        })?;
        let mut translated = translated.into_iter();
        texts
            .iter()
            .map(|parts| {
                parts
                    .iter()
                    .map(|part| match part {
                        Part::Kept(text) => Some((*text).to_owned()),
                        Part::Sentence(_) => translated.next(),
                    })
                    .collect::<Option<String>>()
                    .ok_or(Error::Inference)
            })
            .collect()
    }

    /// Translate the pieces of one paragraph, which were set apart by links or emphasis, so
    /// that each piece says what it said before.
    ///
    /// # Errors
    /// As [`Self::translate`].
    pub fn passages(
        &self,
        passages: &[Vec<Piece>],
        cancelled: &AtomicBool,
    ) -> Result<Vec<Vec<String>>, Error> {
        passage::translate(passages, |texts| self.translate(texts, cancelled))
    }

    /// One sentence, with the space around it as it was.
    fn sentence(&self, sentence: &str, cancelled: &AtomicBool) -> Result<String, Error> {
        let words = sentence.trim();
        if !has_words(words) {
            return Ok(sentence.to_owned());
        }
        let start = sentence.len() - sentence.trim_start().len();
        let mut written = sentence[..start].to_owned();
        let pieces = self.vocabulary.cut(words)?;
        for (index, pieces) in pieces.chunks(MAX_PIECES).enumerate() {
            if index > 0 {
                written.push(' ');
            }
            written.push_str(&self.write(pieces, cancelled)?);
        }
        written.push_str(&sentence[start + words.len()..]);
        Ok(written)
    }

    fn write(&self, pieces: &[u32], cancelled: &AtomicBool) -> Result<String, Error> {
        let mut input: Vec<u32> = self.target.into_iter().collect();
        input.extend(pieces);
        input.push(self.vocabulary.end());
        // No translation is much longer than this, except one that repeats itself.
        let limit = (pieces.len() * 2 + 16).min(self.config.max_position_embeddings - 1);
        let mut model = self.model.clone();
        model.reset_kv_cache();
        let mut output = vec![self.config.decoder_start_token_id];
        let written = (|| -> candle_core::Result<bool> {
            let read = Tensor::new(input.as_slice(), &Device::Cpu)?.unsqueeze(0)?;
            let read = model.encoder().forward(&read, 0)?;
            while output.len() <= limit {
                if cancelled.load(Ordering::Relaxed) {
                    return Ok(false);
                }
                let place = output.len() - 1;
                let last = Tensor::new(&output[place..], &Device::Cpu)?.unsqueeze(0)?;
                let scores = model
                    .decode(&last, &read, place)?
                    .flatten_all()?
                    .to_vec1::<f32>()?;
                let next = scores
                    .iter()
                    .zip(0..)
                    .filter(|(_, number)| *number != self.config.pad_token_id)
                    .max_by(|(a, _), (b, _)| a.total_cmp(b))
                    .map_or(self.config.eos_token_id, |(_, number)| number);
                if next == self.config.eos_token_id || repeats(&output, next) {
                    break;
                }
                output.push(next);
            }
            Ok(true)
        })()
        .map_err(|_| Error::Inference)?;
        if !written {
            return Err(Error::Cancelled);
        }
        Ok(self.vocabulary.text(&output[1..]))
    }
}

/// Whether the model only says the same thing again and again.
fn repeats(output: &[u32], next: u32) -> bool {
    output.len() > CLOSED
        && output[output.len() - CLOSED..]
            .iter()
            .all(|piece| *piece == next)
}

#[cfg(test)]
mod tests;
