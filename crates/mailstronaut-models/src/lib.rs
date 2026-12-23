//! Explicitly installed, checksum-verified CPU sentence embeddings.
//!
//! No downloads, networking, GPU, dynamic code or model-selected file paths. The
//! caller owns one encoder on a blocking worker; never load it on the UI thread.

mod attention;
pub mod translate;
pub use attention::{ATTENTION_REVISION, Judgement};

use std::{collections::HashMap, fmt, fs, os::unix::fs::FileExt as _, path::Path};

use candle_core::{DType, Device, Tensor};
use candle_nn::{LayerNorm, Module as _, VarBuilder, layer_norm};
use candle_transformers::models::bert::{BertEncoder, Config};
use safetensors::tensor::{Dtype, Metadata};
use serde::Deserialize;
use tokenizers::{EncodeOptions, Tokenizer};

/// The only sentence model accepted by this version.
pub const MODEL_REVISION: &str = "e8f8c211226b894fcb81acc59f3b34ba3efd5f42";
/// Hash-pinned installation metadata, also consumed by Nix packaging.
pub const MODEL_MANIFEST: &str = include_str!("../models/minilm.json");
/// Versioned model plus projection policy; changing windows invalidates old vectors.
pub const POLICY: &str = "minilm-e8f8c211-mean-l2-128-stride32-v3";
/// Number of normalized coordinates in an embedding.
pub const DIMENSIONS: usize = 384;
/// No window of the longest words reaches further than this into the text.
const WINDOW_BYTES: usize = 4 * 1024;
const QUERY_BYTES: usize = 1024;
/// Tokens per window, including the model's opening and closing markers.
const WINDOW_TOKENS: usize = 128;
/// Tokens repeated between neighbouring windows.
const WINDOW_OVERLAP: usize = 32;
const WINDOW_CONTENT: usize = WINDOW_TOKENS - 2;
const MAX_WEIGHTS_HEADER: u64 = 4 * 1024 * 1024;

/// A redacted inference or installation failure. Contains no input or file paths.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// A declared model file is absent, unreadable or has an unexpected size/hash.
    Installation,
    /// The pinned model cannot be initialized or evaluated.
    Inference,
    /// The caller retired model verification or a bounded document projection.
    Cancelled,
    /// A query exceeds the limit, contains controls, or has no readable text.
    Input,
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Installation => "local model files are unavailable or fail verification",
            Self::Inference => "local model inference is unavailable",
            Self::Cancelled => "local model work was cancelled",
            Self::Input => "search text is empty or exceeds supported limits",
        })
    }
}
impl std::error::Error for Error {}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Artifact {
    name: String,
    size_bytes: u64,
}
#[derive(Deserialize)]
struct Manifest {
    files: Vec<Artifact>,
}

/// Owned bounded document embeddings, with honest analysis coverage.
#[derive(Debug)]
pub struct Projection {
    /// Overlapping sentence-model windows, in source order.
    pub vectors: Vec<Vec<f32>>,
    /// Some source text was omitted by the byte/window limits.
    pub truncated: bool,
}

/// The word table is four fifths of this model, and one message needs a few hundred of its
/// 250,000 rows. They are read where they lie in the file, which the system already caches.
struct Words {
    file: fs::File,
    start: u64,
    rows: u32,
}

impl Words {
    fn rows(&self, ids: &[u32]) -> Result<Vec<f32>, Error> {
        let mut values = Vec::with_capacity(ids.len() * DIMENSIONS);
        let mut row = [0; DIMENSIONS * 4];
        for id in ids {
            if *id >= self.rows {
                return Err(Error::Input);
            }
            let offset = self.start + u64::from(*id) * row.len() as u64;
            self.file
                .read_exact_at(&mut row, offset)
                .map_err(|_| Error::Installation)?;
            let (coordinates, _) = row.as_chunks::<4>();
            values.extend(coordinates.iter().copied().map(f32::from_le_bytes));
        }
        Ok(values)
    }
}

/// Everything else in the weights file, and where its word table is.
fn weights(path: &Path) -> Result<(HashMap<String, Tensor>, Words), Error> {
    const WORDS: &str = "embeddings.word_embeddings.weight";
    let broken = |_| Error::Installation;
    let file = fs::File::open(path).map_err(broken)?;
    let mut length = [0; 8];
    file.read_exact_at(&mut length, 0).map_err(broken)?;
    let length = u64::from_le_bytes(length);
    if length > MAX_WEIGHTS_HEADER {
        return Err(Error::Installation);
    }
    let mut header = vec![0; usize::try_from(length).map_err(|_| Error::Installation)?];
    file.read_exact_at(&mut header, 8).map_err(broken)?;
    let metadata: Metadata = serde_json::from_slice(&header).map_err(|_| Error::Installation)?;
    let mut tensors = HashMap::new();
    let mut words = None;
    for (name, info) in metadata.tensors() {
        let start = length + 8 + info.data_offsets.0 as u64;
        if name == WORDS {
            if info.shape.get(1) != Some(&DIMENSIONS) || info.dtype != Dtype::F32 {
                return Err(Error::Installation);
            }
            words = Some((
                start,
                u32::try_from(info.shape[0]).map_err(|_| Error::Installation)?,
            ));
        } else if info.dtype == Dtype::F32 {
            let mut bytes = vec![0; info.data_offsets.1 - info.data_offsets.0];
            file.read_exact_at(&mut bytes, start).map_err(broken)?;
            let tensor = Tensor::from_raw_buffer(&bytes, DType::F32, &info.shape, &Device::Cpu)
                .map_err(|_| Error::Installation)?;
            tensors.insert(name, tensor);
        }
    }
    let (start, rows) = words.ok_or(Error::Installation)?;
    Ok((tensors, Words { file, start, rows }))
}

