//! Installing the models for a language from Settings, and removing them again.
//!
//! The list of models is the one that the Nix packages are made from. Every file has a fixed
//! hash, so what arrives is either exactly that model or refused.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use base64::Engine as _;
use mailstronaut_mail::download::{self, Error};
use serde::Deserialize;

use super::Translation;

#[derive(Deserialize)]
struct Model {
    #[serde(rename = "model")]
    name: String,
    revision: String,
    license: String,
    #[serde(default)]
    target: Option<String>,
    files: BTreeMap<String, String>,
    bytes: u64,
}

fn catalogue() -> BTreeMap<String, Model> {
    serde_json::from_str(include_str!("../../../../assets/translations.json"))
        .expect("the list is checked by a test")
}

/// The models that translate between a language and English.
pub struct Language {
    pub code: String,
    models: Vec<(String, Model)>,
}

impl Language {
    pub fn all() -> Vec<Self> {
        let mut languages: BTreeMap<String, Vec<(String, Model)>> = BTreeMap::new();
        for (direction, model) in catalogue() {
            let (from, to) = direction.split_once('-').unwrap_or(("en", &direction));
            let code = if from == "en" { to } else { from }.to_owned();
            languages.entry(code).or_default().push((direction, model));
        }
        languages
            .into_iter()
            .map(|(code, models)| Self { code, models })
            .collect()
    }

    fn missing(&self, installed: &Translation) -> impl Iterator<Item = &(String, Model)> {
        let known: Vec<_> = installed
            .directions()
            .into_iter()
            .map(|(from, to)| format!("{from}-{to}"))
            .collect();
        self.models
            .iter()
            .filter(move |(direction, _)| !known.contains(direction))
    }

    /// The bytes that are still to be downloaded.
    pub fn size(&self, installed: &Translation) -> u64 {
        self.missing(installed).map(|(_, model)| model.bytes).sum()
    }

    /// Whether some of it was installed here, and not by a package.
    pub fn removable(&self, installed: &Translation) -> bool {
        self.models
            .iter()
            .any(|(direction, _)| installed.own(direction))
    }

    /// Download what is missing. `arrived` counts the bytes.
    pub async fn install(
        &self,
        installed: &Translation,
        arrived: &Arc<AtomicU64>,
    ) -> Result<(), Error> {
        let root = installed.root().ok_or(Error::Disk)?;
        for (direction, model) in self.missing(installed) {
            fetch(root, direction, model, arrived).await?;
        }
        installed.look();
        Ok(())
    }

    pub async fn remove(&self, installed: &Translation) -> Result<(), Error> {
        let root = installed.root().ok_or(Error::Disk)?;
        for (direction, _) in &self.models {
            if installed.own(direction) {
                tokio::fs::remove_dir_all(root.join(direction))
                    .await
                    .map_err(|_| Error::Disk)?;
            }
        }
        installed.look();
        Ok(())
    }
}

const UNFINISHED: &str = ".part";

/// Remove what a download left behind when the computer stopped in the middle of it.
pub(super) fn tidy(folders: &[PathBuf]) {
    let own = folders.first().and_then(|own| std::fs::read_dir(own).ok());
    for entry in own.into_iter().flatten().flatten() {
        if entry
            .file_name()
            .as_encoded_bytes()
            .starts_with(UNFINISHED.as_bytes())
        {
            _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// Download one model beside its place, and move it there once it is complete.
async fn fetch(
    root: &Path,
    direction: &str,
    model: &Model,
    arrived: &Arc<AtomicU64>,
) -> Result<(), Error> {
    tokio::fs::create_dir_all(root)
        .await
        .map_err(|_| Error::Disk)?;
    // Goes away with everything in it if this is cancelled or fails.
    let part = tempfile::Builder::new()
        .prefix(UNFINISHED)
        .tempdir_in(root)
        .map_err(|_| Error::Disk)?;
    for (name, hash) in &model.files {
        let address = format!(
            "https://huggingface.co/Helsinki-NLP/{}/resolve/{}/{name}",
            model.name, model.revision
        );
        let hash = hash_bytes(hash).ok_or(Error::Different)?;
        download::fetch(&address, &hash, &part.path().join(name), |bytes| {
            arrived.fetch_add(bytes as u64, Ordering::Relaxed);
        })
        .await?;
    }
    let about = serde_json::json!({
        "model": model.name, "revision": model.revision, "license": model.license,
        "author": "Language Technology Research Group at the University of Helsinki",
        "target": model.target,
    });
    let place: PathBuf = root.join(direction);
    tokio::fs::write(part.path().join("model.json"), about.to_string())
        .await
        .map_err(|_| Error::Disk)?;
    tokio::fs::rename(part.keep(), place)
        .await
        .map_err(|_| Error::Disk)
}

/// The bytes of a hash as Nix writes it.
fn hash_bytes(hash: &str) -> Option<Vec<u8>> {
    base64::prelude::BASE64_STANDARD
        .decode(hash.strip_prefix("sha256-")?)
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_language_has_both_directions_and_fixed_files() {
        let languages = Language::all();
        assert!(languages.iter().any(|language| language.code == "fr"));
        for language in languages {
            assert_eq!(language.models.len(), 2, "{}", language.code);
            for (direction, model) in &language.models {
                assert!(model.bytes > 100_000_000, "{direction}");
                assert_eq!(model.revision.len(), 40, "{direction}");
                assert_eq!(model.files.len(), 4, "{direction}");
                for hash in model.files.values() {
                    assert_eq!(hash_bytes(hash).map(|hash| hash.len()), Some(32));
                }
            }
        }
    }
}
