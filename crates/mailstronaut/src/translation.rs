//! The translation models on this computer, in memory only while they are used.

use std::{
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock, PoisonError, atomic::AtomicBool},
    time::{Duration, Instant},
};

use mailstronaut_models::{
    Error,
    translate::{self, Installed, Piece, Translator},
};
use mailstronaut_render::Passage;
use tokio::{runtime::Handle, sync::Notify};

/// Long enough to go through several messages without loading a model again.
const KEEP: Duration = Duration::from_mins(3);
/// Letters translated between two looks at the page.
const PORTION: usize = 900;

struct Loaded {
    installed: Installed,
    translator: Arc<Translator>,
    used: Instant,
}

pub struct Translation {
    installed: Vec<Installed>,
    loaded: Mutex<Vec<Loaded>>,
    /// Told whenever a model was loaded, so that it is also released.
    started: Notify,
}

impl Translation {
    /// Every installed model, or `None` without any.
    pub fn installed(runtime: &Handle) -> Option<Arc<Self>> {
        static INSTALLED: OnceLock<Option<Arc<Translation>>> = OnceLock::new();
        INSTALLED
            .get_or_init(|| {
                let directories: Vec<PathBuf> = mailstronaut_spelling::data_directories()
                    .into_iter()
                    .map(|directory| directory.join("mailstronaut/translation"))
                    .collect();
                let installed = translate::installed(&directories);
                if installed.is_empty() {
                    return None;
                }
                let translation = Arc::new(Self {
                    installed,
                    loaded: Mutex::default(),
                    started: Notify::new(),
                });
                let releasing = translation.clone();
                runtime.spawn(async move {
                    loop {
                        if releasing.release_idle() {
                            releasing.started.notified().await;
                        }
                        tokio::time::sleep(KEEP / 6).await;
                    }
                });
                Some(translation)
            })
            .clone()
    }

    /// The installed directions, such as French to English.
    pub fn directions(&self) -> impl Iterator<Item = (&str, &str)> {
        self.installed
            .iter()
            .map(|model| (model.from.as_str(), model.to.as_str()))
    }

    /// The languages that text in `from` can be read in.
    pub fn targets(&self, from: &str) -> Vec<String> {
        translate::targets(&self.installed, from)
    }

    fn model(&self, wanted: &Installed) -> Result<Arc<Translator>, Error> {
        let mut loaded = self.loaded.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(known) = loaded.iter_mut().find(|known| known.installed == *wanted) {
            known.used = Instant::now();
            return Ok(known.translator.clone());
        }
        let translator = Arc::new(Translator::load(wanted)?);
        loaded.push(Loaded {
            installed: wanted.clone(),
            translator: translator.clone(),
            used: Instant::now(),
        });
        drop(loaded);
        self.started.notify_one();
        Ok(translator)
    }

    fn release_idle(&self) -> bool {
        let mut loaded = self.loaded.lock().unwrap_or_else(PoisonError::into_inner);
        loaded.retain(|loaded| loaded.used.elapsed() < KEEP);
        loaded.is_empty()
    }

    /// Translate passages in order, and hand over what is done so far after each portion.
    /// This blocks, and never belongs on the UI thread.
    pub fn passages(
        &self,
        (from, to): (&str, &str),
        mut passages: Vec<Vec<Piece>>,
        cancelled: &AtomicBool,
        mut progress: impl FnMut(Vec<Vec<String>>),
    ) -> Result<(), Error> {
        let route = translate::route(&self.installed, from, to).ok_or(Error::Installation)?;
        while !passages.is_empty() {
            let mut size = 0;
            let count = passages
                .iter()
                .take_while(|passage| {
                    let before = size;
                    size += passage.iter().map(|piece| piece.text.len()).sum::<usize>();
                    before < PORTION
                })
                .count();
            let rest = passages.split_off(count);
            let mut portion = std::mem::replace(&mut passages, rest);
            for step in &route {
                let texts = self.model(step)?.passages(&portion, cancelled)?;
                for (passage, texts) in portion.iter_mut().zip(texts) {
                    for (piece, text) in passage.iter_mut().zip(texts) {
                        piece.text = text;
                    }
                }
            }
            progress(
                portion
                    .into_iter()
                    .map(|passage| passage.into_iter().map(|piece| piece.text).collect())
                    .collect(),
            );
        }
        Ok(())
    }

    /// Translate one plain text.
    pub fn text(
        &self,
        direction: (&str, &str),
        text: String,
        cancelled: &AtomicBool,
    ) -> Result<String, Error> {
        let mut written = String::new();
        self.passages(
            direction,
            vec![vec![Piece { text, link: false }]],
            cancelled,
            |texts| written.extend(texts.into_iter().flatten()),
        )?;
        Ok(written)
    }
}

/// The passages of a page in the form that models take.
pub fn pieces(passages: Vec<Passage>) -> Vec<Vec<Piece>> {
    passages
        .into_iter()
        .map(|passage| {
            passage
                .pieces
                .into_iter()
                .map(|piece| Piece {
                    text: piece.text,
                    link: piece.link,
                })
                .collect()
        })
        .collect()
}

/// The language the desktop is in, as a two-letter code.
fn system_language() -> Option<String> {
    let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .filter_map(std::env::var_os)
        .find(|value| !value.is_empty())?;
    let code: String = locale.to_str()?.chars().take(2).collect();
    code.chars()
        .all(|letter| letter.is_ascii_lowercase())
        .then_some(code)
}

/// The language that mail is translated to unless another is chosen.
pub fn reading_language(config: &mailstronaut_config::Config) -> String {
    config
        .translation
        .into
        .clone()
        .or_else(system_language)
        .unwrap_or_else(|| "en".into())
}