/// The pinned sentence encoder: Candle's BERT layers and the Hugging Face tokenizer, on two
/// threads of the CPU so that indexing never makes the desktop feel busy.
///
/// Candle also has threads of its own, one per core, which spin while they wait for each other
/// and more than double the cost of this small model. Only `CANDLE_NUM_THREADS=1` in the
/// environment turns them off, so every package sets that together with the model's directory.
pub struct Encoder {
    words: Words,
    /// Position and segment embeddings together: every input is one segment.
    positions: Tensor,
    normalize: LayerNorm,
    layers: BertEncoder,
    tokenizer: Tokenizer,
    threads: rayon::ThreadPool,
    opening: u32,
    closing: u32,
}
impl Encoder {
    /// Load the model from its installed directory. Nothing is ever fetched, and only
    /// about 90 MB of it is kept in memory.
    /// # Errors
    /// Reports only redacted installation failures.
    pub fn load(directory: &Path) -> Result<Self, Error> {
        let manifest: Manifest =
            serde_json::from_str(MODEL_MANIFEST).map_err(|_| Error::Installation)?;
        for artifact in &manifest.files {
            let found = fs::metadata(directory.join(&artifact.name))
                .is_ok_and(|file| file.is_file() && file.len() == artifact.size_bytes);
            if !found {
                return Err(Error::Installation);
            }
        }
        let read = |name: &str| fs::read(directory.join(name)).map_err(|_| Error::Installation);
        let config: Config =
            serde_json::from_slice(&read("config.json")?).map_err(|_| Error::Installation)?;
        let tokenizer =
            tokenizers::from_bytes(read("tokenizer.json")?).map_err(|_| Error::Installation)?;
        let (tensors, words) = weights(&directory.join("model.safetensors"))?;
        let threads = std::thread::available_parallelism().map_or(1, |cores| cores.get() / 4);
        let threads = rayon::ThreadPoolBuilder::new()
            .num_threads(threads.clamp(1, 2))
            .thread_name(|index| format!("meaning-{index}"))
            // Reading mail in advance must never slow down what somebody is doing.
            .start_handler(|_| {
                _ = rustix::process::setpriority_process(Some(rustix::thread::gettid()), 15);
            })
            .build()
            .map_err(|_| Error::Inference)?;
        let (positions, normalize, layers) = (|| -> candle_core::Result<_> {
            let builder = VarBuilder::from_tensors(tensors, DType::F32, &Device::Cpu);
            let embeddings = builder.pp("embeddings");
            let positions = embeddings.get(
                (config.max_position_embeddings, DIMENSIONS),
                "position_embeddings.weight",
            )?;
            let segments = embeddings.get(
                (config.type_vocab_size, DIMENSIONS),
                "token_type_embeddings.weight",
            )?;
            Ok((
                positions.broadcast_add(&segments.narrow(0, 0, 1)?)?,
                layer_norm(
                    DIMENSIONS,
                    config.layer_norm_eps,
                    embeddings.pp("LayerNorm"),
                )?,
                BertEncoder::load(builder.pp("encoder"), &config)?,
            ))
        })()
        .map_err(|_| Error::Installation)?;
        // An empty input is exactly the pair of markers this model expects around a window.
        let markers = tokenizer
            .encode(
                "",
                &EncodeOptions::default()
                    .without_truncation()
                    .without_padding(),
            )
            .wait()
            .map_err(|_| Error::Installation)?;
        let &[opening, closing] = markers.first().ok_or(Error::Installation)?.ids() else {
            return Err(Error::Installation);
        };
        Ok(Self {
            words,
            positions,
            normalize,
            layers,
            tokenizer,
            threads,
            opening,
            closing,
        })
    }

    fn tokens(&self, text: &str) -> Result<Vec<u32>, Error> {
        let options = EncodeOptions::no_specials()
            .without_truncation()
            .without_padding();
        let encoded = self
            .tokenizer
            .encode(text, &options)
            .wait()
            .map_err(|_| Error::Input)?;
        let ids = encoded.first().ok_or(Error::Input)?.ids().to_vec();
        if ids.is_empty() {
            return Err(Error::Input);
        }
        Ok(ids)
    }

