//! The local language model that priority mail and related search share.
//!
//! It comes with the installation and is never downloaded. It is in memory only while there
//! is something to read: loading takes about half a second, so keeping it would cost more
//! than it saves.

use std::{
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock, PoisonError},
    time::{Duration, Instant},
};

use mailstronaut_search::semantic::{Encoder, ModelError};
use tokio::{runtime::Handle, sync::Notify};

/// Long enough for a pause between two searches.
const KEEP: Duration = Duration::from_mins(1);
/// Where the package put the model.
const DIRECTORY: &str = "MAILSTRONAUT_MODEL_DIR";

struct Loaded {
    encoder: Arc<Encoder>,
    used: Instant,
}

pub struct LocalModel {
    directory: PathBuf,
    loaded: Mutex<Option<Loaded>>,
    /// Told whenever the model was loaded, so that it is also released.
    started: Notify,
}

impl LocalModel {
    /// The installed model, or `None` for a build without one.
    pub fn installed(runtime: &Handle) -> Option<Arc<Self>> {
        static INSTALLED: OnceLock<Option<Arc<LocalModel>>> = OnceLock::new();
        INSTALLED
            .get_or_init(|| {
                let directory = PathBuf::from(std::env::var_os(DIRECTORY)?);
                directory.is_dir().then(|| Self::at(directory, runtime))
            })
            .clone()
    }

    pub fn at(directory: PathBuf, runtime: &Handle) -> Arc<Self> {
        let model = Arc::new(Self {
            directory,
            loaded: Mutex::new(None),
            started: Notify::new(),
        });
        let releasing = Arc::downgrade(&model);
        runtime.spawn(async move {
            loop {
                let Some(model) = releasing.upgrade() else {
                    return;
                };
                if model.release_idle() {
                    model.started.notified().await;
                }
                drop(model);
                tokio::time::sleep(KEEP / 4).await;
            }
        });
        model
    }

    /// The model, loaded if it was not. This blocks, and never belongs on the UI thread.
    /// Whoever holds it keeps it in memory, so it must not be stored.
    pub fn encoder(&self) -> Result<Arc<Encoder>, ModelError> {
        let mut loaded = self.loaded.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(loaded) = &mut *loaded {
            loaded.used = Instant::now();
            return Ok(loaded.encoder.clone());
        }
        let encoder = Arc::new(Encoder::load(&self.directory)?);
        *loaded = Some(Loaded {
            encoder: encoder.clone(),
            used: Instant::now(),
        });
        drop(loaded);
        self.started.notify_one();
        Ok(encoder)
    }

    /// Whether nothing is loaded any more.
    fn release_idle(&self) -> bool {
        let mut loaded = self.loaded.lock().unwrap_or_else(PoisonError::into_inner);
        if loaded
            .as_ref()
            .is_some_and(|loaded| loaded.used.elapsed() >= KEEP)
        {
            *loaded = None;
        }
        loaded.is_none()
    }
}
