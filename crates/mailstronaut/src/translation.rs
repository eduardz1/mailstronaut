//! The translation models on this computer, in memory only while they are used.

pub mod install;

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak, atomic::AtomicBool},
    time::{Duration, Instant},
};

use mailstronaut_models::{
    Error,
    translate::{self, Installed, Piece, Translator},
};
use mailstronaut_render::Passage;
use tokio::{runtime::Handle, sync::Notify};

use crate::idle::{self, Idle};

/// Letters translated between two looks at the page.
const PORTION: usize = 900;

struct Loaded {
    installed: Installed,
    translator: Arc<Translator>,
    used: Instant,
}

pub struct Translation {
    /// Where models are looked for. The first folder is the user's own.
    folders: Vec<PathBuf>,
    installed: Mutex<Vec<Installed>>,
    loaded: Mutex<Vec<Loaded>>,
    /// Told whenever a model was loaded, so that it is also released.
    started: Arc<Notify>,
}

impl Idle for Translation {
    /// Long enough to go through several messages without loading a model again.
    const KEEP: Duration = Duration::from_mins(3);

    fn release(&self) -> bool {
        let mut loaded = self.loaded.lock().unwrap_or_else(PoisonError::into_inner);
        loaded.retain(|loaded| loaded.used.elapsed() < Self::KEEP);
        loaded.is_empty()
    }
}

impl Translation {
    /// The models of this computer, which every window shares.
    pub fn shared(runtime: &Handle) -> Arc<Self> {
        static SHARED: OnceLock<Arc<Translation>> = OnceLock::new();
        SHARED
            .get_or_init(|| {
                let folders: Vec<PathBuf> = mailstronaut_spelling::data_directories()
                    .into_iter()
                    .map(|directory| directory.join("mailstronaut/translation"))
                    .collect();
                install::tidy(&folders);
                Arc::new_cyclic(|translation: &Weak<Self>| Self {
                    installed: Mutex::new(translate::installed(&folders)),
                    folders,
                    loaded: Mutex::default(),
                    started: idle::watch(translation.clone(), runtime),
                })
            })
            .clone()
    }

    fn known(&self) -> MutexGuard<'_, Vec<Installed>> {
        self.installed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Look again which models are installed.
    fn look(&self) {
        let installed = translate::installed(&self.folders);
        *self.known() = installed;
    }

    /// Where the user's own models are kept.
    fn root(&self) -> Option<&Path> {
        self.folders.first().map(PathBuf::as_path)
    }

    /// Whether a direction such as `fr-en` is among the user's own.
    fn own(&self, direction: &str) -> bool {
        self.root()
            .is_some_and(|root| root.join(direction).join("model.json").is_file())
    }

    /// The installed directions, such as French to English.
    pub fn directions(&self) -> Vec<(String, String)> {
        self.known()
            .iter()
            .map(|model| (model.from.clone(), model.to.clone()))
            .collect()
    }

    /// The languages that text in `from` can be read in.
    pub fn targets(&self, from: &str) -> Vec<String> {
        translate::targets(&self.known(), from)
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

    /// Translate passages in order, and hand over what is done so far after each portion.
    /// This blocks, and never belongs on the UI thread.
    pub fn passages(
        &self,
        (from, to): (&str, &str),
        mut passages: Vec<Vec<Piece>>,
        cancelled: &AtomicBool,
        mut progress: impl FnMut(Vec<Vec<String>>),
    ) -> Result<(), Error> {
        let route = translate::route(&self.known(), from, to).ok_or(Error::Installation)?;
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