    fn window(&self, tokens: &[u32]) -> Result<Vec<f32>, Error> {
        let ids: Vec<u32> = std::iter::once(self.opening)
            .chain(tokens.iter().copied())
            .chain(std::iter::once(self.closing))
            .collect();
        let words = self.words.rows(&ids)?;
        let result = self
            .threads
            .install(|| -> candle_core::Result<Vec<f32>> {
                let hidden = Tensor::from_vec(words, (1, ids.len(), DIMENSIONS), &Device::Cpu)?;
                let hidden = hidden.broadcast_add(&self.positions.narrow(0, 0, ids.len())?)?;
                let hidden = self.normalize.forward(&hidden)?;
                // One unpadded window: every token attends to every other.
                let mask = Tensor::zeros((1, 1, 1, ids.len()), DType::F32, &Device::Cpu)?;
                let pooled = self.layers.forward(&hidden, &mask)?.mean(1)?;
                let normalized = pooled.broadcast_div(&pooled.sqr()?.sum_keepdim(1)?.sqrt()?)?;
                normalized.squeeze(0)?.to_vec1::<f32>()
            })
            .map_err(|_| Error::Inference)?;
        if result.len() != DIMENSIONS || !result.iter().all(|value| value.is_finite()) {
            return Err(Error::Inference);
        }
        Ok(result)
    }

    /// Encode one bounded query. A query too long for the model is rejected rather
    /// than silently searching for a different, truncated meaning.
    /// # Errors
    /// Rejects empty/control/oversized inputs and failed inference.
    pub fn query(&self, text: &str) -> Result<Vec<f32>, Error> {
        if text.trim().is_empty() || text.len() > QUERY_BYTES || text.chars().any(char::is_control)
        {
            return Err(Error::Input);
        }
        let tokens = self.tokens(text)?;
        if tokens.len() > WINDOW_CONTENT {
            return Err(Error::Input);
        }
        self.window(&tokens)
    }

    /// Encode readable text in at most this many overlapping windows, each limited to what
    /// the model can read at once, checking for cancellation before each.
    /// # Errors
    /// Rejects empty text, and reports cancellation and redacted model failures.
    pub fn document(
        &self,
        text: &str,
        limit: usize,
        cancelled: impl Fn() -> bool,
    ) -> Result<Projection, Error> {
        // Tokenizing the rest of a long message would be wasted work.
        let (bounded, byte_truncated) = bounded_text(text, limit.saturating_mul(WINDOW_BYTES));
        if bounded.trim().is_empty() {
            return Err(Error::Input);
        }
        let tokens = self.tokens(bounded)?;
        let mut windows = windows(&tokens);
        let vectors = windows
            .by_ref()
            .take(limit)
            .map(|window| {
                if cancelled() {
                    return Err(Error::Cancelled);
                }
                self.window(window)
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Projection {
            vectors,
            truncated: byte_truncated || windows.next().is_some(),
        })
    }
}

/// Overlapping model windows in source order; the last one ends at the last token.
fn windows(tokens: &[u32]) -> impl Iterator<Item = &[u32]> {
    let step = WINDOW_CONTENT - WINDOW_OVERLAP;
    (0..tokens.len())
        .step_by(step)
        .take_while(move |start| *start == 0 || start + WINDOW_OVERLAP < tokens.len())
        .map(|start| &tokens[start..tokens.len().min(start + WINDOW_CONTENT)])
}

fn bounded_text(text: &str, limit: usize) -> (&str, bool) {
    let end = text.floor_char_boundary(limit.min(text.len()));
    (&text[..end], end < text.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_absent_or_incomplete_model_is_refused_without_exposing_paths() {
        let directory = tempfile::tempdir().expect("private model");
        assert!(matches!(
            Encoder::load(directory.path()),
            Err(Error::Installation)
        ));
        assert_eq!(
            Error::Installation.to_string(),
            "local model files are unavailable or fail verification"
        );
    }

    #[test]
    fn windows_overlap_and_cover_every_token_once_without_a_redundant_tail() {
        let tokens: Vec<u32> = (0..300).collect();
        let ranges: Vec<_> = windows(&tokens)
            .map(|window| (window[0], window[window.len() - 1]))
            .collect();
        assert_eq!(ranges, [(0, 125), (94, 219), (188, 299)]);
        assert_eq!(windows(&tokens[..126]).count(), 1);
        assert_eq!(windows(&tokens[..127]).count(), 2);
    }

    #[test]
    fn byte_cap_keeps_utf8_and_reports_coverage() {
        assert_eq!(bounded_text("ééé", 3), ("é", true));
        assert_eq!(bounded_text("ordinary body", 100), ("ordinary body", false));
    }
}
